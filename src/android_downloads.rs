use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Manager, Runtime, Wry,
    plugin::{Builder, PluginHandle, TauriPlugin},
};

const PLUGIN_IDENTIFIER: &str = "com.mediadownloader.desktop";

#[derive(Clone)]
pub struct AndroidDownloads<R: Runtime>(PluginHandle<R>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SaveToDownloadsRequest {
    source_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveToDownloadsResponse {
    folder_path: String,
    file_path: String,
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::<R>::new("android-downloads")
        .setup(|app, api| {
            let handle = api.register_android_plugin(PLUGIN_IDENTIFIER, "DownloadsPlugin")?;
            app.manage(AndroidDownloads(handle));
            Ok(())
        })
        .build()
}

pub async fn save_to_downloads(
    app: &AppHandle,
    source_path: String,
) -> Result<(String, String), String> {
    let handle = app.state::<AndroidDownloads<Wry>>().0.clone();
    let result = handle
        .run_mobile_plugin_async::<SaveToDownloadsResponse>(
            "saveToDownloads",
            SaveToDownloadsRequest { source_path },
        )
        .await
        .map_err(|error| format!("Could not save the download to Downloads: {error}"))?;

    Ok((result.folder_path, result.file_path))
}
