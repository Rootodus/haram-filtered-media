//! Minimal shared primitives for audio/video coordination.
//!
//! This file must stay free of media demuxer, ONNX, CPAL, and wgpu dependencies.
//! It contains exactly three things:
//! - `AudioClock`        : current playback time, advanced by the audio output callback
//! - `SeekGeneration`    : atomic counter used to discard stale work after a seek
//! - `BufferingFlag`     : atomic flag used by the renderer to show black during underrun
//!
//! No complex state machine. No cross-thread blocking.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Shared audio-driven media clock.
pub struct AudioClock {
    current_ns: AtomicU64,
    initialized: AtomicBool,
}

impl AudioClock {
    pub fn new() -> Self {
        Self {
            current_ns: AtomicU64::new(0),
            initialized: AtomicBool::new(false),
        }
    }

    /// Called once when the first processed audio chunk is ready.
    pub fn set_base_pts(&self, pts_ns: u64) {
        self.current_ns.store(pts_ns, Ordering::Release);
        self.initialized.store(true, Ordering::Release);
    }

    /// Advance the clock by `frames` frames played by the audio device.
    ///
    /// Does nothing while the clock is uninitialized. This prevents
    /// pre-seek audio from advancing a reset media clock.
    pub fn advance_by_frames(&self, frames: usize, rate: u32) {
        if !self.initialized.load(Ordering::Acquire) {
            return;
        }

        let delta_ns = (frames as u64 * 1_000_000_000) / rate as u64;
        self.current_ns.fetch_add(delta_ns, Ordering::AcqRel);
    }

    /// Current media position in nanoseconds.
    pub fn now_ns(&self) -> u64 {
        self.current_ns.load(Ordering::Acquire)
    }

    /// True after the clock has been initialized with an actual PTS.
    pub fn is_initialized(&self) -> bool {
        self.initialized.load(Ordering::Acquire)
    }

    /// Reset the clock to 0 (used when stopping or returning to setup).
    pub fn reset(&self) {
        self.current_ns.store(0, Ordering::Release);
        self.initialized.store(false, Ordering::Release);
    }

    /// Set the clock to a seek target and mark it uninitialized until post-seek audio arrives.
    pub fn seek_to(&self, target_ns: u64) {
        self.current_ns.store(target_ns, Ordering::SeqCst);
        self.initialized.store(false, Ordering::SeqCst);
    }
}

impl Default for AudioClock {
    fn default() -> Self {
        Self::new()
    }
}

/// Atomic seek generation counter.
pub struct SeekGeneration {
    generation: AtomicU64,
}

impl SeekGeneration {
    pub fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
        }
    }

    /// Current generation value.
    pub fn current(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Increment the generation. Called on each seek.
    pub(crate) fn increment(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }
}

impl Default for SeekGeneration {
    fn default() -> Self {
        Self::new()
    }
}

/// Atomic buffering flag.
pub struct BufferingFlag {
    buffering: AtomicBool,
}

impl BufferingFlag {
    pub fn new(initial: bool) -> Self {
        Self {
            buffering: AtomicBool::new(initial),
        }
    }

    pub fn set(&self, value: bool) {
        self.buffering.store(value, Ordering::Release);
    }

    pub fn is_buffering(&self) -> bool {
        self.buffering.load(Ordering::Acquire)
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped = 0,
    Paused = 1,
    Playing = 2,
}

impl From<PlaybackState> for u8 {
    fn from(s: PlaybackState) -> u8 {
        s as u8
    }
}

impl TryFrom<u8> for PlaybackState {
    type Error = ();

    fn try_from(v: u8) -> Result<Self, Self::Error> {
        match v {
            0 => Ok(PlaybackState::Stopped),
            1 => Ok(PlaybackState::Paused),
            2 => Ok(PlaybackState::Playing),
            _ => Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn test_audio_clock_ignores_advance_when_uninitialized() {
        let clock = AudioClock::new();
        assert!(!clock.is_initialized());
        assert_eq!(clock.now_ns(), 0);

        // Pre-init advances must be no-ops.
        clock.advance_by_frames(1024, 48_000);
        assert_eq!(clock.now_ns(), 0);

        // After seek_to, clock is uninitialized again; advances must not move it.
        clock.set_base_pts(5_000_000_000);
        assert!(clock.is_initialized());
        clock.seek_to(2_000_000_000);
        assert!(!clock.is_initialized());
        assert_eq!(clock.now_ns(), 2_000_000_000);

        clock.advance_by_frames(1024, 48_000);
        assert_eq!(clock.now_ns(), 2_000_000_000);
    }

    #[test]
    fn test_seek_generation_and_playback_state() {
        let seek_gen = SeekGeneration::new();
        assert_eq!(seek_gen.current(), 0);
        assert_eq!(seek_gen.increment(), 1);
        assert_eq!(seek_gen.current(), 1);

        let flag = BufferingFlag::new(true);
        assert!(flag.is_buffering());
        flag.set(false);
        assert!(!flag.is_buffering());

        for state in [
            PlaybackState::Stopped,
            PlaybackState::Paused,
            PlaybackState::Playing,
        ] {
            let raw: u8 = state.into();
            assert_eq!(PlaybackState::try_from(raw), Ok(state));
        }
        assert!(PlaybackState::try_from(99).is_err());
    }

    proptest! {
        #[test]
        fn prop_audio_clock_monotonic_advance(
            base_pts in 0u64..1_000_000_000_000,
            rate in 8_000u32..192_000,
            steps in prop::collection::vec(0usize..8192, 1..50),
        ) {
            let clock = AudioClock::new();
            clock.set_base_pts(base_pts);

            let mut expected = base_pts;
            for frames in steps {
                clock.advance_by_frames(frames, rate);
                expected += (frames as u64 * 1_000_000_000) / rate as u64;
                prop_assert_eq!(clock.now_ns(), expected);
            }
        }
    }
}
