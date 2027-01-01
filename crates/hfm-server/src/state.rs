//! Shared server state holding active worker handles, auth token, and runtime logs.

use crate::cli::detect_lan_ip;
use crate::protocol::{ModelsStatusResponse, ServerStatusResponse};
use crate::setup;
use crate::workers::{TextWorker, VisionWorker};
use anyhow::Result;
use hfm_ml::{ExecutionProvider, SessionConfig, VocalModel, VocalSepConfig};
use parking_lot::{Mutex, RwLock};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use tokio::sync::{Mutex as AsyncMutex, Notify};

const MAX_LOG_LINES: usize = 200;

/// RAII guard that decrements active `/ws/image` clients on drop.
pub struct ImageClientGuard(Arc<ServerState>);

impl Drop for ImageClientGuard {
    fn drop(&mut self) {
        self.0.image_clients.fetch_sub(1, Ordering::AcqRel);
    }
}

/// RAII guard that decrements active `/ws/media` clients on drop.
pub struct MediaClientGuard(Arc<ServerState>);

impl Drop for MediaClientGuard {
    fn drop(&mut self) {
        self.0.media_clients.fetch_sub(1, Ordering::AcqRel);
    }
}

/// RAII guard that releases the single-session `/ws/media` lock on drop.
pub struct MediaSessionGuard(Arc<ServerState>);

impl Drop for MediaSessionGuard {
    fn drop(&mut self) {
        self.0.media_active.store(false, Ordering::Release);
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendChoice {
    Cpu = 0,
    Gpu = 1,
}

impl BackendChoice {
    pub const ALL: [Self; 2] = [Self::Gpu, Self::Cpu];

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Gpu,
            _ => Self::Cpu,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Gpu => Self::gpu_label(),
        }
    }

    pub const fn gpu_label() -> &'static str {
        #[cfg(target_os = "windows")]
        {
            "DirectML"
        }
        #[cfg(target_os = "linux")]
        {
            "OpenVINO (GPU)"
        }
        #[cfg(target_vendor = "apple")]
        {
            "CoreML"
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_vendor = "apple")))]
        {
            "CPU"
        }
    }

    fn platform_gpu_provider() -> ExecutionProvider {
        #[cfg(target_os = "windows")]
        {
            ExecutionProvider::DirectML
        }
        #[cfg(target_os = "linux")]
        {
            ExecutionProvider::OpenVINO {
                device: "GPU".to_string(),
            }
        }
        #[cfg(target_vendor = "apple")]
        {
            ExecutionProvider::CoreML
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_vendor = "apple")))]
        {
            ExecutionProvider::Cpu
        }
    }

    pub fn to_vision_config(self) -> SessionConfig {
        let mut cfg = SessionConfig::video_default();
        cfg.provider = match self {
            Self::Cpu => ExecutionProvider::Cpu,
            Self::Gpu => Self::platform_gpu_provider(),
        };
        cfg.optimization_level = cfg.provider.default_optimization_level();
        cfg
    }

    pub fn to_audio_provider(self) -> ExecutionProvider {
        match self {
            Self::Cpu => ExecutionProvider::Cpu,
            Self::Gpu => Self::platform_gpu_provider(),
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
        }
    }

    pub fn from_key(val: &str) -> Option<Self> {
        match val.to_ascii_lowercase().as_str() {
            "cpu" => Some(Self::Cpu),
            "gpu" => Some(Self::Gpu),
            _ => None,
        }
    }
}

pub fn vocal_model_key(model: VocalModel) -> &'static str {
    match model {
        VocalModel::DttnetVocals => "dttnet",
        VocalModel::UvrMdxVocFt => "mdx",
        VocalModel::KimVocal2 => "kim",
    }
}

pub fn parse_vocal_model_key(val: &str) -> Option<VocalModel> {
    match val.to_ascii_lowercase().as_str() {
        "dttnet" | "dttnet_vocals" => Some(VocalModel::DttnetVocals),
        "mdx" | "uvr" | "uvr-mdx-net-voc-ft" | "uvr_mdx_voc_ft" => Some(VocalModel::UvrMdxVocFt),
        "kim" | "kim_vocal_2" | "kim-vocal-2" => Some(VocalModel::KimVocal2),
        _ => None,
    }
}

fn vocal_model_to_u8(model: VocalModel) -> u8 {
    match model {
        VocalModel::DttnetVocals => 0,
        VocalModel::UvrMdxVocFt => 1,
        VocalModel::KimVocal2 => 2,
    }
}

fn vocal_model_from_u8(v: u8) -> VocalModel {
    match v {
        1 => VocalModel::UvrMdxVocFt,
        2 => VocalModel::KimVocal2,
        _ => VocalModel::DttnetVocals,
    }
}

pub struct ServerState {
    pub token: String,
    pub port: u16,
    pub lan_mode: bool,
    pub shutdown_notify: Arc<Notify>,
    pub vision: RwLock<Option<VisionWorker>>,
    pub vision_init_lock: AsyncMutex<()>,
    pub text: RwLock<Option<TextWorker>>,
    pub text_init_lock: AsyncMutex<()>,
    pub vision_backend: AtomicU8,
    pub audio_backend: AtomicU8,
    pub audio_model: AtomicU8,
    pub image_clients: AtomicUsize,
    pub media_clients: AtomicUsize,
    pub media_active: AtomicBool,
    pub logs: Mutex<VecDeque<String>>,
}

impl ServerState {
    pub fn new(token: String, port: u16, lan_mode: bool) -> Arc<Self> {
        Arc::new(Self {
            token,
            port,
            lan_mode,
            shutdown_notify: Arc::new(Notify::new()),
            vision: RwLock::new(None),
            vision_init_lock: AsyncMutex::new(()),
            text: RwLock::new(None),
            text_init_lock: AsyncMutex::new(()),
            vision_backend: AtomicU8::new(BackendChoice::Cpu as u8),
            audio_backend: AtomicU8::new(BackendChoice::Cpu as u8),
            audio_model: AtomicU8::new(vocal_model_to_u8(VocalModel::default())),
            image_clients: AtomicUsize::new(0),
            media_clients: AtomicUsize::new(0),
            media_active: AtomicBool::new(false),
            logs: Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES)),
        })
    }

    pub fn track_image_client(state: &Arc<Self>) -> ImageClientGuard {
        state.image_clients.fetch_add(1, Ordering::AcqRel);
        ImageClientGuard(Arc::clone(state))
    }

    pub fn track_media_client(state: &Arc<Self>) -> MediaClientGuard {
        state.media_clients.fetch_add(1, Ordering::AcqRel);
        MediaClientGuard(Arc::clone(state))
    }

    pub fn try_acquire_media_session(state: &Arc<Self>) -> Option<MediaSessionGuard> {
        state
            .media_active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| MediaSessionGuard(Arc::clone(state)))
    }

    pub fn active_client_counts(&self) -> (usize, usize) {
        (
            self.image_clients.load(Ordering::Acquire),
            self.media_clients.load(Ordering::Acquire),
        )
    }

    pub fn vision_backend(&self) -> BackendChoice {
        BackendChoice::from_u8(self.vision_backend.load(Ordering::Acquire))
    }

    pub fn set_vision_backend(&self, choice: BackendChoice) {
        let prev = self.vision_backend.swap(choice as u8, Ordering::AcqRel);
        if prev != choice as u8 {
            self.unload_vision();
        }
    }

    pub fn audio_backend(&self) -> BackendChoice {
        BackendChoice::from_u8(self.audio_backend.load(Ordering::Acquire))
    }

    pub fn set_audio_backend(&self, choice: BackendChoice) {
        self.audio_backend.store(choice as u8, Ordering::Release);
    }

    pub fn audio_model(&self) -> VocalModel {
        vocal_model_from_u8(self.audio_model.load(Ordering::Acquire))
    }

    pub fn set_audio_model(&self, model: VocalModel) {
        self.audio_model
            .store(vocal_model_to_u8(model), Ordering::Release);
    }

    pub fn available_vocal_models() -> Vec<VocalModel> {
        let dev_fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../hfm-media");
        let found: Vec<VocalModel> = VocalModel::ALL
            .into_iter()
            .filter(|m| {
                hfm_ml::resolve_asset_path(
                    PathBuf::from("models").join(m.filename()),
                    Some(&dev_fallback),
                )
                .is_file()
            })
            .collect();

        if found.is_empty() {
            vec![VocalModel::default()]
        } else {
            found
        }
    }

    pub fn build_audio_config(&self) -> VocalSepConfig {
        let model = self.audio_model();
        let dev_fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../hfm-media");
        let model_path = hfm_ml::resolve_asset_path(
            PathBuf::from("models").join(model.filename()),
            Some(&dev_fallback),
        );
        VocalSepConfig {
            model_path: model_path.to_string_lossy().to_string(),
            provider: self.audio_backend().to_audio_provider(),
            spec: model.spec(),
        }
    }

    pub fn push_log(&self, line: impl Into<String>) {
        let mut logs = self.logs.lock();
        if logs.len() >= MAX_LOG_LINES {
            logs.pop_front();
        }
        logs.push_back(line.into());
    }

    pub fn models_status(&self) -> ModelsStatusResponse {
        ModelsStatusResponse {
            vision: self.vision.read().is_some(),
            audio: self.media_active.load(Ordering::Acquire),
            text: self.text.read().is_some(),
        }
    }

    pub fn server_status(&self) -> ServerStatusResponse {
        let (image_clients, media_clients) = self.active_client_counts();
        let lan_ip = if self.lan_mode {
            detect_lan_ip().map(|ip| ip.to_string())
        } else {
            None
        };

        let available_audio_models = Self::available_vocal_models()
            .into_iter()
            .map(|m| vocal_model_key(m).to_string())
            .collect();

        ServerStatusResponse {
            pid: std::process::id(),
            port: self.port,
            lan_mode: self.lan_mode,
            lan_ip,
            vision_loaded: self.vision.read().is_some(),
            audio_active: self.media_active.load(Ordering::Acquire),
            text_loaded: self.text.read().is_some(),
            vision_backend: self.vision_backend().as_key().to_string(),
            audio_backend: self.audio_backend().as_key().to_string(),
            audio_model: vocal_model_key(self.audio_model()).to_string(),
            available_audio_models,
            image_clients,
            media_clients,
        }
    }

    /// Return an active `VisionWorker`, auto-loading `PeopleSegFilter` on first call
    /// while coalescing concurrent initialization attempts behind `vision_init_lock`.
    pub async fn get_or_init_vision(&self) -> Result<VisionWorker> {
        if let Some(worker) = self.vision.read().clone() {
            return Ok(worker);
        }

        let _guard = self.vision_init_lock.lock().await;
        if let Some(worker) = self.vision.read().clone() {
            return Ok(worker);
        }

        let model_path = hfm_ml::resolve_asset_path(
            "models/human_segmentation_pphumanseg_2023mar.onnx",
            Some(Path::new(env!("CARGO_MANIFEST_DIR"))),
        );
        self.push_log(format!(
            "Loading vision model from {}",
            model_path.display()
        ));

        let session_cfg = self.vision_backend().to_vision_config();
        let worker = VisionWorker::spawn(model_path, Some(session_cfg)).await?;
        *self.vision.write() = Some(worker.clone());
        self.push_log("Vision worker ready");
        Ok(worker)
    }

    /// Explicitly unload the Vision worker, dropping its channels and freeing RAM/VRAM.
    pub fn unload_vision(&self) {
        if self.vision.write().take().is_some() {
            self.push_log("Unloaded vision model");
        }
    }

    /// Return an active `TextWorker`, auto-loading `BartDetoxFilter` on first call.
    pub async fn get_or_init_text(&self) -> Result<TextWorker> {
        if let Some(worker) = self.text.read().clone() {
            return Ok(worker);
        }

        let _guard = self.text_init_lock.lock().await;
        if let Some(worker) = self.text.read().clone() {
            return Ok(worker);
        }

        let (model_dir, words) = setup::resolve_config().map_err(|e| anyhow::anyhow!(e))?;
        self.push_log(format!("Loading text model from {}", model_dir.display()));

        let worker = TextWorker::spawn(model_dir, words).await?;
        *self.text.write() = Some(worker.clone());
        self.push_log("Text worker ready");
        Ok(worker)
    }

    pub fn unload_text(&self) {
        if self.text.write().take().is_some() {
            self.push_log("Unloaded text model");
        }
    }
}
