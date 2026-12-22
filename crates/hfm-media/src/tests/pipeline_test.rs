#[cfg(test)]
mod tests {

    use super::*;
    use crate::pipeline::FrameSource;
    use crate::pipeline::PipelineController;
    use crate::pipeline::PlaybackState;
    use crate::pipeline::PullOutcome;
    use crate::pipeline::SeekGeneration;
    use crate::pipeline::VIDEO_SLOT_SIZE;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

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
