//! Binary bundling and rpath setting.

use anyhow::{Result, bail};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use super::download::ensure_dir;
use super::{CrateConfig, PLAYER_FEATURES};

pub(super) fn bundle_binary(config: &CrateConfig, profile: &str) -> Result<()> {
    let os = env::consts::OS;
    let dist_dir = config.dist_dir();
    let lib_dir = config.lib_dir();
    ensure_dir(&lib_dir)?;

    // --- 1. Build the launcher ---
    println!("Building launcher (profile: {profile})...");
    let mut cmd = Command::new("cargo");
    cmd.args([
        "build",
        "--package",
        config.package,
        "--bin",
        config.launcher_bin,
        "--profile",
        profile,
    ]);
    for feature in PLAYER_FEATURES {
        cmd.args(["--features", feature]);
    }
    let status = cmd.status()?;
    if !status.success() {
        bail!("Failed to build launcher");
    }

    // --- 2. Build the core binary ---
    println!("Building core binary (profile: {profile})...");
    let mut cmd = Command::new("cargo");
    cmd.args([
        "build",
        "--package",
        config.package,
        "--bin",
        config.core_bin,
        "--profile",
        profile,
    ]);
    for feature in PLAYER_FEATURES {
        cmd.args(["--features", feature]);
    }
    let status = cmd.status()?;
    if !status.success() {
        bail!("Failed to build core binary");
    }

    // --- 3. Copy the core binary to lib/ with the renamed name ---
    let target_dir = workspace_root().join("target").join(profile);
    let core_ext = if os == "windows" { ".exe" } else { "" };
    let src_core = target_dir.join(format!("{}{}", config.core_bin, core_ext));
    let dest_core = lib_dir.join(format!("{}{}", config.core_renamed, core_ext));
    if !src_core.exists() {
        bail!("Core binary not found at {}", src_core.display());
    }
    fs::copy(&src_core, &dest_core)?;
    println!("Copied core binary to {}", dest_core.display());

    // --- 4. Copy the launcher to dist_dir/ as the main executable ---
    let launcher_ext = if os == "windows" { ".exe" } else { "" };
    let src_launcher = target_dir.join(format!("{}{}", config.launcher_bin, launcher_ext));
    let dest_launcher = dist_dir.join(format!("{}{}", config.package, launcher_ext));
    if !src_launcher.exists() {
        bail!("Launcher binary not found at {}", src_launcher.display());
    }
    fs::copy(&src_launcher, &dest_launcher)?;
    println!("Copied launcher to {}", dest_launcher.display());

    // --- 5. Copy ONNX Runtime provider shared libraries next to core binary in lib/ ---
    for entry in fs::read_dir(&target_dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let is_ort_provider = name.starts_with("libonnxruntime_providers_")
            || name.starts_with("onnxruntime_providers_");
        if path.is_file() && is_ort_provider {
            let dest = lib_dir.join(name);
            fs::copy(&path, &dest)?;
            println!("Copied ORT provider library to {}", dest.display());
        }
    }

    // --- 6. Set rpath on Linux/macOS for the core binary and provider .so libraries ---
    if os == "linux" {
        let mut targets = vec![dest_core.clone()];
        for entry in fs::read_dir(&lib_dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_file() && name.starts_with("libonnxruntime_providers_") {
                targets.push(path);
            }
        }
        for target in &targets {
            match Command::new("patchelf")
                .args(["--set-rpath", "$ORIGIN", target.to_str().unwrap()])
                .status()
            {
                Ok(status) if status.success() => {}
                Ok(_) => eprintln!(
                    "Warning: patchelf exited with non-zero status for {}",
                    target.display()
                ),
                Err(e) => eprintln!("Warning: patchelf not found ({}), skipping rpath", e),
            }
        }
    } else if os == "macos" {
        let status = Command::new("install_name_tool")
            .args([
                "-add_rpath",
                "@executable_path",
                dest_core.to_str().unwrap(),
            ])
            .status()?;
        if !status.success() {
            eprintln!("Warning: install_name_tool failed");
        }
    }

    // --- 7. Copy THIRD_PARTY_LICENSES.md to dist_dir/ ---
    let licenses_src = workspace_root().join("THIRD_PARTY_LICENSES.md");
    if !licenses_src.exists() {
        bail!(
            "THIRD_PARTY_LICENSES.md not found at {}",
            licenses_src.display()
        );
    }
    fs::copy(&licenses_src, dist_dir.join("THIRD_PARTY_LICENSES.md"))?;
    println!("Copied THIRD_PARTY_LICENSES.md to {}", dist_dir.display());

    Ok(())
}

/// Returns the workspace root directory.
fn workspace_root() -> PathBuf {
    super::config::workspace_root()
}
