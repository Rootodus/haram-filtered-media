use super::*;

const SAMPLE_RATE: u32 = 44_100;

fn assert_stft_roundtrip(spec: SpectrogramSpec) {
    let win = spec.window_samples();
    let mut signal = vec![0.0f32; win * 2];
    let f1 = 64.0 * SAMPLE_RATE as f32 / spec.n_fft as f32;
    let f2 = 128.0 * SAMPLE_RATE as f32 / spec.n_fft as f32;
    for i in 0..win {
        let t = i as f32 / SAMPLE_RATE as f32;
        signal[i * 2] = 0.5 * (2.0 * std::f32::consts::PI * f1 * t).sin();
        signal[i * 2 + 1] = 0.3 * (2.0 * std::f32::consts::PI * f2 * t).cos();
    }

    let mut proc = StereoStft::new(spec);
    let mut tensor = vec![0.0f32; 4 * spec.dim_f * spec.dim_t];
    let mut reconstructed = vec![0.0f32; win * 2];

    proc.forward_stereo(&signal, &mut tensor).unwrap();
    proc.inverse_stereo(&tensor, &mut reconstructed).unwrap();

    // Frame 0 starts at `0` in `padded_mono` (covering `[-pad .. +pad]`) with a slope
    // discontinuity at `i = pad` from reflection padding; bins > dim_f are zeroed,
    // so check interior `[pad .. win - hop_length - pad]` away from boundary kinks.
    let check_start = (spec.n_fft / 2) * 2;
    let check_end = (win - spec.hop_length - spec.n_fft / 2) * 2;
    let max_err = signal[check_start..check_end]
        .iter()
        .zip(&reconstructed[check_start..check_end])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);

    assert!(
        max_err < 1e-3,
        "STFT roundtrip error too high for {:?}: {max_err}",
        spec
    );
}

#[test]
fn dttnet_stft_roundtrip_is_accurate() {
    assert_stft_roundtrip(SpectrogramSpec::dttnet());
}

#[test]
fn mdx_stft_roundtrip_is_accurate() {
    assert_stft_roundtrip(SpectrogramSpec::mdx_net());
}
