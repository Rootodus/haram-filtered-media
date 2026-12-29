use crate::coordination::SeekGeneration;
use crate::media_messages::{ProcessedAudioChunk, RawAudioChunk};
use crossbeam_channel::{Receiver, Sender};
use hfm_ml::{VocalSepConfig, VocalSepFilter};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

pub const SAMPLE_RATE: u32 = 44_100;
pub const CHANNELS: u16 = 2;
pub const CALLBACK_FRAMES: usize = 1024; // samples per channel
pub const CALLBACK_SAMPLES: usize = CALLBACK_FRAMES * CHANNELS as usize;
pub const SPSC_CAPACITY: usize = 16384; // enough for ~170ms @ 48kHz

pub fn spawn_audio_worker(
    config: Option<VocalSepConfig>,
    enabled: Arc<AtomicBool>,
    rx: Receiver<RawAudioChunk>,
    tx: Sender<ProcessedAudioChunk>,
    generation: Arc<SeekGeneration>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("vocal-sep-worker".to_string())
        .spawn(move || {
            let mut filter: Option<VocalSepFilter> = None;
            let mut current_gen = generation.current();
            let mut next_pts_ns: Option<u64> = None;

            while let Ok(chunk) = rx.recv() {
                if chunk.generation != generation.current() {
                    if let Some(f) = filter.as_mut() {
                        f.reset();
                    }
                    next_pts_ns = None;
                    continue;
                }
                if chunk.generation != current_gen {
                    if let Some(f) = filter.as_mut() {
                        f.reset();
                    }
                    current_gen = chunk.generation;
                    next_pts_ns = None;
                }

                let want_filter = enabled.load(Ordering::Acquire);
                if want_filter && filter.is_none() {
                    if let Some(ref cfg) = config {
                        match VocalSepFilter::new(cfg) {
                            Ok(f) => filter = Some(f),
                            Err(e) => eprintln!("VocalSepFilter init failed: {e}"),
                        }
                    }
                } else if !want_filter && let Some(f) = filter.as_mut() {
                    f.reset();
                    next_pts_ns = None;
                }

                if want_filter && let Some(f) = filter.as_mut() {
                    let hop_ns = (f.hop_samples() as u64 * 1_000_000_000) / SAMPLE_RATE as u64;
                    if next_pts_ns.is_none() {
                        next_pts_ns = Some(chunk.pts_ns);
                    }
                    if let Ok(hops) = f.push_samples(&chunk.samples) {
                        for samples in hops {
                            let pts_ns = next_pts_ns.unwrap_or(0);
                            next_pts_ns = Some(pts_ns + hop_ns);
                            if tx
                                .send(ProcessedAudioChunk {
                                    samples,
                                    pts_ns,
                                    generation: chunk.generation,
                                })
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                } else if tx
                    .send(ProcessedAudioChunk {
                        samples: chunk.samples,
                        pts_ns: chunk.pts_ns,
                        generation: chunk.generation,
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .expect("Failed to spawn vocal-sep-worker")
}

pub fn spawn_vocal_sep_worker(
    config: VocalSepConfig,
    rx: Receiver<RawAudioChunk>,
    tx: Sender<ProcessedAudioChunk>,
    generation: Arc<SeekGeneration>,
) -> JoinHandle<()> {
    spawn_audio_worker(
        Some(config),
        Arc::new(AtomicBool::new(true)),
        rx,
        tx,
        generation,
    )
}

/// Very simple linear resampler for interleaved audio.
pub fn resample_interleaved(
    input: &[f32],
    src_rate: u32,
    dst_rate: u32,
    channels: usize,
) -> Vec<f32> {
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
            let val = a as f64 * (1.0 - frac) + b as f64 * frac;
            output.push(val as f32);
        }
    }

    output
}
