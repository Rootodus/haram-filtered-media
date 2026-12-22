#[cfg(test)]
mod tests {

    use crate::coordination::AudioClock;
    use crate::coordination::BufferingFlag;
    use crate::coordination::PlaybackState;
    use crate::coordination::SeekGeneration;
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
