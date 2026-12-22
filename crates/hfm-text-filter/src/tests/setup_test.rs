#[cfg(test)]
mod tests {

    use crate::setup::parse_banned_words;
    use crate::setup::resolve_config_in_dirs;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_parse_banned_words_clean() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("banned.txt");
        fs::write(&path, "word1\nword2\n").unwrap();

        let words = parse_banned_words(&path).unwrap();
        assert_eq!(words, vec!["word1", "word2"]);
    }

    #[test]
    fn test_parse_banned_words_with_comments_and_blanks() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("banned.txt");
        fs::write(
            &path,
            "# This is a comment\n\nword1\n  word2  \n# Another comment\nword3\n",
        )
        .unwrap();

        let words = parse_banned_words(&path).unwrap();
        assert_eq!(words, vec!["word1", "word2", "word3"]);
    }

    #[test]
    fn test_parse_banned_words_empty_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("banned.txt");
        fs::write(&path, "# Only comments\n\n").unwrap();

        let result = parse_banned_words(&path);
        assert!(result.is_err());
    }

    #[test]
    fn test_resolve_config_in_dirs_success() {
        let dir = tempdir().unwrap();
        let base = dir.path().to_path_buf();

        // Create fake model dir and banned file
        let model_dir = base.join("models").join("bart-base-detox").join("onnx");
        fs::create_dir_all(&model_dir).unwrap();
        fs::write(base.join("banned_words.txt"), "word1").unwrap();

        let (resolved_model, words) = resolve_config_in_dirs(&[base]).unwrap();
        assert_eq!(resolved_model, model_dir);
        assert_eq!(words, vec!["word1"]);
    }

    #[test]
    fn test_resolve_config_in_dirs_fallback_tools_data() {
        let dir = tempdir().unwrap();
        let base = dir.path().to_path_buf();

        // Create fake model dir, but put banned words in tools/data
        let model_dir = base.join("models").join("bart-base-detox").join("onnx");
        fs::create_dir_all(&model_dir).unwrap();
        let tools_data = base.join("tools").join("data");
        fs::create_dir_all(&tools_data).unwrap();
        fs::write(tools_data.join("banned_words.txt"), "word2").unwrap();

        let (resolved_model, words) = resolve_config_in_dirs(&[base]).unwrap();
        assert_eq!(resolved_model, model_dir);
        assert_eq!(words, vec!["word2"]);
    }

    #[test]
    fn test_resolve_config_in_dirs_failure() {
        let dir = tempdir().unwrap();
        let base = dir.path().to_path_buf();

        // Empty directory, nothing to find
        let result = resolve_config_in_dirs(&[base]);
        assert!(result.is_err());
    }
}
