//! HTTP server: OpenAI Chat / Responses / Anthropic Messages APIs,
//! management API for the dashboard, and static dashboard hosting.
//! Binds 127.0.0.1:20200 by default.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use axum::routing::{any, delete, get, post};
use axum::Router;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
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
use crate::upstream::{call_upstream, discover_models, stream_upstream};
use crate::usage::UsageStore;
use crate::util::{
    estimate_tokens, is_masked_key, key_id, mask_key, now_iso, random_hex, timing_safe_eq,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_BODY: usize = 25 * 1024 * 1024;

pub struct Inner {
    pub cfg: Config,
    cfg_mtime: Option<SystemTime>,
    pub usage: UsageStore,
}

pub struct AppState {
    pub inner: Mutex<Inner>,
    pub client: reqwest::Client,
    pub home: PathBuf,
    pub started: Instant,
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
        Arc::new(AppState {
            inner: Mutex::new(Inner { cfg, cfg_mtime, usage }),
            client: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            home,
            started: Instant::now(),
        })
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
                inner.cfg = cfg;
                inner.cfg_mtime = mtime;
            }
        }
    }

    fn persist(&self, inner: &mut Inner) {
        if let Ok(cfg) = save_config_to(&self.home, &inner.cfg) {
            inner.cfg = cfg;
            inner.cfg_mtime = std::fs::metadata(config_path_in(&self.home))
                .and_then(|m| m.modified())
                .ok();
        }
    }

    fn with_inner<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let mut inner = self.inner.lock().expect("state lock");
        self.reload_if_changed(&mut inner);
        f(&mut inner)
    }
}

#[derive(Debug)]
pub struct HttpError {
    pub status: u16,
    pub message: String,
}

impl HttpError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        HttpError { status, message: message.into() }
    }
}

fn json_response(status: u16, value: Value) -> Response {
    let body = value.to_string();
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::OK))
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(Body::from(body))
        .expect("response")
}

fn error_response(status: u16, message: &str) -> Response {
    json_response(status, json!({"error": {"message": message, "type": "api_error", "code": status}}))
}

fn parse_body(bytes: &Bytes) -> Result<Value, HttpError> {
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
    out
}

/// Resolve "provider/model" (or a bare model) to (provider, model, displayModel).
pub fn resolve_route(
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

fn check_auth(cfg: &Config, headers: &HeaderMap) -> bool {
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
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    !presented.is_empty() && cfg.api_keys.iter().any(|k| timing_safe_eq(k, &presented))
}

fn status_payload(state: &AppState, inner: &Inner) -> Value {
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
        "time": now_iso(),
    })
}

fn settings_payload(state: &AppState, inner: &Inner) -> Value {
    let host = std::env::var("HOST").unwrap_or_else(|_| inner.cfg.settings.host.clone());
    let port: u16 = std::env::var("PORT")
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

fn origin_for(inner: &Inner, headers: &HeaderMap) -> String {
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

fn default_bridge_model(cfg: &Config, requested: Option<&str>) -> String {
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

struct RecordCtx {
    format: ClientFormat,
    provider_id: String,
    model: String,
    display_model: String,
    started: Instant,
    prompt_estimate: i64,
    stream: bool,
}

impl RecordCtx {
    fn record(&self, state: &AppState, status: u16, usage: Option<&Usage>, text: &str, error: Option<&str>) {
        let prompt = usage.map(|u| u.prompt_tokens).filter(|v| *v > 0).unwrap_or(self.prompt_estimate);
        let completion = usage
            .map(|u| u.completion_tokens)
            .filter(|v| *v > 0)
            .unwrap_or_else(|| estimate_tokens(text));
        let total = usage
            .map(|u| u.total_tokens)
            .filter(|v| *v > 0)
            .unwrap_or(prompt + completion);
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
        if let Some(e) = error {
            entry["error"] = json!(e);
        }
        state.with_inner(|inner| inner.usage.record(entry));
    }
}

async fn handle_completion(
    state: Arc<AppState>,
    format: ClientFormat,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let started = Instant::now();
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return json_response(e.status, build_client_error(format, e.status, &e.message)),
    };
    let canonical = parse_client_request(format, &body);
    let prompt_estimate = estimate_tokens(&format!(
        "{}{}",
        serde_json::to_string(&body.get("messages").cloned().unwrap_or(json!([])))
            .unwrap_or_default(),
        canonical.system
    ));
    let (provider, model, display_model) = {
        let result = state.with_inner(|inner| {
            if !check_auth(&inner.cfg, &headers) {
                return Err(HttpError::new(
                    401,
                    "Invalid or missing gateway API key. Send it as Authorization: Bearer <key> or x-api-key.",
                ));
            }
            resolve_route(&inner.cfg, &canonical.model)
        });
        match result {
            Ok(r) => r,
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
                        "stream": canonical.stream,
                    }))
                });
                return json_response(e.status, build_client_error(format, e.status, &e.message));
            }
        }
    };
    let ctx = RecordCtx {
        format,
        provider_id: provider.id.clone(),
        model: model.clone(),
        display_model: display_model.clone(),
        started,
        prompt_estimate,
        stream: canonical.stream,
    };

    if !canonical.stream {
        return match call_upstream(&state.client, &provider, &canonical, &model).await {
            Ok(data) => {
                let mut parsed = parse_upstream_response(&provider.adapter, &data, &model);
                if parsed.usage.is_none() {
                    let completion =
                        estimate_tokens(&format!("{}{:?}", parsed.text, parsed.tool_calls.len()));
                    parsed.usage = Some(Usage {
                        prompt_tokens: prompt_estimate,
                        completion_tokens: completion,
                        total_tokens: prompt_estimate + completion,
                    });
                }
                ctx.record(&state, 200, parsed.usage.as_ref(), &parsed.text, None);
                json_response(200, build_client_response(format, &parsed, &display_model))
            }
            Err(e) => {
                ctx.record(&state, e.status, None, "", Some(&e.message));
                json_response(e.status, build_client_error(format, e.status, &e.message))
            }
        };
    }

    // Streaming: peek the first delta so upstream errors still return JSON.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(stream_upstream(
        state.client.clone(),
        provider.clone(),
        canonical.clone(),
        model.clone(),
        tx,
    ));
    let first = rx.recv().await;
    let first_delta = match first {
        Some(Err(e)) => {
            ctx.record(&state, e.status, None, "", Some(&e.message));
            return json_response(e.status, build_client_error(format, e.status, &e.message));
        }
        Some(Ok(d)) => Some(d),
        None => None,
    };

    let (frame_tx, frame_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let state2 = state.clone();
    tokio::spawn(async move {
        let mut writer = ClientStreamWriter::new(format, &display_model);
        for frame in writer.start() {
            if frame_tx.send(frame).is_err() {
                return;
            }
        }
        let mut finish_reason: Option<String> = None;
        let mut usage: Option<Usage> = None;
        let mut stream_error: Option<String> = None;
        let mut pending = first_delta;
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
            for frame in writer.finish(finish_reason.as_deref(), usage.as_ref()) {
                let _ = frame_tx.send(frame);
            }
            ctx.record(&state2, 200, usage.as_ref(), &writer.text.clone(), None);
        }
    });

    let stream = futures_util::stream::unfold(frame_rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|frame| (Ok::<Bytes, std::io::Error>(Bytes::from(frame)), rx))
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache, no-transform")
        .header(header::CONNECTION, "keep-alive")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .expect("stream response")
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

async fn api_usage(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| json_response(200, inner.usage.summary()))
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
        let logs: Vec<Value> = inner.usage.logs.iter().rev().take(limit).cloned().collect();
        json_response(200, json!({"logs": logs}))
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
    let mut result = discover_models(&state.client, &provider, Duration::from_secs(15)).await;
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
    let mut result = discover_models(&state.client, &probe, Duration::from_secs(15)).await;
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

// ---------- static dashboard ----------

fn dashboard_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = std::env::var("URMATE_DASHBOARD_DIR") {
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
                "authorization,content-type,x-api-key,anthropic-version",
            )
            .body(Body::empty())
            .expect("options");
    }
    if path.starts_with("/api/") || path.starts_with("/v1/") {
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

pub fn build_app(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/health", get(healthz))
        .route("/v1/models", get(v1_models))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/responses", post(responses_api))
        .route("/v1/messages", post(messages_api))
        .route("/api/overview", get(api_overview))
        .route("/api/status", get(api_status))
        .route("/api/usage", get(api_usage))
        .route("/api/logs", get(api_logs))
        .route("/api/models", get(api_models))
        .route("/api/presets", get(api_presets))
        .route("/api/bridges", get(api_bridges).post(api_bridges_post))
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
        .route("/api/keys/:id", delete(delete_key_path))
        .route(
            "/api/settings",
            get(get_settings).put(update_settings).patch(update_settings).post(update_settings),
        )
        .fallback(any(fallback))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(state)
}

/// Bind and serve until Ctrl-C / SIGTERM.
pub async fn serve(host: &str, port: u16, state: Arc<AppState>) -> Result<(), String> {
    let addr = format!("{host}:{port}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AddrInUse {
                format!("Port {port} already in use — is the gateway already running? Try \"ulg status\" or a different --port.")
            } else {
                format!("Cannot bind {addr}: {e}")
            }
        })?;
    let display_host = if host == "0.0.0.0" || host == "::" { "127.0.0.1" } else { host };
    println!("Urmate Local Gateway v{VERSION} — by Gaurav Kumar Yadav (urmate.tech)");
    println!("Dashboard : http://{display_host}:{port}/");
    println!("API       : http://{display_host}:{port}/v1  (chat/completions, responses, messages, models)");
    println!("Config    : {}", config_path_in(&state.home).display());
    axum::serve(listener, build_app(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            println!("\nShutting down…");
        })
        .await
        .map_err(|e| e.to_string())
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
    }
}
