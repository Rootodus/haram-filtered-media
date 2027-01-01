//! Browser extension (`hfm-extension`) wire protocol for `/ws/image`, `/ws/text`,
//! `/ws/media`, and `/models/*`.
//!
//! Keep in sync with `extensions/hfm-extension/utils/protocol.ts`.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

// ============================================================================
// `/ws/image` Wire Protocol
// ============================================================================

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

// ============================================================================
// `/models/*` Extension Status & Toggle Protocol
// ============================================================================

/// Model identifiers supported by `/models/status` and `/models/toggle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelKind {
    Vision,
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

// ============================================================================
// `/ws/media` Wire Protocol
// ============================================================================

/// 18-byte binary header for `/ws/media` server -> client media packets:
/// `[stream: u8 (0=video, 1=audio)][format: u8][pts_ns: u64 LE (2..10)][generation: u64 LE (10..18)]`
pub const MEDIA_HEADER_LEN: usize = 18;

pub const MEDIA_STREAM_VIDEO: u8 = 0;
pub const MEDIA_STREAM_AUDIO: u8 = 1;

/// Video formats: 0 = raw RGBA (`960x540x4`), 1 = JPEG/WebP encoded bytes.
pub const MEDIA_VIDEO_FORMAT_RGBA: u8 = 0;
pub const MEDIA_VIDEO_FORMAT_ENCODED: u8 = 1;

/// Audio format: 0 = interleaved stereo `f32` LE PCM at 44.1 kHz.
pub const MEDIA_AUDIO_FORMAT_F32LE: u8 = 0;

/// Pack an 18-byte binary media header + payload (`video` or `audio` chunk).
pub fn build_media_packet(
    stream: u8,
    format: u8,
    pts_ns: u64,
    generation: u64,
    payload: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(MEDIA_HEADER_LEN + payload.len());
    out.push(stream);
    out.push(format);
    out.extend_from_slice(&pts_ns.to_le_bytes());
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Client -> Server JSON control messages over `/ws/media`.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MediaClientMsg {
    LoadUrl {
        url: String,
        #[serde(default)]
        prefer_h264: Option<bool>,
        #[serde(default)]
        vision: Option<bool>,
        #[serde(default)]
        audio: Option<bool>,
    },
    LoadBrowserFile {
        name: String,
        size: u64,
        #[serde(default)]
        vision: Option<bool>,
        #[serde(default)]
        audio: Option<bool>,
    },
    /// Response from browser to a `read_range` request (base64 payload).
    FileRangeData {
        req_id: u64,
        data_b64: String,
        #[serde(default)]
        error: Option<String>,
    },
    Play,
    Pause,
    Seek {
        delta_ns: i64,
    },
    SetFilters {
        #[serde(default)]
        vision: Option<bool>,
        #[serde(default)]
        audio: Option<bool>,
    },
    AudioProgress {
        frames: usize,
    },
}

/// Server -> Client JSON status/event messages over `/ws/media`.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MediaServerMsg {
    Loaded {
        title: String,
        duration_ns: u64,
        has_audio: bool,
    },
    State {
        state: String,
        buffering: bool,
        position_ns: u64,
    },
    ReadRange {
        req_id: u64,
        offset: u64,
        length: usize,
    },
    Eos,
    Error {
        message: String,
    },
}
