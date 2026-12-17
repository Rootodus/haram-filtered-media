//! Manages the media pipeline: media source, pumps, and controller.

use crate::audio_output::spawn_audio_output;
use crate::config::*;
use crate::media_source::MediaSource;
use crate::oxide_source::OxideSource;
use crossbeam_channel::{Receiver, Sender, bounded};
use hfm_core::coordination::{AudioClock, BufferingFlag, PlaybackState, SeekGeneration};
use hfm_core::media_messages::{ProcessedAudioChunk, RawAudioChunk, RawVideoFrame};
use hfm_core::ml::{DemucsConfig, PeopleSegFilter, spawn_demucs_worker};
use hfm_core::ml::{ExecutionProvider, SessionConfig};
use hfm_core::pipeline::{FrameSource, PipelineController, PullOutcome, SeekDelta};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Resolve the path to a model file.
/// First checks the current working directory (expected to be the root of the distribution).
/// Then checks the executable's parent directory with `../models/`.
/// Finally falls back to the development path.
fn resolve_model_path(filename: &str) -> PathBuf {
    // 1. Check current working directory (the launcher sets this to the dist root).
    if let Ok(cwd) = std::env::current_dir() {
        let model_path = cwd.join("models").join(filename);
        if model_path.exists() {
            return model_path;
        }
    }

    // 2. Check relative to the executable's parent (core binary is in lib/).
    if let Ok(exe_path) = std::env::current_exe() {
        let exe_dir = exe_path.parent().unwrap();
        // Core is in lib/, so models are at ../models/.
        let model_path = exe_dir.join("../models").join(filename);
        if model_path.exists() {
            return model_path;
        }
        // Also check ./models/ (if the executable is in the root).
        let model_path = exe_dir.join("models").join(filename);
        if model_path.exists() {
            return model_path;
        }
    }

    // 3. Fallback to development path.

    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../hfm-core/models")
        .join(filename)
}

/// Adapter that turns `Receiver<RawVideoFrame>` into `hfm_core::FrameSource`.
pub struct ChannelVideoSource {
    rx: Receiver<RawVideoFrame>,
    generation: Arc<SeekGeneration>,
    source_eos: Arc<AtomicBool>,
}

impl FrameSource for ChannelVideoSource {
    fn try_pull_frame(&mut self, timeout: Duration) -> PullOutcome {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(remaining) {
                Ok(msg) => {
                    if msg.generation != self.generation.current() {
                        continue; // Discard stale pre-seek frame immediately
                    }
                    return PullOutcome::Frame(msg.data, msg.pts_ns);
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    if self.source_eos.load(Ordering::Acquire) {
                        return PullOutcome::Eos;
                    } else {
                        return PullOutcome::Empty;
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return PullOutcome::Eos,
            }
        }
    }

    fn seek(&mut self, _delta_ns: i64) -> Result<(), String> {
        Ok(())
    }
}

enum SourceCommand {
    Pause,
    Resume,
    Seek(SeekDelta),
    Stop,
}

fn spawn_media_pump(
    mut source: Box<dyn MediaSource>,
    cmd_rx: Receiver<SourceCommand>,
    video_tx: Sender<RawVideoFrame>,
    audio_tx: Sender<RawAudioChunk>,
    generation: Arc<SeekGeneration>,
    state: Arc<AtomicU8>,
    running: Arc<AtomicBool>,
    source_eos: Arc<AtomicBool>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("media-pump".to_string())
        .spawn(move || {
            while running.load(Ordering::Acquire) {
                while let Ok(cmd) = cmd_rx.try_recv() {
                    match cmd {
                        SourceCommand::Pause => {
                            let _ = source.pause();
                        }
                        SourceCommand::Resume => {
                            let _ = source.resume();
                        }
                        SourceCommand::Seek(delta) => {
                            let is_playing =
                                state.load(Ordering::Acquire) == PlaybackState::Playing as u8;
                            if is_playing {
                                let _ = source.pause();
                            }
                            let _ = source.seek(delta.to_i64());
                            if is_playing {
                                let _ = source.resume();
                            }
                        }
                        SourceCommand::Stop => return,
                    }
                }

                if !video_tx.is_full() {
                    let pull_gen = generation.current();
                    if let Some((data, pts_ns)) =
                        source.try_pull_video_frame(Duration::from_millis(1))
                        && generation.current() == pull_gen
                    {
                        let msg = RawVideoFrame {
                            data,
                            pts_ns,
                            generation: pull_gen,
                        };
                        if video_tx.send(msg).is_err() {
                            break;
                        }
                    }
                }

                let pull_gen = generation.current();
                if let Some((samples, pts_ns)) =
                    source.try_pull_audio_frame(Duration::from_millis(1))
                    && generation.current() == pull_gen
                {
                    let msg = RawAudioChunk {
                        samples,
                        pts_ns,
                        generation: pull_gen,
                    };
                    if audio_tx.send(msg).is_err() {
                        break;
                    }
                }

                source_eos.store(source.is_audio_eos(), Ordering::Release);
                if source.is_video_eos() && source.is_audio_eos() {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        })
        .expect("Failed to spawn media pump")
}

/// Audio passthrough: converts raw audio chunks to processed chunks without modification.
pub fn spawn_audio_passthrough(
    raw_rx: Receiver<RawAudioChunk>,
    processed_tx: Sender<ProcessedAudioChunk>,
    generation: Arc<SeekGeneration>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("audio-passthrough".to_string())
        .spawn(move || {
            while let Ok(chunk) = raw_rx.recv() {
                if chunk.generation != generation.current() {
                    continue; // stale
                }
                let processed = ProcessedAudioChunk {
                    samples: chunk.samples,
                    pts_ns: chunk.pts_ns,
                    generation: chunk.generation,
                };
                if processed_tx.send(processed).is_err() {
                    break;
                }
            }
        })
        .expect("Failed to spawn audio passthrough")
}

/// Manages the entire media pipeline.
pub struct PipelineManager {
    source_cmd_tx: Option<Sender<SourceCommand>>,
    media_pump: Option<thread::JoinHandle<()>>,
    pipeline: Option<PipelineController>,
    audio_processor: Option<thread::JoinHandle<()>>,
    audio_output: Option<thread::JoinHandle<()>>,
    pub has_audio: bool,

    generation: Arc<SeekGeneration>,
    audio_clock: Arc<AudioClock>,
    buffering: Arc<BufferingFlag>,
    audio_clear_requested: Arc<AtomicBool>,
    volume_atomic: Arc<AtomicU8>,
    pump_running: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    source_eos: Arc<AtomicBool>,
}

impl PipelineManager {
    pub fn new(
        generation: Arc<SeekGeneration>,
        audio_clock: Arc<AudioClock>,
        buffering: Arc<BufferingFlag>,
        audio_clear_requested: Arc<AtomicBool>,
        volume_atomic: Arc<AtomicU8>,
        state: Arc<AtomicU8>,
    ) -> Self {
        Self {
            source_cmd_tx: None,
            media_pump: None,
            pipeline: None,
            audio_processor: None,
            audio_output: None,
            has_audio: false,
            generation,
            audio_clock,
            buffering,
            audio_clear_requested,
            volume_atomic,
            pump_running: Arc::new(AtomicBool::new(true)),
            state,
            source_eos: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Build a SessionConfig for the video model (PPHumanSeg) based on the selected backend.
    fn build_video_config(&self, backend: crate::gui::Backend) -> SessionConfig {
        let mut config = SessionConfig::video_default();
        config.provider = match backend {
            crate::gui::Backend::Cpu => ExecutionProvider::Cpu,
            crate::gui::Backend::DirectML => {
                #[cfg(target_os = "windows")]
                {
                    ExecutionProvider::DirectML
                }
                #[cfg(not(target_os = "windows"))]
                {
                    eprintln!("DirectML is not supported on this platform. Falling back to CPU.");
                    ExecutionProvider::Cpu
                }
            }
            crate::gui::Backend::OpenVINO => {
                #[cfg(any(target_os = "linux", target_os = "windows"))]
                {
                    ExecutionProvider::OpenVINO {
                        device: "GPU".to_string(),
                    }
                }
                #[cfg(not(any(target_os = "linux", target_os = "windows")))]
                {
                    eprintln!(
                        "OpenVINO is only supported on Linux and Windows. Falling back to CPU."
                    );
                    ExecutionProvider::Cpu
                }
            }
            crate::gui::Backend::CoreML => {
                #[cfg(target_vendor = "apple")]
                {
                    ExecutionProvider::CoreML
                }
                #[cfg(not(target_vendor = "apple"))]
                {
                    eprintln!("CoreML is only supported on Apple platforms. Falling back to CPU.");
                    ExecutionProvider::Cpu
                }
            }
        };
        config
    }

    /// Build a DemucsConfig for the audio model (HT-Demucs) based on the selected backend.
    fn build_audio_config(&self, backend: crate::gui::Backend) -> DemucsConfig {
        let audio_model_path = resolve_model_path("htdemucs_ft_vocals_fp16weights.onnx");
        let audio_model_path = audio_model_path.to_string_lossy().to_string();
        let provider = match backend {
            crate::gui::Backend::Cpu => ExecutionProvider::Cpu,
            crate::gui::Backend::DirectML => {
                #[cfg(target_os = "windows")]
                {
                    ExecutionProvider::DirectML
                }
                #[cfg(not(target_os = "windows"))]
                {
                    eprintln!("DirectML not supported; falling back to CPU.");
                    ExecutionProvider::Cpu
                }
            }
            crate::gui::Backend::OpenVINO => {
                #[cfg(any(target_os = "windows", target_os = "linux"))]
                {
                    ExecutionProvider::OpenVINO {
                        device: "GPU".to_string(),
                    }
                }
                #[cfg(not(any(target_os = "windows", target_os = "linux")))]
                {
                    eprintln!("OpenVINO not supported; falling back to CPU.");
                    ExecutionProvider::Cpu
                }
            }
            crate::gui::Backend::CoreML => {
                #[cfg(target_vendor = "apple")]
                {
                    ExecutionProvider::CoreML
                }
                #[cfg(not(target_vendor = "apple"))]
                {
                    eprintln!("CoreML not supported; falling back to CPU.");
                    ExecutionProvider::Cpu
                }
            }
        };
        DemucsConfig {
            model_path: audio_model_path,
            provider,
            window_size: WINDOW_SAMPLES,
        }
    }

    /// Stops all running pipeline threads, joins handles, and resets audio clocks.
    pub fn stop(&mut self) {
        // Signal pump threads to stop spinning on try_pull / empty sleep loops
        self.pump_running.store(false, Ordering::Release);
        self.source_eos.store(false, Ordering::Release);

        // Shutdown the pipeline controller first
        if let Some(mut controller) = self.pipeline.take() {
            controller.shutdown();
        }

        self.state
            .store(PlaybackState::Stopped.into(), Ordering::Release);

        // Safely join all pump, processing, and output worker threads
        if let Some(tx) = self.source_cmd_tx.take() {
            let _ = tx.send(SourceCommand::Stop);
        }
        if let Some(handle) = self.media_pump.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.audio_processor.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.audio_output.take() {
            let _ = handle.join();
        }

        self.has_audio = false;
        self.buffering.set(true);
        self.audio_clock.reset();
        self.audio_clear_requested.store(true, Ordering::SeqCst);
    }

    pub fn restart(
        &mut self,
        video_path: PathBuf,
        video_backend: crate::gui::Backend,
        audio_backend: crate::gui::Backend,
        filter_enabled: bool,
        audio_enabled: bool,
    ) -> Result<u64, String> {
        self.stop();

        self.state
            .store(PlaybackState::Paused.into(), Ordering::Release);
        self.pump_running.store(true, Ordering::Release);
        self.source_eos.store(false, Ordering::Release);

        // 1. Create media source and query duration + audio presence BEFORE moving it into media-pump
        let path_str = video_path.to_string_lossy();
        let source: Box<dyn MediaSource> = Box::new(
            OxideSource::new(&path_str)
                .map_err(|e| format!("Failed to create OxideAV source: {}", e))?,
        );
        let duration = source.duration_ns().unwrap_or(0);
        let has_audio = source.has_audio();

        // 2. Spawn single-owner media-pump thread
        let (video_tx, video_rx) = bounded(4);
        let (raw_audio_tx, raw_audio_rx) = bounded(128);
        let (source_cmd_tx, source_cmd_rx) = bounded(32);

        self.media_pump = Some(spawn_media_pump(
            source,
            source_cmd_rx,
            video_tx,
            raw_audio_tx,
            self.generation.clone(),
            self.state.clone(),
            self.pump_running.clone(),
            self.source_eos.clone(),
        ));
        self.source_cmd_tx = Some(source_cmd_tx);

        // 3. Video pipeline
        let video_source = ChannelVideoSource {
            rx: video_rx,
            generation: self.generation.clone(),
            source_eos: self.source_eos.clone(),
        };
        let model = if filter_enabled {
            let video_model_path = resolve_model_path("human_segmentation_pphumanseg_2023mar.onnx");
            let video_config = self.build_video_config(video_backend);
            Some(
                PeopleSegFilter::new(&video_model_path.to_string_lossy(), Some(video_config))
                    .map_err(|e| format!("Failed to load video model: {}", e))?,
            )
        } else {
            None
        };

        let mut pipeline = PipelineController::new(
            Box::new(video_source),
            model,
            self.generation.clone(),
            filter_enabled,
            self.state.clone(),
        );
        pipeline.start();
        self.pipeline = Some(pipeline);
        self.state
            .store(PlaybackState::Playing.into(), Ordering::Release);

        // 4. Audio pipeline (Demucs ML or passthrough)
        let (processed_audio_tx, processed_audio_rx) = bounded(128);
        self.audio_processor = Some(if audio_enabled {
            let audio_config = self.build_audio_config(audio_backend);
            spawn_demucs_worker(
                audio_config,
                raw_audio_rx,
                processed_audio_tx,
                self.generation.clone(),
            )
        } else {
            spawn_audio_passthrough(raw_audio_rx, processed_audio_tx, self.generation.clone())
        });

        self.audio_output = Some(spawn_audio_output(
            processed_audio_rx,
            self.audio_clock.clone(),
            self.buffering.clone(),
            self.generation.clone(),
            self.audio_clear_requested.clone(),
            SAMPLE_RATE,
            CHANNELS,
            self.volume_atomic.clone(),
            self.state.clone(),
        ));
        self.has_audio = has_audio;

        Ok(duration)
    }

    /// Pause playback.
    pub fn pause_playback(&mut self) -> Result<(), String> {
        self.state
            .store(PlaybackState::Paused.into(), Ordering::Release);
        self.source_cmd_tx
            .as_ref()
            .ok_or_else(|| "No media source".to_string())?
            .send(SourceCommand::Pause)
            .map_err(|e| format!("Pause failed: {}", e))
    }

    /// Resume playback.
    pub fn resume_playback(&mut self) -> Result<(), String> {
        self.state
            .store(PlaybackState::Playing.into(), Ordering::Release);
        self.source_cmd_tx
            .as_ref()
            .ok_or_else(|| "No media source".to_string())?
            .send(SourceCommand::Resume)
            .map_err(|e| format!("Resume failed: {}", e))
    }

    /// Flush buffers, bump generation, and send a seek command to the media pump.
    pub fn seek(&mut self, delta: SeekDelta) -> Result<(), String> {
        self.source_eos.store(false, Ordering::Release);
        if let Some(pipeline) = self.pipeline.as_ref() {
            pipeline.flush_for_seek();
        }
        self.source_cmd_tx
            .as_ref()
            .ok_or_else(|| "No media source".to_string())?
            .send(SourceCommand::Seek(delta))
            .map_err(|e| format!("Seek failed: {}", e))
    }

    /// Get the next video frame PTS (without popping).
    pub fn peek_video_pts(&self) -> Option<u64> {
        self.pipeline.as_ref().and_then(|p| p.peek_video_pts())
    }

    /// Pop the next processed video frame.
    pub fn pop_processed_frame(&mut self) -> Option<hfm_core::VideoFrame> {
        self.pipeline.as_mut().and_then(|p| p.pop_processed_frame())
    }

    /// Check if buffering.
    pub fn is_buffering(&self) -> bool {
        self.buffering.is_buffering()
    }

    pub fn is_source_eos(&self) -> bool {
        self.source_eos.load(Ordering::Acquire)
    }

    pub fn is_video_eos(&self) -> bool {
        self.pipeline.as_ref().is_some_and(|p| p.is_video_eos())
    }
}
