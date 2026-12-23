//! Shared state between UI and pipeline.

use crate::ytdlp::{ResolvedMedia, SearchResult};
use hfm_media::coordination::PlaybackState;
use hfm_media::ml::VocalModel;
use std::path::PathBuf;

/// Available execution backends for ONNX models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Backend {
    #[default]
    Cpu,
    DirectML,
    OpenVINO,
    CoreML,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SourceTab {
    #[default]
    LocalFile,
    StreamUrl,
    YouTubeSearch,
}

/// Volume value clamped to 0..100.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Volume(u8);

impl Volume {
    #[allow(dead_code)]
    pub(crate) const MIN: u8 = 0;
    pub(crate) const MAX: u8 = 100;

    #[allow(dead_code)]
    pub(crate) fn new(value: u8) -> Self {
        Self(value.clamp(Self::MIN, Self::MAX))
    }

    pub(crate) fn get(&self) -> u8 {
        self.0
    }

    pub(crate) fn step_up(&mut self, step: u8) {
        self.0 = (self.0 + step).min(Self::MAX);
    }

    pub(crate) fn step_down(&mut self, step: u8) {
        self.0 = self.0.saturating_sub(step);
    }
}

impl Default for Volume {
    fn default() -> Self {
        Self(80)
    }
}

/// The main application state shared between threads.
#[derive(Debug, Clone)]
pub(crate) struct AppState {
    // Video file
    pub video_path: Option<PathBuf>,

    // Stream URL & resolved media
    pub stream_url: String,
    pub resolved_media: Option<ResolvedMedia>,
    pub is_resolving_url: bool,

    // In-app YouTube search modal state
    pub search_query: String,
    pub search_results: Vec<SearchResult>,
    pub is_searching: bool,
    pub search_error: Option<String>,

    // Backend & model selections
    pub video_backend: Backend,
    pub audio_backend: Backend,
    pub vocal_model: VocalModel,

    // Feature toggles
    pub video_filter_enabled: bool,
    pub audio_processing_enabled: bool,

    // Playback state
    pub playback_state: PlaybackState,

    // Time info (read-only for UI, updated by main thread)
    pub current_time_ns: u64,
    pub total_duration_ns: u64, // 0 if unknown

    // Volume (clamped to 0..100)
    pub volume: Volume,

    // Log panel
    pub log_lines: Vec<String>,

    /// Reserved for potentially future collapsible log drawer in the UI.
    #[allow(dead_code)]
    pub show_logs: bool,

    // UI mode
    pub mode: AppMode,

    // Bottom panel
    pub bottom_panel_height: f32,

    // Loading
    pub is_loading: bool,

    // Source tab
    pub source_tab: SourceTab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum AppMode {
    #[default]
    Setup,
    Playback,
}

impl AppState {
    /// Returns true if a video file or resolved stream is loaded.
    pub(crate) fn is_video_loaded(&self) -> bool {
        self.video_path.is_some() || self.resolved_media.is_some()
    }

    /// Returns true if playback is currently playing.
    pub(crate) fn is_playing(&self) -> bool {
        self.playback_state == PlaybackState::Playing && self.is_video_loaded()
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            video_path: None,
            stream_url: String::new(),
            resolved_media: None,
            is_resolving_url: false,
            search_query: String::new(),
            search_results: Vec::new(),
            is_searching: false,
            search_error: None,
            video_backend: Backend::default(),
            audio_backend: Backend::default(),
            vocal_model: VocalModel::default(),
            video_filter_enabled: false,
            audio_processing_enabled: false,
            playback_state: PlaybackState::Paused,
            current_time_ns: 0,
            total_duration_ns: 0,
            volume: Volume::default(),
            log_lines: vec!["Media player ready".to_string()],
            show_logs: false,
            mode: AppMode::default(),
            bottom_panel_height: 0.0,
            is_loading: false,
            source_tab: SourceTab::default(),
        }
    }
}

#[cfg(test)]
#[path = "../tests/gui_state_test.rs"]
mod tests;
