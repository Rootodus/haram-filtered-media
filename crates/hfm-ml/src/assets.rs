//! Shared asset and model path resolution across packaged and development builds.

use std::path::{Path, PathBuf};

/// Standard search directories in priority order:
/// 1. Current working directory (dist root when launched via launcher)
/// 2. Executable directory (packaged `lib/` or standalone binary dir)
/// 3. Executable parent directory (`../` when core binary sits inside `lib/`)
/// 4. Optional crate/dev fallback directory
pub fn candidate_base_dirs(dev_fallback: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(4);

    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd);
    }

    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        dirs.push(exe_dir.to_path_buf());
        if let Some(parent) = exe_dir.parent() {
            dirs.push(parent.to_path_buf());
        }
    }

    if let Some(fallback) = dev_fallback {
        dirs.push(fallback.to_path_buf());
    }

    dirs
}

/// Search `candidate_base_dirs` for `rel_path`, returning the first existing path
/// or falling back to `dev_fallback.join(rel_path)` (or `rel_path` itself).
pub fn resolve_asset_path(rel_path: impl AsRef<Path>, dev_fallback: Option<&Path>) -> PathBuf {
    let rel = rel_path.as_ref();
    for base in candidate_base_dirs(dev_fallback) {
        let candidate = base.join(rel);
        if candidate.exists() {
            return candidate;
        }
    }

    if let Some(fallback) = dev_fallback {
        fallback.join(rel)
    } else {
        rel.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_candidate_base_dirs_includes_fallback_last() {
        let fallback = Path::new("/custom/dev/fallback");
        let dirs = candidate_base_dirs(Some(fallback));
        assert!(!dirs.is_empty());
        assert_eq!(dirs.last().unwrap(), fallback);
    }

    #[test]
    fn test_resolve_asset_path_fallback_and_missing() {
        // 1. Existing path relative to dev_fallback resolves to fallback/rel_path
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let resolved = resolve_asset_path("Cargo.toml", Some(manifest_dir));
        assert!(resolved.ends_with("Cargo.toml"));
        assert!(resolved.exists());

        // 2. Non-existent asset falls back to dev_fallback.join(rel_path)
        let missing_with_fb = resolve_asset_path("models/nonexistent.onnx", Some(manifest_dir));
        assert_eq!(
            missing_with_fb,
            manifest_dir.join("models/nonexistent.onnx")
        );

        // 3. Non-existent asset without dev_fallback returns rel_path unchanged
        let missing_no_fb = resolve_asset_path("models/nonexistent.onnx", None);
        assert_eq!(missing_no_fb, PathBuf::from("models/nonexistent.onnx"));
    }
}
