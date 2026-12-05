use std::io;
use std::path::PathBuf;

/// Errors returned by extraction and download operations.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("no extractor supports URL: {0}")]
    UnsupportedUrl(String),
    #[error("no URL was provided")]
    MissingUrl,
    #[error("the extracted media has no downloadable formats")]
    NoFormats,
    #[error("no available format matches the requested selector")]
    NoMatchingFormat,
    #[error("format selector is not supported: {0}")]
    UnsupportedFormatSelector(String),
    #[error("the selected separate audio/video streams cannot be merged by this build")]
    NativeMergeUnsupported,
    #[error("MP4 muxing does not support this stream: {0}")]
    Mp4MuxUnsupported(String),
    #[error("MP4 muxing failed: {0}")]
    Mp4Mux(#[from] mp4::Error),
    #[error(
        "cannot convert selected format {actual} to requested output format {requested} without a native remuxer"
    )]
    NativeRemuxUnsupported { actual: String, requested: String },
    #[error("media extraction failed: {0}")]
    ExtractionFailed(String),
    #[error("request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("request failed: HTTP status {status}: {body}")]
    HttpStatus {
        status: reqwest::StatusCode,
        body: String,
    },
    #[error("I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error(
        "download failed ({download_error}) and partial file cleanup failed for {path}: {cleanup_error}"
    )]
    PartialFileCleanup {
        path: PathBuf,
        download_error: Box<Error>,
        cleanup_error: io::Error,
    },
}

pub type Result<T> = std::result::Result<T, Error>;
