use serde_json::Value;
use url::Url;

use super::generic::meta_content;
use crate::http::{YOUTUBE_IOS_PRODUCER_USER_AGENT, build_client};
use crate::{Error, Extractor, Format, MediaInfo, Result};

const IOS_PRODUCER_CLIENT_VERSION: &str = "0.147.945";

pub struct YoutubeExtractor;

impl Extractor for YoutubeExtractor {
    fn name(&self) -> &'static str {
        "youtube"
    }

    fn suitable(&self, url: &Url) -> bool {
        let host = url.host_str().unwrap_or_default();
        host == "youtu.be"
            || host == "youtube.com"
            || host.ends_with(".youtube.com")
            || host == "youtube-nocookie.com"
            || host.ends_with(".youtube-nocookie.com")
    }

    fn extract(&self, url: &Url) -> Result<MediaInfo> {
        let video_id = video_id(url).ok_or_else(|| {
            Error::ExtractionFailed(
                "YouTube URL does not identify a single video (expected a watch, shorts, embed, or youtu.be URL)"
                    .to_owned(),
            )
        })?;
        let client = build_client()?;
        let watch_url =
            Url::parse_with_params("https://www.youtube.com/watch", &[("v", video_id.as_str())])?;
        let response = client.get(watch_url).send()?.error_for_status()?;
        let final_url = response.url().clone();
        let webpage = response.text()?;
        let mut player_response = embedded_json(&webpage, "ytInitialPlayerResponse")
            .and_then(|json| serde_json::from_str::<Value>(json).ok());
        let mut formats = player_response
            .as_ref()
            .map(parse_player_formats)
            .unwrap_or_default();
        if should_try_ios_producer_client(&formats)
            && let Some(api_key) = innertube_api_key(&webpage)
        {
            let api_url = Url::parse_with_params(
                "https://www.youtube.com/youtubei/v1/player",
                &[("key", api_key.as_str())],
            )?;
            let api_response: Value = client
                .post(api_url)
                .header("X-YouTube-Client-Name", "92")
                .header("X-YouTube-Client-Version", IOS_PRODUCER_CLIENT_VERSION)
                .header("User-Agent", YOUTUBE_IOS_PRODUCER_USER_AGENT)
                .json(&serde_json::json!({
                    "videoId": video_id,
                    "context": {
                        "client": {
                            "clientName": "IOS_PRODUCER",
                            "clientVersion": IOS_PRODUCER_CLIENT_VERSION,
                            "deviceMake": "Apple",
                            "deviceModel": "iPhone16,2",
                            "userAgent": YOUTUBE_IOS_PRODUCER_USER_AGENT,
                            "osName": "iPhone",
                            "osVersion": "18.3.2.22D82"
                        }
                    },
                    "contentCheckOk": true,
                    "racyCheckOk": true
                }))
                .send()?
                .error_for_status()?
                .json()?;
            let producer_formats = parse_player_formats(&api_response);
            if !producer_formats.is_empty() {
                formats = producer_formats;
                player_response = Some(api_response);
            }
        }
        if formats.is_empty() {
            if player_response.is_none() {
                return Err(Error::ExtractionFailed(format!(
                    "YouTube did not provide player data for video {video_id}; the video may be unavailable"
                )));
            }
            return Err(Error::ExtractionFailed(format!(
                "YouTube returned no directly downloadable formats for video {video_id}; encrypted player signatures are not supported by this client"
            )));
        }

        let title = player_response
            .as_ref()
            .and_then(|response| {
                response
                    .pointer("/videoDetails/title")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .or_else(|| meta_content(&webpage, "og:title"))
            .unwrap_or_else(|| video_id.clone());
        Ok(MediaInfo {
            id: video_id,
            title,
            webpage_url: final_url.to_string(),
            extractor_key: self.name().to_owned(),
            formats,
        })
    }
}

fn parse_player_formats(player_response: &Value) -> Vec<Format> {
    let mut formats = Vec::new();
    if let Some(streaming_data) = player_response.get("streamingData") {
        for key in ["formats", "adaptiveFormats"] {
            if let Some(items) = streaming_data.get(key).and_then(Value::as_array) {
                for item in items {
                    if let Some(format) = parse_format(item) {
                        formats.push(format);
                    }
                }
            }
        }
    }
    sort_and_deduplicate_formats(&mut formats);
    formats
}

fn sort_and_deduplicate_formats(formats: &mut Vec<Format>) {
    formats.sort_by(|left, right| {
        left.height
            .cmp(&right.height)
            .then_with(|| left.bitrate.cmp(&right.bitrate))
    });
    formats.dedup_by(|left, right| left.url == right.url);
}

fn should_try_ios_producer_client(formats: &[Format]) -> bool {
    !formats.iter().any(|format| {
        format
            .vcodec
            .as_deref()
            .is_some_and(|codec| codec != "none")
            && format
                .acodec
                .as_deref()
                .is_some_and(|codec| codec != "none")
    })
}

fn innertube_api_key(webpage: &str) -> Option<String> {
    let marker = "\"INNERTUBE_API_KEY\"";
    let key_start = webpage.find(marker)? + marker.len();
    let colon = key_start + webpage[key_start..].find(':')?;
    let value = webpage[colon + 1..].trim_start();
    if !value.starts_with('"') {
        return None;
    }
    let end = value
        .char_indices()
        .skip(1)
        .find_map(|(offset, character)| {
            (character == '"' && !is_escaped(value, offset)).then_some(offset)
        })?;
    serde_json::from_str(&value[..=end]).ok()
}

fn is_escaped(value: &str, quote_offset: usize) -> bool {
    value[..quote_offset]
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'\\')
        .count()
        % 2
        == 1
}

fn video_id(url: &Url) -> Option<String> {
    if url.host_str() == Some("youtu.be") {
        return url
            .path_segments()?
            .next()?
            .split('/')
            .next()
            .filter(|id| valid_video_id(id))
            .map(str::to_owned);
    }
    if let Some(id) = url
        .query_pairs()
        .find_map(|(key, value)| (key == "v" && valid_video_id(&value)).then(|| value.into_owned()))
    {
        return Some(id);
    }
    let segments: Vec<_> = url.path_segments()?.collect();
    segments.windows(2).find_map(|parts| {
        matches!(parts[0], "shorts" | "embed" | "live" | "v")
            .then_some(parts[1])
            .filter(|id| valid_video_id(id))
            .map(str::to_owned)
    })
}

fn valid_video_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn embedded_json<'a>(page: &'a str, marker: &str) -> Option<&'a str> {
    let marker_start = page.find(marker)?;
    let start = marker_start + page[marker_start..].find('{')?;
    let bytes = page.as_bytes();
    let (mut depth, mut in_string, mut escaped) = (0_u32, false, false);
    for (offset, byte) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
            continue;
        }

        match byte {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return page.get(start..=offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_format(value: &Value) -> Option<Format> {
    let url = stream_url(value)?;
    let media_url = Url::parse(&url).ok()?;
    if !matches!(media_url.scheme(), "http" | "https") {
        return None;
    }
    let mime = value.get("mimeType")?.as_str()?;
    let (media_type, container) = mime.split_once('/')?;
    let container = container.split(';').next()?.trim();
    let codecs = mime
        .split_once("codecs=\"")
        .and_then(|(_, value)| value.split('"').next())
        .unwrap_or("");
    let codec_list: Vec<_> = codecs.split(',').map(str::trim).collect();
    let audio_codec = codec_list.iter().find(|codec| {
        codec.starts_with("mp4a")
            || codec.starts_with("opus")
            || codec.starts_with("vorbis")
            || codec.starts_with("aac")
    });
    let video_codec = codec_list.iter().find(|codec| {
        codec.starts_with("avc")
            || codec.starts_with("hev")
            || codec.starts_with("hvc")
            || codec.starts_with("vp")
            || codec.starts_with("av01")
    });
    let has_video = media_type == "video";
    let has_audio = media_type == "audio" || audio_codec.is_some();
    let ext = if media_type == "audio" && container == "mp4" {
        "m4a"
    } else {
        container
    };

    Some(Format {
        url,
        format_id: value
            .get("itag")
            .and_then(Value::as_u64)
            .map(|itag| itag.to_string())
            .unwrap_or_else(|| "youtube".to_owned()),
        ext: ext.to_owned(),
        protocol: "https".to_owned(),
        filesize: value
            .get("contentLength")
            .and_then(Value::as_str)
            .and_then(|length| length.parse().ok()),
        vcodec: has_video.then(|| {
            video_codec
                .map(|codec| (*codec).to_owned())
                .unwrap_or_else(|| "unknown".to_owned())
        }),
        acodec: has_audio.then(|| {
            audio_codec
                .map(|codec| (*codec).to_owned())
                .unwrap_or_else(|| "unknown".to_owned())
        }),
        width: value
            .get("width")
            .and_then(Value::as_u64)
            .and_then(|width| u32::try_from(width).ok()),
        height: value
            .get("height")
            .and_then(Value::as_u64)
            .and_then(|height| u32::try_from(height).ok()),
        bitrate: value
            .get("averageBitrate")
            .or_else(|| value.get("bitrate"))
            .and_then(Value::as_u64),
    })
}

fn stream_url(value: &Value) -> Option<String> {
    if let Some(url) = value.get("url").and_then(Value::as_str) {
        return Some(url.to_owned());
    }

    let cipher = value
        .get("signatureCipher")
        .or_else(|| value.get("cipher"))?
        .as_str()?;
    let query_url = Url::parse(&format!("https://youtube.invalid/?{cipher}")).ok()?;
    let parameters: std::collections::HashMap<_, _> = query_url.query_pairs().collect();
    if parameters.contains_key("s") {
        return None;
    }
    let media_url = parameters.get("url")?;
    let signature = parameters
        .get("sig")
        .or_else(|| parameters.get("signature"))?;
    let signature_parameter = parameters
        .get("sp")
        .map_or("signature", |value| value.as_ref());
    let mut media_url = Url::parse(media_url).ok()?;
    media_url
        .query_pairs_mut()
        .append_pair(signature_parameter, signature);
    Some(media_url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_youtube_hosts_and_video_url_shapes() {
        let extractor = YoutubeExtractor;
        let watch = Url::parse("https://www.youtube.com/watch?v=abcdefghijk").unwrap();
        let short = Url::parse("https://youtu.be/abcdefghijk?t=12").unwrap();
        let shorts = Url::parse("https://youtube.com/shorts/abcdefghijk").unwrap();

        assert!(extractor.suitable(&watch));
        assert_eq!(video_id(&watch).as_deref(), Some("abcdefghijk"));
        assert_eq!(video_id(&short).as_deref(), Some("abcdefghijk"));
        assert_eq!(video_id(&shorts).as_deref(), Some("abcdefghijk"));
    }

    #[test]
    fn extracts_embedded_json_with_nested_strings() {
        let page = r#"window.ytInitialPlayerResponse = {"label":"} escaped \\\" brace","nested":{"ok":true}};tail"#;

        let parsed: Value =
            serde_json::from_str(embedded_json(page, "ytInitialPlayerResponse").unwrap()).unwrap();

        assert_eq!(parsed["nested"]["ok"], true);
    }

    #[test]
    fn extracts_innertube_api_key_from_page_config() {
        let page = r#"<script>{"INNERTUBE_API_KEY":"public-key"}</script>"#;

        assert_eq!(innertube_api_key(page).as_deref(), Some("public-key"));
    }

    #[test]
    fn parses_direct_formats_from_innertube_player_response() {
        let player_response = serde_json::json!({
            "streamingData": {
                "formats": [{
                    "url": "https://cdn.example/video.mp4?sig=already-signed",
                    "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                    "itag": 18,
                    "height": 360,
                    "bitrate": 500000
                }]
            }
        });

        let formats = parse_player_formats(&player_response);

        assert_eq!(formats.len(), 1);
        assert!(formats[0].url.contains("sig=already-signed"));
        assert_eq!(formats[0].height, Some(360));
    }

    #[test]
    fn tries_ios_producer_formats_when_watch_page_has_no_muxed_stream() {
        let separate = [
            parse_format(&serde_json::json!({
                "url": "https://cdn.example/video.mp4",
                "mimeType": "video/mp4; codecs=\"avc1.42001E\""
            }))
            .unwrap(),
            parse_format(&serde_json::json!({
                "url": "https://cdn.example/audio.m4a",
                "mimeType": "audio/mp4; codecs=\"mp4a.40.2\""
            }))
            .unwrap(),
        ];
        let muxed = parse_format(&serde_json::json!({
            "url": "https://cdn.example/muxed.mp4",
            "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\""
        }))
        .unwrap();

        assert!(should_try_ios_producer_client(&separate));
        assert!(!should_try_ios_producer_client(&[muxed]));
    }

    #[test]
    fn skips_ciphered_streams_and_parses_direct_formats() {
        let value = serde_json::json!({
            "url": "https://cdn.example/video.mp4",
            "mimeType": "video/mp4; codecs=\"avc1.640028,mp4a.40.2\"",
            "itag": 137,
            "height": 1080,
            "bitrate": 4000000
        });

        let format = parse_format(&value).unwrap();
        assert_eq!(format.format_id, "137");
        assert_eq!(format.height, Some(1080));
        assert_eq!(format.vcodec.as_deref(), Some("avc1.640028"));
        assert_eq!(format.acodec.as_deref(), Some("mp4a.40.2"));

        let encrypted = serde_json::json!({
            "signatureCipher": "url=https%3A%2F%2Fcdn.example%2Fvideo.mp4&s=encrypted-signature",
            "mimeType": "video/mp4; codecs=\"avc1.640028\""
        });
        assert!(parse_format(&encrypted).is_none());
    }

    #[test]
    fn accepts_signature_cipher_when_signature_is_already_decoded() {
        let value = serde_json::json!({
            "signatureCipher": "url=https%3A%2F%2Fcdn.example%2Fvideo.mp4%3Fsource%3Dtest&sp=sig&sig=a%2Fb",
            "mimeType": "video/mp4; codecs=\"avc1.640028,mp4a.40.2\"",
            "itag": 18
        });

        let format = parse_format(&value).unwrap();
        let parsed_url = Url::parse(&format.url).unwrap();

        assert_eq!(
            parsed_url
                .query_pairs()
                .find(|(key, _)| key == "sig")
                .unwrap()
                .1,
            "a/b"
        );
        assert_eq!(
            parsed_url
                .query_pairs()
                .find(|(key, _)| key == "source")
                .unwrap()
                .1,
            "test"
        );
    }
}
