//! PTS offset management for audio/video sync.

#[derive(Debug, Clone, Copy)]
pub(crate) struct SyncState {
    pub offset: Option<i64>,
    pub synced: bool,
}

impl SyncState {
    pub(crate) fn new() -> Self {
        Self {
            offset: None,
            synced: false,
        }
    }

    /// Reset the offset so it will be recomputed on the next frame.
    pub(crate) fn reset(&mut self) {
        self.offset = None;
        self.synced = false;
    }

    /// Compute the offset based on the first video PTS and the current audio clock.
    /// Returns the adjusted PTS (front_pts - offset) if offset exists, else front_pts as i64.
    pub(crate) fn adjust_pts(&mut self, front_pts: u64, audio_now: u64) -> i64 {
        if self.offset.is_none() {
            let offset = front_pts as i64 - audio_now as i64;
            self.offset = Some(offset);
            // Optionally log the initial offset here.
        }
        front_pts as i64 - self.offset.unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
