//! Path resolution and banned words parsing.

use std::path::{Path, PathBuf};

/// Reads a banned words file, stripping empty lines and comments (lines starting with '#').
pub fn parse_banned_words(path: &Path) -> Result<Vec<String>, String> {
    let content =
        std::fs::read_to_string(path).map_err(|e| format!("Failed to read {:?}: {}", path, e))?;

    let words: Vec<String> = content
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.to_string())
        .collect();

    if words.is_empty() {
        return Err(format!(
            "{:?} contains no valid words (empty or only comments)",
            path
        ));
    }

    Ok(words)
}

/// Searches the given candidate directories for the ONNX model and banned_words.txt.
pub fn resolve_config_in_dirs(candidates: &[PathBuf]) -> Result<(PathBuf, Vec<String>), String> {
    for base in candidates {
        let m_path = base.join("models").join("bart-base-detox").join("onnx");
        if !m_path.exists() {
            continue;
        }

        let b_paths = [
            base.join("banned_words.txt"),
            base.join("crates")
                .join("hfm-ml")
                .join("data")
                .join("banned_words.txt"),
        ];

        for b_path in &b_paths {
            if b_path.exists() {
                let words = parse_banned_words(b_path)?;
                return Ok((m_path, words));
            }
        }
    }

    Err("Could not find 'models/bart-base-detox/onnx' and 'banned_words.txt' in any candidate directory.".to_string())
}

/// Resolves the configuration using `hfm_ml::candidate_base_dirs` search order:
/// 1. Current working directory (dist root or repo root)
/// 2. Executable directory (packaged `lib/` or standalone binary dir)
/// 3. Executable parent directory (`../` when core binary sits inside `lib/`)
/// 4. Workspace root (`./models/` and `crates/hfm-ml/data/banned_words.txt`)
/// 5. Crate root (`CARGO_MANIFEST_DIR`)
pub fn resolve_config() -> Result<(PathBuf, Vec<String>), String> {
    let candidates = hfm_ml::candidate_base_dirs(Some(Path::new(env!("CARGO_MANIFEST_DIR"))));
    resolve_config_in_dirs(&candidates)
}

#[cfg(test)]
#[path = "tests/setup_test.rs"]
mod tests;
