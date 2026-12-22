#[cfg(test)]
mod tests {
    use crate::ml::DemucsConfig;
    use crate::ml::ExecutionProvider;
    use crate::ml::demucs::interleaved_to_planar;

    #[test]
    fn test_interleaved_to_planar_layout() {
        // 3 stereo frames: [L0, R0, L1, R1, L2, R2]
        let interleaved = vec![0.1, -0.1, 0.2, -0.2, 0.3, -0.3];
        let planar = interleaved_to_planar(&interleaved, 3);
        assert_eq!(planar, vec![0.1, 0.2, 0.3, -0.1, -0.2, -0.3]);

        assert!(interleaved_to_planar(&[], 0).is_empty());
    }

    #[test]
    fn test_demucs_config_preserves_provider() {
        let cfg = DemucsConfig {
            model_path: "dummy.onnx".to_string(),
            provider: ExecutionProvider::OpenVINO {
                device: "CPU".to_string(),
            },
            window_size: 1024,
        };
        let session_cfg = cfg.to_session_config();
        assert!(matches!(
            session_cfg.provider,
            ExecutionProvider::OpenVINO { ref device } if device == "CPU"
        ));
    }
}
