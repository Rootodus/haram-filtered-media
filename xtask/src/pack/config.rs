//! Configuration for packaging workspace crates.

use anyhow::{Result, bail};
use std::env;
use std::path::PathBuf;

pub(crate) fn server_features() -> &'static [&'static str] {
    &[]
}

pub(crate) fn gui_features() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["gui-subsystem"]
    }
    #[cfg(not(target_os = "windows"))]
    {
        &[]
    }
}

/// Configuration for packaging a specific workspace crate.
#[derive(Debug, Clone)]
pub(crate) struct CrateConfig {
    /// The cargo package name for the headless daemon (e.g., "hfm-server").
    pub package: &'static str,
    /// The name of the core engine binary (without extension).
    pub core_bin: &'static str,
    /// The name to rename the core binary to after copying to `lib/` (without extension).
    pub core_renamed: &'static str,
    /// The cargo package name for the GUI control panel (e.g., "hfm-gui").
    pub gui_package: &'static str,
    /// The name of the GUI binary (without extension).
    pub gui_bin: &'static str,
    /// The subdirectory under `dist/` (e.g., "hfm-server").
    pub dist_subdir: &'static str,
    /// Prefix for the final archive (e.g., "hfm-server").
    pub archive_prefix: &'static str,
    /// Whether this crate needs OpenVINO bundled (Linux only).
    pub needs_openvino: bool,
    /// Whether this crate needs the ONNX models.
    pub needs_models: bool,
    /// Whether this crate needs yt-dlp + QuickJS-NG bundled.
    pub needs_ytdlp: bool,
}

impl CrateConfig {
    /// Returns the absolute path to this crate's distribution folder.
    pub(crate) fn dist_dir(&self) -> PathBuf {
        workspace_root().join("dist").join(self.dist_subdir)
    }

    /// Returns the absolute path to this crate's `lib/` folder.
    pub(crate) fn lib_dir(&self) -> PathBuf {
        self.dist_dir().join("lib")
    }

    /// Returns the archive name for the current OS.
    pub(crate) fn archive_name(&self) -> String {
        let os = env::consts::OS;
        match os {
            "windows" => format!("{}-windows-x64.zip", self.archive_prefix),
            "linux" => format!("{}-linux-x86_64.tar.gz", self.archive_prefix),
            "macos" => format!("{}-macos-universal.tar.gz", self.archive_prefix),
            _ => panic!("Unsupported OS: {}", os),
        }
    }
}

/// Registry of all known distributable crates.
pub(crate) fn get_config(name: &str) -> Result<&'static CrateConfig> {
    match name {
        "hfm-server" => Ok(&CrateConfig {
            package: "hfm-server",
            core_bin: "hfm-server",
            core_renamed: "hfm-server-core",
            gui_package: "hfm-gui",
            gui_bin: "hfm-gui",
            dist_subdir: "hfm-server",
            archive_prefix: "hfm-server",
            needs_openvino: cfg!(target_os = "linux"),
            needs_models: true,
            needs_ytdlp: true,
        }),
        _ => bail!("Unknown crate for packaging: {}", name),
    }
}

/// Returns the workspace root directory.
pub(super) fn workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir.parent().unwrap().to_path_buf()
}

#[cfg(test)]
#[path = "../tests/pack_config_test.rs"]
mod tests;
