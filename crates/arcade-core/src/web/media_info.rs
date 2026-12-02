//! What a media link holds, before anything is downloaded: its title, who posted it, how long it is, which
//! qualities it comes in and a small thumbnail. The downloader page shows this as a preview card.

use super::{stage_dir, ytdlp::YtDlp};
use crate::{network, process};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;
use serde_json::Value;
use std::{ffi::OsString, fs, path::Path, sync::atomic::AtomicBool, time::Duration};

/// How long a preview may take. A slow site still downloads; it only loses its preview card.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(45);
/// A thumbnail larger than this is left out of the card.
const THUMBNAIL_LIMIT: u64 = 1024 * 1024;

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uploader: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<u64>,
    /// Video heights on offer, highest first (`[2160, 1080, 720]`). Empty for audio-only links.
    pub heights: Vec<u64>,
    /// The largest size yt-dlp expects for the best video and audio, when the site says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approx_bytes: Option<u64>,
    pub has_audio: bool,
    /// The thumbnail as a `data:` URL, so the page shows it without loading anything from the site.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
}

pub fn media_info(url: &str, cancelled: &AtomicBool) -> Result<MediaInfo, String> {
    let url = network::validate_http_url(url)?;
    let ytdlp = YtDlp::discover()?;
    let root = std::env::temp_dir();
    let stage = stage_dir(&root)?;
    let mut args = ytdlp.base_args("thumb.%(ext)s");
    args.extend(
        [
            "--no-simulate",
            "--skip-download",
            "--write-thumbnail",
            "--dump-single-json",
            "--",
            &url,
        ]
        .map(OsString::from),
    );
    let mut spec = ytdlp.spec(args, stage.path());
    spec.timeout = PREVIEW_TIMEOUT;
    let output = process::run(&spec, cancelled).map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(super::ytdlp::failure(&output.stderr, &url));
    }
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| "yt-dlp did not describe this link".to_string())?;
    let mut info = parse(&json);
    info.thumbnail = thumbnail_data_url(stage.path());
    Ok(info)
}

fn parse(json: &Value) -> MediaInfo {
    let formats = json["formats"].as_array().cloned().unwrap_or_default();
    let mut heights: Vec<u64> = formats
        .iter()
        .filter(|format| {
            format["vcodec"]
                .as_str()
                .is_some_and(|codec| codec != "none")
        })
        .filter_map(|format| format["height"].as_u64())
        .filter(|height| *height >= 144)
        .collect();
    heights.sort_unstable_by(|a, b| b.cmp(a));
    heights.dedup();
    let has_audio = formats.is_empty()
        || formats.iter().any(|format| {
            format["acodec"]
                .as_str()
                .is_some_and(|codec| codec != "none")
        });
    let size = |format: &Value| {
        format["filesize"]
            .as_u64()
            .or_else(|| format["filesize_approx"].as_u64())
    };
    let best_video = formats
        .iter()
        .filter(|format| {
            format["vcodec"]
                .as_str()
                .is_some_and(|codec| codec != "none")
        })
        .filter_map(size)
        .max();
    let best_audio = formats
        .iter()
        .filter(|format| {
            format["vcodec"].as_str() == Some("none")
                && format["acodec"]
                    .as_str()
                    .is_some_and(|codec| codec != "none")
        })
        .filter_map(size)
        .max();
    let approx_bytes = match (best_video, best_audio) {
        (Some(video), Some(audio)) => Some(video + audio),
        (video, audio) => video.or(audio).or_else(|| size(json)),
    };
    let text = |key: &str| {
        json[key]
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.chars().take(200).collect::<String>())
    };
    MediaInfo {
        title: text("title").unwrap_or_else(|| "Untitled".into()),
        uploader: text("uploader").or_else(|| text("channel")),
        duration_seconds: json["duration"]
            .as_f64()
            .map(|seconds| seconds.round() as u64),
        heights,
        approx_bytes,
        has_audio,
        thumbnail: None,
    }
}

fn thumbnail_data_url(dir: &Path) -> Option<String> {
    let entry = fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().starts_with("thumb."))?;
    if entry.metadata().ok()?.len() > THUMBNAIL_LIMIT {
        return None;
    }
    let bytes = fs::read(entry.path()).ok()?;
    let mime = match bytes.get(..12)? {
        [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => "image/webp",
        // Anything else (an HTML error page saved under the thumbnail's name) is left out.
        _ => return None,
    };
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_card_lists_heights_once_highest_first_and_adds_video_and_audio_sizes() {
        let info = parse(&json!({
            "title": "  A trip  ",
            "channel": "Someone",
            "duration": 61.6,
            "formats": [
                {"vcodec": "avc1", "acodec": "none", "height": 720, "filesize": 1000},
                {"vcodec": "vp9", "acodec": "none", "height": 1080, "filesize_approx": 3000},
                {"vcodec": "avc1", "acodec": "none", "height": 1080, "filesize": 2500},
                {"vcodec": "none", "acodec": "opus", "filesize": 200},
                {"vcodec": "avc1", "acodec": "none", "height": 90},
            ],
        }));
        assert_eq!(info.title, "A trip");
        assert_eq!(info.uploader.as_deref(), Some("Someone"));
        assert_eq!(info.duration_seconds, Some(62));
        assert_eq!(info.heights, vec![1080, 720]);
        assert_eq!(info.approx_bytes, Some(3200));
        assert!(info.has_audio);
    }

    #[test]
    fn an_audio_link_has_no_heights() {
        let info = parse(&json!({"formats": [{"vcodec": "none", "acodec": "mp3", "filesize": 5}]}));
        assert_eq!(info.title, "Untitled");
        assert!(info.heights.is_empty());
        assert_eq!(info.approx_bytes, Some(5));
    }

    #[test]
    fn only_real_images_become_the_thumbnail() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("thumb.jpg"), b"<html>not an image</html>").unwrap();
        assert_eq!(thumbnail_data_url(dir.path()), None);
        fs::write(
            dir.path().join("thumb.jpg"),
            [0xFF, 0xD8, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        )
        .unwrap();
        assert!(
            thumbnail_data_url(dir.path())
                .unwrap()
                .starts_with("data:image/jpeg;base64,")
        );
    }
}
