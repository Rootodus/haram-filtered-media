use super::*;

#[test]
fn test_get_config_and_paths() {
    let cfg = get_config("hfm-server").expect("hfm-server config should exist");
    assert_eq!(cfg.package, "hfm-server");
    assert_eq!(cfg.core_renamed, "hfm-server-core");
    assert_eq!(cfg.gui_package, "hfm-gui");
    assert_eq!(cfg.gui_bin, "hfm-gui");
    assert_eq!(cfg.needs_openvino, cfg!(target_os = "linux"));
    assert!(cfg.needs_models);
    assert!(cfg.needs_ytdlp);

    assert!(cfg.dist_dir().ends_with("dist/hfm-server"));
    assert!(cfg.lib_dir().ends_with("dist/hfm-server/lib"));

    let archive = cfg.archive_name();
    assert!(archive.starts_with("hfm-server-"));
    assert!(archive.ends_with(".zip") || archive.ends_with(".tar.gz"));

    assert!(get_config("nonexistent-crate").is_err());
}
