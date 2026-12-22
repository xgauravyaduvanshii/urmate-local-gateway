// Urmate Local Gateway desktop shell — MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Responsibilities: single instance, system tray (status/accounts/quota,
// start-at-login, zoom, update badge), supervising the `ulg` sidecar on
// 127.0.0.1:20200 with cold-start recovery + supervision latch, the
// desktop-owned `ulg` CLI on PATH, and signed updates with supervised
// restart. The dashboard itself is the same Svelte app the gateway
// serves; the window bootstraps to a splash, then navigates to the local
// gateway once it answers, so desktop and browser stay identical.

mod cli_install;
mod commands;
mod gateway;
mod recovery;
mod sidecar;
mod tray;

use sidecar::Mode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{Manager, RunEvent, WindowEvent};

pub struct Inner {
    pub sidecar: Option<sidecar::SidecarHandle>,
    pub mode: Mode,
    pub latch: recovery::RestartLatch,
    pub persisted: recovery::DesktopState,
    pub intentional_stop: bool,
    pub pending_update: Option<String>,
}

pub struct AppState {
    pub inner: Mutex<Inner>,
    pub tray_items: Mutex<Option<tray::TrayItems>>,
    pub bootstrapped: AtomicBool,
    pub navigated: AtomicBool,
}

impl AppState {
    fn new() -> Self {
        AppState {
            inner: Mutex::new(Inner {
                sidecar: None,
                mode: Mode::Down,
                latch: recovery::RestartLatch::default(),
                persisted: recovery::DesktopState::default(),
                intentional_stop: false,
                pending_update: None,
            }),
            tray_items: Mutex::new(None),
            bootstrapped: AtomicBool::new(false),
            navigated: AtomicBool::new(false),
        }
    }
}

const SPLASH_JS: &str = r#"
document.title = 'Urmate Local Gateway';
document.body.style.cssText = 'margin:0;background:#0a0a0c;color:#f5f5f7;font-family:system-ui,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh';
document.body.innerHTML = '<div style="text-align:center;max-width:520px;padding:24px">'
  + '<div style="font-size:28px;font-weight:700;background:linear-gradient(90deg,#ff4d8d,#c2185b);-webkit-background-clip:text;background-clip:text;color:transparent">Urmate Local Gateway</div>'
  + '<p id="ulg-status" style="color:#b8b8c0;line-height:1.6">Starting the local gateway on 127.0.0.1:20200…</p>'
  + '<p style="color:#6e6e78;font-size:13px">by Gaurav Kumar Yadav · urmate.tech</p></div>';
"#;

fn splash(app: &tauri::AppHandle, message: &str) {
    if let Some(w) = app.get_webview_window("main") {
        let escaped = message.replace('\\', "\\\\").replace('\'', "\\'");
        let js = format!(
            "{SPLASH_JS}\nvar el=document.getElementById('ulg-status'); if(el) el.textContent='{escaped}';"
        );
        let _ = w.eval(&js);
    }
}

/// Bootstrap navigation: wait (briefly) for the gateway to answer, then
/// point the main window at it. If a foreign process holds the port or
/// the latch is open, show that on the splash instead of a browser error.
pub async fn navigate_when_ready(app: &tauri::AppHandle) {
    for _ in 0..60 {
        match gateway::probe().await {
            gateway::Probe::Ours(_) => {
                if let Some(w) = app.get_webview_window("main") {
                    let already = w
                        .url()
                        .map(|u| u.as_str().starts_with(gateway::GATEWAY_URL))
                        .unwrap_or(false);
                    if !already {
                        if let Ok(url) = gateway::GATEWAY_URL.parse::<tauri::Url>() {
                            let _ = w.navigate(url);
                        }
                    }
                    let zoom = app
                        .state::<AppState>()
                        .inner
                        .lock()
                        .unwrap()
                        .persisted
                        .zoom;
                    let _ = w.set_zoom(zoom);
                }
                app.state::<AppState>()
                    .navigated
                    .store(true, Ordering::SeqCst);
                return;
            }
            gateway::Probe::Foreign => {
                splash(
                    app,
                    "Port 20200 is held by another process that is not Urmate Local Gateway. \
                     Stop that process, then choose Start Gateway from the tray. \
                     The desktop app will not kill it for you.",
                );
                return;
            }
            gateway::Probe::Down => {
                let mode = app.state::<AppState>().inner.lock().unwrap().mode;
                if mode == Mode::Latched {
                    splash(
                        app,
                        "The gateway crashed repeatedly and automatic restart is paused. \
                         Choose Start Gateway from the tray to try again.",
                    );
                    return;
                }
            }
        }
        tauri::async_runtime::spawn_blocking(|| {
            std::thread::sleep(std::time::Duration::from_millis(500));
        })
        .await
        .ok();
    }
    splash(
        app,
        "The gateway did not come up on 127.0.0.1:20200. \
         Try Start Gateway from the tray, or run `ulg start` in a terminal.",
    );
}

pub fn set_zoom(app: &tauri::AppHandle, zoom: f64) {
    let zoom = zoom.clamp(0.5, 2.5);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_zoom(zoom);
    }
    let state = app.state::<AppState>();
    let mut inner = state.inner.lock().unwrap();
    inner.persisted.zoom = zoom;
    recovery::save(app, &inner.persisted);
}

/// Mark the state file clean and stop a sidecar we own. Called on quit,
/// on update-install restart, and on app exit.
pub fn shutdown_cleanly(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let mut inner = state.inner.lock().unwrap();
    inner.intentional_stop = true;
    if let Some(mut child) = inner.sidecar.take() {
        child.kill();
    }
    inner.persisted.sidecar_pid = None;
    inner.persisted.clean_shutdown = true;
    inner.persisted.crash_history = inner.latch.history.clone();
    recovery::save(app, &inner.persisted);
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            tray::show_main_window(app);
        }))
        .plugin(tauri_plugin_shell::init())
        // Updater config (endpoint + pubkey) is injected by the release
        // workflow from CI secrets; unsigned dev builds simply have no
        // updater config and check_for_updates reports that clearly.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            commands::gateway_status,
            commands::gateway_start,
            commands::gateway_stop,
            commands::gateway_restart,
            commands::autostart_enabled,
            commands::autostart_set,
            commands::set_zoom,
            commands::cli_status,
            commands::cli_install,
            commands::cli_uninstall,
            commands::open_dashboard,
            commands::check_for_updates,
            commands::install_update
        ])
        .setup(|app| {
            // Restore persisted recovery state (crash history, zoom).
            {
                let handle = app.handle().clone();
                if let Some(previous) = recovery::load(&handle) {
                    let state = handle.state::<AppState>();
                    let mut inner = state.inner.lock().unwrap();
                    inner.latch = sidecar::latch_from_history(previous.crash_history.clone());
                    inner.persisted = recovery::DesktopState {
                        crash_history: previous.crash_history,
                        zoom: previous.zoom,
                        ..Default::default()
                    };
                    recovery::save(&handle, &inner.persisted);
                }
            }
            tray::build(app.handle())?;
            splash(app.handle(), "Starting the local gateway on 127.0.0.1:20200…");

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                sidecar::bootstrap(&handle).await;
                navigate_when_ready(&handle).await;
            });

            // Health/tray refresh loop: keeps status, accounts and quota
            // current, and re-navigates if the gateway comes back after
            // being down at bootstrap.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tauri::async_runtime::spawn_blocking(|| {
                        std::thread::sleep(std::time::Duration::from_secs(10));
                    })
                    .await
                    .ok();
                    tray::refresh(&handle).await;
                    let navigated = handle
                        .state::<AppState>()
                        .navigated
                        .load(Ordering::SeqCst);
                    if !navigated && gateway::is_healthy().await {
                        navigate_when_ready(&handle).await;
                    }
                }
            });

            // Periodic update check (badge only; install is user-driven).
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tauri::async_runtime::spawn_blocking(|| {
                        std::thread::sleep(std::time::Duration::from_secs(6 * 60 * 60));
                    })
                    .await
                    .ok();
                    let _ = commands::check_for_updates_inner(&handle).await;
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Close = hide to tray; the gateway keeps serving clients.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("error building Urmate Local Gateway desktop");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            shutdown_cleanly(app_handle);
        }
    });
}
