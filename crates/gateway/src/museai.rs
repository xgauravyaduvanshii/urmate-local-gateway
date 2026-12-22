//! Built-in MuseAI integration — the gateway's top feature.
//!
//! The gateway manages the bundled MuseAI sidecar (`museai/museai_api.py`,
//! a single-file OpenAI-compatible API for muse.ai) as a child process,
//! auto-registers it as the first provider so its models lead `/v1/models`,
//! accepts password-protected cookie sync from the companion Chrome
//! extension (`extension/`), and serves the bundled voice catalog
//! (`museai/voices.json`, 1,298 voices) to the dashboard.
//!
//! Secrets never enter the repository or any API response: the synced
//! cookie is written only to `~/.urmate-gateway/museai/config.json`
//! (mode 0600 on Unix) and the sync password is stored as a salted,
//! iterated SHA-256 hash in `~/.urmate-gateway/museai/settings.json`.
//!
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use axum::body::{Body, Bytes};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

use crate::config::{normalize_provider, save_config_to, Config};
use crate::server::{error_response, json_response, parse_body, AppState};
use crate::util::{now_iso, random_hex, timing_safe_eq};

pub const PROVIDER_ID: &str = "museai";
pub const MODELS: [&str; 4] = ["museai-chat", "museai-image", "museai-video", "museai-tts"];
pub const DEFAULT_PORT: u16 = 8766;

const VOICES_JSON: &str = include_str!("../../../museai/voices.json");

// ---------------------------------------------------------------- state

#[derive(Default)]
pub struct MuseAiState {
    child: Mutex<Option<Child>>,
    started_at: Mutex<Option<String>>,
}

fn museai_dir(home: &Path) -> PathBuf {
    home.join("museai")
}
fn settings_path(home: &Path) -> PathBuf {
    museai_dir(home).join("settings.json")
}
fn cookie_config_path(home: &Path) -> PathBuf {
    museai_dir(home).join("config.json")
}

#[derive(Clone)]
struct Settings {
    enabled: bool,
    port: u16,
    sync_password_hash: String,
    last_sync_at: String,
    voice_id: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            port: DEFAULT_PORT,
            sync_password_hash: String::new(),
            last_sync_at: String::new(),
            voice_id: "avocado_v2:MAI_01".into(),
        }
    }
}

fn load_settings(home: &Path) -> Settings {
    let raw = std::fs::read_to_string(settings_path(home)).unwrap_or_default();
    let v: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let mut s = Settings::default();
    s.enabled = v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false);
    if let Some(p) = v.get("port").and_then(|x| x.as_u64()) {
        if (1024..=65535).contains(&p) {
            s.port = p as u16;
        }
    }
    s.sync_password_hash = v
        .get("syncPasswordHash")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    s.last_sync_at = v
        .get("lastSyncAt")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if let Some(voice) = v.get("voiceId").and_then(|x| x.as_str()) {
        if !voice.trim().is_empty() {
            s.voice_id = voice.trim().to_string();
        }
    }
    s
}

fn save_settings(home: &Path, s: &Settings) -> Result<(), String> {
    let dir = museai_dir(home);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let body = json!({
        "enabled": s.enabled,
        "port": s.port,
        "syncPasswordHash": s.sync_password_hash,
        "lastSyncAt": s.last_sync_at,
        "voiceId": s.voice_id,
    });
    write_private(&settings_path(home), &body.to_string())
}

/// Write a file that may hold secrets: owner-only (0600) on Unix.
fn write_private(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, contents).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Set the shared extension sync-password hash (one password for all
/// five web sidecars; set from the MuseAI page, propagated here).
/// The shared extension sync-password hash as stored for MuseAI
/// (empty when never set). Other sidecars fall back to this in
/// cookie-sync so a missed propagation cannot cause a spurious 403.
pub fn shared_sync_password_hash(home: &Path) -> String {
    load_settings(home).sync_password_hash
}

pub fn set_shared_sync_password_hash(home: &Path, hash: &str) {
    // Never wipe a stored hash with an empty one.
    if hash.is_empty() {
        return;
    }
    let mut s = load_settings(home);
    if s.sync_password_hash != hash {
        s.sync_password_hash = hash.to_string();
        let _ = save_settings(home, &s);
    }
}

fn cookie_configured(home: &Path) -> bool {
    if std::env::var("MUSE_COOKIE").map(|v| !v.trim().is_empty()).unwrap_or(false) {
        return true;
    }
    let raw = std::fs::read_to_string(cookie_config_path(home)).unwrap_or_default();
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.get("cookie").and_then(|c| c.as_str()).map(|c| !c.trim().is_empty()))
        .unwrap_or(false)
}

// ------------------------------------------------------- password hashing

/// Minimal SHA-256 (FIPS 180-4) so password hashing needs no new dependency.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, val) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(val);
        }
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

const HASH_ROUNDS: u32 = 100_000;

/// Stored form: `sha256$<rounds>$<salt-hex>$<hash-hex>`.
pub(crate) fn hash_password(password: &str) -> String {
    let salt = random_hex(16);
    let digest = stretch(&salt, password, HASH_ROUNDS);
    format!("sha256${HASH_ROUNDS}${salt}${digest}")
}

fn stretch(salt: &str, password: &str, rounds: u32) -> String {
    let mut cur = sha256(format!("{salt}:{password}").as_bytes());
    for _ in 1..rounds.max(1) {
        let mut buf = cur.to_vec();
        buf.extend_from_slice(salt.as_bytes());
        cur = sha256(&buf);
    }
    hex(&cur)
}

pub(crate) fn verify_password(stored: &str, password: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 4 || parts[0] != "sha256" {
        return false;
    }
    let rounds: u32 = parts[1].parse().unwrap_or(0);
    if rounds == 0 || rounds > 1_000_000 {
        return false;
    }
    timing_safe_eq(&stretch(parts[2], password, rounds), parts[3])
}

// ------------------------------------------------------------ provider

/// Insert (or refresh) the built-in MuseAI provider at the head of the
/// provider list so its models lead `/v1/models` whenever it is enabled.
/// Any API key the user set on the provider is preserved.
pub fn ensure_provider(cfg: &mut Config, port: u16, enabled: bool) {
    let existing_key = cfg
        .providers
        .iter()
        .find(|p| p.id == PROVIDER_ID)
        .map(|p| p.api_key.clone())
        .unwrap_or_default();
    cfg.providers.retain(|p| p.id != PROVIDER_ID);
    let provider = normalize_provider(
        &json!({
            "id": PROVIDER_ID,
            "name": "MuseAI (built-in)",
            "adapter": "openai-chat",
            "baseUrl": format!("http://127.0.0.1:{port}/v1"),
            "apiKey": existing_key,
            "models": MODELS,
            "enabled": enabled,
            "presetId": "museai-local",
            "allowLocal": true,
        }),
        None,
    )
    .expect("built-in MuseAI provider is always valid");
    cfg.providers.insert(0, provider);
}

fn persist_provider(state: &AppState, port: u16, enabled: bool) {
    state.with_inner(|inner| {
        ensure_provider(&mut inner.cfg, port, enabled);
        if let Ok(cfg) = save_config_to(&state.home, &inner.cfg) {
            inner.cfg = cfg;
        }
    });
}

// ------------------------------------------------------------- sidecar

fn find_script(home: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("ULG_MUSEAI_SCRIPT") {
        candidates.push(PathBuf::from(p));
    }
    if let Ok(d) = std::env::var("ULG_MUSEAI_DIR") {
        candidates.push(PathBuf::from(d).join("museai_api.py"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("museai").join("museai_api.py"));
        candidates.push(cwd.join("museai_api.py"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("museai").join("museai_api.py"));
            candidates.push(dir.join("../museai/museai_api.py"));
            candidates.push(dir.join("../../museai/museai_api.py"));
            candidates.push(dir.join("../../../museai/museai_api.py"));
        }
    }
    candidates.push(museai_dir(home).join("museai_api.py"));
    candidates.into_iter().find(|p| p.is_file())
}

fn python_bin() -> String {
    if let Ok(p) = std::env::var("ULG_PYTHON") {
        if !p.trim().is_empty() {
            return p;
        }
    }
    if cfg!(windows) {
        "python".into()
    } else {
        "python3".into()
    }
}

/// (running, pid) — reaps the child handle if the sidecar has exited.
fn child_status(state: &AppState) -> (bool, Option<u32>) {
    let mut guard = state.museai.child.lock().expect("museai lock");
    match guard.as_mut() {
        Some(child) => match child.try_wait() {
            Ok(Some(_)) => {
                *guard = None;
                *state.museai.started_at.lock().expect("museai lock") = None;
                (false, None)
            }
            Ok(None) => (true, Some(child.id())),
            Err(_) => (false, None),
        },
        None => (false, None),
    }
}

fn start_sidecar(state: &AppState, settings: &Settings) -> Result<(), String> {
    if child_status(state).0 {
        return Ok(());
    }
    let script = find_script(&state.home).ok_or_else(|| {
        "MuseAI sidecar not found (museai/museai_api.py). Run the gateway from the \
         repository root or set ULG_MUSEAI_SCRIPT to the script path."
            .to_string()
    })?;
    let dir = museai_dir(&state.home);
    std::fs::create_dir_all(dir.join("generated")).map_err(|e| e.to_string())?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("museai.log"))
        .map_err(|e| e.to_string())?;
    let log_err = log.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(python_bin());
    cmd.arg(&script)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(settings.port.to_string())
        .env("MUSEAI_CONFIG_DIR", &dir)
        .env("MUSEAI_MEDIA_DIR", dir.join("generated"))
        .env("MUSEAI_PORT", settings.port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "Could not start the MuseAI sidecar with {}: {e}. Install Python 3 and \
             `pip install cryptography`, or set ULG_PYTHON.",
            python_bin()
        )
    })?;
    // Wait until the sidecar accepts connections (Python + cryptography
    // import can take a second), failing fast on an immediate exit
    // (missing dependency, port in use, …).
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], settings.port));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "MuseAI sidecar exited immediately ({status}). See {} for details — \
                 the usual cause is a missing `cryptography` package or port {} already in use.",
                dir.join("museai.log").display(),
                settings.port
            ));
        }
        if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(200)).is_ok() {
            break;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "MuseAI sidecar did not start listening on port {} within 8s. See {}.",
                settings.port,
                dir.join("museai.log").display()
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    *state.museai.child.lock().expect("museai lock") = Some(child);
    *state.museai.started_at.lock().expect("museai lock") = Some(now_iso());
    Ok(())
}

fn stop_sidecar(state: &AppState) {
    let mut guard = state.museai.child.lock().expect("museai lock");
    if let Some(mut child) = guard.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    *state.museai.started_at.lock().expect("museai lock") = None;
}

/// Auto-start the sidecar on gateway boot when MuseAI was left enabled.
///
/// `api_start` persists the provider as enabled in the gateway config,
/// so after a gateway restart `museai/museai-chat` was still listed and
/// routed to — but nothing restarted the sidecar child, so every
/// request (e.g. Codex's HTTPS fallback after a failed WebSocket
/// upgrade) died with connection-refused 502s recorded in usage.
/// Mirrors `tunl::maybe_auto_start`; a no-op unless enabled.
pub fn maybe_auto_start(state: &Arc<AppState>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    let settings = load_settings(&state.home);
    if !settings.enabled || child_status(state).0 {
        return;
    }
    // An externally started sidecar already listening on the port is
    // fine as-is; spawning ours would only collide with it.
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], settings.port));
    if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(300)).is_ok() {
        persist_provider(state, settings.port, true);
        return;
    }
    let state = state.clone();
    std::thread::spawn(move || match start_sidecar(&state, &settings) {
        Ok(()) => {
            persist_provider(&state, settings.port, true);
            println!("[museai] Sidecar auto-started on port {}", settings.port);
        }
        Err(e) => {
            // Do not leave an enabled provider pointing at a dead
            // sidecar: its models would keep routing into 502s.
            // Starting MuseAI from the dashboard re-enables it.
            persist_provider(&state, settings.port, false);
            state.with_inner(|inner| {
                inner.usage.log(
                    "error",
                    &format!("MuseAI sidecar auto-start failed, provider disabled: {e}"),
                    json!({}),
                )
            });
            eprintln!("[museai] auto-start failed, provider disabled: {e}");
        }
    });
}

fn status_payload(state: &AppState) -> Value {
    let settings = load_settings(&state.home);
    let (running, pid) = child_status(state);
    let started_at = state.museai.started_at.lock().expect("museai lock").clone();
    let provider_registered = state.with_inner(|inner| {
        inner
            .cfg
            .providers
            .first()
            .map(|p| p.id == PROVIDER_ID)
            .unwrap_or(false)
    });
    json!({
        "ok": true,
        "feature": "museai",
        "enabled": settings.enabled,
        "running": running,
        "pid": pid,
        "startedAt": started_at,
        "port": settings.port,
        "baseUrl": format!("http://127.0.0.1:{}/v1", settings.port),
        "gatewayModels": MODELS.iter().map(|m| format!("{PROVIDER_ID}/{m}")).collect::<Vec<_>>(),
        "models": MODELS,
        "providerId": PROVIDER_ID,
        "providerRegistered": provider_registered,
        "cookieConfigured": cookie_configured(&state.home),
        "syncPasswordSet": !settings.sync_password_hash.is_empty(),
        "lastSyncAt": if settings.last_sync_at.is_empty() { Value::Null } else { json!(settings.last_sync_at) },
        "voiceId": settings.voice_id,
        "voiceCount": voices().len(),
        "scriptFound": find_script(&state.home).is_some(),
        "configDir": museai_dir(&state.home).display().to_string(),
    })
}

// -------------------------------------------------------------- voices

fn voices() -> &'static Vec<Value> {
    static VOICES: OnceLock<Vec<Value>> = OnceLock::new();
    VOICES.get_or_init(|| {
        serde_json::from_str::<Vec<Value>>(VOICES_JSON).unwrap_or_default()
    })
}

pub async fn api_voices(Query(q): Query<HashMap<String, String>>) -> Response {
    let query = q.get("q").map(|s| s.trim().to_lowercase()).unwrap_or_default();
    let gender = q.get("gender").map(|s| s.trim().to_lowercase()).unwrap_or_default();
    let language = q.get("language").map(|s| s.trim().to_lowercase()).unwrap_or_default();
    let limit: usize = q
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(60usize)
        .clamp(1, 500);
    let offset: usize = q.get("offset").and_then(|v| v.parse().ok()).unwrap_or(0);
    let filtered: Vec<&Value> = voices()
        .iter()
        .filter(|v| {
            let field = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_lowercase();
            (query.is_empty()
                || field("name").contains(&query)
                || field("tone").contains(&query)
                || field("language").contains(&query)
                || field("voiceId").contains(&query))
                && (gender.is_empty() || field("gender") == gender)
                && (language.is_empty() || field("language").contains(&language))
        })
        .collect();
    let total = filtered.len();
    let page: Vec<Value> = filtered
        .into_iter()
        .skip(offset)
        .take(limit)
        .cloned()
        .collect();
    json_response(
        200,
        json!({"voices": page, "count": page.len(), "total": total, "catalogTotal": voices().len()}),
    )
}

// ------------------------------------------------------------ handlers

pub async fn api_status(State(state): State<Arc<AppState>>) -> Response {
    json_response(200, status_payload(&state))
}

pub async fn api_start(State(state): State<Arc<AppState>>) -> Response {
    let mut settings = load_settings(&state.home);
    match start_sidecar(&state, &settings) {
        Ok(()) => {
            settings.enabled = true;
            let _ = save_settings(&state.home, &settings);
            persist_provider(&state, settings.port, true);
            json_response(200, status_payload(&state))
        }
        Err(e) => error_response(502, &e),
    }
}

pub async fn api_stop(State(state): State<Arc<AppState>>) -> Response {
    stop_sidecar(&state);
    let mut settings = load_settings(&state.home);
    settings.enabled = false;
    let _ = save_settings(&state.home, &settings);
    // Keep the provider registered but disabled, so its models leave
    // /v1/models until MuseAI is started again.
    persist_provider(&state, settings.port, false);
    json_response(200, status_payload(&state))
}

/// POST /api/museai/config — { port?, voiceId? }
pub async fn api_config(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let mut settings = load_settings(&state.home);
    let mut port_changed = false;
    if let Some(p) = body.get("port").and_then(|v| v.as_u64()) {
        if !(1024..=65535).contains(&p) {
            return error_response(400, "Port must be between 1024 and 65535.");
        }
        port_changed = settings.port != p as u16;
        settings.port = p as u16;
    }
    if let Some(voice) = body.get("voiceId").and_then(|v| v.as_str()) {
        if voice.trim().is_empty() || voice.len() > 128 {
            return error_response(400, "voiceId must be a non-empty voice identifier.");
        }
        settings.voice_id = voice.trim().to_string();
    }
    if let Err(e) = save_settings(&state.home, &settings) {
        return error_response(500, &e);
    }
    if port_changed && child_status(&state).0 {
        stop_sidecar(&state);
        if let Err(e) = start_sidecar(&state, &settings) {
            return error_response(502, &e);
        }
    }
    persist_provider(&state, settings.port, settings.enabled && child_status(&state).0);
    json_response(200, status_payload(&state))
}

/// POST /api/museai/sync-password — { password } (admin only; stored hashed)
pub async fn api_sync_password(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    if password.len() < 6 {
        return error_response(400, "Sync password must be at least 6 characters.");
    }
    let mut settings = load_settings(&state.home);
    settings.sync_password_hash = hash_password(password);
    if let Err(e) = save_settings(&state.home, &settings) {
        return error_response(500, &e);
    }
    // One shared sync password for all five web sidecars.
    crate::geminiweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
    crate::chatgptweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
    crate::claudeweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
    crate::grokweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
    json_response(200, status_payload(&state))
}

fn sync_error(status: u16, message: &str) -> Response {
    // The extension reads { ok, error: "<message>" } — keep that shape.
    let mut res = json_response(status, json!({"ok": false, "error": message}));
    res.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        "*".parse().expect("header"),
    );
    res
}

pub async fn api_cookie_sync_options() -> Response {
    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "POST, OPTIONS")
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "content-type")
        .body(Body::empty())
        .expect("response")
}

/// POST /api/museai/cookie-sync — { password, cookie }
/// Called by the Urmate MuseAI Cookie Sync extension; exempt from the admin
/// guard and authenticated by the sync password instead. The cookie is
/// written to the private config file and never echoed back.
pub async fn api_cookie_sync(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return sync_error(400, "Request body is not valid JSON."),
    };
    // Multi-account: a label (or an extra account's own password)
    // routes this sync into that account's isolated config; the
    // shared password keeps syncing the default account below.
    {
        let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
        let cookie = body.get("cookie").and_then(|v| v.as_str()).unwrap_or("").trim();
        let label = body.get("accountLabel").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(spec) = crate::webaccounts::spec("museai") {
            match crate::webaccounts::resolve_sync_target(
                &state.home, spec, password, label) {
                crate::webaccounts::SyncTarget::Account(account) => {
                    if cookie.is_empty() || cookie.len() > 65_536 {
                        return sync_error(400, "Cookie is missing or unreasonably large.");
                    }
                    return match crate::webaccounts::write_account_cookie(
                        &state.home, spec, &account, &body, cookie) {
                        Ok(synced_at) => json_response(200, json!({"ok": true,
                            "syncedAt": synced_at, "account": account.label,
                            "running": child_status(&state).0})),
                        Err(e) => sync_error(500, &format!(
                            "Could not save the synced cookie: {e}")),
                    };
                }
                crate::webaccounts::SyncTarget::Rejected(status, message) => {
                    return sync_error(status, &message);
                }
                crate::webaccounts::SyncTarget::Default => {}
            }
        }
    }
    let mut settings = load_settings(&state.home);
    if settings.sync_password_hash.is_empty() {
        return sync_error(
            403,
            "Cookie sync is not set up yet. Set a sync password on the MuseAI page first.",
        );
    }
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    if !verify_password(&settings.sync_password_hash, password) {
        return sync_error(401, "Wrong sync password.");
    }
    let cookie = body.get("cookie").and_then(|v| v.as_str()).unwrap_or("").trim();
    if cookie.is_empty() || cookie.len() > 65_536 {
        return sync_error(400, "Cookie is missing or unreasonably large.");
    }
    // Preserve any other keys already in the sidecar config.
    let mut cfg: Value = std::fs::read_to_string(cookie_config_path(&state.home))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_else(|| json!({}));
    cfg["cookie"] = json!(cookie);
    if let Err(e) = write_private(&cookie_config_path(&state.home), &cfg.to_string()) {
        return sync_error(500, &format!("Could not save the synced cookie: {e}"));
    }
    settings.last_sync_at = now_iso();
    let _ = save_settings(&state.home, &settings);
    json_response(
        200,
        json!({"ok": true, "syncedAt": settings.last_sync_at, "running": child_status(&state).0}),
    )
}

// ------------------------------------------------------- sidecar proxy

async fn proxy_json(state: &AppState, path: &str, body: Value) -> Response {
    let settings = load_settings(&state.home);
    if !child_status(state).0 {
        return error_response(
            409,
            "MuseAI is not running. Start it from the MuseAI page first.",
        );
    }
    let url = format!("http://127.0.0.1:{}{path}", settings.port);
    match state
        .client
        .post(&url)
        .header("content-type", "application/json")
        .json(&body)
        .send()
        .await
    {
        Ok(res) => {
            let status = res.status().as_u16();
            let content_type = res
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("application/json")
                .to_string();
            match res.bytes().await {
                Ok(bytes) => Response::builder()
                    .status(StatusCode::from_u16(status).unwrap_or(StatusCode::OK))
                    .header(header::CONTENT_TYPE, content_type)
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(Body::from(bytes))
                    .expect("response"),
                Err(e) => error_response(502, &format!("MuseAI sidecar read failed: {e}")),
            }
        }
        Err(e) => error_response(502, &format!("MuseAI sidecar unreachable: {e}")),
    }
}

async fn proxy_body(state: Arc<AppState>, bytes: Bytes, path: &str, model: &str) -> Response {
    let mut body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    if body.get("model").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
        body["model"] = json!(model);
    }
    proxy_json(&state, path, body).await
}

/// POST /api/museai/chat — OpenAI chat body, proxied to the sidecar.
pub async fn api_chat(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    proxy_body(state, bytes, "/v1/chat/completions", "museai-chat").await
}

/// POST /api/museai/image — { prompt } → sidecar image generation.
pub async fn api_image(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    proxy_body(state, bytes, "/v1/images/generations", "museai-image").await
}

/// POST /api/museai/video — { prompt } → sidecar async video job.
pub async fn api_video(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    proxy_body(state, bytes, "/v1/videos/generations", "museai-video").await
}

/// GET /api/museai/video/:id — poll an async video job on the sidecar.
pub async fn api_video_poll(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if id.is_empty() || id.len() > 128 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return error_response(400, "Invalid video job id.");
    }
    let settings = load_settings(&state.home);
    if !child_status(&state).0 {
        return error_response(409, "MuseAI is not running. Start it from the MuseAI page first.");
    }
    let url = format!("http://127.0.0.1:{}/v1/videos/{id}", settings.port);
    match state.client.get(&url).send().await {
        Ok(res) => {
            let status = res.status().as_u16();
            match res.bytes().await {
                Ok(bytes) => Response::builder()
                    .status(StatusCode::from_u16(status).unwrap_or(StatusCode::OK))
                    .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(Body::from(bytes))
                    .expect("response"),
                Err(e) => error_response(502, &format!("MuseAI sidecar read failed: {e}")),
            }
        }
        Err(e) => error_response(502, &format!("MuseAI sidecar unreachable: {e}")),
    }
}

/// POST /api/museai/tts — { input, voice? } → audio bytes from the sidecar.
pub async fn api_tts(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let mut body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    if body.get("voice").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
        body["voice"] = json!(load_settings(&state.home).voice_id);
    }
    proxy_body(state, Bytes::from(body.to_string()), "/v1/audio/speech", "museai-tts").await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn password_hash_roundtrip() {
        let stored = hash_password("correct horse battery");
        assert!(stored.starts_with("sha256$"));
        assert!(!stored.contains("correct"));
        assert!(verify_password(&stored, "correct horse battery"));
        assert!(!verify_password(&stored, "wrong password"));
        assert!(!verify_password("", "anything"));
        assert!(!verify_password("garbage", "anything"));
    }

    #[test]
    fn provider_is_first_and_idempotent() {
        let mut cfg = Config::default();
        cfg.providers.push(
            normalize_provider(
                &json!({"id":"other","name":"Other","adapter":"openai-chat",
                        "baseUrl":"https://example.com/v1","models":["m1"]}),
                None,
            )
            .unwrap(),
        );
        ensure_provider(&mut cfg, DEFAULT_PORT, true);
        assert_eq!(cfg.providers[0].id, PROVIDER_ID);
        assert_eq!(cfg.providers[0].models, MODELS);
        assert_eq!(cfg.providers[0].base_url, "http://127.0.0.1:8766/v1");
        assert!(cfg.providers[0].enabled);
        // Re-registering (restart / port change) never duplicates the provider.
        ensure_provider(&mut cfg, 9999, false);
        assert_eq!(cfg.providers.iter().filter(|p| p.id == PROVIDER_ID).count(), 1);
        assert_eq!(cfg.providers[0].base_url, "http://127.0.0.1:9999/v1");
        assert!(!cfg.providers[0].enabled);
        let models = crate::server::aggregate_models(&cfg, true);
        assert!(models.iter().all(|m| m["providerId"] != PROVIDER_ID));
    }

    #[test]
    fn voice_catalog_is_bundled() {
        assert_eq!(voices().len(), 1298);
        assert!(voices()
            .iter()
            .all(|v| v.get("voiceId").and_then(|x| x.as_str()).is_some()));
    }
}
