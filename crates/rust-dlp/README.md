# rust-dlp

`rust-dlp` is the portable, embeddable Rust library for the `rust-dlp` media
downloader. It does not invoke external programs. HTTP/TLS support is provided
by Rust dependencies and the caller controls where downloaded bytes are written.

## Current implementation

- YouTube video pages: reads embedded player data and falls back to YouTube's
  iOS Producer player API when the page does not provide muxed formats. The
  matching client user agent is used for media requests. Encrypted signature
  (`s`) and `n` challenge decoding is not implemented, so some videos may still
  fail when that API does not provide direct URLs.
- Twitch channel, VOD, and clip URLs: clip playback uses Twitch's clip metadata
  and access token; channel/VOD playback resolves HLS playlists. Encrypted or
  byte-range HLS playlists and continuous live capture are not supported yet.
- Generic webpages: looks for Open Graph/Twitter media URLs, including HLS, and
  direct HTTP(S) links to common audio/video formats.
- Format selection supports `best`, `bestvideo`, `bestaudio`, format IDs/extensions,
  `+` merge expressions, and `/` alternatives. For example,
  `bestvideo+bestaudio/best` is accepted. The CLI can natively mux separate
  H.264 video and AAC audio tracks into MP4 without invoking external programs,
  preserving per-sample timing in fragmented MP4 inputs.
- `--merge-output-format mp4` selects compatible H.264/AAC tracks for native
  muxing. Other codecs and output containers are not transcoded; if a requested
  selector cannot be muxed, the CLI reports an error or uses its `/` fallback.
- The CLI displays a progress bar when the format size is known, and a
  byte-counting spinner when the size is unknown.

The common command-line form is accepted:

```text
rust-dlp-cli -f "bestvideo+bestaudio/best" --merge-output-format mp4 VIDEO_URL
```

This is an early port, not full yt-dlp parity. YouTube playlists/channels,
encrypted YouTube signature/`n` challenges, broad site coverage, encrypted
media, DASH, post-processing, and muxing codecs beyond H.264/AAC remain
unimplemented.

## Library usage

```rust,no_run
use rust_dlp::{Downloader, ExtractorRegistry};
use std::fs::File;

let registry = ExtractorRegistry::new();
let info = registry.extract("https://cdn.example/video.mp4")?;
let mut output = File::create("video.mp4")?;
Downloader::new()?.download_to(&info.formats[0], &mut output)?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

`ExtractorRegistry::register` puts custom extractors ahead of the generic
fallback. On mobile platforms, callers can provide an app-owned writer or file
handle; the library does not assume a process-wide download directory. The CLI
is a separate wrapper and is intended for platforms that support conventional
command-line applications.

## Development

Run the library and CLI checks from their respective directories:

```text
cargo test
cargo run -- --list-extractors
```
