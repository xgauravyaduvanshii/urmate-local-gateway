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
///
/// A spawn failure is non-fatal by design: the caller records it in
/// `startup_error`, the splash shows it, and the window/tray stay alive
/// so the user can retry. Everything is logged to the desktop log file
/// (stderr is invisible in GUI-subsystem Windows builds).
pub fn start(app: &tauri::AppHandle) -> Result<SidecarHandle, String> {
    // externalBin sidecars land next to the app executable with the
    // target triple stripped (`ulg.exe` on Windows). Log what is
    // actually there so a missing/corrupt sidecar is obvious in the log.
    let mut bundled_node: Option<std::path::PathBuf> = None;
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let ulg = dir.join(if cfg!(windows) { "ulg.exe" } else { "ulg" });
            let helper = dir.join(if cfg!(windows) {
                "ulg-helper.exe"
            } else {
                "ulg-helper"
            });
            // Bundled Node.js runtime (externalBin "binaries/node"):
            // the tunl sidecar needs Node >= 20 and a clean Windows
            // machine has none — without this, Remote Link was dead
            // on arrival there.
            let node = dir.join(if cfg!(windows) { "node.exe" } else { "node" });
            crate::log::line(&format!(
                "sidecar check: {} exists={} ; {} exists={} ; {} exists={}",
                ulg.display(),
                ulg.is_file(),
                helper.display(),
                helper.is_file(),
                node.display(),
                node.is_file()
            ));
            if node.is_file() {
                bundled_node = Some(node);
            }
        }
    }
    let mut command = app
        .shell()
        .sidecar("ulg")
        .map_err(|e| format!("sidecar lookup failed: {e}"))?
        .args(["start", "--port", "20200"])
        .env("ULG_DESKTOP_SHELL", "1");
    // Point the gateway at the bundled Node runtime explicitly (it
    // also self-discovers node next to its own executable, but the
    // env var makes the wiring obvious in the log and immune to
    // install-layout changes). ULG_TUNL_DIR below points at the
    // bundled sidecar + vendored SDK resources, which the gateway
    // copies into its writable config home — it never runs or
    // npm-installs inside the (possibly read-only) install dir.
    if let Some(node) = &bundled_node {
        crate::log::line(&format!("sidecar env ULG_NODE={}", node.display()));
        command = command.env("ULG_NODE", node.to_string_lossy().into_owned());
    } else {
        crate::log::line(
            "sidecar env ULG_NODE: no bundled node runtime found; \
             gateway will fall back to node on PATH",
        );
    }
    // Point the gateway at bundled resources when they are shipped
    // (bundle.resources). Without these the installed gateway cannot
    // find dashboard/dist, museai/ or services/tunl next to itself and
    // serves its placeholder page instead of the dashboard.
    if let Ok(res) = app.path().resource_dir() {
        for (env, candidates) in [
            (
                "ULG_DASHBOARD_DIR",
                vec![res.join("dashboard/dist"), res.join("dashboard")],
            ),
            ("ULG_MUSEAI_DIR", vec![res.join("museai")]),
            ("ULG_GEMINIWEB_DIR", vec![res.join("geminiweb")]),
            ("ULG_CHATGPTWEB_DIR", vec![res.join("chatgptweb")]),
            ("ULG_CLAUDEWEB_DIR", vec![res.join("claudeweb")]),
            ("ULG_GROKWEB_DIR", vec![res.join("grokweb")]),
            (
                "ULG_TUNL_DIR",
                vec![res.join("services/tunl"), res.join("tunl")],
            ),
        ] {
            if let Some(dir) = candidates.into_iter().find(|d| d.is_dir()) {
                crate::log::line(&format!("sidecar env {env}={}", dir.display()));
                command = command.env(env, dir.to_string_lossy().into_owned());
            } else {
                crate::log::line(&format!(
                    "sidecar env {env}: no bundled resource dir found under {}",
                    res.display()
                ));
            }
        }
    }
    let (mut rx, child) = command
        .spawn()
        .map_err(|e| format!("sidecar spawn failed: {e}"))?;
    let pid = child.pid();
    crate::log::line(&format!("sidecar spawned pid={pid}"));

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(event) = rx.recv().await {
            match event {
                CommandEvent::Stdout(line) | CommandEvent::Stderr(line) => {
                    crate::log::line(&format!("[ulg sidecar] {}", String::from_utf8_lossy(&line).trim_end()));
                }
                CommandEvent::Error(err) => {
                    crate::log::line(&format!("[ulg sidecar] error: {err}"));
                }
                CommandEvent::Terminated(payload) => {
                    crate::log::line(&format!(
                        "[ulg sidecar] exited pid={pid} code={:?} signal={:?}",
                        payload.code, payload.signal
                    ));
                    on_sidecar_exit(&handle, payload.code).await;
                    break;
                }
                _ => {}
            }
        }
    });
    Ok(SidecarHandle { child: Some(child) })
}

async fn on_sidecar_exit(app: &tauri::AppHandle, code: Option<i32>) {
    let state = app.state::<AppState>();
    {
        let mut inner = state.lock_inner();
        inner.sidecar = None;
        inner.persisted.sidecar_pid = None;
        if inner.intentional_stop {
            inner.intentional_stop = false;
            inner.mode = Mode::Down;
            recovery::save(app, &inner.persisted);
            return;
        }
    }
    // Exit code 3 = port already in use: an existing gateway (or a
    // foreign/hung process) holds 20200. That is not a crash — do
    // not feed the latch or restart-loop. Re-probe robustly: attach
    // and navigate if it is our gateway, else surface the conflict.
    if recovery::is_port_conflict_exit(code) {
        crate::log::line("sidecar exit code 3 (port in use); re-probing instead of restarting");
        match gateway::probe().await {
            Probe::Ours(_) => {
                state.lock_inner().startup_error = None;
                set_mode(app, Mode::Attached);
                crate::navigate_when_ready(app).await;
            }
            Probe::Foreign | Probe::Unresponsive => {
                state.lock_inner().startup_error = Some(
                    "port 20200 is already in use by a process that is not answering \
                     as Urmate Local Gateway (it may be an older gateway that is hung); \
                     stop that process, then choose Start Gateway from the tray"
                        .to_string(),
                );
                set_mode(app, Mode::Foreign);
            }
            Probe::Down => {
                state.lock_inner().startup_error = Some(
                    "port 20200 was in use when the gateway tried to start; \
                     choose Start Gateway from the tray to retry"
                        .to_string(),
                );
                set_mode(app, Mode::Down);
            }
        }
        crate::tray::refresh(app).await;
        return;
    }
    // Unexpected exit: latch decides whether we may restart.
    let backoff = {
        let mut inner = state.lock_inner();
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
            crate::log::line(&format!("sidecar crashed; restarting in {secs}s"));
            crate::tray::refresh(app).await;
            tokio_sleep(secs).await;
            // Someone may have attached/started in the meantime.
            if gateway::is_healthy().await {
                set_mode(app, Mode::Attached);
                return;
            }
            match start(app) {
                Ok(child) => {
                    let mut inner = state.lock_inner();
                    inner.persisted.sidecar_pid = child.pid();
                    inner.sidecar = Some(child);
                    inner.mode = Mode::Managed;
                    recovery::save(app, &inner.persisted);
                }
                Err(e) => {
                    crate::log::line(&format!("sidecar restart failed: {e}"));
                    state.lock_inner().startup_error = Some(e);
                    set_mode(app, Mode::Down);
                }
            }
        }
        None => {
            crate::log::line("supervision latch open; not restarting sidecar");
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
    state.lock_inner().mode = mode;
}

/// Cold-start bootstrap: probe, decide, act. Called once from setup and
/// again on manual restart (with the latch reset by the caller).
pub async fn bootstrap(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let probe = gateway::probe().await;
    let previous = recovery::load(app);
    let decision = decide(&probe, previous.as_ref());
    crate::log::line(&format!("cold start: probe={probe:?} decision={decision:?}"));
    match decision {
        ColdStart::AttachExisting => {
            state.lock_inner().startup_error = None;
            set_mode(app, Mode::Attached);
        }
        ColdStart::ForeignProcess => {
            state.lock_inner().startup_error = Some(
                "port 20200 is already in use by a process that is not answering \
                 as Urmate Local Gateway (it may be an older gateway that is hung); \
                 stop that process, then choose Start Gateway from the tray"
                    .to_string(),
            );
            set_mode(app, Mode::Foreign);
        }
        ColdStart::StartSidecar | ColdStart::RecoverAfterCrash => {
            if decision == ColdStart::RecoverAfterCrash {
                crate::log::line("previous shell run did not shut down cleanly; recovering");
            }
            // A latched crash history from a previous run stays latched.
            let latched = {
                let inner = state.lock_inner();
                inner.latch.is_open(recovery::now_unix())
            };
            if latched {
                state.lock_inner().startup_error = Some(
                    "the gateway crashed repeatedly and automatic restart is paused".to_string(),
                );
                set_mode(app, Mode::Latched);
            } else {
                match start(app) {
                    Ok(child) => {
                        let mut inner = state.lock_inner();
                        inner.persisted.sidecar_pid = child.pid();
                        inner.sidecar = Some(child);
                        inner.mode = Mode::Managed;
                        inner.startup_error = None;
                        recovery::save(app, &inner.persisted);
                    }
                    Err(e) => {
                        crate::log::line(&format!("sidecar start failed: {e}"));
                        state.lock_inner().startup_error = Some(e);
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
        let mut inner = state.lock_inner();
        inner.latch.reset();
        inner.persisted.crash_history.clear();
        inner.intentional_stop = false;
        inner.startup_error = None;
        recovery::save(app, &inner.persisted);
    }
    let state = app.state::<AppState>();
    match gateway::probe().await {
        Probe::Ours(_) => {
            set_mode(app, Mode::Attached);
            crate::tray::refresh(app).await;
            crate::navigate_when_ready(app).await;
            return;
        }
        Probe::Foreign | Probe::Unresponsive => {
            state.lock_inner().startup_error = Some(
                "port 20200 is already in use by a process that is not answering \
                 as Urmate Local Gateway (it may be an older gateway that is hung); \
                 stop that process, then choose Start Gateway from the tray"
                    .to_string(),
            );
            set_mode(app, Mode::Foreign);
            crate::tray::refresh(app).await;
            crate::navigate_when_ready(app).await;
            return;
        }
        Probe::Down => {}
    }
    bootstrap(app).await;
}

/// Manual stop: only ever stops a sidecar this shell started.
pub fn manual_stop(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let mut inner = state.lock_inner();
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
