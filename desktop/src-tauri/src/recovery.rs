// Desktop recovery: cold-start decisions, ownership proof, supervision latch.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// On every launch the shell persists a small state file in the app config
// dir. On the next launch it combines that file with a live probe of
// 127.0.0.1:20200 to decide what to do — crucially, it never kills a
// gateway it did not start, and never fights a foreign process that
// happens to hold the port.

use crate::gateway::Probe;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopState {
    pub version: u32,
    /// PID of the desktop shell that wrote this file.
    pub pid: u32,
    /// PID of the sidecar this shell started, if any.
    pub sidecar_pid: Option<u32>,
    /// False while running; set true on a clean exit. A false value at
    /// cold start means the previous run crashed/was killed.
    pub clean_shutdown: bool,
    pub started_at_unix: u64,
    /// Sidecar crash timestamps (unix secs) feeding the supervision latch.
    #[serde(default)]
    pub crash_history: Vec<u64>,
    /// Persisted dashboard zoom factor (tray zoom menu).
    #[serde(default = "default_zoom")]
    pub zoom: f64,
}

fn default_zoom() -> f64 {
    1.0
}

impl Default for DesktopState {
    fn default() -> Self {
        DesktopState {
            version: 1,
            pid: std::process::id(),
            sidecar_pid: None,
            clean_shutdown: false,
            started_at_unix: now_unix(),
            crash_history: Vec::new(),
            zoom: 1.0,
        }
    }
}

pub fn state_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    use tauri::Manager;
    app.path()
        .app_config_dir()
        .ok()
        .map(|d| d.join("desktop-state.json"))
}

pub fn load(app: &tauri::AppHandle) -> Option<DesktopState> {
    let path = state_path(app)?;
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn save(app: &tauri::AppHandle, state: &DesktopState) {
    if let Some(path) = state_path(app) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(state) {
            // Write-then-rename so a crash mid-write can't corrupt the file.
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }
}

/// What the shell should do at cold start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColdStart {
    /// Our gateway already answers (started by the user, a service, or a
    /// previous shell). Attach; never kill it.
    AttachExisting,
    /// A foreign process holds 20200. Do not start a sidecar (it would
    /// fail to bind) and do not kill the foreign process; tell the user.
    ForeignProcess,
    /// Port is free: start the bundled sidecar.
    StartSidecar,
    /// Port is free but the previous shell run did not shut down cleanly
    /// (crash/kill). Start the sidecar and note the recovery; the crash
    /// history still feeds the latch so a crash loop stays latched.
    RecoverAfterCrash,
}

pub fn decide_cold_start(probe: &Probe, previous: Option<&DesktopState>) -> ColdStart {
    match probe {
        Probe::Ours(_) => ColdStart::AttachExisting,
        Probe::Foreign | Probe::Unresponsive => ColdStart::ForeignProcess,
        Probe::Down => match previous {
            Some(prev) if !prev.clean_shutdown && prev.pid != std::process::id() => {
                ColdStart::RecoverAfterCrash
            }
            _ => ColdStart::StartSidecar,
        },
    }
}

/// Sidecar exit code 3 = port-in-use / not-running (see the gateway
/// CLI's exit-code table). That is a conflict to surface/attach to,
/// never a crash: it must not feed the supervision latch.
pub fn is_port_conflict_exit(code: Option<i32>) -> bool {
    code == Some(3)
}

/// Supervision latch: at most `max_restarts` automatic sidecar restarts
/// inside a sliding window, exponential backoff (1s, 2s, 4s … cap 30s).
/// When the budget is spent the latch opens and the shell stops
/// restarting, surfacing the failure in the tray until the user acts
/// (manual restart resets the latch). Mirrors `ulg-helper`'s latch.
#[derive(Debug, Clone)]
pub struct RestartLatch {
    pub max_restarts: usize,
    pub window_secs: u64,
    pub history: Vec<u64>,
}

impl Default for RestartLatch {
    fn default() -> Self {
        RestartLatch {
            max_restarts: 5,
            window_secs: 600,
            history: Vec::new(),
        }
    }
}

impl RestartLatch {
    pub fn from_history(history: Vec<u64>) -> Self {
        RestartLatch {
            history,
            ..Default::default()
        }
    }

    /// Record a crash at `now`; returns backoff seconds before the next
    /// restart attempt, or `None` if the latch is open.
    pub fn record_crash(&mut self, now: u64) -> Option<u64> {
        self.history
            .retain(|&t| now.saturating_sub(t) < self.window_secs);
        if self.history.len() >= self.max_restarts {
            return None;
        }
        let attempt = self.history.len() as u32;
        self.history.push(now);
        Some((1u64 << attempt.min(5)).min(30))
    }

    pub fn is_open(&self, now: u64) -> bool {
        self.history
            .iter()
            .filter(|&&t| now.saturating_sub(t) < self.window_secs)
            .count()
            >= self.max_restarts
    }

    pub fn reset(&mut self) {
        self.history.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::Health;

    fn prev(clean: bool) -> DesktopState {
        DesktopState {
            pid: std::process::id() + 9999,
            clean_shutdown: clean,
            ..Default::default()
        }
    }

    #[test]
    fn cold_start_decisions() {
        let ours = Probe::Ours(Health {
            ok: Some(true),
            name: Some("Urmate Local Gateway".into()),
            owner: Some("Gaurav Kumar Yadav".into()),
            ..Default::default()
        });
        assert_eq!(decide_cold_start(&ours, None), ColdStart::AttachExisting);
        assert_eq!(
            decide_cold_start(&Probe::Foreign, Some(&prev(true))),
            ColdStart::ForeignProcess
        );
        assert_eq!(decide_cold_start(&Probe::Down, None), ColdStart::StartSidecar);
        assert_eq!(
            decide_cold_start(&Probe::Down, Some(&prev(true))),
            ColdStart::StartSidecar
        );
        assert_eq!(
            decide_cold_start(&Probe::Down, Some(&prev(false))),
            ColdStart::RecoverAfterCrash
        );
    }

    #[test]
    fn port_conflict_exit_is_not_a_crash() {
        assert!(is_port_conflict_exit(Some(3)));
        assert!(!is_port_conflict_exit(Some(1)));
        assert!(!is_port_conflict_exit(None));
        assert_eq!(
            decide_cold_start(&Probe::Unresponsive, None),
            ColdStart::ForeignProcess
        );
    }

    #[test]
    fn latch_backoff_and_budget() {
        let mut latch = RestartLatch::default();
        assert_eq!(latch.record_crash(1000), Some(1));
        assert_eq!(latch.record_crash(1002), Some(2));
        assert_eq!(latch.record_crash(1005), Some(4));
        assert_eq!(latch.record_crash(1010), Some(8));
        assert_eq!(latch.record_crash(1020), Some(16));
        assert_eq!(latch.record_crash(1040), None);
        assert!(latch.is_open(1040));
        latch.reset();
        assert_eq!(latch.record_crash(2000), Some(1));
    }

    #[test]
    fn state_roundtrip() {
        let state = DesktopState {
            sidecar_pid: Some(4242),
            crash_history: vec![100, 200],
            zoom: 1.25,
            ..Default::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        let back: DesktopState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.sidecar_pid, Some(4242));
        assert_eq!(back.crash_history, vec![100, 200]);
        assert_eq!(back.zoom, 1.25);
    }
}
