# Media Downloader

A media downloader built with Tauri, Rust, and a responsive Tailwind CSS interface. Desktop downloads are handled locally by [yt-dlp](https://github.com/yt-dlp/yt-dlp). Android and iOS builds use the vendored [`rust-dlp`](crates/rust-dlp) library and do not launch external executables.

## Requirements

- Rust and the platform prerequisites for [Tauri 2](https://v2.tauri.app/start/prerequisites/)
- Node.js and npm
- Desktop: `yt-dlp` installed and available on `PATH`
- Desktop: `ffmpeg` available on `PATH` for sources that need separate video and audio streams merged

On Windows, yt-dlp can be installed with `py -m pip install -U yt-dlp`; install FFmpeg separately if needed.

## Mobile support

The mobile backend currently uses `rust-dlp`, which supports YouTube, Twitch, and generic pages that expose direct media links. It is an early implementation, not full yt-dlp parity: some YouTube streams with encrypted signatures, unsupported codecs/containers, and other websites will fail. Separate streams can only be merged when they are H.264 video and AAC audio in MP4/M4A formats.

Android downloads are published to the shared `Download/Media Downloader` folder, where they are visible in Files and media apps. Android 10 and newer use MediaStore and do not need broad storage permission; older versions request the legacy write permission. iOS downloads remain in app-private storage. Folder selection and opening the saved file/folder are not available in the current mobile UI. Additions to `rust-dlp` are vendored under `crates/rust-dlp`; keep that crate's license/ownership explicit before distributing builds.

## Run in development

```sh
npm install
npm run tauri dev
```

On Windows, use an MSVC Rust toolchain. If GNU is your default, select the installed MSVC toolchain in PowerShell before running Tauri:

```powershell
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-msvc"
npm run tauri dev
```

## Build

```sh
npm run tauri build
```

Desktop downloads are saved to the operating system's Downloads folder under `Media Downloader` by default; use **Choose** to select another folder. After a download, **Open folder** and **Open file** actions are available.

Only download media you have permission to save.
