use super::*;
use crate::pipeline::{HEIGHT, WIDTH};
use std::sync::atomic::AtomicUsize;

struct MockMediaSource {
    video_frames: Vec<(Vec<u8>, u64)>,
    audio_chunks: Vec<(Vec<f32>, u64)>,
    v_idx: usize,
    a_idx: usize,
    seek_count: Arc<AtomicUsize>,
}

impl MediaSource for MockMediaSource {
    fn duration_ns(&self) -> Option<u64> {
        Some(1_000_000_000)
    }

    fn has_audio(&self) -> bool {
        !self.audio_chunks.is_empty()
    }

    fn pull_video_frame(&mut self) -> Option<(Vec<u8>, u64)> {
        if self.v_idx < self.video_frames.len() {
            let item = self.video_frames[self.v_idx].clone();
            self.v_idx += 1;
            Some(item)
        } else {
            None
        }
    }

    fn pull_audio_frame(&mut self) -> Option<(Vec<f32>, u64)> {
        if self.a_idx < self.audio_chunks.len() {
            let item = self.audio_chunks[self.a_idx].clone();
            self.a_idx += 1;
            Some(item)
        } else {
            None
        }
    }

    fn is_video_eos(&self) -> bool {
        self.v_idx >= self.video_frames.len()
    }

    fn is_audio_eos(&self) -> bool {
        self.a_idx >= self.audio_chunks.len()
    }

    fn seek(&mut self, _delta_ns: i64) -> Result<(), String> {
        self.seek_count.fetch_add(1, Ordering::SeqCst);
        self.v_idx = 0;
        self.a_idx = 0;
        Ok(())
    }
}

#[test]
fn test_trailing_video_paces_at_realtime_after_audio_eos() {
    let frame_bytes = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
    let source = MockMediaSource {
        video_frames: vec![(frame_bytes.clone(), 0), (frame_bytes.clone(), 200_000_000)],
        audio_chunks: vec![(vec![0.0f32; 1024], 0)],
        v_idx: 0,
        a_idx: 0,
        seek_count: Arc::new(AtomicUsize::new(0)),
    };

    let mut session = MediaSession::start(
        Box::new(source),
        MediaSessionConfig {
            video_processor: None,
            audio_config: None,
            video_filter_enabled: false,
            audio_filter_enabled: false,
        },
    );

    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline && session.poll_audio_chunk().is_none() {
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(15));
    assert!(session.is_audio_eos());

    let mut first = None;
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        if let Some(f) = session.poll_video_frame() {
            first = Some(f);
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(first.is_some());

    // Second video frame at PTS=200ms must NOT drain immediately after audio EOS
    assert!(session.poll_video_frame().is_none());

    // After ~165ms (> 200ms - 50ms lead threshold), the frame becomes due
    thread::sleep(Duration::from_millis(165));
    assert!(session.poll_video_frame().is_some());
}

#[test]
fn test_seek_while_paused_produces_preview_frame() {
    let frame_bytes = vec![42u8; (WIDTH * HEIGHT * 4) as usize];
    let seek_count = Arc::new(AtomicUsize::new(0));
    let source = MockMediaSource {
        video_frames: vec![(frame_bytes.clone(), 0), (frame_bytes, 100_000_000)],
        audio_chunks: vec![],
        v_idx: 0,
        a_idx: 0,
        seek_count: seek_count.clone(),
    };

    let mut session = MediaSession::start(
        Box::new(source),
        MediaSessionConfig {
            video_processor: None,
            audio_config: None,
            video_filter_enabled: false,
            audio_filter_enabled: false,
        },
    );

    session.pause();
    session.seek(SeekDelta::Forward(50_000_000)).unwrap();

    let mut preview = None;
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        if let Some(f) = session.poll_video_frame() {
            preview = Some(f);
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(seek_count.load(Ordering::SeqCst), 1);
    assert_eq!(session.playback_state(), PlaybackState::Paused);
    assert!(preview.is_some());
}
