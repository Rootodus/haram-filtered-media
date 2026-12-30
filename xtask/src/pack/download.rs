//! Download and extraction utilities.

use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use std::fs::{self, File};
use std::io::copy;
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::ZipArchive;

use super::config::workspace_root;

/// Absolute path to the cache directory (at workspace root).
pub(super) fn cache_dir() -> PathBuf {
    workspace_root().join("target/cache")
}

pub(super) fn ensure_dir(path: &Path) -> Result<()> {
    if !path.exists() {
        fs::create_dir_all(path).with_context(|| format!("Failed to create {:?}", path))?;
    }
    Ok(())
}

pub(super) fn download_file(url: &str, dest: &Path) -> Result<()> {
    if dest.exists() {
        println!("Already downloaded: {}", dest.display());
        return Ok(());
    }
    println!("Downloading {} ...", url);
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()?;
    let resp = client.get(url).send()?;
    if !resp.status().is_success() {
        bail!("Failed to download {}: {}", url, resp.status());
    }
    let mut file = File::create(dest)?;
    copy(&mut resp.bytes()?.as_ref(), &mut file)?;
    println!("Saved to {}", dest.display());
    Ok(())
}

pub(super) fn extract_zip(zip_path: &Path, dest_dir: &Path) -> Result<()> {
    if dest_dir.exists() && dest_dir.read_dir()?.next().is_some() {
        println!("Already extracted: {}", dest_dir.display());
        return Ok(());
    }
    ensure_dir(dest_dir)?;
    println!(
        "Extracting {} to {}",
        zip_path.display(),
        dest_dir.display()
    );
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    archive.extract(dest_dir)?;
    Ok(())
}

pub(super) fn extract_tar_gz(tgz_path: &Path, dest_dir: &Path) -> Result<()> {
    if dest_dir.exists() && dest_dir.read_dir()?.next().is_some() {
        println!("Already extracted: {}", dest_dir.display());
        return Ok(());
    }
    ensure_dir(dest_dir)?;
    println!(
        "Extracting {} to {}",
        tgz_path.display(),
        dest_dir.display()
    );
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(tgz_path)
        .arg("-C")
        .arg(dest_dir)
        .status()
        .context("Failed to execute system `tar` command")?;
    if !status.success() {
        bail!("`tar -xzf` failed with exit code {:?}", status.code());
    }
    Ok(())
}

/// Remove the entire `dist/` folder and the `target/cache/` folder.
pub(super) fn clean() -> Result<()> {
    let dist = workspace_root().join("dist");
    let cache = cache_dir();
    if dist.exists() {
        fs::remove_dir_all(&dist)?;
        println!("Removed dist/");
    }
    if cache.exists() {
        fs::remove_dir_all(&cache)?;
        println!("Removed target/cache/");
    }
    Ok(())
}

pub(super) fn prepare_cache() -> Result<()> {
    let cache = cache_dir();
    ensure_dir(&cache.join("openvino"))?;
    ensure_dir(&cache.join("ytdlp"))?;
    Ok(())
}
