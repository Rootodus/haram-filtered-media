//! Control panel (`hfm-gui`) HTTP management protocol for `/server/*` and `/models/config`.
//!
//! Keep in sync with `crates/hfm-gui/src/ipc.rs`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerStatusResponse {
    pub pid: u32,
    pub port: u16,
    pub lan_mode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lan_ip: Option<String>,
    pub vision_loaded: bool,
    pub audio_active: bool,
    pub text_loaded: bool,
    pub vision_backend: String,
    pub audio_backend: String,
    pub audio_model: String,
    pub available_audio_models: Vec<String>,
    pub image_clients: usize,
    pub media_clients: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerLogsResponse {
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfigRequest {
    #[serde(default)]
    pub vision_backend: Option<String>,
    #[serde(default)]
    pub audio_backend: Option<String>,
    #[serde(default)]
    pub audio_model: Option<String>,
}
