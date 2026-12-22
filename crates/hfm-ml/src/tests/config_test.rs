#[cfg(test)]
mod tests {

    use crate::ExecutionProvider;
    use crate::SessionConfig;

    #[test]
    fn test_session_config_defaults_and_thread_bounds() {
        let video = SessionConfig::video_default();
        assert_eq!(video.intra_threads, 1);
        assert_eq!(video.inter_threads, 1);
        assert!(!video.disable_cpu_fallback);

        #[cfg(target_os = "linux")]
        assert!(matches!(
            video.provider,
            ExecutionProvider::OpenVINO { ref device } if device == "GPU"
        ));
        #[cfg(target_os = "windows")]
        assert!(matches!(video.provider, ExecutionProvider::DirectML));
        #[cfg(target_vendor = "apple")]
        assert!(matches!(video.provider, ExecutionProvider::CoreML));

        for cfg in [
            SessionConfig::audio_default(),
            SessionConfig::text_default(),
        ] {
            assert!(matches!(cfg.provider, ExecutionProvider::Cpu));
            assert!((1..=4).contains(&cfg.intra_threads));
            assert_eq!(cfg.inter_threads, 1);
            assert!(!cfg.disable_cpu_fallback);
        }
    }
}
