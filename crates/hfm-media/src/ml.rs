//! Machine learning module: model implementations for video segmentation and audio separation.

pub mod demucs;
pub mod peopleseg;
pub mod spectrogram_sep;

pub use demucs::{DemucsConfig, spawn_demucs_worker};
pub use hfm_ml::{ExecutionProvider, SessionConfig, build_session, init_session};
pub use peopleseg::PeopleSegFilter;
pub use spectrogram_sep::{
    SpectrogramModelSpec, SpectrogramSepConfig, StereoStftProcessor, run_window_inference,
    spawn_spectrogram_sep_worker,
};
