//! Multi-account pool for the built-in web providers (MuseAI, Gemini
//! Web, ChatGPT Web, Claude Web, Grok Web).
//!
//! Each provider keeps its original single-account behaviour as the
//! **default account**: the shared sync password and the config in
//! `~/.urmate-gateway/<provider>/config.json`, served by the sidecar
//! instance the provider page starts. Extra accounts added from the
//! dashboard each get:
//!
//! - their own label and sync password (only a salted hash is stored;
//!   a generated password is returned exactly once, at creation),
//! - an isolated config directory
//!   `~/.urmate-gateway/<provider>/accounts/<id>/config.json` (0600),
//! - their own sidecar instance on their own port, started on demand.
//!
//! A second Chrome profile running the extension with that account's
//! label + password therefore joins as a second account. Routing
//! expands a web-provider attempt into one attempt per usable account,
//! ordered round-robin and skipping paused, exhausted and
//! cooling-down accounts; a 401/403/429 from an account cools it down
//! (429 also marks it exhausted until the cooldown passes or it is
//! resumed). Cookie, token and password values are never returned by
//! any API here — only labels, flags and timestamps.
//!
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::Response;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::config::Provider;
use crate::museai::{hash_password, verify_password};
use crate::server::{error_response, json_response, parse_body, AppState};
use crate::util::{now_iso, now_unix, random_hex, slugify};

#[derive(Clone, Copy)]
pub struct Spec {
    pub key: &'static str,
    pub provider_id: &'static str,
    pub name: &'static str,
    pub script_dir: &'static str,
    pub script_file: &'static str,
    pub env_script: &'static str,
    pub env_dir: &'static str,
    /// Env var naming the config *file* (empty for MuseAI, which takes
    /// a config *directory* via MUSEAI_CONFIG_DIR).
    pub env_config: &'static str,
    pub env_port: &'static str,
    pub base_port: u16,
    pub default_model: &'static str,
    /// Extra (from, to) cookie-sync fields stored beside the cookie.
    pub sync_fields: &'static [(&'static str, &'static str)],
}

pub const SPECS: &[Spec] = &[
    Spec { key: "museai", provider_id: "museai", name: "MuseAI",
           script_dir: "museai", script_file: "museai_api.py",
           env_script: "ULG_MUSEAI_SCRIPT", env_dir: "ULG_MUSEAI_DIR",
           env_config: "", env_port: "MUSEAI_PORT", base_port: 8766,
           default_model: "museai-chat", sync_fields: &[] },
    Spec { key: "geminiweb", provider_id: "geminiweb", name: "Gemini Web",
           script_dir: "geminiweb", script_file: "gemini_web_api.py",
           env_script: "ULG_GEMINIWEB_SCRIPT", env_dir: "ULG_GEMINIWEB_DIR",
           env_config: "GEMINIWEB_CONFIG", env_port: "GEMINIWEB_PORT",
           base_port: 8767, default_model: "gemini-auto",
           sync_fields: &[("xsrfToken", "xsrf_token"), ("geminiBl", "gemini_bl"),
                          ("authUser", "auth_user"), ("geminiSid", "gemini_sid")] },
    Spec { key: "chatgptweb", provider_id: "chatgptweb", name: "ChatGPT Web",
           script_dir: "chatgptweb", script_file: "chatgpt_web_api.py",
           env_script: "ULG_CHATGPTWEB_SCRIPT", env_dir: "ULG_CHATGPTWEB_DIR",
           env_config: "CHATGPTWEB_CONFIG", env_port: "CHATGPTWEB_PORT",
           base_port: 8768, default_model: "latest",
           sync_fields: &[("deviceId", "device_id"), ("language", "language")] },
    Spec { key: "claudeweb", provider_id: "claudeweb", name: "Claude Web",
           script_dir: "claudeweb", script_file: "claude_web_api.py",
           env_script: "ULG_CLAUDEWEB_SCRIPT", env_dir: "ULG_CLAUDEWEB_DIR",
           env_config: "CLAUDEWEB_CONFIG", env_port: "CLAUDEWEB_PORT",
           base_port: 8769, default_model: "claude-sonnet-5.6",
           sync_fields: &[("timezone", "timezone"), ("proxy", "proxy"),
                          ("userAgent", "user_agent")] },
    Spec { key: "grokweb", provider_id: "grokweb", name: "Grok Web",
           script_dir: "grokweb", script_file: "grok_web_api.py",
           env_script: "ULG_GROKWEB_SCRIPT", env_dir: "ULG_GROKWEB_DIR",
           env_config: "GROKWEB_CONFIG", env_port: "GROKWEB_PORT",
           base_port: 8770, default_model: "grok-fast", sync_fields: &[] },
];

pub fn spec(key: &str) -> Option<&'static Spec> {
    let key = match key.trim().to_lowercase().as_str() {
        "muse" | "museai" => "museai",
        "gemini" | "geminiweb" | "gemini-web" => "geminiweb",
        "chatgpt" | "chatgptweb" | "chatgpt-web" => "chatgptweb",
        "claude" | "claudeweb" | "claude-web" => "claudeweb",
        "grok" | "grokweb" | "grok-web" => "grokweb",
        _ => return None,
    };
    SPECS.iter().find(|s| s.key == key)
}

pub fn spec_for_provider(provider_id: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.provider_id == provider_id)
}

#[derive(Default)]
pub struct WebAccountsState {
    children: Mutex<HashMap<String, Child>>,
    counters: Mutex<HashMap<String, usize>>,
}

#[derive(Clone, Debug)]
pub struct Account {
    pub id: String,
    pub label: String,
    pub password_hash: String,
    pub paused: bool,
    pub exhausted: bool,
    pub cooldown_until_unix: i64,
    pub last_sync_at: String,
    pub port: u16,
    pub created_at: String,
}

impl Account {
    pub fn usable(&self, now: i64) -> bool {
        !self.paused && self.cooldown_until_unix <= now
            && !(self.exhausted && self.cooldown_until_unix > now)
    }
    fn to_stored(&self) -> Value {
        json!({
            "id": self.id, "label": self.label,
            "passwordHash": self.password_hash, "paused": self.paused,
            "exhausted": self.exhausted,
            "cooldownUntilUnix": self.cooldown_until_unix,
            "lastSyncAt": self.last_sync_at, "port": self.port,
            "createdAt": self.created_at,
        })
    }
    fn from_stored(v: &Value) -> Option<Account> {
        let id = v.get("id")?.as_str()?.to_string();
        Some(Account {
            label: v.get("label").and_then(|x| x.as_str()).unwrap_or(&id).to_string(),
            id,
            password_hash: v.get("passwordHash").and_then(|x| x.as_str())
                .unwrap_or("").to_string(),
            paused: v.get("paused").and_then(|x| x.as_bool()).unwrap_or(false),
            exhausted: v.get("exhausted").and_then(|x| x.as_bool()).unwrap_or(false),
            cooldown_until_unix: v.get("cooldownUntilUnix")
                .and_then(|x| x.as_i64()).unwrap_or(0),
            last_sync_at: v.get("lastSyncAt").and_then(|x| x.as_str())
                .unwrap_or("").to_string(),
            port: v.get("port").and_then(|x| x.as_u64())
                .filter(|p| (1024..=65535).contains(p)).unwrap_or(0) as u16,
            created_at: v.get("createdAt").and_then(|x| x.as_str())
                .unwrap_or("").to_string(),
        })
    }
}

fn provider_dir(home: &FsPath, spec: &Spec) -> PathBuf { home.join(spec.key) }
fn accounts_path(home: &FsPath, spec: &Spec) -> PathBuf {
    provider_dir(home, spec).join("accounts.json")
}
pub fn account_dir(home: &FsPath, spec: &Spec, id: &str) -> PathBuf {
    provider_dir(home, spec).join("accounts").join(id)
}
pub fn account_config_path(home: &FsPath, spec: &Spec, id: &str) -> PathBuf {
    account_dir(home, spec, id).join("config.json")
}

fn write_private(path: &FsPath, contents: &str) -> Result<(), String> {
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

pub fn load_accounts(home: &FsPath, spec: &Spec) -> Vec<Account> {
    let raw = std::fs::read_to_string(accounts_path(home, spec)).unwrap_or_default();
    let v: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    v.get("accounts").and_then(|a| a.as_array())
        .map(|items| items.iter().filter_map(Account::from_stored).collect())
        .unwrap_or_default()
}

fn save_accounts(home: &FsPath, spec: &Spec, accounts: &[Account]) -> Result<(), String> {
    write_private(&accounts_path(home, spec), &json!({
        "accounts": accounts.iter().map(|a| a.to_stored()).collect::<Vec<_>>()
    }).to_string())
}

fn settings_value(home: &FsPath, spec: &Spec) -> Value {
    let raw = std::fs::read_to_string(provider_dir(home, spec).join("settings.json"))
        .unwrap_or_default();
    serde_json::from_str(&raw).unwrap_or_else(|_| json!({}))
}

pub fn default_port(home: &FsPath, spec: &Spec) -> u16 {
    settings_value(home, spec).get("port").and_then(|p| p.as_u64())
        .filter(|p| (1024..=65535).contains(p))
        .map(|p| p as u16).unwrap_or(spec.base_port)
}

fn default_password_hash(home: &FsPath, spec: &Spec) -> String {
    let own = settings_value(home, spec).get("syncPasswordHash")
        .and_then(|x| x.as_str()).unwrap_or("").to_string();
    if !own.is_empty() {
        return own;
    }
    crate::museai::shared_sync_password_hash(home)
}

fn cookie_configured_at(path: &FsPath) -> bool {
    let raw = std::fs::read_to_string(path).unwrap_or_default();
    serde_json::from_str::<Value>(&raw).ok()
        .and_then(|v| v.get("cookie").and_then(|c| c.as_str())
            .map(|c| !c.trim().is_empty()))
        .unwrap_or(false)
}

fn child_running(state: &AppState, spec: &Spec, id: &str) -> bool {
    let key = format!("{}:{id}", spec.key);
    let mut guard = state.web_accounts.children.lock().expect("web accounts lock");
    match guard.get_mut(&key) {
        Some(child) => match child.try_wait() {
            Ok(Some(_)) => { guard.remove(&key); false }
            Ok(None) => true,
            Err(_) => false,
        },
        None => false,
    }
}

fn public_account(state: &AppState, spec: &Spec, account: &Account) -> Value {
    let now = now_unix();
    json!({
        "id": account.id, "label": account.label, "isDefault": false,
        "paused": account.paused,
        "exhausted": account.exhausted && account.cooldown_until_unix > now,
        "cooldownUntilUnix": account.cooldown_until_unix,
        "usable": account.usable(now),
        "port": account.port,
        "baseUrl": format!("http://127.0.0.1:{}/v1", account.port),
        "cookieConfigured": cookie_configured_at(
            &account_config_path(&state.home, spec, &account.id)),
        "passwordSet": !account.password_hash.is_empty(),
        "running": child_running(state, spec, &account.id),
        "lastSyncAt": if account.last_sync_at.is_empty() { Value::Null }
                      else { json!(account.last_sync_at) },
        "createdAt": account.created_at,
    })
}

fn public_default(state: &AppState, spec: &Spec) -> Value {
    let port = default_port(&state.home, spec);
    let last = settings_value(&state.home, spec).get("lastSyncAt")
        .and_then(|x| x.as_str()).unwrap_or("").to_string();
    json!({
        "id": "default", "label": "Default", "isDefault": true,
        "paused": false, "exhausted": false, "cooldownUntilUnix": 0,
        "usable": true, "port": port,
        "baseUrl": format!("http://127.0.0.1:{port}/v1"),
        "cookieConfigured": cookie_configured_at(
            &provider_dir(&state.home, spec).join("config.json")),
        "passwordSet": !default_password_hash(&state.home, spec).is_empty(),
        "running": Value::Null,
        "lastSyncAt": if last.is_empty() { Value::Null } else { json!(last) },
        "createdAt": Value::Null,
    })
}

pub fn accounts_payload(state: &AppState, spec: &Spec) -> Value {
    let mut accounts = vec![public_default(state, spec)];
    accounts.extend(load_accounts(&state.home, spec).iter()
        .map(|a| public_account(state, spec, a)));
    json!({"ok": true, "provider": spec.key, "providerId": spec.provider_id,
           "name": spec.name, "accounts": accounts,
           "note": "The default account uses the shared sync password. \
                    Extra accounts each have their own label, sync \
                    password, config and sidecar instance; requests \
                    rotate round-robin across usable accounts."})
}

// ------------------------------------------------------------ sidecar runs

fn find_script(home: &FsPath, spec: &Spec) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(p) = std::env::var(spec.env_script) { candidates.push(PathBuf::from(p)); }
    if let Ok(d) = std::env::var(spec.env_dir) {
        candidates.push(PathBuf::from(d).join(spec.script_file));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(spec.script_dir).join(spec.script_file));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            candidates.push(d.join(spec.script_dir).join(spec.script_file));
            candidates.push(d.join(format!("../{}/{}", spec.script_dir, spec.script_file)));
            candidates.push(d.join(format!("../../{}/{}", spec.script_dir, spec.script_file)));
            candidates.push(d.join(format!("../../../{}/{}", spec.script_dir, spec.script_file)));
        }
    }
    candidates.push(provider_dir(home, spec).join(spec.script_file));
    candidates.into_iter().find(|p| p.is_file())
}

/// Start (or confirm) the isolated sidecar instance for an extra
/// account. The default account's instance is owned by the provider
/// module and is never touched here.
pub fn ensure_account_running(
    state: &AppState, spec: &Spec, account: &Account,
) -> Result<(), String> {
    if child_running(state, spec, &account.id) {
        return Ok(());
    }
    let script = find_script(&state.home, spec).ok_or_else(|| format!(
        "{} sidecar not found ({}/{}). Run the gateway from the repository \
         root or set {}.", spec.name, spec.script_dir, spec.script_file,
        spec.env_script))?;
    let dir = account_dir(&state.home, spec, &account.id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let log = std::fs::OpenOptions::new().create(true).append(true)
        .open(dir.join("sidecar.log")).map_err(|e| e.to_string())?;
    let log_err = log.try_clone().map_err(|e| e.to_string())?;
    let python = std::env::var("ULG_PYTHON").unwrap_or_else(|_| {
        if cfg!(windows) { "python".into() } else { "python3".into() }
    });
    let mut cmd = Command::new(&python);
    cmd.arg(&script).arg("--port").arg(account.port.to_string())
        .env(spec.env_port, account.port.to_string())
        .stdin(Stdio::null()).stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    if spec.key == "museai" {
        cmd.env("MUSEAI_CONFIG_DIR", &dir)
            .env("MUSEAI_MEDIA_DIR", dir.join("generated"));
    } else {
        cmd.env(spec.env_config, account_config_path(&state.home, spec, &account.id));
    }
    let mut child = cmd.spawn().map_err(|e| format!(
        "Could not start {} sidecar for account \"{}\" with {python}: {e}",
        spec.name, account.label))?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], account.port));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "{} sidecar for account \"{}\" exited immediately ({status}). \
                 See {}.", spec.name, account.label,
                dir.join("sidecar.log").display()));
        }
        if std::net::TcpStream::connect_timeout(
            &addr, std::time::Duration::from_millis(200)).is_ok() {
            break;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{} sidecar for account \"{}\" did not listen on port {} \
                 within 8s.", spec.name, account.label, account.port));
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    state.web_accounts.children.lock().expect("web accounts lock")
        .insert(format!("{}:{}", spec.key, account.id), child);
    Ok(())
}

fn stop_account(state: &AppState, spec: &Spec, id: &str) {
    let key = format!("{}:{id}", spec.key);
    if let Some(mut child) = state.web_accounts.children
        .lock().expect("web accounts lock").remove(&key) {
        let _ = child.kill();
        let _ = child.wait();
    }
}

// ---------------------------------------------------------------- routing

/// Expand one web-provider attempt into per-account attempts in
/// round-robin order (usable accounts only). With no extra accounts
/// the attempt is returned unchanged, so single-account setups behave
/// exactly as before. Extra-account sidecars are started on demand;
/// an account whose sidecar cannot start is skipped for this request
/// (and cooled down) rather than failing the whole request.
pub fn expand_attempts(
    state: &AppState,
    attempts: Vec<(Provider, String, String)>,
) -> Vec<(Provider, String, String)> {
    let mut out = Vec::new();
    for (provider, model, display) in attempts {
        let Some(spec) = spec_for_provider(&provider.id) else {
            out.push((provider, model, display));
            continue;
        };
        let accounts = load_accounts(&state.home, spec);
        if accounts.is_empty() {
            out.push((provider, model, display));
            continue;
        }
        let now = now_unix();
        // (account id or "default", port) in stored order.
        let mut slots: Vec<(String, u16)> = vec![
            ("default".to_string(), default_port(&state.home, spec))];
        for account in &accounts {
            if account.usable(now) {
                slots.push((account.id.clone(), account.port));
            }
        }
        if slots.len() == 1 && accounts.iter().all(|a| !a.usable(now)) {
            // Every extra account is paused/exhausted/cooling: the
            // default account still serves.
            out.push((provider, model, display));
            continue;
        }
        let cursor = {
            let mut counters = state.web_accounts.counters
                .lock().expect("web accounts lock");
            let entry = counters.entry(spec.key.to_string()).or_insert(0);
            let cursor = *entry;
            *entry = entry.wrapping_add(1);
            cursor
        };
        let ordered = rotation_order(slots.len(), cursor);
        for index in ordered {
            let (account_id, port) = &slots[index];
            if account_id != "default" {
                let account = accounts.iter()
                    .find(|a| &a.id == account_id).expect("slot account");
                if let Err(e) = ensure_account_running(state, spec, account) {
                    mark_account_error(state, spec, account_id, 502);
                    state.with_inner(|inner| inner.usage.log(
                        "warn",
                        &format!("Web account {}/{} sidecar start failed: {e}",
                                 spec.key, account.label),
                        json!({"provider": spec.provider_id})));
                    continue;
                }
            }
            let mut clone = provider.clone();
            clone.base_url = format!("http://127.0.0.1:{port}/v1");
            clone.quirks.insert("webAccountId".into(), json!(account_id));
            out.push((clone, model.clone(), display.clone()));
        }
    }
    out
}

/// Round-robin order: start at the cursor, wrap once.
pub fn rotation_order(len: usize, cursor: usize) -> Vec<usize> {
    if len == 0 {
        return Vec::new();
    }
    (0..len).map(|i| (cursor + i) % len).collect()
}

/// Cool an account down after an upstream error. 429 also marks it
/// exhausted; both clear when the cooldown passes or on resume.
pub fn mark_account_error(state: &AppState, spec: &Spec, id: &str, status: u16) {
    if id == "default" || !matches!(status, 401 | 403 | 429 | 502 | 503) {
        return;
    }
    let mut accounts = load_accounts(&state.home, spec);
    if let Some(account) = accounts.iter_mut().find(|a| a.id == id) {
        let seconds = match status { 429 => 300, 401 | 403 => 300, _ => 60 };
        account.cooldown_until_unix = now_unix() + seconds;
        if status == 429 {
            account.exhausted = true;
        }
        let _ = save_accounts(&state.home, spec, &accounts);
    }
}

/// Called by the server when an attempt fails: if the attempt was a
/// web-account attempt, cool that account down.
pub fn note_attempt_error(state: &AppState, provider: &Provider, status: u16) {
    let Some(spec) = spec_for_provider(&provider.id) else { return };
    if let Some(id) = provider.quirks.get("webAccountId")
        .and_then(|v| v.as_str()) {
        mark_account_error(state, spec, id, status);
    }
}

// ------------------------------------------------------------- cookie sync

pub enum SyncTarget {
    /// Shared-password default account: the provider module's existing
    /// handler performs its own auth and write.
    Default,
    /// Extra account matched by label and/or its own password.
    Account(Account),
    /// A label was given but does not match, or the password does not
    /// match the labelled account.
    Rejected(u16, String),
}

/// Route an extension cookie-sync to an account. A label selects the
/// account (password must match that account); without a label, a
/// password matching an extra account (and not the shared default
/// password) routes there, so a second Chrome profile joins as a
/// second account either way.
pub fn resolve_sync_target(
    home: &FsPath, spec: &Spec, password: &str, label: &str,
) -> SyncTarget {
    let label = label.trim();
    let accounts = load_accounts(home, spec);
    if !label.is_empty() && !label.eq_ignore_ascii_case("default") {
        let Some(account) = accounts.iter().find(|a|
            a.label.eq_ignore_ascii_case(label) || a.id == slugify(label))
        else {
            return SyncTarget::Rejected(404, format!(
                "No {} account labelled \"{label}\". Add it on the {} page \
                 first, then sync again.", spec.name, spec.name));
        };
        if !verify_password(&account.password_hash, password) {
            return SyncTarget::Rejected(401, format!(
                "Wrong sync password for {} account \"{}\".",
                spec.name, account.label));
        }
        return SyncTarget::Account(account.clone());
    }
    if !password.is_empty() {
        let default_hash = default_password_hash(home, spec);
        let matches_default = !default_hash.is_empty()
            && verify_password(&default_hash, password);
        if !matches_default {
            if let Some(account) = accounts.iter()
                .find(|a| verify_password(&a.password_hash, password)) {
                return SyncTarget::Account(account.clone());
            }
        }
    }
    SyncTarget::Default
}

/// Write a synced cookie (+ provider sync fields) into an extra
/// account's isolated config and stamp its last-sync time.
pub fn write_account_cookie(
    home: &FsPath, spec: &Spec, account: &Account, body: &Value, cookie: &str,
) -> Result<String, String> {
    let path = account_config_path(home, spec, &account.id);
    let mut cfg: Value = std::fs::read_to_string(&path).ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_else(|| json!({}));
    cfg["cookie"] = json!(cookie);
    for (from, to) in spec.sync_fields {
        if let Some(v) = body.get(from) {
            if v.as_str().map(|s| !s.trim().is_empty() && s.len() <= 4096)
                .unwrap_or(false) {
                cfg[to] = v.clone();
            }
        }
    }
    // Grok keeps only whitelisted cookie names; filter on write so a
    // stored config never carries anything else.
    if spec.key == "grokweb" {
        cfg["cookie"] = json!(filter_grok_cookie(cookie));
    }
    write_private(&path, &cfg.to_string())?;
    let synced_at = now_iso();
    let mut accounts = load_accounts(home, spec);
    if let Some(stored) = accounts.iter_mut().find(|a| a.id == account.id) {
        stored.last_sync_at = synced_at.clone();
        // A fresh sync is the fix for an exhausted/cooled account.
        stored.exhausted = false;
        stored.cooldown_until_unix = 0;
        let _ = save_accounts(home, spec, &accounts);
    }
    Ok(synced_at)
}

pub fn filter_grok_cookie(header: &str) -> String {
    const WHITELIST: [&str; 7] = ["sso", "sso-rw", "x-userid",
        "cf_clearance", "__cf_bm", "grok_device_id", "_cfuvid"];
    let mut found: Vec<(&str, &str)> = Vec::new();
    for part in header.split(';') {
        if let Some((name, value)) = part.trim().split_once('=') {
            let name = name.trim();
            if WHITELIST.contains(&name) && !value.trim().is_empty()
                && !found.iter().any(|(n, _)| *n == name) {
                found.push((name, value.trim()));
            }
        }
    }
    WHITELIST.iter()
        .filter_map(|name| found.iter().find(|(n, _)| n == name)
            .map(|(n, v)| format!("{n}={v}")))
        .collect::<Vec<_>>().join("; ")
}

// ------------------------------------------------------------- HTTP handlers

fn spec_or_404(provider: &str) -> Result<&'static Spec, Response> {
    spec(provider).ok_or_else(|| error_response(404, &format!(
        "Unknown web provider \"{provider}\". Use museai, geminiweb, \
         chatgptweb, claudeweb or grokweb.")))
}

pub async fn api_list(
    State(state): State<Arc<AppState>>, Path(provider): Path<String>,
) -> Response {
    match spec_or_404(&provider) {
        Ok(spec) => json_response(200, accounts_payload(&state, spec)),
        Err(e) => e,
    }
}

/// POST /api/web-accounts/:provider — { label, password? }
/// Without a password one is generated and returned exactly once.
pub async fn api_create(
    State(state): State<Arc<AppState>>, Path(provider): Path<String>,
    bytes: Bytes,
) -> Response {
    let spec = match spec_or_404(&provider) { Ok(s) => s, Err(e) => return e };
    let body = match parse_body(&bytes) {
        Ok(b) => b, Err(e) => return error_response(e.status, &e.message),
    };
    let label = body.get("label").and_then(|v| v.as_str())
        .unwrap_or("").trim().chars().take(80).collect::<String>();
    if label.is_empty() || label.eq_ignore_ascii_case("default") {
        return error_response(400,
            "Account label is required (and cannot be \"Default\").");
    }
    let mut accounts = load_accounts(&state.home, spec);
    if accounts.iter().any(|a| a.label.eq_ignore_ascii_case(&label)) {
        return error_response(409, &format!(
            "A {} account labelled \"{label}\" already exists.", spec.name));
    }
    let supplied = body.get("password").and_then(|v| v.as_str())
        .unwrap_or("").to_string();
    let (password, generated) = if supplied.is_empty() {
        (format!("ulg-{}", random_hex(12)), true)
    } else if supplied.len() < 6 {
        return error_response(400,
            "Account sync password must be at least 6 characters.");
    } else {
        (supplied, false)
    };
    let base_id = slugify(&label);
    let mut id = if base_id.is_empty() { "account".to_string() } else { base_id };
    if accounts.iter().any(|a| a.id == id) {
        id = format!("{id}-{}", random_hex(3));
    }
    // Port: first free slot above the provider base port that no other
    // account of any provider uses.
    let used: Vec<u16> = SPECS.iter()
        .flat_map(|s| load_accounts(&state.home, s))
        .map(|a| a.port).collect();
    let mut port = spec.base_port + 100;
    while used.contains(&port) || port == default_port(&state.home, spec) {
        port += 1;
    }
    let account = Account {
        id, label, password_hash: hash_password(&password),
        paused: false, exhausted: false, cooldown_until_unix: 0,
        last_sync_at: String::new(), port, created_at: now_iso(),
    };
    accounts.push(account.clone());
    if let Err(e) = save_accounts(&state.home, spec, &accounts) {
        return error_response(500, &e);
    }
    let mut payload = accounts_payload(&state, spec);
    payload["account"] = public_account(&state, spec, &account);
    if generated {
        // Shown once, at creation, so it can be entered in the
        // extension on the second Chrome profile. Only its hash is
        // stored; it is never returned again.
        payload["generatedPassword"] = json!(password);
        payload["generatedPasswordNote"] = json!(
            "Copy this password now — it is shown once. Enter it with \
             the account label in the extension on the second Chrome \
             profile.");
    }
    json_response(201, payload)
}

fn find_account(
    state: &AppState, spec: &Spec, id: &str,
) -> Result<(Vec<Account>, usize), Response> {
    if id == "default" {
        return Err(error_response(400,
            "The default account cannot be removed, paused or tested here; \
             manage it from the provider page."));
    }
    let accounts = load_accounts(&state.home, spec);
    match accounts.iter().position(|a| a.id == id) {
        Some(index) => Ok((accounts, index)),
        None => Err(error_response(404, &format!(
            "No {} account \"{id}\".", spec.name))),
    }
}

pub async fn api_delete(
    State(state): State<Arc<AppState>>,
    Path((provider, id)): Path<(String, String)>,
) -> Response {
    let spec = match spec_or_404(&provider) { Ok(s) => s, Err(e) => return e };
    let (mut accounts, index) = match find_account(&state, spec, &id) {
        Ok(v) => v, Err(e) => return e,
    };
    let removed = accounts.remove(index);
    stop_account(&state, spec, &id);
    if let Err(e) = save_accounts(&state.home, spec, &accounts) {
        return error_response(500, &e);
    }
    // Remove the isolated config (it holds a synced cookie).
    let _ = std::fs::remove_dir_all(account_dir(&state.home, spec, &id));
    let mut payload = accounts_payload(&state, spec);
    payload["deleted"] = json!(removed.id);
    json_response(200, payload)
}

async fn set_paused(
    state: &AppState, provider: &str, id: &str, paused: bool,
) -> Response {
    let spec = match spec_or_404(provider) { Ok(s) => s, Err(e) => return e };
    let (mut accounts, index) = match find_account(state, spec, id) {
        Ok(v) => v, Err(e) => return e,
    };
    accounts[index].paused = paused;
    if !paused {
        // Resume also clears exhaustion/cooldown.
        accounts[index].exhausted = false;
        accounts[index].cooldown_until_unix = 0;
    }
    if let Err(e) = save_accounts(&state.home, spec, &accounts) {
        return error_response(500, &e);
    }
    json_response(200, accounts_payload(state, spec))
}

pub async fn api_pause(
    State(state): State<Arc<AppState>>,
    Path((provider, id)): Path<(String, String)>,
) -> Response {
    set_paused(&state, &provider, &id, true).await
}

pub async fn api_resume(
    State(state): State<Arc<AppState>>,
    Path((provider, id)): Path<(String, String)>,
) -> Response {
    set_paused(&state, &provider, &id, false).await
}

/// POST /api/web-accounts/:provider/:id/test — start the account's
/// sidecar if needed and run a real chat probe ("Reply with exactly:
/// OK") against it.
pub async fn api_test(
    State(state): State<Arc<AppState>>,
    Path((provider, id)): Path<(String, String)>,
) -> Response {
    let spec = match spec_or_404(&provider) { Ok(s) => s, Err(e) => return e };
    let (accounts, index) = match find_account(&state, spec, &id) {
        Ok(v) => v, Err(e) => return e,
    };
    let account = accounts[index].clone();
    if let Err(e) = ensure_account_running(&state, spec, &account) {
        return json_response(200, json!({"ok": false, "provider": spec.key,
            "account": public_account(&state, spec, &account), "error": e}));
    }
    let started = std::time::Instant::now();
    let url = format!("http://127.0.0.1:{}/v1/chat/completions", account.port);
    let body = json!({"model": spec.default_model, "messages": [
        {"role": "user", "content": "Reply with exactly: OK"}]});
    let result = state.client.post(&url)
        .header("content-type", "application/json").json(&body)
        .timeout(std::time::Duration::from_secs(90)).send().await;
    let latency = started.elapsed().as_millis() as i64;
    match result {
        Ok(res) => {
            let status = res.status().as_u16();
            let data: Value = res.json().await.unwrap_or_else(|_| json!({}));
            let reply = data.get("choices").and_then(|c| c.get(0))
                .and_then(|c| c.get("message")).and_then(|m| m.get("content"))
                .and_then(|v| v.as_str()).unwrap_or("").to_string();
            let ok = (200..300).contains(&status) && !reply.trim().is_empty();
            if !ok {
                mark_account_error(&state, spec, &id, status);
            }
            json_response(200, json!({"ok": ok, "status": status,
                "latencyMs": latency, "provider": spec.key,
                "account": public_account(&state, spec, &account),
                "reply": reply.chars().take(200).collect::<String>(),
                "error": if ok { Value::Null } else {
                    data.get("error").cloned().unwrap_or(json!("empty reply")) }}))
        }
        Err(e) => {
            mark_account_error(&state, spec, &id, 502);
            json_response(200, json!({"ok": false, "status": 502,
                "latencyMs": latency, "provider": spec.key,
                "account": public_account(&state, spec, &account),
                "error": format!("Account sidecar unreachable: {e}")}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ulg-webaccounts-{name}-{}", random_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn account(id: &str, label: &str, password: &str, port: u16) -> Account {
        Account { id: id.into(), label: label.into(),
                  password_hash: hash_password(password), paused: false,
                  exhausted: false, cooldown_until_unix: 0,
                  last_sync_at: String::new(), port,
                  created_at: now_iso() }
    }

    #[test]
    fn rotation_is_round_robin() {
        assert_eq!(rotation_order(3, 0), vec![0, 1, 2]);
        assert_eq!(rotation_order(3, 1), vec![1, 2, 0]);
        assert_eq!(rotation_order(3, 4), vec![1, 2, 0]);
        assert_eq!(rotation_order(1, 7), vec![0]);
        assert!(rotation_order(0, 0).is_empty());
    }

    #[test]
    fn usable_skips_paused_exhausted_and_cooling() {
        let now = 1_000_000;
        let mut a = account("a", "A", "secret-a", 9001);
        assert!(a.usable(now));
        a.paused = true;
        assert!(!a.usable(now));
        a.paused = false;
        a.exhausted = true;
        a.cooldown_until_unix = now + 60;
        assert!(!a.usable(now));
        // Exhaustion clears with the cooldown.
        assert!(a.usable(now + 61));
        a.exhausted = false;
        a.cooldown_until_unix = now + 60;
        assert!(!a.usable(now));
    }

    #[test]
    fn sync_routing_by_label_and_password_is_isolated() {
        let home = temp_home("sync");
        let spec = spec("grokweb").unwrap();
        let second = account("work", "Work", "work-password", 8870);
        save_accounts(&home, spec, &[second.clone()]).unwrap();
        // Label + its password -> the extra account.
        match resolve_sync_target(&home, spec, "work-password", "Work") {
            SyncTarget::Account(a) => assert_eq!(a.id, "work"),
            _ => panic!("labelled sync must route to the account"),
        }
        // Wrong password for the label -> rejected, never default.
        match resolve_sync_target(&home, spec, "nope-nope", "Work") {
            SyncTarget::Rejected(status, _) => assert_eq!(status, 401),
            _ => panic!("wrong account password must be rejected"),
        }
        // Unknown label -> rejected with guidance.
        match resolve_sync_target(&home, spec, "work-password", "Ghost") {
            SyncTarget::Rejected(status, _) => assert_eq!(status, 404),
            _ => panic!("unknown label must be rejected"),
        }
        // No label: the account's own password still routes there
        // (second Chrome profile), a foreign password stays default
        // (the provider handler then rejects it against the shared
        // password).
        match resolve_sync_target(&home, spec, "work-password", "") {
            SyncTarget::Account(a) => assert_eq!(a.id, "work"),
            _ => panic!("password-only sync must route to the account"),
        }
        match resolve_sync_target(&home, spec, "shared-password", "") {
            SyncTarget::Default => {}
            _ => panic!("unknown password must fall through to default"),
        }
        // Cookie write lands only in the account's isolated config,
        // Grok-whitelisted.
        let body = json!({"password": "work-password", "accountLabel": "Work"});
        write_account_cookie(&home, spec, &second, &body,
                             "sso=aaa; evil=drop; x-userid=u1").unwrap();
        let stored = std::fs::read_to_string(
            account_config_path(&home, spec, "work")).unwrap();
        assert!(stored.contains("sso=aaa"));
        assert!(!stored.contains("evil"));
        assert!(!provider_dir(&home, spec).join("config.json").exists());
        // Stored accounts never carry the raw password.
        let stored_accounts = std::fs::read_to_string(
            accounts_path(&home, spec)).unwrap();
        assert!(!stored_accounts.contains("work-password"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn grok_cookie_filter_whitelists() {
        assert_eq!(
            filter_grok_cookie("sso=a; nope=x; cf_clearance=b; sso=dup"),
            "sso=a; cf_clearance=b");
        assert_eq!(filter_grok_cookie(""), "");
    }
}
