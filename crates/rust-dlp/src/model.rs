/// A downloadable media representation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Format {
    /// URL that serves the media bytes.
    pub url: String,
    /// Stable, extractor-defined identifier for this representation.
    pub format_id: String,
    /// File extension without a leading dot.
    pub ext: String,
    /// Transfer protocol, such as `http` or `https`.
    pub protocol: String,
    /// Exact size when it is known before downloading.
    pub filesize: Option<u64>,
    /// Video codec, or `None` when the format has no video stream.
    pub vcodec: Option<String>,
    /// Audio codec, or `None` when the format has no audio stream.
    pub acodec: Option<String>,
    /// Frame width, when known.
    pub width: Option<u32>,
    /// Frame height, when known.
    pub height: Option<u32>,
    /// Approximate total bitrate in bits per second.
    pub bitrate: Option<u64>,
}

/// Metadata and available representations for a media item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaInfo {
    pub id: String,
    pub title: String,
    pub webpage_url: String,
    pub extractor_key: String,
    pub formats: Vec<Format>,
}
