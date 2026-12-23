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

impl ExecutionProvider {
    /// Optimal graph optimization level for this execution provider.
    /// CPU uses `Level3` for MLAS kernel fusion and `NCHWc` vectorization;
    /// GPU/hardware compilers use `Level1` to preserve standard ONNX ops.
    pub fn default_optimization_level(&self) -> GraphOptimizationLevel {
        match self {
            ExecutionProvider::Cpu => GraphOptimizationLevel::Level3,
            ExecutionProvider::DirectML
            | ExecutionProvider::OpenVINO { .. }
            | ExecutionProvider::CoreML => GraphOptimizationLevel::Level1,
        }
    }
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

        let optimization_level = provider.default_optimization_level();
        Self {
            provider,
            intra_threads: 1,
            inter_threads: 1,
            optimization_level,
            disable_cpu_fallback: false,
        }
    }

    /// Default configuration for the audio model (DTTNet / UVR MDX-Net).
    /// Uses half of logical cores (physical core count on SMT CPUs) with `Level3` fusion
    /// to stay real-time while keeping device thermals and fan noise low.
    pub fn audio_default() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let intra = (cores / 2).clamp(2, 6);
        Self {
            provider: ExecutionProvider::Cpu,
            intra_threads: intra,
            inter_threads: 1,
            optimization_level: GraphOptimizationLevel::Level3,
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
#[path = "tests/config_test.rs"]
mod tests;
