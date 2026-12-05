import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import "./styles.css";

type Quality = "best" | "1080p" | "720p" | "480p";

type DownloadProgress = {
  percent: number | null;
  eta: string | null;
};

type DownloadResult = {
  folderPath: string;
  filePath: string | null;
};

const icon = `<svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M12 3v11m0 0 4-4m-4 4-4-4M5 17v3h14v-3" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
const arrowIcon = `<svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M5 12h14m-6-6 6 6-6 6" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
const folderOpenIcon = `<svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M3.5 8A2.5 2.5 0 0 1 6 5.5h4l2 2h6A2.5 2.5 0 0 1 20.5 10v1M3.5 8v9A2.5 2.5 0 0 0 6 19.5h10a2.5 2.5 0 0 0 2.4-1.8l1.5-5a1.3 1.3 0 0 0-1.25-1.7H7.4A2.5 2.5 0 0 0 5 12.8L3.5 17" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
const fileOpenIcon = `<svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M13 3.5H6A2.5 2.5 0 0 0 3.5 6v12A2.5 2.5 0 0 0 6 20.5h7M13 3.5V9h5.5M13 3.5l5.5 5.5M14.5 15.5h6m-2.5-2.5 2.5 2.5-2.5 2.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>`;

document.querySelector<HTMLDivElement>("#app")!.innerHTML = `
  <main class="min-h-screen px-5 py-7 sm:px-8 sm:py-10">
    <div class="mx-auto max-w-6xl">
      <header class="flex items-center justify-between">
        <a class="brand flex items-center gap-3" href="#" aria-label="Media Downloader home">
          <span class="brand-mark">${icon}</span>
          <span class="text-sm font-semibold tracking-wide text-white">media<span class="text-lime">drop</span></span>
        </a>
        <span id="platform-pill" class="desktop-pill"><span class="status-dot"></span> <span id="platform-name">DESKTOP APP</span></span>
      </header>

      <section class="hero-grid mt-12 grid items-center gap-10 lg:mt-16 lg:grid-cols-[1.05fr_0.95fr] lg:gap-16">
        <div class="hero-copy">
          <p class="eyebrow"><span class="eyebrow-line"></span> YOUR MEDIA, YOUR WAY</p>
          <h1 class="mt-5 max-w-xl text-5xl font-medium leading-[1.04] tracking-[-0.055em] text-white sm:text-6xl lg:text-7xl">
            Save what<br />moves <span class="serif-accent">you.</span>
          </h1>
          <p class="mt-6 max-w-md text-base leading-7 text-muted sm:text-lg">
            A calm, simple place to bring your favorite videos offline. Paste a link, choose your quality, and you’re set.
          </p>
          <div class="feature-row mt-8 flex flex-wrap gap-x-6 gap-y-3">
            <span><i class="feature-check">✓</i> Quality options</span>
            <span><i class="feature-check">✓</i> Saved to your device</span>
          </div>
        </div>

        <div class="download-card">
          <div class="card-top flex items-center justify-between">
            <div>
              <p class="text-sm font-medium text-white">New download</p>
              <p class="mt-1 text-xs text-muted">Add a media link to get started</p>
            </div>
            <span class="card-icon">${icon}</span>
          </div>

          <form id="download-form" class="mt-8">
            <label class="field-label" for="media-url">MEDIA URL</label>
            <div class="url-field mt-2">
              <svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M10 13.5a4.95 4.95 0 0 0 7.07 0l2-2a5 5 0 0 0-7.07-7.07l-1.15 1.15m3.15 5a4.95 4.95 0 0 0-7.07 0l-2 2A5 5 0 0 0 12 19.65l1.15-1.15" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>
              <input id="media-url" name="url" type="url" placeholder="https://youtube.com/watch?v=..." autocomplete="url" required />
            </div>

            <div class="mt-6">
              <div class="flex items-center justify-between">
                <label class="field-label" for="quality">VIDEO QUALITY</label>
                <span class="text-[11px] text-muted">Up to source quality</span>
              </div>
              <div class="select-wrap mt-2">
                <select id="quality" name="quality">
                  <option value="best">Highest quality (recommended)</option>
                  <option value="1080p">1080p</option>
                  <option value="720p">720p</option>
                  <option value="480p">480p</option>
                </select>
                <svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="m7 10 5 5 5-5" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>
              </div>
            </div>

            <div class="mt-6">
              <span class="field-label">SAVE LOCATION</span>
              <div class="folder-row mt-2">
                <div class="folder-copy">
                  <svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M3.5 7.5A2.5 2.5 0 0 1 6 5h4l2 2h6a2.5 2.5 0 0 1 2.5 2.5v8A2.5 2.5 0 0 1 18 20H6a2.5 2.5 0 0 1-2.5-2.5v-10Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/></svg>
                  <span id="folder-label" title="Default: Downloads/Media Downloader">Default: Downloads/Media Downloader</span>
                </div>
                <button id="choose-folder" class="folder-button" type="button">Choose</button>
              </div>
              <p id="folder-error" class="folder-error" role="status" hidden></p>
            </div>

            <button id="download-button" class="download-button mt-7" type="submit">
              <span id="button-label">Start download</span>${arrowIcon}
            </button>
          </form>

          <div id="download-status" class="status-panel mt-5" role="status" aria-live="polite" hidden>
            <div class="status-heading">
              <span id="status-indicator" class="status-indicator"></span>
              <span id="status-title"></span>
              <span id="status-detail" class="status-detail"></span>
            </div>
            <div id="progress-track" class="progress-track indeterminate" role="progressbar" aria-label="Download progress" aria-valuemin="0" aria-valuemax="100" hidden><div id="progress-bar" class="progress-bar"></div></div>
            <p id="status-message" class="status-message"></p>
            <div id="download-actions" class="download-actions" hidden>
              <button id="open-folder" class="action-button" type="button">${folderOpenIcon}<span>Open folder</span></button>
              <button id="open-file" class="action-button primary" type="button">${fileOpenIcon}<span>Open file</span></button>
            </div>
          </div>

          <div class="privacy-note mt-6">
            <svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M12 3 5 6v5c0 4.5 3 8.5 7 10 4-1.5 7-5.5 7-10V6l-7-3Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="m9 12 2 2 4-4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>
            Downloads stay on your device
          </div>
        </div>
      </section>

      <footer class="mt-16 flex flex-col gap-3 border-t border-white/[0.08] pt-5 text-xs text-muted sm:flex-row sm:items-center sm:justify-between">
        <span>For content you have permission to download.</span>
        <span id="backend-label">Powered by yt-dlp</span>
      </footer>
    </div>
  </main>
`;

const form = document.querySelector<HTMLFormElement>("#download-form")!;
const urlInput = document.querySelector<HTMLInputElement>("#media-url")!;
const qualitySelect = document.querySelector<HTMLSelectElement>("#quality")!;
const chooseFolderButton = document.querySelector<HTMLButtonElement>("#choose-folder")!;
const folderLabel = document.querySelector<HTMLSpanElement>("#folder-label")!;
const folderError = document.querySelector<HTMLParagraphElement>("#folder-error")!;
const downloadButton = document.querySelector<HTMLButtonElement>("#download-button")!;
const buttonLabel = document.querySelector<HTMLSpanElement>("#button-label")!;
const statusPanel = document.querySelector<HTMLDivElement>("#download-status")!;
const statusIndicator = document.querySelector<HTMLSpanElement>("#status-indicator")!;
const statusTitle = document.querySelector<HTMLSpanElement>("#status-title")!;
const statusDetail = document.querySelector<HTMLSpanElement>("#status-detail")!;
const statusMessage = document.querySelector<HTMLParagraphElement>("#status-message")!;
const progressTrack = document.querySelector<HTMLDivElement>("#progress-track")!;
const progressBar = document.querySelector<HTMLDivElement>("#progress-bar")!;
const downloadActions = document.querySelector<HTMLDivElement>("#download-actions")!;
const openFolderButton = document.querySelector<HTMLButtonElement>("#open-folder")!;
const openFileButton = document.querySelector<HTMLButtonElement>("#open-file")!;
const platformName = document.querySelector<HTMLSpanElement>("#platform-name")!;
const backendLabel = document.querySelector<HTMLSpanElement>("#backend-label")!;

let isDownloading = false;
let isMobile = false;
let isAndroid = false;
let mobilePlatformError: string | null = null;
let outputDir: string | null = null;
let completedDownload: DownloadResult | null = null;

const mobilePlatformReady = Promise.all([
  invoke<boolean>("is_mobile"),
  invoke<boolean>("is_android"),
])
  .then(([mobile, android]) => {
    isMobile = mobile;
    isAndroid = android;
    if (mobile) {
      platformName.textContent = "MOBILE APP";
      backendLabel.textContent = "Powered by rust-dlp";
      chooseFolderButton.hidden = true;
      folderLabel.textContent = android ? "Download/Media Downloader" : "App storage (private)";
      folderLabel.title = android
        ? "Downloads are saved to your shared Downloads folder"
        : "Downloads are stored in the app's private storage";
    }
  })
  .catch((error) => {
    mobilePlatformError = String(error);
    console.error("Could not detect the app platform:", error);
  });

function showStatus(kind: "loading" | "success" | "error", title: string, message: string) {
  statusPanel.hidden = false;
  statusPanel.dataset.state = kind;
  statusTitle.textContent = title;
  statusMessage.textContent = message;
  statusIndicator.className = `status-indicator ${kind}`;
}

const progressListener = listen<DownloadProgress>("download-progress", ({ payload }) => {
  if (!isDownloading || payload.percent === null) return;
  const percent = Math.max(0, Math.min(100, payload.percent));
  progressTrack.hidden = false;
  progressTrack.classList.remove("indeterminate");
  progressTrack.setAttribute("aria-valuenow", String(Math.round(percent)));
  progressBar.style.width = `${percent}%`;
  statusDetail.textContent = `${Math.round(percent)}%${payload.eta ? ` · ${payload.eta} left` : ""}`;
});

chooseFolderButton.addEventListener("click", async () => {
  folderError.hidden = true;
  try {
    const selected = await open({ directory: true, multiple: false, title: "Choose download folder" });
    if (typeof selected !== "string") return;
    outputDir = selected;
    folderLabel.textContent = selected;
    folderLabel.title = selected;
  } catch (error) {
    folderError.textContent = `Could not open the folder picker: ${String(error)}`;
    folderError.hidden = false;
  }
});

openFolderButton.addEventListener("click", async () => {
  if (!completedDownload) return;
  try {
    await invoke("open_download_folder");
  } catch (error) {
    statusMessage.textContent = `Could not open the download folder: ${String(error)}`;
  }
});

openFileButton.addEventListener("click", async () => {
  if (!completedDownload?.filePath) return;
  try {
    await invoke("open_downloaded_file");
  } catch (error) {
    statusMessage.textContent = `Could not open the downloaded file: ${String(error)}`;
  }
});

form.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (!form.reportValidity() || isDownloading) return;

  isDownloading = true;
  completedDownload = null;
  downloadActions.hidden = true;
  downloadButton.disabled = true;
  buttonLabel.textContent = "Downloading…";
  statusDetail.textContent = "";
  progressTrack.hidden = true;
  progressTrack.classList.add("indeterminate");
  progressTrack.removeAttribute("aria-valuenow");
  progressBar.style.width = "0%";
  progressTrack.hidden = false;
  showStatus("loading", "Getting your download ready", "This can take a little while for larger videos.");

  try {
    await mobilePlatformReady;
    if (mobilePlatformError) {
      throw new Error(`Could not detect the app platform: ${mobilePlatformError}`);
    }
    await progressListener;
    const result = await invoke<DownloadResult>("download_media", {
      request: {
        url: urlInput.value.trim(),
        quality: qualitySelect.value as Quality,
        outputDir,
      },
    });
    completedDownload = result;
    showStatus(
      "success",
      "Download complete",
      result.filePath
        ? isAndroid
            ? `Saved to ${result.folderPath}`
            : isMobile
              ? "Saved to app storage. Export and open actions are not available yet."
          : `Saved to ${result.folderPath}`
        : `Saved to ${result.folderPath}. The file path could not be determined.`,
    );
    statusDetail.textContent = "✓";
    openFileButton.hidden = !result.filePath;
    downloadActions.hidden = isMobile;
    progressTrack.hidden = false;
    progressTrack.classList.remove("indeterminate");
    progressTrack.setAttribute("aria-valuenow", "100");
    progressBar.style.width = "100%";
  } catch (error) {
    showStatus("error", "Download failed", String(error));
  } finally {
    isDownloading = false;
    downloadButton.disabled = false;
    buttonLabel.textContent = "Start download";
  }
});
