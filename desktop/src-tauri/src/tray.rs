// System tray: status, accounts, quota/usage summary, gateway controls,
// start-at-login, dashboard zoom, update badge, quit.
// MIT (c) Gaurav Kumar Yadav, urmate.tech

use crate::gateway;
use crate::sidecar::{self, Mode};
use crate::AppState;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt;

pub const TRAY_ID: &str = "main-tray";

/// Live menu-item handles kept in app state so `refresh` can update text
/// without rebuilding the menu.
#[derive(Clone)]
pub struct TrayItems {
    pub status: MenuItem<tauri::Wry>,
    pub accounts: MenuItem<tauri::Wry>,
    pub quota: MenuItem<tauri::Wry>,
    pub tunl_url: MenuItem<tauri::Wry>,
    pub tunl_toggle: MenuItem<tauri::Wry>,
    pub update: MenuItem<tauri::Wry>,
    pub autostart: CheckMenuItem<tauri::Wry>,
}

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Dashboard", true, None::<&str>)?;
    let status = MenuItem::with_id(app, "status", "Gateway: starting…", false, None::<&str>)?;
    let accounts = MenuItem::with_id(app, "accounts", "Providers: —", false, None::<&str>)?;
    let quota = MenuItem::with_id(app, "quota", "Usage: —", false, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let start = MenuItem::with_id(app, "start", "Start Gateway", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "Stop Gateway (sidecar only)", true, None::<&str>)?;
    let restart = MenuItem::with_id(app, "restart", "Restart Gateway", true, None::<&str>)?;
    let tunl_url = MenuItem::with_id(app, "tunl-url", "tunl tunnel: off", false, None::<&str>)?;
    let tunl_toggle = MenuItem::with_id(app, "tunl-toggle", "Start tunl Tunnel", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let autostart_on = app.autolaunch().is_enabled().unwrap_or(false);
    let autostart = CheckMenuItem::with_id(
        app,
        "autostart",
        "Start at login",
        true,
        autostart_on,
        None::<&str>,
    )?;
    let zoom = Submenu::with_items(
        app,
        "Dashboard Zoom",
        true,
        &[
            &MenuItem::with_id(app, "zoom-0.8", "80%", true, None::<&str>)?,
            &MenuItem::with_id(app, "zoom-1", "100%", true, None::<&str>)?,
            &MenuItem::with_id(app, "zoom-1.25", "125%", true, None::<&str>)?,
            &MenuItem::with_id(app, "zoom-1.5", "150%", true, None::<&str>)?,
        ],
    )?;
    let cli = MenuItem::with_id(app, "cli-install", "Install `ulg` CLI on PATH", true, None::<&str>)?;
    let update = MenuItem::with_id(app, "update", "Check for Updates…", true, None::<&str>)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit (stops sidecar)", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open, &status, &accounts, &quota, &tunl_url, &sep1, &start, &stop, &restart,
            &tunl_toggle, &sep2,
            &autostart, &zoom, &cli, &update, &sep3, &quit,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Urmate Local Gateway — 127.0.0.1:20200")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| handle_menu_event(app, event.id.as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    let state = app.state::<AppState>();
    *state.lock_tray_items() = Some(TrayItems {
        status,
        accounts,
        quota,
        tunl_url,
        tunl_toggle,
        update,
        autostart,
    });
    Ok(())
}

pub fn show_main_window(app: &AppHandle) {
    match app.get_webview_window("main") {
        Some(w) => {
            if let Err(e) = w.show() {
                crate::log::line(&format!("window show failed: {e}"));
            }
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
        None => crate::log::line("show_main_window: main window not found"),
    }
}

fn handle_menu_event(app: &AppHandle, id: &str) {
    match id {
        "open" => show_main_window(app),
        "start" => {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                sidecar::manual_start(&handle).await;
                crate::navigate_when_ready(&handle).await;
            });
        }
        "stop" => {
            sidecar::manual_stop(app);
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                refresh(&handle).await;
            });
        }
        "restart" => {
            sidecar::manual_stop(app);
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                // Give the port a moment to free up before re-probing.
                tauri::async_runtime::spawn_blocking(|| {
                    std::thread::sleep(std::time::Duration::from_millis(600));
                })
                .await
                .ok();
                sidecar::manual_start(&handle).await;
                crate::navigate_when_ready(&handle).await;
            });
        }
        "tunl-toggle" => {
            // Toggle the built-in tunl tunnel through the gateway API;
            // first start may install the SDK, so this runs async and
            // the tray refreshes with the live URL when it finishes.
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                match crate::commands::tunl_toggle_inner().await {
                    Ok(line) => crate::log::line(&line),
                    Err(e) => crate::log::line(&format!("tunl toggle failed: {e}")),
                }
                refresh(&handle).await;
            });
        }
        "autostart" => {
            let launcher = app.autolaunch();
            if launcher.is_enabled().unwrap_or(false) {
                let _ = launcher.disable();
            } else {
                let _ = launcher.enable();
            }
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                refresh(&handle).await;
            });
        }
        "cli-install" => match crate::cli_install::install() {
            Ok(status) => crate::log::line(&format!("CLI install: {}", status.detail)),
            Err(e) => crate::log::line(&format!("CLI install failed: {e}")),
        },
        "update" => {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                match crate::commands::check_for_updates_inner(&handle).await {
                    Ok(Some(version)) => {
                        crate::log::line(&format!("update available: {version}"));
                        show_main_window(&handle);
                    }
                    Ok(None) => crate::log::line("no update available"),
                    Err(e) => crate::log::line(&format!("update check: {e}")),
                }
                refresh(&handle).await;
            });
        }
        "quit" => {
            crate::shutdown_cleanly(app);
            app.exit(0);
        }
        other if other.starts_with("zoom-") => {
            if let Ok(zoom) = other.trim_start_matches("zoom-").parse::<f64>() {
                crate::set_zoom(app, zoom);
            }
        }
        _ => {}
    }
}

/// Update tray menu text, tooltip and update badge from live gateway state.
/// Menu items are looked up by id from the tray's menu each time so this
/// can be called from any task without holding menu handles in state.
pub async fn refresh(app: &AppHandle) {
    let probe = gateway::probe().await;
    let (mode, pending_update) = {
        let state = app.state::<AppState>();
        let inner = state.lock_inner();
        (inner.mode, inner.pending_update.clone())
    };
    let summary = if matches!(probe, gateway::Probe::Ours(_)) {
        gateway::summary().await
    } else {
        None
    };
    let tunl = if matches!(probe, gateway::Probe::Ours(_)) {
        crate::commands::tunl_status_inner().await
    } else {
        None
    };

    let (status_text, tooltip) = match (&probe, mode) {
        (gateway::Probe::Ours(h), _) => {
            let version = h.version.clone().unwrap_or_else(|| "?".into());
            let managed = if mode == Mode::Managed {
                " (desktop sidecar)"
            } else {
                " (attached)"
            };
            (
                format!("Gateway: running v{version}{managed} — 127.0.0.1:20200"),
                format!("Urmate Local Gateway v{version} — running on 127.0.0.1:20200"),
            )
        }
        (gateway::Probe::Foreign, _) | (gateway::Probe::Unresponsive, _) => (
            "Gateway: port 20200 held by another process".to_string(),
            "Urmate Local Gateway — port 20200 is held by another process".to_string(),
        ),
        (gateway::Probe::Down, Mode::Latched) => (
            "Gateway: stopped (crash loop — use Start Gateway)".to_string(),
            "Urmate Local Gateway — stopped after repeated crashes".to_string(),
        ),
        (gateway::Probe::Down, _) => (
            "Gateway: not running".to_string(),
            "Urmate Local Gateway — not running".to_string(),
        ),
    };
    let accounts_text = match &summary {
        Some(s) => format!(
            "Providers: {}/{} enabled · {} models",
            s.providers_enabled, s.providers_total, s.models
        ),
        None => "Providers: —".to_string(),
    };
    let quota_text = match &summary {
        Some(s) => match &s.quota_line {
            Some(q) => q.clone(),
            None => format!(
                "Usage: {} requests · {} tokens · ${:.4}",
                s.requests, s.total_tokens, s.cost_usd
            ),
        },
        None => "Usage: —".to_string(),
    };

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let badge = pending_update
            .as_ref()
            .map(|v| format!("\nUpdate available: v{v}"));
        let tunl_line = match &tunl {
            Some(t) if t.running => match &t.url {
                Some(url) => format!("\ntunl tunnel: {url}"),
                None => "\ntunl tunnel: running".to_string(),
            },
            _ => String::new(),
        };
        let _ = tray.set_tooltip(Some(format!(
            "{tooltip}{tunl_line}{}",
            badge.clone().unwrap_or_default()
        )));
        #[cfg(target_os = "macos")]
        {
            // Menu-bar badge next to the icon when an update is waiting.
            let _ = tray.set_title(if pending_update.is_some() {
                Some("⬆")
            } else {
                None::<&str>
            });
        }
    }
    let items = {
        let state = app.state::<AppState>();
        let items = state.lock_tray_items().clone();
        items
    };
    if let Some(items) = items {
        let _ = items.status.set_text(&status_text);
        let _ = items.accounts.set_text(&accounts_text);
        let _ = items.quota.set_text(&quota_text);
        match &tunl {
            Some(t) if t.running => {
                let _ = items.tunl_url.set_text(format!(
                    "tunl tunnel: {}",
                    t.url.clone().unwrap_or_else(|| "running".to_string())
                ));
                let _ = items.tunl_toggle.set_text("Stop tunl Tunnel");
            }
            Some(t) if t.state == "installing" || t.state == "starting" || t.state == "restarting" => {
                let _ = items.tunl_url.set_text(format!("tunl tunnel: {}…", t.state));
                let _ = items.tunl_toggle.set_text("Toggle tunl Tunnel");
            }
            _ => {
                let _ = items.tunl_url.set_text("tunl tunnel: off");
                let _ = items.tunl_toggle.set_text("Start tunl Tunnel");
            }
        }
        if let Some(version) = &pending_update {
            let _ = items.update.set_text(format!("Update to v{version}…"));
        }
        let _ = items
            .autostart
            .set_checked(app.autolaunch().is_enabled().unwrap_or(false));
    }
}

