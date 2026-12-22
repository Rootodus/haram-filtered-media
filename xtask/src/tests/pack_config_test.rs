#[cfg(test)]
mod tests {

    use crate::get_config;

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
