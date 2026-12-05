//! Portable Rust library for extracting and downloading media.
//!
//! The initial implementation supports direct HTTP(S) media URLs. Site-specific
//! extractors can be registered ahead of the generic direct-media extractor.

mod downloader;
mod error;
mod extractor;
mod format_selector;
mod http;
mod model;
mod muxer;

pub use downloader::Downloader;
pub use error::{Error, Result};
pub use extractor::{
    DirectMediaExtractor, Extractor, ExtractorRegistry, GenericExtractor, TwitchClipExtractor,
    TwitchExtractor, YoutubeExtractor,
};
pub use format_selector::{FormatSelection, select_formats};
pub use model::{Format, MediaInfo};
pub use muxer::mux_mp4;
