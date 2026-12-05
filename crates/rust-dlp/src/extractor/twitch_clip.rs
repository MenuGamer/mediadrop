use serde_json::{Value, json};
use url::Url;

use crate::http::build_client;
use crate::{Error, Extractor, Format, MediaInfo, Result};

const CLIENT_ID: &str = "ue6666qo983tsx6so1t0vnawi233wa";
const CLIP_RENDER_HASH: &str = "2db6a3b20eabf510bd3cf465ae2408834b59eb6b8af89ca73ab1486cacecfb63";

pub struct TwitchClipExtractor;

impl Extractor for TwitchClipExtractor {
    fn name(&self) -> &'static str {
        "twitch:clips"
    }

    fn suitable(&self, url: &Url) -> bool {
        clip_slug(url).is_some()
    }

    fn extract(&self, url: &Url) -> Result<MediaInfo> {
        let slug = clip_slug(url).ok_or_else(|| {
            Error::ExtractionFailed("Twitch clip URL has no clip slug".to_owned())
        })?;
        let client = build_client()?;
        let operation = json!([{
            "operationName": "ShareClipRenderStatus",
            "variables": { "slug": slug },
            "extensions": {
                "persistedQuery": {
                    "version": 1,
                    "sha256Hash": CLIP_RENDER_HASH
                }
            }
        }]);
        let response: Value = client
            .post("https://gql.twitch.tv/gql")
            .header("Client-ID", CLIENT_ID)
            .header("Content-Type", "text/plain;charset=UTF-8")
            .json(&operation)
            .send()?
            .error_for_status()?
            .json()?;
        let clip = response
            .as_array()
            .and_then(|items| items.first())
            .and_then(|item| item.pointer("/data/clip"))
            .filter(|clip| !clip.is_null())
            .ok_or_else(|| {
                Error::ExtractionFailed(format!(
                    "Twitch clip {slug} is unavailable or no longer exists"
                ))
            })?;
        parse_clip(url, &slug, clip)
    }
}

fn clip_slug(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    if host == "clips.twitch.tv" {
        if let Some(slug) = url
            .query_pairs()
            .find_map(|(key, value)| (key == "clip").then(|| value.into_owned()))
        {
            return Some(slug);
        }
        return url
            .path_segments()?
            .rfind(|segment| *segment != "embed" && !segment.is_empty())
            .map(str::to_owned);
    }
    if host == "twitch.tv" || host.ends_with(".twitch.tv") {
        let segments: Vec<_> = url
            .path_segments()?
            .filter(|segment| !segment.is_empty())
            .collect();
        return segments
            .windows(2)
            .find_map(|parts| (parts[0] == "clip").then(|| parts[1].to_owned()));
    }
    None
}

fn parse_clip(webpage_url: &Url, slug: &str, clip: &Value) -> Result<MediaInfo> {
    let access_token = clip.get("playbackAccessToken").ok_or_else(|| {
        Error::ExtractionFailed(format!(
            "Twitch did not provide a playback token for clip {slug}"
        ))
    })?;
    let token = access_token
        .get("value")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::ExtractionFailed("Twitch clip token is missing".to_owned()))?;
    let signature = access_token
        .get("signature")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::ExtractionFailed("Twitch clip signature is missing".to_owned()))?;

    let mut formats = Vec::new();
    if let Some(assets) = clip.get("assets").and_then(Value::as_array) {
        for (asset_index, asset) in assets.iter().enumerate() {
            if let Some(qualities) = asset.get("videoQualities").and_then(Value::as_array) {
                for quality in qualities {
                    let Some(source) = quality.get("sourceURL").and_then(Value::as_str) else {
                        continue;
                    };
                    let Ok(mut media_url) = Url::parse(source) else {
                        continue;
                    };
                    if !matches!(media_url.scheme(), "http" | "https") {
                        continue;
                    }
                    media_url
                        .query_pairs_mut()
                        .append_pair("sig", signature)
                        .append_pair("token", token);
                    let height = quality
                        .get("quality")
                        .and_then(Value::as_str)
                        .and_then(|value| value.parse::<u32>().ok());
                    let ext = media_url
                        .path_segments()
                        .and_then(|mut segments| segments.next_back())
                        .and_then(|name| name.rsplit_once('.').map(|(_, ext)| ext))
                        .unwrap_or("mp4")
                        .to_ascii_lowercase();
                    formats.push(Format {
                        url: media_url.to_string(),
                        format_id: quality
                            .get("quality")
                            .and_then(Value::as_str)
                            .map(|quality| {
                                if asset_index == 0 {
                                    quality.to_owned()
                                } else {
                                    format!("portrait-{quality}")
                                }
                            })
                            .unwrap_or_else(|| format!("clip-{asset_index}")),
                        ext,
                        protocol: "https".to_owned(),
                        filesize: None,
                        vcodec: Some("unknown".to_owned()),
                        acodec: Some("unknown".to_owned()),
                        width: None,
                        height,
                        bitrate: quality.get("bitrate").and_then(Value::as_u64),
                    });
                }
            }
        }
    }
    if formats.is_empty() {
        return Err(Error::ExtractionFailed(format!(
            "Twitch returned no downloadable formats for clip {slug}"
        )));
    }

    Ok(MediaInfo {
        id: clip
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or(slug)
            .to_owned(),
        title: clip
            .get("title")
            .and_then(Value::as_str)
            .filter(|title| !title.is_empty())
            .unwrap_or(slug)
            .to_owned(),
        webpage_url: webpage_url.to_string(),
        extractor_key: "twitch:clips".to_owned(),
        formats,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_twitch_clip_url_forms() {
        let channel_clip = Url::parse(
            "https://www.twitch.tv/nanzq/clip/AttractiveRacySangDxAbomb-PT0F0-wjngLJieSp",
        )
        .unwrap();
        let clips_domain = Url::parse("https://clips.twitch.tv/AttractiveRacySangDxAbomb").unwrap();
        let embed =
            Url::parse("https://clips.twitch.tv/embed?clip=AttractiveRacySangDxAbomb").unwrap();

        assert!(TwitchClipExtractor.suitable(&channel_clip));
        assert!(!crate::TwitchExtractor.suitable(&channel_clip));
        assert_eq!(
            clip_slug(&channel_clip).as_deref(),
            Some("AttractiveRacySangDxAbomb-PT0F0-wjngLJieSp")
        );
        assert_eq!(
            clip_slug(&clips_domain).as_deref(),
            Some("AttractiveRacySangDxAbomb")
        );
        assert_eq!(
            clip_slug(&embed).as_deref(),
            Some("AttractiveRacySangDxAbomb")
        );
    }

    #[test]
    fn parses_clip_formats_and_access_query() {
        let webpage_url = Url::parse(
            "https://www.twitch.tv/nanzq/clip/AttractiveRacySangDxAbomb-PT0F0-wjngLJieSp",
        )
        .unwrap();
        let clip = json!({
            "id": "clip-123",
            "title": "Sample",
            "playbackAccessToken": {
                "value": "token-value",
                "signature": "sig-value"
            },
            "assets": [{
                "videoQualities": [{
                    "sourceURL": "https://clips-media-assets2.twitch.tv/clip.mp4",
                    "quality": "720",
                    "frameRate": 30
                }]
            }]
        });

        let info = parse_clip(&webpage_url, "clip-slug", &clip).unwrap();

        assert_eq!(info.id, "clip-123");
        assert_eq!(info.title, "Sample");
        assert_eq!(info.formats[0].height, Some(720));
        assert!(info.formats[0].url.contains("token=token-value"));
        assert!(info.formats[0].url.contains("sig=sig-value"));
    }

    #[test]
    fn clip_url_is_not_classified_as_a_live_channel() {
        let url = Url::parse(
            "https://www.twitch.tv/nanzq/clip/AttractiveRacySangDxAbomb-PT0F0-wjngLJieSp",
        )
        .unwrap();

        assert!(!crate::TwitchExtractor.suitable(&url));
        assert!(TwitchClipExtractor.suitable(&url));
    }
}
