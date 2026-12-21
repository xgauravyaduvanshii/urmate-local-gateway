// Commands exposed to the dashboard when running inside the desktop shell.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
use crate::{sidecar, AppState};
use serde::Serialize;
use tauri::State;
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_updater::UpdaterExt;

#[derive(Serialize)]
pub struct GatewayStatus {
    pub url: String,
    pub healthy: bool,
    pub sidecar_managed: bool,
}

#[tauri::command]
pub async fn gateway_status(state: State<'_, AppState>) -> Result<GatewayStatus, String> {
    Ok(GatewayStatus {
        url: state.gateway_url.clone(),
        healthy: sidecar::is_healthy().await,
        sidecar_managed: state.sidecar.lock().unwrap().is_some(),
    })
}

#[tauri::command]
pub async fn gateway_start(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if sidecar::is_healthy().await {
        return Ok(()); // already running (ours or external) — attach, don't fight
    }
    let child = sidecar::start(&app)?;
    *state.sidecar.lock().unwrap() = Some(child);
    Ok(())
}

#[tauri::command]
pub fn gateway_stop(state: State<'_, AppState>) {
    // Only stops a sidecar this app started; an external gateway is untouched.
    *state.sidecar.lock().unwrap() = None;
}

#[tauri::command]
pub fn autostart_enabled(app: tauri::AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
pub fn autostart_set(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let launcher = app.autolaunch();
    if enabled { launcher.enable() } else { launcher.disable() }
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_for_updates(app: tauri::AppHandle) -> Result<Option<String>, String> {
    // Requires a real updater pubkey in tauri.conf.json + signed release
    // artifacts (latest.json). Returns the new version if one is available;
    // installing is a deliberate user action, never silent.
    let updater = app.updater().map_err(|e| e.to_string())?;
    match updater.check().await {
        Ok(Some(update)) => Ok(Some(update.version)),
        Ok(None) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
