#[cfg(test)]
mod tests {

    use crate::pts_offset::SyncState;
    use proptest::prelude::*;

    #[test]
    fn test_sync_state_initial_and_reset() {
        let mut sync = SyncState::new();
        assert_eq!(sync.offset, None);

        // First call locks offset = front_pts - audio_now = 10_000 - 2_000 = 8_000
        assert_eq!(sync.adjust_pts(10_000, 2_000), 2_000);
        assert_eq!(sync.offset, Some(8_000));

        // Subsequent call uses locked offset even if audio_now advances differently
        assert_eq!(sync.adjust_pts(15_000, 4_000), 7_000);

        // Reset clears offset so next frame recomputes it
        sync.reset();
        assert_eq!(sync.offset, None);
        assert_eq!(sync.adjust_pts(50_000, 1_000), 1_000);
        assert_eq!(sync.offset, Some(49_000));
    }

    proptest! {
        #[test]
        fn prop_sync_state_preserves_relative_deltas(
            first_video_pts in 0u64..10_000_000_000,
            first_audio_now in 0u64..10_000_000_000,
            deltas in prop::collection::vec(0i64..500_000_000, 1..50),
        ) {
            let mut sync = SyncState::new();
            let base_adjusted = sync.adjust_pts(first_video_pts, first_audio_now);
            prop_assert_eq!(base_adjusted, first_audio_now as i64);

            for delta in deltas {
                let video_pts = (first_video_pts as i64 + delta) as u64;
                let adjusted = sync.adjust_pts(video_pts, first_audio_now + 12345);
                prop_assert_eq!(adjusted - base_adjusted, delta);
            }
        }
    }
}
