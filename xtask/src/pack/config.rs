//! Configuration for packaging workspace crates.

use anyhow::{Result, bail};
use std::env;
use std::path::PathBuf;

pub(crate) const PLAYER_FEATURES: &[&str] = &["only-gui-no-console", "no-default-video"];

/// Configuration for packaging a specific workspace crate.
#[derive(Debug, Clone)]
pub(crate) struct CrateConfig {
    /// The cargo package name (e.g., "hfm-player").
    pub package: &'static str,
    /// The name of the core engine binary (without extension). This is the binary that does the actual work.
    pub core_bin: &'static str,
    /// The name to rename the core binary to after copying to `lib/` (without extension).
    pub core_renamed: &'static str,
    /// The name of the launcher binary (without extension). This is the thin wrapper that starts the core.
    pub launcher_bin: &'static str,
    /// The subdirectory under `dist/` (e.g., "hfm-player").
    pub dist_subdir: &'static str,
    /// Prefix for the final archive (e.g., "hfm-player").
    pub archive_prefix: &'static str,
    /// Whether this crate needs OpenVINO bundled.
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
        "hfm-player" => Ok(&CrateConfig {
            package: "hfm-player",
            core_bin: "hfm-player",
            core_renamed: "hfm-player-core",
            launcher_bin: "launcher",
            dist_subdir: "hfm-player",
            archive_prefix: "hfm-player",
            needs_openvino: true,
            needs_models: true,
            needs_ytdlp: true,
        }),
        // Add future crates here, e.g.:
        // "hfm-cli" => Ok(&CrateConfig {
        //     package: "hfm-cli",
        //     core_bin: "hfm-cli",
        //     core_renamed: "hfm-cli",
        //     launcher_bin: "hfm-cli",  // no separate launcher
        //     dist_subdir: "hfm-cli",
        //     archive_prefix: "hfm-cli",
        //     needs_openvino: false,
        //     needs_models: false,
        //     needs_ytdlp: false,
        // }),
        _ => bail!("Unknown crate for packaging: {}", name),
    }
}

/// Returns the workspace root directory.
///
/// Since this crate is at `workspace_root/xtask/`, we need to go up one level
/// from `CARGO_MANIFEST_DIR` to get the actual workspace root.
pub(super) fn workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // Go up one level: from /xtask/ to / (the workspace root)
    manifest_dir.parent().unwrap().to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_config_and_paths() {
        let cfg = get_config("hfm-player").expect("hfm-player config should exist");
        assert_eq!(cfg.package, "hfm-player");
        assert_eq!(cfg.core_renamed, "hfm-player-core");
        assert!(cfg.needs_openvino);
        assert!(cfg.needs_models);
        assert!(cfg.needs_ytdlp);

        assert!(cfg.dist_dir().ends_with("dist/hfm-player"));
        assert!(cfg.lib_dir().ends_with("dist/hfm-player/lib"));

        let archive = cfg.archive_name();
        assert!(archive.starts_with("hfm-player-"));
        assert!(archive.ends_with(".zip") || archive.ends_with(".tar.gz"));

        assert!(get_config("nonexistent-crate").is_err());
    }
}
