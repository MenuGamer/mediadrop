use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use rust_dlp::{
    Downloader as RustDlpDownloader, Error as RustDlpError, ExtractorRegistry, Format, mux_mp4,
    select_formats,
};
use tauri::{AppHandle, Emitter};

use crate::{DownloadProgress, DownloadResult, Quality};

static TEMP_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

enum DownloadPlan {
    Single(Format),
    Merge { video: Format, audio: Format },
}

pub(super) fn download_blocking(
    app: AppHandle,
    quality: Quality,
    url: String,
    download_dir: PathBuf,
) -> Result<DownloadResult, String> {
    fs::create_dir_all(&download_dir)
        .map_err(|error| format!("Could not create the downloads folder: {error}"))?;

    let registry = ExtractorRegistry::new();
    let media = registry
        .extract(&url)
        .map_err(|error| format!("Could not find downloadable media: {error}"))?;
    let plan = select_download_plan(&media.formats, &quality)?;
    let output_stem = output_stem(&media.title, &media.id);
    let downloader = RustDlpDownloader::new()
        .map_err(|error| format!("Could not initialize the mobile downloader: {error}"))?;

    let file_path = match plan {
        DownloadPlan::Single(format) => {
            let (path, mut output) = reserve_output_file(&download_dir, &output_stem, &format.ext)?;
            let mut progress = Progress::new(app, format.filesize);
            let result = {
                let mut writer = ProgressWriter {
                    output: &mut output,
                    progress: &mut progress,
                };
                downloader.download_to(&format, &mut writer)
            };
            if let Err(error) = result {
                drop(output);
                remove_partial_file(&path);
                return Err(format!("Could not download the media: {error}"));
            }
            if let Err(error) = output.flush() {
                drop(output);
                remove_partial_file(&path);
                return Err(format!("Could not finish writing the download: {error}"));
            }
            progress.finish();
            path
        }
        DownloadPlan::Merge { video, audio } => {
            let temporary = TemporaryDirectory::create(&download_dir)?;
            let video_path = temporary.path.join("video.mp4");
            let audio_path = temporary.path.join("audio.m4a");
            let total_size = video
                .filesize
                .zip(audio.filesize)
                .and_then(|(video_size, audio_size)| video_size.checked_add(audio_size));
            let mut progress = Progress::new(app, total_size);

            download_to_path(&downloader, &video, &video_path, &mut progress)
                .map_err(|error| format!("Could not download the video stream: {error}"))?;
            download_to_path(&downloader, &audio, &audio_path, &mut progress)
                .map_err(|error| format!("Could not download the audio stream: {error}"))?;

            let (path, mut output) = reserve_output_file(&download_dir, &output_stem, "mp4")?;
            let mux_result = (|| {
                let mut video_file = File::open(&video_path).map_err(|error| {
                    format!("Could not read the temporary video stream: {error}")
                })?;
                let mut audio_file = File::open(&audio_path).map_err(|error| {
                    format!("Could not read the temporary audio stream: {error}")
                })?;
                mux_mp4(&mut video_file, &mut audio_file, &mut output)
                    .map_err(|error| format!("Could not merge the selected streams: {error}"))?;
                output
                    .flush()
                    .map_err(|error| format!("Could not finish writing the merged video: {error}"))
            })();

            if let Err(error) = mux_result {
                drop(output);
                remove_partial_file(&path);
                return Err(error);
            }
            progress.finish();
            path
        }
    };

    Ok(DownloadResult {
        folder_path: download_dir.display().to_string(),
        file_path: Some(file_path.display().to_string()),
    })
}

fn select_download_plan(formats: &[Format], quality: &Quality) -> Result<DownloadPlan, String> {
    let formats = formats
        .iter()
        .filter(|format| {
            !format
                .height
                .zip(quality.max_height())
                .is_some_and(|(height, limit)| height > limit)
        })
        .cloned()
        .collect::<Vec<_>>();

    match select_formats(&formats, "bestvideo+bestaudio", true) {
        Ok(selection) if selection.formats.len() == 2 => {
            let video = selection
                .formats
                .iter()
                .find(|format| is_video_only(format))
                .cloned();
            let audio = selection
                .formats
                .iter()
                .find(|format| is_audio_only(format))
                .cloned();
            if let (Some(video), Some(audio)) = (video, audio)
                && can_merge_mp4(&video, &audio)
            {
                return Ok(DownloadPlan::Merge { video, audio });
            }
        }
        Ok(_) | Err(RustDlpError::NoMatchingFormat) => {}
        Err(error) => return Err(format!("Could not select media formats: {error}")),
    }

    let selection = select_formats(&formats, "best", false)
        .map_err(|error| format!("No compatible format matches this quality: {error}"))?;
    selection
        .formats
        .into_iter()
        .find(|format| has_video(format) && has_audio(format))
        .map(DownloadPlan::Single)
        .ok_or_else(|| {
            "This source has no muxed audio/video format, and its separate streams cannot be merged by the mobile build (supported merge: H.264 video plus AAC audio in MP4/M4A).".to_owned()
        })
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

fn is_video_only(format: &Format) -> bool {
    has_video(format) && !has_audio(format)
}

fn is_audio_only(format: &Format) -> bool {
    has_audio(format) && !has_video(format)
}

fn can_merge_mp4(video: &Format, audio: &Format) -> bool {
    video.ext.eq_ignore_ascii_case("mp4")
        && video
            .vcodec
            .as_deref()
            .is_some_and(|codec| codec.starts_with("avc"))
        && (audio.ext.eq_ignore_ascii_case("m4a") || audio.ext.eq_ignore_ascii_case("mp4"))
        && audio
            .acodec
            .as_deref()
            .is_some_and(|codec| codec.starts_with("mp4a") || codec.starts_with("aac"))
}

fn output_stem(title: &str, id: &str) -> String {
    format!(
        "{} [{}]",
        sanitize_component(title, "media", 100),
        sanitize_component(id, "download", 64)
    )
}

fn sanitize_component(value: &str, fallback: &str, max_chars: usize) -> String {
    const RESERVED_NAMES: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let component = value
        .chars()
        .filter(|character| {
            !character.is_control()
                && !matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
        })
        .take(max_chars)
        .collect::<String>();
    let component = component
        .trim()
        .trim_matches(|character| character == '.' || character == ' ');
    if component.is_empty() {
        return fallback.to_owned();
    }

    let reserved_base = component
        .split('.')
        .next()
        .unwrap_or(component)
        .to_ascii_uppercase();
    if RESERVED_NAMES.contains(&reserved_base.as_str()) {
        format!("_{component}")
    } else {
        component.to_owned()
    }
}

fn safe_extension(extension: &str) -> String {
    let extension = extension
        .chars()
        .take(10)
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>();
    if extension.is_empty() {
        "mp4".to_owned()
    } else {
        extension.to_ascii_lowercase()
    }
}

fn reserve_output_file(
    directory: &Path,
    stem: &str,
    extension: &str,
) -> Result<(PathBuf, File), String> {
    let extension = safe_extension(extension);
    for suffix in 1..=1000 {
        let filename = if suffix == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} ({suffix}).{extension}")
        };
        let path = directory.join(filename);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(format!("Could not create the output file: {error}")),
        }
    }
    Err("Could not find an unused output filename.".to_owned())
}

fn download_to_path(
    downloader: &RustDlpDownloader,
    format: &Format,
    path: &Path,
    progress: &mut Progress,
) -> Result<(), String> {
    let mut output = File::create(path)
        .map_err(|error| format!("Could not create a temporary file: {error}"))?;
    {
        let mut writer = ProgressWriter {
            output: &mut output,
            progress,
        };
        downloader
            .download_to(format, &mut writer)
            .map_err(|error| error.to_string())?;
    }
    output
        .flush()
        .map_err(|error| format!("Could not finish writing a temporary stream: {error}"))
}

fn remove_partial_file(path: &Path) {
    if let Err(error) = fs::remove_file(path) {
        if error.kind() != io::ErrorKind::NotFound {
            eprintln!(
                "Could not remove incomplete download {}: {error}",
                path.display()
            );
        }
    }
}

struct TemporaryDirectory {
    path: PathBuf,
}

impl TemporaryDirectory {
    fn create(parent: &Path) -> Result<Self, String> {
        for _ in 0..100 {
            let sequence = TEMP_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".rust-dlp-{}-{sequence}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return Err(format!(
                        "Could not create temporary download files: {error}"
                    ));
                }
            }
        }
        Err("Could not allocate a temporary download directory.".to_owned())
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.path) {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!(
                    "Could not remove temporary download directory {}: {error}",
                    self.path.display()
                );
            }
        }
    }
}

struct Progress {
    app: AppHandle,
    total_size: Option<u64>,
    downloaded: u64,
    last_percent: Option<u8>,
}

impl Progress {
    fn new(app: AppHandle, total_size: Option<u64>) -> Self {
        Self {
            app,
            total_size: total_size.filter(|size| *size > 0),
            downloaded: 0,
            last_percent: None,
        }
    }

    fn add_bytes(&mut self, bytes: u64) {
        self.downloaded = self.downloaded.saturating_add(bytes);
        let Some(total_size) = self.total_size else {
            return;
        };
        let percent = ((self.downloaded as f64 / total_size as f64) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8;
        if self.last_percent != Some(percent) {
            self.last_percent = Some(percent);
            self.emit(Some(f64::from(percent)));
        }
    }

    fn finish(&self) {
        self.emit(Some(100.0));
    }

    fn emit(&self, percent: Option<f64>) {
        if let Err(error) = self
            .app
            .emit("download-progress", DownloadProgress { percent, eta: None })
        {
            eprintln!("Could not report download progress: {error}");
        }
    }
}

struct ProgressWriter<'a, W> {
    output: &'a mut W,
    progress: &'a mut Progress,
}

impl<W: Write> Write for ProgressWriter<'_, W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let written = self.output.write(buffer)?;
        self.progress.add_bytes(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(
        id: &str,
        ext: &str,
        vcodec: Option<&str>,
        acodec: Option<&str>,
        height: Option<u32>,
    ) -> Format {
        Format {
            url: format!("https://cdn.example/{id}.{ext}"),
            format_id: id.to_owned(),
            ext: ext.to_owned(),
            protocol: "https".to_owned(),
            filesize: Some(100),
            vcodec: vcodec.map(str::to_owned),
            acodec: acodec.map(str::to_owned),
            width: None,
            height,
            bitrate: Some(100),
        }
    }

    #[test]
    fn selects_separate_h264_and_aac_streams_under_quality_limit() {
        let formats = [
            format("video-1080", "mp4", Some("avc1"), None, Some(1080)),
            format("video-1440", "mp4", Some("avc1"), None, Some(1440)),
            format("audio", "m4a", None, Some("mp4a.40.2"), None),
        ];

        let plan = select_download_plan(&formats, &Quality::P1080).unwrap();

        assert!(matches!(
            plan,
            DownloadPlan::Merge { video, audio }
                if video.format_id == "video-1080" && audio.format_id == "audio"
        ));
    }

    #[test]
    fn falls_back_to_a_muxed_format_when_separate_streams_cannot_be_merged() {
        let formats = [
            format("video", "webm", Some("vp9"), None, Some(1080)),
            format("audio", "webm", None, Some("opus"), None),
            format("muxed", "mp4", Some("avc1"), Some("mp4a.40.2"), Some(720)),
        ];

        let plan = select_download_plan(&formats, &Quality::Best).unwrap();

        assert!(matches!(plan, DownloadPlan::Single(format) if format.format_id == "muxed"));
    }

    #[test]
    fn rejects_sources_without_a_supported_muxed_or_mergeable_format() {
        let formats = [
            format("video", "webm", Some("vp9"), None, Some(1080)),
            format("audio", "webm", None, Some("opus"), None),
        ];

        assert!(select_download_plan(&formats, &Quality::Best).is_err());
    }

    #[test]
    fn sanitizes_output_names_and_windows_reserved_names() {
        assert_eq!(sanitize_component("../CON:", "fallback", 100), "_CON");
        assert_eq!(sanitize_component("... ", "fallback", 100), "fallback");
    }
}
