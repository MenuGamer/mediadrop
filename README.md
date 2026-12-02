# Media Downloader

A desktop media downloader built with Tauri, Rust, and a responsive Tailwind CSS interface. Downloads are handled locally by [yt-dlp](https://github.com/yt-dlp/yt-dlp).

## Requirements

- Rust and the platform prerequisites for [Tauri 2](https://v2.tauri.app/start/prerequisites/)
- Node.js and npm
- `yt-dlp` installed and available on `PATH`
- `ffmpeg` available on `PATH` for sources that need separate video and audio streams merged

On Windows, yt-dlp can be installed with `py -m pip install -U yt-dlp`; install FFmpeg separately if needed.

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

Downloads are saved to the operating system's Downloads folder under `Media Downloader` by default; use **Choose** to select another folder. After a download, **Open folder** and **Open file** actions are available. Native Android/iOS builds are intentionally deferred; the interface is responsive for narrow screens.

Only download media you have permission to save.
