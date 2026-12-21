// System tray: status, open dashboard, start-at-login, quit.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt;

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Dashboard", true, None::<&str>)?;
    let status = MenuItem::with_id(app, "status", "Gateway: 127.0.0.1:20200", false, None::<&str>)?;
    let autostart_on = app.autolaunch().is_enabled().unwrap_or(false);
    let autostart = CheckMenuItem::with_id(
        app, "autostart", "Start at login", true, autostart_on, None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit (stops sidecar)", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &status, &sep, &autostart, &quit])?;

    TrayIconBuilder::with_id("main-tray")
        .tooltip("Urmate Local Gateway — 127.0.0.1:20200")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            "autostart" => {
                let launcher = app.autolaunch();
                if launcher.is_enabled().unwrap_or(false) {
                    let _ = launcher.disable();
                } else {
                    let _ = launcher.enable();
                }
            }
            "quit" => {
                // Dropping AppState kills only a sidecar we started.
                app.exit(0);
            }
            _ => {}
        })
        .build(app)?;
    Ok(())
}
