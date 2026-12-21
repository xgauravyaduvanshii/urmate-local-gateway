// Urmate Local Gateway desktop shell — MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Responsibilities: single instance, system tray, start-at-login toggle,
// supervising the `ulg` sidecar on 127.0.0.1:20200, and signed updates.
// The dashboard itself is the same Svelte app the gateway serves; the
// window points at the local gateway so desktop and browser stay identical.

mod commands;
mod sidecar;
mod tray;

use std::sync::Mutex;
use tauri::{Manager, WindowEvent};

pub struct AppState {
    pub sidecar: Mutex<Option<sidecar::SidecarHandle>>,
    pub gateway_url: String,
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(AppState {
            sidecar: Mutex::new(None),
            gateway_url: "http://127.0.0.1:20200".to_string(),
        })
        .invoke_handler(tauri::generate_handler![
            commands::gateway_status,
            commands::gateway_start,
            commands::gateway_stop,
            commands::autostart_enabled,
            commands::autostart_set,
            commands::check_for_updates
        ])
        .setup(|app| {
            tray::build(app.handle())?;
            // Attach to an already-running gateway if one answers; otherwise
            // start the bundled sidecar. Never kill a gateway we did not start.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if !sidecar::is_healthy().await {
                    match sidecar::start(&handle) {
                        Ok(child) => {
                            let state = handle.state::<AppState>();
                            *state.sidecar.lock().unwrap() = Some(child);
                        }
                        Err(e) => eprintln!("[ulg-desktop] sidecar start failed: {e}"),
                    }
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
        .run(tauri::generate_context!())
        .expect("error running Urmate Local Gateway desktop");
}
