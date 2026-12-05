use reqwest::blocking::Client;
use serde_json::{Value, json};
use url::Url;

use super::hls::parse_master_playlist;
use crate::http::build_client;
use crate::{Error, Extractor, MediaInfo, Result};

const CLIENT_ID: &str = "ue6666qo983tsx6so1t0vnawi233wa";
const STREAM_METADATA_HASH: &str =
    "ad022ca32220d5523d03a23cbcb5beaa1e0999889c1f8f78f9f2520dafb5cae6";

pub struct TwitchExtractor;

impl Extractor for TwitchExtractor {
    fn name(&self) -> &'static str {
        "twitch"
    }

    fn suitable(&self, url: &Url) -> bool {
        let host = url.host_str().unwrap_or_default();
        (host == "twitch.tv" || host.ends_with(".twitch.tv"))
            && host != "clips.twitch.tv"
            && !url
                .path_segments()
                .into_iter()
                .flatten()
                .any(|segment| segment == "clip")
    }

    fn extract(&self, url: &Url) -> Result<MediaInfo> {
        let (channel, video_id) = parse_twitch_path(url)?;
        let client = build_client()?;

        let (item_id, title) = if let Some(video_id) = video_id.as_ref() {
            (format!("v{video_id}"), format!("Twitch video {video_id}"))
        } else {
            let metadata = fetch_stream_metadata(&client, &channel)?;
            let user = metadata
                .as_array()
                .and_then(|items| items.first())
                .and_then(|item| item.pointer("/data/user"))
                .filter(|user| !user.is_null())
                .ok_or_else(|| {
                    Error::ExtractionFailed(format!("Twitch channel {channel} was not found"))
                })?;
            let stream = user
                .get("stream")
                .filter(|stream| !stream.is_null())
                .ok_or_else(|| {
                    Error::ExtractionFailed(format!(
                        "Twitch channel {channel} is not live; try a Twitch VOD URL"
                    ))
                })?;
            let id = stream
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(&channel)
                .to_owned();
            let display_name = user
                .get("displayName")
                .and_then(Value::as_str)
                .unwrap_or(&channel);
            let title = stream
                .get("title")
                .and_then(Value::as_str)
                .filter(|title| !title.is_empty())
                .unwrap_or(display_name)
                .to_owned();
            (id, title)
        };

        let token_item_id = video_id.as_deref().unwrap_or(&channel);
        let (token, signature) = fetch_access_token(&client, token_item_id, video_id.is_some())?;
        let manifest_url = twitch_manifest_url(&channel, video_id.as_deref(), &token, &signature)?;
        let response = client
            .get(manifest_url.clone())
            .send()?
            .error_for_status()?;
        let manifest_url = response.url().clone();
        let manifest = response.text()?;
        let formats = parse_master_playlist(&manifest_url, &manifest)?;
        if formats.is_empty() {
            return Err(Error::ExtractionFailed(format!(
                "Twitch returned no playable formats for {channel}"
            )));
        }

        Ok(MediaInfo {
            id: item_id,
            title,
            webpage_url: url.to_string(),
            extractor_key: self.name().to_owned(),
            formats,
        })
    }
}

fn parse_twitch_path(url: &Url) -> Result<(String, Option<String>)> {
    if url.host_str() == Some("player.twitch.tv") {
        let query = url.query_pairs().collect::<Vec<_>>();
        if let Some(video_id) = query.iter().find_map(|(key, value)| {
            (key == "video")
                .then(|| value.strip_prefix('v').unwrap_or(value.as_ref()))
                .filter(|id| id.bytes().all(|byte| byte.is_ascii_digit()))
        }) {
            return Ok((String::new(), Some(video_id.to_owned())));
        }
        if let Some(channel) = query
            .iter()
            .find_map(|(key, value)| (key == "channel").then(|| value.to_ascii_lowercase()))
            .filter(|channel| {
                channel
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            })
        {
            return Ok((channel, None));
        }
    }

    let segments: Vec<_> = url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.first() == Some(&"videos") {
        let id = segments
            .get(1)
            .filter(|id| id.bytes().all(|byte| byte.is_ascii_digit()));
        return id
            .map(|id| (String::new(), Some((*id).to_owned())))
            .ok_or_else(|| {
                Error::ExtractionFailed("Twitch VOD URL has no numeric video ID".to_owned())
            });
    }
    let channel = segments
        .first()
        .filter(|channel| {
            channel
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        .map(|channel| channel.to_ascii_lowercase())
        .ok_or_else(|| {
            Error::ExtractionFailed(
                "Twitch URL must include a channel name or /videos/<id>".to_owned(),
            )
        })?;
    Ok((channel, None))
}

fn fetch_stream_metadata(client: &Client, channel: &str) -> Result<Value> {
    let operation = json!([{
        "operationName": "StreamMetadata",
        "variables": {
            "channelLogin": channel,
            "includeIsDJ": true
        },
        "extensions": {
            "persistedQuery": {
                "version": 1,
                "sha256Hash": STREAM_METADATA_HASH
            }
        }
    }]);
    Ok(client
        .post("https://gql.twitch.tv/gql")
        .header("Client-ID", CLIENT_ID)
        .header("Content-Type", "text/plain;charset=UTF-8")
        .json(&operation)
        .send()?
        .error_for_status()?
        .json()?)
}

fn fetch_access_token(client: &Client, item_id: &str, is_vod: bool) -> Result<(String, String)> {
    let (method, parameter) = if is_vod {
        ("videoPlaybackAccessToken", "id")
    } else {
        ("streamPlaybackAccessToken", "channelName")
    };
    let query = format!(
        "{{ {method}({parameter}: \"{item_id}\", params: {{ platform: \"web\", playerBackend: \"mediaplayer\", playerType: \"site\" }}) {{ value signature }} }}"
    );
    let response: Value = client
        .post("https://gql.twitch.tv/gql")
        .header("Client-ID", CLIENT_ID)
        .header("Content-Type", "text/plain;charset=UTF-8")
        .json(&json!({ "query": query }))
        .send()?
        .error_for_status()?
        .json()?;
    let token = response
        .pointer(&format!("/data/{method}"))
        .ok_or_else(|| {
            Error::ExtractionFailed("Twitch did not return a playback token".to_owned())
        })?;
    let value = token
        .get("value")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::ExtractionFailed("Twitch playback token is missing".to_owned()))?;
    let signature = token
        .get("signature")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Error::ExtractionFailed("Twitch playback signature is missing".to_owned())
        })?;
    Ok((value.to_owned(), signature.to_owned()))
}

fn twitch_manifest_url(
    channel: &str,
    video_id: Option<&str>,
    token: &str,
    signature: &str,
) -> Result<Url> {
    let endpoint = match video_id {
        Some(id) => format!("https://usher.ttvnw.net/vod/{id}.m3u8"),
        None => format!("https://usher.ttvnw.net/api/channel/hls/{channel}.m3u8"),
    };
    let mut url = Url::parse(&endpoint)?;
    url.query_pairs_mut()
        .append_pair("allow_source", "true")
        .append_pair("allow_audio_only", "true")
        .append_pair("platform", "web")
        .append_pair("player", "twitchweb")
        .append_pair("supported_codecs", "av1,h265,h264")
        .append_pair("playlist_include_framerate", "true")
        .append_pair("p", "1234567")
        .append_pair("sig", signature)
        .append_pair("token", token);
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_twitch_channel_and_vod_urls() {
        let extractor = TwitchExtractor;
        let channel = Url::parse("https://www.twitch.tv/some_channel").unwrap();
        let vod = Url::parse("https://www.twitch.tv/videos/123456").unwrap();
        let player = Url::parse("https://player.twitch.tv/?channel=some_channel").unwrap();

        assert!(extractor.suitable(&channel));
        assert_eq!(
            parse_twitch_path(&channel).unwrap(),
            ("some_channel".to_owned(), None)
        );
        assert_eq!(
            parse_twitch_path(&vod).unwrap(),
            (String::new(), Some("123456".to_owned()))
        );
        assert_eq!(
            parse_twitch_path(&player).unwrap(),
            ("some_channel".to_owned(), None)
        );
    }

    #[test]
    fn gives_root_twitch_url_a_specific_error() {
        let url = Url::parse("https://www.twitch.tv/").unwrap();
        assert!(parse_twitch_path(&url).is_err());
    }

    #[test]
    fn builds_twitch_manifest_url_with_encoded_credentials() {
        let url = twitch_manifest_url("channel", None, "a+b", "sig/value").unwrap();

        assert_eq!(
            url.query_pairs().find(|(key, _)| key == "token").unwrap().1,
            "a+b"
        );
        assert_eq!(
            url.query_pairs().find(|(key, _)| key == "sig").unwrap().1,
            "sig/value"
        );
    }
}
