// ============================================================================
// ASSET ACKNOWLEDGMENT & ATTRIBUTION:
// This module utilizes the PPHumanSeg (Paddle-to-ONNX) model, licensed under Apache 2.0.
// Source: https://huggingface.co/opencv/human_segmentation_pphumanseg/resolve/main/human_segmentation_pphumanseg_2023mar.onnx
//
// This model replaces previous architectures to bypass custom PyTorch coordinate
// transformations (e.g., pytorch_half_pixel), enabling native, zero-CPU-fallback
// execution on Intel Iris Xe hardware via DirectML.
// ============================================================================

use crate::{SessionConfig, VideoFilter, build_session};
use anyhow::{Result, anyhow};
use ort::{
    self,
    session::Session,
    value::{Value, ValueType},
};
use parking_lot::Mutex;

pub struct PeopleSegFilter {
    session: Mutex<Session>,
    input_name: String,
    output_name: String,
    model_h: usize,
    model_w: usize,
    num_classes: usize,
    mask_threshold: f32,
    dilation_kernel_size: u32,
    dilation_iterations: u32,
    mask_low: Mutex<Vec<u8>>,
    src_y_map: Mutex<Option<Vec<usize>>>,
    src_x_map: Mutex<Option<Vec<usize>>>,
}

impl PeopleSegFilter {
    /// Create a new PPHumanSeg filter.
    /// If `config` is `None`, uses the platform default.
    pub fn new(path: &str, config: Option<SessionConfig>) -> Result<Self> {
        let session = match config {
            Some(cfg) => build_session(path, cfg)?,
            None => crate::init_session(path)?,
        };

        let input_name = session.inputs()[0].name().to_string();
        let output_name = session.outputs()[0].name().to_string();

        let input_shape = match session.inputs()[0].dtype() {
            ValueType::Tensor { shape, .. } => shape,
            _ => return Err(anyhow!("Expected tensor input")),
        };

        if input_shape.len() != 4 {
            return Err(anyhow!("Expected input tensor of rank 4"));
        }

        let batch = input_shape[0];
        let channels = input_shape[1];
        let height = input_shape[2];
        let width = input_shape[3];

        if batch != 1 {
            return Err(anyhow!("Batch dimension must be 1 (got {})", batch));
        }
        if channels != 3 {
            return Err(anyhow!("Channel dimension must be 3 (got {})", channels));
        }
        if height <= 0 || width <= 0 {
            return Err(anyhow!("Height and width must be positive integers"));
        }

        let model_h = height as usize;
        let model_w = width as usize;
        let plane_stride = model_h * model_w;

        let output_shape = match session.outputs()[0].dtype() {
            ValueType::Tensor { shape, .. } => shape,
            _ => return Err(anyhow!("Expected tensor output")),
        };
        let num_classes = if output_shape.len() == 4 {
            output_shape[1] as usize
        } else {
            2
        };

        if num_classes < 2 {
            return Err(anyhow!("Expected at least 2 output classes"));
        }

        println!(
            "DEBUG: PPHumanSeg model – input: {}x{}, classes: {}",
            model_h, model_w, num_classes
        );

        Ok(Self {
            session: Mutex::new(session),
            input_name,
            output_name,
            model_h,
            model_w,
            num_classes,
            mask_threshold: 0.5,
            dilation_kernel_size: 3,
            dilation_iterations: 0, // disabled by default – enable if needed
            mask_low: Mutex::new(Vec::with_capacity(plane_stride)),
            src_y_map: Mutex::new(None),
            src_x_map: Mutex::new(None),
        })
    }

    /// Build nearest-neighbour row and column maps for a given target resolution.
    fn build_nearest_maps(&self, target_w: usize, target_h: usize) -> (Vec<usize>, Vec<usize>) {
        let model_w = self.model_w;
        let model_h = self.model_h;

        let src_y_map: Vec<usize> = (0..target_h).map(|y| (y * model_h) / target_h).collect();
        let src_x_map: Vec<usize> = (0..target_w).map(|x| (x * model_w) / target_w).collect();

        (src_y_map, src_x_map)
    }

    /// Dilate a binary mask using a square kernel. (Kept for optional use)
    fn dilate_mask(
        mask: &[u8],
        width: usize,
        height: usize,
        kernel_size: usize,
        iterations: usize,
    ) -> Vec<u8> {
        if mask.is_empty() || width == 0 || height == 0 || iterations == 0 {
            return mask.to_vec();
        }
        let mut output = mask.to_vec();
        let half = kernel_size / 2;
        for _ in 0..iterations {
            let mut temp = vec![0u8; width * height];
            for y in 0..height {
                let row_offset = y * width;
                let mut active_ones = 0;
                for x in 0..=half.min(width - 1) {
                    if output[row_offset + x] == 1 {
                        active_ones += 1;
                    }
                }
                for x in 0..width {
                    if active_ones > 0 {
                        temp[row_offset + x] = 1;
                    }
                    if x >= half && output[row_offset + (x - half)] == 1 {
                        active_ones -= 1;
                    }
                    if x + half + 1 < width && output[row_offset + (x + half + 1)] == 1 {
                        active_ones += 1;
                    }
                }
            }
            let mut new_output = vec![0u8; width * height];
            for x in 0..width {
                let mut active_ones = 0;
                for y in 0..=half.min(height - 1) {
                    if temp[y * width + x] == 1 {
                        active_ones += 1;
                    }
                }
                for y in 0..height {
                    if active_ones > 0 {
                        new_output[y * width + x] = 1;
                    }
                    if y >= half && temp[(y - half) * width + x] == 1 {
                        active_ones -= 1;
                    }
                    if y + half + 1 < height && temp[(y + half + 1) * width + x] == 1 {
                        active_ones += 1;
                    }
                }
            }
            output = new_output;
        }
        output
    }

    /// Resize RGBA image of arbitrary positive dimensions to `(model_w, model_h)`
    /// and convert to planar `[3, model_h, model_w]` f32 normalized to `0.0..=1.0`.
    pub(crate) fn preprocess_rgba_to_planar(
        rgba: &[u8],
        orig_w: usize,
        orig_h: usize,
        model_w: usize,
        model_h: usize,
    ) -> Vec<f32> {
        let plane_stride = model_h * model_w;
        let mut input_buf = vec![0.0f32; 3 * plane_stride];

        // Fast path when caller already resized to exact model dimensions (e.g. 192x192).
        if orig_w == model_w && orig_h == model_h {
            for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
                input_buf[i] = px[0] as f32 / 255.0;
                input_buf[plane_stride + i] = px[1] as f32 / 255.0;
                input_buf[2 * plane_stride + i] = px[2] as f32 / 255.0;
            }
            return input_buf;
        }

        for y_out in 0..model_h {
            let start_y = (y_out * orig_h) / model_h;
            let end_y = (((y_out + 1) * orig_h) / model_h)
                .max(start_y + 1)
                .min(orig_h);
            let actual_h = end_y - start_y;

            for x_out in 0..model_w {
                let start_x = (x_out * orig_w) / model_w;
                let end_x = (((x_out + 1) * orig_w) / model_w)
                    .max(start_x + 1)
                    .min(orig_w);
                let actual_w = end_x - start_x;

                let mut sum_r = 0u32;
                let mut sum_g = 0u32;
                let mut sum_b = 0u32;

                for sy in start_y..end_y {
                    let row_offset = sy * orig_w * 4;
                    for sx in start_x..end_x {
                        let idx = row_offset + sx * 4;
                        sum_r += rgba[idx] as u32;
                        sum_g += rgba[idx + 1] as u32;
                        sum_b += rgba[idx + 2] as u32;
                    }
                }

                let target_idx = y_out * model_w + x_out;
                let denom = (actual_w * actual_h) as f32 * 255.0;
                input_buf[target_idx] = sum_r as f32 / denom;
                input_buf[plane_stride + target_idx] = sum_g as f32 / denom;
                input_buf[2 * plane_stride + target_idx] = sum_b as f32 / denom;
            }
        }

        input_buf
    }

    /// Run preprocessing + ONNX inference and return the binary mask (`0` or `1`)
    /// at model resolution (`model_w * model_h`).
    fn infer_person_mask(&self, rgba: &[u8], orig_w: usize, orig_h: usize) -> Result<Vec<u8>> {
        anyhow::ensure!(
            orig_w > 0 && orig_h > 0,
            "Invalid image dimensions: {orig_w}x{orig_h}"
        );
        anyhow::ensure!(
            rgba.len() == orig_w * orig_h * 4,
            "Buffer size mismatch: expected {}, got {}",
            orig_w * orig_h * 4,
            rgba.len()
        );

        let model_h = self.model_h;
        let model_w = self.model_w;
        let plane_stride = model_h * model_w;

        let input_buf = Self::preprocess_rgba_to_planar(rgba, orig_w, orig_h, model_w, model_h);
        let input_tensor = Value::from_array(([1, 3, model_h, model_w], input_buf))?;

        let mut session_guard = self.session.lock();
        let outputs = session_guard.run(ort::inputs![self.input_name.as_str() => input_tensor])?;
        let output_tensor = outputs
            .get(self.output_name.as_str())
            .ok_or_else(|| anyhow!("Output tensor missing"))?;
        let (_, raw_slice) = output_tensor.try_extract_tensor::<f32>()?;

        let view =
            ndarray::ArrayView4::from_shape((1, self.num_classes, model_h, model_w), raw_slice)
                .map_err(|e| anyhow!("Shape error: {:?}", e))?;

        let mut mask = vec![0u8; plane_stride];
        for y in 0..model_h {
            let row = y * model_w;
            for x in 0..model_w {
                let confidence = view[[0, 1, y, x]];
                mask[row + x] = u8::from(confidence > self.mask_threshold);
            }
        }

        Ok(mask)
    }

    /// Compute the fraction (`0.0..=1.0`) of pixels classified as a person.
    pub fn person_coverage_ratio(&self, rgba: &[u8], width: u32, height: u32) -> Result<f32> {
        let mask = self.infer_person_mask(rgba, width as usize, height as usize)?;
        let person_pixels = mask.iter().filter(|&&v| v == 1).count();
        Ok(person_pixels as f32 / mask.len() as f32)
    }

    /// Returns `true` when `person_coverage_ratio` meets or exceeds `min_coverage`.
    pub fn contains_person(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        min_coverage: f32,
    ) -> Result<bool> {
        Ok(self.person_coverage_ratio(rgba, width, height)? >= min_coverage)
    }
}

impl VideoFilter for PeopleSegFilter {
    fn filter_frame(&self, rgba: &mut [u8], width: u32, height: u32) -> Result<()> {
        let orig_w = width as usize;
        let orig_h = height as usize;

        let mut mask = self.infer_person_mask(rgba, orig_w, orig_h)?;

        if self.dilation_iterations > 0 && self.dilation_kernel_size > 1 {
            mask = Self::dilate_mask(
                &mask,
                self.model_w,
                self.model_h,
                self.dilation_kernel_size as usize,
                self.dilation_iterations as usize,
            );
        }

        // Reuse mask_low buffer to keep existing field active without extra allocations
        {
            let mut mask_low = self.mask_low.lock();
            mask_low.clear();
            mask_low.extend_from_slice(&mask);
        }

        let mut y_guard = self.src_y_map.lock();
        let mut x_guard = self.src_x_map.lock();

        if y_guard.is_none() || x_guard.is_none() {
            let (y_map, x_map) = self.build_nearest_maps(orig_w, orig_h);
            *y_guard = Some(y_map);
            *x_guard = Some(x_map);
        }

        let src_y_map = y_guard.as_ref().unwrap();
        let src_x_map = x_guard.as_ref().unwrap();
        let model_w = self.model_w;

        anyhow::ensure!(src_y_map.len() == orig_h, "src_y_map length mismatch");
        anyhow::ensure!(src_x_map.len() == orig_w, "src_x_map length mismatch");

        for (&src_y, dst_row) in src_y_map.iter().zip(rgba.chunks_exact_mut(orig_w * 4)) {
            let src_row = src_y * model_w;
            for (&src_x, px) in src_x_map.iter().zip(dst_row.as_chunks_mut::<4>().0) {
                if mask[src_row + src_x] == 1 {
                    *px = [0, 0, 0, 255];
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/ml_peopleseg_test.rs"]
mod tests;
