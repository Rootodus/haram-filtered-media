//! Standalone yt-dlp and QuickJS-NG packaging logic.

use anyhow::{Context, Result};
use std::env;
use std::fs;
use std::path::Path;

use super::config::CrateConfig;
use super::download::{cache_dir, download_file, ensure_dir};
use super::urls::{qjs_url, ytdlp_url};

pub(super) fn prepare_ytdlp(config: &CrateConfig) -> Result<()> {
    let cache = cache_dir().join("ytdlp");
    ensure_dir(&cache)?;

    let lib_dir = config.lib_dir();
    ensure_dir(&lib_dir)?;

    let exe_ext = if env::consts::OS == "windows" {
        ".exe"
    } else {
        ""
    };

    install_tool(
        "yt-dlp",
        &ytdlp_url()?,
        &cache.join(format!("yt-dlp{}", exe_ext)),
        &lib_dir.join(format!("yt-dlp{}", exe_ext)),
    )?;

    install_tool(
        "QuickJS-NG (qjs)",
        &qjs_url()?,
        &cache.join(format!("qjs{}", exe_ext)),
        &lib_dir.join(format!("qjs{}", exe_ext)),
    )?;

    Ok(())
}

fn install_tool(label: &str, url: &str, cache_path: &Path, dest_path: &Path) -> Result<()> {
    if !cache_path.exists() {
        println!("Downloading {}...", label);
        download_file(url, cache_path)?;
    } else {
        println!("{} already cached.", label);
    }

    fs::copy(cache_path, dest_path)
        .with_context(|| format!("Failed to copy {} to {}", label, dest_path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(dest_path)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(dest_path, perms)?;
    }

    println!("Bundled {} to {}", label, dest_path.display());
    Ok(())
}
