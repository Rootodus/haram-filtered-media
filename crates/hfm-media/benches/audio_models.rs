use criterion::{Criterion, criterion_group, criterion_main};
use crossbeam_channel::{Receiver, Sender, bounded};
use hfm_media::coordination::SeekGeneration;
use hfm_media::media_messages::{ProcessedAudioChunk, RawAudioChunk};
use hfm_media::ml::{
    ExecutionProvider, PeopleSegFilter, SpectrogramModelSpec, SpectrogramSepConfig,
    spawn_spectrogram_sep_worker,
};
use hfm_media::pipeline::{HEIGHT, VIDEO_SLOT_SIZE, WIDTH};
use hfm_ml::{SessionConfig, VideoFilter};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const SAMPLE_RATE: f64 = 44_100.0;
const OVERLAP_RATIO: f64 = 0.25;

fn resolve_model_path(filename: &str) -> PathBuf {
    let dev_fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    hfm_ml::resolve_asset_path(PathBuf::from("models").join(filename), Some(&dev_fallback))
}

fn select_provider(env_var: &str, default_gpu: bool) -> ExecutionProvider {
    let val = std::env::var(env_var)
        .unwrap_or_default()
        .to_ascii_lowercase();
    match val.as_str() {
        "cpu" => ExecutionProvider::Cpu,
        "directml" | "dml" => ExecutionProvider::DirectML,
        "openvino" | "ov" => ExecutionProvider::OpenVINO {
            device: "GPU".to_string(),
        },
        "coreml" => ExecutionProvider::CoreML,
        _ if default_gpu => {
            #[cfg(target_os = "windows")]
            {
                ExecutionProvider::DirectML
            }
            #[cfg(target_os = "linux")]
            {
                ExecutionProvider::OpenVINO {
                    device: "GPU".to_string(),
                }
            }
            #[cfg(target_vendor = "apple")]
            {
                ExecutionProvider::CoreML
            }
            #[cfg(not(any(target_os = "windows", target_os = "linux", target_vendor = "apple")))]
            {
                ExecutionProvider::Cpu
            }
        }
        _ => ExecutionProvider::Cpu,
    }
}

fn bench_single_audio_model(
    c: &mut Criterion,
    label: &str,
    filename: &str,
    spec: SpectrogramModelSpec,
    provider: ExecutionProvider,
) {
    let model_path = resolve_model_path(filename);
    if !Path::new(&model_path).exists() {
        eprintln!(
            "[SKIP] {label}: model not found at {}",
            model_path.display()
        );
        return;
    }

    let window_samples = spec.window_samples();
    let hop_samples = ((window_samples as f64) * (1.0 - OVERLAP_RATIO)) as usize;
    let hop_duration_secs = hop_samples as f64 / SAMPLE_RATE;

    let cfg = SpectrogramSepConfig {
        model_path: model_path.to_string_lossy().to_string(),
        provider: provider.clone(),
        spec,
    };

    let (raw_tx, raw_rx): (Sender<RawAudioChunk>, Receiver<RawAudioChunk>) = bounded(8);
    let (proc_tx, proc_rx): (Sender<ProcessedAudioChunk>, Receiver<ProcessedAudioChunk>) =
        bounded(8);
    let generation = Arc::new(SeekGeneration::new());

    let worker = spawn_spectrogram_sep_worker(cfg, raw_rx, proc_tx, generation);

    // Measure cold-start (session compilation + first 5.94s window)
    let first_chunk = RawAudioChunk {
        samples: vec![0.01f32; window_samples * 2],
        pts_ns: 0,
        generation: 0,
    };
    let t_cold = Instant::now();
    raw_tx.send(first_chunk).unwrap();
    if proc_rx.recv().is_err() {
        eprintln!("[FAIL] {label} ({provider:?}): worker exited early during cold-start");
        drop(raw_tx);
        let _ = worker.join();
        return;
    }
    let cold_elapsed = t_cold.elapsed();
    println!(
        "\n[BENCH] {label} ({provider:?}) cold-start (init + 1st window): {:?}",
        cold_elapsed
    );

    // Measure single steady-state hop for exact RTF
    let hop_samples_vec = vec![0.01f32; hop_samples * 2];
    let t_steady = Instant::now();
    raw_tx
        .send(RawAudioChunk {
            samples: hop_samples_vec.clone(),
            pts_ns: 0,
            generation: 0,
        })
        .unwrap();
    let _ = proc_rx.recv().unwrap();
    let steady_elapsed = t_steady.elapsed();
    let rtf = steady_elapsed.as_secs_f64() / hop_duration_secs;
    println!(
        "[BENCH] {label} ({provider:?}) steady-state hop: {:?} (audio={:.2}s, RTF={:.3}x)",
        steady_elapsed, hop_duration_secs, rtf
    );

    let mut group = c.benchmark_group(format!("audio_{label}"));
    group.sample_size(10);
    group.measurement_time(Duration::from_secs(15));
    group.bench_function(format!("hop_{:?}", provider), |b| {
        b.iter(|| {
            raw_tx
                .send(RawAudioChunk {
                    samples: hop_samples_vec.clone(),
                    pts_ns: 0,
                    generation: 0,
                })
                .unwrap();
            let out = proc_rx.recv().unwrap();
            black_box(out);
        });
    });
    group.finish();

    drop(raw_tx);
    let _ = worker.join();
}

fn bench_vocal_candidates(c: &mut Criterion) {
    let provider = select_provider("HFM_BENCH_AUDIO_EP", false);
    let candidates = [
        (
            "dttnet_vocals",
            "dttnet_vocals.onnx",
            SpectrogramModelSpec::dttnet(),
        ),
        (
            "kim_vocal_2",
            "Kim_Vocal_2.onnx",
            SpectrogramModelSpec::mdx_net(),
        ),
        (
            "uvr_mdx_voc_ft",
            "UVR-MDX-NET-Voc_FT.onnx",
            SpectrogramModelSpec::mdx_net(),
        ),
    ];

    for (label, filename, spec) in candidates {
        bench_single_audio_model(c, label, filename, spec, provider.clone());
    }
}

fn bench_full_ml_contention_dttnet(c: &mut Criterion) {
    let video_path = resolve_model_path("human_segmentation_pphumanseg_2023mar.onnx");
    let audio_path = resolve_model_path("dttnet_vocals.onnx");
    if !Path::new(&video_path).exists() || !Path::new(&audio_path).exists() {
        eprintln!("[SKIP] Contention benchmark: requires PPHumanSeg + dttnet_vocals.onnx");
        return;
    }

    let video_ep = select_provider("HFM_BENCH_VIDEO_EP", true);
    let audio_ep = select_provider("HFM_BENCH_AUDIO_EP", false);

    let mut v_cfg = SessionConfig::video_default();
    v_cfg.provider = video_ep.clone();
    let filter = PeopleSegFilter::new(&video_path.to_string_lossy(), Some(v_cfg))
        .expect("Failed to load PeopleSegFilter");

    let spec = SpectrogramModelSpec::dttnet();
    let window_samples = spec.window_samples();
    let hop_samples = ((window_samples as f64) * (1.0 - OVERLAP_RATIO)) as usize;

    let a_cfg = SpectrogramSepConfig {
        model_path: audio_path.to_string_lossy().to_string(),
        provider: audio_ep.clone(),
        spec,
    };

    let (raw_tx, raw_rx) = bounded::<RawAudioChunk>(4);
    let (proc_tx, proc_rx) = bounded::<ProcessedAudioChunk>(4);
    let generation = Arc::new(SeekGeneration::new());
    let stop_bg = Arc::new(AtomicBool::new(false));

    let worker = spawn_spectrogram_sep_worker(a_cfg, raw_rx, proc_tx, generation);

    raw_tx
        .send(RawAudioChunk {
            samples: vec![0.01f32; window_samples * 2],
            pts_ns: 0,
            generation: 0,
        })
        .unwrap();
    if proc_rx.recv().is_err() {
        eprintln!("[SKIP] Contention benchmark: audio worker failed to initialize on {audio_ep:?}");
        return;
    }

    let stop_feeder = stop_bg.clone();
    let feeder_handle = std::thread::spawn(move || {
        let hop_vec = vec![0.01f32; hop_samples * 2];
        while !stop_feeder.load(Ordering::Acquire) {
            if raw_tx
                .send(RawAudioChunk {
                    samples: hop_vec.clone(),
                    pts_ns: 0,
                    generation: 0,
                })
                .is_err()
            {
                break;
            }
            if proc_rx.recv().is_err() {
                break;
            }
        }
    });

    let mut frame = vec![128u8; VIDEO_SLOT_SIZE];
    for _ in 0..3 {
        filter.filter_frame(&mut frame, WIDTH, HEIGHT).unwrap();
    }

    let mut group = c.benchmark_group("full_ml_contention_dttnet");
    group.sample_size(50);
    group.bench_function(
        format!("video_{:?}_under_dttnet_{:?}", video_ep, audio_ep),
        |b| {
            b.iter(|| {
                filter
                    .filter_frame(black_box(&mut frame), WIDTH, HEIGHT)
                    .unwrap();
            });
        },
    );
    group.finish();

    stop_bg.store(true, Ordering::Release);
    let _ = feeder_handle.join();
    let _ = worker.join();
}

criterion_group!(
    benches,
    bench_vocal_candidates,
    bench_full_ml_contention_dttnet
);
criterion_main!(benches);
