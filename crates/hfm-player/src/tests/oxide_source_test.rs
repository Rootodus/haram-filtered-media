use super::*;
use oxideav::core::CodecId;

fn make_audio_params(fmt: SampleFormat, channels: u16, rate: u32) -> CodecParameters {
    let mut params = CodecParameters::audio(CodecId::new("aac")).channels(channels);
    params.sample_format = Some(fmt);
    params.sample_rate = Some(rate);
    params
}

#[test]
fn test_audio_frame_to_stereo_f32_empty_returns_empty() {
    let params = make_audio_params(SampleFormat::F32P, 2, SAMPLE_RATE);
    let empty_samples = AudioFrame {
        data: vec![vec![0u8; 16]],
        samples: 0,
        pts: Some(0),
    };
    assert!(
        audio_frame_to_stereo_f32(&empty_samples, &params)
            .unwrap()
            .is_empty()
    );

    let empty_data = AudioFrame {
        data: vec![],
        samples: 4,
        pts: Some(0),
    };
    assert!(
        audio_frame_to_stereo_f32(&empty_data, &params)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn test_audio_frame_to_stereo_f32_s16_interleaved_and_f32p_planar() {
    // 1. Interleaved S16 stereo: 2 frames -> [L0=-32768 (-1.0), R0=0 (0.0), L1=16384 (0.5), R1=-16384 (-0.5)]
    let s16_samples: [i16; 4] = [-32768, 0, 16384, -16384];
    let s16_bytes: Vec<u8> = s16_samples.iter().flat_map(|s| s.to_ne_bytes()).collect();
    let s16_frame = AudioFrame {
        data: vec![s16_bytes],
        samples: 2,
        pts: Some(0),
    };
    let s16_params = make_audio_params(SampleFormat::S16, 2, SAMPLE_RATE);
    let out_s16 = audio_frame_to_stereo_f32(&s16_frame, &s16_params).unwrap();
    assert_eq!(out_s16, vec![-1.0, 0.0, 0.5, -0.5]);

    // 2. Planar F32P stereo: 2 frames -> left=[0.25, -0.75], right=[-0.25, 0.75]
    let left_bytes: Vec<u8> = [0.25f32, -0.75f32]
        .iter()
        .flat_map(|f| f.to_ne_bytes())
        .collect();
    let right_bytes: Vec<u8> = [-0.25f32, 0.75f32]
        .iter()
        .flat_map(|f| f.to_ne_bytes())
        .collect();
    let f32p_frame = AudioFrame {
        data: vec![left_bytes, right_bytes],
        samples: 2,
        pts: Some(0),
    };
    let f32p_params = make_audio_params(SampleFormat::F32P, 2, SAMPLE_RATE);
    let out_f32p = audio_frame_to_stereo_f32(&f32p_frame, &f32p_params).unwrap();
    assert_eq!(out_f32p, vec![0.25, -0.25, -0.75, 0.75]);
}

#[test]
fn test_audio_frame_to_stereo_f32_mono_u8_upmixes_to_stereo() {
    // U8 silence is 128 (0.0), max is 255 (~0.992), min is 0 (-1.0)
    let u8_frame = AudioFrame {
        data: vec![vec![128, 0]],
        samples: 2,
        pts: Some(0),
    };
    let u8_params = make_audio_params(SampleFormat::U8, 1, SAMPLE_RATE);
    let out = audio_frame_to_stereo_f32(&u8_frame, &u8_params).unwrap();
    // Each mono sample duplicates to [L, R]
    assert_eq!(out, vec![0.0, 0.0, -1.0, -1.0]);
}
