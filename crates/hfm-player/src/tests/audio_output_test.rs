#[cfg(test)]
mod tests {

    use crate::audio_output::resample_interleaved;
    use proptest::prelude::*;

    #[test]
    fn test_resample_identity_and_empty() {
        let samples = vec![0.1, -0.2, 0.3, -0.4];
        assert_eq!(resample_interleaved(&samples, 44100, 44100, 2), samples);
        assert!(resample_interleaved(&[], 44100, 48000, 2).is_empty());
        // Incomplete frame (1 sample when channels = 2) returns empty
        assert!(resample_interleaved(&[0.5], 44100, 48000, 2).is_empty());
    }

    proptest! {
        #[test]
        fn prop_resample_preserves_channels_and_bounds(
            frames in 1usize..512,
            src_rate in 8000u32..96000,
            dst_rate in 8000u32..96000,
            val in -1.0f32..=1.0,
        ) {
            let channels = 2;
            let input = vec![val; frames * channels];
            let output = resample_interleaved(&input, src_rate, dst_rate, channels);

            prop_assert_eq!(output.len() % channels, 0);
            prop_assert!(!output.is_empty());
            for s in output {
                prop_assert!(s.is_finite());
                prop_assert!((s - val).abs() < 1e-5);
            }
        }
    }
}
