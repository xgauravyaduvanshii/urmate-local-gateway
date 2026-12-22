// Sidecar supervision for the bundled `ulg` binary (externalBin "binaries/ulg").
// MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Lifecycle rules:
// - Attach to an already-running gateway; never kill one we did not start.
// - A sidecar we started is supervised: unexpected exit feeds the
//   recovery latch and restarts with exponential backoff until the
//   latch opens (crash loop), then the tray surfaces the failure.
// - Intentional stop (tray/command/quit/update) never triggers a restart.

use crate::gateway::{self, Probe};
use crate::recovery::{self, ColdStart, RestartLatch};
use crate::AppState;
use std::sync::atomic::Ordering;
use tauri::Manager;
use tauri_plugin_shell::process::{CommandChild, CommandEvent};
use tauri_plugin_shell::ShellExt;

pub struct SidecarHandle {
    child: Option<CommandChild>,
}

impl SidecarHandle {
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(|c| c.pid())
    }
    pub fn kill(&mut self) {
        if let Some(child) = self.child.take() {
            let _ = child.kill();
        }
    }
}

impl Drop for SidecarHandle {
    fn drop(&mut self) {
        self.kill();
    }
}

/// How the gateway is currently provided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Not running; nothing started yet.
    Down,
    /// External gateway attached (not ours to kill).
    Attached,
    /// Bundled sidecar started and supervised by this shell.
    Managed,
    /// Foreign process holds the port.
    Foreign,
    /// Crash-loop latch open; waiting for the user.
    Latched,
}

/// Spawn the bundled sidecar and wire its exit into the supervision latch.
pub fn start(app: &tauri::AppHandle) -> Result<SidecarHandle, String> {
    let (mut rx, child) = app
        .shell()
        .sidecar("ulg")
        .map_err(|e| format!("sidecar lookup failed: {e}"))?
        .args(["start", "--port", "20200"])
        .env("ULG_DESKTOP_SHELL", "1")
        .spawn()
        .map_err(|e| format!("sidecar spawn failed: {e}"))?;
    let pid = child.pid();

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(event) = rx.recv().await {
            match event {
                CommandEvent::Stdout(line) | CommandEvent::Stderr(line) => {
                    eprintln!("[ulg sidecar] {}", String::from_utf8_lossy(&line).trim_end());
                }
                CommandEvent::Error(err) => {
                    eprintln!("[ulg sidecar] error: {err}");
                }
                CommandEvent::Terminated(payload) => {
                    eprintln!(
                        "[ulg sidecar] exited pid={pid} code={:?} signal={:?}",
                        payload.code, payload.signal
                    );
                    on_sidecar_exit(&handle).await;
                    break;
                }
                _ => {}
            }
        }
    });
    Ok(SidecarHandle { child: Some(child) })
}

async fn on_sidecar_exit(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    {
        let mut inner = state.inner.lock().unwrap();
        inner.sidecar = None;
        inner.persisted.sidecar_pid = None;
        if inner.intentional_stop {
            inner.intentional_stop = false;
            inner.mode = Mode::Down;
            recovery::save(app, &inner.persisted);
            return;
        }
    }
    // Unexpected exit: latch decides whether we may restart.
    let backoff = {
        let mut inner = state.inner.lock().unwrap();
        let result = inner.latch.record_crash(recovery::now_unix());
        inner.persisted.crash_history = inner.latch.history.clone();
        if result.is_none() {
            inner.mode = Mode::Latched;
        }
        recovery::save(app, &inner.persisted);
        result
    };
    match backoff {
        Some(secs) => {
            eprintln!("[ulg-desktop] sidecar crashed; restarting in {secs}s");
            crate::tray::refresh(app).await;
            tokio_sleep(secs).await;
            // Someone may have attached/started in the meantime.
            if gateway::is_healthy().await {
                set_mode(app, Mode::Attached);
                return;
            }
            match start(app) {
                Ok(child) => {
                    let mut inner = state.inner.lock().unwrap();
                    inner.persisted.sidecar_pid = child.pid();
                    inner.sidecar = Some(child);
                    inner.mode = Mode::Managed;
                    recovery::save(app, &inner.persisted);
                }
                Err(e) => {
                    eprintln!("[ulg-desktop] sidecar restart failed: {e}");
                    set_mode(app, Mode::Down);
                }
            }
        }
        None => {
            eprintln!("[ulg-desktop] supervision latch open; not restarting sidecar");
        }
    }
    crate::tray::refresh(app).await;
}

async fn tokio_sleep(secs: u64) {
    // Avoid a direct tokio dependency: tauri's async runtime is tokio.
    tauri::async_runtime::spawn_blocking(move || {
        std::thread::sleep(std::time::Duration::from_secs(secs));
    })
    .await
    .ok();
}

pub fn set_mode(app: &tauri::AppHandle, mode: Mode) {
    let state = app.state::<AppState>();
    state.inner.lock().unwrap().mode = mode;
}

/// Cold-start bootstrap: probe, decide, act. Called once from setup and
/// again on manual restart (with the latch reset by the caller).
pub async fn bootstrap(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let probe = gateway::probe().await;
    let previous = recovery::load(app);
    let decision = decide(&probe, previous.as_ref());
    eprintln!("[ulg-desktop] cold start: probe={probe:?} decision={decision:?}");
    match decision {
        ColdStart::AttachExisting => set_mode(app, Mode::Attached),
        ColdStart::ForeignProcess => set_mode(app, Mode::Foreign),
        ColdStart::StartSidecar | ColdStart::RecoverAfterCrash => {
            if decision == ColdStart::RecoverAfterCrash {
                eprintln!("[ulg-desktop] previous shell run did not shut down cleanly; recovering");
            }
            // A latched crash history from a previous run stays latched.
            let latched = {
                let inner = state.inner.lock().unwrap();
                inner.latch.is_open(recovery::now_unix())
            };
            if latched {
                set_mode(app, Mode::Latched);
            } else {
                match start(app) {
                    Ok(child) => {
                        let mut inner = state.inner.lock().unwrap();
                        inner.persisted.sidecar_pid = child.pid();
                        inner.sidecar = Some(child);
                        inner.mode = Mode::Managed;
                        recovery::save(app, &inner.persisted);
                    }
                    Err(e) => {
                        eprintln!("[ulg-desktop] sidecar start failed: {e}");
                        set_mode(app, Mode::Down);
                    }
                }
            }
        }
    }
    state.bootstrapped.store(true, Ordering::SeqCst);
    crate::tray::refresh(app).await;
}

fn decide(probe: &Probe, previous: Option<&recovery::DesktopState>) -> ColdStart {
    recovery::decide_cold_start(probe, previous)
}

/// Manual start (tray/command): resets the latch, then bootstraps.
pub async fn manual_start(app: &tauri::AppHandle) {
    {
        let state = app.state::<AppState>();
        let mut inner = state.inner.lock().unwrap();
        inner.latch.reset();
        inner.persisted.crash_history.clear();
        inner.intentional_stop = false;
        recovery::save(app, &inner.persisted);
    }
    if gateway::is_healthy().await {
        set_mode(app, Mode::Attached);
        crate::tray::refresh(app).await;
        return;
    }
    bootstrap(app).await;
}

/// Manual stop: only ever stops a sidecar this shell started.
pub fn manual_stop(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let mut inner = state.inner.lock().unwrap();
    inner.intentional_stop = true;
    if let Some(mut child) = inner.sidecar.take() {
        child.kill();
    }
    inner.persisted.sidecar_pid = None;
    inner.mode = Mode::Down;
    recovery::save(app, &inner.persisted);
}

pub fn latch_from_history(history: Vec<u64>) -> RestartLatch {
    RestartLatch::from_history(history)
}
