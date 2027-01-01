//! Unified local/LAN media and content filtering server (`hfm-server`).
//!
//! # Architectural Invariants
//! 1. **Zero Nested Model Locks (Actor Pattern):**
//!    ML models (`PeopleSegFilter`, `BartDetoxFilter`) are never wrapped in
//!    `Arc<Mutex<Option<Box<dyn ...>>>>`. Each model is owned exclusively by a
//!    dedicated background worker thread (`workers.rs`) and accessed via bounded
//!    `crossbeam_channel` channels. Dropping the sender terminates the worker
//!    and immediately frees model RAM/VRAM.
//! 2. **Single Shared Vision Worker with Priority:**
//!    One `PeopleSegFilter` serves both `/ws/media` (high-priority `video_tx`)
//!    and `/ws/image` (normal-priority `image_tx`). The worker always drains
//!    `video_rx.try_recv()` before polling `image_rx`.
//! 3. **Per-Launch Auth & Public Health:**
//!    All `/ws/*`, `/models/*`, and `/server/*` endpoints require the per-launch secret token
//!    (`Authorization: Bearer <token>` or `?token=<token>`). `GET /health` stays public.

pub mod auth;
pub mod cli;
pub mod lifecycle;
pub mod protocol;
pub mod server;
pub mod setup;
pub mod state;
pub mod workers;
pub mod ws_image;
pub mod ws_media;

pub use hfm_ml::text::{
    BartDetoxFilter, FilterError, FilterResult, ProcessedChunk, RawChunk, TextFilter,
};
