use std::io::{self, Read, Write};

use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::USER_AGENT;
use url::Url;

use crate::http::{YOUTUBE_ANDROID_USER_AGENT, YOUTUBE_IOS_PRODUCER_USER_AGENT, build_client};
use crate::{Error, Format, Result};

/// HTTP(S) client used to stream a selected media format to a caller-provided
/// writer. The library does not choose a filesystem path or spawn processes.
pub struct Downloader {
    client: Client,
}

impl Downloader {
    pub fn new() -> Result<Self> {
        let client = build_client()?;
        Ok(Self { client })
    }

    /// Streams a format into `writer`, returning the number of bytes written.
    pub fn download_to<W>(&self, format: &Format, writer: &mut W) -> Result<u64>
    where
        W: Write,
    {
        if format.protocol == "m3u8_native" {
            return self.download_hls(&format.url, writer, 0);
        }
        let mut response = self.get(&format.url)?;
        Ok(io::copy(&mut response, writer)?)
    }

    fn get(&self, url: &str) -> Result<Response> {
        let url = Url::parse(url)?;
        let user_agent = url.query_pairs().find_map(|(key, value)| {
            if key != "c" {
                return None;
            }
            match value.as_ref() {
                "ANDROID" => Some(YOUTUBE_ANDROID_USER_AGENT),
                "IOS_PRODUCER" => Some(YOUTUBE_IOS_PRODUCER_USER_AGENT),
                _ => None,
            }
        });
        let mut request = self.client.get(url);
        if let Some(user_agent) = user_agent {
            request = request.header(USER_AGENT, user_agent);
        }
        self.send(request)
    }

    fn send(&self, request: RequestBuilder) -> Result<Response> {
        let response = request
            .send()
            .map_err(|error| Error::Request(error.without_url()))?;
        if response.status().is_client_error() || response.status().is_server_error() {
            let status = response.status();
            let mut body = Vec::new();
            response.take(512).read_to_end(&mut body)?;
            let body = String::from_utf8_lossy(&body).trim().to_owned();
            return Err(Error::HttpStatus { status, body });
        }
        Ok(response)
    }

    fn download_hls<W>(&self, manifest_url: &str, writer: &mut W, depth: u8) -> Result<u64>
    where
        W: Write,
    {
        if depth >= 3 {
            return Err(Error::ExtractionFailed(
                "HLS master playlist nesting exceeds the supported depth".to_owned(),
            ));
        }

        let response = self.get(manifest_url)?;
        let final_url = response.url().clone();
        let manifest = response.text()?;
        if !manifest.trim_start().starts_with("#EXTM3U") {
            return Err(Error::ExtractionFailed(
                "HLS response is not an M3U playlist".to_owned(),
            ));
        }
        if manifest
            .lines()
            .any(|line| line.trim_start().starts_with("#EXT-X-STREAM-INF:"))
        {
            let formats = crate::extractor::hls::parse_master_playlist(&final_url, &manifest)?;
            let format = formats
                .into_iter()
                .max_by_key(|format| (format.height, format.bitrate))
                .ok_or(Error::NoFormats)?;
            return self.download_hls(&format.url, writer, depth + 1);
        }

        if manifest.lines().any(|line| {
            line.trim_start().starts_with("#EXT-X-BYTERANGE:")
                || (line.trim_start().starts_with("#EXT-X-KEY:") && !line.contains("METHOD=NONE"))
        }) {
            return Err(Error::ExtractionFailed(
                "encrypted or byte-range HLS playlists are not supported yet".to_owned(),
            ));
        }

        let mut bytes_written = 0;
        if let Some(map_url) = manifest.lines().find_map(|line| {
            let line = line.trim();
            line.strip_prefix("#EXT-X-MAP:")
                .and_then(|attributes| attribute_value(attributes, "URI"))
        }) {
            let map_url = final_url
                .join(&map_url)
                .map_err(|error| Error::ExtractionFailed(error.to_string()))?;
            let mut response = self.get(map_url.as_str())?;
            bytes_written += io::copy(&mut response, writer)?;
        }

        let mut segment_count = 0;
        for line in manifest.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let segment_url = final_url
                .join(line)
                .map_err(|error| Error::ExtractionFailed(error.to_string()))?;
            let mut response = self.get(segment_url.as_str())?;
            bytes_written += io::copy(&mut response, writer)?;
            segment_count += 1;
        }
        if segment_count == 0 {
            return Err(Error::ExtractionFailed(
                "HLS media playlist contains no downloadable segments".to_owned(),
            ));
        }
        Ok(bytes_written)
    }
}

fn attribute_value(input: &str, key: &str) -> Option<String> {
    input.split(',').find_map(|attribute| {
        let (name, value) = attribute.trim().split_once('=')?;
        (name == key).then(|| value.trim().trim_matches('"').to_owned())
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn streams_response_body_to_writer() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).unwrap();
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
                )
                .unwrap();
        });

        let format = Format {
            url: format!("http://{address}/media.mp4"),
            format_id: "http-mp4".to_owned(),
            ext: "mp4".to_owned(),
            protocol: "http".to_owned(),
            filesize: Some(5),
            vcodec: Some("avc1".to_owned()),
            acodec: Some("mp4a".to_owned()),
            width: None,
            height: None,
            bitrate: None,
        };
        let mut output = Vec::new();
        let written = Downloader::new()
            .unwrap()
            .download_to(&format, &mut output)
            .unwrap();

        server.join().unwrap();
        assert_eq!(written, 5);
        assert_eq!(output, b"hello");
    }

    #[test]
    fn uses_matching_youtube_user_agent_for_client_stream_urls() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let size = stream.read(&mut request).unwrap();
            let request = String::from_utf8_lossy(&request[..size]);
            assert!(request.contains(
                "user-agent: com.google.ios.youtubeproducer/0.147.945 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)"
            ));
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
                )
                .unwrap();
        });

        let format = Format {
            url: format!("http://{address}/media?c=IOS_PRODUCER"),
            format_id: "ios-producer".to_owned(),
            ext: "mp4".to_owned(),
            protocol: "https".to_owned(),
            filesize: Some(5),
            vcodec: Some("avc1".to_owned()),
            acodec: None,
            width: None,
            height: None,
            bitrate: None,
        };
        let mut output = Vec::new();
        let written = Downloader::new()
            .unwrap()
            .download_to(&format, &mut output)
            .unwrap();

        server.join().unwrap();
        assert_eq!(written, 5);
        assert_eq!(output, b"hello");
    }

    #[test]
    fn omits_signed_media_url_from_http_status_errors() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).unwrap();
            stream
                .write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 13\r\nConnection: close\r\n\r\ndenied detail",
                )
                .unwrap();
        });

        let format = Format {
            url: format!("http://{address}/media?signature=do-not-print"),
            format_id: "signed".to_owned(),
            ext: "mp4".to_owned(),
            protocol: "https".to_owned(),
            filesize: None,
            vcodec: Some("avc1".to_owned()),
            acodec: None,
            width: None,
            height: None,
            bitrate: None,
        };
        let error = Downloader::new()
            .unwrap()
            .download_to(&format, &mut Vec::new())
            .unwrap_err();

        server.join().unwrap();
        let message = error.to_string();
        assert!(message.contains("403 Forbidden"));
        assert!(message.contains("denied detail"));
        assert!(!message.contains("do-not-print"));
    }

    #[test]
    fn downloads_hls_media_segments_in_playlist_order() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 1024];
                let size = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..size]);
                let body: &[u8] = if request.contains("/playlist.m3u8") {
                    b"#EXTM3U\n#EXTINF:1,\nsegment.ts\n#EXT-X-ENDLIST\n"
                } else {
                    b"segment"
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });

        let format = Format {
            url: format!("http://{address}/playlist.m3u8"),
            format_id: "hls".to_owned(),
            ext: "ts".to_owned(),
            protocol: "m3u8_native".to_owned(),
            filesize: None,
            vcodec: Some("avc1".to_owned()),
            acodec: Some("mp4a".to_owned()),
            width: None,
            height: None,
            bitrate: None,
        };
        let mut output = Vec::new();
        let bytes = Downloader::new()
            .unwrap()
            .download_to(&format, &mut output)
            .unwrap();

        server.join().unwrap();
        assert_eq!(bytes, 7);
        assert_eq!(output, b"segment");
    }
}
