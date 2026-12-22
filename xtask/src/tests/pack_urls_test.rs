#[cfg(test)]
mod tests {

    use crate::pack::urls::OPENVINO_VERSION;
    use crate::pack::urls::QJS_VERSION;
    use crate::pack::urls::YTDLP_VERSION;
    use crate::pack::urls::openvino_url;
    use crate::pack::urls::qjs_url;
    use crate::pack::urls::ytdlp_url;

    #[test]
    fn test_generated_urls_contain_pinned_versions() {
        let ov = openvino_url().expect("openvino_url should succeed on supported OS");
        assert!(ov.starts_with("https://"));
        assert!(ov.contains(OPENVINO_VERSION));

        let yt = ytdlp_url().expect("ytdlp_url should succeed on supported OS");
        assert!(yt.starts_with("https://"));
        assert!(yt.contains(YTDLP_VERSION));

        let qjs = qjs_url().expect("qjs_url should succeed on supported OS");
        assert!(qjs.starts_with("https://"));
        assert!(qjs.contains(QJS_VERSION));
    }
}
