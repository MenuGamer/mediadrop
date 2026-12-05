use scraper::{Html, Selector};
use url::Url;

use super::hls::parse_master_playlist;
use crate::http::build_client;
use crate::{DirectMediaExtractor, Error, Extractor, MediaInfo, Result};

pub struct GenericExtractor;

impl Extractor for GenericExtractor {
    fn name(&self) -> &'static str {
        "generic"
    }

    fn suitable(&self, url: &Url) -> bool {
        matches!(url.scheme(), "http" | "https")
    }

    fn extract(&self, url: &Url) -> Result<MediaInfo> {
        let client = build_client()?;
        let response = client.get(url.clone()).send()?.error_for_status()?;
        let page_url = response.url().clone();
        let webpage = response.text()?;
        let media_url = find_media_url(&page_url, &webpage).ok_or_else(|| {
            Error::ExtractionFailed(format!(
                "generic extractor found no direct media URL in {}",
                page_url
            ))
        })?;

        let formats = if media_url.path().to_ascii_lowercase().ends_with(".m3u8") {
            let response = client.get(media_url.clone()).send()?.error_for_status()?;
            let manifest_url = response.url().clone();
            let manifest = response.text()?;
            parse_master_playlist(&manifest_url, &manifest)?
        } else {
            DirectMediaExtractor.extract(&media_url)?.formats
        };
        let id = media_url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .and_then(|name| name.rsplit_once('.').map(|(stem, _)| stem).or(Some(name)))
            .filter(|name| !name.is_empty())
            .unwrap_or("media")
            .to_owned();
        let title = meta_content(&webpage, "og:title").unwrap_or_else(|| id.clone());
        Ok(MediaInfo {
            id,
            title,
            webpage_url: page_url.to_string(),
            extractor_key: self.name().to_owned(),
            formats,
        })
    }
}

pub(super) fn meta_content(page: &str, key: &str) -> Option<String> {
    let document = Html::parse_document(page);
    let selector = Selector::parse("meta[property], meta[name]").ok()?;
    document.select(&selector).find_map(|element| {
        let name = element
            .value()
            .attr("property")
            .or_else(|| element.value().attr("name"))?;
        name.eq_ignore_ascii_case(key)
            .then(|| element.value().attr("content").map(str::to_owned))
            .flatten()
    })
}

fn find_media_url(page_url: &Url, page: &str) -> Option<Url> {
    let mut candidates: Vec<_> = [
        "twitter:player:stream",
        "og:video:secure_url",
        "og:video:url",
        "og:video",
        "og:audio",
    ]
    .iter()
    .filter_map(|key| meta_content(page, key))
    .collect();

    let document = Html::parse_document(page);
    if let Ok(selector) = Selector::parse("video[src], video source[src], source[src]") {
        candidates.extend(
            document
                .select(&selector)
                .filter_map(|element| element.value().attr("src").map(str::to_owned)),
        );
    }

    candidates.into_iter().find_map(|candidate| {
        let media_url = page_url.join(&candidate).ok()?;
        (matches!(media_url.scheme(), "http" | "https")
            && (media_url.path().to_ascii_lowercase().ends_with(".m3u8")
                || DirectMediaExtractor.suitable(&media_url)))
        .then_some(media_url)
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn generic_fallback_extracts_open_graph_direct_media() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).unwrap();
            let body = br#"<html><meta property="og:title" content="Example video"><meta property="og:video" content="/assets/video.mp4"></html>"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(body).unwrap();
        });

        let url = Url::parse(&format!("http://{address}/watch")).unwrap();
        let info = crate::ExtractorRegistry::new()
            .extract(url.as_str())
            .unwrap();

        server.join().unwrap();
        assert_eq!(info.title, "Example video");
        assert_eq!(info.extractor_key, "generic");
        assert_eq!(
            info.formats[0].url,
            format!("http://{address}/assets/video.mp4")
        );
    }

    #[test]
    fn meta_lookup_is_case_insensitive() {
        let page = r#"<meta property="OG:TITLE" content="A title">"#;
        assert_eq!(meta_content(page, "og:title").as_deref(), Some("A title"));
    }

    #[test]
    fn generic_fallback_finds_html_video_sources() {
        let page_url = Url::parse("https://example.com/watch/").unwrap();
        let page = r#"<video><source src="../media/clip.mp4"></video>"#;

        assert_eq!(
            find_media_url(&page_url, page).unwrap().as_str(),
            "https://example.com/media/clip.mp4"
        );
    }
}
