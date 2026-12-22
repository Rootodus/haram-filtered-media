//! Window buffer for processed video and audio frames with PTS tracking.

use crossbeam::queue::ArrayQueue;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

/// Presentation timestamp in nanoseconds (monotonic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pts(pub u64);

/// A processed video frame (RGBA, full resolution).
#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub pts: Pts,
    pub slot: usize,
    pub data: Vec<u8>,
    pub seek_gen: u64,
}

#[derive(Debug)]
enum BufferState {
    Empty,
    Seeking,
    Active,
}

pub(crate) struct MediaBuffer {
    video_queue: ArrayQueue<VideoFrame>,
    state: Mutex<BufferState>,
    // Last PTS for monotonicity checks (per stream)
    video_last_pts: Mutex<Option<Pts>>,
    flush_gen: AtomicU64,
    video_eos_gen: AtomicU64,
    push_lock: Mutex<()>,
    // FIFO of queued video PTS values, used for non-destructive peek.
    video_pts_deque: Mutex<VecDeque<u64>>,
}

impl MediaBuffer {
    pub(crate) fn new(video_capacity: usize) -> Self {
        Self {
            video_queue: ArrayQueue::new(video_capacity),
            state: Mutex::new(BufferState::Empty),
            video_last_pts: Mutex::new(None),
            flush_gen: AtomicU64::new(0),
            video_eos_gen: AtomicU64::new(u64::MAX),
            push_lock: Mutex::new(()),
            video_pts_deque: Mutex::new(VecDeque::new()),
        }
    }

    pub(crate) fn push_video(&self, frame: VideoFrame) -> Result<(), VideoFrame> {
        // Acquire the lock to prevent races with flush and pop.
        let _lock = self.push_lock.lock();

        let current_flush_gen = self.flush_gen.load(Ordering::Acquire);
        if frame.seek_gen != current_flush_gen {
            // Frame is from an older generation – discard it
            return Err(frame);
        }

        let pts = frame.pts;
        // Monotonicity check unless seeking
        if !self.is_seeking()
            && let Some(last_pts) = *self.video_last_pts.lock()
        {
            debug_assert!(
                pts >= last_pts,
                "Video PTS went backwards: {:?} < {:?}",
                pts,
                last_pts
            );
        }

        match self.video_queue.push(frame) {
            Ok(()) => {
                *self.video_last_pts.lock() = Some(pts);
                self.video_pts_deque.lock().push_back(pts.0);
                self.update_state_after_push();
                Ok(())
            }
            Err(frame) => Err(frame),
        }
    }

    pub(crate) fn pop_video(&self) -> Option<VideoFrame> {
        // Lock to keep pop and peek consistent.
        let _lock = self.push_lock.lock();

        let frame = self.video_queue.pop()?;

        // Remove the corresponding PTS from the FIFO.
        self.video_pts_deque.lock().pop_front();

        self.update_state_after_pop();
        Some(frame)
    }

    /// Return the PTS of the next video frame without removing it.
    pub(crate) fn peek_video_pts(&self) -> Option<u64> {
        let _lock = self.push_lock.lock();
        self.video_pts_deque.lock().front().copied()
    }

    fn update_state_after_push(&self) {
        let mut state = self.state.lock();
        if let BufferState::Empty | BufferState::Seeking = *state {
            *state = BufferState::Active;
        }
    }

    fn update_state_after_pop(&self) {
        let mut state = self.state.lock();
        if self.video_queue.is_empty() {
            if let BufferState::Seeking = *state {
                // remain Seeking
            } else {
                *state = BufferState::Empty;
            }
        }
    }

    fn is_seeking(&self) -> bool {
        matches!(*self.state.lock(), BufferState::Seeking)
    }

    pub(crate) fn current_seek_epoch(&self) -> u64 {
        self.flush_gen.load(Ordering::Acquire)
    }

    pub(crate) fn mark_video_eos(&self, generation: u64) {
        let _lock = self.push_lock.lock();
        if generation == self.flush_gen.load(Ordering::Acquire) {
            self.video_eos_gen.store(generation, Ordering::Release);
        }
    }

    pub(crate) fn is_video_eos(&self) -> bool {
        let _lock = self.push_lock.lock();
        self.video_eos_gen.load(Ordering::Acquire) == self.flush_gen.load(Ordering::Acquire)
            && self.video_queue.is_empty()
    }

    /// Flush all queued media and set the accepted seek epoch to `epoch`.
    ///
    /// Returns the video frames that were discarded, so the caller can
    /// release their slots.
    pub(crate) fn flush_to(&self, epoch: u64) -> Vec<VideoFrame> {
        let _lock = self.push_lock.lock();

        // Accept exactly the supplied generation.
        self.flush_gen.store(epoch, Ordering::Release);

        let mut discarded = Vec::new();
        while let Some(frame) = self.video_queue.pop() {
            discarded.push(frame);
        }

        self.video_pts_deque.lock().clear();
        *self.video_last_pts.lock() = None;
        *self.state.lock() = BufferState::Seeking;

        discarded
    }
}

impl Default for MediaBuffer {
    fn default() -> Self {
        const DEFAULT_VIDEO_CAPACITY: usize = 24;
        Self::new(DEFAULT_VIDEO_CAPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_video(pts: u64) -> VideoFrame {
        VideoFrame {
            pts: Pts(pts),
            slot: 0,
            data: vec![0u8; 4 * 960 * 540],
            seek_gen: 0,
        }
    }

    #[test]
    fn test_push_pop() {
        let buf = MediaBuffer::default();
        let frame = dummy_video(1000);
        assert!(buf.push_video(frame).is_ok());
        let popped = buf.pop_video().unwrap();
        assert_eq!(popped.pts.0, 1000);
        assert!(buf.pop_video().is_none());
        assert!(matches!(*buf.state.lock(), BufferState::Empty));
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "Video PTS went backwards")]
    fn test_monotonic_violation() {
        let buf = MediaBuffer::default();
        buf.push_video(dummy_video(1000)).unwrap();
        buf.push_video(dummy_video(500)).unwrap();
    }

    #[test]
    fn test_seek() {
        let buf = MediaBuffer::default();
        buf.push_video(dummy_video(1000)).unwrap();

        let discarded = buf.flush_to(1);
        assert_eq!(discarded.len(), 1);
        assert_eq!(buf.current_seek_epoch(), 1);
        assert!(matches!(*buf.state.lock(), BufferState::Seeking));

        // Frame after flush must have the new generation.
        let mut frame = dummy_video(500);
        frame.seek_gen = 1;
        buf.push_video(frame).unwrap();

        // Push another frame with the same epoch.
        let mut frame2 = dummy_video(600);
        frame2.seek_gen = 1;
        assert!(buf.push_video(frame2).is_ok());
    }

    #[test]
    fn test_initial_seek_epoch_is_zero() {
        let buf = MediaBuffer::default();
        assert_eq!(buf.current_seek_epoch(), 0);
    }

    #[test]
    fn test_flush_returns_new_epoch_and_rejects_stale_frames() {
        let buf = MediaBuffer::default();

        let mut first = dummy_video(1000);
        first.seek_gen = 0;
        assert!(buf.push_video(first).is_ok());

        let discarded = buf.flush_to(1);
        assert_eq!(discarded.len(), 1);
        assert_eq!(buf.current_seek_epoch(), 1);

        // A frame from the old epoch must be rejected.
        let mut stale = dummy_video(900);
        stale.seek_gen = 0;
        assert!(buf.push_video(stale).is_err());

        // A frame carrying the new epoch must be accepted.
        let mut fresh = dummy_video(950);
        fresh.seek_gen = 1;
        assert!(buf.push_video(fresh).is_ok());
    }
}
