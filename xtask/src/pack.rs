//! Packaging logic for workspace crates.
//!
//! This module handles downloading dependencies, bundling binaries, and creating archives.
//! It is configured via [`CrateConfig`] to support multiple distributable crates.

mod archive;
mod bundle;
mod config;
mod download;
mod models;
mod openvino;
mod urls;
mod ytdlp;

pub(crate) use config::{CrateConfig, get_config, server_features};

use anyhow::Result;

pub(crate) fn run(config: &CrateConfig, profile: &str) -> Result<()> {
    println!(
        "Starting packaging for {} (profile: {})",
        config.package, profile
    );
    println!("OS: {}", std::env::consts::OS);

    download::prepare_cache()?;

    if config.needs_openvino {
        openvino::prepare_openvino(config)?;
    }
    if config.needs_models {
        models::prepare_models(config)?;
    }
    if config.needs_ytdlp {
        ytdlp::prepare_ytdlp(config)?;
    }

    bundle::bundle_binary(config, profile)?;
    archive::archive_dist(config)?;
    bundle::bundle_extensions()?;

    println!(
        "Packaging complete! Artifacts in {}",
        config.dist_dir().display()
    );
    Ok(())
}

/// Remove distribution and cache directories.
pub(crate) fn clean() -> Result<()> {
    download::clean()
}

/// Validate all download URLs.
pub(crate) fn check_urls() -> Result<()> {
    urls::check_urls()
}
