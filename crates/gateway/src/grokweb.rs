//! Built-in Grok Web integration — top feature alongside MuseAI.
//!
//! Manages the bundled Grok Web sidecar (`grokweb/grok_web_api.py`,
//! OpenAI/Anthropic/Responses-compatible API over the user's own
//! grok.com session) as a child process, registers it as a
//! provider right after Claude Web, and accepts password-protected cookie
//! sync from the companion Chrome extension. Secrets are stored only in
//! `~/.urmate-gateway/grokweb/` (0600) and never echoed back.
//!
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::config::{normalize_provider, save_config_to, Config};
use crate::museai::{hash_password, verify_password};
use crate::server::{error_response, json_response, parse_body, AppState};
use crate::util::now_iso;

pub const PROVIDER_ID: &str = "grokweb";
pub const MODELS: [&str; 5] = ["grok-fast", "grok-auto", "grok-expert", "grok-heavy", "grok-imagine"];
pub const DEFAULT_PORT: u16 = 8770;

#[derive(Default)]
pub struct GrokWebState {
    child: Mutex<Option<Child>>,
    started_at: Mutex<Option<String>>,
}

fn dir(home: &Path) -> PathBuf { home.join("grokweb") }
fn settings_path(home: &Path) -> PathBuf { dir(home).join("settings.json") }
fn cookie_config_path(home: &Path) -> PathBuf { dir(home).join("config.json") }

#[derive(Clone)]
struct Settings {
    enabled: bool,
    port: u16,
    sync_password_hash: String,
    last_sync_at: String,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: false, port: DEFAULT_PORT, sync_password_hash: String::new(), last_sync_at: String::new() }
    }
}

fn load_settings(home: &Path) -> Settings {
    let raw = std::fs::read_to_string(settings_path(home)).unwrap_or_default();
    let v: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let mut s = Settings::default();
    s.enabled = v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false);
    if let Some(p) = v.get("port").and_then(|x| x.as_u64()) {
        if (1024..=65535).contains(&p) { s.port = p as u16; }
    }
    s.sync_password_hash = v.get("syncPasswordHash").and_then(|x| x.as_str()).unwrap_or("").into();
    s.last_sync_at = v.get("lastSyncAt").and_then(|x| x.as_str()).unwrap_or("").into();
    s
}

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

fn save_settings(home: &Path, s: &Settings) -> Result<(), String> {
    write_private(&settings_path(home), &json!({
        "enabled": s.enabled, "port": s.port,
        "syncPasswordHash": s.sync_password_hash, "lastSyncAt": s.last_sync_at,
    }).to_string())
}

/// Set the shared extension sync-password hash (one password for all
/// five web sidecars; set from the MuseAI page, propagated here).
pub fn set_shared_sync_password_hash(home: &Path, hash: &str) {
    // Never wipe a stored hash with an empty one (a sidecar whose
    // password was never set must not clear the shared password).
    if hash.is_empty() { return; }
    let mut s = load_settings(home);
    if s.sync_password_hash != hash {
        s.sync_password_hash = hash.to_string();
        let _ = save_settings(home, &s);
    }
}

fn config_field(home: &Path, key: &str) -> bool {
    let raw = std::fs::read_to_string(cookie_config_path(home)).unwrap_or_default();
    serde_json::from_str::<Value>(&raw).ok()
        .and_then(|v| v.get(key).and_then(|c| c.as_str()).map(|c| !c.trim().is_empty()))
        .unwrap_or(false)
}

/// Whitelisted cookie names present in the synced config (names only,
/// never values).
fn cookie_names(home: &Path) -> Vec<String> {
    let raw = std::fs::read_to_string(cookie_config_path(home)).unwrap_or_default();
    let cookie = serde_json::from_str::<Value>(&raw).ok()
        .and_then(|v| v.get("cookie").and_then(|c| c.as_str()).map(|c| c.to_string()))
        .unwrap_or_default();
    crate::webaccounts::filter_grok_cookie(&cookie)
        .split(';').filter_map(|p| p.trim().split_once('=')
            .map(|(n, _)| n.trim().to_string())).collect()
}

/// Register provider right after Claude Web (falling back to ChatGPT
/// Web, then MuseAI, then first).
pub fn ensure_provider(cfg: &mut Config, port: u16, enabled: bool) {
    let existing_key = cfg.providers.iter().find(|p| p.id == PROVIDER_ID)
        .map(|p| p.api_key.clone()).unwrap_or_default();
    cfg.providers.retain(|p| p.id != PROVIDER_ID);
    let provider = normalize_provider(&json!({
        "id": PROVIDER_ID, "name": "Grok Web (built-in)", "adapter": "openai-chat",
        "baseUrl": format!("http://127.0.0.1:{port}/v1"), "apiKey": existing_key,
        "models": MODELS, "enabled": enabled, "presetId": "grok-web-local",
        "allowLocal": true,
    }), None).expect("built-in Grok Web provider is always valid");
    let idx = cfg.providers.iter().position(|p| p.id == crate::claudeweb::PROVIDER_ID).map(|i| i + 1)
        .or_else(|| cfg.providers.iter().position(|p| p.id == crate::chatgptweb::PROVIDER_ID).map(|i| i + 1))
        .or_else(|| cfg.providers.iter().position(|p| p.id == crate::geminiweb::PROVIDER_ID).map(|i| i + 1))
        .or_else(|| cfg.providers.iter().position(|p| p.id == crate::museai::PROVIDER_ID).map(|i| i + 1)).unwrap_or(0);
    cfg.providers.insert(idx, provider);
}

fn persist_provider(state: &AppState, port: u16, enabled: bool) {
    state.with_inner(|inner| {
        ensure_provider(&mut inner.cfg, port, enabled);
        if let Ok(cfg) = save_config_to(&state.home, &inner.cfg) { inner.cfg = cfg; }
    });
}

fn find_script(home: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(p) = std::env::var("ULG_GROKWEB_SCRIPT") { candidates.push(PathBuf::from(p)); }
    if let Ok(d) = std::env::var("ULG_GROKWEB_DIR") { candidates.push(PathBuf::from(d).join("grok_web_api.py")); }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("grokweb").join("grok_web_api.py"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            candidates.push(d.join("grokweb").join("grok_web_api.py"));
            candidates.push(d.join("../grokweb/grok_web_api.py"));
            candidates.push(d.join("../../grokweb/grok_web_api.py"));
            candidates.push(d.join("../../../grokweb/grok_web_api.py"));
        }
    }
    candidates.push(dir(home).join("grok_web_api.py"));
    candidates.into_iter().find(|p| p.is_file())
}

fn child_status(state: &AppState) -> (bool, Option<u32>) {
    let mut guard = state.grokweb.child.lock().expect("grokweb lock");
    match guard.as_mut() {
        Some(child) => match child.try_wait() {
            Ok(Some(_)) => { *guard = None; (false, None) }
            Ok(None) => (true, Some(child.id())),
            Err(_) => (false, None),
        },
        None => (false, None),
    }
}

fn start_sidecar(state: &AppState, settings: &Settings) -> Result<(), String> {
    if child_status(state).0 { return Ok(()); }
    let script = find_script(&state.home).ok_or_else(|| {
        "Grok Web sidecar not found (grokweb/grok_web_api.py). Run the gateway \
         from the repository root or set ULG_GROKWEB_SCRIPT.".to_string()
    })?;
    let d = dir(&state.home);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let log = std::fs::OpenOptions::new().create(true).append(true)
        .open(d.join("grokweb.log")).map_err(|e| e.to_string())?;
    let log_err = log.try_clone().map_err(|e| e.to_string())?;
    let python = std::env::var("ULG_PYTHON").unwrap_or_else(|_| {
        if cfg!(windows) { "python".into() } else { "python3".into() }
    });
    let mut child = Command::new(&python)
        .arg(&script).arg("--port").arg(settings.port.to_string())
        .env("GROKWEB_CONFIG", cookie_config_path(&state.home))
        .env("GROKWEB_PORT", settings.port.to_string())
        .stdin(Stdio::null()).stdout(Stdio::from(log)).stderr(Stdio::from(log_err))
        .spawn().map_err(|e| format!("Could not start Grok Web sidecar with {python}: {e}"))?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], settings.port));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("Grok Web sidecar exited immediately ({status}). See {}.",
                d.join("grokweb.log").display()));
        }
        if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(200)).is_ok() { break; }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill(); let _ = child.wait();
            return Err(format!("Grok Web sidecar did not listen on port {} within 8s.", settings.port));
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    *state.grokweb.child.lock().expect("grokweb lock") = Some(child);
    *state.grokweb.started_at.lock().expect("grokweb lock") = Some(now_iso());
    Ok(())
}

fn stop_sidecar(state: &AppState) {
    let mut guard = state.grokweb.child.lock().expect("grokweb lock");
    if let Some(mut child) = guard.take() { let _ = child.kill(); let _ = child.wait(); }
    *state.grokweb.started_at.lock().expect("grokweb lock") = None;
}

fn status_payload(state: &AppState) -> Value {
    let settings = load_settings(&state.home);
    let (running, pid) = child_status(state);
    json!({
        "ok": true, "feature": "grokweb", "enabled": settings.enabled,
        "running": running, "pid": pid,
        "startedAt": state.grokweb.started_at.lock().expect("grokweb lock").clone(),
        "port": settings.port,
        "baseUrl": format!("http://127.0.0.1:{}/v1", settings.port),
        "gatewayModels": MODELS.iter().map(|m| format!("{PROVIDER_ID}/{m}")).collect::<Vec<_>>(),
        "models": MODELS, "providerId": PROVIDER_ID,
        "cookieConfigured": config_field(&state.home, "cookie"),
        "cookieNames": cookie_names(&state.home),
        "syncPasswordSet": !settings.sync_password_hash.is_empty(),
        "lastSyncAt": if settings.last_sync_at.is_empty() { Value::Null } else { json!(settings.last_sync_at) },
        "scriptFound": find_script(&state.home).is_some(),
        "configDir": dir(&state.home).display().to_string(),
    })
}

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
    persist_provider(&state, settings.port, false);
    json_response(200, status_payload(&state))
}

pub async fn api_config(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b, Err(e) => return error_response(e.status, &e.message),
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
    if let Err(e) = save_settings(&state.home, &settings) { return error_response(500, &e); }
    // One shared sync password for all five web sidecars. Only
    // propagate a set hash: an empty one would wipe the others.
    if !settings.sync_password_hash.is_empty() {
        crate::museai::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
        crate::geminiweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
        crate::chatgptweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
        crate::claudeweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
        crate::claudeweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
    }
    if port_changed && child_status(&state).0 {
        stop_sidecar(&state);
        if let Err(e) = start_sidecar(&state, &settings) { return error_response(502, &e); }
    }
    persist_provider(&state, settings.port, settings.enabled && child_status(&state).0);
    json_response(200, status_payload(&state))
}

pub async fn api_sync_password(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b, Err(e) => return error_response(e.status, &e.message),
    };
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    if password.len() < 6 {
        return error_response(400, "Sync password must be at least 6 characters.");
    }
    let mut settings = load_settings(&state.home);
    settings.sync_password_hash = hash_password(password);
    if let Err(e) = save_settings(&state.home, &settings) { return error_response(500, &e); }
    // One shared sync password for all five web sidecars.
    crate::museai::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
    crate::geminiweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
    crate::chatgptweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
    crate::claudeweb::set_shared_sync_password_hash(&state.home, &settings.sync_password_hash);
    json_response(200, status_payload(&state))
}

fn sync_error(status: u16, message: &str) -> Response {
    let mut res = json_response(status, json!({"ok": false, "error": message}));
    res.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse().expect("header"));
    res
}

pub async fn api_cookie_sync_options() -> Response {
    Response::builder().status(StatusCode::NO_CONTENT)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "POST, OPTIONS")
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "content-type")
        .body(Body::empty()).expect("response")
}

/// POST /api/grokweb/cookie-sync — { password, cookie, accountLabel? }
pub async fn api_cookie_sync(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v, Err(_) => return sync_error(400, "Request body is not valid JSON."),
    };
    let mut settings = load_settings(&state.home);
    if settings.sync_password_hash.is_empty() {
        // Fall back to the shared MuseAI hash (the password is set on
        // the MuseAI page and propagated; a sidecar that missed the
        // propagation must not 403 a correctly-passworded sync).
        let shared = crate::museai::shared_sync_password_hash(&state.home);
        if !shared.is_empty() {
            settings.sync_password_hash = shared;
            let _ = save_settings(&state.home, &settings);
        }
    }
    let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
    let cookie = body.get("cookie").and_then(|v| v.as_str()).unwrap_or("").trim();
    if cookie.is_empty() || cookie.len() > 65_536 {
        return sync_error(400, "Cookie is missing or unreasonably large.");
    }
    // Multi-account: a label (or an extra account's own password)
    // routes this sync into that account's isolated config.
    let label = body.get("accountLabel").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(spec) = crate::webaccounts::spec("grokweb") {
        match crate::webaccounts::resolve_sync_target(
            &state.home, spec, password, label) {
            crate::webaccounts::SyncTarget::Account(account) => {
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
    if settings.sync_password_hash.is_empty() {
        return sync_error(403, "Cookie sync is not set up yet. Set a sync password on the MuseAI page first.");
    }
    if !verify_password(&settings.sync_password_hash, password) {
        return sync_error(401, "Wrong sync password.");
    }
    let mut cfg: Value = std::fs::read_to_string(cookie_config_path(&state.home)).ok()
        .and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_else(|| json!({}));
    // Only whitelisted grok.com cookie names are ever stored.
    cfg["cookie"] = json!(crate::webaccounts::filter_grok_cookie(cookie));
    if let Err(e) = write_private(&cookie_config_path(&state.home), &cfg.to_string()) {
        return sync_error(500, &format!("Could not save the synced cookie: {e}"));
    }
    settings.last_sync_at = now_iso();
    let _ = save_settings(&state.home, &settings);
    json_response(200, json!({"ok": true, "syncedAt": settings.last_sync_at,
        "running": child_status(&state).0, "cookieNames": cookie_names(&state.home)}))
}

/// POST /api/grokweb/chat — OpenAI chat body proxied to the sidecar.
pub async fn api_chat(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let mut body = match parse_body(&bytes) {
        Ok(b) => b, Err(e) => return error_response(e.status, &e.message),
    };
    if body.get("model").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
        body["model"] = json!(MODELS[0]);
    }
    let settings = load_settings(&state.home);
    if !child_status(&state).0 {
        return error_response(409, "Grok Web is not running. Start it from the Grok Web page first.");
    }
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", settings.port);
    match state.client.post(&url).header("content-type", "application/json").json(&body).send().await {
        Ok(res) => {
            let status = res.status().as_u16();
            match res.bytes().await {
                Ok(b) => Response::builder()
                    .status(StatusCode::from_u16(status).unwrap_or(StatusCode::OK))
                    .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(Body::from(b)).expect("response"),
                Err(e) => error_response(502, &format!("Grok Web sidecar read failed: {e}")),
            }
        }
        Err(e) => error_response(502, &format!("Grok Web sidecar unreachable: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_after_claudeweb_and_idempotent() {
        let mut cfg = Config::default();
        crate::museai::ensure_provider(&mut cfg, crate::museai::DEFAULT_PORT, true);
        crate::geminiweb::ensure_provider(&mut cfg, crate::geminiweb::DEFAULT_PORT, true);
        crate::chatgptweb::ensure_provider(&mut cfg, crate::chatgptweb::DEFAULT_PORT, true);
        crate::claudeweb::ensure_provider(&mut cfg, crate::claudeweb::DEFAULT_PORT, true);
        ensure_provider(&mut cfg, DEFAULT_PORT, true);
        assert_eq!(cfg.providers[4].id, PROVIDER_ID);
        assert_eq!(cfg.providers[4].base_url, "http://127.0.0.1:8770/v1");
        assert_eq!(cfg.providers[4].models, MODELS);
        ensure_provider(&mut cfg, 9997, false);
        assert_eq!(cfg.providers.iter().filter(|p| p.id == PROVIDER_ID).count(), 1);
        assert!(!cfg.providers[4].enabled);
    }
}
