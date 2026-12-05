use url::Url;

use crate::{Error, Format, Result};

pub(crate) fn parse_master_playlist(url: &Url, manifest: &str) -> Result<Vec<Format>> {
    if !manifest.trim_start().starts_with("#EXTM3U") {
        return Err(Error::ExtractionFailed(
            "HLS response is not an M3U playlist".to_owned(),
        ));
    }

    let mut formats = Vec::new();
    let mut pending_attributes = None;
    for line in manifest
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if let Some(attributes) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending_attributes = Some(parse_attributes(attributes));
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some(attributes) = pending_attributes.take() else {
            continue;
        };
        let media_url = url
            .join(line)
            .map_err(|error| Error::ExtractionFailed(error.to_string()))?;
        let width_height = attributes
            .get("RESOLUTION")
            .and_then(|resolution| resolution.split_once('x'));
        let width = width_height.and_then(|(width, _)| width.parse().ok());
        let height = width_height.and_then(|(_, height)| height.parse().ok());
        let codecs = attributes.get("CODECS").map(String::as_str).unwrap_or("");
        let codecs_missing = codecs.is_empty();
        let video_codec = codecs
            .split(',')
            .map(str::trim)
            .find(|codec| {
                codec.starts_with("avc")
                    || codec.starts_with("hev")
                    || codec.starts_with("hvc")
                    || codec.starts_with("vp")
                    || codec.starts_with("av01")
            })
            .map(str::to_owned);
        let audio_codec = codecs
            .split(',')
            .map(str::trim)
            .find(|codec| {
                codec.starts_with("mp4a")
                    || codec.starts_with("opus")
                    || codec.starts_with("ac-3")
                    || codec.starts_with("ec-3")
            })
            .map(str::to_owned);
        formats.push(Format {
            url: media_url.to_string(),
            format_id: attributes
                .get("NAME")
                .cloned()
                .or_else(|| height.map(|height| format!("{height}p")))
                .unwrap_or_else(|| format!("hls-{}", formats.len())),
            ext: "ts".to_owned(),
            protocol: "m3u8_native".to_owned(),
            filesize: None,
            vcodec: video_codec.or_else(|| codecs_missing.then(|| "unknown".to_owned())),
            acodec: audio_codec.or_else(|| codecs_missing.then(|| "unknown".to_owned())),
            width,
            height,
            bitrate: attributes
                .get("AVERAGE-BANDWIDTH")
                .or_else(|| attributes.get("BANDWIDTH"))
                .and_then(|bitrate| bitrate.parse().ok()),
        });
    }

    if formats.is_empty() {
        formats.push(Format {
            url: url.to_string(),
            format_id: "hls".to_owned(),
            ext: "ts".to_owned(),
            protocol: "m3u8_native".to_owned(),
            filesize: None,
            vcodec: Some("unknown".to_owned()),
            acodec: Some("unknown".to_owned()),
            width: None,
            height: None,
            bitrate: None,
        });
    }

    Ok(formats)
}

fn parse_attributes(input: &str) -> std::collections::HashMap<String, String> {
    let mut attributes = std::collections::HashMap::new();
    let mut parts = Vec::new();
    let (mut in_quotes, mut start) = (false, 0);
    for (index, character) in input.char_indices() {
        match character {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                parts.push(&input[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&input[start..]);

    for part in parts {
        if let Some((key, value)) = part.split_once('=') {
            attributes.insert(
                key.trim().to_owned(),
                value.trim().trim_matches('"').to_owned(),
            );
        }
    }
    attributes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hls_variants_and_relative_urls() {
        let url = Url::parse("https://cdn.example/live/master.m3u8").unwrap();
        let manifest = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720,CODECS=\"avc1.4d401f,mp4a.40.2\"\n720/index.m3u8\n";

        let formats = parse_master_playlist(&url, manifest).unwrap();

        assert_eq!(formats.len(), 1);
        assert_eq!(formats[0].url, "https://cdn.example/live/720/index.m3u8");
        assert_eq!(formats[0].height, Some(720));
        assert_eq!(formats[0].bitrate, Some(2_500_000));
        assert_eq!(formats[0].vcodec.as_deref(), Some("avc1.4d401f"));
        assert_eq!(formats[0].acodec.as_deref(), Some("mp4a.40.2"));
    }
}
