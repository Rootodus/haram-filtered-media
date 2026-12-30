//! Centralized URL generation for OpenVINO, ML models, and streaming tools.

use anyhow::{Result, bail};
use std::env;

const OPENVINO_BUILD_ID: &str = "22982.07f9c262b05";
pub(super) const OPENVINO_VERSION: &str = "2026.4.1";
pub(super) const YTDLP_VERSION: &str = "2026.12.12";
pub(super) const QJS_VERSION: &str = "v0.18.0";

pub(super) const PPHUMANSEG_MODEL_URL: &str = "https://huggingface.co/opencv/human_segmentation_pphumanseg/resolve/main/human_segmentation_pphumanseg_2023mar.onnx";
pub(super) const UVR_MDX_VOC_FT_MODEL_URL: &str =
    "https://huggingface.co/aaatmy/uvr-mdx-net-onnx/resolve/main/UVR-MDX-NET-Voc_FT.onnx";
pub(super) const KIM_VOCAL_2_MODEL_URL: &str =
    "https://huggingface.co/aaatmy/uvr-mdx-net-onnx/resolve/main/Kim_Vocal_2.onnx";
pub(super) const DTTNET_VOCALS_MODEL_URL: &str =
    "https://github.com/Rootodus/haram-filtered-media/releases/download/models/dttnet_vocals.onnx";

pub(super) fn openvino_url() -> Result<String> {
    let os = env::consts::OS;
    match os {
        "windows" => Ok(format!(
            "https://storage.openvinotoolkit.org/repositories/openvino/packages/{}/windows/openvino_toolkit_windows_{}.{}_x86_64.zip",
            OPENVINO_VERSION, OPENVINO_VERSION, OPENVINO_BUILD_ID
        )),
        "linux" => Ok(format!(
            "https://storage.openvinotoolkit.org/repositories/openvino/packages/{}/linux/openvino_toolkit_ubuntu22_{}.{}_x86_64.tgz",
            OPENVINO_VERSION, OPENVINO_VERSION, OPENVINO_BUILD_ID
        )),
        "macos" => Ok(format!(
            "https://storage.openvinotoolkit.org/repositories/openvino/packages/{}/macos/openvino_toolkit_macos_12_6_{}.{}_x86_64.tgz",
            OPENVINO_VERSION, OPENVINO_VERSION, OPENVINO_BUILD_ID
        )),
        _ => bail!("OpenVINO not available for {}", os),
    }
}

pub(super) fn ytdlp_url() -> Result<String> {
    let os = env::consts::OS;
    let asset = match os {
        "windows" => "yt-dlp.exe",
        "linux" => "yt-dlp_linux",
        "macos" => "yt-dlp_macos",
        _ => bail!("yt-dlp standalone binary not configured for {}", os),
    };
    Ok(format!(
        "https://github.com/yt-dlp/yt-dlp/releases/download/{}/{}",
        YTDLP_VERSION, asset
    ))
}

pub(super) fn qjs_url() -> Result<String> {
    let os = env::consts::OS;
    let arch = env::consts::ARCH;
    let asset = match (os, arch) {
        ("windows", _) => "qjs-windows-x86_64.exe",
        ("linux", _) => "qjs-linux-x86_64",
        ("macos", "aarch64") => "qjs-darwin-arm64",
        ("macos", _) => "qjs-darwin-x86_64",
        _ => bail!("QuickJS-NG not configured for {}-{}", os, arch),
    };
    Ok(format!(
        "https://github.com/quickjs-ng/quickjs/releases/download/{}/{}",
        QJS_VERSION, asset
    ))
}

/// Check all URLs for the current platform.
pub(super) fn check_urls() -> Result<()> {
    println!(
        "Checking URLs for current platform (OS: {}, ARCH: {})",
        env::consts::OS,
        env::consts::ARCH
    );

    println!("  OpenVINO:   {}", openvino_url()?);
    println!("  yt-dlp:     {}", ytdlp_url()?);
    println!("  QuickJS-NG: {}", qjs_url()?);

    println!("URL check complete.");
    Ok(())
}

#[cfg(test)]
#[path = "../tests/pack_urls_test.rs"]
mod tests;
