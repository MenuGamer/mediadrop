mod generic;
pub(crate) mod hls;
mod twitch;
mod twitch_clip;
mod youtube;

use url::Url;

use crate::{Error, Format, MediaInfo, Result};

pub use generic::GenericExtractor;
pub use twitch::TwitchExtractor;
pub use twitch_clip::TwitchClipExtractor;
pub use youtube::YoutubeExtractor;

/// Extracts media metadata from a URL.
pub trait Extractor: Send + Sync {
    fn name(&self) -> &'static str;

    fn suitable(&self, url: &Url) -> bool;

    fn extract(&self, url: &Url) -> Result<MediaInfo>;
}

/// Ordered collection of extractors. Custom extractors take precedence over
/// the built-in direct-media fallback.
pub struct ExtractorRegistry {
    extractors: Vec<Box<dyn Extractor>>,
}

impl ExtractorRegistry {
    pub fn new() -> Self {
        Self {
            extractors: vec![
                Box::new(YoutubeExtractor),
                Box::new(TwitchClipExtractor),
                Box::new(TwitchExtractor),
                Box::new(DirectMediaExtractor),
                Box::new(GenericExtractor),
            ],
        }
    }

    pub fn register<E>(&mut self, extractor: E)
    where
        E: Extractor + 'static,
    {
        self.extractors.insert(0, Box::new(extractor));
    }

    pub fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.extractors.iter().map(|extractor| extractor.name())
    }

    pub fn extract(&self, input: &str) -> Result<MediaInfo> {
        let url = Url::parse(input)?;
        self.extractors
            .iter()
            .find(|extractor| extractor.suitable(&url))
            .map_or_else(
                || Err(Error::UnsupportedUrl(input.to_owned())),
                |extractor| extractor.extract(&url),
            )
    }
}

impl Default for ExtractorRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Fallback extractor for media files directly served over HTTP(S).
pub struct DirectMediaExtractor;

impl DirectMediaExtractor {
    const SUPPORTED_EXTENSIONS: &'static [&'static str] = &[
        "aac", "avi", "flac", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "oga", "ogg", "ogv",
        "opus", "ts", "wav", "webm", "wmv",
    ];

    fn extension(url: &Url) -> Option<&str> {
        let file_name = url.path_segments()?.next_back()?;
        let (_, extension) = file_name.rsplit_once('.')?;
        Some(extension)
    }
}

impl Extractor for DirectMediaExtractor {
    fn name(&self) -> &'static str {
        "direct"
    }

    fn suitable(&self, url: &Url) -> bool {
        matches!(url.scheme(), "http" | "https")
            && Self::extension(url).is_some_and(|extension| {
                Self::SUPPORTED_EXTENSIONS
                    .iter()
                    .any(|supported| extension.eq_ignore_ascii_case(supported))
            })
    }

    fn extract(&self, url: &Url) -> Result<MediaInfo> {
        if !self.suitable(url) {
            return Err(Error::UnsupportedUrl(url.as_str().to_owned()));
        }

        let file_name = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| Error::UnsupportedUrl(url.as_str().to_owned()))?;
        let extension = Self::extension(url)
            .ok_or_else(|| Error::UnsupportedUrl(url.as_str().to_owned()))?
            .to_ascii_lowercase();
        let id = file_name
            .rsplit_once('.')
            .map_or(file_name, |(stem, _)| stem)
            .to_owned();
        let audio_only = matches!(
            extension.as_str(),
            "aac" | "flac" | "m4a" | "mp3" | "oga" | "ogg" | "opus" | "wav"
        );

        Ok(MediaInfo {
            id: id.clone(),
            title: id,
            webpage_url: url.as_str().to_owned(),
            extractor_key: self.name().to_owned(),
            formats: vec![Format {
                url: url.as_str().to_owned(),
                format_id: format!("http-{extension}"),
                ext: extension,
                protocol: url.scheme().to_owned(),
                filesize: None,
                vcodec: (!audio_only).then(|| "unknown".to_owned()),
                acodec: Some("unknown".to_owned()),
                width: None,
                height: None,
                bitrate: None,
            }],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_direct_media_url_with_query_string() {
        let info = ExtractorRegistry::new()
            .extract("https://cdn.example/video.MP4?token=abc")
            .unwrap();

        assert_eq!(info.id, "video");
        assert_eq!(info.title, "video");
        assert_eq!(info.extractor_key, "direct");
        assert_eq!(info.formats.len(), 1);
        assert_eq!(info.formats[0].ext, "mp4");
        assert_eq!(info.formats[0].protocol, "https");
        assert_eq!(
            info.formats[0].url,
            "https://cdn.example/video.MP4?token=abc"
        );
    }

    #[test]
    fn generic_fallback_matches_http_webpages() {
        let url = Url::parse("https://example.com/watch?v=123").unwrap();
        assert!(GenericExtractor.suitable(&url));
    }

    #[test]
    fn rejects_non_http_media_schemes() {
        let error = ExtractorRegistry::new()
            .extract("file:///media/video.mp4")
            .unwrap_err();

        assert!(matches!(error, Error::UnsupportedUrl(_)));
    }

    #[test]
    fn provider_extractors_precede_generic_fallback() {
        let registry = ExtractorRegistry::new();
        let names = registry.names().collect::<Vec<_>>();

        assert_eq!(
            names,
            ["youtube", "twitch:clips", "twitch", "direct", "generic"]
        );
    }

    #[test]
    fn provider_urls_are_not_reported_as_unsupported() {
        let registry = ExtractorRegistry::new();

        assert!(matches!(
            registry.extract("https://www.youtube.com/"),
            Err(Error::ExtractionFailed(_))
        ));
        assert!(matches!(
            registry.extract("https://www.twitch.tv/"),
            Err(Error::ExtractionFailed(_))
        ));
    }
}
