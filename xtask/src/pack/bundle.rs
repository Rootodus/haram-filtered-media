//! Binary and browser extension bundling.

use anyhow::{Context, Result, bail};
use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

use super::config::{CrateConfig, gui_features, server_features, workspace_root};
use super::download::ensure_dir;

pub(super) fn bundle_binary(config: &CrateConfig, profile: &str) -> Result<()> {
    let os = env::consts::OS;
    let dist_dir = config.dist_dir();
    let lib_dir = config.lib_dir();
    ensure_dir(&lib_dir)?;

    // --- 1a. Build the headless server core binary ---
    println!(
        "Building headless server binary ({}) (profile: {profile})...",
        config.package
    );
    let mut server_cmd = Command::new("cargo");
    server_cmd.args([
        "build",
        "--package",
        config.package,
        "--bin",
        config.core_bin,
        "--profile",
        profile,
    ]);
    for feature in server_features() {
        server_cmd.args(["--features", feature]);
    }
    let status = server_cmd.status()?;
    if !status.success() {
        bail!("Failed to build {}", config.package);
    }

    // --- 1b. Build the standalone GUI control panel ---
    println!(
        "Building GUI control panel ({}) (profile: {profile})...",
        config.gui_package
    );
    let mut gui_cmd = Command::new("cargo");
    gui_cmd.args([
        "build",
        "--package",
        config.gui_package,
        "--bin",
        config.gui_bin,
        "--profile",
        profile,
    ]);
    for feature in gui_features() {
        gui_cmd.args(["--features", feature]);
    }
    let status = gui_cmd.status()?;
    if !status.success() {
        bail!("Failed to build {}", config.gui_package);
    }

    // --- 2. Copy the core binary to lib/ with the renamed name ---
    let target_dir = workspace_root().join("target").join(profile);
    let ext = if os == "windows" { ".exe" } else { "" };
    let src_core = target_dir.join(format!("{}{}", config.core_bin, ext));
    let dest_core = lib_dir.join(format!("{}{}", config.core_renamed, ext));
    if !src_core.exists() {
        bail!("Core binary not found at {}", src_core.display());
    }
    fs::copy(&src_core, &dest_core)?;
    println!("Copied core binary to {}", dest_core.display());

    // --- 3. Copy the GUI binary to dist_dir/ as the main executable ---
    let src_gui = target_dir.join(format!("{}{}", config.gui_bin, ext));
    let dest_gui = dist_dir.join(format!("{}{}", config.package, ext));
    if !src_gui.exists() {
        bail!("GUI binary not found at {}", src_gui.display());
    }
    fs::copy(&src_gui, &dest_gui)?;
    println!("Copied GUI control panel to {}", dest_gui.display());

    // --- 4. Copy ONNX Runtime provider shared libraries next to core binary in lib/ ---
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

    // --- 5. Set rpath on Linux/macOS for the core binary and provider .so libraries ---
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

    // --- 6. Copy THIRD_PARTY_LICENSES.md to dist_dir/ ---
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

/// Build and package both Chrome and Firefox WXT extensions into `dist/`.
pub(super) fn bundle_extensions() -> Result<()> {
    let ext_dir = workspace_root().join("extensions").join("hfm-extension");
    if !ext_dir.exists() {
        bail!("Extension directory not found at {}", ext_dir.display());
    }

    let npm_bin = if env::consts::OS == "windows" {
        "npm.cmd"
    } else {
        "npm"
    };

    if !ext_dir.join("node_modules").exists() {
        println!("Installing extension npm dependencies...");
        let status = Command::new(npm_bin)
            .arg("ci")
            .current_dir(&ext_dir)
            .status()
            .context("Failed to run `npm ci` in extensions/hfm-extension")?;
        if !status.success() {
            bail!("`npm ci` failed in extensions/hfm-extension");
        }
    }

    for (script, wxt_out_name, dist_name) in [
        ("zip", "chrome-mv3", "hfm-extension-chrome"),
        ("zip:firefox", "firefox-mv3", "hfm-extension-firefox"),
    ] {
        println!("Building extension ({dist_name}) via `npm run {script}`...");
        let status = Command::new(npm_bin)
            .args(["run", script])
            .current_dir(&ext_dir)
            .status()
            .with_context(|| format!("Failed to run `npm run {script}`"))?;
        if !status.success() {
            bail!("`npm run {script}` failed");
        }

        let output_root = ext_dir.join(".output");
        let unpacked_src = output_root.join(wxt_out_name);
        if !unpacked_src.exists() {
            bail!(
                "Expected WXT output directory not found: {}",
                unpacked_src.display()
            );
        }

        let dist_root = workspace_root().join("dist");
        ensure_dir(&dist_root)?;

        // Copy unpacked extension folder -> dist/hfm-extension-{chrome,firefox}/
        let unpacked_dest = dist_root.join(dist_name);
        if unpacked_dest.exists() {
            fs::remove_dir_all(&unpacked_dest)?;
        }
        copy_dir_recursive(&unpacked_src, &unpacked_dest)?;
        println!("Copied unpacked extension to {}", unpacked_dest.display());

        // Copy generated .zip -> dist/hfm-extension-{chrome,firefox}.zip
        let zip_entry = fs::read_dir(&output_root)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| {
                p.is_file()
                    && p.extension().and_then(|s| s.to_str()) == Some("zip")
                    && p.file_name().and_then(|s| s.to_str()).is_some_and(|n| {
                        !n.ends_with("-sources.zip")
                            && (n.contains(wxt_out_name)
                                || n.contains("chrome")
                                || n.contains("firefox"))
                    })
            });

        if let Some(zip_src) = zip_entry {
            let zip_dest = dist_root.join(format!("{dist_name}.zip"));
            fs::copy(&zip_src, &zip_dest)?;
            // Remove from .output so the second target's zip lookup doesn't match the first
            let _ = fs::remove_file(&zip_src);
            println!("Copied extension archive to {}", zip_dest.display());
        }

        // Copy generated *-sources.zip for Firefox AMO review -> dist/hfm-extension-firefox-sources.zip
        let sources_entry = fs::read_dir(&output_root)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|n| n.ends_with("-sources.zip"))
            });

        if let Some(sources_src) = sources_entry {
            if dist_name == "hfm-extension-firefox" {
                let sources_dest = dist_root.join(format!("{dist_name}-sources.zip"));
                fs::copy(&sources_src, &sources_dest)?;
                println!(
                    "Copied extension sources archive to {}",
                    sources_dest.display()
                );
            }
            let _ = fs::remove_file(&sources_src);
        }
    }

    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    ensure_dir(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}
