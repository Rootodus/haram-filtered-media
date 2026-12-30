//! Headless media playback session orchestrating demuxing, ML filtering,
//! A/V sync, seek generation management, and wall-clock EOS fallback.

use crate::audio::{SAMPLE_RATE, spawn_audio_worker};
use crate::buffer::VideoFrame;
use crate::coordination::{AudioClock, BufferingFlag, PlaybackState, SeekGeneration};
use crate::media_messages::{ProcessedAudioChunk, RawAudioChunk, RawVideoFrame};
use crate::media_source::MediaSource;
use crate::pipeline::{
    FrameSource, PipelineController, PullOutcome, SeekDelta, VideoFrameProcessor,
};
use crate::pts_offset::SyncState;
use crossbeam_channel::{Receiver, Sender, bounded};
use hfm_ml::VocalSepConfig;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Lead threshold in nanoseconds: hold video frames more than 50 ms ahead of the clock.
const VIDEO_EARLY_THRESHOLD_NS: u64 = 50_000_000;

struct ChannelVideoSource {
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
                        continue;
                    }
                    return PullOutcome::Frame(msg.data, msg.pts_ns);
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    if self.source_eos.load(Ordering::Acquire) {
                        return PullOutcome::Eos;
                    }
                    return PullOutcome::Empty;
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
    source_video_eos: Arc<AtomicBool>,
    source_audio_eos: Arc<AtomicBool>,
    preview_needed: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name("media-pump".to_string())
        .spawn(move || {
            while running.load(Ordering::Acquire) {
                while let Ok(cmd) = cmd_rx.try_recv() {
                    match cmd {
                        SourceCommand::Seek(delta) => {
                            let _ = source.seek(delta.to_i64());
                            source_video_eos.store(false, Ordering::Release);
                            if state.load(Ordering::Acquire) == PlaybackState::Paused as u8 {
                                preview_needed.store(true, Ordering::Release);
                            }
                        }
                        SourceCommand::Stop => return,
                    }
                }

                let is_playing = state.load(Ordering::Acquire) == PlaybackState::Playing as u8;
                let want_preview = !is_playing && preview_needed.load(Ordering::Acquire);

                // Rule 3 & 5 (SEMANTICS.md): stop pulling when paused unless a seek preview is requested.
                if !is_playing && !want_preview {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }

                if !video_tx.is_full() {
                    let pull_gen = generation.current();
                    if let Some((data, pts_ns)) = source.pull_video_frame()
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
                        if want_preview {
                            preview_needed.store(false, Ordering::Release);
                        }
                    }
                }

                if is_playing && !audio_tx.is_full() {
                    let pull_gen = generation.current();
                    if let Some((samples, pts_ns)) = source.pull_audio_frame()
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
                }

                source_video_eos.store(source.is_video_eos(), Ordering::Release);
                source_audio_eos.store(source.is_audio_eos(), Ordering::Release);
                if source.is_video_eos() && source.is_audio_eos() {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        })
        .expect("Failed to spawn media-pump")
}

/// Configuration for starting a `MediaSession`.
pub struct MediaSessionConfig {
    pub video_processor: Option<Arc<dyn VideoFrameProcessor>>,
    pub audio_config: Option<VocalSepConfig>,
    pub video_filter_enabled: bool,
    pub audio_filter_enabled: bool,
}

/// Headless media playback session serving filtered video frames and PCM audio chunks.
pub struct MediaSession {
    source_cmd_tx: Option<Sender<SourceCommand>>,
    media_pump: Option<JoinHandle<()>>,
    pipeline: Option<PipelineController>,
    audio_worker: Option<JoinHandle<()>>,
    processed_audio_rx: Receiver<ProcessedAudioChunk>,

    duration_ns: u64,
    has_audio: bool,

    generation: Arc<SeekGeneration>,
    audio_clock: Arc<AudioClock>,
    buffering: Arc<BufferingFlag>,
    state: Arc<AtomicU8>,
    pump_running: Arc<AtomicBool>,
    source_audio_eos: Arc<AtomicBool>,

    video_filter_enabled: Arc<AtomicBool>,
    audio_filter_enabled: Arc<AtomicBool>,

    sync_state: SyncState,
    /// Monotonic wall-clock fallback `(anchored_at, base_pts_ns)` used when:
    /// 1) `has_audio == false`, or
    /// 2) `has_audio == true` and audio reaches EOS before video (prevents trailing speed-up).
    wall_anchor: Option<(Instant, u64)>,
    paused_wall_ns: u64,
    audio_enqueued_frames: AtomicU64,
    audio_played_frames: AtomicU64,
}

impl MediaSession {
    pub fn start(source: Box<dyn MediaSource>, cfg: MediaSessionConfig) -> Self {
        let duration_ns = source.duration_ns().unwrap_or(0);
        let has_audio = source.has_audio();

        let generation = Arc::new(SeekGeneration::new());
        let audio_clock = Arc::new(AudioClock::new());
        let buffering = Arc::new(BufferingFlag::new(true));
        let state = Arc::new(AtomicU8::new(PlaybackState::Playing.into()));
        let pump_running = Arc::new(AtomicBool::new(true));
        let video_filter_enabled = Arc::new(AtomicBool::new(cfg.video_filter_enabled));
        let audio_filter_enabled = Arc::new(AtomicBool::new(cfg.audio_filter_enabled));
        let source_video_eos = Arc::new(AtomicBool::new(false));
        let source_audio_eos = Arc::new(AtomicBool::new(!has_audio));
        let preview_needed = Arc::new(AtomicBool::new(false));

        let (video_tx, video_rx) = bounded(4);
        let (raw_audio_tx, raw_audio_rx) = bounded(128);
        let (source_cmd_tx, source_cmd_rx) = bounded(32);

        let media_pump = spawn_media_pump(
            source,
            source_cmd_rx,
            video_tx,
            raw_audio_tx,
            generation.clone(),
            state.clone(),
            pump_running.clone(),
            source_video_eos.clone(),
            source_audio_eos.clone(),
            preview_needed.clone(),
        );

        let video_source = ChannelVideoSource {
            rx: video_rx,
            generation: generation.clone(),
            source_eos: source_video_eos,
        };

        let mut pipeline = PipelineController::new(
            Box::new(video_source),
            cfg.video_processor,
            generation.clone(),
            video_filter_enabled.clone(),
            state.clone(),
        );
        pipeline.start();

        let (processed_audio_tx, processed_audio_rx) = bounded(128);
        let audio_worker = spawn_audio_worker(
            cfg.audio_config,
            audio_filter_enabled.clone(),
            raw_audio_rx,
            processed_audio_tx,
            generation.clone(),
        );

        let wall_anchor = if !has_audio {
            Some((Instant::now(), 0))
        } else {
            None
        };

        Self {
            source_cmd_tx: Some(source_cmd_tx),
            media_pump: Some(media_pump),
            pipeline: Some(pipeline),
            audio_worker: Some(audio_worker),
            processed_audio_rx,
            duration_ns,
            has_audio,
            generation,
            audio_clock,
            buffering,
            state,
            pump_running,
            source_audio_eos,
            video_filter_enabled,
            audio_filter_enabled,
            sync_state: SyncState::new(),
            wall_anchor,
            paused_wall_ns: 0,
            audio_enqueued_frames: AtomicU64::new(0),
            audio_played_frames: AtomicU64::new(0),
        }
    }

    pub fn duration_ns(&self) -> u64 {
        self.duration_ns
    }

    pub fn has_audio(&self) -> bool {
        self.has_audio
    }

    pub fn playback_state(&self) -> PlaybackState {
        PlaybackState::try_from(self.state.load(Ordering::Acquire))
            .unwrap_or(PlaybackState::Stopped)
    }

    pub fn is_buffering(&self) -> bool {
        self.buffering.is_buffering()
    }

    pub fn set_buffering(&self, value: bool) {
        self.buffering.set(value);
    }

    pub fn play(&mut self) {
        if self.playback_state() == PlaybackState::Playing {
            return;
        }
        self.state
            .store(PlaybackState::Playing.into(), Ordering::Release);
        if !self.has_audio || self.is_audio_eos() {
            self.wall_anchor = Some((Instant::now(), self.paused_wall_ns));
        }
    }

    pub fn pause(&mut self) {
        if self.playback_state() != PlaybackState::Playing {
            return;
        }
        self.paused_wall_ns = self.current_clock_ns();
        self.wall_anchor = None;
        self.state
            .store(PlaybackState::Paused.into(), Ordering::Release);
    }

    pub fn seek(&mut self, delta: SeekDelta) -> Result<(), String> {
        let before_ns = self.current_clock_ns();
        let raw_target = (before_ns as i64).saturating_add(delta.to_i64());
        let clamped_target = if self.duration_ns > 0 {
            raw_target.clamp(0, self.duration_ns as i64) as u64
        } else {
            raw_target.max(0) as u64
        };

        self.buffering.set(true);
        self.source_audio_eos
            .store(!self.has_audio, Ordering::Release);
        self.sync_state.reset();
        self.audio_clock.seek_to(0);
        self.paused_wall_ns = clamped_target;
        self.audio_enqueued_frames.store(0, Ordering::Release);
        self.audio_played_frames.store(0, Ordering::Release);

        if !self.has_audio && self.playback_state() == PlaybackState::Playing {
            self.wall_anchor = Some((Instant::now(), clamped_target));
        } else {
            self.wall_anchor = None;
        }

        if let Some(pipeline) = self.pipeline.as_ref() {
            pipeline.flush_for_seek();
        }

        self.source_cmd_tx
            .as_ref()
            .ok_or_else(|| "Media session stopped".to_string())?
            .send(SourceCommand::Seek(delta))
            .map_err(|e| format!("Seek command failed: {e}"))
    }

    pub fn set_video_filter_enabled(&self, enabled: bool) {
        self.video_filter_enabled.store(enabled, Ordering::Release);
    }

    pub fn set_audio_filter_enabled(&self, enabled: bool) {
        self.audio_filter_enabled.store(enabled, Ordering::Release);
    }

    /// Advance the master audio clock when the client reports played audio frames.
    pub fn report_audio_played(&self, frames: usize) {
        self.audio_played_frames
            .fetch_add(frames as u64, Ordering::AcqRel);
        self.audio_clock.advance_by_frames(frames, SAMPLE_RATE);
    }

    /// Current playback position in nanoseconds (audio-driven, with monotonic
    /// wall-clock fallback when audio is absent or hits EOS before video).
    pub fn current_clock_ns(&mut self) -> u64 {
        let raw_ns = if self.playback_state() != PlaybackState::Playing {
            if self.has_audio && self.audio_clock.is_initialized() {
                self.audio_clock.now_ns()
            } else {
                self.paused_wall_ns
            }
        } else if self.has_audio && !self.is_audio_eos() {
            if self.audio_clock.is_initialized() {
                self.audio_clock.now_ns()
            } else {
                self.paused_wall_ns
            }
        } else {
            let (started, base_ns) = match self.wall_anchor {
                Some(anchor) => anchor,
                None => {
                    let base = if self.has_audio && self.audio_clock.is_initialized() {
                        self.audio_clock.now_ns()
                    } else {
                        self.paused_wall_ns
                    };
                    let anchor = (Instant::now(), base);
                    tracing::debug!(
                        base_ms = base / 1_000_000,
                        audio_clock_ms = self.audio_clock.now_ns() / 1_000_000,
                        audio_eos = self.is_audio_eos(),
                        video_eos = self.is_video_eos(),
                        "Anchored wall-clock fallback"
                    );
                    self.wall_anchor = Some(anchor);
                    anchor
                }
            };
            base_ns.saturating_add(started.elapsed().as_nanos() as u64)
        };

        if self.duration_ns > 0 {
            raw_ns.min(self.duration_ns)
        } else {
            raw_ns
        }
    }

    /// Pull the next processed stereo PCM chunk ready for streaming to the client.
    pub fn poll_audio_chunk(&self) -> Option<ProcessedAudioChunk> {
        let cur_gen = self.generation.current();
        while let Ok(chunk) = self.processed_audio_rx.try_recv() {
            if chunk.generation != cur_gen {
                continue;
            }
            if !self.audio_clock.is_initialized() {
                self.audio_clock.set_base_pts(chunk.pts_ns);
            }
            self.audio_enqueued_frames
                .fetch_add((chunk.samples.len() / 2) as u64, Ordering::AcqRel);
            self.buffering.set(false);
            return Some(chunk);
        }
        None
    }

    /// Return the next processed video frame if it is due according to A/V sync rules.
    pub fn poll_video_frame(&mut self) -> Option<VideoFrame> {
        let front_pts = self.pipeline.as_ref()?.peek_video_pts()?;
        self.buffering.set(false);
        if self.playback_state() == PlaybackState::Paused {
            return self.pipeline.as_mut()?.pop_processed_frame();
        }

        let clock_ns = self.current_clock_ns();
        let adjusted_pts = self.sync_state.adjust_pts(front_pts, clock_ns);

        let at_end = self.duration_ns > 0 && clock_ns >= self.duration_ns;
        if !at_end && adjusted_pts > clock_ns.saturating_add(VIDEO_EARLY_THRESHOLD_NS) as i64 {
            return None;
        }

        self.pipeline.as_mut()?.pop_processed_frame()
    }

    pub fn is_audio_eos(&self) -> bool {
        if !self.has_audio {
            return true;
        }
        let demux_done =
            self.source_audio_eos.load(Ordering::Acquire) && self.processed_audio_rx.is_empty();
        if !demux_done {
            return false;
        }
        let enqueued = self.audio_enqueued_frames.load(Ordering::Acquire);
        let played = self.audio_played_frames.load(Ordering::Acquire);
        played.saturating_add(2048) >= enqueued
    }

    pub fn is_video_eos(&self) -> bool {
        self.pipeline.as_ref().is_some_and(|p| p.is_video_eos())
    }

    pub fn is_eos(&self) -> bool {
        self.is_video_eos() && self.is_audio_eos()
    }

    pub fn stop(&mut self) {
        self.pump_running.store(false, Ordering::Release);
        self.state
            .store(PlaybackState::Stopped.into(), Ordering::Release);

        if let Some(tx) = self.source_cmd_tx.take() {
            let _ = tx.send(SourceCommand::Stop);
        }
        if let Some(handle) = self.media_pump.take() {
            let _ = handle.join();
        }
        if let Some(mut controller) = self.pipeline.take() {
            controller.shutdown();
        }
        if let Some(handle) = self.audio_worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for MediaSession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
#[path = "tests/session_test.rs"]
mod tests;
