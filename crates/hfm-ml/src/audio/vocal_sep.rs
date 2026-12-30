//! Spectrogram-based vocal isolation (DTTNet & UVR MDX-Net).
//!
//! Computes stereo STFT -> ONNX `[1, 4, dim_f, dim_t]` -> stereo iSTFT
//! with 25% overlap-add across windows.

use crate::{ExecutionProvider, SessionConfig, build_session, ort};
use anyhow::{Result, anyhow};
use ort::session::Session;
use ort::value::TensorRef;
use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

const OVERLAP_RATIO: f32 = 0.25;

/// STFT and tensor dimensions for a spectrogram-domain vocal model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpectrogramSpec {
    pub n_fft: usize,
    pub hop_length: usize,
    pub dim_f: usize,
    pub dim_t: usize,
}

impl SpectrogramSpec {
    /// Spec for `dttnet_vocals.onnx` (`vocalsg32_ep4082.ckpt`).
    pub const fn dttnet() -> Self {
        Self {
            n_fft: 6144,
            hop_length: 1024,
            dim_f: 2048,
            dim_t: 256,
        }
    }

    /// Spec for `Kim_Vocal_2.onnx` and `UVR-MDX-NET-Voc_FT.onnx`.
    pub const fn mdx_net() -> Self {
        Self {
            n_fft: 7680,
            hop_length: 1024,
            dim_f: 3072,
            dim_t: 256,
        }
    }

    /// Number of stereo sample frames per inference window (`256 * 1024 = 262,144` @ 44.1 kHz).
    pub const fn window_samples(&self) -> usize {
        self.dim_t * self.hop_length
    }
}

/// Supported vocal-isolation ONNX models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VocalModel {
    /// Default model; fastest on CPU (`0.816x` RTF with `Level3` fusion, ~5M parameters).
    #[default]
    DttnetVocals,
    /// Fastest measured on Intel Iris Xe iGPU via OpenVINO (`0.148x–0.150x` RTF, `2.19–2.50s` cold-start).
    UvrMdxVocFt,
    /// Alternative MDX-Net vocal model (`0.154x` RTF on Intel Iris Xe via OpenVINO).
    KimVocal2,
}

impl VocalModel {
    pub const ALL: [Self; 3] = [Self::DttnetVocals, Self::UvrMdxVocFt, Self::KimVocal2];

    pub const fn filename(self) -> &'static str {
        match self {
            Self::DttnetVocals => "dttnet_vocals.onnx",
            Self::UvrMdxVocFt => "UVR-MDX-NET-Voc_FT.onnx",
            Self::KimVocal2 => "Kim_Vocal_2.onnx",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::DttnetVocals => "DTTNet Vocals (Default)",
            Self::UvrMdxVocFt => "UVR-MDX-NET Voc FT",
            Self::KimVocal2 => "Kim Vocal 2",
        }
    }

    pub const fn spec(self) -> SpectrogramSpec {
        match self {
            Self::DttnetVocals => SpectrogramSpec::dttnet(),
            Self::UvrMdxVocFt | Self::KimVocal2 => SpectrogramSpec::mdx_net(),
        }
    }
}

/// Configuration for `VocalSepFilter`.
#[derive(Debug, Clone)]
pub struct VocalSepConfig {
    pub model_path: String,
    pub provider: ExecutionProvider,
    pub spec: SpectrogramSpec,
}

impl VocalSepConfig {
    pub fn to_session_config(&self) -> SessionConfig {
        let mut cfg = SessionConfig::audio_default();
        cfg.optimization_level = self.provider.default_optimization_level();
        cfg.provider = self.provider.clone();
        cfg
    }
}

/// Reusable stereo STFT / iSTFT processor matching `torch.stft(..., center=True)`.
pub struct StereoStft {
    spec: SpectrogramSpec,
    window: Vec<f32>,
    r2c: Arc<dyn RealToComplex<f32>>,
    c2r: Arc<dyn ComplexToReal<f32>>,
    time_buf: Vec<f32>,
    freq_buf: Vec<Complex32>,
    padded_mono: Vec<f32>,
    cola_norm: Vec<f32>,
}

impl StereoStft {
    pub fn new(spec: SpectrogramSpec) -> Self {
        let n_fft = spec.n_fft;
        let hop = spec.hop_length;
        let win_samples = spec.window_samples();
        let pad = n_fft / 2;
        let padded_len = win_samples + 2 * pad;

        let window: Vec<f32> = (0..n_fft)
            .map(|i| 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / n_fft as f32).cos()))
            .collect();

        let mut cola_norm = vec![0.0f32; padded_len];
        for frame_idx in 0..spec.dim_t {
            let start = frame_idx * hop;
            for i in 0..n_fft {
                cola_norm[start + i] += window[i] * window[i];
            }
        }

        let mut planner = RealFftPlanner::<f32>::new();
        let r2c = planner.plan_fft_forward(n_fft);
        let c2r = planner.plan_fft_inverse(n_fft);

        let time_buf = r2c.make_input_vec();
        let freq_buf = r2c.make_output_vec();

        Self {
            spec,
            window,
            r2c,
            c2r,
            time_buf,
            freq_buf,
            padded_mono: vec![0.0f32; padded_len],
            cola_norm,
        }
    }

    /// Forward STFT on interleaved stereo `[L0, R0, L1, R1, ...]` (`window_samples * 2` floats)
    /// into planar `[1, 4, dim_f, dim_t]` (`[L_real, L_imag, R_real, R_imag]`).
    pub fn forward_stereo(&mut self, interleaved: &[f32], tensor_out: &mut [f32]) -> Result<()> {
        let win_samples = self.spec.window_samples();
        let dim_f = self.spec.dim_f;
        let dim_t = self.spec.dim_t;
        let channel_stride = dim_f * dim_t;

        if interleaved.len() != win_samples * 2 {
            return Err(anyhow!(
                "Expected {} interleaved samples, got {}",
                win_samples * 2,
                interleaved.len()
            ));
        }
        if tensor_out.len() != 4 * channel_stride {
            return Err(anyhow!(
                "Expected {} tensor elements, got {}",
                4 * channel_stride,
                tensor_out.len()
            ));
        }

        for ch in 0..2 {
            self.fill_reflect_padded(interleaved, ch);
            let real_offset = (ch * 2) * channel_stride;
            let imag_offset = (ch * 2 + 1) * channel_stride;

            for t in 0..dim_t {
                let start = t * self.spec.hop_length;
                for i in 0..self.spec.n_fft {
                    self.time_buf[i] = self.padded_mono[start + i] * self.window[i];
                }
                self.r2c
                    .process(&mut self.time_buf, &mut self.freq_buf)
                    .map_err(|e| anyhow!("r2c FFT failed: {e}"))?;

                for (f, &c) in self.freq_buf.iter().enumerate().take(dim_f) {
                    let idx = f * dim_t + t;
                    tensor_out[real_offset + idx] = c.re;
                    tensor_out[imag_offset + idx] = c.im;
                }
            }
        }

        Ok(())
    }

    /// Inverse STFT from `[1, 4, dim_f, dim_t]` into interleaved stereo (`window_samples * 2` floats).
    pub fn inverse_stereo(&mut self, tensor_in: &[f32], interleaved_out: &mut [f32]) -> Result<()> {
        let win_samples = self.spec.window_samples();
        let n_fft = self.spec.n_fft;
        let hop = self.spec.hop_length;
        let dim_f = self.spec.dim_f;
        let dim_t = self.spec.dim_t;
        let channel_stride = dim_f * dim_t;
        let pad = n_fft / 2;
        let inv_n_fft = 1.0 / n_fft as f32;

        if tensor_in.len() != 4 * channel_stride {
            return Err(anyhow!(
                "Expected {} tensor elements, got {}",
                4 * channel_stride,
                tensor_in.len()
            ));
        }
        if interleaved_out.len() != win_samples * 2 {
            return Err(anyhow!(
                "Expected {} interleaved output samples, got {}",
                win_samples * 2,
                interleaved_out.len()
            ));
        }

        for ch in 0..2 {
            self.padded_mono.fill(0.0);
            let real_offset = (ch * 2) * channel_stride;
            let imag_offset = (ch * 2 + 1) * channel_stride;

            for t in 0..dim_t {
                self.freq_buf.fill(Complex32::new(0.0, 0.0));
                for (f, slot) in self.freq_buf.iter_mut().enumerate().take(dim_f) {
                    let idx = f * dim_t + t;
                    *slot =
                        Complex32::new(tensor_in[real_offset + idx], tensor_in[imag_offset + idx]);
                }
                self.freq_buf[0].im = 0.0;
                if let Some(last) = self.freq_buf.last_mut() {
                    last.im = 0.0;
                }

                self.c2r
                    .process(&mut self.freq_buf, &mut self.time_buf)
                    .map_err(|e| anyhow!("c2r iFFT failed: {e}"))?;

                let start = t * hop;
                for i in 0..n_fft {
                    self.padded_mono[start + i] += self.time_buf[i] * inv_n_fft * self.window[i];
                }
            }

            for i in 0..win_samples {
                let p_idx = pad + i;
                let denom = self.cola_norm[p_idx].max(1e-8);
                interleaved_out[i * 2 + ch] = self.padded_mono[p_idx] / denom;
            }
        }

        Ok(())
    }

    fn fill_reflect_padded(&mut self, interleaved: &[f32], ch: usize) {
        let win_samples = self.spec.window_samples();
        let pad = self.spec.n_fft / 2;

        for i in 0..win_samples {
            self.padded_mono[pad + i] = interleaved[i * 2 + ch];
        }
        for i in 0..pad {
            let src = (pad - i).min(win_samples - 1);
            self.padded_mono[i] = self.padded_mono[pad + src];
        }
        for i in 0..pad {
            let src = win_samples.saturating_sub(2 + i);
            self.padded_mono[pad + win_samples + i] = self.padded_mono[pad + src];
        }
    }
}

/// Stateful streaming vocal isolation filter with 25% overlap-add buffering.
pub struct VocalSepFilter {
    session: Session,
    input_name: String,
    output_name: String,
    spec: SpectrogramSpec,
    hop_samples: usize,
    overlap_samples: usize,
    hann: Vec<f32>,
    stft: StereoStft,
    stft_in_buf: Vec<f32>,
    time_out_buf: Vec<f32>,
    input_buffer: Vec<f32>,
    overlap_out: Vec<f32>,
    weight_acc: Vec<f32>,
    is_first_chunk: bool,
}

impl VocalSepFilter {
    pub fn new(config: &VocalSepConfig) -> Result<Self> {
        let session = build_session(&config.model_path, config.to_session_config())?;
        let input_name = session.inputs()[0].name().to_string();
        let output_name = session.outputs()[0].name().to_string();

        let spec = config.spec;
        let window_samples = spec.window_samples();
        let hop_samples = ((window_samples as f32) * (1.0 - OVERLAP_RATIO)) as usize;
        let overlap_samples = window_samples - hop_samples;

        let hann: Vec<f32> = (0..window_samples)
            .map(|i| {
                0.5 * (1.0
                    - (2.0 * std::f32::consts::PI * i as f32 / (window_samples - 1) as f32).cos())
            })
            .collect();

        Ok(Self {
            session,
            input_name,
            output_name,
            spec,
            hop_samples,
            overlap_samples,
            hann,
            stft: StereoStft::new(spec),
            stft_in_buf: vec![0.0f32; 4 * spec.dim_f * spec.dim_t],
            time_out_buf: vec![0.0f32; window_samples * 2],
            input_buffer: Vec::new(),
            overlap_out: vec![0.0; window_samples * 2],
            weight_acc: vec![0.0; window_samples],
            is_first_chunk: true,
        })
    }

    /// Number of stereo sample frames emitted per completed hop (`196,608` @ 44.1 kHz).
    pub fn hop_samples(&self) -> usize {
        self.hop_samples
    }

    /// Reset internal overlap-add and input buffers (call on seek).
    pub fn reset(&mut self) {
        self.input_buffer.clear();
        self.overlap_out.fill(0.0);
        self.weight_acc.fill(0.0);
        self.is_first_chunk = true;
    }

    /// Push interleaved stereo `f32` samples and receive zero or more separated hop chunks.
    pub fn push_samples(&mut self, interleaved_stereo: &[f32]) -> Result<Vec<Vec<f32>>> {
        let window_samples = self.spec.window_samples();
        self.input_buffer.extend_from_slice(interleaved_stereo);

        let mut hops = Vec::new();
        while self.input_buffer.len() >= window_samples * 2 {
            run_window_inference(
                &mut self.session,
                &self.input_name,
                &self.output_name,
                &mut self.stft,
                &self.spec,
                &self.input_buffer[..window_samples * 2],
                &mut self.stft_in_buf,
                &mut self.time_out_buf,
            )?;

            for idx in 0..window_samples {
                let w = if self.is_first_chunk && idx < self.overlap_samples {
                    1.0
                } else {
                    self.hann[idx]
                };
                self.overlap_out[idx * 2] += self.time_out_buf[idx * 2] * w;
                self.overlap_out[idx * 2 + 1] += self.time_out_buf[idx * 2 + 1] * w;
                self.weight_acc[idx] += w;
            }
            self.is_first_chunk = false;

            let mut output_hop = vec![0.0; self.hop_samples * 2];
            for idx in 0..self.hop_samples {
                let norm = self.weight_acc[idx].max(1e-6);
                output_hop[idx * 2] = self.overlap_out[idx * 2] / norm;
                output_hop[idx * 2 + 1] = self.overlap_out[idx * 2 + 1] / norm;
            }

            self.overlap_out.drain(0..(self.hop_samples * 2));
            self.overlap_out.resize(window_samples * 2, 0.0);
            self.weight_acc.drain(0..self.hop_samples);
            self.weight_acc.resize(window_samples, 0.0);
            self.input_buffer.drain(0..(self.hop_samples * 2));

            hops.push(output_hop);
        }

        Ok(hops)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_window_inference(
    session: &mut Session,
    input_name: &str,
    output_name: &str,
    stft: &mut StereoStft,
    spec: &SpectrogramSpec,
    interleaved_in: &[f32],
    stft_buf: &mut [f32],
    interleaved_out: &mut [f32],
) -> Result<()> {
    stft.forward_stereo(interleaved_in, stft_buf)?;

    let input_tensor = TensorRef::from_array_view(([1, 4, spec.dim_f, spec.dim_t], &*stft_buf))
        .map_err(|e| anyhow!("Failed to create input tensor view: {e}"))?;

    let outputs = session
        .run(ort::inputs![input_name => input_tensor])
        .map_err(|e| anyhow!("Inference failed: {e}"))?;

    let output_tensor = outputs
        .get(output_name)
        .ok_or_else(|| anyhow!("Output tensor missing"))?;
    let (_, raw_slice) = output_tensor
        .try_extract_tensor::<f32>()
        .map_err(|e| anyhow!("Failed to extract output tensor: {e}"))?;

    stft.inverse_stereo(raw_slice, interleaved_out)?;
    Ok(())
}

#[cfg(test)]
#[path = "../tests/vocal_sep_test.rs"]
mod tests;
