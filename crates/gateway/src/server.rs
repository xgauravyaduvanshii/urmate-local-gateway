//! HTTP server: OpenAI Chat / Responses / Anthropic Messages APIs,
//! management API for the dashboard, and static dashboard hosting.
//! Binds 127.0.0.1:20200 by default.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use axum::middleware::{self, Next};
use axum::routing::{any, delete, get, post};
use axum::Router;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::bridges::{bridges_payload, BridgeContext};
use crate::config::{
    config_path_in, gateway_home, load_config_from, normalize_provider, save_config_to, Config,
    Provider, ADAPTERS,
};
use crate::presets::{get_preset, PRESETS};
use crate::translate::{
    build_client_error, build_client_response, parse_client_request, parse_upstream_response,
    ClientFormat, ClientStreamWriter, Delta, Usage,
};
use crate::features::{
    cost_for, error_code, error_type, find_combo, is_retryable, plugin_upstream_headers,
    smooth_wrr_pick, structured_emulation_note, validate_base_url, validate_structured,
};
use crate::translate::{CanonicalRequest, Message, Part};
use crate::upstream::{
    call_upstream_opts, discover_models, relay_json, stream_upstream_opts, AttemptOpts,
};
use crate::usage::UsageStore;
use crate::util::{
    estimate_tokens, is_masked_key, key_id, mask_key, now_iso, random_hex, timing_safe_eq,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_BODY: usize = 25 * 1024 * 1024;

pub struct Inner {
    pub cfg: Config,
    pub(crate) cfg_mtime: Option<SystemTime>,
    pub usage: UsageStore,
}

/// Key-pool rotation + cooldown state (per provider).
#[derive(Default)]
pub struct KeyPool {
    pub counters: HashMap<String, usize>,
    pub cooldowns: HashMap<(String, String), Instant>,
}

#[derive(Clone)]
pub struct OAuthPending {
    pub provider_id: String,
    pub code_verifier: String,
    pub redirect_uri: String,
    pub created: Instant,
    /// Effective client id used at authorize time (ChatGPT dynamic
    /// registration: `dynamic_agent_client` first time, the issued id
    /// afterwards). Empty for plain providers.
    pub client_id: String,
    /// OIDC nonce sent at authorize time (ChatGPT dynamic flow).
    pub nonce: String,
}

pub struct AppState {
    pub inner: Mutex<Inner>,
    pub client: reqwest::Client,
    pub home: PathBuf,
    pub started: Instant,
    pub key_pool: Mutex<KeyPool>,
    pub wrr: Mutex<HashMap<String, Vec<i64>>>,
    pub oauth_pending: Mutex<HashMap<String, OAuthPending>>,
    pub sessions: Mutex<Vec<Value>>,
    pub batch2: crate::batch2::Batch2State,
    /// Auto-provisioned dashboard key (see dashboard_auth_mw): lets the
    /// local dashboard call the data plane without a manual gateway key.
    pub dashboard_key: Mutex<String>,
    pub museai: crate::museai::MuseAiState,
    pub geminiweb: crate::geminiweb::GeminiWebState,
    pub chatgptweb: crate::chatgptweb::ChatGptWebState,
    pub claudeweb: crate::claudeweb::ClaudeWebState,
    pub grokweb: crate::grokweb::GrokWebState,
    pub web_accounts: crate::webaccounts::WebAccountsState,
}

impl AppState {
    pub fn new(home: PathBuf, cfg: Config) -> Arc<Self> {
        let cfg_mtime = std::fs::metadata(config_path_in(&home))
            .and_then(|m| m.modified())
            .ok();
        let mut usage = UsageStore::new(home.clone());
        usage.log(
            "info",
            &format!(
                "Urmate Local Gateway v{VERSION} started (config: {})",
                config_path_in(&home).display()
            ),
            json!({}),
        );
        let sessions = std::fs::read_to_string(home.join("sessions.jsonl"))
            .map(|raw| {
                raw.lines()
                    .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let connect_timeout = Duration::from_millis(cfg.settings.connect_timeout_ms.max(1));
        // Byte budgets (1.18) from config memory section.
        usage.set_budgets(
            cfg.memory.get("usageBudgetBytes").and_then(|v| v.as_u64()).map(|v| v as usize),
            cfg.memory.get("logsBudgetBytes").and_then(|v| v.as_u64()).map(|v| v as usize),
        );
        let sessions_budget = cfg.memory.get("sessionsBudgetBytes")
            .and_then(|v| v.as_u64()).unwrap_or(1024 * 1024) as usize;
        let mut sessions = sessions;
        while sessions.len() > 500
            || (sessions.iter().map(|v| v.to_string().len() + 1).sum::<usize>() > sessions_budget
                && sessions.len() > 1)
        {
            sessions.remove(0);
        }
        let dashboard_key = load_or_create_dashboard_key(&home);
        let client = crate::upstream::proxied_client(&cfg, connect_timeout);
        let batch2 = crate::batch2::Batch2State::new(&home);
        Arc::new(AppState {
            inner: Mutex::new(Inner { cfg, cfg_mtime, usage }),
            client,
            home,
            started: Instant::now(),
            key_pool: Mutex::new(KeyPool::default()),
            wrr: Mutex::new(HashMap::new()),
            oauth_pending: Mutex::new(HashMap::new()),
            sessions: Mutex::new(sessions),
            batch2,
            dashboard_key: Mutex::new(dashboard_key),
            museai: crate::museai::MuseAiState::default(),
            geminiweb: crate::geminiweb::GeminiWebState::default(),
            chatgptweb: crate::chatgptweb::ChatGptWebState::default(),
            claudeweb: crate::claudeweb::ClaudeWebState::default(),
            grokweb: crate::grokweb::GrokWebState::default(),
            web_accounts: crate::webaccounts::WebAccountsState::default(),
        })
    }

    pub(crate) fn dashboard_key(&self) -> String {
        self.dashboard_key.lock().expect("dashboard key lock").clone()
    }

    pub fn from_home() -> Result<Arc<Self>, String> {
        let home = gateway_home();
        let cfg = load_config_from(&home)?;
        Ok(Self::new(home, cfg))
    }

    /// Reload config.json if it changed on disk (dashboard/CLI edits).
    fn reload_if_changed(&self, inner: &mut Inner) {
        let mtime = std::fs::metadata(config_path_in(&self.home))
            .and_then(|m| m.modified())
            .ok();
        if mtime.is_some() && mtime != inner.cfg_mtime {
            if let Ok(cfg) = load_config_from(&self.home) {
                inner.usage.set_budgets(
                    cfg.memory.get("usageBudgetBytes").and_then(|v| v.as_u64()).map(|v| v as usize),
                    cfg.memory.get("logsBudgetBytes").and_then(|v| v.as_u64()).map(|v| v as usize),
                );
                inner.cfg = cfg;
                inner.cfg_mtime = mtime;
                self.batch2.bump_generation();
            }
        }
    }

    pub(crate) fn persist(&self, inner: &mut Inner) {
        self.batch2.bump_generation();
        if let Ok(cfg) = save_config_to(&self.home, &inner.cfg) {
            inner.cfg = cfg;
            inner.cfg_mtime = std::fs::metadata(config_path_in(&self.home))
                .and_then(|m| m.modified())
                .ok();
        }
    }

    pub(crate) fn with_inner<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let mut inner = self.inner.lock().expect("state lock");
        self.reload_if_changed(&mut inner);
        f(&mut inner)
    }
}

#[derive(Debug)]
pub struct HttpError {
    pub status: u16,
    pub message: String,
    pub code: String,
}

impl HttpError {
    pub(crate) fn new(status: u16, message: impl Into<String>) -> Self {
        let message = message.into();
        let code = error_code(status, &message).to_string();
        HttpError { status, message, code }
    }
}

pub(crate) fn json_response(status: u16, value: Value) -> Response {
    let body = value.to_string();
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::OK))
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(Body::from(body))
        .expect("response")
}

pub(crate) fn json_response_headers(
    status: u16,
    value: Value,
    extra: &[(&str, String)],
) -> Response {
    let mut builder = Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::OK))
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    for (k, v) in extra {
        let safe: String = v
            .chars()
            .filter(|c| c.is_ascii() && !c.is_control())
            .take(200)
            .collect();
        builder = builder.header(*k, safe);
    }
    builder.body(Body::from(value.to_string())).expect("response")
}

pub(crate) fn error_response(status: u16, message: &str) -> Response {
    json_response(
        status,
        json!({"error": {"message": message, "type": error_type(status), "code": status,
                          "errorCode": error_code(status, message)}}),
    )
}

pub(crate) fn parse_body(bytes: &Bytes) -> Result<Value, HttpError> {
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(bytes)
        .map_err(|_| HttpError::new(400, "Request body is not valid JSON"))
}

pub fn aggregate_models(cfg: &Config, enabled_only: bool) -> Vec<Value> {
    let mut out = Vec::new();
    for p in &cfg.providers {
        if enabled_only && !p.enabled {
            continue;
        }
        for m in &p.models {
            out.push(json!({
                "id": format!("{}/{}", p.id, m),
                "model": m,
                "providerId": p.id,
                "provider": p.id,
                "providerName": p.name,
                "adapter": p.adapter,
                "enabled": p.enabled,
                "object": "model",
                "owned_by": p.id,
            }));
        }
    }
    for c in &cfg.combos {
        if enabled_only && !c.enabled {
            continue;
        }
        out.push(json!({
            "id": format!("combo/{}", c.id),
            "model": c.id,
            "providerId": "combo",
            "provider": "combo",
            "providerName": c.name,
            "adapter": "combo",
            "enabled": c.enabled,
            "object": "model",
            "owned_by": "combo",
            "combo": true,
            "strategy": c.strategy,
            "targets": c.targets.iter().map(|t| json!({"model": t.model, "weight": t.weight})).collect::<Vec<_>>(),
        }));
    }
    out
}

/// Resolve to an ordered attempt list: aliases expand first, combos give
/// failover/weighted targets, anything else is a single route.
/// Each item is (provider, model, displayModel).
pub fn resolve_routes(
    cfg: &Config,
    requested: &str,
    wrr: Option<&mut HashMap<String, Vec<i64>>>,
) -> Result<(Vec<(Provider, String, String)>, Option<String>), HttpError> {
    let mut want = requested.trim().to_string();
    if want.is_empty() {
        want = cfg.default_model.trim().to_string();
    }
    // Alias expansion (one hop is enough; loop guards cycles).
    for _ in 0..4 {
        match cfg.aliases.get(&want) {
            Some(target) if target != &want => want = target.clone(),
            _ => break,
        }
    }
    if let Some(combo) = find_combo(cfg, &want) {
        let combo = combo.clone();
        let mut order: Vec<usize> = (0..combo.targets.len()).collect();
        if combo.strategy == "weighted" && combo.targets.len() > 1 {
            if let Some(state) = wrr {
                let weights: Vec<u32> = combo.targets.iter().map(|t| t.weight.max(1)).collect();
                let current = state
                    .entry(combo.id.clone())
                    .or_insert_with(|| vec![0; weights.len()]);
                if current.len() != weights.len() {
                    *current = vec![0; weights.len()];
                }
                let start = smooth_wrr_pick(&weights, current);
                order.rotate_left(start);
            }
        }
        let mut attempts = Vec::new();
        let mut last_err: Option<HttpError> = None;
        for idx in order {
            match resolve_single(cfg, &combo.targets[idx].model) {
                Ok(route) => attempts.push(route),
                Err(e) => last_err = Some(e),
            }
        }
        if attempts.is_empty() {
            return Err(last_err.unwrap_or_else(|| {
                HttpError::new(503, format!("Combo \"{}\" has no resolvable targets", combo.id))
            }));
        }
        return Ok((attempts, Some(combo.id)));
    }
    Ok((vec![resolve_single(cfg, &want)?], None))
}

/// Resolve "provider/model" (or a bare model) to (provider, model, displayModel).
pub fn resolve_route(
    cfg: &Config,
    requested: &str,
) -> Result<(Provider, String, String), HttpError> {
    let (mut attempts, _) = resolve_routes(cfg, requested, None)?;
    Ok(attempts.remove(0))
}

fn resolve_single(
    cfg: &Config,
    requested: &str,
) -> Result<(Provider, String, String), HttpError> {
    let enabled: Vec<&Provider> = cfg.providers.iter().filter(|p| p.enabled).collect();
    if enabled.is_empty() {
        return Err(HttpError::new(
            503,
            "No enabled provider is configured. Open the Urmate Local Gateway dashboard and add a provider first.",
        ));
    }
    let want = if requested.trim().is_empty() {
        cfg.default_model.trim()
    } else {
        requested.trim()
    };
    let by_prefix = |name: &str| -> Option<(Provider, String)> {
        let slash = name.find('/')?;
        if slash == 0 {
            return None;
        }
        enabled
            .iter()
            .find(|p| p.id == &name[..slash])
            .map(|p| ((*p).clone(), name[slash + 1..].to_string()))
    };
    let mut route = if want.is_empty() { None } else { by_prefix(want) };
    if route.is_none() && !want.is_empty() {
        if let Some(owner) = enabled.iter().find(|p| p.models.iter().any(|m| m == want)) {
            route = Some(((*owner).clone(), want.to_string()));
        }
    }
    if route.is_none() && !want.is_empty() {
        if let Some(slash) = want.find('/') {
            if slash > 0 {
                if let Some(disabled) =
                    cfg.providers.iter().find(|p| p.id == &want[..slash] && !p.enabled)
                {
                    return Err(HttpError::new(
                        400,
                        format!(
                            "Provider \"{}\" is disabled. Enable it in the dashboard or pick another model.",
                            disabled.id
                        ),
                    ));
                }
            }
        }
    }
    let (provider, model) = match route {
        Some(r) => r,
        None => {
            let fallback = if cfg.default_model.is_empty() {
                None
            } else {
                by_prefix(&cfg.default_model)
            };
            let provider = fallback
                .as_ref()
                .map(|(p, _)| p.clone())
                .unwrap_or_else(|| enabled[0].clone());
            let model = if !want.is_empty() {
                want.to_string()
            } else if let Some((_, m)) = &fallback {
                m.clone()
            } else {
                provider.models.first().cloned().unwrap_or_default()
            };
            if model.is_empty() {
                return Err(HttpError::new(
                    400,
                    format!(
                        "No model specified and provider \"{}\" has no models configured.",
                        provider.id
                    ),
                ));
            }
            (provider, model)
        }
    };
    let display = format!("{}/{}", provider.id, model);
    Ok((provider, model, display))
}


// ---------- dashboard auto-key (local dashboard -> data plane) ----------
//
// The dashboard (Chat/Playground, Testing, model list) calls /v1/* from the
// browser. When the user has configured gateway API keys those calls used to
// fail with "Invalid or missing gateway API key" because the dashboard had
// no key to send and the user should not have to paste one into their own
// local UI. Fix: an auto-provisioned dashboard key, stored owner-only next
// to the config, handed out by GET /api/dashboard-key and accepted on the
// data plane — but ONLY for provably-local requests:
//
//   * TCP peer is loopback, AND
//   * Host is a loopback name/address (a tunl/proxy-forwarded request keeps
//     its public Host, so tunnel traffic does not qualify even though the
//     sidecar connects from 127.0.0.1; DNS-rebinding hosts fail too), AND
//   * no proxy forwarding headers (X-Forwarded-*, Forwarded, X-Real-IP, …),
//     AND
//   * Origin/Referer, when present, are loopback (a random website fetching
//     http://127.0.0.1:20200/api/dashboard-key is refused), AND
//   * Sec-Fetch-Site, when present, is same-origin/none.
//
// External API clients are unaffected: without a real gateway key they still
// get 401, and a leaked dashboard key is useless off-loopback because the
// same gate is re-checked on every request that presents it. The key grants
// data-plane access only — never admin (/api/* management) access.

pub(crate) const DASHBOARD_KEY_HEADER: &str = "x-ulg-dashboard-key";
const DASHBOARD_AUTHED_HEADER: &str = "x-ulg-dashboard-authed";

fn dashboard_key_path(home: &std::path::Path) -> PathBuf {
    home.join("dashboard-key")
}

/// Read the persisted dashboard key, or generate + persist one (0600).
/// Falls back to an in-memory key if the file cannot be written, so the
/// dashboard still works for this run.
fn load_or_create_dashboard_key(home: &std::path::Path) -> String {
    let path = dashboard_key_path(home);
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let existing = existing.trim().to_string();
        if existing.len() >= 24 {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
            return existing;
        }
    }
    let key = format!("ulg-dash-{}", random_hex(32));
    let _ = std::fs::create_dir_all(home);
    if std::fs::write(&path, format!("{key}\n")).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
    key
}

/// Is this Host/authority value a loopback name or address (port optional)?
fn authority_is_loopback(authority: &str) -> bool {
    let authority = authority.trim();
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('/')
        || authority.contains('\\')
        || authority.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let host = if let Some(rest) = authority.strip_prefix('[') {
        // [::1] or [::1]:20200
        let Some((inside, tail)) = rest.split_once(']') else { return false };
        if !tail.is_empty()
            && !(tail.starts_with(':')
                && tail[1..].chars().all(|c| c.is_ascii_digit())
                && tail.len() > 1)
        {
            return false;
        }
        inside.to_string()
    } else if let Some((h, port)) = authority.rsplit_once(':') {
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) || h.contains(':') {
            return false;
        }
        h.to_string()
    } else {
        authority.to_string()
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip_is_loopback(ip),
        Err(_) => false,
    }
}

fn ip_is_loopback(ip: std::net::IpAddr) -> bool {
    if ip.is_loopback() {
        return true;
    }
    // ::ffff:127.0.0.1 (IPv4-mapped) is loopback too.
    match ip {
        std::net::IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(|v4| v4.is_loopback())
            .unwrap_or(false),
        _ => false,
    }
}

fn url_is_loopback(url: &str) -> bool {
    let Some((scheme, rest)) = url.trim().split_once("://") else { return false };
    if scheme != "http" && scheme != "https" {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority_is_loopback(authority)
}

/// Provably-local dashboard request? See the design note above. Any doubt
/// (missing peer info, missing Host, proxy headers, foreign Origin) = false.
pub(crate) fn is_local_dashboard_request(peer: Option<SocketAddr>, headers: &HeaderMap) -> bool {
    let Some(peer) = peer else { return false };
    if !ip_is_loopback(peer.ip()) {
        return false;
    }
    for name in [
        "x-forwarded-for",
        "x-forwarded-host",
        "x-forwarded-proto",
        "x-forwarded-port",
        "forwarded",
        "x-real-ip",
        "cf-connecting-ip",
        "true-client-ip",
        "x-original-forwarded-for",
    ] {
        if headers.contains_key(name) {
            return false;
        }
    }
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    if !authority_is_loopback(host) {
        return false;
    }
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if !url_is_loopback(origin) {
            return false;
        }
    }
    if let Some(referer) = headers.get(header::REFERER).and_then(|v| v.to_str().ok()) {
        if !url_is_loopback(referer) {
            return false;
        }
    }
    if let Some(site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        if site != "same-origin" && site != "none" {
            return false;
        }
    }
    true
}

fn peer_of(req: &axum::extract::Request) -> Option<SocketAddr> {
    req.extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0)
}

/// GET /api/dashboard-key — loopback-only handout of the auto-provisioned
/// dashboard key. Admin-guard exempt (the loopback gate is the guard; with
/// admin keys set the dashboard could not load at all otherwise), but the
/// key it returns grants data-plane access only, never admin.
async fn api_dashboard_key(
    State(state): State<Arc<AppState>>,
    req: axum::extract::Request,
) -> Response {
    if !is_local_dashboard_request(peer_of(&req), req.headers()) {
        return error_response(
            403,
            "Dashboard key is only available to the local dashboard (loopback). External clients must use a gateway API key from the API Keys page.",
        );
    }
    json_response_headers(
        200,
        json!({
            "key": state.dashboard_key(),
            "header": DASHBOARD_KEY_HEADER,
            "scope": "loopback-dashboard",
            "note": "Auto-provisioned for the local dashboard; accepted only on loopback requests. External clients need a gateway API key.",
        }),
        &[("cache-control", "no-store".to_string())],
    )
}

/// Outermost middleware: verifies a presented dashboard key
/// (`x-ulg-dashboard-key` header, or `Authorization: Bearer <dashboard-key>`)
/// on provably-local requests and marks the request for check_auth. Always
/// strips client-supplied marker/key headers so neither can be spoofed or
/// leak downstream.
async fn dashboard_auth_mw(
    State(state): State<Arc<AppState>>,
    mut req: axum::extract::Request,
    next: Next,
) -> Response {
    let presented = req
        .headers()
        .get(DASHBOARD_KEY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            req.headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
                .map(|v| v.trim().to_string())
                .filter(|v| v.starts_with("ulg-dash-"))
        });
    let headers = req.headers_mut();
    headers.remove(DASHBOARD_AUTHED_HEADER);
    headers.remove(DASHBOARD_KEY_HEADER);
    if let Some(presented) = presented {
        if is_local_dashboard_request(peer_of(&req), req.headers())
            && timing_safe_eq(&state.dashboard_key(), &presented)
        {
            req.headers_mut().insert(
                DASHBOARD_AUTHED_HEADER,
                axum::http::HeaderValue::from_static("1"),
            );
        }
    }
    next.run(req).await
}

pub(crate) fn check_auth(cfg: &Config, headers: &HeaderMap) -> bool {
    // Set only by dashboard_auth_mw after it verified the auto-provisioned
    // dashboard key on a provably-local request; the middleware strips any
    // client-supplied copy first, so this header cannot be spoofed.
    if headers
        .get(DASHBOARD_AUTHED_HEADER)
        .and_then(|v| v.to_str().ok())
        == Some("1")
    {
        return true;
    }
    if cfg.api_keys.is_empty() {
        return true;
    }
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .unwrap_or("")
        .trim()
        .to_string();
    let presented = if !bearer.is_empty() {
        bearer
    } else {
        headers
            .get("x-api-key")
            .or_else(|| headers.get("x-goog-api-key"))
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    !presented.is_empty() && cfg.api_keys.iter().any(|k| timing_safe_eq(k, &presented))
}

/// Admin auth for /api/* management. Open when no admin keys are set
/// (local dashboard); otherwise a gateway key is NOT enough — the split
/// is deliberate. Accepts Bearer or x-admin-key.
pub(crate) fn check_admin(cfg: &Config, headers: &HeaderMap) -> bool {
    if cfg.admin_keys.is_empty() {
        return true;
    }
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .unwrap_or("")
        .trim()
        .to_string();
    let presented = if !bearer.is_empty() {
        bearer
    } else {
        headers
            .get("x-admin-key")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    !presented.is_empty()
        && cfg
            .admin_keys
            .iter()
            .any(|k| timing_safe_eq(&crate::config::expand_env_refs(k), &presented))
}

pub(crate) fn auth_error() -> HttpError {
    HttpError::new(
        401,
        "Invalid or missing gateway API key. Send it as Authorization: Bearer <key> or x-api-key.",
    )
}

pub(crate) fn status_payload(state: &AppState, inner: &Inner) -> Value {
    json!({
        "ok": true,
        "name": "Urmate Local Gateway",
        "version": VERSION,
        "owner": "Gaurav Kumar Yadav",
        "website": "https://urmate.tech",
        "email": "gaurav@urmate.tech",
        "license": "MIT",
        "uptimeSeconds": state.started.elapsed().as_secs(),
        "providers": inner.cfg.providers.len(),
        "enabledProviders": inner.cfg.providers.iter().filter(|p| p.enabled).count(),
        "models": aggregate_models(&inner.cfg, true).len(),
        "defaultModel": inner.cfg.default_model,
        "authEnabled": !inner.cfg.api_keys.is_empty(),
        "adminAuthEnabled": !inner.cfg.admin_keys.is_empty(),
        "combos": inner.cfg.combos.len(),
        "generation": state.batch2.generation(),
        "websocket": "/v1/responses",
        "ready": inner.cfg.providers.iter().any(|p| p.enabled),
        "time": now_iso(),
    })
}

fn settings_payload(state: &AppState, inner: &Inner) -> Value {
    let host = std::env::var("ULG_HOST").or_else(|_| std::env::var("HOST")).unwrap_or_else(|_| inner.cfg.settings.host.clone());
    let port: u16 = std::env::var("ULG_PORT").or_else(|_| std::env::var("PORT"))
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(inner.cfg.settings.port);
    let mut settings = serde_json::to_value(&inner.cfg.settings).unwrap_or(json!({}));
    settings["defaultModel"] = json!(inner.cfg.default_model);
    settings["host"] = json!(host);
    settings["port"] = json!(port);
    json!({
        "settings": settings,
        "defaultModel": inner.cfg.default_model,
        "host": host,
        "port": port,
        "configPath": config_path_in(&state.home).display().to_string(),
        "gatewayHome": state.home.display().to_string(),
        "authEnabled": !inner.cfg.api_keys.is_empty(),
        "providerCount": inner.cfg.providers.len(),
    })
}

pub(crate) fn origin_for(inner: &Inner, headers: &HeaderMap) -> String {
    if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        if !host.is_empty() {
            return format!("http://{host}");
        }
    }
    let host = if inner.cfg.settings.host == "0.0.0.0" || inner.cfg.settings.host == "::" {
        "127.0.0.1"
    } else {
        &inner.cfg.settings.host
    };
    format!("http://{}:{}", host, inner.cfg.settings.port)
}

pub(crate) fn default_bridge_model(cfg: &Config, requested: Option<&str>) -> String {
    if let Some(m) = requested {
        if !m.trim().is_empty() {
            return m.trim().to_string();
        }
    }
    if !cfg.default_model.is_empty() {
        return cfg.default_model.clone();
    }
    for p in cfg.providers.iter().filter(|p| p.enabled) {
        if let Some(m) = p.models.first() {
            return format!("{}/{}", p.id, m);
        }
    }
    "openai/gpt-4o-mini".to_string()
}

// ---------- completion handling ----------

pub(crate) struct RecordCtx {
    format: ClientFormat,
    provider_id: String,
    model: String,
    display_model: String,
    started: Instant,
    prompt_estimate: i64,
    stream: bool,
    pricing: Vec<crate::config::Price>,
    combo: Option<String>,
    capture_sessions: bool,
    prompt_preview: String,
    fingerprint: String,
    sidecar: String,
}

impl RecordCtx {
    fn record(
        &self,
        state: &AppState,
        status: u16,
        usage: Option<&Usage>,
        text: &str,
        error: Option<&str>,
    ) {
        self.record_extra(state, status, usage, text, error, None);
    }

    fn record_extra(
        &self,
        state: &AppState,
        status: u16,
        usage: Option<&Usage>,
        text: &str,
        error: Option<&str>,
        structured_valid: Option<bool>,
    ) {
        let prompt = usage.map(|u| u.prompt_tokens).filter(|v| *v > 0).unwrap_or(self.prompt_estimate);
        let completion = usage
            .map(|u| u.completion_tokens)
            .filter(|v| *v > 0)
            .unwrap_or_else(|| estimate_tokens(text));
        let total = usage
            .map(|u| u.total_tokens)
            .filter(|v| *v > 0)
            .unwrap_or(prompt + completion);
        let cost = cost_for(
            &self.pricing,
            &self.provider_id,
            &self.model,
            &self.display_model,
            prompt,
            completion,
        );
        let mut entry = json!({
            "clientFormat": self.format.as_str(),
            "provider": self.provider_id,
            "model": self.model,
            "displayModel": self.display_model,
            "status": status,
            "latencyMs": self.started.elapsed().as_millis() as i64,
            "promptTokens": prompt,
            "completionTokens": completion,
            "totalTokens": total,
            "estimated": usage.is_none(),
            "stream": self.stream,
        });
        if let Some(c) = cost {
            entry["costUsd"] = json!(c);
        }
        if let Some(combo) = &self.combo {
            entry["combo"] = json!(combo);
        }
        if let Some(valid) = structured_valid {
            entry["structuredValid"] = json!(valid);
        }
        if let Some(e) = error {
            entry["error"] = json!(e);
            entry["errorCode"] = json!(error_code(status, e));
        }
        if let Some(combo) = &self.combo {
            if let Ok(mut spent) = state.batch2.combo_spent.lock() {
                let slot = spent.entry(combo.clone()).or_insert((0, 0.0));
                slot.0 += total;
                slot.1 += cost.unwrap_or(0.0);
            }
        }
        // Protocol trace DTO + debug ring (1.26 / 8.6), no prompt bodies.
        let trace = json!({
            "id": crate::util::uid("trace"), "ts": now_iso(),
            "format": self.format.as_str(), "provider": self.provider_id,
            "model": self.model, "displayModel": self.display_model,
            "status": status, "latencyMs": self.started.elapsed().as_millis() as i64,
            "stream": self.stream, "fingerprint": self.fingerprint,
            "sidecar": if self.sidecar.is_empty() { Value::Null } else { json!(self.sidecar) },
            "combo": self.combo, "errorCode": error.map(|e| error_code(status, e)),
        });
        state.batch2.push_trace(trace.clone());
        let budget = state.with_inner(|inner| inner.cfg.memory.get("debugBudgetBytes")
            .and_then(|v| v.as_u64()).unwrap_or(512 * 1024) as usize);
        state.batch2.push_debug(trace, budget);
        state.with_inner(|inner| inner.usage.record(entry));
        if self.capture_sessions {
            let session = json!({
                "id": crate::util::uid("sess"),
                "ts": now_iso(),
                "clientFormat": self.format.as_str(),
                "provider": self.provider_id,
                "model": self.display_model,
                "status": status,
                "stream": self.stream,
                "promptPreview": self.prompt_preview.chars().take(200).collect::<String>(),
                "responsePreview": text.chars().take(200).collect::<String>(),
            });
            if let Ok(mut sessions) = state.sessions.lock() {
                sessions.push(session.clone());
                while sessions.len() > 500
                    || (sessions.iter().map(|v| v.to_string().len() + 1).sum::<usize>() > 1024 * 1024
                        && sessions.len() > 1)
                {
                    sessions.remove(0);
                }
            }
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(state.home.join("sessions.jsonl"))
            {
                let _ = writeln!(f, "{session}");
            }
        }
    }
}

/// Ordered usable keys for a provider: rotation offset advances per
/// request, cooled-down keys (429/401) go last.
pub(crate) fn ordered_keys(state: &AppState, provider: &Provider) -> Vec<Option<String>> {
    let keys = provider.resolved_keys();
    if keys.is_empty() {
        return vec![None];
    }
    let mut pool = state.key_pool.lock().expect("key pool lock");
    let counter = pool.counters.entry(provider.id.clone()).or_insert(0);
    let start = *counter % keys.len();
    *counter = counter.wrapping_add(1);
    let now = Instant::now();
    let mut fresh: Vec<Option<String>> = Vec::new();
    let mut cooled: Vec<Option<String>> = Vec::new();
    for i in 0..keys.len() {
        let key = &keys[(start + i) % keys.len()];
        let cooling = pool
            .cooldowns
            .get(&(provider.id.clone(), key_id(key)))
            .map(|until| *until > now)
            .unwrap_or(false);
        if cooling {
            cooled.push(Some(key.clone()));
        } else {
            fresh.push(Some(key.clone()));
        }
    }
    if fresh.is_empty() {
        cooled
    } else {
        fresh
    }
}

pub(crate) fn mark_key_cooldown(state: &AppState, provider_id: &str, key: &Option<String>, status: u16) {
    // Auto-pause (2.14): repeated 429/401 pauses the whole account.
    if matches!(status, 401 | 403 | 429) {
        let (threshold, pause_seconds) = state.with_inner(|inner| (
            inner.cfg.advanced.get("autoPauseThreshold").and_then(|v| v.as_u64()).unwrap_or(3) as u32,
            inner.cfg.advanced.get("autoPauseSeconds").and_then(|v| v.as_i64()).unwrap_or(300),
        ));
        if threshold > 0 {
            if let Ok(mut failures) = state.batch2.account_failures.lock() {
                let count = failures.entry(provider_id.to_string()).or_insert(0);
                *count += 1;
                if *count >= threshold {
                    if let Ok(mut paused) = state.batch2.account_paused.lock() {
                        paused.insert(provider_id.to_string(),
                                      crate::util::now_unix() + pause_seconds);
                    }
                }
            }
        }
    }
    let Some(key) = key else { return };
    let cooldown = match status {
        429 => Duration::from_secs(60),
        401 | 403 => Duration::from_secs(300),
        _ => return,
    };
    if let Ok(mut pool) = state.key_pool.lock() {
        pool.cooldowns.insert(
            (provider_id.to_string(), key_id(key)),
            Instant::now() + cooldown,
        );
    }
}

pub(crate) fn attempt_opts(
    cfg: &Config,
    provider: &Provider,
    key: &Option<String>,
    stream: bool,
    plugin_headers: &[(String, String)],
) -> AttemptOpts {
    let timeout_ms = provider.timeout_ms.unwrap_or(if stream {
        cfg.settings.stream_timeout_ms
    } else {
        cfg.settings.request_timeout_ms
    });
    AttemptOpts {
        api_key: key.clone(),
        timeout: if timeout_ms > 0 {
            Some(Duration::from_millis(timeout_ms))
        } else {
            None
        },
        extra_headers: plugin_headers.to_vec(),
    }
}

// ---------- batch2 completion helpers ----------

fn cfg_bool(map: &std::collections::BTreeMap<String, Value>, key: &str) -> bool {
    map.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Direct (non-recursive) call to a configured provider/model, used for
/// sidecars, decision routing and advisor-style pre-calls.
async fn direct_model_call(
    state: &AppState,
    cfg: &Config,
    requested: &str,
    system: &str,
    messages: Vec<Message>,
    plugin_headers: &[(String, String)],
) -> Result<String, String> {
    let (provider, model, display) =
        resolve_route(cfg, requested).map_err(|e| e.message)?;
    let canonical = CanonicalRequest {
        model: display,
        system: system.to_string(),
        messages,
        ..Default::default()
    };
    let mut last = String::new();
    for key in ordered_keys(state, &provider) {
        let opts = attempt_opts(cfg, &provider, &key, false, plugin_headers);
        match call_upstream_opts(&state.client, &provider, &canonical, &model, &opts).await {
            Ok(data) => {
                let parsed = parse_upstream_response(&provider.adapter, &data, &model);
                state.with_inner(|inner| inner.usage.record(json!({
                    "clientFormat": "sidecar", "provider": provider.id, "model": model,
                    "displayModel": format!("{}/{}", provider.id, model), "status": 200,
                    "promptTokens": parsed.usage.as_ref().map(|u| u.prompt_tokens).unwrap_or(0),
                    "completionTokens": parsed.usage.as_ref().map(|u| u.completion_tokens).unwrap_or(0),
                    "totalTokens": parsed.usage.as_ref().map(|u| u.total_tokens).unwrap_or(0)})));
                return Ok(parsed.text);
            }
            Err(e) => {
                mark_key_cooldown(state, &provider.id, &key, e.status);
                last = e.message;
            }
        }
    }
    Err(last)
}

fn last_user_text(canonical: &CanonicalRequest) -> String {
    canonical.messages.iter().rev()
        .filter(|m| m.role == "user")
        .flat_map(|m| m.content.iter())
        .filter_map(|p| if let Part::Text(t) = p { Some(t.clone()) } else { None })
        .collect::<Vec<_>>().join("\n")
}

fn wants_web_search(body: &Value, canonical: &CanonicalRequest) -> bool {
    let raw = body.to_string().to_lowercase();
    raw.contains("web_search") || raw.contains("web-search")
        || canonical.tools.iter().any(|t| {
            let n = t.name.to_lowercase();
            n.contains("web_search") || n == "search" || n.contains("browse")
        })
        || body.get("metadata").and_then(|m| m.get("webSearch")).and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Sidecar wiring (1.10/1.11/1.22): when the target model lacks vision /
/// web-search capability and the opt-in sidecar is configured, pre-call
/// the sidecar and inject its result. Fail-open unless sidecarStrict.
/// Returns (annotations, used_kinds).
async fn apply_sidecars(
    state: &AppState,
    cfg: &Config,
    body: &Value,
    canonical: &mut CanonicalRequest,
    target: &(Provider, String, String),
    plugin_headers: &[(String, String)],
) -> (Vec<Value>, Vec<String>) {
    let mut annotations: Vec<Value> = Vec::new();
    let mut used: Vec<String> = Vec::new();
    let enabled = cfg.sidecar.enabled || cfg_bool(&cfg.advanced, "sidecarAuto");
    if !enabled {
        return (annotations, used);
    }
    let (provider, model, display) = target;
    // Vision: images present, target lacks vision, sidecar configured.
    let auto_vision = cfg.sidecar.auto_vision || cfg_bool(&cfg.advanced, "sidecarVision");
    if auto_vision && !cfg.sidecar.vision_model.is_empty()
        && cfg.sidecar.vision_model != *display
        && !crate::features::model_capability(provider, model, "vision")
    {
        let mut images: Vec<Part> = Vec::new();
        for msg in &canonical.messages {
            for part in &msg.content {
                if matches!(part, Part::Image { .. }) && images.len() < 4 {
                    images.push(part.clone());
                }
            }
        }
        if !images.is_empty() {
            let mut parts = vec![Part::Text(
                "Describe each image in detail for a text-only model. Include all visible text.".into())];
            parts.extend(images);
            match direct_model_call(state, cfg, &cfg.sidecar.vision_model,
                "You are a vision sidecar. Answer about the image precisely.",
                vec![Message { role: "user".into(), content: parts }], plugin_headers).await {
                Ok(description) => {
                    for msg in canonical.messages.iter_mut() {
                        for part in msg.content.iter_mut() {
                            if matches!(part, Part::Image { .. }) {
                                *part = Part::Text(format!("[image description from vision sidecar: {description}]"));
                            }
                        }
                    }
                    used.push("vision".into());
                }
                Err(e) => {
                    state.with_inner(|inner| inner.usage.log("warn",
                        &format!("Vision sidecar failed (fail-open): {e}"), json!({})));
                }
            }
        }
    }
    // Web search: requested, target lacks it, sidecar configured.
    let auto_search = cfg.sidecar.auto_search || cfg_bool(&cfg.advanced, "sidecarSearch");
    if auto_search && !cfg.sidecar.search_model.is_empty()
        && cfg.sidecar.search_model != *display
        && wants_web_search(body, canonical)
        && !crate::features::model_capability(provider, model, "webSearch")
    {
        let query = last_user_text(canonical);
        if !query.trim().is_empty() {
            match direct_model_call(state, cfg, &cfg.sidecar.search_model,
                "You are a web-search sidecar. Answer with current information and cite source URLs inline.",
                vec![Message { role: "user".into(),
                               content: vec![Part::Text(query)] }], plugin_headers).await {
                Ok(findings) => {
                    annotations = crate::features::citations_from_text(&findings);
                    canonical.system = [
                        canonical.system.clone(),
                        format!("Web search results (cite sources in your answer):\n{findings}"),
                    ].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n\n");
                    // The search tool is now satisfied; drop it so the
                    // target model does not try to call it again.
                    canonical.tools.retain(|t| {
                        let n = t.name.to_lowercase();
                        !(n.contains("web_search") || n == "search" || n.contains("browse"))
                    });
                    used.push("search".into());
                }
                Err(e) => {
                    state.with_inner(|inner| inner.usage.log("warn",
                        &format!("Search sidecar failed (fail-open): {e}"), json!({})));
                }
            }
        }
    }
    (annotations, used)
}

async fn handle_completion(
    state: Arc<AppState>,
    format: ClientFormat,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    handle_completion_ex(state, format, headers, bytes, None, None).await
}

/// Idempotency / replay-refusal wrapper (1.20): an Idempotency-Key is
/// reserved before any upstream call; a duplicate with the same body
/// replays the stored terminal verdict (non-stream) or is refused with
/// 409 (stream / in-flight) — the upstream is never re-sent to. Same key
/// with a different body is a 409 conflict.
async fn handle_completion_ex(
    state: Arc<AppState>,
    format: ClientFormat,
    headers: HeaderMap,
    bytes: Bytes,
    model_override: Option<String>,
    stream_override: Option<bool>,
) -> Response {
    let idem_key = headers.get("idempotency-key")
        .or_else(|| headers.get("x-idempotency-key"))
        .and_then(|v| v.to_str().ok()).map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let Some(idem_key) = idem_key else {
        return handle_completion_inner(state, format, headers, bytes, model_override, stream_override).await;
    };
    // Auth first: never replay to an unauthenticated caller.
    let authed = state.with_inner(|inner| check_auth(&inner.cfg, &headers));
    if !authed {
        return json_response(401, build_client_error(format, 401, "Invalid or missing gateway API key."));
    }
    let hash = crate::features::hex_bytes(&crate::features::sha256(
        format!("{}|{:?}|", format.as_str(), model_override).as_bytes()
            .iter().chain(bytes.iter()).cloned().collect::<Vec<u8>>().as_slice()));
    let stream_wanted = stream_override.unwrap_or_else(|| {
        serde_json::from_slice::<Value>(&bytes).ok()
            .and_then(|b| b.get("stream").and_then(|v| v.as_bool())).unwrap_or(false)
    });
    {
        let mut store = state.batch2.idem.lock().expect("idem lock");
        store.retain(|_, r| r.created.elapsed() < Duration::from_secs(86_400));
        if let Some(existing) = store.get(&idem_key) {
            if existing.hash != hash {
                return json_response(409, build_client_error(format, 409,
                    "Idempotency-Key was already used with a different request body; refusing to replay."));
            }
            if let Some(body) = &existing.body {
                return json_response_headers(existing.status, body.clone(),
                    &[("x-ulg-idempotent-replay", "true".to_string())]);
            }
            return json_response(409, json!({"error": {
                "message": "Duplicate request refused: this Idempotency-Key already reached a terminal verdict (or is in flight); the upstream was not re-sent to.",
                "type": "invalid_request_error", "code": 409,
                "errorCode": "replay_refused",
                "terminalStatus": existing.status, "terminal": existing.terminal}}));
        }
        store.insert(idem_key.clone(), crate::batch2::IdemRecord {
            hash: hash.clone(), status: 0, body: None, terminal: false, created: Instant::now(),
        });
    }
    let response = handle_completion_inner(state.clone(), format, headers, bytes,
                                           model_override, stream_override).await;
    let status = response.status().as_u16();
    if stream_wanted && status == 200 {
        // Terminal verdict recorded at stream start; duplicates refused.
        if let Ok(mut store) = state.batch2.idem.lock() {
            if let Some(record) = store.get_mut(&idem_key) {
                record.status = status;
                record.terminal = true;
            }
        }
        return response;
    }
    let (parts, body) = response.into_parts();
    let collected = axum::body::to_bytes(body, MAX_BODY).await.unwrap_or_default();
    if let Ok(mut store) = state.batch2.idem.lock() {
        if let Some(record) = store.get_mut(&idem_key) {
            record.status = status;
            record.terminal = true;
            record.body = serde_json::from_slice::<Value>(&collected).ok();
        }
    }
    Response::from_parts(parts, Body::from(collected))
}

async fn handle_completion_inner(
    state: Arc<AppState>,
    format: ClientFormat,
    headers: HeaderMap,
    bytes: Bytes,
    model_override: Option<String>,
    stream_override: Option<bool>,
) -> Response {
    let started = Instant::now();
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return json_response(e.status, build_client_error(format, e.status, &e.message)),
    };
    let mut canonical = parse_client_request(format, &body);
    if let Some(model) = model_override {
        canonical.model = model;
    }
    if let Some(stream) = stream_override {
        canonical.stream = stream;
    }
    let prompt_preview = canonical
        .messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|p| if let Part::Text(t) = p { Some(t.clone()) } else { None })
        .collect::<Vec<_>>()
        .join(" ");
    let prompt_estimate = estimate_tokens(&format!(
        "{}{}",
        serde_json::to_string(&body).unwrap_or_default(),
        canonical.system
    ));

    // Snapshot config-derived state under one lock.
    let snapshot = state.with_inner(|inner| {
        if !check_auth(&inner.cfg, &headers) {
            return Err(auth_error());
        }
        let mut wrr = state.wrr.lock().expect("wrr lock");
        let (attempts, combo) = resolve_routes(&inner.cfg, &canonical.model, Some(&mut wrr))?;
        Ok((
            attempts,
            combo,
            inner.cfg.clone(),
            plugin_upstream_headers(&inner.cfg, &state.home),
        ))
    });
    let (mut attempts, combo, cfg, plugin_headers) = match snapshot {
        Ok(v) => v,
        Err(e) => {
            state.with_inner(|inner| {
                inner.usage.record(json!({
                    "clientFormat": format.as_str(),
                    "provider": Value::Null,
                    "model": canonical.model,
                    "status": e.status,
                    "latencyMs": started.elapsed().as_millis() as i64,
                    "promptTokens": prompt_estimate,
                    "completionTokens": 0,
                    "totalTokens": prompt_estimate,
                    "error": e.message,
                    "errorCode": e.code,
                    "stream": canonical.stream,
                }))
            });
            return json_response(e.status, build_client_error(format, e.status, &e.message));
        }
    };

    // Combo budget (2.17): refuse before spending when budget is exhausted.
    if let Some(combo_id) = &combo {
        if let Some(combo_cfg) = cfg.combos.iter().find(|c| &c.id == combo_id) {
            let spent = state.batch2.combo_spent.lock()
                .map(|m| m.get(combo_id).copied().unwrap_or((0, 0.0))).unwrap_or((0, 0.0));
            if (combo_cfg.budget_tokens > 0 && spent.0 >= combo_cfg.budget_tokens)
                || (combo_cfg.budget_usd > 0.0 && spent.1 >= combo_cfg.budget_usd) {
                return json_response(429, build_client_error(format, 429,
                    &format!("Combo \"{combo_id}\" budget exhausted ({} tokens, ${:.4} spent)", spent.0, spent.1)));
            }
        }
    }
    // Account pause / combo cooldown filtering (2.14 / 2.17): skip paused
    // or cooled targets when alternatives exist; all paused = 503.
    {
        let now = Instant::now();
        let cooled = |display: &str| state.batch2.combo_cooldown.lock()
            .map(|m| m.get(display).map(|until| *until > now).unwrap_or(false)).unwrap_or(false);
        let usable: Vec<_> = attempts.iter()
            .filter(|(p, _, d)| !crate::batch2::provider_paused(&state, p) && !cooled(d))
            .cloned().collect();
        if usable.is_empty() && !attempts.is_empty() {
            return json_response(503, build_client_error(format, 503,
                "All routed accounts are paused or in combo cooldown; resume an account or wait for cooldown."));
        }
        if !usable.is_empty() && usable.len() < attempts.len() {
            attempts = usable;
        }
    }
    // Account-pool placement (2.13).
    if attempts.len() > 1 {
        if let Some(pool_id) = attempts.first().map(|(p, _, _)| p.account_pool.clone())
            .filter(|id| !id.is_empty()) {
            if let Some(pool) = cfg.account_pools.iter()
                .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(pool_id.as_str())) {
                let policy = pool.get("policy").and_then(|v| v.as_str()).unwrap_or("round_robin");
                let weights: Vec<u32> = attempts.iter().map(|(p, _, _)| p.weight).collect();
                let usage: Vec<i64> = attempts.iter().map(|(p, _, _)| {
                    state.batch2.account_failures.lock()
                        .map(|m| m.get(&p.id).copied().unwrap_or(0) as i64).unwrap_or(0)
                }).collect();
                let cursor = {
                    let mut pool_state = state.key_pool.lock().expect("key pool lock");
                    let entry = pool_state.counters.entry(format!("pool:{pool_id}")).or_insert(0);
                    let cursor = *entry;
                    *entry = entry.wrapping_add(1);
                    cursor
                };
                let order = crate::batch2::placement_order(policy, &weights, &usage, cursor);
                attempts = order.into_iter().map(|i| attempts[i].clone()).collect();
            }
        }
    }
    // Multi-account pool: the selected account's provider is preferred
    // first among the attempts this request already resolved to.
    crate::batch2::prefer_selected_attempts(&cfg, &mut attempts);
    // Multi-account web pool: expand web-provider attempts into
    // per-account attempts (round-robin, paused/exhausted/cooling
    // accounts skipped). No extra accounts = unchanged attempts.
    attempts = crate::webaccounts::expand_attempts(&state, attempts);
    // Fallback policy (2.20, opt-in): appended attempts, tried on failure.
    let fallback_enabled = cfg_bool(&cfg.fallback_policy, "enabled");
    if fallback_enabled {
        if let Some(models) = cfg.fallback_policy.get("models").and_then(|v| v.as_array()) {
            for m in models.iter().filter_map(|v| v.as_str()) {
                if let Ok(route) = resolve_route(&cfg, m) {
                    if !attempts.iter().any(|(_, _, d)| d == &route.2) {
                        attempts.push(route);
                    }
                }
            }
        }
    }
    // Decision-model routing (2.18, opt-in, fail-open).
    if cfg_bool(&cfg.decision_routing, "enabled") {
        if let Some(decision_model) = cfg.decision_routing.get("model")
            .and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            let candidates: Vec<String> = cfg.decision_routing.get("candidates")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
                .filter(|c: &Vec<String>| !c.is_empty())
                .unwrap_or_else(|| attempts.iter().map(|(_, _, d)| d.clone()).collect());
            let prompt = format!(
                "Pick the best model for this request. Reply with exactly one model id from: {}.\nRequest: {}",
                candidates.join(", "), last_user_text(&canonical).chars().take(1000).collect::<String>());
            let decision = tokio::time::timeout(Duration::from_secs(15),
                direct_model_call(&state, &cfg, decision_model,
                    "You are a routing decision model. Reply with one model id only.",
                    vec![Message { role: "user".into(), content: vec![Part::Text(prompt)] }],
                    &plugin_headers)).await;
            if let Ok(Ok(choice)) = decision {
                if let Some(chosen) = candidates.iter().find(|c| choice.contains(c.as_str())) {
                    if let Some(pos) = attempts.iter().position(|(_, _, d)| d == chosen) {
                        let route = attempts.remove(pos);
                        attempts.insert(0, route);
                    } else if let Ok(route) = resolve_route(&cfg, chosen) {
                        attempts.insert(0, route);
                    }
                }
            }
            // Any failure: fail open with the original order.
        }
    }
    // Upload reduction (1.21, opt-in).
    let mut upload_note = String::new();
    if cfg_bool(&cfg.upload_reduction, "enabled") || cfg_bool(&cfg.advanced, "uploadReduction") {
        let keep_images = cfg.upload_reduction.get("keepImages")
            .and_then(|v| v.as_u64()).unwrap_or(1) as usize;
        let tool_max = cfg.upload_reduction.get("toolResultMaxChars")
            .and_then(|v| v.as_u64()).unwrap_or(2000) as usize;
        let keep_recent = cfg.upload_reduction.get("keepRecentMessages")
            .and_then(|v| v.as_u64()).unwrap_or(4) as usize;
        let (slimmed, cut) = crate::features::slim_upload(&mut canonical, keep_images, tool_max, keep_recent);
        if slimmed > 0 || cut > 0 {
            upload_note = format!("images:{slimmed},toolCharsCut:{cut}");
        }
    }
    // Sidecar pre-calls (1.10/1.11) + citation annotations (1.22).
    let (annotations, sidecar_used) = match attempts.first().cloned() {
        Some(target) => apply_sidecars(&state, &cfg, &body, &mut canonical, &target, &plugin_headers).await,
        None => (Vec::new(), Vec::new()),
    };
    let sidecar_note = sidecar_used.join(",");
    let request_fingerprint = crate::batch2::fingerprint(
        format.as_str(), &canonical.model, &canonical.system,
        &canonical.tools.iter().map(|t| t.name.clone()).collect::<Vec<_>>());

    // Structured-output emulation: optional JSON-only system instruction.
    let emulation = cfg
        .advanced
        .get("structuredOutputEmulation")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if emulation {
        if let Some(rf) = &canonical.response_format {
            let note = structured_emulation_note(rf);
            canonical.system = [canonical.system.clone(), note]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
        }
    }

    let attempts: Vec<(Provider, String, String, Vec<Option<String>>)> = attempts
        .into_iter()
        .map(|(p, m, d)| {
            let keys = ordered_keys(&state, &p);
            (p, m, d, keys)
        })
        .collect();
    let total_attempts: usize = attempts.iter().map(|a| a.3.len()).sum();
    let mut attempt_no = 0usize;
    let mut last_error: Option<(u16, String, RecordCtx)> = None;

    for (provider, model, display_model, keys) in &attempts {
        for key in keys {
            attempt_no += 1;
            let is_last = attempt_no >= total_attempts;
            let ctx = RecordCtx {
                format,
                provider_id: provider.id.clone(),
                model: model.clone(),
                display_model: display_model.clone(),
                started,
                prompt_estimate,
                stream: canonical.stream,
                pricing: cfg.pricing.clone(),
                combo: combo.clone(),
                capture_sessions: cfg.capture_sessions,
                prompt_preview: prompt_preview.clone(),
                fingerprint: request_fingerprint.clone(),
                sidecar: sidecar_note.clone(),
            };
            let opts = attempt_opts(&cfg, provider, key, canonical.stream, &plugin_headers);

            if !canonical.stream {
                match call_upstream_opts(&state.client, provider, &canonical, model, &opts).await {
                    Ok(data) => {
                        let mut parsed =
                            parse_upstream_response(&provider.adapter, &data, model);
                        if parsed.usage.is_none() {
                            let completion = estimate_tokens(&format!(
                                "{}{:?}",
                                parsed.text,
                                parsed.tool_calls.len()
                            ));
                            parsed.usage = Some(Usage {
                                prompt_tokens: prompt_estimate,
                                completion_tokens: completion,
                                total_tokens: prompt_estimate + completion,
                            });
                        }
                        // Max-output recovery (1.23, opt-in continuation).
                        let recovery_enabled = cfg_bool(&cfg.max_output_recovery, "enabled")
                            || cfg_bool(&cfg.advanced, "maxOutputRecovery");
                        let max_rounds = cfg.max_output_recovery.get("maxContinuations")
                            .and_then(|v| v.as_u64()).unwrap_or(1).min(5);
                        let mut rounds = 0u64;
                        while recovery_enabled && rounds < max_rounds
                            && parsed.finish_reason == "length" && parsed.tool_calls.is_empty() {
                            rounds += 1;
                            let mut continuation = canonical.clone();
                            continuation.messages.push(Message {
                                role: "assistant".into(),
                                content: vec![Part::Text(parsed.text.clone())],
                            });
                            continuation.messages.push(Message {
                                role: "user".into(),
                                content: vec![Part::Text(
                                    "Continue exactly where you left off. Do not repeat earlier text.".into())],
                            });
                            match call_upstream_opts(&state.client, provider, &continuation, model, &opts).await {
                                Ok(more_data) => {
                                    let more = parse_upstream_response(&provider.adapter, &more_data, model);
                                    parsed.text.push_str(&more.text);
                                    parsed.finish_reason = more.finish_reason;
                                    if let (Some(u), Some(mu)) = (&mut parsed.usage, &more.usage) {
                                        u.completion_tokens += mu.completion_tokens;
                                        u.total_tokens += mu.total_tokens;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        let structured = validate_structured(
                            &parsed.text,
                            canonical.response_format.as_ref(),
                        );
                        let (structured_valid, structured_header) = match &structured {
                            Ok(true) => (Some(true), "valid".to_string()),
                            Ok(false) => (None, "n/a".to_string()),
                            Err(reason) => (Some(false), format!("invalid: {reason}")),
                        };
                        ctx.record_extra(
                            &state,
                            200,
                            parsed.usage.as_ref(),
                            &parsed.text,
                            None,
                            structured_valid,
                        );
                        let mut response_value = build_client_response(format, &parsed, display_model);
                        crate::features::repair_citations(format.as_str(), &mut response_value, &annotations);
                        return json_response_headers(
                            200,
                            response_value,
                            &[
                                ("x-ulg-provider", provider.id.clone()),
                                ("x-ulg-model", display_model.clone()),
                                ("x-ulg-structured-output", structured_header),
                                ("x-ulg-sidecar", sidecar_note.clone()),
                                ("x-ulg-upload-reduction", upload_note.clone()),
                                ("x-ulg-fingerprint", request_fingerprint.clone()),
                            ],
                        );
                    }
                    Err(e) => {
                        mark_key_cooldown(&state, &provider.id, key, e.status);
                        crate::webaccounts::note_attempt_error(&state, provider, e.status);
                        if let Some(combo_id) = &combo {
                            if let Some(cooldown) = cfg.combos.iter()
                                .find(|c| &c.id == combo_id).map(|c| c.cooldown_seconds)
                                .filter(|s| *s > 0) {
                                if let Ok(mut map) = state.batch2.combo_cooldown.lock() {
                                    map.insert(display_model.clone(),
                                               Instant::now() + Duration::from_secs(cooldown));
                                }
                            }
                        }
                        if !is_last && (is_retryable(e.status) || fallback_enabled) {
                            state.with_inner(|inner| {
                                inner.usage.log(
                                    "warn",
                                    &format!(
                                        "Failover: {}/{} -> {} ({}), trying next target/key",
                                        provider.id, model, e.status, e.message
                                    ),
                                    json!({"provider": provider.id, "status": e.status}),
                                )
                            });
                            last_error = Some((e.status, e.message, ctx));
                            continue;
                        }
                        ctx.record(&state, e.status, None, "", Some(&e.message));
                        return json_response(
                            e.status,
                            build_client_error(format, e.status, &e.message),
                        );
                    }
                }
            }

            // Streaming: peek the first delta so upstream errors (and
            // failover) still return JSON instead of a broken stream.
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let recovery_opts = opts.clone();
            tokio::spawn(stream_upstream_opts(
                state.client.clone(),
                provider.clone(),
                canonical.clone(),
                model.clone(),
                opts,
                tx,
            ));
            let first_delta = match rx.recv().await {
                Some(Err(e)) => {
                    mark_key_cooldown(&state, &provider.id, key, e.status);
                    crate::webaccounts::note_attempt_error(&state, provider, e.status);
                    if !is_last && (is_retryable(e.status) || fallback_enabled) {
                        state.with_inner(|inner| {
                            inner.usage.log(
                                "warn",
                                &format!(
                                    "Failover (stream): {}/{} -> {} ({}), trying next target/key",
                                    provider.id, model, e.status, e.message
                                ),
                                json!({"provider": provider.id, "status": e.status}),
                            )
                        });
                        last_error = Some((e.status, e.message, ctx));
                        continue;
                    }
                    ctx.record(&state, e.status, None, "", Some(&e.message));
                    return json_response(
                        e.status,
                        build_client_error(format, e.status, &e.message),
                    );
                }
                Some(Ok(d)) => Some(d),
                None => None,
            };

            let (frame_tx, frame_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            let state2 = state.clone();
            let stream_display_model = display_model.clone();
            let response_format = canonical.response_format.clone();
            let recovery_enabled = cfg_bool(&cfg.max_output_recovery, "enabled")
                || cfg_bool(&cfg.advanced, "maxOutputRecovery");
            let recovery_max = cfg.max_output_recovery.get("maxContinuations")
                .and_then(|v| v.as_u64()).unwrap_or(1).min(5);
            let recovery_provider = provider.clone();
            let recovery_model = model.clone();
            let recovery_canonical = canonical.clone();
            tokio::spawn(async move {
                let mut writer = ClientStreamWriter::new(format, &stream_display_model);
                for frame in writer.start() {
                    if frame_tx.send(frame).is_err() {
                        return;
                    }
                }
                let mut finish_reason: Option<String> = None;
                let mut usage: Option<Usage> = None;
                let mut stream_error: Option<String> = None;
                let mut pending = first_delta;
                let mut recovery_rounds = 0u64;
                'rounds: loop {
                loop {
                    let delta = match pending.take() {
                        Some(d) => Some(d),
                        None => match rx.recv().await {
                            Some(Ok(d)) => Some(d),
                            Some(Err(e)) => {
                                stream_error = Some(e.message);
                                None
                            }
                            None => None,
                        },
                    };
                    let Some(delta) = delta else { break };
                    match delta {
                        Delta::Usage(u) => {
                            usage = Some(merge_usage(usage, u));
                        }
                        Delta::Finish { finish_reason: fr, usage: u } => {
                            finish_reason = Some(fr);
                            if let Some(u) = u {
                                usage = Some(merge_usage(usage, u));
                            }
                        }
                        Delta::Error(m) => {
                            stream_error = Some(m);
                            break;
                        }
                        other => {
                            for frame in writer.delta(&other) {
                                if frame_tx.send(frame).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
                // Max-output recovery for streams (1.23): continue generation.
                if stream_error.is_none() && recovery_enabled
                    && recovery_rounds < recovery_max
                    && finish_reason.as_deref() == Some("length") {
                    recovery_rounds += 1;
                    let mut continuation = recovery_canonical.clone();
                    continuation.messages.push(Message {
                        role: "assistant".into(),
                        content: vec![Part::Text(writer.text.clone())],
                    });
                    continuation.messages.push(Message {
                        role: "user".into(),
                        content: vec![Part::Text(
                            "Continue exactly where you left off. Do not repeat earlier text.".into())],
                    });
                    let (tx2, rx2) = tokio::sync::mpsc::unbounded_channel();
                    tokio::spawn(stream_upstream_opts(
                        state2.client.clone(), recovery_provider.clone(),
                        continuation, recovery_model.clone(), recovery_opts.clone(), tx2));
                    rx = rx2;
                    finish_reason = None;
                    continue 'rounds;
                }
                break 'rounds;
                }
                if let Some(err) = &stream_error {
                    for frame in writer.error(err) {
                        let _ = frame_tx.send(frame);
                    }
                    ctx.record(&state2, 502, usage.as_ref(), &writer.text.clone(), Some(err));
                } else {
                    if let Some(u) = &mut usage {
                        if u.total_tokens == 0 {
                            u.total_tokens = u.prompt_tokens + u.completion_tokens;
                        }
                    }
                    let structured_valid =
                        match validate_structured(&writer.text, response_format.as_ref()) {
                            Ok(true) => Some(true),
                            Ok(false) => None,
                            Err(_) => Some(false),
                        };
                    for frame in writer.finish(finish_reason.as_deref(), usage.as_ref()) {
                        let _ = frame_tx.send(frame);
                    }
                    ctx.record_extra(
                        &state2,
                        200,
                        usage.as_ref(),
                        &writer.text.clone(),
                        None,
                        structured_valid,
                    );
                }
            });

            let stream = futures_util::stream::unfold(frame_rx, |mut rx| async move {
                rx.recv()
                    .await
                    .map(|frame| (Ok::<Bytes, std::io::Error>(Bytes::from(frame)), rx))
            });
            let content_type = match format {
                ClientFormat::OllamaChat | ClientFormat::OllamaGenerate => {
                    "application/x-ndjson; charset=utf-8"
                }
                _ => "text/event-stream; charset=utf-8",
            };
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, content_type)
                .header(header::CACHE_CONTROL, "no-cache, no-transform")
                .header(header::CONNECTION, "keep-alive")
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header("x-accel-buffering", "no")
                .header("x-ulg-provider", &provider.id)
                .header("x-ulg-model", display_model)
                .header("x-ulg-sidecar", &sidecar_note)
                .header("x-ulg-fingerprint", &request_fingerprint)
                .body(Body::from_stream(stream))
                .expect("stream response");
        }
    }

    // All attempts exhausted with retryable errors.
    match last_error {
        Some((status, message, ctx)) => {
            ctx.record(&state, status, None, "", Some(&message));
            json_response(status, build_client_error(format, status, &message))
        }
        None => json_response(
            503,
            build_client_error(format, 503, "No provider attempt was made"),
        ),
    }
}

fn merge_usage(current: Option<Usage>, next: Usage) -> Usage {
    match current {
        None => next,
        Some(mut u) => {
            if next.prompt_tokens > 0 {
                u.prompt_tokens = next.prompt_tokens;
            }
            if next.completion_tokens > 0 {
                u.completion_tokens = next.completion_tokens;
            }
            if next.total_tokens > 0 {
                u.total_tokens = next.total_tokens;
            }
            u
        }
    }
}

// ---------- admin helpers ----------

/// Merge preset defaults + optional existing provider into a provider JSON,
/// keeping the stored key when the form sends it back masked/empty.
fn provider_from_body(body: &Value, existing: Option<&Provider>) -> Result<Value, HttpError> {
    let mut input = body.as_object().cloned().unwrap_or_default();
    if let Some(preset_id) = input.get("presetId").and_then(|v| v.as_str()) {
        if let Some(preset) = get_preset(preset_id) {
            input.entry("name").or_insert_with(|| json!(preset.name));
            input.entry("adapter").or_insert_with(|| json!(preset.adapter));
            input.entry("baseUrl").or_insert_with(|| json!(preset.base_url));
            input
                .entry("models")
                .or_insert_with(|| json!(preset.models));
            if !preset.env_key.is_empty() {
                input.entry("envKey").or_insert_with(|| json!(preset.env_key));
            }
            input.entry("id").or_insert_with(|| json!(preset.id));
        }
    }
    if let Some(existing) = existing {
        let mut merged = serde_json::to_value(existing)
            .unwrap_or(json!({}))
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (k, v) in input {
            merged.insert(k, v);
        }
        merged.insert("id".into(), json!(existing.id));
        let sent_key = merged
            .get("apiKey")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if sent_key.is_empty() || is_masked_key(&sent_key) {
            merged.insert("apiKey".into(), json!(existing.api_key));
        }
        if merged.get("clearApiKey").and_then(|v| v.as_bool()).unwrap_or(false) {
            merged.insert("apiKey".into(), json!(""));
        }
        // Masked/empty key pool from the dashboard means "keep existing".
        let sent_pool: Vec<String> = merged
            .get("apiKeys")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|k| k.as_str().map(|s| s.to_string()))
                    .filter(|k| !k.is_empty() && !is_masked_key(k))
                    .collect()
            })
            .unwrap_or_default();
        if sent_pool.is_empty()
            && !existing.api_keys.is_empty()
            && !merged.get("clearApiKeys").and_then(|v| v.as_bool()).unwrap_or(false)
        {
            merged.insert("apiKeys".into(), json!(existing.api_keys));
        }
        merged.remove("clearApiKeys");
        merged.remove("apiKeyCount");
        merged.remove("clearApiKey");
        merged.remove("apiKeyMasked");
        merged.remove("hasApiKey");
        merged.remove("hasKey");
        merged.remove("envKeySet");
        return Ok(Value::Object(merged));
    }
    Ok(Value::Object(input))
}

fn probe_provider(existing: &Provider, body: &Value) -> Provider {
    let mut probe = existing.clone();
    if let Some(base) = body.get("baseUrl").and_then(|v| v.as_str()) {
        if !base.is_empty() {
            probe.base_url = base.trim_end_matches('/').to_string();
        }
    }
    if let Some(adapter) = body.get("adapter").and_then(|v| v.as_str()) {
        if ADAPTERS.contains(&adapter) {
            probe.adapter = adapter.to_string();
        }
    }
    if let Some(key) = body.get("apiKey").and_then(|v| v.as_str()) {
        if !key.is_empty() && !is_masked_key(key) {
            probe.api_key = key.to_string();
        }
    }
    probe
}

// ---------- route handlers ----------

/// POST /api/open-external — { url } (admin only). Opens a sign-in URL
/// in the system default browser. The desktop webview blocks
/// window.open popups, so OAuth Connect goes through here instead:
/// the gateway runs on the user's own machine, so it can launch the
/// OS opener. https only (http allowed for loopback), no shell.
async fn api_open_external(bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let url = body.get("url").and_then(|v| v.as_str()).unwrap_or("").trim();
    let ok_scheme = url.starts_with("https://")
        || url.starts_with("http://127.0.0.1")
        || url.starts_with("http://localhost");
    if !ok_scheme || url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"') {
        return error_response(400, "Only https sign-in URLs can be opened.");
    }
    let spawned = if cfg!(target_os = "windows") {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    };
    match spawned {
        Ok(_) => json_response(200, json!({"ok": true})),
        Err(e) => error_response(502, &format!("Could not open the system browser: {e}")),
    }
}

async fn healthz(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| json_response(200, status_payload(&state, inner)))
}

async fn v1_models(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    state.with_inner(|inner| {
        if !check_auth(&inner.cfg, &headers) {
            return json_response(
                401,
                build_client_error(ClientFormat::Chat, 401, "Invalid or missing gateway API key."),
            );
        }
        let models = aggregate_models(&inner.cfg, true);
        json_response(200, json!({"object": "list", "data": models.clone(), "models": models}))
    })
}

async fn chat_completions(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    handle_completion(state, ClientFormat::Chat, headers, bytes).await
}
async fn responses_api(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    handle_completion(state, ClientFormat::Responses, headers, bytes).await
}
async fn messages_api(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    handle_completion(state, ClientFormat::Anthropic, headers, bytes).await
}

async fn api_overview(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        json_response(
            200,
            json!({
                "status": status_payload(&state, inner),
                "usage": inner.usage.summary(),
                "providers": inner.cfg.providers.iter().map(|p| p.public_json()).collect::<Vec<_>>(),
                "models": aggregate_models(&inner.cfg, false),
                "defaultModel": inner.cfg.default_model,
                "authEnabled": !inner.cfg.api_keys.is_empty(),
                "presets": PRESETS.len(),
            }),
        )
    })
}

async fn api_presets() -> Response {
    json_response(200, json!({"presets": PRESETS}))
}

async fn api_status(State(state): State<Arc<AppState>>) -> Response {
    healthz(State(state)).await
}

async fn api_usage(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    state.with_inner(|inner| {
        let mut summary = inner.usage.summary();
        let filtered: Vec<Value> = inner
            .usage
            .entries
            .iter()
            .rev()
            .filter(|e| {
                q.get("provider").map(|v| e.get("provider").and_then(|x| x.as_str()) == Some(v)).unwrap_or(true)
                    && q.get("model").map(|v| {
                        e.get("displayModel").and_then(|x| x.as_str()) == Some(v)
                            || e.get("model").and_then(|x| x.as_str()) == Some(v)
                    }).unwrap_or(true)
                    && q.get("status").and_then(|v| v.parse::<i64>().ok())
                        .map(|v| e.get("status").and_then(|x| x.as_i64()) == Some(v)).unwrap_or(true)
                    && q.get("from").map(|v| e.get("ts").and_then(|x| x.as_str()).unwrap_or("") >= v.as_str()).unwrap_or(true)
                    && q.get("to").map(|v| e.get("ts").and_then(|x| x.as_str()).unwrap_or("") <= v.as_str()).unwrap_or(true)
            })
            .take(q.get("limit").and_then(|v| v.parse().ok()).unwrap_or(500usize).min(500))
            .cloned()
            .collect();
        summary["filtered"] = json!(filtered);
        summary["filteredCount"] = json!(summary["filtered"].as_array().map(|a| a.len()).unwrap_or(0));
        json_response(200, summary)
    })
}

async fn api_logs(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let limit: usize = q
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(200)
        .min(500);
    state.with_inner(|inner| {
        let logs: Vec<Value> = inner
            .usage
            .logs
            .iter()
            .rev()
            .filter(|e| {
                q.get("level").map(|v| e.get("level").and_then(|x| x.as_str()) == Some(v)).unwrap_or(true)
                    && q.get("provider").map(|v| e.get("provider").and_then(|x| x.as_str()) == Some(v)).unwrap_or(true)
                    && q.get("status").and_then(|v| v.parse::<i64>().ok())
                        .map(|v| e.get("status").and_then(|x| x.as_i64()) == Some(v)).unwrap_or(true)
                    && q.get("q").map(|v| {
                        e.get("message").and_then(|x| x.as_str()).unwrap_or("")
                            .to_lowercase().contains(&v.to_lowercase())
                    }).unwrap_or(true)
            })
            .take(limit)
            .cloned()
            .collect();
        json_response(200, json!({"logs": logs, "count": logs.len()}))
    })
}

async fn api_models(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let models = aggregate_models(&inner.cfg, false);
        json_response(200, json!({"models": models.clone(), "data": models}))
    })
}

async fn list_providers(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        json_response(
            200,
            json!({
                "providers": inner.cfg.providers.iter().map(|p| p.public_json()).collect::<Vec<_>>(),
                "presets": PRESETS,
            }),
        )
    })
}

async fn create_provider(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let input = match provider_from_body(&body, None) {
        Ok(v) => v,
        Err(e) => return error_response(e.status, &e.message),
    };
    state.with_inner(|inner| {
        if let Some(id) = input.get("id").and_then(|v| v.as_str()) {
            if inner.cfg.providers.iter().any(|p| p.id == id) {
                return error_response(409, &format!("Provider id \"{id}\" already exists"));
            }
        }
        let ids: HashSet<String> = inner.cfg.providers.iter().map(|p| p.id.clone()).collect();
        match normalize_provider(&input, Some(&ids)) {
            Ok(provider) if validate_base_url(&provider.base_url, provider.allow_local).is_err() => {
                error_response(
                    403,
                    &validate_base_url(&provider.base_url, provider.allow_local).unwrap_err(),
                )
            }
            Ok(provider) => {
                let public = provider.public_json();
                inner.usage.log(
                    "info",
                    &format!(
                        "Provider added: {} ({} {})",
                        provider.id, provider.adapter, provider.base_url
                    ),
                    json!({}),
                );
                inner.cfg.providers.push(provider);
                state.persist(inner);
                json_response(201, json!({"provider": public}))
            }
            Err(e) => error_response(400, &e),
        }
    })
}

async fn get_provider(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    state.with_inner(|inner| match inner.cfg.providers.iter().find(|p| p.id == id) {
        Some(p) => json_response(200, json!({"provider": p.public_json()})),
        None => error_response(404, &format!("Provider \"{id}\" not found")),
    })
}

async fn update_provider(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    state.with_inner(|inner| {
        let Some(pos) = inner.cfg.providers.iter().position(|p| p.id == id) else {
            return error_response(404, &format!("Provider \"{id}\" not found"));
        };
        let existing = inner.cfg.providers[pos].clone();
        let merged = match provider_from_body(&body, Some(&existing)) {
            Ok(v) => v,
            Err(e) => return error_response(e.status, &e.message),
        };
        match normalize_provider(&merged, None) {
            Ok(updated) if validate_base_url(&updated.base_url, updated.allow_local).is_err() => {
                error_response(
                    403,
                    &validate_base_url(&updated.base_url, updated.allow_local).unwrap_err(),
                )
            }
            Ok(updated) => {
                let public = updated.public_json();
                inner.cfg.providers[pos] = updated;
                state.persist(inner);
                json_response(200, json!({"provider": public}))
            }
            Err(e) => error_response(400, &e),
        }
    })
}

async fn delete_provider(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    state.with_inner(|inner| {
        if !inner.cfg.providers.iter().any(|p| p.id == id) {
            return error_response(404, &format!("Provider \"{id}\" not found"));
        }
        inner.cfg.providers.retain(|p| p.id != id);
        if inner.cfg.default_model.starts_with(&format!("{id}/")) {
            inner.cfg.default_model = String::new();
        }
        inner.usage.log("info", &format!("Provider removed: {id}"), json!({}));
        state.persist(inner);
        json_response(200, json!({"ok": true, "deleted": id}))
    })
}


/// FreeModels has no /models endpoint, so its provider test is a real
/// chat probe ("Reply with exactly: OK") instead of model discovery.
async fn freemodels_chat_probe(state: &AppState, provider: &Provider) -> Value {
    let model = provider.models.first().cloned()
        .unwrap_or_else(|| "gpt-6-astra".to_string());
    let canonical = CanonicalRequest {
        model: model.clone(),
        messages: vec![Message {
            role: "user".into(),
            content: vec![Part::Text("Reply with exactly: OK".into())],
        }],
        ..Default::default()
    };
    let started = Instant::now();
    let opts = AttemptOpts {
        timeout: Some(Duration::from_secs(60)),
        ..Default::default()
    };
    match call_upstream_opts(&state.client, provider, &canonical, &model, &opts).await {
        Ok(data) => {
            let parsed = parse_upstream_response(&provider.adapter, &data, &model);
            json!({"ok": !parsed.text.trim().is_empty(), "status": 200,
                   "latencyMs": started.elapsed().as_millis() as i64,
                   "models": if provider.models.is_empty() { vec![model.clone()] } else { provider.models.clone() },
                   "kind": "freemodels",
                   "chatProbe": {"model": model, "reply": parsed.text.chars().take(200).collect::<String>()},
                   "note": "Live chat probe (FreeModels has no /models endpoint)"})
        }
        Err(e) => json!({"ok": false, "status": e.status,
                          "latencyMs": started.elapsed().as_millis() as i64,
                          "models": [], "kind": "freemodels", "error": e.message}),
    }
}

/// POST /api/providers/test — test an unsaved provider config.
async fn test_unsaved_provider(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let mut input = match provider_from_body(&body, None) {
        Ok(v) => v,
        Err(e) => return error_response(e.status, &e.message),
    };
    if input.get("id").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
        input["id"] = json!("test");
    }
    let provider = match normalize_provider(&input, None) {
        Ok(p) => p,
        Err(e) => return error_response(400, &e),
    };
    if let Err(e) = validate_base_url(&provider.base_url, provider.allow_local) {
        return error_response(403, &e);
    }
    let mut result = if provider.adapter == "freemodels" {
        freemodels_chat_probe(&state, &provider).await
    } else {
        discover_models(&state.client, &provider, Duration::from_secs(15)).await
    };
    result["providerId"] = json!(provider.id);
    json_response(200, result)
}

/// POST /api/providers/:id/test and /discover (discover saves models by default).
async fn test_provider(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    uri: Uri,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let discover = uri.path().ends_with("/discover");
    let existing = state.with_inner(|inner| {
        inner.cfg.providers.iter().find(|p| p.id == id).cloned()
    });
    let Some(existing) = existing else {
        return error_response(404, &format!("Provider \"{id}\" not found"));
    };
    let probe = probe_provider(&existing, &body);
    let mut result = if probe.adapter == "freemodels" && !discover {
        // Test = live chat probe; Discover = static model list.
        freemodels_chat_probe(&state, &probe).await
    } else {
        discover_models(&state.client, &probe, Duration::from_secs(15)).await
    };
    let ok = result.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    let models: Vec<String> = result
        .get("models")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|m| m.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let save = if discover {
        body.get("save").and_then(|v| v.as_bool()).unwrap_or(true)
    } else {
        body.get("updateModels")
            .or_else(|| body.get("saveModels"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    let public = state.with_inner(|inner| {
        if ok && save && !models.is_empty() {
            if let Some(p) = inner.cfg.providers.iter_mut().find(|p| p.id == id) {
                p.models = models.clone();
            }
            state.persist(inner);
        }
        inner.usage.log(
            if ok { "info" } else { "error" },
            &format!(
                "Provider test {id}: {}",
                if ok {
                    format!("ok, {} models", models.len())
                } else {
                    format!(
                        "failed ({})",
                        result.get("error").and_then(|v| v.as_str()).unwrap_or("unknown")
                    )
                }
            ),
            json!({}),
        );
        inner
            .cfg
            .providers
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.public_json())
            .unwrap_or(json!(null))
    });
    result["providerId"] = json!(id);
    result["provider"] = public;
    json_response(200, result)
}

async fn list_keys(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        json_response(
            200,
            json!({
                "keys": inner.cfg.api_keys.iter().map(|k| json!({
                    "id": key_id(k), "masked": mask_key(k),
                    "preview": mask_key(k), "prefix": mask_key(k)
                })).collect::<Vec<_>>(),
                "count": inner.cfg.api_keys.len(),
                "authEnabled": !inner.cfg.api_keys.is_empty(),
            }),
        )
    })
}

async fn create_key(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    state.with_inner(|inner| {
        let key = body
            .get("key")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("ulg-{}", random_hex(24)));
        if inner.cfg.api_keys.contains(&key) {
            return error_response(409, "That gateway key already exists");
        }
        inner.cfg.api_keys.push(key.clone());
        inner.usage.log("info", "Gateway API key created", json!({}));
        state.persist(inner);
        // Full key is returned exactly once, at creation time.
        json_response(
            201,
            json!({"key": key, "id": key_id(&key), "masked": mask_key(&key)}),
        )
    })
}

fn delete_key_inner(state: &AppState, target: &str) -> Response {
    state.with_inner(|inner| {
        let before = inner.cfg.api_keys.len();
        inner
            .cfg
            .api_keys
            .retain(|k| k != target && key_id(k) != target && mask_key(k) != target);
        if inner.cfg.api_keys.len() == before {
            return error_response(404, "Gateway key not found");
        }
        inner.usage.log("info", "Gateway API key deleted", json!({}));
        state.persist(inner);
        json_response(200, json!({"ok": true, "count": inner.cfg.api_keys.len()}))
    })
}

async fn delete_key_path(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    delete_key_inner(&state, &id)
}

async fn delete_key_body(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let target = body
        .get("id")
        .or_else(|| body.get("key"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    delete_key_inner(&state, &target)
}

async fn get_settings(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| json_response(200, settings_payload(&state, inner)))
}

async fn update_settings(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    state.with_inner(|inner| {
        let incoming = body.get("settings").cloned().unwrap_or_else(|| body.clone());
        if let Value::Object(map) = &incoming {
            for (k, v) in map {
                match k.as_str() {
                    "defaultModel" => {
                        inner.cfg.default_model = v.as_str().unwrap_or("").to_string()
                    }
                    "host" => {
                        if let Some(h) = v.as_str() {
                            if !h.is_empty() {
                                inner.cfg.settings.host = h.to_string();
                            }
                        }
                    }
                    "port" => {
                        if let Some(p) = v.as_u64() {
                            if (1..=65535).contains(&p) {
                                inner.cfg.settings.port = p as u16;
                            }
                        }
                    }
                    "logLevel" => {
                        if let Some(l) = v.as_str() {
                            inner.cfg.settings.log_level = l.to_string();
                        }
                    }
                    _ => {
                        inner.cfg.settings.extra.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        if let Some(dm) = body.get("defaultModel").and_then(|v| v.as_str()) {
            inner.cfg.default_model = dm.to_string();
        }
        state.persist(inner);
        json_response(200, settings_payload(&state, inner))
    })
}

async fn api_bridges(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    state.with_inner(|inner| {
        let ctx = BridgeContext {
            origin: origin_for(inner, &headers),
            model: default_bridge_model(&inner.cfg, q.get("model").map(|s| s.as_str())),
            auth_enabled: !inner.cfg.api_keys.is_empty(),
        };
        json_response(200, bridges_payload(&ctx))
    })
}

async fn api_bridges_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    state.with_inner(|inner| {
        let ctx = BridgeContext {
            origin: body
                .get("origin")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| origin_for(inner, &headers)),
            model: default_bridge_model(
                &inner.cfg,
                body.get("model").and_then(|v| v.as_str()),
            ),
            auth_enabled: !inner.cfg.api_keys.is_empty(),
        };
        json_response(200, bridges_payload(&ctx))
    })
}


// ---------- readiness / Gemini / Ollama / relay / sidecar ----------

async fn readyz(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let enabled = inner.cfg.providers.iter().filter(|p| p.enabled).count();
        let ready = enabled > 0;
        json_response(
            if ready { 200 } else { 503 },
            json!({
                "ready": ready,
                "ok": ready,
                "checks": {
                    "configLoaded": true,
                    "enabledProviders": enabled,
                    "models": aggregate_models(&inner.cfg, true).len(),
                    "combos": inner.cfg.combos.iter().filter(|c| c.enabled).count(),
                },
                "version": VERSION,
                "uptimeSeconds": state.started.elapsed().as_secs(),
                "errorCode": if ready { Value::Null } else { json!("no_provider_configured") },
            }),
        )
    })
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&raw[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn gemini_model_json(cfg: &Config) -> Vec<Value> {
    aggregate_models(cfg, true)
        .into_iter()
        .map(|m| {
            let id = m["id"].as_str().unwrap_or("").to_string();
            json!({
                "name": format!("models/{id}"),
                "baseModelId": id,
                "displayName": id,
                "description": format!("{} via Urmate Local Gateway", m["providerName"].as_str().unwrap_or("")),
                "inputTokenLimit": 1048576,
                "outputTokenLimit": 65536,
                "supportedGenerationMethods": ["generateContent", "streamGenerateContent", "countTokens"],
            })
        })
        .collect()
}

async fn gemini_models(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    state.with_inner(|inner| {
        if !check_auth(&inner.cfg, &headers) {
            return json_response(401, build_client_error(ClientFormat::Gemini, 401, "Invalid or missing gateway API key."));
        }
        json_response(200, json!({"models": gemini_model_json(&inner.cfg)}))
    })
}

/// Wildcard: /v1beta/models/{provider}/{model}:generateContent etc.
/// Model may itself contain slashes, so parse the action suffix off.
async fn gemini_model_action(
    State(state): State<Arc<AppState>>,
    Path(rest): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    mut headers: HeaderMap,
    method: Method,
    bytes: Bytes,
) -> Response {
    if let Some(key) = q.get("key") {
        if let Ok(v) = key.parse() {
            headers.entry("x-goog-api-key").or_insert(v);
        }
    }
    let rest = percent_decode(&rest);
    if method == Method::GET {
        let want = rest.strip_prefix("models/").unwrap_or(&rest).to_string();
        return state.with_inner(|inner| {
            if !check_auth(&inner.cfg, &headers) {
                return json_response(401, build_client_error(ClientFormat::Gemini, 401, "Invalid or missing gateway API key."));
            }
            match gemini_model_json(&inner.cfg)
                .into_iter()
                .find(|m| m["baseModelId"].as_str() == Some(want.as_str()))
            {
                Some(model) => json_response(200, model),
                None => json_response(404, build_client_error(ClientFormat::Gemini, 404, &format!("Model \"{want}\" not found"))),
            }
        });
    }
    let (model, stream) = if let Some(m) = rest.strip_suffix(":streamGenerateContent") {
        (m.to_string(), true)
    } else if let Some(m) = rest.strip_suffix(":generateContent") {
        (m.to_string(), false)
    } else if let Some(_m) = rest.strip_suffix(":countTokens") {
        let body = parse_body(&bytes).unwrap_or(json!({}));
        let canonical = parse_client_request(ClientFormat::Gemini, &body);
        let text = serde_json::to_string(&body).unwrap_or_default();
        let _ = canonical;
        return json_response(200, json!({"totalTokens": estimate_tokens(&text)}));
    } else {
        return json_response(
            404,
            build_client_error(
                ClientFormat::Gemini,
                404,
                "Expected /v1beta/models/{model}:generateContent or :streamGenerateContent",
            ),
        );
    };
    let model = model.strip_prefix("models/").unwrap_or(&model).to_string();
    handle_completion_ex(state, ClientFormat::Gemini, headers, bytes, Some(model), Some(stream)).await
}

async fn ollama_version() -> Response {
    json_response(200, json!({"version": VERSION}))
}

fn ollama_tags(cfg: &Config) -> Vec<Value> {
    aggregate_models(cfg, true)
        .into_iter()
        .map(|m| {
            let id = m["id"].as_str().unwrap_or("").to_string();
            json!({
                "name": id,
                "model": id,
                "modified_at": now_iso(),
                "size": 0,
                "digest": "",
                "details": {
                    "parent_model": "",
                    "format": "remote",
                    "family": m["adapter"].as_str().unwrap_or(""),
                    "families": [m["adapter"].as_str().unwrap_or("")],
                    "parameter_size": "",
                    "quantization_level": ""
                }
            })
        })
        .collect()
}

async fn ollama_tags_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    state.with_inner(|inner| {
        if !check_auth(&inner.cfg, &headers) {
            return json_response(401, build_client_error(ClientFormat::OllamaChat, 401, "Invalid or missing gateway API key."));
        }
        json_response(200, json!({"models": ollama_tags(&inner.cfg)}))
    })
}

async fn ollama_show(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let want = body
        .get("model")
        .or_else(|| body.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    state.with_inner(|inner| {
        if !check_auth(&inner.cfg, &headers) {
            return json_response(401, build_client_error(ClientFormat::OllamaChat, 401, "Invalid or missing gateway API key."));
        }
        match resolve_route(&inner.cfg, &want) {
            Ok((provider, model, display)) => json_response(
                200,
                json!({
                    "model": display,
                    "details": {"format": "remote", "family": provider.adapter,
                                "parameter_size": "", "quantization_level": ""},
                    "model_info": {"general.architecture": provider.adapter,
                                   "general.name": model},
                    "capabilities": ["completion", "tools", "vision"],
                    "parameters": "",
                    "template": "",
                }),
            ),
            Err(e) => json_response(e.status, build_client_error(ClientFormat::OllamaChat, e.status, &e.message)),
        }
    })
}

async fn ollama_chat(State(state): State<Arc<AppState>>, headers: HeaderMap, bytes: Bytes) -> Response {
    // Ollama streams by default; only stream:false opts out.
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(true);
    handle_completion_ex(state, ClientFormat::OllamaChat, headers, bytes, None, Some(stream)).await
}

async fn ollama_generate(State(state): State<Arc<AppState>>, headers: HeaderMap, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(true);
    handle_completion_ex(state, ClientFormat::OllamaGenerate, headers, bytes, None, Some(stream)).await
}

/// POST /v1/embeddings and /v1/images/generations: relay to an
/// OpenAI-shaped upstream with combo failover + key-pool rotation.
async fn relay_handler(
    state: Arc<AppState>,
    kind: &'static str,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let started = Instant::now();
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let requested = body.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let snapshot = state.with_inner(|inner| {
        if !check_auth(&inner.cfg, &headers) {
            return Err(auth_error());
        }
        let mut wrr = state.wrr.lock().expect("wrr lock");
        let (attempts, combo) = resolve_routes(&inner.cfg, &requested, Some(&mut wrr))?;
        Ok((attempts, combo, inner.cfg.clone(), plugin_upstream_headers(&inner.cfg, &state.home)))
    });
    let (mut attempts, combo, cfg, plugin_headers) = match snapshot {
        Ok(v) => v,
        Err(e) => return error_response(e.status, &e.message),
    };
    crate::batch2::prefer_selected_attempts(&cfg, &mut attempts);
    let path = if kind == "embeddings" { "embeddings" } else { "images/generations" };
    let mut last: Option<(u16, String)> = None;
    let total: usize = attempts.iter().map(|(p, _, _)| p.resolved_keys().len().max(1)).sum();
    let mut n = 0usize;
    for (provider, model, display) in &attempts {
        if !matches!(provider.adapter.as_str(), "openai-chat" | "responses") {
            let message = format!(
                "{kind} relay needs an OpenAI-shaped upstream; provider \"{}\" uses adapter \"{}\"",
                provider.id, provider.adapter
            );
            state.with_inner(|inner| {
                inner.usage.record(json!({"clientFormat": kind, "provider": provider.id,
                    "model": model, "displayModel": display, "status": 501,
                    "latencyMs": started.elapsed().as_millis() as i64,
                    "promptTokens": 0, "completionTokens": 0, "totalTokens": 0,
                    "error": message, "errorCode": "not_implemented"}))
            });
            return error_response(501, &message);
        }
        for key in ordered_keys(&state, provider) {
            n += 1;
            let mut payload = body.clone();
            payload["model"] = json!(model);
            let opts = attempt_opts(&cfg, provider, &key, false, &plugin_headers);
            match relay_json(&state.client, provider, path, &payload, &opts).await {
                Ok(mut data) => {
                    let prompt = data.get("usage").and_then(|u| u.get("prompt_tokens")).and_then(|v| v.as_i64()).unwrap_or(0);
                    let total_tokens = data.get("usage").and_then(|u| u.get("total_tokens")).and_then(|v| v.as_i64()).unwrap_or(prompt);
                    let cost = cost_for(&cfg.pricing, &provider.id, model, display, prompt, 0);
                    state.with_inner(|inner| {
                        let mut entry = json!({"clientFormat": kind, "provider": provider.id,
                            "model": model, "displayModel": display, "status": 200,
                            "latencyMs": started.elapsed().as_millis() as i64,
                            "promptTokens": prompt, "completionTokens": 0,
                            "totalTokens": total_tokens});
                        if let Some(c) = cost { entry["costUsd"] = json!(c); }
                        if let Some(combo) = &combo { entry["combo"] = json!(combo); }
                        inner.usage.record(entry);
                    });
                    if data.get("model").is_some() {
                        data["model"] = json!(display);
                    }
                    return json_response_headers(
                        200,
                        data,
                        &[("x-ulg-provider", provider.id.clone()), ("x-ulg-model", display.clone())],
                    );
                }
                Err(e) => {
                    mark_key_cooldown(&state, &provider.id, &key, e.status);
                    if n < total && is_retryable(e.status) {
                        last = Some((e.status, e.message));
                        continue;
                    }
                    state.with_inner(|inner| {
                        inner.usage.record(json!({"clientFormat": kind, "provider": provider.id,
                            "model": model, "displayModel": display, "status": e.status,
                            "latencyMs": started.elapsed().as_millis() as i64,
                            "promptTokens": 0, "completionTokens": 0, "totalTokens": 0,
                            "error": e.message, "errorCode": error_code(e.status, &e.message)}))
                    });
                    return error_response(e.status, &e.message);
                }
            }
        }
    }
    let (status, message) = last.unwrap_or((503, "No provider attempt was made".into()));
    error_response(status, &message)
}

async fn embeddings(State(state): State<Arc<AppState>>, headers: HeaderMap, bytes: Bytes) -> Response {
    relay_handler(state, "embeddings", headers, bytes).await
}

async fn images_generations(State(state): State<Arc<AppState>>, headers: HeaderMap, bytes: Bytes) -> Response {
    relay_handler(state, "images", headers, bytes).await
}

/// WebSocket Responses transport (axum `ws` feature compiled in).
///
/// Canonical endpoint is the Responses path itself: Codex (with
/// `supports_websockets = true`, which our own Codex connect writes) and
/// the OpenAI SDKs upgrade `GET /v1/responses` to a WebSocket — there is
/// no `/ws` suffix in the protocol. Serving only `/v1/responses/ws` made
/// that upgrade hit the POST-only route and fail with 405, after which
/// Codex retried, fell back to HTTPS POST, and surfaced whatever upstream
/// error that produced. `/v1/responses/ws` stays as a legacy alias.
///
/// Client frames (OpenAI Responses WebSocket mode):
/// `{"type":"response.create", ...Responses body fields at top level...}`
/// — flattened, NOT nested under `"response"` (the nested form and a bare
/// Responses body are still accepted for older gateway clients).
/// `generate:false` is a prewarm: no model call, no usage recorded; the
/// returned response id can be chained via `previous_response_id`, and
/// later turns may send only incremental `input` items with
/// `previous_response_id` (connection-local cache reconstructs the full
/// input; a full-history resend is detected and used as-is).
/// Server frames are the same event payloads as SSE `data:` lines
/// (response.created … response.completed / response.failed), with
/// `stream_id` echoed when the client sent one. No greeting frame is
/// sent on the canonical path (Codex's event parser does not expect
/// one); the legacy alias keeps its `session.created` greeting.
async fn responses_ws(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ws: Option<axum::extract::ws::WebSocketUpgrade>,
) -> Response {
    responses_ws_inner(state, headers, ws, false).await
}

async fn responses_ws_legacy(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ws: Option<axum::extract::ws::WebSocketUpgrade>,
) -> Response {
    responses_ws_inner(state, headers, ws, true).await
}

async fn responses_ws_inner(
    state: Arc<AppState>,
    headers: HeaderMap,
    ws: Option<axum::extract::ws::WebSocketUpgrade>,
    legacy: bool,
) -> Response {
    let authed = state.with_inner(|inner| check_auth(&inner.cfg, &headers));
    if !authed {
        return json_response(401, build_client_error(
            ClientFormat::Responses, 401, "Invalid or missing gateway API key."));
    }
    let Some(ws) = ws else {
        return json_response(426, json!({"error": {
            "message": "WebSocket upgrade required. Connect a WebSocket client to ws://<host>/v1/responses and send {\"type\":\"response.create\",\"model\":...,\"input\":[...]}, or use POST /v1/responses with stream=true.",
            "type": "invalid_request_error", "code": "upgrade_required",
            "errorCode": "upgrade_required",
            "fallback": {"method": "POST", "path": "/v1/responses", "stream": true}}}));
    };
    // Codex sends the whole conversation (tools, history, images) in one
    // response.create frame; axum/tungstenite's default 16 MiB frame cap
    // would drop the socket on large turns.
    ws.max_message_size(64 * 1024 * 1024)
        .max_frame_size(64 * 1024 * 1024)
        .on_upgrade(move |socket| handle_responses_socket(state, headers, socket, legacy))
}

/// One normalized client turn from a WebSocket text frame.
struct WsTurn {
    /// Responses request body (transport fields stripped, stream forced).
    body: Value,
    stream_id: Option<String>,
    generate: bool,
    previous_response_id: Option<String>,
}

/// Normalize a client frame into a turn. `Ok(None)` = frame handled
/// elsewhere / ignorable (ping, cancel, unknown future event types —
/// ignoring those is safer than erroring a Codex turn).
fn normalize_ws_frame(frame: Value) -> Result<Option<WsTurn>, String> {
    let Some(obj) = frame.as_object() else {
        return Err("frame is not a JSON object".into());
    };
    let frame_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let mut body = match frame_type {
        // Flattened protocol form: body fields sit next to "type".
        "response.create" => match obj.get("response") {
            // Legacy gateway form: {"type":"response.create","response":{...}}
            Some(nested) if nested.is_object() && !obj.contains_key("model") && !obj.contains_key("input") => {
                nested.clone()
            }
            _ => frame.clone(),
        },
        // Bare Responses body (no envelope).
        "" if obj.contains_key("model") || obj.contains_key("input") => frame.clone(),
        _ => return Ok(None),
    };
    let stream_id = body
        .get("stream_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let generate = body.get("generate").and_then(|v| v.as_bool()).unwrap_or(true);
    let previous_response_id = body
        .get("previous_response_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    if let Some(map) = body.as_object_mut() {
        // Transport/envelope fields must not leak into the request body
        // (an upstream Responses provider rejects `generate`, and
        // `previous_response_id` is resolved against the local cache —
        // our response ids are gateway-local, unknown upstream).
        for key in ["type", "stream_id", "generate", "previous_response_id", "background"] {
            map.remove(key);
        }
        map.insert("stream".into(), json!(true));
    }
    Ok(Some(WsTurn { body, stream_id, generate, previous_response_id }))
}

/// Normalize a Responses `input` value to an item array.
fn ws_input_items(body: &Value) -> Vec<Value> {
    match body.get("input") {
        Some(Value::Array(items)) => items.clone(),
        Some(Value::String(text)) if !text.is_empty() => vec![json!({
            "type": "message", "role": "user",
            "content": [{"type": "input_text", "text": text}]})],
        _ => Vec::new(),
    }
}

/// A completed/prewarmed turn kept for `previous_response_id` chaining.
struct WsCachedTurn {
    /// Full request body; `input` = merged input + this turn's output.
    body: Value,
    /// Length of the merged input before this turn's output was appended,
    /// so a full-history resend that omits output items is still
    /// recognized as a resend instead of being duplicated.
    base_input_len: usize,
}

/// Resolve a turn against the connection cache: merge incremental input
/// onto the previous turn, inherit omitted fields (model/instructions/
/// tools), and strip nothing else. Returns the body to execute, or an
/// error frame payload when `previous_response_id` is unknown and the
/// input is clearly only the new items (client should resend in full,
/// e.g. via the HTTPS fallback).
fn resolve_ws_turn(
    cache: &[(String, WsCachedTurn)],
    turn: &WsTurn,
) -> Result<Value, Value> {
    let Some(prev_id) = &turn.previous_response_id else {
        return Ok(turn.body.clone());
    };
    let Some((_, prev)) = cache.iter().rev().find(|(id, _)| id == prev_id) else {
        let items = ws_input_items(&turn.body);
        let looks_full = items.len() > 1
            && items.iter().any(|i| {
                matches!(
                    i.get("type").and_then(|v| v.as_str()),
                    Some("function_call") | Some("reasoning")
                ) || i.get("role").and_then(|v| v.as_str()) == Some("assistant")
            });
        if looks_full {
            // Full history resent alongside a stale id: just run it.
            return Ok(turn.body.clone());
        }
        return Err(ws_error_frame(
            400,
            "previous_response_not_found",
            &format!(
                "previous_response_id \"{prev_id}\" is not in this connection's cache; \
                 resend the full input or reconnect"
            ),
            turn.body.get("model").and_then(|v| v.as_str()).unwrap_or(""),
            turn.stream_id.as_deref(),
        ));
    };
    let prev_items = ws_input_items(&prev.body);
    let new_items = ws_input_items(&turn.body);
    let is_resend = (!prev_items.is_empty()
        && new_items.len() >= prev_items.len()
        && new_items[..prev_items.len()] == prev_items[..])
        || (prev.base_input_len > 0
            && new_items.len() > prev.base_input_len
            && new_items[..prev.base_input_len] == prev_items[..prev.base_input_len]);
    let merged = if is_resend {
        new_items
    } else {
        let mut all = prev_items;
        all.extend(new_items);
        all
    };
    // Previous body as the base so omitted fields inherit; the new turn
    // overrides whatever it actually sent.
    let mut body = prev.body.clone();
    if let (Some(dst), Some(src)) = (body.as_object_mut(), turn.body.as_object()) {
        for (k, v) in src {
            if k != "input" {
                dst.insert(k.clone(), v.clone());
            }
        }
        dst.insert("input".into(), Value::Array(merged));
        dst.insert("stream".into(), json!(true));
    }
    Ok(body)
}

/// Terminal error frame in the shape Codex parses: `response.failed`
/// with `response.error.{code,message}`, plus top-level `error`/`status`
/// for other clients. (The old shape nested the whole HTTP error body
/// under `error`, which Codex could not read a message from.)
fn ws_error_frame(
    status: u16,
    code: &str,
    message: &str,
    model: &str,
    stream_id: Option<&str>,
) -> Value {
    let mut frame = json!({
        "type": "response.failed",
        "status": status,
        "sequence_number": 0,
        "response": {
            "id": crate::util::uid("resp"),
            "object": "response",
            "created_at": crate::util::now_unix(),
            "status": "failed",
            "model": model,
            "output": [],
            "error": {"code": code, "message": message},
            "incomplete_details": null,
        },
        "error": {"message": message, "type": crate::features::error_type(status), "code": code},
    });
    if let Some(sid) = stream_id {
        frame["stream_id"] = json!(sid);
    }
    frame
}

/// Synthetic created+completed pair for a `generate:false` prewarm.
/// No upstream call is made and no usage is recorded.
fn ws_prewarm_frames(model: &str, stream_id: Option<&str>) -> (String, Vec<Value>) {
    let id = crate::util::uid("resp");
    let response = json!({
        "id": id,
        "object": "response",
        "created_at": crate::util::now_unix(),
        "status": "completed",
        "model": model,
        "output": [],
        "output_text": "",
        "parallel_tool_calls": true,
        "tool_choice": "auto",
        "tools": [],
        "error": null,
        "incomplete_details": null,
        "usage": {"input_tokens": 0, "output_tokens": 0, "total_tokens": 0,
                  "input_tokens_details": {"cached_tokens": 0},
                  "output_tokens_details": {"reasoning_tokens": 0}},
    });
    let mut frames = Vec::new();
    for (seq, event) in [(0, "response.created"), (1, "response.completed")] {
        let mut frame = json!({"type": event, "sequence_number": seq, "response": response});
        if let Some(sid) = stream_id {
            frame["stream_id"] = json!(sid);
        }
        frames.push(frame);
    }
    (id, frames)
}

async fn handle_responses_socket(
    state: Arc<AppState>,
    headers: HeaderMap,
    socket: axum::extract::ws::WebSocket,
    legacy: bool,
) {
    use axum::extract::ws::Message as WsMessage;
    use futures_util::{SinkExt, StreamExt};
    // Split + reader task: client pings must be answered (and queued
    // turns buffered) while a slow upstream turn is still streaming —
    // polling recv only between turns starves keepalives for minutes
    // on museai-class upstreams and Codex drops the socket.
    let (mut sink, mut stream) = socket.split();
    let (in_tx, mut in_rx) = tokio::sync::mpsc::unbounded_channel::<WsMessage>();
    tokio::spawn(async move {
        while let Some(Ok(message)) = stream.next().await {
            if in_tx.send(message).is_err() {
                break;
            }
        }
    });
    if legacy {
        let _ = sink.send(WsMessage::Text(json!({
            "type": "session.created", "session": {"id": crate::util::uid("ws"),
            "transport": "websocket", "path": "/v1/responses/ws"}}).to_string())).await;
    }
    let mut cache: Vec<(String, WsCachedTurn)> = Vec::new();
    let mut pending: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut next_ping = tokio::time::Instant::now() + Duration::from_secs(30);
    'outer: loop {
        let text = if let Some(text) = pending.pop_front() {
            text
        } else {
            loop {
                tokio::select! {
                    message = in_rx.recv() => match message {
                        Some(WsMessage::Text(text)) => break text,
                        Some(WsMessage::Binary(data)) => {
                            match String::from_utf8(data) {
                                Ok(text) => break text,
                                Err(_) => continue,
                            }
                        }
                        Some(WsMessage::Ping(data)) => {
                            if sink.send(WsMessage::Pong(data)).await.is_err() { return; }
                        }
                        Some(WsMessage::Close(_)) | None => return,
                        _ => {}
                    },
                    _ = tokio::time::sleep_until(next_ping) => {
                        next_ping = tokio::time::Instant::now() + Duration::from_secs(30);
                        if sink.send(WsMessage::Ping(Vec::new())).await.is_err() { return; }
                    }
                }
            }
        };
        let frame: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                let err = ws_error_frame(400, "invalid_request", "frame is not valid JSON", "", None);
                if sink.send(WsMessage::Text(err.to_string())).await.is_err() {
                    return;
                }
                continue;
            }
        };
        if frame.get("type").and_then(|v| v.as_str()) == Some("ping") {
            if sink.send(WsMessage::Text(json!({"type": "pong"}).to_string())).await.is_err() {
                return;
            }
            continue;
        }
        let turn = match normalize_ws_frame(frame) {
            Ok(Some(turn)) => turn,
            Ok(None) => continue,
            Err(message) => {
                let err = ws_error_frame(400, "invalid_request", &message, "", None);
                if sink.send(WsMessage::Text(err.to_string())).await.is_err() {
                    return;
                }
                continue;
            }
        };
        let model = turn.body.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let body = match resolve_ws_turn(&cache, &turn) {
            Ok(body) => body,
            Err(err_frame) => {
                if sink.send(WsMessage::Text(err_frame.to_string())).await.is_err() {
                    return;
                }
                continue;
            }
        };
        if !turn.generate {
            // Prewarm: remember the request state, hand back an id to
            // chain from, never touch the upstream or usage log.
            let (id, frames) = ws_prewarm_frames(&model, turn.stream_id.as_deref());
            let base_input_len = ws_input_items(&body).len();
            cache.push((id, WsCachedTurn { body, base_input_len }));
            if cache.len() > 16 {
                cache.remove(0);
            }
            for frame in frames {
                if sink.send(WsMessage::Text(frame.to_string())).await.is_err() {
                    return;
                }
            }
            continue;
        }
        let base_input_len = ws_input_items(&body).len();
        let bytes = Bytes::from(body.to_string());
        let response = handle_completion_ex(
            state.clone(), ClientFormat::Responses, headers.clone(),
            bytes, None, Some(true)).await;
        let status = response.status().as_u16();
        let is_sse = response.headers().get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.contains("text/event-stream")).unwrap_or(false);
        let (_parts, resp_body) = response.into_parts();
        if !is_sse {
            let collected = axum::body::to_bytes(resp_body, MAX_BODY).await
                .unwrap_or_default();
            let payload: Value = serde_json::from_slice(&collected)
                .unwrap_or_else(|_| json!({}));
            let frame = if status == 200 && payload.get("object").and_then(|v| v.as_str()) == Some("response") {
                let mut f = json!({"type": "response.completed", "sequence_number": 0,
                                   "response": payload});
                if let Some(sid) = &turn.stream_id {
                    f["stream_id"] = json!(sid);
                }
                f
            } else {
                let message = payload.get("error").and_then(|e| e.get("message"))
                    .and_then(|v| v.as_str())
                    .or_else(|| payload.get("message").and_then(|v| v.as_str()))
                    .unwrap_or("upstream request failed")
                    .to_string();
                ws_error_frame(
                    status,
                    crate::features::error_code(status, &message),
                    &message,
                    &model,
                    turn.stream_id.as_deref(),
                )
            };
            if sink.send(WsMessage::Text(frame.to_string())).await.is_err() {
                return;
            }
            continue;
        }
        // Stream SSE frames -> WS JSON text frames, answering pings and
        // buffering further turns meanwhile.
        let mut data_stream = resp_body.into_data_stream();
        let mut buffer = String::new();
        let mut completed: Option<(String, Vec<Value>)> = None;
        'stream: loop {
            tokio::select! {
                chunk = data_stream.next() => {
                    let Some(chunk) = chunk else { break 'stream };
                    let Ok(chunk) = chunk else { break 'stream };
                    buffer.push_str(&String::from_utf8_lossy(&chunk));
                    while let Some(end) = buffer.find("\n\n") {
                        let block: String = buffer.drain(..end + 2).collect();
                        for line in block.lines() {
                            let Some(data) = line.strip_prefix("data:") else { continue };
                            let data = data.trim();
                            if data == "[DONE]" || data.is_empty() {
                                continue;
                            }
                            let mut out = data.to_string();
                            if let Ok(mut event) = serde_json::from_str::<Value>(data) {
                                if let Some(sid) = &turn.stream_id {
                                    event["stream_id"] = json!(sid);
                                    out = event.to_string();
                                }
                                if matches!(
                                    event.get("type").and_then(|v| v.as_str()),
                                    Some("response.completed") | Some("response.incomplete")
                                ) {
                                    if let Some(resp) = event.get("response") {
                                        if let Some(id) = resp.get("id").and_then(|v| v.as_str()) {
                                            let output = resp.get("output")
                                                .and_then(|v| v.as_array()).cloned()
                                                .unwrap_or_default();
                                            completed = Some((id.to_string(), output));
                                        }
                                    }
                                }
                            }
                            if sink.send(WsMessage::Text(out)).await.is_err() {
                                return;
                            }
                        }
                    }
                },
                message = in_rx.recv() => match message {
                    Some(WsMessage::Ping(data)) => {
                        if sink.send(WsMessage::Pong(data)).await.is_err() { return; }
                    }
                    Some(WsMessage::Text(text)) => {
                        let is_cancel = serde_json::from_str::<Value>(&text).ok()
                            .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(|t| t.to_string()))
                            .map(|t| t == "response.cancel" || t == "response.interrupt")
                            .unwrap_or(false);
                        if is_cancel {
                            let mut frame = json!({
                                "type": "response.cancelled", "sequence_number": 0,
                                "response": {"id": crate::util::uid("resp"),
                                    "object": "response",
                                    "created_at": crate::util::now_unix(),
                                    "status": "cancelled", "model": model, "output": [],
                                    "error": null, "incomplete_details": null}});
                            if let Some(sid) = &turn.stream_id {
                                frame["stream_id"] = json!(sid);
                            }
                            let _ = sink.send(WsMessage::Text(frame.to_string())).await;
                            continue 'outer;
                        }
                        pending.push_back(text);
                    }
                    Some(WsMessage::Binary(data)) => {
                        if let Ok(text) = String::from_utf8(data) {
                            pending.push_back(text);
                        }
                    }
                    Some(WsMessage::Close(_)) | None => return,
                    _ => {}
                },
                _ = tokio::time::sleep_until(next_ping) => {
                    next_ping = tokio::time::Instant::now() + Duration::from_secs(30);
                    if sink.send(WsMessage::Ping(Vec::new())).await.is_err() { return; }
                }
            }
        }
        if let Some((id, output)) = completed {
            let mut stored = body.clone();
            let mut items = ws_input_items(&stored);
            items.extend(output);
            if let Some(map) = stored.as_object_mut() {
                map.insert("input".into(), Value::Array(items));
            }
            cache.push((id, WsCachedTurn { body: stored, base_input_len }));
            if cache.len() > 16 {
                cache.remove(0);
            }
        }
    }
}

/// Web-search / vision sidecars: relay to a configured provider model
/// (config sidecar.searchModel / sidecar.visionModel, provider/model).
async fn sidecar_handler(
    state: Arc<AppState>,
    kind: &'static str,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let started = Instant::now();
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let snapshot = state.with_inner(|inner| {
        if !check_auth(&inner.cfg, &headers) {
            return Err(auth_error());
        }
        Ok(inner.cfg.clone())
    });
    let cfg = match snapshot {
        Ok(c) => c,
        Err(e) => return error_response(e.status, &e.message),
    };
    let configured = if kind == "search" {
        cfg.sidecar.search_model.clone()
    } else {
        cfg.sidecar.vision_model.clone()
    };
    let requested = body
        .get("model")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&configured)
        .to_string();
    if requested.is_empty() {
        return error_response(
            400,
            &format!(
                "Sidecar \"{kind}\" is not configured. Set sidecar.{}Model in config (provider/model) or pass \"model\" in the request.",
                kind
            ),
        );
    }
    let (provider, model, display) = match resolve_route(&cfg, &requested) {
        Ok(r) => r,
        Err(e) => return error_response(e.status, &e.message),
    };
    let mut canonical = CanonicalRequest {
        model: display.clone(),
        ..Default::default()
    };
    if kind == "search" {
        let query = body.get("query").and_then(|v| v.as_str()).unwrap_or("");
        if query.is_empty() {
            return error_response(400, "sidecar search needs a \"query\"");
        }
        canonical.system = "You are a web-search sidecar. Answer the query with the most \
            relevant, current information you know, cite sources inline when possible, \
            and say plainly when you are unsure or the information may be stale."
            .into();
        canonical.messages.push(Message {
            role: "user".into(),
            content: vec![Part::Text(query.to_string())],
        });
    } else {
        let prompt = body
            .get("prompt")
            .and_then(|v| v.as_str())
            .unwrap_or("Describe this image in detail.");
        let mut parts = vec![Part::Text(prompt.to_string())];
        if let Some(url) = body.get("imageUrl").and_then(|v| v.as_str()) {
            parts.push(Part::Image { url: Some(url.to_string()), data: None, media_type: None });
        } else if let Some(data) = body.get("imageData").and_then(|v| v.as_str()) {
            parts.push(Part::Image {
                url: None,
                data: Some(data.to_string()),
                media_type: Some(
                    body.get("mediaType").and_then(|v| v.as_str()).unwrap_or("image/png").to_string(),
                ),
            });
        } else {
            return error_response(400, "sidecar vision needs \"imageUrl\" or \"imageData\" (base64)");
        }
        canonical.system = "You are a vision sidecar. Answer about the image precisely.".into();
        canonical.messages.push(Message { role: "user".into(), content: parts });
    }
    let plugin_headers = plugin_upstream_headers(&cfg, &state.home);
    let mut last: Option<(u16, String)> = None;
    for key in ordered_keys(&state, &provider) {
        let opts = attempt_opts(&cfg, &provider, &key, false, &plugin_headers);
        match call_upstream_opts(&state.client, &provider, &canonical, &model, &opts).await {
            Ok(data) => {
                let parsed = parse_upstream_response(&provider.adapter, &data, &model);
                let usage = parsed.usage.clone().unwrap_or_default();
                let cost = cost_for(&cfg.pricing, &provider.id, &model, &display, usage.prompt_tokens, usage.completion_tokens);
                state.with_inner(|inner| {
                    let mut entry = json!({"clientFormat": format!("sidecar-{kind}"),
                        "provider": provider.id, "model": model, "displayModel": display,
                        "status": 200, "latencyMs": started.elapsed().as_millis() as i64,
                        "promptTokens": usage.prompt_tokens,
                        "completionTokens": usage.completion_tokens,
                        "totalTokens": usage.total_tokens});
                    if let Some(c) = cost { entry["costUsd"] = json!(c); }
                    inner.usage.record(entry);
                });
                return json_response(
                    200,
                    json!({"ok": true, "kind": kind, "model": display, "text": parsed.text,
                           "usage": {"promptTokens": usage.prompt_tokens,
                                     "completionTokens": usage.completion_tokens,
                                     "totalTokens": usage.total_tokens}}),
                );
            }
            Err(e) => {
                mark_key_cooldown(&state, &provider.id, &key, e.status);
                if is_retryable(e.status) {
                    last = Some((e.status, e.message));
                    continue;
                }
                return error_response(e.status, &e.message);
            }
        }
    }
    let (status, message) = last.unwrap_or((503, "No provider attempt was made".into()));
    error_response(status, &message)
}

async fn sidecar_search(State(state): State<Arc<AppState>>, headers: HeaderMap, bytes: Bytes) -> Response {
    sidecar_handler(state, "search", headers, bytes).await
}

async fn sidecar_vision(State(state): State<Arc<AppState>>, headers: HeaderMap, bytes: Bytes) -> Response {
    sidecar_handler(state, "vision", headers, bytes).await
}

// ---------- static dashboard ----------

fn dashboard_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = std::env::var("ULG_DASHBOARD_DIR").or_else(|_| std::env::var("URMATE_DASHBOARD_DIR")) {
        if !dir.is_empty() {
            candidates.push(PathBuf::from(dir));
        }
    }
    // crates/gateway -> <repo>/dashboard/dist (dev checkout layout)
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../dashboard/dist"),
    );
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("dashboard/dist"));
        candidates.push(cwd.join("../dashboard/dist"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("dashboard/dist"));
            candidates.push(dir.join("../dashboard/dist"));
            candidates.push(dir.join("../../dashboard/dist"));
        }
    }
    candidates.into_iter().find(|c| c.join("index.html").is_file())
}

fn mime_for(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn placeholder_page() -> Response {
    let html = r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Urmate Local Gateway</title>
<style>body{font-family:system-ui,sans-serif;background:#0b1020;color:#e8ecf8;
display:grid;place-items:center;min-height:100vh;margin:0}
main{max-width:560px;padding:2rem}h1{font-size:1.6rem}a{color:#8ab4ff}
code{background:#1a2242;padding:.1rem .35rem;border-radius:.3rem}</style></head>
<body><main>
<h1>Urmate Local Gateway</h1>
<p>By Gaurav Kumar Yadav — <a href="https://urmate.tech">urmate.tech</a> (MIT).
The dashboard build (<code>dashboard/dist</code>) was not found, so this
placeholder is served instead. The API is fully available:</p>
<ul>
<li><a href="/healthz">/healthz</a></li>
<li><a href="/v1/models">/v1/models</a></li>
<li><a href="/api/overview">/api/overview</a></li>
<li><a href="/api/providers">/api/providers</a></li>
<li><a href="/api/presets">/api/presets</a></li>
<li><a href="/api/bridges">/api/bridges</a> (Codex / Claude Code / Cursor / … configs)</li>
</ul>
<p>POST <code>/v1/chat/completions</code>, <code>/v1/responses</code> and
<code>/v1/messages</code> with model <code>provider/model</code>.</p>
</main></body></html>"#;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Body::from(html))
        .expect("placeholder")
}

async fn fallback(method: Method, uri: Uri) -> Response {
    let path = uri.path().to_string();
    if method == Method::OPTIONS {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET,POST,PUT,PATCH,DELETE,OPTIONS")
            .header(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                "authorization,content-type,x-api-key,anthropic-version,x-ulg-dashboard-key",
            )
            .body(Body::empty())
            .expect("options");
    }
    if path.starts_with("/api/") || path.starts_with("/v1/") || path.starts_with("/v1beta/") {
        return error_response(404, &format!("Unknown endpoint: {method} {path}"));
    }
    if method != Method::GET && method != Method::HEAD {
        return error_response(404, &format!("Unknown endpoint: {method} {path}"));
    }
    let Some(dir) = dashboard_dir() else {
        return placeholder_page();
    };
    let rel = if path == "/" { "index.html" } else { path.trim_start_matches('/') };
    // Reject traversal; only serve inside the dashboard dir.
    let mut file = dir.clone();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return error_response(403, "Forbidden");
        }
        file.push(part);
    }
    let target = if file.is_file() {
        file
    } else if !rel.contains('.') {
        dir.join("index.html") // SPA fallback
    } else {
        return error_response(404, "Not found");
    };
    match std::fs::read(&target) {
        Ok(data) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime_for(&target))
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(Body::from(data))
            .expect("static"),
        Err(_) => placeholder_page(),
    }
}

/// Admin guard for management /api/* routes. Gateway-shaped routes that
/// happen to live under /api (Ollama, sidecar) and the OAuth callback
/// (protected by state) are exempt and do their own auth.
async fn admin_guard(
    State(state): State<Arc<AppState>>,
    req: axum::extract::Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    let exempt = matches!(
        path.as_str(),
        "/api/version" | "/api/tags" | "/api/show" | "/api/chat" | "/api/generate"
            | "/api/oauth/callback" | "/api/pairing/verify" | "/api/remote/pair"
            | "/api/dashboard-key"
            | "/api/remote/relay/messages" | "/api/remote/relay/poll"
    ) || path.starts_with("/api/sidecar/")
            || path == "/api/museai/cookie-sync"
            || path == "/api/geminiweb/cookie-sync"
            || path == "/api/chatgptweb/cookie-sync"
            || path == "/api/claudeweb/cookie-sync"
            || path == "/api/grokweb/cookie-sync";
    if !exempt {
        let headers = req.headers().clone();
        let ok = state.with_inner(|inner| check_admin(&inner.cfg, &headers))
            || crate::batch2::dashboard_token_ok(&state, &headers);
        if !ok {
            return error_response(
                401,
                "Admin key required for management API. Send Authorization: Bearer <admin-key> or x-admin-key. Gateway keys do not grant admin access.",
            );
        }
    }
    next.run(req).await
}

pub fn build_app(state: Arc<AppState>) -> Router {
    // Built-in tunl tunnel: auto-start on gateway boot if configured.
    crate::tunl::maybe_auto_start(&state);
    // Built-in MuseAI sidecar: restart on boot if left enabled, else its
    // persisted provider routes into a dead port (502 per request).
    crate::museai::maybe_auto_start(&state);
    let api = Router::new()
        .route("/api/overview", get(api_overview))
        .route("/api/status", get(api_status))
        .route("/api/usage", get(api_usage))
        .route("/api/logs", get(api_logs))
        .route("/api/models", get(api_models))
        .route("/api/presets", get(api_presets))
        .route("/api/bridges", get(api_bridges).post(api_bridges_post))
        // Codex integration: connect/disconnect ~/.codex, generated model
        // catalog + reload, launcher shim (see codex.rs). Admin-guarded
        // like the rest of the management API.
        .route("/api/codex", get(crate::codex::api_status))
        .route("/api/codex/status", get(crate::codex::api_status))
        .route("/api/codex/connect", post(crate::codex::api_connect))
        .route("/api/codex/disconnect", post(crate::codex::api_disconnect))
        .route("/api/codex/reload-models", post(crate::codex::api_reload_models))
        .route("/api/codex/shim", post(crate::codex::api_shim))
        .route("/api/codex/shim/uninstall", post(crate::codex::api_shim_uninstall))
        .route("/api/providers", get(list_providers).post(create_provider))
        .route("/api/providers/test", post(test_unsaved_provider))
        .route(
            "/api/providers/:id",
            get(get_provider)
                .put(update_provider)
                .patch(update_provider)
                .delete(delete_provider),
        )
        .route("/api/providers/:id/test", post(test_provider))
        .route("/api/providers/:id/discover", post(test_provider))
        .route("/api/keys", get(list_keys).post(create_key).delete(delete_key_body))
        // Loopback-only dashboard auto-key (see dashboard_auth_mw).
        .route("/api/dashboard-key", get(api_dashboard_key))
        .route("/api/keys/:id", delete(delete_key_path))
        .route(
            "/api/settings",
            get(get_settings).put(update_settings).patch(update_settings).post(update_settings),
        )
        // Combos / pricing / quota
        .route("/api/combos", get(crate::mgmt::list_combos).post(crate::mgmt::create_combo))
        .route(
            "/api/combos/:id",
            get(crate::mgmt::get_combo)
                .put(crate::mgmt::update_combo)
                .patch(crate::mgmt::update_combo)
                .delete(crate::mgmt::delete_combo),
        )
        .route(
            "/api/pricing",
            get(crate::mgmt::list_pricing)
                .post(crate::mgmt::upsert_pricing)
                .put(crate::mgmt::upsert_pricing)
                .delete(crate::mgmt::delete_pricing),
        )
        .route("/api/quota", get(crate::mgmt::quota))
        .route("/api/aliases", get(crate::mgmt::list_aliases).post(crate::mgmt::upsert_alias).delete(crate::mgmt::delete_alias))
        // Management surface
        .route("/api/system/memory", get(crate::mgmt::system_memory))
        .route("/api/connections", get(crate::mgmt::connections))
        .route("/api/integrations", get(crate::mgmt::integrations))
        .route("/api/advisor", get(crate::mgmt::get_advisor).post(crate::mgmt::set_advisor).put(crate::mgmt::set_advisor))
        .route(
            "/api/sessions",
            get(crate::mgmt::list_sessions)
                .post(crate::mgmt::set_session_capture)
                .delete(crate::mgmt::clear_sessions),
        )
        .route("/api/storage", get(crate::mgmt::storage))
        .route("/api/startup", get(crate::mgmt::startup))
        .route("/api/profiles", get(crate::mgmt::list_profiles).post(crate::mgmt::create_profile))
        .route(
            "/api/profiles/:id",
            get(crate::mgmt::get_profile)
                .put(crate::mgmt::update_profile)
                .delete(crate::mgmt::delete_profile),
        )
        .route("/api/profiles/:id/apply", post(crate::mgmt::apply_profile))
        .route("/api/compatibility", get(crate::mgmt::compatibility))
        .route("/api/advanced", get(crate::mgmt::get_advanced).post(crate::mgmt::set_advanced).put(crate::mgmt::set_advanced))
        .route("/api/telemetry", get(crate::mgmt::get_telemetry).post(crate::mgmt::set_telemetry).put(crate::mgmt::set_telemetry))
        .route("/api/plugins", get(crate::mgmt::list_plugins_handler))
        .route("/api/plugins/:id", post(crate::mgmt::toggle_plugin))
        .route("/api/lab", get(crate::mgmt::get_lab).post(crate::mgmt::set_lab).put(crate::mgmt::set_lab))
        .route("/api/capabilities", get(crate::mgmt::capabilities))
        // OAuth (generic, config-driven)
        .route("/api/oauth", get(crate::mgmt::oauth_list))
        .route("/api/oauth/providers", post(crate::mgmt::oauth_create_provider))
        .route(
            "/api/oauth/providers/:id",
            axum::routing::put(crate::mgmt::oauth_update_provider)
                .delete(crate::mgmt::oauth_delete_provider),
        )
        .route("/api/oauth/start", get(crate::mgmt::oauth_start).post(crate::mgmt::oauth_start_post))
        .route("/api/open-external", post(api_open_external))
        .route("/api/oauth/callback", get(crate::mgmt::oauth_callback))
        .route("/api/oauth/device", post(crate::mgmt::oauth_device))
        .route("/api/oauth/device/poll", post(crate::mgmt::oauth_device_poll))
        .route("/api/oauth/manual", post(crate::mgmt::oauth_manual))
        .route("/api/oauth/disconnect", post(crate::mgmt::oauth_disconnect))
        // Batch-2 management surface
        .route("/api/catalog", get(crate::batch2::catalog))
        .route("/api/registry", get(crate::batch2::registry))
        .route("/api/free-models", get(crate::batch2::free_models))
        .route("/api/protocols", get(crate::batch2::protocols))
        .route("/api/models/diagnose", post(crate::batch2::diagnose_model))
        .route("/api/accounts", get(crate::batch2::list_accounts).post(crate::batch2::create_account))
        .route("/api/accounts/import", post(crate::batch2::import_accounts))
        .route("/api/accounts/pause-exhausted", post(crate::batch2::pause_exhausted_accounts))
        .route("/api/accounts/refresh-quotas", post(crate::batch2::refresh_account_quotas))
        .route("/api/accounts/credits", post(crate::batch2::toggle_account_credits))
        .route("/api/accounts/use-next", post(crate::batch2::rotate_next_account))
        .route(
            "/api/accounts/:id",
            axum::routing::put(crate::batch2::update_account)
                .patch(crate::batch2::update_account)
                .delete(crate::batch2::delete_account),
        )
        .route("/api/accounts/:id/pause", post(crate::batch2::pause_account))
        .route("/api/accounts/:id/resume", post(crate::batch2::resume_account))
        .route("/api/accounts/:id/test", post(crate::batch2::test_account))
        .route("/api/accounts/:id/use-next", post(crate::batch2::use_next_account))
        .route("/api/account-pools", get(crate::batch2::list_pools).post(crate::batch2::upsert_pool))
        .route("/api/account-pools/:id", delete(crate::batch2::delete_pool))
        .route("/api/bridges/policy", get(crate::batch2::get_bridge_policy).post(crate::batch2::set_bridge_policy).put(crate::batch2::set_bridge_policy))
        .route("/api/bridges/subagent-surface", get(crate::batch2::get_subagent_surface).post(crate::batch2::set_subagent_surface).put(crate::batch2::set_subagent_surface))
        .route("/api/bridges/:id/connect", post(crate::batch2::bridge_connect))
        .route("/api/bridges/:id/disconnect", post(crate::batch2::bridge_disconnect))
        .route("/api/remote/pairing-code", post(crate::batch2::remote_pairing_code))
        .route("/api/remote/pair", post(crate::batch2::remote_pair))
        .route("/api/remote/relay/messages", post(crate::batch2::remote_relay_post))
        .route("/api/remote/relay/poll", get(crate::batch2::remote_relay_poll))
        .route("/api/remote/grants", get(crate::batch2::list_grants).post(crate::batch2::create_grant))
        .route("/api/remote/grants/check", post(crate::batch2::check_grant))
        .route("/api/remote/grants/:id", delete(crate::batch2::delete_grant))
        .route("/api/messages", get(crate::batch2::list_messages).post(crate::batch2::post_message))
        .route("/api/messages/:id/ack", post(crate::batch2::ack_message))
        .route("/api/delegate", post(crate::batch2::delegate))
        .route("/api/advisor/consult", post(crate::batch2::advisor_consult))
        .route("/api/pairing/code", post(crate::batch2::pairing_code))
        .route("/api/pairing/verify", post(crate::batch2::pairing_verify))
        .route("/api/feature-flags", get(crate::batch2::feature_flags))
        .route("/api/telemetry/send-now", post(crate::batch2::telemetry_send_now))
        .route("/api/lab/evidence/run", post(crate::batch2::lab_evidence_run))
        .route("/api/lab/evidence", get(crate::batch2::lab_evidence_list))
        .route("/api/debug", get(crate::batch2::debug_ring))
        .route("/api/debug/traces", get(crate::batch2::protocols))
        .route("/api/importers/scan", get(crate::batch2::importers))
        .route("/api/credentials/detect", get(crate::batch2::credentials_detect))
        .route("/api/ownership", get(crate::batch2::ownership))
        .route("/api/service/units", get(crate::batch2::service_units_handler))
        .route("/api/system/build-info", get(crate::batch2::build_info_handler))
        .route("/api/system/proxy", get(crate::batch2::proxy_status))
        .route("/api/update", get(crate::batch2::update_status).post(crate::batch2::set_update_channel))
        .route("/api/update/apply", post(crate::batch2::update_apply))
        .route("/api/update/rollback", post(crate::batch2::update_rollback))
        .route("/api/update/check", get(crate::batch2::update_check_handler))
        .route("/api/update/download-apply", post(crate::batch2::update_download_apply))
        .route("/api/update/progress", get(crate::batch2::update_progress_handler))
        .route("/api/update/restart", post(crate::batch2::update_restart))
        .route("/api/oauth/refresh", post(crate::mgmt::oauth_refresh))
        // Built-in MuseAI (top feature): sidecar lifecycle, cookie sync,
        // voice catalog and media proxies. Cookie sync is admin-exempt and
        // password-authenticated (see museai.rs); the rest are admin routes.
        .route("/api/museai/status", get(crate::museai::api_status))
        .route("/api/museai/start", post(crate::museai::api_start))
        .route("/api/museai/stop", post(crate::museai::api_stop))
        .route("/api/museai/config", post(crate::museai::api_config))
        .route("/api/museai/sync-password", post(crate::museai::api_sync_password))
        .route(
            "/api/museai/cookie-sync",
            post(crate::museai::api_cookie_sync).options(crate::museai::api_cookie_sync_options),
        )
        .route("/api/museai/voices", get(crate::museai::api_voices))
        .route("/api/museai/chat", post(crate::museai::api_chat))
        .route("/api/museai/image", post(crate::museai::api_image))
        .route("/api/museai/video", post(crate::museai::api_video))
        .route("/api/museai/video/:id", get(crate::museai::api_video_poll))
        .route("/api/museai/tts", post(crate::museai::api_tts))
        // Built-in Gemini Web (top feature alongside MuseAI).
        .route("/api/geminiweb/status", get(crate::geminiweb::api_status))
        .route("/api/geminiweb/start", post(crate::geminiweb::api_start))
        .route("/api/geminiweb/stop", post(crate::geminiweb::api_stop))
        .route("/api/geminiweb/config", post(crate::geminiweb::api_config))
        .route("/api/geminiweb/sync-password", post(crate::geminiweb::api_sync_password))
        .route(
            "/api/geminiweb/cookie-sync",
            post(crate::geminiweb::api_cookie_sync).options(crate::geminiweb::api_cookie_sync_options),
        )
        .route("/api/geminiweb/chat", post(crate::geminiweb::api_chat))
        // Built-in ChatGPT Web (top feature alongside MuseAI + Gemini Web).
        .route("/api/chatgptweb/status", get(crate::chatgptweb::api_status))
        .route("/api/chatgptweb/start", post(crate::chatgptweb::api_start))
        .route("/api/chatgptweb/stop", post(crate::chatgptweb::api_stop))
        .route("/api/chatgptweb/config", post(crate::chatgptweb::api_config))
        .route("/api/chatgptweb/sync-password", post(crate::chatgptweb::api_sync_password))
        .route(
            "/api/chatgptweb/cookie-sync",
            post(crate::chatgptweb::api_cookie_sync).options(crate::chatgptweb::api_cookie_sync_options),
        )
        .route("/api/chatgptweb/chat", post(crate::chatgptweb::api_chat))
        // Built-in Claude Web (top feature alongside MuseAI + Gemini/ChatGPT Web).
        .route("/api/claudeweb/status", get(crate::claudeweb::api_status))
        .route("/api/claudeweb/start", post(crate::claudeweb::api_start))
        .route("/api/claudeweb/stop", post(crate::claudeweb::api_stop))
        .route("/api/claudeweb/config", post(crate::claudeweb::api_config))
        .route("/api/claudeweb/sync-password", post(crate::claudeweb::api_sync_password))
        .route(
            "/api/claudeweb/cookie-sync",
            post(crate::claudeweb::api_cookie_sync).options(crate::claudeweb::api_cookie_sync_options),
        )
        .route("/api/claudeweb/chat", post(crate::claudeweb::api_chat))
        .route("/api/grokweb/status", get(crate::grokweb::api_status))
        .route("/api/grokweb/start", post(crate::grokweb::api_start))
        .route("/api/grokweb/stop", post(crate::grokweb::api_stop))
        .route("/api/grokweb/config", post(crate::grokweb::api_config))
        .route("/api/grokweb/sync-password", post(crate::grokweb::api_sync_password))
        .route(
            "/api/grokweb/cookie-sync",
            post(crate::grokweb::api_cookie_sync).options(crate::grokweb::api_cookie_sync_options),
        )
        .route("/api/grokweb/chat", post(crate::grokweb::api_chat))
        // Multi-account pool for the built-in web providers.
        .route("/api/web-accounts/:provider",
               get(crate::webaccounts::api_list).post(crate::webaccounts::api_create))
        .route("/api/web-accounts/:provider/:id",
               delete(crate::webaccounts::api_delete))
        .route("/api/web-accounts/:provider/:id/pause",
               post(crate::webaccounts::api_pause))
        .route("/api/web-accounts/:provider/:id/resume",
               post(crate::webaccounts::api_resume))
        .route("/api/web-accounts/:provider/:id/test",
               post(crate::webaccounts::api_test))
        // Built-in tunl tunnel (one-click public URL; see tunl.rs).
        // Admin routes like the rest of the management API.
        .route("/api/tunl/status", get(crate::tunl::api_status))
        .route("/api/tunl/start", post(crate::tunl::api_start))
        .route("/api/tunl/stop", post(crate::tunl::api_stop))
        .route("/api/tunl/config", post(crate::tunl::api_config))
        .route("/api/tunl/verify", post(crate::tunl::api_verify))
        // Sidecar + Ollama (gateway auth, admin-exempt)
        .route("/api/sidecar/search", post(sidecar_search))
        .route("/api/sidecar/vision", post(sidecar_vision))
        .route("/api/version", get(ollama_version))
        .route("/api/tags", get(ollama_tags_handler))
        .route("/api/show", post(ollama_show))
        .route("/api/chat", post(ollama_chat))
        .route("/api/generate", post(ollama_generate))
        .route_layer(middleware::from_fn_with_state(state.clone(), admin_guard));

    Router::new()
        // Sign in with ChatGPT requires the loopback redirect path to be
        // exactly /auth/callback; same handler as /api/oauth/callback
        // (protected by the OAuth state value, no admin key).
        .route("/auth/callback", get(crate::mgmt::oauth_callback))
        .route("/healthz", get(healthz))
        .route("/health", get(healthz))
        .route("/readyz", get(readyz))
        .route("/ready", get(readyz))
        .route("/v1/models", get(v1_models))
        .route("/v1/chat/completions", post(chat_completions))
        // POST = Responses API; GET = WebSocket upgrade on the same path
        // (that is where Codex/OpenAI SDKs connect — see responses_ws).
        .route("/v1/responses", post(responses_api).get(responses_ws))
        .route("/v1/responses/ws", get(responses_ws_legacy))
        .route("/v1/messages", post(messages_api))
        .route("/v1/embeddings", post(embeddings))
        .route("/v1/images/generations", post(images_generations))
        .route("/v1beta/models", get(gemini_models))
        .route("/v1beta/models/*rest", get(gemini_model_action).post(gemini_model_action))
        .merge(api)
        .fallback(any(fallback))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        // Outermost: strips/verifies dashboard-key headers (see above).
        .layer(middleware::from_fn_with_state(state.clone(), dashboard_auth_mw))
        .with_state(state)
}

/// Bind and serve until Ctrl-C / SIGTERM.
pub async fn serve(host: &str, port: u16, state: Arc<AppState>) -> Result<(), String> {
    let addr = format!("{host}:{port}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AddrInUse {
                // Port-holder refusal (4.2): name the holder when known.
                let holder = std::fs::read_to_string(state.home.join("gateway.pid"))
                    .map(|pid| format!(" (pid file says pid {})", pid.trim()))
                    .unwrap_or_default();
                format!("Port {port} already in use{holder} — refusing to start a second gateway. Try \"ulg status\", \"ulg stop\", or a different --port. [exit:port-in-use]")
            } else {
                format!("Cannot bind {addr}: {e}")
            }
        })?;
    let display_host = if host == "0.0.0.0" || host == "::" { "127.0.0.1" } else { host };
    println!("Urmate Local Gateway v{VERSION} — by Gaurav Kumar Yadav (urmate.tech)");
    println!("Dashboard : http://{display_host}:{port}/");
    println!("API       : http://{display_host}:{port}/v1  (chat/completions, responses, messages, models)");
    println!("Config    : {}", config_path_in(&state.home).display());
    let pid_file = state.home.join("gateway.pid");
    let _ = std::fs::write(&pid_file, std::process::id().to_string());
    crate::batch2::write_sentinel(&state.home, port);
    crate::batch2::spawn_telemetry_scheduler(state.clone());
    {
        let home = state.home.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                crate::batch2::write_sentinel(&home, port);
            }
        });
    }
    let result = axum::serve(listener, build_app(state).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            println!("\nShutting down…");
        })
        .await
        .map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&pid_file);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg_with_provider() -> Config {
        let mut cfg = Config::default();
        cfg.providers.push(
            normalize_provider(
                &json!({"id":"mock","name":"Mock","adapter":"openai-chat",
                    "baseUrl":"http://127.0.0.1:9/v1","models":["mock-model"]}),
                None,
            )
            .unwrap(),
        );
        cfg
    }

    #[test]
    fn route_resolution() {
        let cfg = cfg_with_provider();
        let (p, m, d) = resolve_route(&cfg, "mock/mock-model").unwrap();
        assert_eq!((p.id.as_str(), m.as_str(), d.as_str()), ("mock", "mock-model", "mock/mock-model"));
        let (_, m, _) = resolve_route(&cfg, "mock-model").unwrap();
        assert_eq!(m, "mock-model");
        // Unknown provider/model falls back to first enabled provider, model as-is
        // (lets Codex send any model name through the single configured provider).
        let (p, m, _) = resolve_route(&cfg, "gpt-5-codex").unwrap();
        assert_eq!((p.id.as_str(), m.as_str()), ("mock", "gpt-5-codex"));
        assert!(resolve_route(&Config::default(), "x").is_err());
    }

    #[test]
    fn dashboard_local_gate() {
        let peer: SocketAddr = "127.0.0.1:51000".parse().unwrap();
        let ext: SocketAddr = "203.0.113.9:51000".parse().unwrap();
        let mk = |pairs: &[(&str, &str)]| {
            let mut h = HeaderMap::new();
            for (k, v) in pairs {
                h.insert(
                    axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                    v.parse().unwrap(),
                );
            }
            h
        };
        // Genuine local dashboard.
        assert!(is_local_dashboard_request(Some(peer),
            &mk(&[("host", "127.0.0.1:20200"), ("origin", "http://127.0.0.1:20200"),
                  ("sec-fetch-site", "same-origin")])));
        assert!(is_local_dashboard_request(Some(peer),
            &mk(&[("host", "localhost:20200")])));
        assert!(is_local_dashboard_request(Some("[::1]:51000".parse().unwrap()),
            &mk(&[("host", "[::1]:20200")])));
        // External peer, even with a loopback Host spoof.
        assert!(!is_local_dashboard_request(Some(ext),
            &mk(&[("host", "127.0.0.1:20200")])));
        // Tunnel/proxy-forwarded: loopback peer but public Host.
        assert!(!is_local_dashboard_request(Some(peer),
            &mk(&[("host", "abc123.tunl.example"), ("origin", "https://abc123.tunl.example")])));
        // Forwarding-header spoof / proxied request.
        assert!(!is_local_dashboard_request(Some(peer),
            &mk(&[("host", "127.0.0.1:20200"), ("x-forwarded-for", "203.0.113.9")])));
        assert!(!is_local_dashboard_request(Some(peer),
            &mk(&[("host", "127.0.0.1:20200"), ("x-real-ip", "203.0.113.9")])));
        // Cross-site fetch from a random website / DNS rebinding.
        assert!(!is_local_dashboard_request(Some(peer),
            &mk(&[("host", "127.0.0.1:20200"), ("origin", "https://evil.example"),
                  ("sec-fetch-site", "cross-site")])));
        assert!(!is_local_dashboard_request(Some(peer),
            &mk(&[("host", "evil.example:20200")])));
        // Missing peer info (not served with connect-info) or Host: fail closed.
        assert!(!is_local_dashboard_request(None, &mk(&[("host", "127.0.0.1:20200")])));
        assert!(!is_local_dashboard_request(Some(peer), &HeaderMap::new()));
    }

    #[test]
    fn dashboard_key_provisioned_0600_and_stable() {
        let home = std::env::temp_dir().join(format!(
            "ulg-dash-key-test-{}-{}", std::process::id(), random_hex(6)));
        let key = load_or_create_dashboard_key(&home);
        assert!(key.starts_with("ulg-dash-") && key.len() >= 40);
        // Stable across restarts (read back, not regenerated).
        assert_eq!(load_or_create_dashboard_key(&home), key);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dashboard_key_path(&home)).unwrap()
                .permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn auth_check() {
        let mut cfg = Config::default();
        let headers = HeaderMap::new();
        assert!(check_auth(&cfg, &headers));
        cfg.api_keys.push("ulg-secret".into());
        assert!(!check_auth(&cfg, &headers));
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer ulg-secret".parse().unwrap());
        assert!(check_auth(&cfg, &headers));
        let mut headers = HeaderMap::new();
        headers.insert("x-api-key", "ulg-secret".parse().unwrap());
        assert!(check_auth(&cfg, &headers));
        // Middleware-verified local dashboard marker (spoofed copies are
        // stripped by dashboard_auth_mw before handlers run).
        let mut headers = HeaderMap::new();
        headers.insert(DASHBOARD_AUTHED_HEADER, "1".parse().unwrap());
        assert!(check_auth(&cfg, &headers));
    }
    #[test]
    fn ws_frame_normalization_codex_shape() {
        // Codex flattened form: body fields next to "type".
        let turn = normalize_ws_frame(json!({
            "type": "response.create", "model": "museai/museai-chat",
            "instructions": "sys",
            "input": [{"type": "message", "role": "user",
                       "content": [{"type": "input_text", "text": "hi"}]}],
            "tools": [], "generate": false, "stream_id": "lane-1",
            "previous_response_id": null
        })).unwrap().unwrap();
        assert!(!turn.generate);
        assert_eq!(turn.stream_id.as_deref(), Some("lane-1"));
        assert_eq!(turn.previous_response_id, None);
        assert_eq!(turn.body["model"], "museai/museai-chat");
        assert_eq!(turn.body["stream"], true);
        for stripped in ["type", "generate", "stream_id", "previous_response_id"] {
            assert!(turn.body.get(stripped).is_none(), "{stripped} leaked");
        }
        // Legacy nested form and bare body still work.
        let nested = normalize_ws_frame(json!({
            "type": "response.create",
            "response": {"model": "m", "input": "hello"}
        })).unwrap().unwrap();
        assert_eq!(nested.body["model"], "m");
        assert!(nested.generate);
        let bare = normalize_ws_frame(json!({"model": "m", "input": "hello"}))
            .unwrap().unwrap();
        assert_eq!(bare.body["input"], "hello");
        // Unknown/ping/cancel frames are ignorable, not errors.
        assert!(normalize_ws_frame(json!({"type": "ping"})).unwrap().is_none());
        assert!(normalize_ws_frame(json!({"type": "response.cancel"})).unwrap().is_none());
    }

    #[test]
    fn ws_previous_response_chaining() {
        let user = |text: &str| json!({"type": "message", "role": "user",
            "content": [{"type": "input_text", "text": text}]});
        let cached_body = json!({
            "model": "museai/museai-chat", "instructions": "sys", "stream": true,
            "input": [user("first"),
                      {"type": "function_call", "id": "fc_1", "call_id": "call_1",
                       "name": "exec", "arguments": "{}"}]
        });
        let cache = vec![("resp_prev".to_string(), WsCachedTurn {
            body: cached_body, base_input_len: 1,
        })];
        // Incremental turn: only the tool output is sent.
        let turn = normalize_ws_frame(json!({
            "type": "response.create", "previous_response_id": "resp_prev",
            "input": [{"type": "function_call_output", "call_id": "call_1",
                       "output": "done"}]
        })).unwrap().unwrap();
        let merged = resolve_ws_turn(&cache, &turn).unwrap();
        assert_eq!(merged["model"], "museai/museai-chat"); // inherited
        assert_eq!(merged["instructions"], "sys"); // inherited
        assert_eq!(merged["input"].as_array().unwrap().len(), 3);
        assert_eq!(merged["input"][2]["type"], "function_call_output");
        // Full-history resend must not be duplicated.
        let turn = normalize_ws_frame(json!({
            "type": "response.create", "model": "museai/museai-chat",
            "previous_response_id": "resp_prev",
            "input": [user("first"),
                      {"type": "function_call", "id": "fc_1", "call_id": "call_1",
                       "name": "exec", "arguments": "{}"},
                      {"type": "function_call_output", "call_id": "call_1",
                       "output": "done"}]
        })).unwrap().unwrap();
        let merged = resolve_ws_turn(&cache, &turn).unwrap();
        assert_eq!(merged["input"].as_array().unwrap().len(), 3);
        // Unknown id + incremental-only input: typed error for fallback.
        let turn = normalize_ws_frame(json!({
            "type": "response.create", "model": "m",
            "previous_response_id": "resp_gone",
            "input": [{"type": "function_call_output", "call_id": "c", "output": "x"}]
        })).unwrap().unwrap();
        let err = resolve_ws_turn(&cache, &turn).unwrap_err();
        assert_eq!(err["type"], "response.failed");
        assert_eq!(err["response"]["error"]["code"], "previous_response_not_found");
        // Unknown id + full history: run as-is.
        let turn = normalize_ws_frame(json!({
            "type": "response.create", "model": "m",
            "previous_response_id": "resp_gone",
            "input": [user("first"),
                      {"type": "message", "role": "assistant",
                       "content": [{"type": "output_text", "text": "hi"}]},
                      user("again")]
        })).unwrap().unwrap();
        assert!(resolve_ws_turn(&cache, &turn).is_ok());
    }

    #[test]
    fn ws_prewarm_and_error_frame_shapes() {
        let (id, frames) = ws_prewarm_frames("museai/museai-chat", Some("lane-1"));
        assert!(id.starts_with("resp_"));
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["type"], "response.created");
        assert_eq!(frames[1]["type"], "response.completed");
        assert_eq!(frames[1]["response"]["id"], id);
        assert_eq!(frames[1]["response"]["output"].as_array().unwrap().len(), 0);
        assert_eq!(frames[1]["stream_id"], "lane-1");
        let err = ws_error_frame(502, "upstream_error", "sidecar down", "m", None);
        assert_eq!(err["type"], "response.failed");
        assert_eq!(err["status"], 502);
        assert_eq!(err["response"]["status"], "failed");
        assert_eq!(err["response"]["error"]["message"], "sidecar down");
        assert_eq!(err["error"]["code"], "upstream_error");
    }

    /// End-to-end over a real socket: WS upgrade on GET /v1/responses
    /// (the Codex path that used to 405), generate:false prewarm, then a
    /// chained incremental turn against a mock chat upstream.
    #[tokio::test]
    async fn ws_responses_upgrade_prewarm_and_turn() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // Mock upstream (openai-chat SSE).
        let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = upstream.accept().await else { break };
                let seen = seen2.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let header_end = loop {
                        let n = sock.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 { return; }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let len: usize = headers.lines()
                        .find_map(|l| l.to_lowercase().strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse().ok()))
                        .unwrap_or(0);
                    while buf.len() < header_end + len {
                        let n = sock.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 { break; }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    seen.lock().unwrap().push(
                        String::from_utf8_lossy(&buf[header_end..]).to_string());
                    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"hello from mock\"}}]}\n\n\
                               data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2,\"total_tokens\":5}}\n\n\
                               data: [DONE]\n\n";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        sse.len(), sse);
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        let home = std::env::temp_dir().join(format!(
            "ulg-ws-test-{}-{}", std::process::id(), random_hex(6)));
        std::fs::create_dir_all(&home).unwrap();
        let mut cfg = Config::default();
        cfg.providers.push(normalize_provider(&json!({
            "id": "mock", "name": "Mock", "adapter": "openai-chat",
            "baseUrl": format!("http://127.0.0.1:{upstream_port}/v1"),
            "models": ["mock-model"], "allowLocal": true}), None).unwrap());
        let state = AppState::new(home.clone(), cfg);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener,
                build_app(state).into_make_service_with_connect_info::<SocketAddr>()).await;
        });

        // Plain GET (no upgrade) is 426 with a fallback hint, not 405.
        let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        sock.write_all(b"GET /v1/responses HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\r\n")
            .await.unwrap();
        let mut raw = Vec::new();
        sock.read_to_end(&mut raw).await.unwrap();
        let raw = String::from_utf8_lossy(&raw);
        assert!(raw.starts_with("HTTP/1.1 426"), "{raw}");

        // WebSocket upgrade on the canonical path.
        let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        sock.write_all(format!(
            "GET /v1/responses HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\n\
             upgrade: websocket\r\nconnection: Upgrade\r\n\
             sec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             sec-websocket-version: 13\r\n\r\n").as_bytes()).await.unwrap();
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            let n = sock.read(&mut tmp).await.unwrap();
            assert!(n > 0, "socket closed during upgrade");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
        assert!(headers.starts_with("HTTP/1.1 101"), "{headers}");
        let mut rest = buf.split_off(header_end);

        async fn send_text(sock: &mut tokio::net::TcpStream, text: &str) {
            use tokio::io::AsyncWriteExt;
            let payload = text.as_bytes();
            let mask = [0x12u8, 0x34, 0x56, 0x78];
            let mut frame = vec![0x81u8];
            if payload.len() < 126 {
                frame.push(0x80 | payload.len() as u8);
            } else {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
            }
            frame.extend_from_slice(&mask);
            frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
            sock.write_all(&frame).await.unwrap();
        }
        async fn read_frame(
            sock: &mut tokio::net::TcpStream,
            rest: &mut Vec<u8>,
        ) -> Option<Value> {
            use tokio::io::AsyncReadExt;
            loop {
                if rest.len() >= 2 {
                    let opcode = rest[0] & 0x0f;
                    let mut len = (rest[1] & 0x7f) as usize;
                    let mut off = 2;
                    if len == 126 && rest.len() >= 4 {
                        len = u16::from_be_bytes([rest[2], rest[3]]) as usize;
                        off = 4;
                    } else if len == 127 && rest.len() >= 10 {
                        len = u64::from_be_bytes(rest[2..10].try_into().unwrap()) as usize;
                        off = 10;
                    }
                    if len < 126 || rest.len() >= off {
                        if rest.len() >= off + len {
                            let payload = rest[off..off + len].to_vec();
                            rest.drain(..off + len);
                            if opcode == 8 {
                                return None;
                            }
                            if opcode == 9 || opcode == 10 {
                                continue;
                            }
                            return serde_json::from_slice(&payload).ok();
                        }
                    }
                }
                let mut tmp = [0u8; 8192];
                let n = sock.read(&mut tmp).await.unwrap_or(0);
                if n == 0 {
                    return None;
                }
                rest.extend_from_slice(&tmp[..n]);
            }
        }

        // Prewarm (generate:false): created+completed, no upstream call.
        send_text(&mut sock, &json!({
            "type": "response.create", "model": "mock/mock-model",
            "instructions": "sys", "generate": false,
            "input": [{"type": "message", "role": "user",
                       "content": [{"type": "input_text", "text": "prewarm context"}]}]
        }).to_string()).await;
        let created = read_frame(&mut sock, &mut rest).await.unwrap();
        assert_eq!(created["type"], "response.created", "{created}");
        let completed = read_frame(&mut sock, &mut rest).await.unwrap();
        assert_eq!(completed["type"], "response.completed", "{completed}");
        let prewarm_id = completed["response"]["id"].as_str().unwrap().to_string();
        assert!(seen.lock().unwrap().is_empty(), "prewarm must not call upstream");

        // Chained incremental turn (Codex shape).
        send_text(&mut sock, &json!({
            "type": "response.create", "model": "mock/mock-model",
            "previous_response_id": prewarm_id,
            "input": [{"type": "message", "role": "user",
                       "content": [{"type": "input_text", "text": "real question"}]}]
        }).to_string()).await;
        let mut types = Vec::new();
        let mut delta_text = String::new();
        loop {
            let event = tokio::time::timeout(
                Duration::from_secs(10), read_frame(&mut sock, &mut rest))
                .await.expect("timed out waiting for WS event")
                .expect("socket closed mid-turn");
            let ty = event["type"].as_str().unwrap_or("").to_string();
            if ty == "response.output_text.delta" {
                delta_text.push_str(event["delta"].as_str().unwrap_or(""));
            }
            types.push(ty.clone());
            if ty == "response.completed" || ty == "response.failed" {
                assert_eq!(ty, "response.completed", "{event}");
                break;
            }
        }
        assert_eq!(types.first().map(|s| s.as_str()), Some("response.created"));
        assert_eq!(delta_text, "hello from mock");
        // Upstream saw prewarm context merged with the incremental input.
        let bodies = seen.lock().unwrap().clone();
        assert_eq!(bodies.len(), 1);
        assert!(bodies[0].contains("prewarm context"), "{}", bodies[0]);
        assert!(bodies[0].contains("real question"), "{}", bodies[0]);
        let _ = std::fs::remove_dir_all(&home);
    }

}
