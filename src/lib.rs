use serde::{Deserialize, Serialize};
use std::sync::Mutex;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    process::{Command, Stdio},
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::Emitter;
use tauri::{AppHandle, Manager, State};
use url::Url;

#[cfg(target_os = "android")]
mod android_downloads;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile_backend;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadRequest {
    url: String,
    quality: Quality,
    output_dir: Option<std::path::PathBuf>,
}

#[derive(Deserialize)]
enum Quality {
    #[serde(rename = "best")]
    Best,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
    #[serde(rename = "480p")]
    P480,
}

impl Quality {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn format_selector(&self) -> &'static str {
        match self {
            Self::Best => "bestvideo*+bestaudio/best",
            Self::P1080 => "bestvideo*[height<=1080]+bestaudio/best[height<=1080]",
            Self::P720 => "bestvideo*[height<=720]+bestaudio/best[height<=720]",
            Self::P480 => "bestvideo*[height<=480]+bestaudio/best[height<=480]",
        }
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    fn max_height(&self) -> Option<u32> {
        match self {
            Self::Best => None,
            Self::P1080 => Some(1080),
            Self::P720 => Some(720),
            Self::P480 => Some(480),
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DownloadProgress {
    percent: Option<f64>,
    eta: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DownloadResult {
    folder_path: String,
    file_path: Option<String>,
}

#[derive(Default)]
struct LastDownload(Mutex<Option<DownloadResult>>);

#[tauri::command]
async fn download_media(
    app: AppHandle,
    last_download: State<'_, LastDownload>,
    request: DownloadRequest,
) -> Result<DownloadResult, String> {
    let url = Url::parse(&request.url).map_err(|_| "Enter a valid media URL.".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("Only HTTP and HTTPS media URLs are supported.".to_string());
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    let download_dir = {
        let _requested_output_dir = request.output_dir;
        app.path()
            .app_data_dir()
            .map_err(|error| format!("Could not find the app storage folder: {error}"))?
            .join("Media Downloader")
    };
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let download_dir = match request.output_dir {
        Some(path) => path,
        None => app
            .path()
            .download_dir()
            .map_err(|error| format!("Could not find the downloads folder: {error}"))?
            .join("Media Downloader"),
    };
    let progress_app = app.clone();

    let result = tauri::async_runtime::spawn_blocking(move || {
        download_blocking(progress_app, request.quality, url.to_string(), download_dir)
    })
    .await
    .map_err(|error| format!("Download task failed: {error}"))??;

    #[cfg(target_os = "android")]
    let result = {
        let source_path = result
            .file_path
            .clone()
            .ok_or_else(|| "The downloaded file path is unavailable.".to_string())?;
        let (folder_path, file_path) =
            android_downloads::save_to_downloads(&app, source_path).await?;
        DownloadResult {
            folder_path,
            file_path: Some(file_path),
        }
    };

    *last_download
        .0
        .lock()
        .map_err(|error| format!("Could not update the completed download: {error}"))? =
        Some(result.clone());

    Ok(result)
}

#[tauri::command]
fn is_mobile() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

#[tauri::command]
fn is_android() -> bool {
    cfg!(target_os = "android")
}

#[tauri::command]
fn open_download_folder(last_download: State<'_, LastDownload>) -> Result<(), String> {
    let folder_path = last_download
        .0
        .lock()
        .map_err(|error| format!("Could not read the completed download: {error}"))?
        .as_ref()
        .map(|download| download.folder_path.clone())
        .ok_or_else(|| "There is no completed download to open.".to_string())?;

    tauri_plugin_opener::open_path(folder_path, None::<&str>)
        .map_err(|error| format!("Could not open the download folder: {error}"))
}

#[tauri::command]
fn open_downloaded_file(last_download: State<'_, LastDownload>) -> Result<(), String> {
    let file_path = last_download
        .0
        .lock()
        .map_err(|error| format!("Could not read the completed download: {error}"))?
        .as_ref()
        .and_then(|download| download.file_path.clone())
        .ok_or_else(|| "There is no downloaded file to open.".to_string())?;

    tauri_plugin_opener::open_path(file_path, None::<&str>)
        .map_err(|error| format!("Could not open the downloaded file: {error}"))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn download_blocking(
    app: AppHandle,
    quality: Quality,
    url: String,
    download_dir: std::path::PathBuf,
) -> Result<DownloadResult, String> {
    std::fs::create_dir_all(&download_dir)
        .map_err(|error| format!("Could not create the downloads folder: {error}"))?;
    let output_template = download_dir.join("%(title).200B [%(id)s].%(ext)s");

    let mut command = Command::new("yt-dlp");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }

    let mut child = command
        .args([
            "--no-playlist",
            "--newline",
            "--no-colors",
            "--encoding",
            "utf-8",
            "--progress-template",
            "download:DL_PROGRESS:%(progress._percent_str)s|%(progress._eta_str)s",
            "--format",
            quality.format_selector(),
            "--print",
            "after_move:filepath",
        ])
        .arg("--output")
        .arg(output_template)
        .arg(url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "yt-dlp was not found. Install yt-dlp and make sure it is available on PATH."
                    .to_string()
            } else {
                format!("Could not start yt-dlp: {error}")
            }
        })?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Could not read the downloaded file path.".to_string())?;
    let output_reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        BufReader::new(stdout)
            .read_to_end(&mut output)
            .map(|_| output)
    });

    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Could not read yt-dlp output.".to_string())?;
    let mut recent_output = VecDeque::with_capacity(20);

    for line in BufReader::new(stderr).lines() {
        let line = line.map_err(|error| format!("Could not read yt-dlp output: {error}"))?;
        if let Some(progress) = parse_progress(&line) {
            if let Err(error) = app.emit("download-progress", progress) {
                eprintln!("Could not report download progress: {error}");
            }
        } else {
            if recent_output.len() == 20 {
                recent_output.pop_front();
            }
            recent_output.push_back(line);
        }
    }

    let status = child
        .wait()
        .map_err(|error| format!("Could not wait for yt-dlp: {error}"))?;
    let printed_paths = match output_reader.join() {
        Ok(Ok(output)) => Some(output),
        Ok(Err(error)) => {
            eprintln!("Could not read the downloaded file path: {error}");
            None
        }
        Err(_) => {
            eprintln!("The downloaded file path reader stopped unexpectedly.");
            None
        }
    };

    if !status.success() {
        let details = recent_output
            .into_iter()
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(if details.is_empty() {
            format!("yt-dlp exited with status {status}.")
        } else {
            details
        });
    }

    Ok(DownloadResult {
        folder_path: download_dir.display().to_string(),
        file_path: printed_paths.and_then(parse_printed_path),
    })
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn download_blocking(
    app: AppHandle,
    quality: Quality,
    url: String,
    download_dir: std::path::PathBuf,
) -> Result<DownloadResult, String> {
    mobile_backend::download_blocking(app, quality, url, download_dir)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn parse_printed_path(output: Vec<u8>) -> Option<String> {
    String::from_utf8(output)
        .ok()?
        .lines()
        .rev()
        .find_map(|path| {
            if path.trim().is_empty() {
                None
            } else {
                Some(path.to_string())
            }
        })
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn parse_progress(line: &str) -> Option<DownloadProgress> {
    let values = line.strip_prefix("DL_PROGRESS:")?;
    let (percent, eta) = values.split_once('|')?;
    let percent = percent
        .trim()
        .trim_end_matches('%')
        .trim()
        .parse::<f64>()
        .ok();
    let eta = eta.trim();
    Some(DownloadProgress {
        percent,
        eta: (!eta.is_empty() && eta != "NA").then(|| eta.to_string()),
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default().manage(LastDownload::default());
    #[cfg(target_os = "android")]
    let builder = builder.plugin(android_downloads::init());

    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            download_media,
            is_android,
            is_mobile,
            open_download_folder,
            open_downloaded_file
        ])
        .run(tauri::generate_context!())
        .expect("error while running Media Downloader");
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod tests {
    use super::{parse_printed_path, parse_progress};

    #[test]
    fn parses_downloaded_file_path_from_utf8_output() {
        let path = parse_printed_path("C:\\Videos\\media.mp4\n".as_bytes().to_vec());

        assert_eq!(path.as_deref(), Some("C:\\Videos\\media.mp4"));
    }

    #[test]
    fn ignores_non_utf8_file_path_output() {
        assert_eq!(parse_printed_path(vec![0xff, 0xfe]), None);
    }

    #[test]
    fn parses_download_progress_and_eta() {
        let progress = parse_progress("DL_PROGRESS: 47.2%|00:12").unwrap();

        assert_eq!(progress.percent, Some(47.2));
        assert_eq!(progress.eta.as_deref(), Some("00:12"));
    }

    #[test]
    fn parses_progress_without_an_eta() {
        let progress = parse_progress("DL_PROGRESS:100.0%|NA").unwrap();

        assert_eq!(progress.percent, Some(100.0));
        assert_eq!(progress.eta, None);
    }

    #[test]
    fn ignores_non_progress_output() {
        assert!(parse_progress("[download] Destination: video.mp4").is_none());
    }
}
