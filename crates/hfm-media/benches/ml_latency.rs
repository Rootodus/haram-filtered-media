use criterion::{Criterion, criterion_group, criterion_main};
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use hfm_media::audio::spawn_vocal_sep_worker;
use hfm_media::coordination::{PlaybackState, SeekGeneration};
use hfm_media::media_messages::{ProcessedAudioChunk, RawAudioChunk};
use hfm_media::pipeline::{
    FrameSource, HEIGHT, PipelineController, PullOutcome, VIDEO_SLOT_SIZE, WIDTH,
};
use hfm_ml::vision::PeopleSegFilter;
use hfm_ml::{ExecutionProvider, SessionConfig, VideoFilter, VocalModel, VocalSepConfig};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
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

struct ChannelSource {
    rx: Receiver<Vec<u8>>,
    pts: u64,
}

impl FrameSource for ChannelSource {
    fn try_pull_frame(&mut self, timeout: Duration) -> PullOutcome {
        match self.rx.recv_timeout(timeout) {
            Ok(frame) => {
                let pts = self.pts;
                self.pts += 33_333_333;
                PullOutcome::Frame(frame, pts)
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => PullOutcome::Empty,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => PullOutcome::Eos,
        }
    }

    fn seek(&mut self, _delta_ns: i64) -> Result<(), String> {
        Ok(())
    }
}

/// Mode 1: 0-ML baseline (SlotPool + MediaBuffer + channel round-trip overhead)
fn bench_zero_ml(c: &mut Criterion) {
    let mut group = c.benchmark_group("mode_1_zero_ml");
    group.sample_size(50);

    let (tx, rx) = unbounded::<Vec<u8>>();
    let generation = Arc::new(SeekGeneration::new());
    let state = Arc::new(AtomicU8::new(PlaybackState::Playing as u8));
    let source = Box::new(ChannelSource { rx, pts: 0 });

    let mut controller = PipelineController::new(
        source,
        None,
        generation,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        state,
    );
    controller.start();

    let dummy_frame = vec![128u8; VIDEO_SLOT_SIZE];

    group.bench_function("video_pipeline_roundtrip_960x540", |b| {
        b.iter(|| {
            tx.send(dummy_frame.clone()).unwrap();
            loop {
                if let Some(frame) = controller.pop_processed_frame() {
                    black_box(frame);
                    break;
                }
                std::hint::spin_loop();
            }
        });
    });

    drop(tx);
    controller.shutdown();
    group.finish();
}

/// Mode 2: Video-Only (PPHumanSeg 960x540 -> 192x192 -> 960x540)
fn bench_video_only(c: &mut Criterion) {
    let model_path = resolve_model_path("human_segmentation_pphumanseg_2023mar.onnx");
    if !Path::new(&model_path).exists() {
        eprintln!(
            "[SKIP] Video benchmark: model not found at {}",
            model_path.display()
        );
        return;
    }

    let provider = select_provider("HFM_BENCH_VIDEO_EP", true);
    let mut cfg = SessionConfig::video_default();
    cfg.provider = provider.clone();

    let t0 = Instant::now();
    let filter = PeopleSegFilter::new(&model_path.to_string_lossy(), Some(cfg))
        .expect("Failed to load PeopleSegFilter");
    println!(
        "\n[BENCH] PPHumanSeg session init ({:?}): {:?}",
        provider,
        t0.elapsed()
    );

    let mut frame = vec![128u8; VIDEO_SLOT_SIZE];
    for _ in 0..3 {
        filter.filter_frame(&mut frame, WIDTH, HEIGHT).unwrap();
    }

    let mut group = c.benchmark_group("mode_2_video_only");
    group.sample_size(50);
    group.bench_function(format!("pphumanseg_{:?}", provider), |b| {
        b.iter(|| {
            filter
                .filter_frame(black_box(&mut frame), WIDTH, HEIGHT)
                .unwrap();
        });
    });
    group.finish();
}

/// Mode 3: Audio-Only (Default VocalModel: UVR-MDX-NET-Voc_FT, 262,144 stereo sample window, 25% overlap)
fn bench_audio_only(c: &mut Criterion) {
    let model = VocalModel::default();
    let spec = model.spec();
    let window_samples = spec.window_samples();
    let hop_samples = ((window_samples as f64) * (1.0 - OVERLAP_RATIO)) as usize;

    let model_path = resolve_model_path(model.filename());
    if !Path::new(&model_path).exists() {
        eprintln!(
            "[SKIP] Audio benchmark: model not found at {}",
            model_path.display()
        );
        return;
    }

    let provider = select_provider("HFM_BENCH_AUDIO_EP", true);
    let audio_cfg = VocalSepConfig {
        model_path: model_path.to_string_lossy().to_string(),
        provider: provider.clone(),
        spec,
    };

    let (raw_tx, raw_rx): (Sender<RawAudioChunk>, Receiver<RawAudioChunk>) = bounded(8);
    let (proc_tx, proc_rx): (Sender<ProcessedAudioChunk>, Receiver<ProcessedAudioChunk>) =
        bounded(8);
    let generation = Arc::new(SeekGeneration::new());

    let worker = spawn_vocal_sep_worker(audio_cfg, raw_rx, proc_tx, generation);

    // Measure cold-start (session compilation + first 5.94s window inference)
    let first_chunk = RawAudioChunk {
        samples: vec![0.01f32; window_samples * 2],
        pts_ns: 0,
        generation: 0,
    };
    let t_cold = Instant::now();
    raw_tx.send(first_chunk).unwrap();
    let _ = proc_rx.recv().expect("Audio worker exited early");
    let cold_elapsed = t_cold.elapsed();

    let hop_duration_secs = hop_samples as f64 / SAMPLE_RATE;
    println!(
        "\n[BENCH] {} ({:?}) cold-start (init + 1st window): {:?}",
        model.display_name(),
        provider,
        cold_elapsed
    );

    // Steady-state hop samples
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
        "[BENCH] {} ({:?}) steady-state hop: {:?} (audio={:.2}s, RTF={:.3}x)",
        model.display_name(),
        provider,
        steady_elapsed,
        hop_duration_secs,
        rtf
    );

    let mut group = c.benchmark_group("mode_3_audio_only");
    group.sample_size(10);
    group.measurement_time(Duration::from_secs(15));
    group.bench_function(format!("uvr_mdx_voc_ft_hop_{:?}", provider), |b| {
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

/// Mode 4: Full-ML contention (PPHumanSeg + UVR-MDX-NET-Voc_FT running simultaneously)
fn bench_full_ml_contention(c: &mut Criterion) {
    let model = VocalModel::default();
    let spec = model.spec();
    let window_samples = spec.window_samples();
    let hop_samples = ((window_samples as f64) * (1.0 - OVERLAP_RATIO)) as usize;

    let video_path = resolve_model_path("human_segmentation_pphumanseg_2023mar.onnx");
    let audio_path = resolve_model_path(model.filename());
    if !Path::new(&video_path).exists() || !Path::new(&audio_path).exists() {
        eprintln!("[SKIP] Full-ML benchmark: requires both video and audio .onnx models");
        return;
    }

    let video_ep = select_provider("HFM_BENCH_VIDEO_EP", true);
    let audio_ep = select_provider("HFM_BENCH_AUDIO_EP", true);

    let mut v_cfg = SessionConfig::video_default();
    v_cfg.provider = video_ep.clone();
    let filter = PeopleSegFilter::new(&video_path.to_string_lossy(), Some(v_cfg))
        .expect("Failed to load PeopleSegFilter");

    let a_cfg = VocalSepConfig {
        model_path: audio_path.to_string_lossy().to_string(),
        provider: audio_ep.clone(),
        spec,
    };

    let (raw_tx, raw_rx) = bounded::<RawAudioChunk>(4);
    let (proc_tx, proc_rx) = bounded::<ProcessedAudioChunk>(4);
    let generation = Arc::new(SeekGeneration::new());
    let stop_bg = Arc::new(AtomicBool::new(false));

    let audio_handle = spawn_vocal_sep_worker(a_cfg, raw_rx, proc_tx, generation);

    // Prime audio worker with initial window
    raw_tx
        .send(RawAudioChunk {
            samples: vec![0.01f32; window_samples * 2],
            pts_ns: 0,
            generation: 0,
        })
        .unwrap();
    let _ = proc_rx.recv().unwrap();

    // Background feeder keeping audio worker continuously busy during video measurements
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

    let mut group = c.benchmark_group("mode_4_full_ml_contention");
    group.sample_size(50);
    group.bench_function(
        format!("video_{:?}_under_audio_{:?}", video_ep, audio_ep),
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
    let _ = audio_handle.join();
}

criterion_group!(
    benches,
    bench_zero_ml,
    bench_video_only,
    bench_audio_only,
    bench_full_ml_contention
);
criterion_main!(benches);
