use crate::{Error, Format, Result};

/// Result of evaluating a yt-dlp-style format selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatSelection {
    pub formats: Vec<Format>,
    /// True when a requested multi-stream choice was unavailable and a `/`
    /// alternative was selected instead.
    pub used_fallback: bool,
}

/// Selects formats using the common selector forms (`best`, `bestvideo`,
/// `bestaudio`, `+` merges, and `/` fallbacks).
///
/// When `can_merge` is false, merge alternatives are skipped so a subsequent
/// `/best` branch can be used rather than returning separate unmerged files.
pub fn select_formats(
    formats: &[Format],
    specification: &str,
    can_merge: bool,
) -> Result<FormatSelection> {
    if specification.trim().is_empty() {
        return Err(Error::UnsupportedFormatSelector(specification.to_owned()));
    }

    let alternatives: Vec<_> = specification.split('/').map(str::trim).collect();
    let mut skipped_merge = false;

    for alternative in &alternatives {
        let parts: Vec<_> = alternative.split('+').map(str::trim).collect();
        if parts.iter().any(|part| part.is_empty()) {
            return Err(Error::UnsupportedFormatSelector(specification.to_owned()));
        }

        let mut selected = Vec::with_capacity(parts.len());
        let mut branch_available = true;
        for part in parts {
            match select_one(formats, part)? {
                Some(format) => {
                    if !selected.iter().any(|selected: &Format| selected == &format) {
                        selected.push(format);
                    }
                }
                None => {
                    branch_available = false;
                    break;
                }
            }
        }

        if branch_available && !selected.is_empty() {
            if selected.len() > 1 && !can_merge {
                skipped_merge = true;
                continue;
            }
            return Ok(FormatSelection {
                formats: selected,
                used_fallback: skipped_merge,
            });
        }
    }

    if skipped_merge {
        Err(Error::NativeMergeUnsupported)
    } else {
        Err(Error::NoMatchingFormat)
    }
}

fn select_one(formats: &[Format], selector: &str) -> Result<Option<Format>> {
    let (kind, include_muxed) = match selector {
        "best" | "b" => ("best", true),
        "bestvideo" | "bv" => ("video", false),
        "bestvideo*" | "bv*" => ("video", true),
        "bestaudio" | "ba" => ("audio", false),
        "bestaudio*" | "ba*" => ("audio", true),
        _ => {
            let selected = formats
                .iter()
                .find(|format| format.format_id == selector || format.ext == selector)
                .cloned();
            return Ok(selected);
        }
    };

    let mut candidates: Vec<_> = formats
        .iter()
        .filter(|format| match kind {
            "video" => has_video(format) && (include_muxed || !has_audio(format)),
            "audio" => has_audio(format) && (include_muxed || !has_video(format)),
            _ => has_video(format) && has_audio(format),
        })
        .collect();

    if candidates.is_empty() && kind == "best" {
        let playable: Vec<_> = formats
            .iter()
            .filter(|format| has_video(format) || has_audio(format))
            .collect();
        let has_video_only = playable.iter().any(|format| has_video(format));
        let has_audio_only = playable.iter().any(|format| has_audio(format));
        if has_video_only ^ has_audio_only {
            candidates = playable;
        }
    }

    Ok(candidates
        .into_iter()
        .max_by_key(|format| {
            let height = format.height.unwrap_or_default();
            let bitrate = format.bitrate.unwrap_or_default();
            match kind {
                "video" => (
                    u64::from(height),
                    bitrate,
                    format.filesize.unwrap_or_default(),
                ),
                "audio" => (
                    bitrate,
                    u64::from(height),
                    format.filesize.unwrap_or_default(),
                ),
                _ => (
                    u64::from(height),
                    bitrate,
                    format.filesize.unwrap_or_default(),
                ),
            }
        })
        .cloned())
}

fn has_video(format: &Format) -> bool {
    format
        .vcodec
        .as_deref()
        .is_some_and(|codec| codec != "none")
}

fn has_audio(format: &Format) -> bool {
    format
        .acodec
        .as_deref()
        .is_some_and(|codec| codec != "none")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(
        id: &str,
        ext: &str,
        vcodec: Option<&str>,
        acodec: Option<&str>,
        height: u32,
    ) -> Format {
        Format {
            url: format!("https://cdn.example/{id}.{ext}"),
            format_id: id.to_owned(),
            ext: ext.to_owned(),
            protocol: "https".to_owned(),
            filesize: None,
            vcodec: vcodec.map(str::to_owned),
            acodec: acodec.map(str::to_owned),
            width: None,
            height: Some(height),
            bitrate: None,
        }
    }

    #[test]
    fn selects_muxed_best_as_fallback_when_merging_is_unavailable() {
        let formats = [
            format("video-only", "mp4", Some("avc1"), None, 1080),
            format("audio-only", "m4a", None, Some("mp4a"), 0),
            format("muxed", "mp4", Some("avc1"), Some("mp4a"), 720),
        ];

        let selection = select_formats(&formats, "bestvideo+bestaudio/best", false).unwrap();

        assert_eq!(selection.formats[0].format_id, "muxed");
        assert!(selection.used_fallback);
    }

    #[test]
    fn selects_best_separate_streams_when_merging_is_available() {
        let formats = [
            format("video-only", "mp4", Some("avc1"), None, 1080),
            format("audio-only", "m4a", None, Some("mp4a"), 0),
        ];

        let selection = select_formats(&formats, "bestvideo+bestaudio/best", true).unwrap();

        assert_eq!(
            selection
                .formats
                .iter()
                .map(|format| format.format_id.as_str())
                .collect::<Vec<_>>(),
            ["video-only", "audio-only"]
        );
        assert!(!selection.used_fallback);
    }

    #[test]
    fn reports_unavailable_merge_without_a_fallback() {
        let formats = [
            format("video-only", "mp4", Some("avc1"), None, 1080),
            format("audio-only", "m4a", None, Some("mp4a"), 0),
        ];

        assert!(matches!(
            select_formats(&formats, "bestvideo+bestaudio", false),
            Err(Error::NativeMergeUnsupported)
        ));
    }

    #[test]
    fn best_does_not_drop_audio_when_only_separate_streams_exist() {
        let formats = [
            format("video-only", "mp4", Some("avc1"), None, 1080),
            format("audio-only", "m4a", None, Some("mp4a"), 0),
        ];

        assert!(matches!(
            select_formats(&formats, "bestvideo+bestaudio/best", false),
            Err(Error::NativeMergeUnsupported)
        ));
    }
}
