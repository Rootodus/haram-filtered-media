use super::*;

fn assert_stft_roundtrip(spec: SpectrogramModelSpec) {
    let win = spec.window_samples();
    let mut signal = vec![0.0f32; win * 2];
    for i in 0..win {
        let t = i as f32 / SAMPLE_RATE as f32;
        signal[i * 2] = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
        signal[i * 2 + 1] = 0.3 * (2.0 * std::f32::consts::PI * 880.0 * t).cos();
    }

    let mut proc = StereoStftProcessor::new(spec);
    let mut tensor = vec![0.0f32; 4 * spec.dim_f * spec.dim_t];
    let mut reconstructed = vec![0.0f32; win * 2];

    proc.forward_stereo(&signal, &mut tensor).unwrap();
    proc.inverse_stereo(&tensor, &mut reconstructed).unwrap();

    // Frame 255 ends at `255 * hop + n_fft`; after subtracting `pad = n_fft / 2`,
    // full COLA overlap covers `[0 .. win - hop_length - pad]`.
    let check_end = (win - spec.hop_length - spec.n_fft / 2) * 2;
    let max_err = signal[..check_end]
        .iter()
        .zip(&reconstructed[..check_end])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);

    assert!(
        max_err < 1e-4,
        "STFT roundtrip error too high for {:?}: {max_err}",
        spec
    );
}

#[test]
fn dttnet_stft_roundtrip_is_accurate() {
    assert_stft_roundtrip(SpectrogramModelSpec::dttnet());
}

#[test]
fn mdx_stft_roundtrip_is_accurate() {
    assert_stft_roundtrip(SpectrogramModelSpec::mdx_net());
}
