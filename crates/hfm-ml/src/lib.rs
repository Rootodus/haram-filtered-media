//! Shared ONNX Runtime session management, unified filter traits, and asset path resolution.

pub mod assets;
pub mod config;
pub mod engine;
pub mod filter;
pub mod text;
pub mod vision;

pub use assets::{candidate_base_dirs, resolve_asset_path};
pub use config::{ExecutionProvider, SessionConfig};
pub use engine::{build_session, init_session};
pub use filter::{AudioFilter, TextFilter, VideoFilter};
pub use ort;
