//! Centralized URL generation for OpenVINO and ML models.

use anyhow::{Result, bail};
use std::env;

pub const OPENVINO_VERSION: &str = "2025.4.1";
pub const PPHUMANSEG_MODEL_URL: &str = "https://huggingface.co/opencv/human_segmentation_pphumanseg/resolve/main/human_segmentation_pphumanseg_2023mar.onnx?download=true";
pub const HTDEMUCS_MODEL_URL: &str = "https://huggingface.co/StemSplitio/htdemucs-ft-vocals-onnx/resolve/main/htdemucs_ft_vocals_fp16weights.onnx?download=true";

pub fn openvino_url() -> Result<String> {
    let os = env::consts::OS;
    match os {
        "windows" => Ok(format!(
            "https://storage.openvinotoolkit.org/repositories/openvino/packages/{}/windows/openvino_toolkit_windows_{}.20426.82bbf0292c5_x86_64.zip",
            OPENVINO_VERSION, OPENVINO_VERSION
        )),
        "linux" => Ok(format!(
            "https://storage.openvinotoolkit.org/repositories/openvino/packages/{}/ubuntu22/openvino_toolkit_ubuntu22_{}.20426.82bbf0292c5_x86_64.tgz",
            OPENVINO_VERSION, OPENVINO_VERSION
        )),
        "macos" => Ok(format!(
            "https://storage.openvinotoolkit.org/repositories/openvino/packages/{}/macos/openvino_toolkit_macos_12_6_{}.20426.82bbf0292c5_x86_64.tgz",
            OPENVINO_VERSION, OPENVINO_VERSION
        )),
        _ => bail!("OpenVINO not available for {}", os),
    }
}

/// Check all URLs for the current platform.
pub fn check_urls() -> Result<()> {
    println!(
        "Checking URLs for current platform (OS: {})",
        env::consts::OS
    );

    let ov_url = openvino_url()?;
    println!("  OpenVINO: {}", ov_url);

    println!("URL check complete.");
    Ok(())
}
