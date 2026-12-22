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
        let inner = state.lock_inner();
        (
            inner.mode,
            inner.sidecar.is_some(),
            inner.pending_update.clone(),
        )
    };
    let _ = app;
    let (healthy, foreign, health) = match &probe {
        Probe::Ours(h) => (true, false, Some(h.clone())),
        Probe::Foreign | Probe::Unresponsive => (false, true, None),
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

/// Manual-install fallback for update failures. The Windows NSIS
/// installer is per-user (`installMode: currentUser` in
/// tauri.conf.json), so the signed updater needs no admin/UAC; but a
/// per-machine (MSI / Program Files) install, a declined UAC prompt or
/// a locked running exe can still block it — then this link is the
/// way out instead of a bare OS error.
pub const MANUAL_INSTALL_URL: &str =
    "https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases/latest";

fn update_install_failure(e: impl std::fmt::Display) -> String {
    format!(
        "update install failed: {e}. If Windows blocked the installer          (per-machine install, declined UAC prompt, or the app is still          running), close Urmate Local Gateway and install manually from          {MANUAL_INSTALL_URL} — the NSIS installer there is per-user and          needs no administrator rights (run it as administrator only for          a per-machine install)."
    )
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
        format!("updater not configured in this build (release builds inject the signing key in CI): {e}. Install manually from {MANUAL_INSTALL_URL}")
    })?;
    match updater.check().await {
        Ok(Some(update)) => {
            let version = update.version.clone();
            {
                let state = app.state::<AppState>();
                state.lock_inner().pending_update = Some(version.clone());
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
        format!("updater not configured in this build (release builds inject the signing key in CI): {e}. Install manually from {MANUAL_INSTALL_URL}")
    })?;
    let update = updater
        .check()
        .await
        .map_err(|e| format!("update check failed: {e}"))?
        .ok_or("no update available")?;
    crate::log::line(&format!(
        "installing update v{} (current v{})",
        update.version, update.current_version
    ));
    update
        .download_and_install(
            |chunk, total| {
                crate::log::line(&format!("update download: {chunk} bytes (total {total:?})"));
            },
            || crate::log::line("update download finished, installing"),
        )
        .await
        .map_err(update_install_failure)?;
    crate::shutdown_cleanly(&app);
    app.restart();
}

// ---------------------------------------------------------- tunl tunnel
//
// Built-in tunl tunnel control: the tray and dashboard talk to the
// gateway's /api/tunl/* management routes (see crates/gateway/src/tunl.rs
// in the gateway). Raw HTTP/1.1 over loopback, like gateway.rs, so the
// shell stays dependency-light. Note: if the user set an admin key, the
// gateway will refuse these calls with 401 — the dashboard (which holds
// the admin session) remains the place to start/stop then.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

#[derive(Serialize, Clone, Default)]
pub struct TunlStatus {
    pub running: bool,
    pub url: Option<String>,
    pub subdomain: Option<String>,
    pub state: String,
    pub auto_start: bool,
}

fn tunl_http(method: &str, path: &str, timeout: Duration) -> Result<(u16, serde_json::Value), String> {
    let addr = format!("{}:{}", gateway::GATEWAY_HOST, gateway::GATEWAY_PORT)
        .parse()
        .map_err(|e| format!("bad gateway address: {e}"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|_| "gateway is not running".to_string())?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let body = if method == "POST" { "{}" } else { "" };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\
         Accept: application/json\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{body}",
        gateway::GATEWAY_HOST,
        gateway::GATEWAY_PORT,
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("tunl request failed: {e}"))?;
    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("tunl response failed: {e}"))?;
    let (head, resp_body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| "malformed gateway response".to_string())?;
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "malformed gateway response".to_string())?;
    // The gateway sets Content-Length; chunked is handled defensively by
    // trimming to the outermost JSON object when needed.
    let json_text = match (resp_body.find('{'), resp_body.rfind('}')) {
        (Some(start), Some(end)) if end > start => &resp_body[start..=end],
        _ => resp_body,
    };
    let value: serde_json::Value = serde_json::from_str(json_text).unwrap_or_default();
    Ok((status, value))
}

fn tunl_status_from(value: &serde_json::Value) -> TunlStatus {
    TunlStatus {
        running: value.get("running").and_then(|v| v.as_bool()).unwrap_or(false),
        url: value.get("url").and_then(|v| v.as_str()).map(|s| s.to_string()),
        subdomain: value
            .get("subdomain")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        state: value
            .get("state")
            .and_then(|v| v.as_str())
            .unwrap_or("stopped")
            .to_string(),
        auto_start: value.get("autoStart").and_then(|v| v.as_bool()).unwrap_or(false),
    }
}

fn tunl_error_message(status: u16, value: &serde_json::Value) -> String {
    if status == 401 {
        return "admin key required — start/stop the tunnel from the dashboard".to_string();
    }
    value
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("gateway returned HTTP {status}"))
}

/// Current tunnel status, or None when the gateway is unreachable.
pub async fn tunl_status_inner() -> Option<TunlStatus> {
    tauri::async_runtime::spawn_blocking(|| {
        let (status, value) = tunl_http("GET", "/api/tunl/status", Duration::from_secs(2)).ok()?;
        if status != 200 {
            return None;
        }
        Some(tunl_status_from(&value))
    })
    .await
    .ok()
    .flatten()
}

/// Toggle the tunnel via the gateway API. Starting can take a while on
/// first use (the gateway installs the tunl SDK), hence the long timeout.
/// Returns a human-readable result line for logs/tooltip.
pub async fn tunl_toggle_inner() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let (status, value) = tunl_http("GET", "/api/tunl/status", Duration::from_secs(3))?;
        if status != 200 {
            return Err(tunl_error_message(status, &value));
        }
        let current = tunl_status_from(&value);
        if current.running {
            let (status, value) = tunl_http("POST", "/api/tunl/stop", Duration::from_secs(15))?;
            if status != 200 {
                return Err(tunl_error_message(status, &value));
            }
            Ok("tunl tunnel stopped".to_string())
        } else {
            // First start installs @urmatetech/tunl-sdk; allow for that.
            let (status, value) =
                tunl_http("POST", "/api/tunl/start", Duration::from_secs(300))?;
            if status != 200 {
                return Err(tunl_error_message(status, &value));
            }
            let started = tunl_status_from(&value);
            Ok(match started.url {
                Some(url) => format!("tunl tunnel live: {url}"),
                None => "tunl tunnel started".to_string(),
            })
        }
    })
    .await
    .map_err(|e| format!("tunl task failed: {e}"))?
}

// NOTE: register these two commands in lib.rs `generate_handler![...]`
// (commands::tunl_status, commands::tunl_toggle) to expose them to the
// dashboard; the tray uses the *_inner helpers directly.

#[tauri::command]
pub async fn tunl_status() -> Option<TunlStatus> {
    tunl_status_inner().await
}

#[tauri::command]
pub async fn tunl_toggle(app: tauri::AppHandle) -> Result<String, String> {
    let result = tunl_toggle_inner().await;
    crate::tray::refresh(&app).await;
    result
}
