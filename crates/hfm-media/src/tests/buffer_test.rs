#[cfg(test)]
mod tests {

    use crate::VideoFrame;
    use crate::buffer::BufferState;
    use crate::buffer::MediaBuffer;
    use crate::buffer::Pts;
    use proptest::prelude::*;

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

    #[derive(Debug, Clone)]
    enum BufferOp {
        Push { pts_delta: u64, gen_offset: i64 },
        Pop,
        Flush,
    }

    fn op_strategy() -> impl Strategy<Value = BufferOp> {
        prop_oneof![
            4 => (0u64..100_000, -1i64..=1).prop_map(|(pts_delta, gen_offset)| BufferOp::Push { pts_delta, gen_offset }),
            3 => Just(BufferOp::Pop),
            1 => Just(BufferOp::Flush),
        ]
    }

    #[test]
    fn test_video_eos_epoch_scoping() {
        let buf = MediaBuffer::default();
        assert!(!buf.is_video_eos());

        // Stale EOS generation is ignored.
        buf.mark_video_eos(99);
        assert!(!buf.is_video_eos());

        // Current EOS generation is only reported once queue is drained.
        let mut frame = dummy_video(100);
        frame.seek_gen = 0;
        buf.push_video(frame).unwrap();
        buf.mark_video_eos(0);
        assert!(!buf.is_video_eos());

        buf.pop_video().unwrap();
        assert!(buf.is_video_eos());

        // Flushing to a new epoch clears EOS.
        buf.flush_to(1);
        assert!(!buf.is_video_eos());
    }

    proptest! {
        #[test]
        fn prop_media_buffer_fifo_and_epoch_invariants(
            capacity in 1usize..16,
            ops in prop::collection::vec(op_strategy(), 1..100),
        ) {
            let buf = MediaBuffer::new(capacity);
            let mut model_queue: std::collections::VecDeque<u64> = std::collections::VecDeque::new();
            let mut current_epoch: u64 = 0;
            let mut last_pts: u64 = 0;

            for op in ops {
                match op {
                    BufferOp::Push { pts_delta, gen_offset } => {
                        let frame_gen = (current_epoch as i64 + gen_offset).max(0) as u64;
                        let pts = last_pts + pts_delta;
                        let frame = VideoFrame {
                            pts: Pts(pts),
                            slot: 0,
                            data: Vec::new(),
                            seek_gen: frame_gen,
                        };

                        let res = buf.push_video(frame);
                        if frame_gen == current_epoch && model_queue.len() < capacity {
                            prop_assert!(res.is_ok());
                            last_pts = pts;
                            model_queue.push_back(pts);
                        } else {
                            prop_assert!(res.is_err());
                        }
                    }
                    BufferOp::Pop => {
                        let popped = buf.pop_video().map(|f| f.pts.0);
                        prop_assert_eq!(popped, model_queue.pop_front());
                    }
                    BufferOp::Flush => {
                        current_epoch += 1;
                        let discarded = buf.flush_to(current_epoch);
                        prop_assert_eq!(discarded.len(), model_queue.len());
                        model_queue.clear();
                        last_pts = 0;
                    }
                }

                // Peek must always match the front of our reference FIFO.
                prop_assert_eq!(buf.peek_video_pts(), model_queue.front().copied());
            }
        }
    }
}
