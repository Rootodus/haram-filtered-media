#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::AppState;
    use hfm_media::coordination::PlaybackState;
    use proptest::prelude::*;
    use std::path::PathBuf;

    use crate::gui::state::Volume;
    use proptest::prelude::*;

    #[test]
    fn test_volume_boundaries_and_overflow() {
        let mut vol = Volume::new(250);
        assert_eq!(vol.get(), 100);

        vol.step_up(50);
        assert_eq!(vol.get(), 100);

        vol.step_down(150);
        assert_eq!(vol.get(), 0);

        vol.step_down(1);
        assert_eq!(vol.get(), 0);
    }

    #[test]
    fn test_app_state_playing_requires_loaded_media() {
        let mut state = AppState::default();
        assert!(!state.is_video_loaded());
        assert!(!state.is_playing());

        // Even if PlaybackState is Playing, is_playing() must be false without media.
        state.playback_state = PlaybackState::Playing;
        assert!(!state.is_playing());

        state.video_path = Some(PathBuf::from("video.mp4"));
        assert!(state.is_video_loaded());
        assert!(state.is_playing());
    }

    proptest! {
        #[test]
        fn prop_volume_always_in_bounds(
            initial in 0u8..=255,
            steps in prop::collection::vec((any::<bool>(), 0u8..=155), 1..100),
        ) {
            let mut vol = Volume::new(initial);
            prop_assert!(vol.get() <= Volume::MAX);

            for (up, amount) in steps {
                if up {
                    vol.step_up(amount);
                } else {
                    vol.step_down(amount);
                }
                prop_assert!(vol.get() <= Volume::MAX);
            }
        }
    }
}
