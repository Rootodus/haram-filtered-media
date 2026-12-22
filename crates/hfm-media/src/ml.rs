//! Machine learning module: model implementations for video segmentation and audio separation.

pub mod demucs;
pub mod peopleseg;

pub use demucs::{DemucsConfig, spawn_demucs_worker};
pub use hfm_ml::{ExecutionProvider, SessionConfig, build_session, init_session};
pub use peopleseg::PeopleSegFilter;
