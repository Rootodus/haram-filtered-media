use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone)]
pub(crate) struct StreamEndpoint {
    pub url: String,
    #[allow(dead_code)]
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub(crate) enum ResolvedStreams {
    /// Single combined stream (e.g., progressive MP4 or HLS).
    Muxed(StreamEndpoint),
    /// Adaptive video + audio streams returned in `requested_formats`.
    Split {
        video: StreamEndpoint,
        audio: StreamEndpoint,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedMedia {
    pub title: String,
    pub duration_ns: Option<u64>,
    pub streams: ResolvedStreams,
}

#[derive(Debug, Clone)]
pub(crate) struct SearchResult {
    pub title: String,
    pub channel: String,
    pub duration_label: String,
    pub url: String,
    #[allow(dead_code)]
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct YtdlpFlatEntry {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    uploader: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    webpage_url: Option<String>,
    #[serde(default)]
    thumbnail: Option<String>,
}

#[derive(Debug, Deserialize)]
struct YtdlpOutput {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    http_headers: HashMap<String, String>,
    #[serde(default)]
    requested_formats: Vec<YtdlpFormat>,
}

#[derive(Debug, Deserialize)]
struct YtdlpFormat {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    vcodec: Option<String>,
    #[serde(default)]
    acodec: Option<String>,
    #[serde(default)]
    http_headers: HashMap<String, String>,
}

fn resolve_bundled_bin(base_name: &str) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) {
        format!("{base_name}.exe")
    } else {
        base_name.to_string()
    };

    // 1. Packaged distribution: alongside hfm-player-core inside lib/
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        let candidate = exe_dir.join(&bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    // 2. Fallback if launched directly from dist root (./lib/<bin>)
    if let Ok(cwd) = std::env::current_dir() {
        let candidate = cwd.join("lib").join(&bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

fn build_endpoint(
    url: String,
    base_headers: &HashMap<String, String>,
    format_headers: HashMap<String, String>,
) -> StreamEndpoint {
    let mut headers = base_headers.clone();
    headers.extend(format_headers);
    StreamEndpoint { url, headers }
}

fn into_resolved_media(raw: YtdlpOutput) -> Result<ResolvedMedia, String> {
    let title = raw
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| "Untitled Stream".to_string());

    let duration_ns = raw
        .duration
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|secs| (secs * 1_000_000_000.0) as u64);

    let streams = if raw.requested_formats.len() >= 2 {
        let mut video_ep = None;
        let mut audio_ep = None;

        for fmt in raw.requested_formats {
            let Some(url) = fmt.url.filter(|u| !u.is_empty()) else {
                continue;
            };
            let has_video = fmt.vcodec.as_deref().is_some_and(|v| v != "none");
            let has_audio = fmt.acodec.as_deref().is_some_and(|a| a != "none");

            if has_video && video_ep.is_none() {
                video_ep = Some(build_endpoint(url, &raw.http_headers, fmt.http_headers));
            } else if has_audio && audio_ep.is_none() {
                audio_ep = Some(build_endpoint(url, &raw.http_headers, fmt.http_headers));
            }
        }

        match (video_ep, audio_ep) {
            (Some(video), Some(audio)) => ResolvedStreams::Split { video, audio },
            (Some(video), None) => ResolvedStreams::Muxed(video),
            _ => {
                return Err(
                    "yt-dlp returned requested_formats without a valid video stream".into(),
                );
            }
        }
    } else if let Some(url) = raw.url.filter(|u| !u.is_empty()) {
        ResolvedStreams::Muxed(StreamEndpoint {
            url,
            headers: raw.http_headers,
        })
    } else {
        return Err("yt-dlp did not return a playable stream URL".into());
    };

    Ok(ResolvedMedia {
        title,
        duration_ns,
        streams,
    })
}

fn format_duration_secs(secs: Option<f64>) -> String {
    let Some(s) = secs.filter(|d| d.is_finite() && *d > 0.0) else {
        return "LIVE / --:--".to_string();
    };
    let total = s.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let sec = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m}:{sec:02}")
    }
}

pub(crate) fn search_youtube(query: &str, limit: usize) -> Result<Vec<SearchResult>, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("Search query cannot be empty".into());
    }

    let count = limit.clamp(1, 25);
    let ytdlp_bin = resolve_bundled_bin("yt-dlp").unwrap_or_else(|| PathBuf::from("yt-dlp"));

    let mut cmd = Command::new(&ytdlp_bin);
    cmd.args([
        "--no-config",
        "--no-update",
        "--no-warnings",
        "--flat-playlist",
        "--skip-download",
        "-j",
    ]);
    cmd.arg(format!("ytsearch{count}:{trimmed}"));

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to launch yt-dlp ({}): {}", ytdlp_bin.display(), e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("exit code {:?}", output.status.code())
        } else {
            stderr
        };
        return Err(format!("YouTube search failed: {detail}"));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut results = Vec::new();

    for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(entry) = serde_json::from_str::<YtdlpFlatEntry>(line) else {
            continue;
        };

        let url = entry
            .webpage_url
            .or(entry.url)
            .filter(|u| !u.is_empty())
            .or_else(|| {
                entry
                    .id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .map(|id| format!("https://youtube.com{id}"))
            });

        let Some(url) = url else {
            continue;
        };

        let title = entry
            .title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "Untitled Video".to_string());

        let channel = entry
            .channel
            .or(entry.uploader)
            .filter(|c| !c.trim().is_empty())
            .unwrap_or_else(|| "Unknown channel".to_string());

        results.push(SearchResult {
            title,
            channel,
            duration_label: format_duration_secs(entry.duration),
            url,
            thumbnail_url: entry.thumbnail.filter(|t| !t.trim().is_empty()),
        });
    }

    if results.is_empty() {
        return Err("No YouTube results found for that query.".into());
    }

    Ok(results)
}

pub(crate) fn resolve_url(url: &str) -> Result<ResolvedMedia, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("Stream URL cannot be empty".into());
    }
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("Stream URL must start with http:// or https://".into());
    }

    let ytdlp_bin = resolve_bundled_bin("yt-dlp").unwrap_or_else(|| PathBuf::from("yt-dlp"));

    let mut cmd = Command::new(&ytdlp_bin);
    cmd.args([
        "--no-config",
        "--no-playlist",
        "--no-update",
        "--no-warnings",
        "-f",
        "bv*[height<=1080][protocol!*=m3u8][ext=mp4]+ba[protocol!*=m3u8][ext=m4a]/bv*[height<=1080][protocol!*=m3u8]+ba[protocol!*=m3u8]/b[height<=1080][protocol!*=m3u8]/b",
        "-j",
    ]);

    if let Some(qjs_bin) = resolve_bundled_bin("qjs") {
        cmd.arg("--js-runtimes")
            .arg(format!("quickjs:{}", qjs_bin.display()));
    }

    cmd.arg(trimmed);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to launch yt-dlp ({}): {}", ytdlp_bin.display(), e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("exit code {:?}", output.status.code())
        } else {
            stderr
        };
        return Err(format!("yt-dlp failed: {detail}"));
    }

    let parsed: YtdlpOutput = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Failed to parse yt-dlp JSON output: {e}"))?;

    into_resolved_media(parsed)
}

#[cfg(test)]
mod tests {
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
        assert!(resolve_url("").is_err());
        assert!(resolve_url("   ").is_err());
        assert!(resolve_url("file:///etc/passwd").is_err());
        assert!(resolve_url("ftp://example.invalid/stream.mp4").is_err());
    }
}
