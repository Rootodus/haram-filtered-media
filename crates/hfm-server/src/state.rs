//! Shared server state holding active worker handles, auth token, and runtime logs.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::Result;
use hfm_ml::{ExecutionProvider, SessionConfig};
use parking_lot::{Mutex, RwLock};
use tokio::sync::Mutex as AsyncMutex;

use crate::protocol::ModelsStatusResponse;
use crate::setup;
use crate::workers::{TextWorker, VisionWorker};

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

fn format_provider(provider: &ExecutionProvider) -> String {
    match provider {
        ExecutionProvider::Cpu => "CPU".to_string(),
        ExecutionProvider::DirectML => "DirectML".to_string(),
        ExecutionProvider::OpenVINO { device } => format!("OpenVINO ({device})"),
        ExecutionProvider::CoreML => "CoreML".to_string(),
    }
}

pub struct ServerState {
    pub token: String,
    pub vision: RwLock<Option<VisionWorker>>,
    pub vision_init_lock: AsyncMutex<()>,
    pub text: RwLock<Option<TextWorker>>,
    pub text_init_lock: AsyncMutex<()>,
    pub audio_enabled: RwLock<bool>,
    pub image_clients: AtomicUsize,
    pub media_clients: AtomicUsize,
    pub media_active: AtomicBool,
    pub logs: Mutex<VecDeque<String>>,
}

impl ServerState {
    pub fn new(token: String) -> Arc<Self> {
        Arc::new(Self {
            token,
            vision: RwLock::new(None),
            vision_init_lock: AsyncMutex::new(()),
            text: RwLock::new(None),
            text_init_lock: AsyncMutex::new(()),
            audio_enabled: RwLock::new(false),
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

    pub fn vision_backend_label() -> String {
        format_provider(&SessionConfig::video_default().provider)
    }

    pub fn audio_backend_label() -> String {
        format_provider(&SessionConfig::audio_default().provider)
    }

    pub fn push_log(&self, line: impl Into<String>) {
        let mut logs = self.logs.lock();
        if logs.len() >= MAX_LOG_LINES {
            logs.pop_front();
        }
        logs.push_back(line.into());
    }

    pub fn status(&self) -> ModelsStatusResponse {
        ModelsStatusResponse {
            vision: self.vision.read().is_some(),
            audio: *self.audio_enabled.read(),
            text: self.text.read().is_some(),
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

        let worker = VisionWorker::spawn(model_path).await?;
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
