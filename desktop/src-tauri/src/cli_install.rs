// Desktop-owned `ulg` CLI command on PATH.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Installs a small shim that execs the bundled sidecar binary:
// - POSIX (macOS/Linux): `~/.local/bin/ulg` shell shim, mode 0755. If the
//   directory is not on PATH the status reports that so the UI can tell
//   the user the one line to add to their shell profile — the shell
//   never edits shell profiles itself.
// - Windows: `%LOCALAPPDATA%\UrmateGateway\bin\ulg.cmd`, that directory
//   appended to the *user* Path (HKCU\Environment, no admin needed), and
//   the directory ACL restricted to the current user via icacls.
//
// Ownership policy: a shim is only overwritten/removed if it carries our
// marker (or is a symlink to our binary). A foreign `ulg` is never
// clobbered; install fails with an explanation instead.

use serde::Serialize;
use std::path::PathBuf;

pub const SHIM_MARKER: &str = "urmate-local-gateway cli shim v1";

#[derive(Debug, Clone, Serialize)]
pub struct CliStatus {
    pub installed: bool,
    pub shim_path: Option<String>,
    pub target: Option<String>,
    pub on_path: bool,
    pub detail: String,
}

/// Locate the bundled `ulg` sidecar binary next to the desktop executable.
/// Tauri `externalBin` places it beside the exe on Linux/Windows and in
/// `Contents/MacOS` on macOS; `../Resources` is checked defensively, as
/// is the dev-tree `binaries/ulg-<triple>` layout.
pub fn sidecar_binary_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    let name = if cfg!(windows) { "ulg.exe" } else { "ulg" };
    let candidates = [
        dir.join(name),
        dir.join("../Resources").join(name),
        dir.join("binaries").join(name),
    ];
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }
    // Dev fallback: desktop/src-tauri/binaries/ulg-<target-triple>
    let dev_dir = dir.join("../../binaries");
    if let Ok(entries) = std::fs::read_dir(&dev_dir) {
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if file_name.starts_with("ulg-") && entry.path().is_file() {
                return Some(entry.path());
            }
        }
    }
    None
}

#[cfg(not(windows))]
mod posix {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    pub fn shim_dir() -> Option<PathBuf> {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin"))
    }

    pub fn shim_path() -> Option<PathBuf> {
        shim_dir().map(|d| d.join("ulg"))
    }

    fn is_ours(path: &PathBuf, target: &PathBuf) -> bool {
        if let Ok(link) = std::fs::read_link(path) {
            return &link == target;
        }
        std::fs::read_to_string(path)
            .map(|c| c.contains(SHIM_MARKER))
            .unwrap_or(false)
    }

    pub fn status() -> CliStatus {
        let target = sidecar_binary_path();
        let shim = shim_path();
        let installed = match (&shim, &target) {
            (Some(s), Some(t)) => s.exists() && is_ours(s, t),
            (Some(s), None) => {
                s.exists()
                    && std::fs::read_to_string(s)
                        .map(|c| c.contains(SHIM_MARKER))
                        .unwrap_or(false)
            }
            _ => false,
        };
        let on_path = shim_dir()
            .map(|d| {
                std::env::var_os("PATH")
                    .map(|p| std::env::split_paths(&p).any(|x| x == d))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        CliStatus {
            installed,
            shim_path: shim.map(|s| s.display().to_string()),
            target: target.map(|t| t.display().to_string()),
            on_path,
            detail: if installed && !on_path {
                "Installed, but ~/.local/bin is not on your PATH. Add: export PATH=\"$HOME/.local/bin:$PATH\"".into()
            } else if installed {
                "ulg is available on PATH".into()
            } else {
                "ulg CLI shim is not installed".into()
            },
        }
    }

    pub fn install() -> Result<CliStatus, String> {
        let target = sidecar_binary_path()
            .ok_or("bundled ulg sidecar binary not found next to the desktop app")?;
        let dir = shim_dir().ok_or("HOME is not set")?;
        let shim = dir.join("ulg");
        if shim.exists() && !is_ours(&shim, &target) {
            return Err(format!(
                "{} already exists and was not created by Urmate Local Gateway; refusing to overwrite it",
                shim.display()
            ));
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let _ = std::fs::remove_file(&shim);
        let script = format!(
            "#!/bin/sh\n# {SHIM_MARKER} — installed by Urmate Local Gateway desktop (urmate.tech)\nexec \"{}\" \"$@\"\n",
            target.display()
        );
        std::fs::write(&shim, script).map_err(|e| format!("write {}: {e}", shim.display()))?;
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("chmod {}: {e}", shim.display()))?;
        Ok(status())
    }

    pub fn uninstall() -> Result<CliStatus, String> {
        let target = sidecar_binary_path().unwrap_or_default();
        if let Some(shim) = shim_path() {
            if shim.exists() {
                if !is_ours(&shim, &target) {
                    return Err(format!(
                        "{} was not created by Urmate Local Gateway; refusing to remove it",
                        shim.display()
                    ));
                }
                std::fs::remove_file(&shim)
                    .map_err(|e| format!("remove {}: {e}", shim.display()))?;
            }
        }
        Ok(status())
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::process::Command;

    pub fn shim_dir() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join("UrmateGateway").join("bin"))
    }

    pub fn shim_path() -> Option<PathBuf> {
        shim_dir().map(|d| d.join("ulg.cmd"))
    }

    fn is_ours(path: &PathBuf) -> bool {
        std::fs::read_to_string(path)
            .map(|c| c.contains(SHIM_MARKER))
            .unwrap_or(false)
    }

    fn user_path() -> String {
        let out = Command::new("reg")
            .args(["query", "HKCU\\Environment", "/v", "Path"])
            .output();
        match out {
            Ok(o) => {
                let text = String::from_utf8_lossy(&o.stdout).into_owned();
                // "    Path    REG_EXPAND_SZ    C:\...;C:\..."
                for line in text.lines() {
                    if line.contains("REG_") {
                        if let Some((_, value)) = line.split_once("REG_EXPAND_SZ") {
                            return value.trim().to_string();
                        }
                        if let Some((_, value)) = line.split_once("REG_SZ") {
                            return value.trim().to_string();
                        }
                    }
                }
                String::new()
            }
            Err(_) => String::new(),
        }
    }

    fn set_user_path(value: &str) -> Result<(), String> {
        let status = Command::new("reg")
            .args([
                "add",
                "HKCU\\Environment",
                "/v",
                "Path",
                "/t",
                "REG_EXPAND_SZ",
                "/d",
                value,
                "/f",
            ])
            .status()
            .map_err(|e| format!("reg add: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err("reg add HKCU\\Environment Path failed".into())
        }
    }

    /// Restrict the shim directory to the current user (ACL policy):
    /// remove inherited ACLs, grant the user full control only.
    fn restrict_acl(dir: &PathBuf) {
        if let Ok(user) = std::env::var("USERNAME") {
            let _ = Command::new("icacls")
                .arg(dir)
                .args(["/inheritance:r", "/grant:r", &format!("{user}:(OI)(CI)F")])
                .status();
        }
    }

    pub fn status() -> CliStatus {
        let target = sidecar_binary_path();
        let shim = shim_path();
        let installed = shim.as_ref().map(|s| s.exists() && is_ours(s)).unwrap_or(false);
        let on_path = shim_dir()
            .map(|d| {
                user_path()
                    .split(';')
                    .any(|p| p.eq_ignore_ascii_case(&d.display().to_string()))
            })
            .unwrap_or(false);
        CliStatus {
            installed,
            shim_path: shim.map(|s| s.display().to_string()),
            target: target.map(|t| t.display().to_string()),
            on_path,
            detail: if installed {
                "ulg is available on PATH (new terminals pick it up)".into()
            } else {
                "ulg CLI shim is not installed".into()
            },
        }
    }

    pub fn install() -> Result<CliStatus, String> {
        let target = sidecar_binary_path()
            .ok_or("bundled ulg.exe sidecar binary not found next to the desktop app")?;
        let dir = shim_dir().ok_or("LOCALAPPDATA is not set")?;
        let shim = dir.join("ulg.cmd");
        if shim.exists() && !is_ours(&shim) {
            return Err(format!(
                "{} already exists and was not created by Urmate Local Gateway; refusing to overwrite it",
                shim.display()
            ));
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        restrict_acl(&dir);
        let script = format!(
            "@echo off\r\nrem {SHIM_MARKER} - installed by Urmate Local Gateway desktop (urmate.tech)\r\n\"{}\" %*\r\n",
            target.display()
        );
        std::fs::write(&shim, script).map_err(|e| format!("write {}: {e}", shim.display()))?;
        // Append the shim dir to the user Path if it is not already there.
        let dir_str = dir.display().to_string();
        let current = user_path();
        if !current
            .split(';')
            .any(|p| p.eq_ignore_ascii_case(&dir_str))
        {
            let updated = if current.is_empty() {
                dir_str
            } else {
                format!("{};{}", current.trim_end_matches(';'), dir_str)
            };
            set_user_path(&updated)?;
        }
        Ok(status())
    }

    pub fn uninstall() -> Result<CliStatus, String> {
        if let Some(shim) = shim_path() {
            if shim.exists() {
                if !is_ours(&shim) {
                    return Err(format!(
                        "{} was not created by Urmate Local Gateway; refusing to remove it",
                        shim.display()
                    ));
                }
                std::fs::remove_file(&shim)
                    .map_err(|e| format!("remove {}: {e}", shim.display()))?;
            }
        }
        if let Some(dir) = shim_dir() {
            let dir_str = dir.display().to_string();
            let current = user_path();
            let kept: Vec<&str> = current
                .split(';')
                .filter(|p| !p.eq_ignore_ascii_case(&dir_str))
                .collect();
            let _ = set_user_path(&kept.join(";"));
        }
        Ok(status())
    }
}

pub fn status() -> CliStatus {
    #[cfg(windows)]
    {
        windows_impl::status()
    }
    #[cfg(not(windows))]
    {
        posix::status()
    }
}

pub fn install() -> Result<CliStatus, String> {
    #[cfg(windows)]
    {
        windows_impl::install()
    }
    #[cfg(not(windows))]
    {
        posix::install()
    }
}

pub fn uninstall() -> Result<CliStatus, String> {
    #[cfg(windows)]
    {
        windows_impl::uninstall()
    }
    #[cfg(not(windows))]
    {
        posix::uninstall()
    }
}
