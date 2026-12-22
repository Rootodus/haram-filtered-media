//! Backend-agnostic media source trait for demuxing and decoding audio/video.

use std::time::Duration;

/// Demuxes and decodes video frames (RGBA, 1920x1080) and audio chunks
/// (interleaved stereo f32 at 44.1 kHz) from a media input.
pub(crate) trait MediaSource: Send {
    /// Total media duration in nanoseconds, if known.
    fn duration_ns(&self) -> Option<u64>;

    /// Whether the media contains an audio stream.
    fn has_audio(&self) -> bool;

    /// Pull the next decoded RGBA video frame (`WIDTH * HEIGHT * 4` bytes) and its PTS in ns.
    fn try_pull_video_frame(&mut self, timeout: Duration) -> Option<(Vec<u8>, u64)>;

    /// Pull the next decoded interleaved stereo `f32` audio chunk (44.1 kHz) and its PTS in ns.
    fn try_pull_audio_frame(&mut self, timeout: Duration) -> Option<(Vec<f32>, u64)>;

    /// Returns true once the video stream has reached end-of-stream.
    fn is_video_eos(&self) -> bool;

    /// Returns true once the audio stream has reached end-of-stream (or has no audio).
    fn is_audio_eos(&self) -> bool;

    /// Seek relatively by `delta_ns` nanoseconds from the current position.
    fn seek(&mut self, delta_ns: i64) -> Result<(), String>;

    /// Pause underlying playback/clock if push-based (no-op for pull-based backends).
    fn pause(&mut self) -> Result<(), String>;

    /// Resume underlying playback/clock if push-based (no-op for pull-based backends).
    fn resume(&mut self) -> Result<(), String>;
}
