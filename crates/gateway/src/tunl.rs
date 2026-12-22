//! Built-in tunl tunnel — one-click public URL for the gateway.
//!
//! Users do not install or configure anything by hand: the gateway embeds
//! a small Node sidecar (`services/tunl/tunl-sidecar.mjs`, bundled into
//! this binary with `include_str!`), materializes it under
//! `~/.urmate-gateway/tunl/sidecar/` (always an absolute, writable path —
//! never the install/resource directory), and supervises the sidecar
//! process exactly like the MuseAI sidecar (see `museai.rs`).
//!
//! Desktop builds ship everything needed, so first start works offline
//! on a machine with no Node.js: a Node.js runtime binary sits next to
//! the gateway executable (`node`/`node.exe`, Tauri `externalBin`) and
//! the `@urmatetech/tunl-sdk` `node_modules` tree is bundled as a
//! resource (`ULG_TUNL_DIR` points at it; it is *copied* into the
//! writable runtime directory, never executed or `npm install`ed in
//! place — the install dir may be read-only, e.g. MSI/Program Files).
//! Plain CLI builds without the bundle fall back to `node`/`npm` on
//! PATH and a one-time `npm install` into the runtime directory.
//!
//! Failure handling: the sidecar's stdout protocol *and* stderr are
//! captured (stderr tail is kept in state, appended to `tunl.log`, and
//! exposed as `logTail` in the status payload), so the dashboard shows
//! the real error instead of a bare "sidecar exited (exit code: 1)".
//! Transient failures (network, early exit) auto-retry with capped
//! backoff; non-retryable ones (missing/rejected token, missing Node)
//! stop immediately with an actionable message.
//!
//! Verified `@urmatetech/tunl-sdk@0.1.0` API (npm registry metadata +
//! package README, checked 22 Dec 2026):
//!   `startTunnel({ port, subdomain?, name?, cwd?, localHost?, log? })`
//!   resolves to `{ publicUrl, tunnelId, stop() }`;
//!   `withTunnel(fn, options)` is the scoped variant.
//! There is **no `token` option**: the SDK resolves its token from
//! `process.env.TUNNEL_TOKEN`, then `TUNNEL_TOKEN` in `<cwd>/.env.local`,
//! then the tunl CLI config, and otherwise starts an interactive
//! device-code login. The gateway therefore passes the token to the
//! sidecar through the child environment only (never argv, never logs,
//! never an API response) and refuses to start without one, so the
//! sidecar can never block on an interactive login nobody can see.
//! Requires Node.js >= 20 (the SDK's `engines` field).
//!
//! The subdomain is generated once (`urmate-gateway-<6 hex>`), persisted,
//! and reused on every start/restart, so the public URL
//! `https://<subdomain>.tunl.cloud` is stable across restarts — the
//! atomic same-URL property: a crash restart reconnects under the exact
//! same subdomain (brief reconnect gap, identical URL).
//!
//! Token storage: `~/.urmate-gateway/tunl/config.json`, mode 0600 on
//! Unix (directory 0700). `TUNNEL_TOKEN` in the gateway environment is
//! honoured when no token is stored.
//!
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::server::{error_response, json_response, parse_body, AppState};
use crate::util::{now_iso, random_hex};

const SIDECAR_MJS: &str = include_str!("../../../services/tunl/tunl-sidecar.mjs");
const SIDECAR_PACKAGE_JSON: &str = include_str!("../../../services/tunl/package.json");
pub const SDK_PACKAGE: &str = "@urmatetech/tunl-sdk";
pub const SDK_VERSION: &str = "0.1.0";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(240);
/// Automatic retries after a transient start failure / crash, with the
/// backoff schedule below (seconds). Manual start resets the counter.
const MAX_RETRIES: u32 = 5;
const RETRY_BACKOFF_SECS: [u64; 5] = [2, 5, 15, 30, 60];
/// Sidecar exit code for "token rejected by the edge" (see the sidecar
/// script): retrying cannot fix it, the user must paste a valid token.
const EXIT_TOKEN_REJECTED: i32 = 3;

// ---------------------------------------------------------------- config

#[derive(Clone, Default)]
pub struct TunlConfig {
    pub token: String,
    pub subdomain: String,
    pub auto_start: bool,
}

fn tunl_dir(home: &Path) -> PathBuf {
    // Always absolute: this path is handed to the sidecar child as
    // TUNL_CWD while the child's working directory is the sidecar
    // runtime dir. A relative path (the old Windows fallback when HOME
    // was unset) resolved to a different place in the child and the
    // SDK died writing `.env.local` there (ENOENT, exit code 1).
    crate::config::absolutize(home.join("tunl"))
}
fn config_path(home: &Path) -> PathBuf {
    tunl_dir(home).join("config.json")
}
fn log_path(home: &Path) -> PathBuf {
    tunl_dir(home).join("tunl.log")
}

/// Writable runtime directory holding the materialized sidecar
/// (script + node_modules). Always under the config home — never the
/// install/resource directory, which may be read-only.
fn sidecar_dir(home: &Path) -> PathBuf {
    tunl_dir(home).join("sidecar")
}

/// Bundled sidecar resources shipped with the desktop app
/// (`ULG_TUNL_DIR`, set by the Tauri shell to `<resources>/services/tunl`).
/// This is a *source* to copy from (script + vendored `node_modules`),
/// never a directory to run or `npm install` in.
fn bundled_tunl_dir() -> Option<PathBuf> {
    std::env::var("ULG_TUNL_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
        .map(|d| crate::config::absolutize(PathBuf::from(d.trim())))
        .filter(|d| d.join("tunl-sidecar.mjs").is_file())
}

/// True when the desktop bundle carries the vendored SDK, so no
/// `npm install` (and no network) is needed on first start.
fn sdk_bundled() -> bool {
    bundled_tunl_dir()
        .map(|d| {
            d.join("node_modules")
                .join("@urmatetech")
                .join("tunl-sdk")
                .join("package.json")
                .is_file()
        })
        .unwrap_or(false)
}

fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Write a file that may hold secrets: owner-only (0600) on Unix.
fn write_private(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    std::fs::write(path, contents).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn load_config(home: &Path) -> TunlConfig {
    let raw = std::fs::read_to_string(config_path(home)).unwrap_or_default();
    let v: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    TunlConfig {
        token: v.get("token").and_then(|x| x.as_str()).unwrap_or("").trim().to_string(),
        subdomain: v
            .get("subdomain")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_lowercase(),
        auto_start: v.get("autoStart").and_then(|x| x.as_bool()).unwrap_or(false),
    }
}

pub fn save_config(home: &Path, cfg: &TunlConfig) -> Result<(), String> {
    let body = json!({
        "token": cfg.token,
        "subdomain": cfg.subdomain,
        "autoStart": cfg.auto_start,
    });
    write_private(&config_path(home), &body.to_string())
}

/// DNS-label-safe subdomain: lowercase letters, digits, inner hyphens.
pub fn validate_subdomain(raw: &str) -> Result<String, String> {
    let s = raw.trim().to_lowercase();
    if s.is_empty() {
        return Ok(String::new());
    }
    if s.len() > 63
        || !s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || s.starts_with('-')
        || s.ends_with('-')
    {
        return Err(
            "Subdomain must be 1-63 characters of lowercase letters, digits and \
             hyphens, and must not start or end with a hyphen."
                .to_string(),
        );
    }
    Ok(s)
}

/// Stable per-install subdomain, generated once and then persisted, so
/// every restart reconnects at the identical public URL.
pub fn generate_subdomain() -> String {
    format!("urmate-gateway-{}", random_hex(3))
}

/// (token, source) — stored token wins, then $TUNNEL_TOKEN. The token
/// value itself is only ever handed to the sidecar child environment.
fn resolve_token(cfg: &TunlConfig) -> (String, &'static str) {
    if !cfg.token.is_empty() {
        return (cfg.token.clone(), "stored");
    }
    match std::env::var("TUNNEL_TOKEN") {
        Ok(v) if !v.trim().is_empty() => (v.trim().to_string(), "env"),
        _ => (String::new(), "none"),
    }
}

/// Saved tunl CLI login (`tunl login`) on this machine: config file
/// exists with a token entry. We only check presence/key names — the
/// value is never read into logs/responses; the SDK itself resolves
/// it from the CLI config when no TUNNEL_TOKEN is supplied.
fn cli_login_available() -> bool {
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else { return false };
    let path = PathBuf::from(home).join(".urmate-tunnel").join("config.json");
    let Ok(raw) = std::fs::read_to_string(path) else { return false };
    serde_json::from_str::<Value>(&raw).map(|v| v.get("token").and_then(|t| t.as_str()).map(|t| !t.is_empty()).unwrap_or(false)).unwrap_or(false)
}

fn effective_subdomain(cfg: &TunlConfig) -> String {
    if !cfg.subdomain.is_empty() {
        return cfg.subdomain.clone();
    }
    std::env::var("TUNL_SUBDOMAIN")
        .ok()
        .and_then(|v| validate_subdomain(&v).ok())
        .unwrap_or_default()
}

/// Apply a {token?, subdomain?, autoStart?, clearToken?} body to a config.
/// Returns true when token/subdomain changed (a running tunnel must
/// restart to pick the change up).
fn apply_config_body(cfg: &mut TunlConfig, body: &Value) -> Result<bool, String> {
    let mut identity_changed = false;
    if body.get("clearToken").and_then(|v| v.as_bool()) == Some(true) {
        if !cfg.token.is_empty() {
            identity_changed = true;
        }
        cfg.token.clear();
    }
    if let Some(token) = body.get("token").and_then(|v| v.as_str()) {
        let token = token.trim();
        if token.len() > 512 || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("Token looks invalid (too long, or contains whitespace).".to_string());
        }
        if token != cfg.token {
            identity_changed = true;
            cfg.token = token.to_string();
        }
    }
    if let Some(sub) = body.get("subdomain").and_then(|v| v.as_str()) {
        let sub = validate_subdomain(sub)?;
        if sub != cfg.subdomain {
            identity_changed = true;
            cfg.subdomain = sub;
        }
    }
    if let Some(auto) = body.get("autoStart").and_then(|v| v.as_bool()) {
        cfg.auto_start = auto;
    }
    Ok(identity_changed)
}

// ----------------------------------------------------------------- state

#[derive(Default)]
struct TunlState {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    /// stopped | installing | starting | running | restarting | error
    phase: String,
    url: Option<String>,
    tunnel_id: Option<String>,
    subdomain: String,
    started_at: Option<String>,
    last_error: Option<String>,
    restarts: u32,
    /// Consecutive failed start attempts since the last ready/manual
    /// start; drives the retry backoff and the MAX_RETRIES cap.
    attempts: u32,
    /// Last stderr lines from the sidecar (redacted), newest last.
    /// Surfaced as `logTail` so the real failure is visible in the UI.
    stderr_tail: Vec<String>,
    /// Exit status of the most recent sidecar process, e.g. "exit code: 1".
    exit_status: Option<String>,
    /// True once the stdout reader thread hit EOF for the current
    /// child; lets start-up wait for the real error event instead of
    /// racing it and reporting a generic "sidecar exited".
    reader_done: bool,
    /// True while the user wants the tunnel up; the supervisor restarts
    /// a crashed sidecar (same subdomain) while this holds.
    want_running: bool,
    port: u16,
    verified: bool,
    verified_at: Option<String>,
    verify_error: Option<String>,
}

fn state() -> &'static Mutex<TunlState> {
    static STATE: OnceLock<Mutex<TunlState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(TunlState {
            phase: "stopped".to_string(),
            ..Default::default()
        })
    })
}

fn lock() -> std::sync::MutexGuard<'static, TunlState> {
    state().lock().expect("tunl lock")
}

/// (running, pid); reaps the child handle if the sidecar has exited.
fn child_status() -> (bool, Option<u32>) {
    let mut st = lock();
    match st.child.as_mut() {
        Some(child) => match child.try_wait() {
            Ok(Some(status)) => {
                st.child = None;
                st.stdin = None;
                st.url = None;
                st.verified = false;
                st.tunnel_id = None;
                st.started_at = None;
                // Record the status only — do NOT stamp a generic
                // last_error here. The reader thread may still deliver
                // the sidecar's real error event a moment later, and
                // the generic message used to win that race and hide
                // the actual cause from the dashboard.
                st.exit_status = Some(status.to_string());
                if st.phase == "running" || st.phase == "starting" {
                    st.phase = if st.want_running { "restarting" } else { "stopped" }.to_string();
                }
                (false, None)
            }
            Ok(None) => (true, Some(child.id())),
            Err(_) => (false, None),
        },
        None => (false, None),
    }
}

// ------------------------------------------------------------- node / npm

/// Node.js binary resolution, in order:
/// 1. `$ULG_NODE` (explicit override, set by the desktop shell),
/// 2. a bundled runtime next to this executable (`node`/`node.exe`,
///    shipped as a Tauri `externalBin` in desktop builds — this is
///    what makes Remote Link work on a clean Windows machine with no
///    Node.js installed),
/// 3. `node` on PATH (CLI builds).
fn resolve_node_bin() -> PathBuf {
    if let Ok(v) = std::env::var("ULG_NODE") {
        if !v.trim().is_empty() {
            return crate::config::absolutize(PathBuf::from(v.trim()));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join(if cfg!(windows) { "node.exe" } else { "node" });
            if bundled.is_file() {
                return bundled;
            }
        }
    }
    PathBuf::from("node")
}

fn node_bin() -> PathBuf {
    static CACHE: OnceLock<PathBuf> = OnceLock::new();
    CACHE.get_or_init(resolve_node_bin).clone()
}

/// True when the resolved Node is the bundled runtime (not PATH).
fn node_bundled() -> bool {
    node_bin().is_absolute()
}

fn npm_bin() -> PathBuf {
    if let Ok(v) = std::env::var("ULG_NPM") {
        if !v.trim().is_empty() {
            return crate::config::absolutize(PathBuf::from(v.trim()));
        }
    }
    // npm shipped beside a real Node installation (the bundled runtime
    // is a bare binary with no npm — but bundled builds also vendor
    // the SDK, so npm is only a CLI-build fallback).
    let node = node_bin();
    if let Some(dir) = node.parent() {
        let beside = dir.join(if cfg!(windows) { "npm.cmd" } else { "npm" });
        if beside.is_file() {
            return beside;
        }
    }
    PathBuf::from(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

/// Suppress the console window Windows would otherwise flash for every
/// child process spawned by the GUI-subsystem desktop build.
fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn tool_version(bin: &Path) -> Option<String> {
    let mut cmd = Command::new(bin);
    let out = no_window(&mut cmd).arg("--version").stdin(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().trim_start_matches('v').to_string();
    if v.is_empty() { None } else { Some(v) }
}

/// Cached: status is polled by the dashboard and tray.
fn node_version() -> Option<String> {
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE.get_or_init(|| tool_version(&node_bin())).clone()
}
fn npm_available() -> bool {
    static CACHE: OnceLock<bool> = OnceLock::new();
    *CACHE.get_or_init(|| tool_version(&npm_bin()).is_some())
}

pub fn node_major(version: &str) -> Option<u32> {
    version.trim().trim_start_matches('v').split('.').next()?.parse().ok()
}

/// Node >= 20 is required by @urmatetech/tunl-sdk's engines field.
fn node_available() -> bool {
    node_version().as_deref().and_then(node_major).map(|m| m >= 20).unwrap_or(false)
}

fn node_error() -> String {
    match node_version() {
        Some(v) => format!(
            "Node.js {v} is too old for the built-in tunl tunnel (needs Node.js 20 or newer). \
             Install a current Node.js, or point ULG_NODE at one, then try again."
        ),
        None => "Node.js was not found, so the built-in tunl tunnel cannot start. \
                 Desktop builds bundle a Node.js runtime — if you are running the \
                 plain CLI build, install Node.js 20 or newer (which includes npm) \
                 or point ULG_NODE / ULG_NPM at your installation, then try again."
            .to_string(),
    }
}

fn sdk_package_json(dir: &Path) -> PathBuf {
    dir.join("node_modules")
        .join("@urmatetech")
        .join("tunl-sdk")
        .join("package.json")
}

fn installed(home: &Path) -> bool {
    sdk_package_json(&sidecar_dir(home)).is_file()
}

/// Version of the SDK present in a sidecar directory, if any.
fn installed_sdk_version(dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(sdk_package_json(dir)).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    v.get("version").and_then(|x| x.as_str()).map(|s| s.to_string())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    for entry in std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if kind.is_file() {
            std::fs::copy(&from, &to)
                .map_err(|e| format!("copy {} -> {}: {e}", from.display(), to.display()))?;
        }
        // Symlinks are not expected in the vendored tree; skip them
        // rather than following links out of the bundle.
    }
    Ok(())
}

/// Materialize the sidecar into the writable runtime directory under
/// the config home: embedded script + package.json, plus the vendored
/// `node_modules` copied from the desktop bundle when present (so no
/// npm/network is needed). The bundle/resource directory itself is
/// never written to or executed from.
fn materialize_sidecar(home: &Path) -> Result<PathBuf, String> {
    let dir = sidecar_dir(home);
    ensure_private_dir(&tunl_dir(home))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (name, contents) in [
        ("tunl-sidecar.mjs", SIDECAR_MJS),
        ("package.json", SIDECAR_PACKAGE_JSON),
    ] {
        let path = dir.join(name);
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        if current != contents {
            std::fs::write(&path, contents).map_err(|e| e.to_string())?;
        }
    }
    if installed_sdk_version(&dir).as_deref() != Some(SDK_VERSION) {
        if let Some(bundled) = bundled_tunl_dir() {
            let src_modules = bundled.join("node_modules");
            if src_modules.is_dir() {
                append_log(
                    home,
                    &format!(
                        "Copying bundled {SDK_PACKAGE}@{SDK_VERSION} from {} into {}",
                        bundled.display(),
                        dir.display()
                    ),
                );
                // Replace any stale/partial tree so versions never mix.
                let dst_modules = dir.join("node_modules");
                if dst_modules.exists() {
                    std::fs::remove_dir_all(&dst_modules).map_err(|e| e.to_string())?;
                }
                copy_dir_recursive(&src_modules, &dst_modules)?;
            }
        }
    }
    Ok(dir)
}

fn append_log(home: &Path, line: &str) {
    // Serialized: stdout reader, stderr reader, supervisor and start
    // path all log concurrently and used to interleave mid-line.
    static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = LOG_LOCK.get_or_init(|| Mutex::new(())).lock();
    let _ = ensure_private_dir(&tunl_dir(home));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_path(home)) {
        let _ = writeln!(f, "[{}] {}", now_iso(), line);
    }
}

/// Strip the token (and token-shaped values) out of anything logged or
/// surfaced through the API.
pub fn redact(text: &str, token: &str) -> String {
    let mut out = text.to_string();
    if !token.is_empty() {
        out = out.replace(token, "[redacted]");
    }
    // TUNNEL_TOKEN=<value> anywhere in a log line.
    if let Some(idx) = out.find("TUNNEL_TOKEN=") {
        let tail_start = idx + "TUNNEL_TOKEN=".len();
        let tail_end = out[tail_start..]
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .map(|i| tail_start + i)
            .unwrap_or(out.len());
        out.replace_range(tail_start..tail_end, "[redacted]");
    }
    out
}

// -------------------------------------------------------------- lifecycle

fn install_dependencies(home: &Path, dir: &Path) -> Result<(), String> {
    {
        let mut st = lock();
        st.phase = "installing".to_string();
    }
    append_log(home, "Installing @urmatetech/tunl-sdk (first start)…");
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path(home))
        .map_err(|e| e.to_string())?;
    let log_err = log.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(npm_bin());
    let mut child = no_window(&mut cmd)
        .args(["install", "--omit=dev", "--no-audit", "--no-fund", "--loglevel=error"])
        .current_dir(dir)
        .env_remove("TUNNEL_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .spawn()
        .map_err(|e| {
            format!(
                "Could not run npm ({}) to install the tunl SDK into {}: {e}. \
                 Desktop builds bundle the SDK and need no npm; for the CLI \
                 build install Node.js 20+ (includes npm) or set ULG_NPM, \
                 then try again. Details: {}",
                npm_bin().display(),
                dir.display(),
                log_path(home).display()
            )
        })?;
    let deadline = Instant::now() + INSTALL_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                return Err(format!(
                    "npm install of @urmatetech/tunl-sdk failed ({status}). \
                     Check your network connection and see {} for details.",
                    log_path(home).display()
                ));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "npm install of @urmatetech/tunl-sdk timed out after {}s. See {}.",
                        INSTALL_TIMEOUT.as_secs(),
                        log_path(home).display()
                    ));
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(e) => return Err(format!("npm install failed: {e}")),
        }
    }
}

/// Reader thread: consumes the sidecar's JSON-lines stdout protocol.
fn spawn_reader(home: PathBuf, stdout: std::process::ChildStdout, token: String) {
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let line = redact(line.trim(), &token);
            if line.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                append_log(&home, &line);
                continue;
            };
            match v.get("event").and_then(|e| e.as_str()).unwrap_or("") {
                "ready" => {
                    let url = v
                        .get("publicUrl")
                        .and_then(|u| u.as_str())
                        .filter(|u| !u.is_empty())
                        .map(|u| u.to_string());
                    let mut st = lock();
                    if url.is_none() && !st.subdomain.is_empty() {
                        st.url = Some(format!("https://{}.tunl.cloud", st.subdomain));
                    } else {
                        st.url = url;
                    }
                    st.tunnel_id = v
                        .get("tunnelId")
                        .and_then(|t| t.as_str())
                        .map(|t| t.to_string());
                    st.phase = "running".to_string();
                    st.verified = false;
                    st.verified_at = None;
                    st.verify_error = None;
                    st.last_error = None;
                    st.attempts = 0;
                    st.exit_status = None;
                    let shown = st.url.clone().unwrap_or_default();
                    drop(st);
                    append_log(&home, &format!("Tunnel ready: {shown}"));
                    spawn_verify(home.clone(), shown);
                }
                "error" => {
                    let msg = v
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("tunl sidecar error")
                        .to_string();
                    {
                        let mut st = lock();
                        st.last_error = Some(msg.clone());
                        if st.phase != "running" {
                            st.phase = "error".to_string();
                        }
                    }
                    append_log(&home, &format!("Error: {msg}"));
                }
                "log" => {
                    if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
                        append_log(&home, msg);
                    }
                }
                "stopped" => append_log(&home, "Tunnel stopped."),
                _ => append_log(&home, &line),
            }
        }
        // EOF: the sidecar's stdout is closed. Start-up waits on this
        // (briefly) so a real error event is never lost to a race with
        // the process-exit check.
        lock().reader_done = true;
    });
}

/// Verify the exact public URL actually serves this gateway:
/// GET <url>/healthz with retries (edge/DNS can lag the ready event).
/// Sets verified/verifiedAt or verifyError in state — the dashboard
/// shows "live" only with this proof, never on the SDK word alone.
fn spawn_verify(home: PathBuf, url: String) {
    if url.is_empty() { return; }
    std::thread::spawn(move || {
        let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(10)).build();
        let Ok(client) = client else { return };
        let mut last = String::new();
        for attempt in 0..12 {
            if lock().url.as_deref() != Some(url.as_str()) { return; }
            match client.get(format!("{url}/healthz")).send() {
                Ok(r) if r.status().is_success() => {
                    let mut st = lock();
                    if st.url.as_deref() == Some(url.as_str()) {
                        st.verified = true;
                        st.verified_at = Some(now_iso());
                        st.verify_error = None;
                    }
                    append_log(&home, &format!("Tunnel verified: {url}/healthz OK"));
                    return;
                }
                Ok(r) => last = format!("HTTP {}", r.status().as_u16()),
                Err(e) => last = e.to_string(),
            }
            if attempt < 11 { std::thread::sleep(Duration::from_secs(5)); }
        }
        let mut st = lock();
        if st.url.as_deref() == Some(url.as_str()) {
            st.verified = false;
            st.verify_error = Some(format!("Public URL did not answer /healthz yet ({last}). It may still be propagating — use Verify again."));
        }
        append_log(&home, &format!("Tunnel verify failed for {url}: {last}"));
    });
}

/// POST /api/tunl/verify — re-probe the exact public URL now.
pub async fn api_verify(State(state): State<Arc<AppState>>) -> Response {
    let url = lock().url.clone();
    match url {
        Some(u) if !u.is_empty() => { spawn_verify(state.home.clone(), u); json_response(200, status_payload(&state)) }
        _ => error_response(409, "Tunnel is not running — start it first."),
    }
}

/// Reader thread for the sidecar's stderr: every line is redacted,
/// appended to `tunl.log`, and kept in a small in-memory tail that the
/// status payload exposes (`logTail`). Uncaught Node exceptions and
/// SDK diagnostics land here — previously stderr went straight to the
/// log file and the dashboard only ever saw "exit code: 1".
fn spawn_stderr_reader(home: PathBuf, stderr: std::process::ChildStderr, token: String) {
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            let line = redact(line.trim(), &token);
            if line.is_empty() {
                continue;
            }
            append_log(&home, &format!("[stderr] {line}"));
            let mut st = lock();
            st.stderr_tail.push(line.chars().take(500).collect());
            let excess = st.stderr_tail.len().saturating_sub(20);
            if excess > 0 {
                st.stderr_tail.drain(..excess);
            }
        }
    });
}

/// Failures the supervisor must not retry: only the user can fix them
/// (paste a valid token, install/point at Node). Everything else —
/// network errors, early exits, SDK fetch failures — retries with
/// backoff up to MAX_RETRIES.
fn is_retryable(message: &str, exit_status: Option<&str>) -> bool {
    if exit_status
        .map(|s| s.contains(&format!("exit code: {EXIT_TOKEN_REJECTED}")))
        .unwrap_or(false)
    {
        return false;
    }
    let m = message.to_lowercase();
    ![
        "no tunl token",
        "token was rejected",
        "unauthorized",
        "node.js was not found",
        "too old for the built-in tunl tunnel",
        "could not run npm",
        "subdomain must be",
    ]
    .iter()
    .any(|needle| m.contains(needle))
}

/// Blocking start: install if needed, spawn, wait for the ready event.
/// Safe to call when already running (returns immediately).
fn start_inner(home: &Path, port: u16) -> Result<(), String> {
    if child_status().0 {
        let st = lock();
        if st.phase == "running" && st.url.is_some() {
            return Ok(());
        }
    }
    {
        let st = lock();
        if st.phase == "installing" || st.phase == "starting" {
            return Err("The tunl tunnel is already starting — give it a few seconds.".into());
        }
    }
    let mut cfg = load_config(home);
    let (token, _source) = resolve_token(&cfg);
    let use_cli_login = token.is_empty() && cli_login_available();
    if token.is_empty() && !use_cli_login {
        let msg = "No tunl token yet. Paste a token below (create one at \
                   urmate.tech → Dashboard → Tunnel → Settings → API Tokens) \
                   or set TUNNEL_TOKEN in the gateway environment, then start again."
            .to_string();
        let mut st = lock();
        st.phase = "error".to_string();
        st.last_error = Some(msg.clone());
        st.want_running = false;
        return Err(msg);
    }
    if !node_available() {
        let msg = node_error();
        let mut st = lock();
        st.phase = "error".to_string();
        st.last_error = Some(msg.clone());
        st.want_running = false;
        return Err(msg);
    }
    // Persist a stable subdomain on first start (atomic same URL).
    let mut subdomain = effective_subdomain(&cfg);
    if subdomain.is_empty() {
        subdomain = generate_subdomain();
        cfg.subdomain = subdomain.clone();
        save_config(home, &cfg)?;
    }
    {
        let mut st = lock();
        st.want_running = true;
        st.subdomain = subdomain.clone();
        st.port = port;
        st.last_error = None;
        st.phase = "starting".to_string();
    }
    ensure_supervisor(home.to_path_buf(), port);

    let result = (|| -> Result<(), String> {
        let dir = materialize_sidecar(home)?;
        if !installed(home) {
            install_dependencies(home, &dir)?;
            let mut st = lock();
            st.phase = "starting".to_string();
        }
        ensure_private_dir(&tunl_dir(home))?;
        let mut cmd = Command::new(node_bin());
        cmd.arg(dir.join("tunl-sidecar.mjs"))
            .current_dir(&dir)
            .env("TUNL_PORT", port.to_string())
            .env("TUNL_SUBDOMAIN", &subdomain)
            // Absolute (tunl_dir absolutizes): the child runs with the
            // sidecar runtime dir as cwd, so a relative TUNL_CWD would
            // point somewhere else entirely in the child.
            .env("TUNL_CWD", tunl_dir(home))
            // Token via child environment only — never argv or logs.
            // With a saved CLI login and no stored token, omit it so
            // the SDK resolves the CLI config itself.
            .env("TUNL_ALLOW_CLI_LOGIN", if use_cli_login { "1" } else { "0" });
        if !token.is_empty() { cmd.env("TUNNEL_TOKEN", &token); } else { cmd.env_remove("TUNNEL_TOKEN"); }
        let mut child = no_window(&mut cmd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!(
                    "Could not start the tunl sidecar with {}: {e}",
                    node_bin().display()
                )
            })?;
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let stdin = child.stdin.take();
        {
            let mut st = lock();
            st.child = Some(child);
            st.stdin = stdin;
            st.started_at = Some(now_iso());
            st.url = None;
            st.tunnel_id = None;
            st.reader_done = false;
            st.exit_status = None;
        }
        spawn_reader(home.to_path_buf(), stdout, token.clone());
        spawn_stderr_reader(home.to_path_buf(), stderr, token.clone());
        append_log(
            home,
            &format!(
                "Starting tunnel https://{subdomain}.tunl.cloud -> http://127.0.0.1:{port} \
                 (node: {}, sidecar: {})",
                node_bin().display(),
                dir.display()
            ),
        );
        // Wait for the ready event (or an early exit / error).
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            {
                let st = lock();
                if st.phase == "running" && st.url.is_some() {
                    return Ok(());
                }
                if st.phase == "error" {
                    if let Some(e) = &st.last_error {
                        return Err(e.clone());
                    }
                }
            }
            if !child_status().0 {
                // Grace period: let the reader threads drain the
                // child's final stdout/stderr so the error we report
                // is the sidecar's real message, not a generic
                // "exited (exit code: 1)".
                let grace_deadline = Instant::now() + Duration::from_millis(1500);
                loop {
                    {
                        let st = lock();
                        if st.reader_done || st.last_error.is_some() {
                            break;
                        }
                    }
                    if Instant::now() >= grace_deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                // One last reap so exit_status is recorded.
                let _ = child_status();
                let st = lock();
                if let Some(e) = &st.last_error {
                    return Err(e.clone());
                }
                if let Some(line) = st.stderr_tail.last() {
                    return Err(format!(
                        "tunl sidecar failed ({}): {line} — full log: {}",
                        st.exit_status.as_deref().unwrap_or("exited"),
                        log_path(home).display()
                    ));
                }
                return Err(format!(
                    "tunl sidecar exited before the tunnel was ready ({}). See {}.",
                    st.exit_status.as_deref().unwrap_or("no exit status"),
                    log_path(home).display()
                ));
            }
            if Instant::now() >= deadline {
                stop_child();
                return Err(format!(
                    "tunl tunnel did not become ready within {}s. See {} for details.",
                    READY_TIMEOUT.as_secs(),
                    log_path(home).display()
                ));
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    })();
    if let Err(e) = &result {
        let message = redact(e, &token);
        let (retry, attempt) = {
            let mut st = lock();
            if st.phase == "running" {
                (false, st.attempts)
            } else if is_retryable(&message, st.exit_status.as_deref())
                && st.attempts < MAX_RETRIES
            {
                // Transient failure: keep want_running and let the
                // supervisor retry with backoff (same subdomain/URL).
                st.phase = "restarting".to_string();
                st.want_running = true;
                st.last_error = Some(format!(
                    "{message} — retrying automatically (attempt {} of {MAX_RETRIES})…",
                    st.attempts + 1
                ));
                (true, st.attempts)
            } else {
                st.phase = "error".to_string();
                st.want_running = false;
                st.last_error = Some(message.clone());
                (false, st.attempts)
            }
        };
        if retry {
            append_log(
                home,
                &format!(
                    "tunl start failed (attempt {} of {MAX_RETRIES}): {message}",
                    attempt + 1
                ),
            );
            ensure_supervisor(home.to_path_buf(), port);
        } else {
            append_log(home, &format!("tunl start failed: {message}"));
        }
    }
    result
}

/// Stop the child process (graceful stdin "stop", then kill). Does not
/// touch `want_running`; callers decide supervisor behaviour.
fn stop_child() {
    let (child, stdin) = {
        let mut st = lock();
        st.url = None;
        st.tunnel_id = None;
        st.started_at = None;
        (st.child.take(), st.stdin.take())
    };
    if let Some(mut stdin) = stdin {
        let _ = writeln!(stdin, "stop");
        let _ = stdin.flush();
        drop(stdin);
    }
    if let Some(mut child) = child {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
    }
}

fn stop_inner() {
    {
        let mut st = lock();
        st.want_running = false;
        st.phase = "stopped".to_string();
        st.last_error = None;
        st.attempts = 0;
    }
    stop_child();
    lock().phase = "stopped".to_string();
}

/// Supervisor: while the user wants the tunnel up, restart a crashed
/// sidecar with the same persisted subdomain (identical public URL),
/// with capped backoff.
fn ensure_supervisor(home: PathBuf, port: u16) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        let (want, phase, attempts) = {
            let st = lock();
            (st.want_running, st.phase.clone(), st.attempts)
        };
        if !want || phase == "installing" || phase == "starting" {
            continue;
        }
        if child_status().0 {
            continue;
        }
        // Non-retryable failure after having run (e.g. the edge
        // rejected the token right after the SDK reported ready):
        // stop instead of looping restarts the user cannot fix by
        // waiting.
        {
            let st = lock();
            let non_retryable = st
                .last_error
                .as_deref()
                .map(|e| !is_retryable(e, st.exit_status.as_deref()))
                .unwrap_or(false);
            if non_retryable {
                drop(st);
                let mut st = lock();
                st.want_running = false;
                st.phase = "error".to_string();
                continue;
            }
        }
        if attempts >= MAX_RETRIES {
            let mut st = lock();
            st.want_running = false;
            st.phase = "error".to_string();
            if st.last_error.is_none() {
                st.last_error = Some(format!(
                    "tunl tunnel kept failing after {MAX_RETRIES} retries. See {}.",
                    log_path(&home).display()
                ));
            }
            continue;
        }
        // Crashed, or a transient start failure: restart with capped
        // backoff, same persisted subdomain (identical public URL).
        let backoff = RETRY_BACKOFF_SECS[(attempts as usize).min(RETRY_BACKOFF_SECS.len() - 1)];
        {
            let mut st = lock();
            st.phase = "restarting".to_string();
            st.restarts = st.restarts.saturating_add(1);
            st.attempts = st.attempts.saturating_add(1);
            if st.last_error.is_none() {
                let detail = st
                    .stderr_tail
                    .last()
                    .cloned()
                    .unwrap_or_else(|| "no error output".to_string());
                st.last_error = Some(format!(
                    "tunl sidecar exited ({}): {detail} — retrying automatically \
                     (attempt {} of {MAX_RETRIES})…",
                    st.exit_status.as_deref().unwrap_or("exited"),
                    st.attempts
                ));
            }
        }
        append_log(
            &home,
            &format!(
                "tunl sidecar down; restarting in {backoff}s with the same subdomain \
                 (attempt {} of {MAX_RETRIES}).",
                attempts + 1
            ),
        );
        std::thread::sleep(Duration::from_secs(backoff));
        if !lock().want_running {
            continue;
        }
        // start_inner refuses while phase is installing/starting only;
        // reset so the restart attempt can proceed. Its failure path
        // decides retry-vs-stop (token/Node problems stop at once).
        lock().phase = "stopped".to_string();
        if let Err(e) = start_inner(&home, port) {
            append_log(&home, &format!("tunl restart failed: {e}"));
        }
    });
}

/// Auto-start on gateway boot when configured. Called once from
/// `server::build_app` (route wiring); a no-op unless the user enabled
/// autoStart and a token is available.
pub fn maybe_auto_start(state: &Arc<AppState>) {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    let cfg = load_config(&state.home);
    if !cfg.auto_start {
        return;
    }
    if resolve_token(&cfg).0.is_empty() {
        eprintln!("[tunl] autoStart is on but no token is configured; tunnel not started.");
        return;
    }
    let home = state.home.clone();
    let port = gateway_port(state);
    std::thread::spawn(move || match start_inner(&home, port) {
        Ok(()) => {
            let url = lock().url.clone().unwrap_or_default();
            println!("[tunl] Tunnel running: {url} -> http://127.0.0.1:{port}");
        }
        Err(e) => eprintln!("[tunl] auto-start failed: {e}"),
    });
}

fn gateway_port(state: &AppState) -> u16 {
    std::env::var("ULG_PORT")
        .or_else(|_| std::env::var("PORT"))
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p > 0)
        .unwrap_or_else(|| state.with_inner(|inner| inner.cfg.settings.port))
}

// ---------------------------------------------------------------- status

/// Pure status payload builder (unit-tested; never contains the token).
#[allow(clippy::too_many_arguments)]
fn build_status(
    phase: &str,
    running: bool,
    pid: Option<u32>,
    url: Option<String>,
    subdomain: &str,
    installed: bool,
    node_version: Option<String>,
    npm_ok: bool,
    token_source: &str,
    auto_start: bool,
    port: u16,
    started_at: Option<String>,
    restarts: u32,
    last_error: Option<String>,
) -> Value {
    let node_ok = node_version
        .as_deref()
        .and_then(node_major)
        .map(|m| m >= 20)
        .unwrap_or(false);
    json!({
        "ok": true,
        "feature": "tunl",
        "state": phase,
        "running": running && phase == "running",
        "installing": phase == "installing",
        "starting": phase == "starting" || phase == "restarting",
        "url": if running { url } else { None },
        "subdomain": if subdomain.is_empty() { Value::Null } else { json!(subdomain) },
        "installed": installed,
        "nodeAvailable": node_ok,
        "nodeVersion": node_version,
        "npmAvailable": npm_ok,
        "tokenConfigured": token_source != "none",
        "tokenSource": token_source,
        "autoStart": auto_start,
        "port": port,
        "pid": pid,
        "startedAt": started_at,
        "restarts": restarts,
        "lastError": last_error,
        "sdk": format!("{SDK_PACKAGE}@{SDK_VERSION}"),
        "extensionHint": "Paste this URL as the gateway URL in the Chrome extension; \
                          it auto-fills the same field the local URL uses.",
    })
}

fn status_payload(state: &AppState) -> Value {
    let cfg = load_config(&state.home);
    let (_token, source) = resolve_token(&cfg);
    let source = if source == "none" && cli_login_available() { "cli-login" } else { source };
    let (running, pid) = child_status();
    let (phase, url, subdomain, started_at, restarts, last_error, port) = {
        let st = lock();
        (
            st.phase.clone(),
            st.url.clone(),
            if st.subdomain.is_empty() {
                effective_subdomain(&cfg)
            } else {
                st.subdomain.clone()
            },
            st.started_at.clone(),
            st.restarts,
            st.last_error.clone(),
            if st.port > 0 { st.port } else { gateway_port(state) },
        )
    };
    let mut payload = build_status(
        &phase,
        running,
        pid,
        url,
        &subdomain,
        installed(&state.home),
        node_version(),
        npm_available(),
        source,
        cfg.auto_start,
        port,
        started_at,
        restarts,
        last_error,
    );
    payload["configDir"] = json!(tunl_dir(&state.home).display().to_string());
    payload["logPath"] = json!(log_path(&state.home).display().to_string());
    // Diagnostics for the dashboard: real sidecar stderr, which Node
    // was resolved (bundled runtime vs PATH), and retry progress.
    let (stderr_tail, attempts) = {
        let st = lock();
        (st.stderr_tail.clone(), st.attempts)
    };
    payload["logTail"] = json!(stderr_tail);
    payload["nodePath"] = json!(node_bin().display().to_string());
    payload["nodeBundled"] = json!(node_bundled());
    payload["sdkBundled"] = json!(sdk_bundled());
    payload["retryAttempt"] = json!(attempts);
    { let st = lock(); payload["verified"] = json!(st.verified && running);
      payload["verifiedAt"] = json!(st.verified_at);
      payload["verifyError"] = json!(st.verify_error);
      payload["apiUrl"] = json!(st.url.as_ref().filter(|_| running).map(|u| format!("{u}/v1"))); }
    payload["maxRetries"] = json!(MAX_RETRIES);
    payload
}

// -------------------------------------------------------------- handlers

/// GET /api/tunl/status
pub async fn api_status(State(state): State<Arc<AppState>>) -> Response {
    json_response(200, status_payload(&state))
}

/// POST /api/tunl/start — { token?, subdomain?, autoStart? }
/// First start installs @urmatetech/tunl-sdk into the sidecar directory
/// (status reports `installing` meanwhile; this request waits for the
/// tunnel to be ready or fail).
pub async fn api_start(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let mut cfg = load_config(&state.home);
    if let Err(e) = apply_config_body(&mut cfg, &body) {
        return error_response(400, &e);
    }
    if let Err(e) = save_config(&state.home, &cfg) {
        return error_response(500, &e);
    }
    // A manual start is a fresh attempt budget, even after the
    // automatic retries were exhausted.
    lock().attempts = 0;
    let home = state.home.clone();
    let port = gateway_port(&state);
    match tokio::task::spawn_blocking(move || start_inner(&home, port)).await {
        Ok(Ok(())) => json_response(200, status_payload(&state)),
        Ok(Err(e)) => {
            let mut payload = status_payload(&state);
            payload["ok"] = json!(false);
            payload["error"] = json!({"message": e});
            json_response(502, payload)
        }
        Err(e) => error_response(500, &format!("tunl start task failed: {e}")),
    }
}

/// POST /api/tunl/stop
pub async fn api_stop(State(state): State<Arc<AppState>>) -> Response {
    let _ = tokio::task::spawn_blocking(stop_inner).await;
    json_response(200, status_payload(&state))
}

/// POST /api/tunl/config — { token?, subdomain?, autoStart?, clearToken? }
/// Token is stored 0600 and never returned. Changing token/subdomain
/// while running restarts the tunnel so the change takes effect.
pub async fn api_config(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let mut cfg = load_config(&state.home);
    let identity_changed = match apply_config_body(&mut cfg, &body) {
        Ok(changed) => changed,
        Err(e) => return error_response(400, &e),
    };
    if let Err(e) = save_config(&state.home, &cfg) {
        return error_response(500, &e);
    }
    if identity_changed && child_status().0 {
        let home = state.home.clone();
        let port = gateway_port(&state);
        let restart = tokio::task::spawn_blocking(move || {
            stop_inner();
            start_inner(&home, port)
        })
        .await;
        match restart {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let mut payload = status_payload(&state);
                payload["ok"] = json!(false);
                payload["error"] = json!({"message": e});
                return json_response(502, payload);
            }
            Err(e) => return error_response(500, &format!("tunl restart task failed: {e}")),
        }
    }
    json_response(200, status_payload(&state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subdomain_validation() {
        assert_eq!(validate_subdomain("My-Gateway").unwrap(), "my-gateway");
        assert_eq!(validate_subdomain("  abc123 ").unwrap(), "abc123");
        assert_eq!(validate_subdomain("").unwrap(), "");
        assert!(validate_subdomain("-abc").is_err());
        assert!(validate_subdomain("abc-").is_err());
        assert!(validate_subdomain("a_b").is_err());
        assert!(validate_subdomain("a.b").is_err());
        assert!(validate_subdomain(&"a".repeat(64)).is_err());
        let generated = generate_subdomain();
        assert!(generated.starts_with("urmate-gateway-"));
        assert_eq!(validate_subdomain(&generated).unwrap(), generated);
    }

    #[test]
    fn config_body_apply_and_token_rules() {
        let mut cfg = TunlConfig::default();
        let changed = apply_config_body(
            &mut cfg,
            &json!({"token": "tok-example-123", "subdomain": "My-GW", "autoStart": true}),
        )
        .unwrap();
        assert!(changed);
        assert_eq!(cfg.token, "tok-example-123");
        assert_eq!(cfg.subdomain, "my-gw");
        assert!(cfg.auto_start);
        // autoStart-only change does not force a tunnel restart.
        let changed = apply_config_body(&mut cfg, &json!({"autoStart": false})).unwrap();
        assert!(!changed);
        // Whitespace / oversized tokens are rejected, config untouched.
        assert!(apply_config_body(&mut cfg, &json!({"token": "has space"})).is_err());
        assert_eq!(cfg.token, "tok-example-123");
        let changed = apply_config_body(&mut cfg, &json!({"clearToken": true})).unwrap();
        assert!(changed);
        assert!(cfg.token.is_empty());
    }

    #[test]
    fn config_roundtrip_is_private_and_status_never_leaks_token() {
        let home = std::env::temp_dir().join(format!("ulg-tunl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let cfg = TunlConfig {
            token: "tok-example-secret".into(),
            subdomain: "my-gateway".into(),
            auto_start: true,
        };
        save_config(&home, &cfg).unwrap();
        let loaded = load_config(&home);
        assert_eq!(loaded.token, "tok-example-secret");
        assert_eq!(loaded.subdomain, "my-gateway");
        assert!(loaded.auto_start);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(config_path(&home)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let (token, source) = resolve_token(&loaded);
        assert_eq!(source, "stored");
        let payload = build_status(
            "running",
            true,
            Some(4242),
            Some("https://my-gateway.tunl.cloud".into()),
            &loaded.subdomain,
            true,
            Some("22.1.0".into()),
            true,
            source,
            loaded.auto_start,
            20200,
            Some("2026-12-22T00:00:00Z".into()),
            0,
            None,
        );
        let text = payload.to_string();
        assert!(!text.contains(&token), "status must never contain the token");
        for key in ["running", "url", "subdomain", "installed", "nodeAvailable"] {
            assert!(payload.get(key).is_some(), "status missing {key}");
        }
        assert_eq!(payload["running"], true);
        assert_eq!(payload["url"], "https://my-gateway.tunl.cloud");
        assert_eq!(payload["tokenConfigured"], true);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn status_when_stopped_and_no_node() {
        let payload = build_status(
            "stopped", false, None, None, "", false, None, false, "none", false, 20200, None, 0,
            None,
        );
        assert_eq!(payload["running"], false);
        assert_eq!(payload["url"], Value::Null);
        assert_eq!(payload["subdomain"], Value::Null);
        assert_eq!(payload["installed"], false);
        assert_eq!(payload["nodeAvailable"], false);
        assert_eq!(payload["tokenConfigured"], false);
        // Node 18 is present but too old for the SDK.
        let payload = build_status(
            "stopped",
            false,
            None,
            None,
            "gw",
            true,
            Some("18.19.0".into()),
            true,
            "env",
            false,
            20200,
            None,
            0,
            None,
        );
        assert_eq!(payload["nodeAvailable"], false);
        assert_eq!(payload["tokenSource"], "env");
    }

    #[test]
    fn redaction_and_node_major() {
        assert_eq!(redact("using tok-abc now", "tok-abc"), "using [redacted] now");
        assert_eq!(
            redact("TUNNEL_TOKEN=tok-abc next", ""),
            "TUNNEL_TOKEN=[redacted] next"
        );
        assert_eq!(node_major("v22.1.0"), Some(22));
        assert_eq!(node_major("20.0.0"), Some(20));
        assert_eq!(node_major("garbage"), None);
    }

    #[test]
    fn retry_classification() {
        // Transient: retry with backoff.
        assert!(is_retryable("fetch failed", Some("exit code: 1")));
        assert!(is_retryable(
            "tunl sidecar exited before the tunnel was ready (exit code: 1)",
            Some("exit code: 1")
        ));
        // User-action only: never retry.
        assert!(!is_retryable("No tunl token yet.", None));
        assert!(!is_retryable(
            "The tunl token was rejected by the edge (Unauthorized).",
            Some("exit code: 3")
        ));
        assert!(!is_retryable("anything", Some("exit code: 3")));
        assert!(!is_retryable("Node.js was not found, so…", None));
    }

    #[test]
    fn tunl_paths_are_absolute_even_for_relative_home() {
        // Regression: Windows desktop with HOME unset produced a
        // relative home; TUNL_CWD then resolved differently in the
        // sidecar child and the SDK died with ENOENT (exit code 1).
        let rel = Path::new("./.urmate-gateway");
        assert!(tunl_dir(rel).is_absolute());
        assert!(sidecar_dir(rel).is_absolute());
        assert!(log_path(rel).is_absolute());
        assert!(!tunl_dir(rel).to_string_lossy().contains("/./"));
    }

    #[test]
    fn materialize_copies_bundled_sdk_into_writable_home() {
        let base = std::env::temp_dir().join(format!("ulg-tunl-bundle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let bundle = base.join("resources/services/tunl");
        let sdk = bundle.join("node_modules/@urmatetech/tunl-sdk");
        std::fs::create_dir_all(&sdk).unwrap();
        std::fs::write(bundle.join("tunl-sidecar.mjs"), SIDECAR_MJS).unwrap();
        std::fs::write(
            sdk.join("package.json"),
            format!("{{\"name\":\"{SDK_PACKAGE}\",\"version\":\"{SDK_VERSION}\"}}"),
        )
        .unwrap();
        std::fs::write(sdk.join("index.js"), "export {}").unwrap();
        let home = base.join("home");
        std::env::set_var("ULG_TUNL_DIR", &bundle);
        let result = materialize_sidecar(&home);
        std::env::remove_var("ULG_TUNL_DIR");
        let dir = result.unwrap();
        assert_eq!(dir, sidecar_dir(&home));
        assert!(installed(&home), "vendored SDK must land in the runtime dir");
        assert_eq!(installed_sdk_version(&dir).as_deref(), Some(SDK_VERSION));
        assert!(dir.join("tunl-sidecar.mjs").is_file());
        // The bundle itself was not written to (no runtime files added).
        assert!(!bundle.join("package.json").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn embedded_sidecar_matches_verified_sdk_api() {
        // The bundled sidecar must use the verified 0.1.0 surface:
        // startTunnel({port, subdomain, …}) -> {publicUrl, tunnelId, stop()},
        // token via TUNNEL_TOKEN env (there is no token option).
        assert!(SIDECAR_MJS.contains("startTunnel"));
        assert!(SIDECAR_MJS.contains("publicUrl"));
        assert!(SIDECAR_MJS.contains("TUNNEL_TOKEN"));
        assert!(SIDECAR_PACKAGE_JSON.contains(SDK_PACKAGE));
        assert!(SIDECAR_PACKAGE_JSON.contains(SDK_VERSION));
    }
}
