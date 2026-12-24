//! ONNX model packaging logic.

use anyhow::{Result, bail};
use std::fs;
use std::path::Path;

use super::config::{CrateConfig, workspace_root};
use super::download::{cache_dir, download_file, ensure_dir};
use super::urls::{KIM_VOCAL_2_MODEL_URL, PPHUMANSEG_MODEL_URL, UVR_MDX_VOC_FT_MODEL_URL};

fn install_downloaded_model(
    label: &str,
    filename: &str,
    url: &str,
    cache_dir: &Path,
    dist_models_dir: &Path,
) -> Result<()> {
    let cache_path = cache_dir.join(filename);
    let dest_path = dist_models_dir.join(filename);

    if !cache_path.exists() {
        println!("Downloading {label} model...");
        download_file(url, &cache_path)?;
    } else {
        println!("{label} model already cached.");
    }

    if !dest_path.exists() {
        fs::copy(&cache_path, &dest_path)?;
        println!("Copied {label} model to {}/", dist_models_dir.display());
    }

    Ok(())
}

pub(super) fn prepare_models(config: &CrateConfig) -> Result<()> {
    let cache_dir = cache_dir().join("models");
    ensure_dir(&cache_dir)?;

    let dist_models_dir = config.dist_dir().join("models");
    ensure_dir(&dist_models_dir)?;

    // --- Video segmentation model ---
    install_downloaded_model(
        "PPHumanSeg",
        "human_segmentation_pphumanseg_2023mar.onnx",
        PPHUMANSEG_MODEL_URL,
        &cache_dir,
        &dist_models_dir,
    )?;

    // --- Audio vocal isolation models ---
    install_downloaded_model(
        "UVR-MDX-NET-Voc_FT",
        "UVR-MDX-NET-Voc_FT.onnx",
        UVR_MDX_VOC_FT_MODEL_URL,
        &cache_dir,
        &dist_models_dir,
    )?;

    install_downloaded_model(
        "Kim_Vocal_2",
        "Kim_Vocal_2.onnx",
        KIM_VOCAL_2_MODEL_URL,
        &cache_dir,
        &dist_models_dir,
    )?;

    // --- DTTNet Vocals (locally exported via crates/hfm-media/tools/export_dttnet_to_onnx.py) ---
    let dttnet_filename = "dttnet_vocals.onnx";
    let dttnet_dest = dist_models_dir.join(dttnet_filename);
    if !dttnet_dest.exists() {
        let dev_model = workspace_root()
            .join("crates/hfm-media/models")
            .join(dttnet_filename);
        let cached_model = cache_dir.join(dttnet_filename);

        if dev_model.exists() {
            fs::copy(&dev_model, &dttnet_dest)?;
            println!(
                "Copied DTTNet Vocals model from crates/hfm-media/models/ to {}/",
                dist_models_dir.display()
            );
        } else if cached_model.exists() {
            fs::copy(&cached_model, &dttnet_dest)?;
            println!(
                "Copied cached DTTNet Vocals model to {}/",
                dist_models_dir.display()
            );
        } else {
            bail!(
                "Missing {dttnet_filename}: export it first with `uv run crates/hfm-media/tools/export_dttnet_to_onnx.py`"
            );
        }
    }

    Ok(())
}
