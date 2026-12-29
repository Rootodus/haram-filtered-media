//! Bridge between UI and main thread: sends commands via a channel.

use crate::ytdlp::{CodecPreference, ResolvedMedia, SearchResult, resolve_url, search_youtube};
use crossbeam_channel::Sender;
use hfm_media::pipeline::SeekDelta;
use std::path::PathBuf;

/// Reserved variants (`Toggle*`, `Change*Backend`) for potentially future live-session controls.
#[allow(dead_code)]
/// Commands that the UI can send to the main thread.
#[derive(Debug, Clone)]
pub(crate) enum GuiCommand {
    LoadVideo(PathBuf),
    StreamResolved(Result<ResolvedMedia, String>),
    SearchCompleted(Result<Vec<SearchResult>, String>),
    ToggleVideoFilter,
    ToggleAudioProcessing,
    ChangeVideoBackend(super::Backend),
    ChangeAudioBackend(super::Backend),
    ChangeVocalModel(hfm_ml::VocalModel),
    TogglePlayPause,
    Seek(SeekDelta),
    VolumeUp(u8),
    VolumeDown(u8),
    ConfirmSetup,
    BackToSetup,
}

/// Bridge to send GUI commands to the main thread.
#[derive(Clone)]
pub(crate) struct Bridge {
    sender: Sender<GuiCommand>,
}

impl Bridge {
    pub(crate) fn new(sender: Sender<GuiCommand>) -> Self {
        Self { sender }
    }

    /// Open a file dialog for video selection (spawns a thread).
    pub(crate) fn open_video_file(&self) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Video files", &["mp4", "mkv", "avi", "mov"])
                .pick_file()
            {
                let _ = sender.send(GuiCommand::LoadVideo(path));
            }
        });
    }

    /// Resolve a stream URL via yt-dlp on a background thread.
    pub(crate) fn resolve_stream_url(&self, url: String) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let res = resolve_url(&url, CodecPreference::default());
            let _ = sender.send(GuiCommand::StreamResolved(res));
        });
    }

    /// Search YouTube via yt-dlp on a background thread.
    pub(crate) fn search_youtube(&self, query: String) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let res = search_youtube(&query, 10);
            let _ = sender.send(GuiCommand::SearchCompleted(res));
        });
    }

    /// Send a command synchronously (non‑blocking).
    pub(crate) fn send(&self, cmd: GuiCommand) {
        let _ = self.sender.send(cmd);
    }
}
