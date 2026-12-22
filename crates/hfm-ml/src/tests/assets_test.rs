#[cfg(test)]
mod tests {
    use super::*;
    use crate::candidate_base_dirs;
    use crate::resolve_asset_path;
    use std::path::{Path, PathBuf};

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
