//! Pipeline orchestrating the ingest, ML processing, and buffering.
//! This module is source‑agnostic; it works with any implementor of `FrameSource`.

use crate::buffer::{MediaBuffer, Pts, VideoFrame};
use crate::coordination::{PlaybackState, SeekGeneration};
use crate::memory::{PackedIndex, SlotPool};
use crate::ml::PeopleSegFilter;
use crossbeam_channel::{Receiver, Sender, bounded};
use hfm_ml::VideoFilter;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread;
use std::time::Duration;

/// Constants for the video resolution (must match the model's expected input size).
pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 540;
pub const VIDEO_SLOT_SIZE: usize = (WIDTH * HEIGHT * 4) as usize;
pub const N_V: usize = 32;

/// A source of video frames.
pub trait FrameSource: Send + Sync {
    /// Try to pull a frame within `timeout`.
    ///
    /// Returns `Frame(data, pts)` when a frame is available, `Empty` when
    /// no frame arrived before the timeout, and `Eos` when the stream ended.
    fn try_pull_frame(&mut self, timeout: Duration) -> PullOutcome;
    fn seek(&mut self, delta_ns: i64) -> Result<(), String>;
}

/// Result from `FrameSource::try_pull_frame`.
pub enum PullOutcome {
    Frame(Vec<u8>, u64),
    Empty,
    Eos,
}

/// Direction and amount for a seek.
#[derive(Debug, Clone, Copy)]
pub enum SeekDelta {
    Forward(u64),
    Backward(u64),
}

impl SeekDelta {
    pub fn to_i64(&self) -> i64 {
        match self {
            SeekDelta::Forward(delta) => *delta as i64,
            SeekDelta::Backward(delta) => -(*delta as i64),
        }
    }
}

#[derive(Debug)]
pub struct StopSignal;

enum MlWorkItem {
    Frame(PackedIndex),
    Eos { generation: u64 },
}

/// The pipeline controller. Owns the state, source, buffer, and ML queue.
pub struct PipelineController {
    source: Option<Box<dyn FrameSource>>,
    model: Option<Arc<PeopleSegFilter>>,
    buffer: Arc<MediaBuffer>,
    slot_pool: Option<Arc<SlotPool<VIDEO_SLOT_SIZE>>>,
    ml_tx: Option<Sender<MlWorkItem>>,
    ml_rx: Option<Receiver<MlWorkItem>>,
    cmd_rx: Receiver<StopSignal>,
    cmd_tx: Sender<StopSignal>,
    _ml_handle: Option<thread::JoinHandle<()>>,
    _controller_handle: Option<thread::JoinHandle<()>>,
    running: Arc<AtomicBool>,
    generation: Arc<SeekGeneration>,
    filter_enabled: bool,
    playback_state: Arc<AtomicU8>,
    preview_needed: Arc<AtomicBool>,
}

impl PipelineController {
    pub fn new(
        source: Box<dyn FrameSource>,
        model: Option<PeopleSegFilter>,
        generation: Arc<SeekGeneration>,
        filter_enabled: bool,
        playback_state: Arc<AtomicU8>,
    ) -> Self {
        let pool = Arc::new(SlotPool::<VIDEO_SLOT_SIZE>::new(N_V));
        let buffer = Arc::new(MediaBuffer::default());
        let (ml_tx, ml_rx) = bounded::<MlWorkItem>(N_V);
        let running = Arc::new(AtomicBool::new(true));
        let (cmd_tx, cmd_rx) = bounded(32);

        PipelineController {
            source: Some(source),
            model: model.map(Arc::new),
            buffer: buffer.clone(),
            slot_pool: Some(pool),
            ml_tx: Some(ml_tx),
            ml_rx: Some(ml_rx),
            generation,
            cmd_rx,
            cmd_tx,
            _ml_handle: None,
            _controller_handle: None,
            running,
            filter_enabled,
            playback_state,
            preview_needed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn send_command(
        &self,
        cmd: StopSignal,
    ) -> Result<(), crossbeam_channel::SendError<StopSignal>> {
        self.cmd_tx.send(cmd)
    }

    pub fn pop_processed_frame(&self) -> Option<VideoFrame> {
        let frame = self.buffer.pop_video()?;

        if let Some(pool) = self.slot_pool.as_ref() {
            pool.discard_slot(frame.slot);
        }

        Some(frame)
    }

    /// Bump the seek generation and flush queued pre-seek frames synchronously.
    /// Must be called BEFORE seeking the underlying media source.
    pub fn flush_for_seek(&self) -> u64 {
        let new_gen = self.generation.increment();
        let discarded = self.buffer.flush_to(new_gen);
        if let Some(pool) = self.slot_pool.as_ref() {
            for frame in discarded {
                pool.discard_slot(frame.slot);
            }
        }
        if self.playback_state.load(Ordering::Acquire) == PlaybackState::Paused as u8 {
            self.preview_needed.store(true, Ordering::Release);
        }
        new_gen
    }

    /// Return the PTS of the next processed video frame without removing it.
    pub fn peek_video_pts(&self) -> Option<u64> {
        self.buffer.peek_video_pts()
    }

    pub fn is_video_eos(&self) -> bool {
        self.buffer.is_video_eos()
    }

    pub fn start(&mut self) {
        let source = self.source.take().expect("Controller already started");
        let model = self.model.take();
        let buffer = self.buffer.clone();
        let slot_pool = self.slot_pool.clone().expect("Controller already started");
        let ml_tx = self.ml_tx.take().expect("Controller already started");
        let ml_rx = self.ml_rx.take().expect("Controller already started");
        let cmd_rx = self.cmd_rx.clone();
        let running = self.running.clone();

        // Spawn ML thread
        let ml_slot_pool = slot_pool.clone();
        let ml_model = model;
        let ml_buffer = buffer.clone();
        let ml_running = running.clone();
        let filter_enabled = self.filter_enabled;
        let ml_handle = std::thread::Builder::new()
            .name("ml-worker".to_string())
            .spawn(move || {
                Self::ml_thread(
                    ml_rx,
                    ml_slot_pool,
                    ml_model,
                    ml_buffer,
                    filter_enabled,
                    ml_running,
                );
            })
            .expect("Failed to spawn ML thread");

        let controller_slot_pool = slot_pool.clone();
        let controller_ml_tx = ml_tx.clone();
        let controller_playback_state = self.playback_state.clone();
        let preview_needed = self.preview_needed.clone();

        let controller_handle = std::thread::Builder::new()
            .name("controller".to_string())
            .spawn(move || {
                Self::run_loop(
                    source,
                    buffer,
                    preview_needed,
                    controller_playback_state,
                    controller_slot_pool,
                    controller_ml_tx,
                    cmd_rx,
                    running,
                );
            })
            .expect("Failed to spawn controller thread");

        self._ml_handle = Some(ml_handle);
        self._controller_handle = Some(controller_handle);
    }

    // ML thread: consumes from blocking queue, runs inference, pushes to buffer.
    fn ml_thread(
        ml_rx: Receiver<MlWorkItem>,
        slot_pool: Arc<SlotPool<VIDEO_SLOT_SIZE>>,
        model: Option<Arc<PeopleSegFilter>>,
        buffer: Arc<MediaBuffer>,
        filter_enabled: bool,
        running: Arc<AtomicBool>,
    ) {
        while running.load(Ordering::Acquire) {
            match ml_rx.recv() {
                Ok(MlWorkItem::Eos { generation }) => {
                    buffer.mark_video_eos(generation);
                }
                Ok(MlWorkItem::Frame(packed)) => {
                    let seek_gen = slot_pool.get_seek_gen(packed);
                    if seek_gen != buffer.current_seek_epoch() {
                        slot_pool.discard_slot(packed);
                        continue;
                    }
                    slot_pool.with_payload_mut(packed, |payload| {
                        if filter_enabled
                            && let Some(ref m) = model
                            && let Err(e) = m.filter_frame(payload, WIDTH, HEIGHT)
                        {
                            eprintln!("[ML] filter_frame failed: {e}");
                        }
                    });
                    let pts_ns = slot_pool.get_pts_ns(packed);
                    let pts = Pts(pts_ns);
                    let data = slot_pool.with_payload_mut(packed, |p| p.to_vec());
                    let frame = VideoFrame {
                        pts,
                        slot: packed,
                        data,
                        seek_gen,
                    };

                    let mut frame = frame;
                    loop {
                        // Break immediately if pipeline is shutting down
                        if !running.load(Ordering::Acquire) {
                            slot_pool.discard_slot(frame.slot);
                            break;
                        }

                        // If the frame is from an old generation, discard it.
                        if frame.seek_gen != buffer.current_seek_epoch() {
                            slot_pool.discard_slot(frame.slot);
                            break;
                        }

                        match buffer.push_video(frame) {
                            Ok(()) => break,
                            Err(returned) => {
                                if returned.seek_gen != buffer.current_seek_epoch() {
                                    slot_pool.discard_slot(returned.slot);
                                    break;
                                }
                                frame = returned;
                                thread::sleep(Duration::from_millis(1));
                            }
                        }
                    }
                }
                Err(_) => break,
            }
        }
    }

    // Helper: enqueue a frame (write to slot, set generation, send to ML queue).
    fn enqueue_frame(
        rgba: Vec<u8>,
        pts_ns: u64,
        seek_gen: u64,
        slot_pool: &Arc<SlotPool<VIDEO_SLOT_SIZE>>,
        ml_tx: &Sender<MlWorkItem>,
        running: &Arc<AtomicBool>,
    ) {
        let packed = loop {
            if !running.load(Ordering::Acquire) {
                return;
            }
            if let Some(packed) = slot_pool.try_claim() {
                break packed;
            }
            thread::sleep(Duration::from_millis(1));
        };

        slot_pool.with_payload_mut(packed, |payload| {
            payload.copy_from_slice(&rgba);
        });
        slot_pool.set_pts_ns(packed, pts_ns);
        slot_pool.set_seek_gen(packed, seek_gen);

        if ml_tx.send(MlWorkItem::Frame(packed)).is_err() {
            slot_pool.discard_slot(packed);
        }
    }

    // Controller loop – owns source, state, and pulls frames.
    #[expect(
        clippy::too_many_arguments,
        reason = "internal worker thread entry point passing shared pipeline handles"
    )]
    fn run_loop(
        mut source: Box<dyn FrameSource>,
        buffer: Arc<MediaBuffer>,
        preview_needed: Arc<AtomicBool>,
        playback_state: Arc<AtomicU8>,
        slot_pool: Arc<SlotPool<VIDEO_SLOT_SIZE>>,
        ml_tx: Sender<MlWorkItem>,
        cmd_rx: Receiver<StopSignal>,
        running: Arc<AtomicBool>,
    ) {
        println!("[CONTROLLER] Run loop started");
        let mut eos_sent_epoch: Option<u64> = None;

        while running.load(Ordering::Acquire) {
            if cmd_rx.try_recv().is_ok() {
                break;
            }
            let state_val = playback_state.load(Ordering::Acquire);
            let is_playing = state_val == PlaybackState::Playing as u8;
            let want_preview =
                state_val == PlaybackState::Paused as u8 && preview_needed.load(Ordering::Acquire);

            if !is_playing && !want_preview {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
            match source.try_pull_frame(Duration::from_millis(15)) {
                PullOutcome::Frame(rgba, pts_ns) => {
                    eos_sent_epoch = None;
                    let epoch = buffer.current_seek_epoch();
                    Self::enqueue_frame(rgba, pts_ns, epoch, &slot_pool, &ml_tx, &running);
                    if want_preview {
                        preview_needed.store(false, Ordering::Release);
                    }
                }
                PullOutcome::Eos => {
                    let epoch = buffer.current_seek_epoch();
                    if eos_sent_epoch != Some(epoch) {
                        let _ = ml_tx.send(MlWorkItem::Eos { generation: epoch });
                        eos_sent_epoch = Some(epoch);
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                PullOutcome::Empty => {}
            }
        }

        println!("[CONTROLLER] Run loop exiting");
    }

    /// Shut down the pipeline, signal threads to exit, and join in producer-first order.
    pub fn shutdown(&mut self) {
        // 1. Signal running flag to false
        self.running.store(false, Ordering::Release);

        // 2. Wake controller thread if waiting on commands
        let _ = self.cmd_tx.send(StopSignal);

        // 3. Join upstream controller thread FIRST.
        // Terminating this thread drops its internal `ml_tx` sender.
        if let Some(handle) = self._controller_handle.take() {
            let _ = handle.join();
        }

        // 4. Join downstream ML thread SECOND.
        // `ml_rx.recv()` receives Err immediately because all senders are disconnected.
        if let Some(handle) = self._ml_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PipelineController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    struct MockSource {
        frames: Arc<parking_lot::Mutex<VecDeque<PullOutcome>>>,
        pulls: Arc<AtomicUsize>,
    }

    impl FrameSource for MockSource {
        fn try_pull_frame(&mut self, timeout: Duration) -> PullOutcome {
            self.pulls.fetch_add(1, Ordering::AcqRel);
            if let Some(outcome) = self.frames.lock().pop_front() {
                outcome
            } else {
                thread::sleep(timeout.min(Duration::from_millis(2)));
                PullOutcome::Empty
            }
        }

        fn seek(&mut self, _delta_ns: i64) -> Result<(), String> {
            Ok(())
        }
    }

    fn blank_frame() -> Vec<u8> {
        vec![0u8; VIDEO_SLOT_SIZE]
    }

    fn wait_until<F: Fn() -> bool>(cond: F) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !cond() {
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for pipeline condition"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn test_pipeline_pause_seek_preview_and_eos() {
        let frames = Arc::new(parking_lot::Mutex::new(VecDeque::new()));
        let pulls = Arc::new(AtomicUsize::new(0));
        let generation = Arc::new(SeekGeneration::new());
        let playback_state = Arc::new(AtomicU8::new(PlaybackState::Playing as u8));

        frames
            .lock()
            .push_back(PullOutcome::Frame(blank_frame(), 1_000));
        frames
            .lock()
            .push_back(PullOutcome::Frame(blank_frame(), 2_000));

        let source = MockSource {
            frames: frames.clone(),
            pulls: pulls.clone(),
        };

        let mut controller = PipelineController::new(
            Box::new(source),
            None,
            generation.clone(),
            false,
            playback_state.clone(),
        );
        controller.start();

        // 1. Both initial frames are processed and buffered.
        wait_until(|| controller.peek_video_pts() == Some(1_000));
        let f1 = controller.pop_processed_frame().unwrap();
        assert_eq!(f1.pts.0, 1_000);
        wait_until(|| controller.peek_video_pts() == Some(2_000));

        // 2. SEMANTICS #3: Pausing stops pulling new frames while keeping buffered frames.
        playback_state.store(PlaybackState::Paused as u8, Ordering::Release);
        thread::sleep(Duration::from_millis(25));
        let pulls_at_pause = pulls.load(Ordering::Acquire);
        frames
            .lock()
            .push_back(PullOutcome::Frame(blank_frame(), 3_000));
        thread::sleep(Duration::from_millis(25));
        assert_eq!(pulls.load(Ordering::Acquire), pulls_at_pause);
        assert_eq!(controller.peek_video_pts(), Some(2_000));

        // 3. SEMANTICS #5: Seeking while paused flushes old frames and decodes exactly ONE preview frame.
        frames.lock().clear();
        frames
            .lock()
            .push_back(PullOutcome::Frame(blank_frame(), 5_000));
        frames
            .lock()
            .push_back(PullOutcome::Frame(blank_frame(), 6_000));

        let new_gen = controller.flush_for_seek();
        assert_eq!(new_gen, 1);

        wait_until(|| controller.peek_video_pts() == Some(5_000));
        thread::sleep(Duration::from_millis(25));
        // The second post-seek frame (6_000) must still be sitting in the source unpulled.
        assert_eq!(frames.lock().len(), 1);

        let preview = controller.pop_processed_frame().unwrap();
        assert_eq!(preview.pts.0, 5_000);
        assert_eq!(preview.seek_gen, 1);

        // 4. SEMANTICS #9: Resuming drains remaining frame and reaches EOS.
        frames.lock().push_back(PullOutcome::Eos);
        playback_state.store(PlaybackState::Playing as u8, Ordering::Release);

        wait_until(|| controller.peek_video_pts() == Some(6_000));
        let f_last = controller.pop_processed_frame().unwrap();
        assert_eq!(f_last.pts.0, 6_000);

        wait_until(|| controller.is_video_eos());

        // 5. SEMANTICS #10: Clean shutdown joins worker threads without hanging.
        controller.shutdown();
    }
}
