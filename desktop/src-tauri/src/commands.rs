// Commands exposed to the dashboard when running inside the desktop shell.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// The dashboard is served by the gateway on 127.0.0.1:20200; the shell
// grants Tauri IPC to that loopback origin only (see
// the `remote.urls` capability in capabilities/default.json).

use crate::cli_install::{self, CliStatus};
use crate::gateway::{self, Probe};
use crate::sidecar::{self, Mode};
use crate::AppState;
use serde::Serialize;
use tauri::{Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_updater::UpdaterExt;

#[derive(Serialize)]
pub struct GatewayStatus {
    pub url: String,
    pub healthy: bool,
    pub foreign_process: bool,
    pub mode: String,
    pub sidecar_managed: bool,
    pub version: Option<String>,
    pub providers: Option<u64>,
    pub enabled_providers: Option<u64>,
    pub models: Option<u64>,
    pub pending_update: Option<String>,
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Down => "down",
        Mode::Attached => "attached",
        Mode::Managed => "managed",
        Mode::Foreign => "foreign",
        Mode::Latched => "latched",
    }
}

#[tauri::command]
pub async fn gateway_status(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<GatewayStatus, String> {
    let probe = gateway::probe().await;
    let (mode, sidecar_managed, pending_update) = {
        let inner = state.inner.lock().unwrap();
        (
            inner.mode,
            inner.sidecar.is_some(),
            inner.pending_update.clone(),
        )
    };
    let _ = app;
    let (healthy, foreign, health) = match &probe {
        Probe::Ours(h) => (true, false, Some(h.clone())),
        Probe::Foreign => (false, true, None),
        Probe::Down => (false, false, None),
    };
    Ok(GatewayStatus {
        url: gateway::GATEWAY_URL.to_string(),
        healthy,
        foreign_process: foreign,
        mode: mode_name(mode).to_string(),
        sidecar_managed,
        version: health.as_ref().and_then(|h| h.version.clone()),
        providers: health.as_ref().and_then(|h| h.providers),
        enabled_providers: health.as_ref().and_then(|h| h.enabled_providers),
        models: health.as_ref().and_then(|h| h.models),
        pending_update,
    })
}

#[tauri::command]
pub async fn gateway_start(app: tauri::AppHandle) -> Result<(), String> {
    sidecar::manual_start(&app).await;
    crate::navigate_when_ready(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn gateway_stop(app: tauri::AppHandle) {
    // Only stops a sidecar this app started; an external gateway is untouched.
    sidecar::manual_stop(&app);
    crate::tray::refresh(&app).await;
}

#[tauri::command]
pub async fn gateway_restart(app: tauri::AppHandle) -> Result<(), String> {
    sidecar::manual_stop(&app);
    tauri::async_runtime::spawn_blocking(|| {
        std::thread::sleep(std::time::Duration::from_millis(600));
    })
    .await
    .ok();
    sidecar::manual_start(&app).await;
    crate::navigate_when_ready(&app).await;
    Ok(())
}

#[tauri::command]
pub fn autostart_enabled(app: tauri::AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
pub async fn autostart_set(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let launcher = app.autolaunch();
    if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    }
    .map_err(|e| e.to_string())?;
    crate::tray::refresh(&app).await;
    Ok(())
}

#[tauri::command]
pub fn set_zoom(app: tauri::AppHandle, zoom: f64) {
    crate::set_zoom(&app, zoom);
}

#[tauri::command]
pub fn cli_status() -> CliStatus {
    cli_install::status()
}

#[tauri::command]
pub fn cli_install() -> Result<CliStatus, String> {
    cli_install::install()
}

#[tauri::command]
pub fn cli_uninstall() -> Result<CliStatus, String> {
    cli_install::uninstall()
}

#[tauri::command]
pub fn open_dashboard(app: tauri::AppHandle) {
    crate::tray::show_main_window(&app);
}

/// Shared update check (command + tray + periodic task). Records the
/// pending version in state so the tray badge/tooltip can show it.
/// Installing is always a deliberate user action, never silent.
///
/// Builds without an injected updater config (unsigned developer builds)
/// have no `plugins.updater` in tauri.conf.json; the release workflow
/// injects endpoint + public key from CI secrets, so this returns a
/// clear "not configured" error instead of failing obscurely.
pub async fn check_for_updates_inner(app: &tauri::AppHandle) -> Result<Option<String>, String> {
    let updater = app.updater().map_err(|e| {
        format!("updater not configured in this build (release builds inject the signing key in CI): {e}")
    })?;
    match updater.check().await {
        Ok(Some(update)) => {
            let version = update.version.clone();
            {
                let state = app.state::<AppState>();
                state.inner.lock().unwrap().pending_update = Some(version.clone());
            }
            crate::tray::refresh(app).await;
            Ok(Some(version))
        }
        Ok(None) => Ok(None),
        Err(e) => Err(format!("update check failed: {e}")),
    }
}

#[tauri::command]
pub async fn check_for_updates(app: tauri::AppHandle) -> Result<Option<String>, String> {
    check_for_updates_inner(&app).await
}

/// Download + install the pending signed update, then restart the shell
/// under supervision: the sidecar is stopped cleanly first (state file
/// marked clean so the new shell does not treat it as a crash), and the
/// relaunched shell re-bootstraps the gateway via the normal cold-start
/// path.
#[tauri::command]
pub async fn install_update(app: tauri::AppHandle) -> Result<(), String> {
    let updater = app.updater().map_err(|e| {
        format!("updater not configured in this build (release builds inject the signing key in CI): {e}")
    })?;
    let update = updater
        .check()
        .await
        .map_err(|e| format!("update check failed: {e}"))?
        .ok_or("no update available")?;
    eprintln!(
        "[ulg-desktop] installing update v{} (current v{})",
        update.version, update.current_version
    );
    update
        .download_and_install(
            |chunk, total| {
                eprintln!("[ulg-desktop] update download: {chunk} bytes (total {total:?})");
            },
            || eprintln!("[ulg-desktop] update download finished, installing"),
        )
        .await
        .map_err(|e| format!("update install failed: {e}"))?;
    crate::shutdown_cleanly(&app);
    app.restart();
}
