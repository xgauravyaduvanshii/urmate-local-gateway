// Startup diagnostics log for the desktop shell.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Why this exists: the v0.3.0 Windows build died before opening a window
// and left no trace — release builds use `windows_subsystem = "windows"`,
// so every `eprintln!` went nowhere. This module appends timestamped
// lines to a log file in the per-user app data directory from the very
// first instruction of `run()`, before Tauri is even built, so a failed
// launch is always diagnosable after the fact:
//
//   Windows: %APPDATA%\tech.urmate.gateway\logs\desktop.log
//   macOS:   ~/Library/Application Support/tech.urmate.gateway/logs/desktop.log
//   Linux:   $XDG_DATA_HOME/tech.urmate.gateway/logs/desktop.log
//            (default ~/.local/share/tech.urmate.gateway/logs/desktop.log)
//
// If that directory cannot be created, it falls back to the system temp
// dir. Logging must never crash the app: every failure here is swallowed.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const IDENTIFIER: &str = "tech.urmate.gateway";
const MAX_LOG_BYTES: u64 = 1024 * 1024;

static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

fn data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(x) = std::env::var_os("XDG_DATA_HOME") {
            if !x.is_empty() {
                return Some(PathBuf::from(x));
            }
        }
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share"))
    }
}

/// Resolve (once) and return the log file path, creating its directory.
/// Rotates the previous log to `desktop.log.old` when it grows past 1 MiB
/// so the file the user is asked to send stays small and recent.
pub fn path() -> PathBuf {
    if let Ok(guard) = LOG_PATH.lock() {
        if let Some(p) = guard.as_ref() {
            return p.clone();
        }
    }
    let dir = data_dir()
        .map(|d| d.join(IDENTIFIER).join("logs"))
        .unwrap_or_else(|| std::env::temp_dir().join(IDENTIFIER).join("logs"));
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("desktop.log");
    if let Ok(meta) = std::fs::metadata(&file) {
        if meta.len() > MAX_LOG_BYTES {
            let _ = std::fs::rename(&file, dir.join("desktop.log.old"));
        }
    }
    if let Ok(mut guard) = LOG_PATH.lock() {
        *guard = Some(file.clone());
    }
    file
}

fn timestamp() -> String {
    // Seconds since epoch is enough to order events and correlate with
    // the gateway log; avoids a date/time dependency in the shell.
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

/// Append one line to the log file and mirror it to stderr (visible in
/// dev/terminal runs, harmless in GUI-subsystem release builds).
pub fn line(message: &str) {
    let text = format!("[{}] [ulg-desktop] {message}\n", timestamp());
    eprint!("{text}");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path())
    {
        let _ = f.write_all(text.as_bytes());
    }
}

/// Install a panic hook that records the panic (message + location) in
/// the log file before the default hook runs. Without this, a panic in a
/// GUI-subsystem Windows build is a silent disappearance.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        line(&format!("PANIC at {location}: {payload}"));
        previous(info);
    }));
}
