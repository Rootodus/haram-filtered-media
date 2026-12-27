//! Wire protocol definitions for `/ws/image`, `/ws/text`, and `/models/*`.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// 13-byte binary header for `/ws/image` requests:
/// `[req_id: u64 LE (0..8)][format: u8 (8)][width: u16 LE (9..11)][height: u16 LE (11..13)]`
pub const IMAGE_HEADER_LEN: usize = 13;

/// Raw RGBA8888 pixels (`width * height * 4` bytes). Used on loopback (`127.0.0.1`).
pub const IMAGE_FORMAT_RGBA: u8 = 0;

/// Encoded image bytes (WebP, PNG, or JPEG). Used over LAN to save Wi-Fi bandwidth.
pub const IMAGE_FORMAT_ENCODED: u8 = 1;

/// Default coverage fraction (`0.0..=1.0`) above which an image is flagged unsafe.
pub const DEFAULT_MIN_PERSON_COVERAGE: f32 = 0.02;

/// Parsed binary frame received on `/ws/image`.
#[derive(Debug)]
pub struct ImageFrameRequest {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl ImageFrameRequest {
    /// Decode a binary WebSocket message into validated RGBA bytes.
    pub fn from_binary(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < IMAGE_HEADER_LEN {
            bail!(
                "Image frame too short: {} bytes (expected at least {})",
                bytes.len(),
                IMAGE_HEADER_LEN
            );
        }

        let id = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
        let format = bytes[8];
        let width = u16::from_le_bytes(bytes[9..11].try_into().unwrap()) as u32;
        let height = u16::from_le_bytes(bytes[11..13].try_into().unwrap()) as u32;
        let payload = &bytes[IMAGE_HEADER_LEN..];

        if width == 0 || height == 0 {
            bail!("Invalid image dimensions: {width}x{height}");
        }

        match format {
            IMAGE_FORMAT_RGBA => {
                let expected = (width as usize) * (height as usize) * 4;
                if payload.len() != expected {
                    bail!(
                        "RGBA payload size mismatch: expected {expected}, got {}",
                        payload.len()
                    );
                }
                Ok(Self {
                    id,
                    width,
                    height,
                    rgba: payload.to_vec(),
                })
            }
            IMAGE_FORMAT_ENCODED => {
                let dyn_img = image::load_from_memory(payload)
                    .map_err(|e| anyhow::anyhow!("Failed to decode encoded image: {e}"))?;
                let rgba_img = dyn_img.to_rgba8();
                let (w, h) = rgba_img.dimensions();
                Ok(Self {
                    id,
                    width: w,
                    height: h,
                    rgba: rgba_img.into_raw(),
                })
            }
            other => bail!("Unsupported image format byte: {other}"),
        }
    }
}

/// JSON response sent back over `/ws/image`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageFilterResponse {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safe: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Model identifiers supported by `/models/status` and `/models/toggle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelKind {
    Vision,
    Audio,
    Text,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelsStatusResponse {
    pub vision: bool,
    pub audio: bool,
    pub text: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelToggleRequest {
    pub model: ModelKind,
    pub enabled: bool,
}
