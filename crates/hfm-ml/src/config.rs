//! ONNX session configuration shared across video, audio, and text models.

use ort::session::builder::GraphOptimizationLevel;

/// Execution provider to use for inference.
#[derive(Debug, Clone)]
pub enum ExecutionProvider {
    /// CPU execution provider.
    Cpu,
    /// DirectML (Windows only).
    DirectML,
    /// OpenVINO with a specific device (e.g., "GPU", "CPU").
    OpenVINO { device: String },
    /// CoreML (Apple only).
    CoreML,
}

/// Configuration for an ONNX session.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub provider: ExecutionProvider,
    pub intra_threads: usize,
    pub inter_threads: usize,
    pub optimization_level: GraphOptimizationLevel,
    pub disable_cpu_fallback: bool,
}

impl SessionConfig {
    /// Default configuration for the video model (PPHumanSeg).
    /// Uses the best available hardware backend for the platform.
    pub fn video_default() -> Self {
        #[cfg(target_os = "windows")]
        let provider = ExecutionProvider::DirectML;
        #[cfg(target_os = "linux")]
        let provider = ExecutionProvider::OpenVINO {
            device: "GPU".to_string(),
        };
        #[cfg(target_vendor = "apple")]
        let provider = ExecutionProvider::CoreML;
        #[cfg(not(any(target_os = "windows", target_os = "linux", target_vendor = "apple")))]
        let provider = ExecutionProvider::Cpu;

        Self {
            provider,
            intra_threads: 1,
            inter_threads: 1,
            optimization_level: GraphOptimizationLevel::Level1,
            disable_cpu_fallback: false,
        }
    }

    /// Default configuration for the audio model (HT-Demucs).
    /// Uses CPU with half of the available logical cores, capped at 4.
    pub fn audio_default() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let intra = (cores / 2).clamp(1, 4);
        Self {
            provider: ExecutionProvider::Cpu,
            intra_threads: intra,
            inter_threads: 1,
            optimization_level: GraphOptimizationLevel::Disable,
            disable_cpu_fallback: false,
        }
    }

    /// Default configuration for text models (BART detoxification).
    pub fn text_default() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let intra = (cores / 2).clamp(1, 4);
        Self {
            provider: ExecutionProvider::Cpu,
            intra_threads: intra,
            inter_threads: 1,
            optimization_level: GraphOptimizationLevel::Level3,
            disable_cpu_fallback: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_config_defaults_and_thread_bounds() {
        let video = SessionConfig::video_default();
        assert_eq!(video.intra_threads, 1);
        assert_eq!(video.inter_threads, 1);
        assert!(!video.disable_cpu_fallback);

        #[cfg(target_os = "linux")]
        assert!(matches!(
            video.provider,
            ExecutionProvider::OpenVINO { ref device } if device == "GPU"
        ));
        #[cfg(target_os = "windows")]
        assert!(matches!(video.provider, ExecutionProvider::DirectML));
        #[cfg(target_vendor = "apple")]
        assert!(matches!(video.provider, ExecutionProvider::CoreML));

        for cfg in [
            SessionConfig::audio_default(),
            SessionConfig::text_default(),
        ] {
            assert!(matches!(cfg.provider, ExecutionProvider::Cpu));
            assert!((1..=4).contains(&cfg.intra_threads));
            assert_eq!(cfg.inter_threads, 1);
            assert!(!cfg.disable_cpu_fallback);
        }
    }
}
