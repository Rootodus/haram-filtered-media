//! Offline quality evaluation comparing HT-Demucs, DTTNet, Kim_Vocal_2, and UVR-MDX-NET-Voc_FT
//! on `crates/hfm-media/assets/video_with_music.mp4`.

use crossbeam_channel::bounded;
use hfm_media::coordination::SeekGeneration;
use hfm_media::media_messages::{ProcessedAudioChunk, RawAudioChunk};
use hfm_media::ml::{
    DemucsConfig, ExecutionProvider, SpectrogramModelSpec, SpectrogramSepConfig,
    spawn_demucs_worker, spawn_spectrogram_sep_worker,
};
use oxideav::StreamDecoder;
use oxideav::core::registry::container::ReadSeek;
use oxideav::core::registry::source::SourceOutput;
use oxideav::core::{
    AudioFrame, CodecParameters, Error, Frame, MediaType, RuntimeContext, SampleFormat,
};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

const TARGET_RATE: u32 = 44_100;
const CHANNELS: usize = 2;
const MAX_EVAL_SECONDS: usize = 25;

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

fn resample_interleaved(input: &[f32], src_rate: u32, dst_rate: u32, channels: usize) -> Vec<f32> {
    if src_rate == dst_rate || input.is_empty() {
        return input.to_vec();
    }
    let src_frames = input.len() / channels;
    if src_frames == 0 {
        return Vec::new();
    }
    let dst_frames =
        ((src_frames as f64 * dst_rate as f64 / src_rate as f64).ceil() as usize).max(1);
    let mut output = Vec::with_capacity(dst_frames * channels);

    for out_frame in 0..dst_frames {
        let src_pos = out_frame as f64 * src_rate as f64 / dst_rate as f64;
        let src_idx = src_pos.floor() as usize;
        let frac = src_pos - src_idx as f64;
        let next_idx = (src_idx + 1).min(src_frames - 1);

        for ch in 0..channels {
            let a = input[src_idx * channels + ch];
            let b = input[next_idx * channels + ch];
            output.push((a as f64 * (1.0 - frac) + b as f64 * frac) as f32);
        }
    }
    output
}

fn audio_frame_to_stereo_f32(frame: &AudioFrame, params: &CodecParameters) -> Vec<f32> {
    let n_samples = frame.samples as usize;
    if n_samples == 0 || frame.data.is_empty() {
        return Vec::new();
    }

    let fmt = params.sample_format.unwrap_or(SampleFormat::F32P);
    let channels = params.resolved_channels().unwrap_or(2).max(1) as usize;
    let src_rate = params.sample_rate.unwrap_or(TARGET_RATE);

    let read_sample = |plane: &[u8], idx: usize| -> f32 {
        match fmt {
            SampleFormat::F32 | SampleFormat::F32P => plane
                .get(idx * 4..idx * 4 + 4)
                .map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
                .unwrap_or(0.0),
            SampleFormat::F64 | SampleFormat::F64P => plane
                .get(idx * 8..idx * 8 + 8)
                .map(|b| f64::from_ne_bytes(b.try_into().unwrap()) as f32)
                .unwrap_or(0.0),
            SampleFormat::S16 | SampleFormat::S16P => plane
                .get(idx * 2..idx * 2 + 2)
                .map(|b| i16::from_ne_bytes([b[0], b[1]]) as f32 / 32768.0)
                .unwrap_or(0.0),
            SampleFormat::S32 | SampleFormat::S32P => plane
                .get(idx * 4..idx * 4 + 4)
                .map(|b| i32::from_ne_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0)
                .unwrap_or(0.0),
            SampleFormat::U8 | SampleFormat::U8P => plane
                .get(idx)
                .map(|&b| (b as f32 - 128.0) / 128.0)
                .unwrap_or(0.0),
            _ => 0.0,
        }
    };

    let mut stereo = Vec::with_capacity(n_samples * 2);
    if fmt.is_planar() {
        let left = &frame.data[0];
        let right = if channels >= 2 && frame.data.len() >= 2 {
            &frame.data[1]
        } else {
            left
        };
        for i in 0..n_samples {
            stereo.push(read_sample(left, i));
            stereo.push(read_sample(right, i));
        }
    } else {
        let interleaved = &frame.data[0];
        for i in 0..n_samples {
            let base = i * channels;
            let l = read_sample(interleaved, base);
            let r = if channels >= 2 {
                read_sample(interleaved, base + 1)
            } else {
                l
            };
            stereo.push(l);
            stereo.push(r);
        }
    }

    resample_interleaved(&stereo, src_rate, TARGET_RATE, CHANNELS)
}

fn extract_stereo_44100(media_path: &Path, max_seconds: usize) -> Vec<f32> {
    let mut ctx = RuntimeContext::new();
    oxideav_meta::register_all(&mut ctx);

    let uri = media_path.to_string_lossy();
    let ext = media_path.extension().and_then(|e| e.to_str());
    let SourceOutput::Bytes(src) = ctx.sources.open(&uri).expect("Failed to open video") else {
        panic!("Expected byte source");
    };

    struct Wrap(Box<dyn oxideav::core::registry::source::BytesSource>);
    impl std::io::Read for Wrap {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buf)
        }
    }
    impl std::io::Seek for Wrap {
        fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
            self.0.seek(pos)
        }
    }

    let mut reader: Box<dyn ReadSeek> = Box::new(Wrap(src));
    let fmt_name = ctx
        .containers
        .probe_input(&mut *reader, ext)
        .expect("Probe failed");
    let mut dmx = ctx
        .containers
        .open_demuxer(&fmt_name, reader, &ctx.codecs)
        .expect("Open demuxer failed");

    let audio_stream = dmx
        .streams()
        .iter()
        .find(|s| s.params.media_type == MediaType::Audio)
        .cloned()
        .expect("No audio stream found");

    let mut dec = StreamDecoder::open(&ctx, &audio_stream.params).expect("Open decoder failed");
    let max_samples = TARGET_RATE as usize * CHANNELS * max_seconds;
    let mut out = Vec::with_capacity(max_samples);

    while out.len() < max_samples {
        match dmx.next_packet() {
            Ok(pkt) if pkt.stream_index == audio_stream.index => {
                dec.send_packet(&pkt).expect("send_packet failed");
                while let Ok(Frame::Audio(af)) = dec.receive_frame() {
                    out.extend_from_slice(&audio_frame_to_stereo_f32(&af, dec.stream_params()));
                }
            }
            Ok(_) => {}
            Err(Error::Eof) => {
                let _ = dec.flush();
                while let Ok(Frame::Audio(af)) = dec.receive_frame() {
                    out.extend_from_slice(&audio_frame_to_stereo_f32(&af, dec.stream_params()));
                }
                break;
            }
            Err(e) => panic!("Demux error: {e:?}"),
        }
    }

    out.truncate(max_samples);
    out
}

fn write_wav_f32(path: &Path, samples: &[f32], sample_rate: u32, channels: u16) {
    let data_bytes = (samples.len() * 4) as u32;
    let byte_rate = sample_rate * channels as u32 * 4;
    let block_align = channels * 4;

    let file = File::create(path).expect("Failed to create WAV file");
    let mut w = BufWriter::new(file);

    w.write_all(b"RIFF").unwrap();
    w.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
    w.write_all(b"WAVE").unwrap();

    w.write_all(b"fmt ").unwrap();
    w.write_all(&16u32.to_le_bytes()).unwrap();
    w.write_all(&3u16.to_le_bytes()).unwrap();
    w.write_all(&channels.to_le_bytes()).unwrap();
    w.write_all(&sample_rate.to_le_bytes()).unwrap();
    w.write_all(&byte_rate.to_le_bytes()).unwrap();
    w.write_all(&block_align.to_le_bytes()).unwrap();
    w.write_all(&32u16.to_le_bytes()).unwrap();

    w.write_all(b"data").unwrap();
    w.write_all(&data_bytes.to_le_bytes()).unwrap();
    for &s in samples {
        w.write_all(&s.clamp(-1.0, 1.0).to_le_bytes()).unwrap();
    }
    w.flush().unwrap();
}

fn min_1s_rms_db(samples: &[f32]) -> f64 {
    let win = TARGET_RATE as usize * CHANNELS;
    let step = win / 2;
    if samples.len() < win {
        return f64::NAN;
    }
    let mut min_rms = f64::INFINITY;
    let mut i = 0;
    while i + win <= samples.len() {
        let sum_sq: f64 = samples[i..i + win]
            .iter()
            .map(|&x| (x as f64) * (x as f64))
            .sum();
        let rms = (sum_sq / win as f64).sqrt();
        if rms < min_rms {
            min_rms = rms;
        }
        i += step;
    }
    20.0 * min_rms.max(1e-12).log10()
}

fn snr_db(reference: &[f32], estimate: &[f32]) -> f64 {
    let n = reference.len().min(estimate.len());
    let mut sig = 0.0f64;
    let mut err = 0.0f64;
    for i in 0..n {
        let r = reference[i] as f64;
        let d = r - estimate[i] as f64;
        sig += r * r;
        err += d * d;
    }
    10.0 * (sig / err.max(1e-12)).log10()
}

fn run_demucs(model_path: &Path, input: &[f32]) -> (Vec<f32>, f64) {
    let (raw_tx, raw_rx) = bounded::<RawAudioChunk>(32);
    let (proc_tx, proc_rx) = bounded::<ProcessedAudioChunk>(32);
    let generation = Arc::new(SeekGeneration::new());

    let cfg = DemucsConfig {
        model_path: model_path.to_string_lossy().to_string(),
        provider: ExecutionProvider::Cpu,
        window_size: 343_980,
    };

    let t0 = Instant::now();
    let worker = spawn_demucs_worker(cfg, raw_rx, proc_tx, generation);

    let mut padded = input.to_vec();
    padded.resize(padded.len() + 343_980 * 2, 0.0);

    for chunk in padded.chunks(44_100 * 2) {
        raw_tx
            .send(RawAudioChunk {
                samples: chunk.to_vec(),
                pts_ns: 0,
                generation: 0,
            })
            .unwrap();
    }
    drop(raw_tx);

    let mut out = Vec::with_capacity(input.len());
    while let Ok(msg) = proc_rx.recv() {
        out.extend_from_slice(&msg.samples);
    }
    let _ = worker.join();
    out.truncate(input.len());
    (out, t0.elapsed().as_secs_f64())
}

fn run_spectrogram_model(
    model_path: &Path,
    spec: SpectrogramModelSpec,
    provider: ExecutionProvider,
    input: &[f32],
) -> (Vec<f32>, f64) {
    let (raw_tx, raw_rx) = bounded::<RawAudioChunk>(32);
    let (proc_tx, proc_rx) = bounded::<ProcessedAudioChunk>(32);
    let generation = Arc::new(SeekGeneration::new());

    let cfg = SpectrogramSepConfig {
        model_path: model_path.to_string_lossy().to_string(),
        provider,
        spec,
    };

    let t0 = Instant::now();
    let worker = spawn_spectrogram_sep_worker(cfg, raw_rx, proc_tx, generation);

    let mut padded = input.to_vec();
    padded.resize(padded.len() + spec.window_samples() * 2, 0.0);

    for chunk in padded.chunks(44_100 * 2) {
        raw_tx
            .send(RawAudioChunk {
                samples: chunk.to_vec(),
                pts_ns: 0,
                generation: 0,
            })
            .unwrap();
    }
    drop(raw_tx);

    let mut out = Vec::with_capacity(input.len());
    while let Ok(msg) = proc_rx.recv() {
        out.extend_from_slice(&msg.samples);
    }
    let _ = worker.join();
    out.truncate(input.len());
    (out, t0.elapsed().as_secs_f64())
}

fn main() {
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = crate_dir.parent().unwrap().parent().unwrap();
    let models_dir = crate_dir.join("models");
    let target_dir = workspace_root.join("target");
    let video_path = crate_dir.join("assets/video_with_music.mp4");

    assert!(
        video_path.exists(),
        "Test video not found at {}",
        video_path.display()
    );

    println!(
        "Decoding {} (up to {}s)...",
        video_path.display(),
        MAX_EVAL_SECONDS
    );
    let raw = extract_stereo_44100(&video_path, MAX_EVAL_SECONDS);
    let duration_s = raw.len() as f64 / (TARGET_RATE as f64 * CHANNELS as f64);
    println!("Decoded {:.2}s of 44.1 kHz stereo audio.", duration_s);

    let raw_wav = target_dir.join("eval_0_original.wav");
    write_wav_f32(&raw_wav, &raw, TARGET_RATE, CHANNELS as u16);

    let ep = select_provider("HFM_BENCH_AUDIO_EP", true);
    println!("Using ExecutionProvider::{ep:?} for spectrogram models.\n");

    let mut htdemucs_ref: Option<Vec<f32>> = None;

    println!(
        "{:<22} | {:>9} | {:>14} | {:>14} | {}",
        "Model", "Wall (s)", "Min 1s RMS dB", "SNR vs Demucs", "Output WAV"
    );
    println!("{}", "-".repeat(95));
    println!(
        "{:<22} | {:>9} | {:>11.2} dB | {:>14} | {}",
        "original_mix",
        "—",
        min_1s_rms_db(&raw),
        "—",
        raw_wav.display()
    );

    let demucs_path = models_dir.join("htdemucs_ft_vocals_fp16weights.onnx");
    if demucs_path.exists() {
        let (out, secs) = run_demucs(&demucs_path, &raw);
        let wav_path = target_dir.join("eval_1_htdemucs.wav");
        write_wav_f32(&wav_path, &out, TARGET_RATE, CHANNELS as u16);
        println!(
            "{:<22} | {:>8.2}s | {:>11.2} dB | {:>14} | {}",
            "htdemucs_ft_vocals",
            secs,
            min_1s_rms_db(&out),
            "reference",
            wav_path.display()
        );
        htdemucs_ref = Some(out);
    }

    let candidates = [
        (
            "dttnet_vocals",
            "dttnet_vocals.onnx",
            "eval_2_dttnet.wav",
            SpectrogramModelSpec::dttnet(),
        ),
        (
            "kim_vocal_2",
            "Kim_Vocal_2.onnx",
            "eval_3_kim_vocal_2.wav",
            SpectrogramModelSpec::mdx_net(),
        ),
        (
            "uvr_mdx_voc_ft",
            "UVR-MDX-NET-Voc_FT.onnx",
            "eval_4_uvr_voc_ft.wav",
            SpectrogramModelSpec::mdx_net(),
        ),
    ];

    for (name, model_file, wav_file, spec) in candidates {
        let model_path = models_dir.join(model_file);
        if !model_path.exists() {
            println!("[SKIP] {name}: missing {}", model_path.display());
            continue;
        }
        let (out, secs) = run_spectrogram_model(&model_path, spec, ep.clone(), &raw);
        let wav_path = target_dir.join(wav_file);
        write_wav_f32(&wav_path, &out, TARGET_RATE, CHANNELS as u16);

        let snr_str = match &htdemucs_ref {
            Some(ref_audio) => format!("{:.2} dB", snr_db(ref_audio, &out)),
            None => "N/A".to_string(),
        };

        println!(
            "{:<22} | {:>8.2}s | {:>11.2} dB | {:>14} | {}",
            name,
            secs,
            min_1s_rms_db(&out),
            snr_str,
            wav_path.display()
        );
    }
}
