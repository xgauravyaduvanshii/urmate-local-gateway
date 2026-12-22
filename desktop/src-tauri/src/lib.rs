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
mod log;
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
    /// Last fatal-ish startup problem (sidecar spawn failure, latched
    /// crash loop, …), shown on the splash instead of a blank window.
    pub startup_error: Option<String>,
}

pub struct AppState {
    pub inner: Mutex<Inner>,
    pub tray_items: Mutex<Option<tray::TrayItems>>,
    pub bootstrapped: AtomicBool,
    pub navigated: AtomicBool,
}

impl AppState {
    /// Lock `inner`, recovering from poisoning instead of panicking.
    /// A panic while holding the lock must not brick every later
    /// startup/tray/command path via `lock().unwrap()`.
    pub fn lock_inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn lock_tray_items(
        &self,
    ) -> std::sync::MutexGuard<'_, Option<tray::TrayItems>> {
        self.tray_items.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn new() -> Self {
        AppState {
            inner: Mutex::new(Inner {
                sidecar: None,
                mode: Mode::Down,
                latch: recovery::RestartLatch::default(),
                persisted: recovery::DesktopState::default(),
                intentional_stop: false,
                pending_update: None,
                startup_error: None,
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
    log::line(&format!("splash: {message}"));
    if let Some(w) = app.get_webview_window("main") {
        // The window must be visible with the loading page immediately;
        // never leave the user staring at nothing while the gateway
        // starts (or fails to).
        let _ = w.show();
        let _ = w.unminimize();
        let escaped = message
            .replace('\\', "\\\\")
            .replace('\'', "\\'")
            .replace('\n', " ");
        let js = format!(
            "{SPLASH_JS}\nvar el=document.getElementById('ulg-status'); if(el) el.textContent='{escaped}';"
        );
        if let Err(e) = w.eval(&js) {
            log::line(&format!("splash eval failed (will retry): {e}"));
        }
    } else {
        log::line("splash: main window not found yet");
    }
}

/// Bootstrap navigation: wait (briefly) for the gateway to answer, then
/// point the main window at it. If a foreign process holds the port or
/// the latch is open, show that on the splash instead of a browser error.
pub async fn navigate_when_ready(app: &tauri::AppHandle) {
    for attempt in 0..60 {
        match gateway::probe().await {
            gateway::Probe::Ours(_) => {
                if let Some(w) = app.get_webview_window("main") {
                    let already = w
                        .url()
                        .map(|u| u.as_str().starts_with(gateway::GATEWAY_URL))
                        .unwrap_or(false);
                    if !already {
                        match gateway::GATEWAY_URL.parse::<tauri::Url>() {
                            Ok(url) => {
                                log::line(&format!("navigating main window to {url}"));
                                if let Err(e) = w.navigate(url) {
                                    log::line(&format!("window navigate failed: {e}"));
                                }
                            }
                            Err(e) => log::line(&format!("bad gateway URL: {e}")),
                        }
                    }
                    let _ = w.show();
                    let _ = w.unminimize();
                    let zoom = app
                        .state::<AppState>()
                        .lock_inner()
                        .persisted
                        .zoom;
                    let _ = w.set_zoom(zoom);
                }
                app.state::<AppState>()
                    .navigated
                    .store(true, Ordering::SeqCst);
                return;
            }
            gateway::Probe::Foreign | gateway::Probe::Unresponsive => {
                splash(
                    app,
                    "Port 20200 is already in use by a process that is not answering as \
                     Urmate Local Gateway (it may be an older gateway that is hung). \
                     Stop that process (for example an old ulg.exe), then choose \
                     Start Gateway from the tray. The desktop app will not kill it for you.",
                );
                return;
            }
            gateway::Probe::Down => {
                let (mode, startup_error) = {
                    let state = app.state::<AppState>();
                    let inner = state.lock_inner();
                    (inner.mode, inner.startup_error.clone())
                };
                if mode == Mode::Latched {
                    splash(
                        app,
                        "The gateway crashed repeatedly and automatic restart is paused. \
                         Choose Start Gateway from the tray to try again.",
                    );
                    return;
                }
                // Surface a sidecar spawn failure immediately instead of
                // leaving a blank/loading window for the full timeout.
                if let Some(err) = startup_error {
                    splash(
                        app,
                        &format!(
                            "The gateway could not be started: {err}. \
                             Choose Start Gateway from the tray to retry. \
                             Details were written to the desktop log ({}).",
                            log::path().display()
                        ),
                    );
                    return;
                }
                // Re-apply the splash periodically: the first eval can
                // race the about:blank page load and be lost, which
                // would leave a blank white window.
                if attempt % 10 == 9 {
                    splash(app, "Starting the local gateway on 127.0.0.1:20200…");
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
        &format!(
            "The gateway did not come up on 127.0.0.1:20200. \
             Try Start Gateway from the tray, or run `ulg start` in a terminal. \
             Details were written to the desktop log ({}).",
            log::path().display()
        ),
    );
}

pub fn set_zoom(app: &tauri::AppHandle, zoom: f64) {
    let zoom = zoom.clamp(0.5, 2.5);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_zoom(zoom);
    }
    let state = app.state::<AppState>();
    let mut inner = state.lock_inner();
    inner.persisted.zoom = zoom;
    recovery::save(app, &inner.persisted);
}

/// Mark the state file clean and stop a sidecar we own. Called on quit,
/// on update-install restart, and on app exit.
pub fn shutdown_cleanly(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let mut inner = state.lock_inner();
    inner.intentional_stop = true;
    if let Some(mut child) = inner.sidecar.take() {
        child.kill();
    }
    inner.persisted.sidecar_pid = None;
    inner.persisted.clean_shutdown = true;
    inner.persisted.crash_history = inner.latch.history.clone();
    recovery::save(app, &inner.persisted);
}

/// Guarantee a deserializable `plugins.updater` config before building.
///
/// ROOT CAUSE of the v0.3.0 "installed but does not launch" bug: the
/// committed tauri.conf.json has `"plugins": {}` and the release workflow
/// only injects `plugins.updater` for signed builds. But
/// tauri-plugin-updater's `Config` deserializer *requires* `pubkey`
/// (no serde default), and Tauri deserializes the plugin config during
/// `Builder::build()` — so every unsigned build failed plugin
/// initialization, hit `.expect(...)`, and aborted before any window
/// existed, silently on Windows (GUI subsystem, panic = abort).
///
/// Fix: if the updater config is missing or has no usable pubkey,
/// inject an empty-but-valid stub (`pubkey: ""`, no endpoints). The
/// plugin then initializes, and `app.updater()` returns its
/// `EmptyEndpoints` error, which the update commands already report as
/// "updater not configured in this build". Signed builds keep their
/// injected endpoint + pubkey untouched.
fn ensure_updater_config(context: &mut tauri::Context<tauri::Wry>) {
    let plugins = &mut context.config_mut().plugins.0;
    let usable = plugins
        .get("updater")
        .and_then(|v| v.get("pubkey"))
        .and_then(|v| v.as_str())
        .map(|k| !k.trim().is_empty())
        .unwrap_or(false);
    if usable {
        log::line("updater: signed config present (pubkey set)");
    } else {
        log::line(
            "updater: no usable plugins.updater.pubkey in config; \
             injecting empty stub so the app still launches \
             (updates disabled in this build)",
        );
        plugins.insert(
            "updater".to_string(),
            serde_json::json!({ "pubkey": "", "endpoints": [] }),
        );
    }
}

pub fn run() {
    // Log + panic hook first: if anything below fails, there is a file
    // to diagnose from instead of a silent disappearance.
    log::install_panic_hook();
    log::line(&format!(
        "starting Urmate Local Gateway desktop v{} pid={} os={} arch={} exe={:?} log={}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::current_exe().ok(),
        log::path().display(),
    ));

    let mut context = tauri::generate_context!();
    ensure_updater_config(&mut context);

    let built = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            log::line("second launch detected; showing existing main window");
            tray::show_main_window(app);
        }))
        .plugin(tauri_plugin_shell::init())
        // Updater config (endpoint + pubkey) is injected by the release
        // workflow from CI secrets; unsigned builds get the empty stub
        // from ensure_updater_config above and check_for_updates reports
        // "not configured" instead of the app failing to launch.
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
            commands::install_update,
            commands::tunl_status,
            commands::tunl_toggle
        ])
        .setup(|app| {
            log::line("setup: begin");
            // Show the window FIRST, before tray/state/sidecar work, so
            // the user always sees the app launch. Nothing in setup may
            // be fatal: a tray or state failure must not take the
            // window (and the whole app) down with it.
            tray::show_main_window(app.handle());
            splash(app.handle(), "Starting the local gateway on 127.0.0.1:20200…");
            if let Ok(dir) = app.path().app_config_dir() {
                log::line(&format!("setup: app_config_dir={}", dir.display()));
                let _ = std::fs::create_dir_all(&dir);
            }
            if let Ok(dir) = app.path().resource_dir() {
                log::line(&format!(
                    "setup: resource_dir={} dashboard_dist={} museai={} geminiweb={} chatgptweb={} claudeweb={} grokweb={} tunl={}",
                    dir.display(),
                    dir.join("dashboard/dist/index.html").is_file()
                        || dir.join("dashboard/index.html").is_file(),
                    dir.join("museai/museai_api.py").is_file(),
                    dir.join("geminiweb/gemini_web_api.py").is_file(),
                    dir.join("chatgptweb/chatgpt_web_api.py").is_file(),
                    dir.join("claudeweb/claude_web_api.py").is_file(),
                    dir.join("grokweb/grok_web_api.py").is_file(),
                    dir.join("services/tunl/tunl-sidecar.mjs").is_file()
                        || dir.join("tunl/tunl-sidecar.mjs").is_file(),
                ));
            }
            // Restore persisted recovery state (crash history, zoom).
            {
                let handle = app.handle().clone();
                if let Some(previous) = recovery::load(&handle) {
                    let state = handle.state::<AppState>();
                    let mut inner = state.lock_inner();
                    inner.latch = sidecar::latch_from_history(previous.crash_history.clone());
                    inner.persisted = recovery::DesktopState {
                        crash_history: previous.crash_history,
                        zoom: previous.zoom,
                        ..Default::default()
                    };
                    recovery::save(&handle, &inner.persisted);
                }
            }
            // Tray is optional: on Windows a tray-icon failure used to
            // propagate out of setup and abort the whole launch.
            match tray::build(app.handle()) {
                Ok(()) => log::line("setup: tray built"),
                Err(e) => log::line(&format!(
                    "setup: tray build FAILED (continuing without tray): {e}"
                )),
            }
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
            log::line("setup: done, background tasks spawned");
            Ok(())
        })
        .on_window_event(|window, event| {
            // Close = hide to tray; the gateway keeps serving clients.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(context);

    // Never panic on a build failure: record it in the log file (the
    // only place a GUI-subsystem Windows user can be pointed to) and
    // exit with a nonzero code.
    let app = match built {
        Ok(app) => {
            log::line("tauri app built; entering event loop");
            app
        }
        Err(e) => {
            log::line(&format!(
                "FATAL: error building Urmate Local Gateway desktop: {e}. \
                 Log file: {}",
                log::path().display()
            ));
            std::process::exit(1);
        }
    };

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            log::line("exit event; shutting down cleanly");
            shutdown_cleanly(app_handle);
        }
    });
}
