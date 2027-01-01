//! Dedicated background worker threads owning ML models exclusively (zero locks).

use std::path::PathBuf;
use std::thread;

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender, bounded, select_biased};
use hfm_ml::text::BartDetoxFilter;
use hfm_ml::vision::PeopleSegFilter;
use hfm_ml::{SessionConfig, TextFilter};
use tokio::sync::oneshot;

/// High-priority video frame job (in-place RGBA blackout for `/ws/media`).
pub struct VideoFrameJob {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub reply: oneshot::Sender<Result<Vec<u8>>>,
}

/// Normal-priority webpage image job (person coverage check for `/ws/image`).
pub struct ImageClassJob {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub reply: oneshot::Sender<Result<f32>>,
}

/// Handle to the single Vision worker thread.
/// Dropping this struct closes both channels and terminates the worker, freeing RAM/VRAM.
#[derive(Clone)]
pub struct VisionWorker {
    pub video_tx: Sender<VideoFrameJob>,
    pub image_tx: Sender<ImageClassJob>,
}

impl VisionWorker {
    /// Spawn a dedicated OS thread that loads `PeopleSegFilter` and processes
    /// high-priority video frames ahead of normal-priority webpage images.
    pub async fn spawn(model_path: PathBuf, session_cfg: Option<SessionConfig>) -> Result<Self> {
        let (video_tx, video_rx): (Sender<VideoFrameJob>, Receiver<VideoFrameJob>) = bounded(8);
        let (image_tx, image_rx): (Sender<ImageClassJob>, Receiver<ImageClassJob>) = bounded(32);
        let (init_tx, init_rx) = oneshot::channel::<Result<()>>();

        thread::Builder::new()
            .name("hfm-vision-worker".to_string())
            .spawn(move || {
                let path_str = model_path.to_string_lossy();
                let filter = match PeopleSegFilter::new(&path_str, session_cfg) {
                    Ok(f) => {
                        let _ = init_tx.send(Ok(()));
                        f
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };

                loop {
                    select_biased! {
                        recv(video_rx) -> msg => match msg {
                            Ok(mut job) => {
                                use hfm_ml::VideoFilter;
                                let res = filter
                                    .filter_frame(&mut job.rgba, job.width, job.height)
                                    .map(|()| job.rgba);
                                let _ = job.reply.send(res);
                            }
                            Err(_) if image_rx.is_empty() => break,
                            Err(_) => {}
                        },
                        recv(image_rx) -> msg => match msg {
                            Ok(job) => {
                                let res = filter.person_coverage_ratio(&job.rgba, job.width, job.height);
                                let _ = job.reply.send(res);
                            }
                            Err(_) if video_rx.is_empty() => break,
                            Err(_) => {}
                        },
                    }
                }
            })
            .map_err(|e| anyhow!("Failed to spawn vision worker thread: {e}"))?;

        init_rx
            .await
            .map_err(|_| anyhow!("Vision worker exited during initialization"))??;

        Ok(Self { video_tx, image_tx })
    }
}

/// Text detoxification job for `/ws/text`.
pub struct TextFilterJob {
    pub text: String,
    pub reply: oneshot::Sender<Result<String>>,
}

/// Handle to the dedicated Text worker thread.
#[derive(Clone)]
pub struct TextWorker {
    pub tx: Sender<TextFilterJob>,
}

impl TextWorker {
    pub async fn spawn(model_dir: PathBuf, banned_words: Vec<String>) -> Result<Self> {
        let (tx, rx) = bounded::<TextFilterJob>(32);
        let (init_tx, init_rx) = oneshot::channel::<Result<()>>();

        thread::Builder::new()
            .name("hfm-text-worker".to_string())
            .spawn(move || {
                let mut filter = match BartDetoxFilter::new(&model_dir, banned_words, 128, 2, 2) {
                    Ok(f) => {
                        let _ = init_tx.send(Ok(()));
                        f
                    }
                    Err(e) => {
                        let _ = init_tx.send(Err(anyhow!("Failed to load text model: {e}")));
                        return;
                    }
                };

                while let Ok(job) = rx.recv() {
                    let res = filter.filter_text(&job.text);
                    let _ = job.reply.send(res);
                }
            })
            .map_err(|e| anyhow!("Failed to spawn text worker thread: {e}"))?;

        init_rx
            .await
            .map_err(|_| anyhow!("Text worker exited during initialization"))??;

        Ok(Self { tx })
    }

    /// Spawn a worker around any `TextFilter` implementation (used in integration tests).
    pub fn from_filter<F: TextFilter + 'static>(mut filter: F) -> Self {
        let (tx, rx) = bounded::<TextFilterJob>(32);
        thread::Builder::new()
            .name("hfm-text-worker-custom".to_string())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let res = filter.filter_text(&job.text);
                    let _ = job.reply.send(res);
                }
            })
            .expect("Failed to spawn custom text worker thread");
        Self { tx }
    }
}
