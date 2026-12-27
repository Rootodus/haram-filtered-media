use crate::coordination::SeekGeneration;
use crate::media_messages::{ProcessedAudioChunk, RawAudioChunk};
use crossbeam_channel::{Receiver, Sender};
use hfm_ml::{VocalSepConfig, VocalSepFilter};
use std::sync::Arc;
use std::thread::JoinHandle;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
pub const CALLBACK_FRAMES: usize = 1024; // samples per channel
pub const CALLBACK_SAMPLES: usize = CALLBACK_FRAMES * CHANNELS as usize;
pub const SPSC_CAPACITY: usize = 16384; // enough for ~170ms @ 48kHz

pub fn spawn_vocal_sep_worker(
    config: VocalSepConfig,
    rx: Receiver<RawAudioChunk>,
    tx: Sender<ProcessedAudioChunk>,
    generation: Arc<SeekGeneration>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("vocal-sep-worker".to_string())
        .spawn(move || {
            let mut filter = match VocalSepFilter::new(&config) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("VocalSepFilter init failed: {e}");
                    return;
                }
            };
            let mut current_gen = generation.current();
            let mut next_pts_ns: Option<u64> = None;
            let hop_ns = (filter.hop_samples() as u64 * 1_000_000_000) / 44_100;

            while let Ok(chunk) = rx.recv() {
                if chunk.generation != generation.current() {
                    filter.reset();
                    next_pts_ns = None;
                    continue;
                }
                if chunk.generation != current_gen {
                    filter.reset();
                    current_gen = chunk.generation;
                    next_pts_ns = None;
                }
                if next_pts_ns.is_none() {
                    next_pts_ns = Some(chunk.pts_ns);
                }
                if let Ok(hops) = filter.push_samples(&chunk.samples) {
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
            }
        })
        .expect("Failed to spawn vocal-sep-worker")
}
