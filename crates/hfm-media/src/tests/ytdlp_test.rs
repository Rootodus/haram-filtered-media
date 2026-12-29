use super::*;

#[test]
fn test_format_duration_secs() {
    assert_eq!(format_duration_secs(None), "LIVE / --:--");
    assert_eq!(format_duration_secs(Some(0.0)), "LIVE / --:--");
    assert_eq!(format_duration_secs(Some(-5.0)), "LIVE / --:--");
    assert_eq!(format_duration_secs(Some(f64::NAN)), "LIVE / --:--");
    assert_eq!(format_duration_secs(Some(65.0)), "1:05");
    assert_eq!(format_duration_secs(Some(3661.0)), "1:01:01");
}

#[test]
fn test_into_resolved_media_muxed_and_split() {
    // 1. Muxed stream
    let muxed_json = r#"{
            "title": "Test Video",
            "duration": 12.5,
            "url": "https://example.com",
            "http_headers": { "User-Agent": "TestAgent" }
        }"#;
    let raw: YtdlpOutput = serde_json::from_str(muxed_json).unwrap();
    let resolved = into_resolved_media(raw).unwrap();
    assert_eq!(resolved.title, "Test Video");
    assert_eq!(resolved.duration_ns, Some(12_500_000_000));
    match resolved.streams {
        ResolvedStreams::Muxed(ep) => {
            assert_eq!(ep.url, "https://example.com");
            assert_eq!(ep.headers.get("User-Agent").unwrap(), "TestAgent");
        }
        _ => panic!("Expected Muxed stream"),
    }

    // 2. Split adaptive streams with per-format header override
    let split_json = r#"{
            "title": "",
            "duration": -1.0,
            "http_headers": { "X-Base": "1", "User-Agent": "Base" },
            "requested_formats": [
                {
                    "url": "https://example.com/video.mp4",
                    "vcodec": "avc1",
                    "acodec": "none",
                    "http_headers": { "User-Agent": "VideoOverride" }
                },
                {
                    "url": "https://example.com/audio.m4a",
                    "vcodec": "none",
                    "acodec": "mp4a"
                }
            ]
        }"#;
    let raw_split: YtdlpOutput = serde_json::from_str(split_json).unwrap();
    let resolved_split = into_resolved_media(raw_split).unwrap();
    assert_eq!(resolved_split.title, "Untitled Stream");
    assert_eq!(resolved_split.duration_ns, None);
    match resolved_split.streams {
        ResolvedStreams::Split { video, audio } => {
            assert_eq!(video.url, "https://example.com/video.mp4");
            assert_eq!(video.headers.get("User-Agent").unwrap(), "VideoOverride");
            assert_eq!(video.headers.get("X-Base").unwrap(), "1");
            assert_eq!(audio.url, "https://example.com/audio.m4a");
            assert_eq!(audio.headers.get("User-Agent").unwrap(), "Base");
        }
        _ => panic!("Expected Split streams"),
    }

    // 3. Split formats where only video has a valid URL -> falls back to Muxed
    let video_only_split = r#"{
            "requested_formats": [
                { "url": "https://example.com/video.mp4", "vcodec": "avc1", "acodec": "none" },
                { "url": "", "vcodec": "none", "acodec": "mp4a" }
            ]
        }"#;
    let raw_vo: YtdlpOutput = serde_json::from_str(video_only_split).unwrap();
    let resolved_vo = into_resolved_media(raw_vo).unwrap();
    assert!(matches!(resolved_vo.streams, ResolvedStreams::Muxed(_)));
}

#[test]
fn test_into_resolved_media_errors_without_playable_video() {
    let audio_only_json = r#"{
            "requested_formats": [
                { "url": "https://example.com", "vcodec": "none", "acodec": "mp4a" },
                { "url": "https://example.com", "vcodec": "none", "acodec": "opus" }
            ]
        }"#;
    let raw: YtdlpOutput = serde_json::from_str(audio_only_json).unwrap();
    assert!(into_resolved_media(raw).is_err());

    let empty_json = r#"{ "title": "Empty" }"#;
    let raw_empty: YtdlpOutput = serde_json::from_str(empty_json).unwrap();
    assert!(into_resolved_media(raw_empty).is_err());
}

#[test]
fn test_resolve_url_rejects_invalid_schemes_fast() {
    assert!(resolve_url("", CodecPreference::default()).is_err());
    assert!(resolve_url("   ", CodecPreference::default()).is_err());
    assert!(resolve_url("file:///etc/passwd", CodecPreference::default()).is_err());
    assert!(
        resolve_url(
            "ftp://example.invalid/stream.mp4",
            CodecPreference::default()
        )
        .is_err()
    );
}

#[test]
fn test_parse_search_entries_fallbacks_and_malformed_lines() {
    let ndjson = r#"
not valid json at all
{"id": "", "title": "Skip empty id"}
{"webpage_url": "https://example.com", "title": "First", "channel": "ChanA", "duration": 90.0}
{"url": "https://example.com", "title": "", "uploader": "UploaderB", "duration": null}
{"id": "abc123XYZ", "title": "Third"}
"#;

    let results = parse_search_entries(ndjson).unwrap();
    assert_eq!(results.len(), 3);

    assert_eq!(results[0].title, "First");
    assert_eq!(results[0].channel, "ChanA");
    assert_eq!(results[0].duration_label, "1:30");
    assert_eq!(results[0].url, "https://example.com");

    assert_eq!(results[1].title, "Untitled Video");
    assert_eq!(results[1].channel, "UploaderB");
    assert_eq!(results[1].duration_label, "LIVE / --:--");
    assert_eq!(results[1].url, "https://example.com");

    assert_eq!(results[2].title, "Third");
    assert_eq!(results[2].channel, "Unknown channel");
    assert!(results[2].url.contains("abc123XYZ"));

    // Empty / all-invalid output returns Err
    assert!(parse_search_entries("\n   \n{bad json}\n").is_err());
}
