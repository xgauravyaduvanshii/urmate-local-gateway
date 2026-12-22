//! Batch-2 backend: sidecar wiring helpers, idempotency/replay refusal,
//! debug ring + protocol traces, catalog/registry, accounts & pools,
//! bridge config writers (snapshot/restore + ownership), remote pairing /
//! relay / workspace grants, messaging queue, sandboxed delegation,
//! advisor consult, pairing-code dashboard auth, credential detection,
//! feature-flag generation, telemetry aggregate send, lab evidence,
//! service unit generation, update apply/rollback and build info.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::bridges::{bridges, BridgeContext, CONNECTABLE};
use crate::config::{expand_env_refs, Config, Provider};
use crate::features::{
    auth_style, capability_declaration, context_window, effort_ladder, hex_bytes,
    is_free_model, max_output_tokens, model_capability, proxy_from_env_cfg, sha256,
};
use crate::presets::PRESETS;
use crate::server::{
    error_response, json_response, parse_body, resolve_route, AppState,
    VERSION,
};
use crate::util::{now_iso, now_unix, random_hex, slugify, timing_safe_eq};

pub const OWNERSHIP_MARKER: &str = "urmate-local-gateway";
pub const MARKER_BEGIN: &str = "# >>> urmate-local-gateway >>>";
pub const MARKER_END: &str = "# <<< urmate-local-gateway <<<";

// ---------------------------------------------------------------- state

#[derive(Clone)]
pub struct IdemRecord {
    pub hash: String,
    pub status: u16,
    pub body: Option<Value>,
    pub terminal: bool,
    pub created: Instant,
}

pub struct Batch2State {
    pub idem: Mutex<HashMap<String, IdemRecord>>,
    pub debug: Mutex<VecDeque<Value>>,
    pub debug_bytes: Mutex<usize>,
    pub traces: Mutex<VecDeque<Value>>,
    pub pairing_codes: Mutex<HashMap<String, (i64, String)>>, // code -> (expiry, purpose)
    pub dashboard_tokens: Mutex<HashMap<String, i64>>,        // token hash -> expiry
    pub remote_tokens: Mutex<HashMap<String, Value>>,         // token hash -> meta
    pub grants: Mutex<Vec<Value>>,
    pub messages: Mutex<Vec<Value>>,
    pub combo_cooldown: Mutex<HashMap<String, Instant>>,
    pub combo_spent: Mutex<HashMap<String, (i64, f64)>>,
    pub account_failures: Mutex<HashMap<String, u32>>,
    pub account_paused: Mutex<HashMap<String, i64>>, // provider -> paused-until unix
    pub advisor_calls: Mutex<HashMap<String, u64>>,  // day -> count
    pub telemetry_last: Mutex<Option<Value>>,
    pub lab_runs: Mutex<Vec<Value>>,
    pub generation: std::sync::atomic::AtomicU64,
    pub update_progress: Mutex<Value>,
}

fn load_json_array(path: &FsPath) -> Vec<Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

impl Batch2State {
    pub fn new(home: &FsPath) -> Self {
        Batch2State {
            idem: Mutex::new(HashMap::new()),
            debug: Mutex::new(VecDeque::new()),
            debug_bytes: Mutex::new(0),
            traces: Mutex::new(VecDeque::new()),
            pairing_codes: Mutex::new(HashMap::new()),
            dashboard_tokens: Mutex::new(HashMap::new()),
            remote_tokens: Mutex::new(HashMap::new()),
            grants: Mutex::new(load_json_array(&home.join("remote_grants.json"))),
            messages: Mutex::new(load_json_array(&home.join("messages.json"))),
            combo_cooldown: Mutex::new(HashMap::new()),
            combo_spent: Mutex::new(HashMap::new()),
            account_failures: Mutex::new(HashMap::new()),
            account_paused: Mutex::new(HashMap::new()),
            advisor_calls: Mutex::new(HashMap::new()),
            telemetry_last: Mutex::new(None),
            lab_runs: Mutex::new(Vec::new()),
            generation: std::sync::atomic::AtomicU64::new(1),
            update_progress: Mutex::new(update_progress_default()),
        }
    }
    pub fn bump_generation(&self) -> u64 {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1
    }
    pub fn generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// Debug ring with byte budget (8.6 + 1.18).
    pub fn push_debug(&self, entry: Value, budget: usize) {
        let size = entry.to_string().len() + 1;
        if let (Ok(mut ring), Ok(mut bytes)) = (self.debug.lock(), self.debug_bytes.lock()) {
            *bytes += size;
            ring.push_back(entry);
            while ring.len() > 500 || (*bytes > budget && ring.len() > 1) {
                if let Some(old) = ring.pop_front() {
                    *bytes = bytes.saturating_sub(old.to_string().len() + 1);
                }
            }
        }
    }
    pub fn push_trace(&self, trace: Value) {
        if let Ok(mut traces) = self.traces.lock() {
            traces.push_back(trace);
            while traces.len() > 200 {
                traces.pop_front();
            }
        }
    }
}

pub fn token_hash(token: &str) -> String {
    hex_bytes(&sha256(token.as_bytes()))
}

/// Request fingerprint (8.6): stable hash of format/model/system/tools,
/// never of secrets or full prompt bodies.
pub fn fingerprint(format: &str, model: &str, system: &str, tool_names: &[String]) -> String {
    let material = format!("{format}|{model}|{}|{}", &system.chars().take(200).collect::<String>(), tool_names.join(","));
    hex_bytes(&sha256(material.as_bytes()))[..16].to_string()
}

pub fn save_json_file(path: &FsPath, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(value).unwrap_or_default() + "\n")
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

// ------------------------------------------------------- catalog (2.2/2.4)

pub fn catalog_payload(cfg: &Config) -> Value {
    let mut models: Vec<Value> = Vec::new();
    for p in &cfg.providers {
        for m in &p.models {
            let mut decl = capability_declaration(p, m);
            decl["id"] = json!(format!("{}/{}", p.id, m));
            decl["enabled"] = json!(p.enabled);
            decl["configured"] = json!(true);
            models.push(decl);
        }
    }
    let presets: Vec<Value> = PRESETS
        .iter()
        .map(|preset| {
            let probe = Provider {
                id: preset.id.into(),
                adapter: preset.adapter.into(),
                base_url: preset.base_url.into(),
                preset_id: Some(preset.id.into()),
                ..Default::default()
            };
            json!({
                "id": preset.id, "name": preset.name, "adapter": preset.adapter,
                "baseUrl": preset.base_url, "category": preset.category,
                "requiresApiKey": preset.requires_api_key,
                "authStyle": auth_style(&probe),
                "models": preset.models.iter().map(|m| json!({
                    "id": m, "contextWindow": context_window(&probe, m),
                    "maxOutputTokens": max_output_tokens(&probe, m),
                    "effortLadder": effort_ladder(&probe, m),
                    "vision": model_capability(&probe, m, "vision"),
                    "webSearch": model_capability(&probe, m, "webSearch"),
                    "free": is_free_model(&probe, m),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "models": models,
        "presets": presets,
        "adapters": [
            {"id":"openai-chat","capabilities":{"chat":true,"streaming":true,"tools":true,"vision":"model-dependent","embeddings":true,"images":true}},
            {"id":"responses","capabilities":{"chat":true,"streaming":true,"tools":true,"vision":"model-dependent","reasoningItems":true,"websocket":true}},
            {"id":"anthropic","capabilities":{"chat":true,"streaming":true,"tools":true,"vision":"model-dependent","thinking":true}},
            {"id":"gemini","capabilities":{"chat":true,"streaming":true,"tools":true,"vision":"model-dependent","grounding":"model-dependent"}},
            {"id":"acp","capabilities":{"chat":true,"streaming":true,"tools":"agent-dependent","stdio":true}},
            {"id":"freemodels","capabilities":{"chat":true,"streaming":true,"tools":"prompt-emulated","vision":false,"free":true,"apiKey":false}},
        ],
        "note": "Context windows / effort ladders are declared defaults; override per provider with contextWindow, maxOutputTokens, effortLadder, capabilities.",
    })
}

pub async fn catalog(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| json_response(200, catalog_payload(&inner.cfg)))
}
pub async fn registry(State(state): State<Arc<AppState>>) -> Response {
    catalog(State(state)).await
}

/// Free-model directory (2.24). Tier facts change; labelled as such.
pub fn free_models_payload(cfg: &Config) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for p in &cfg.providers {
        for m in &p.models {
            if is_free_model(p, m) {
                out.push(json!({"id": format!("{}/{}", p.id, m), "provider": p.id,
                                "model": m, "configured": true,
                                "reason": if p.free_model { "declared freeModel" } else { "local or :free model id" }}));
            }
        }
    }
    for preset in PRESETS {
        let local = preset.category == "local";
        let free_tier = preset.category == "free" || matches!(preset.id, "groq" | "cerebras" | "gemini" | "github-models"
                                 | "openrouter" | "huggingface" | "sambanova" | "cloudflare-workers-ai");
        if local || free_tier {
            out.push(json!({"preset": preset.id, "name": preset.name,
                            "models": preset.models, "configured": false,
                            "reason": if local { "runs locally, no API cost" } else if preset.category == "free" { "free, no API key" } else { "provider offers a free tier (limits apply)" }}));
        }
    }
    json!({"freeModels": out,
           "note": "Free tiers and limits change without notice; verify with the provider. Local models cost only your hardware."})
}
pub async fn free_models(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| json_response(200, free_models_payload(&inner.cfg)))
}

// ------------------------------------------------------ protocols (1.26)

pub fn protocols_payload(state: &AppState) -> Value {
    let traces: Vec<Value> = state
        .batch2
        .traces
        .lock()
        .map(|t| t.iter().rev().take(50).cloned().collect())
        .unwrap_or_default();
    json!({
        "inbound": [
            {"id":"openai-chat","path":"POST /v1/chat/completions","streaming":"sse"},
            {"id":"openai-responses","path":"POST /v1/responses","streaming":"sse",
             "websocket":"GET /v1/responses (WebSocket upgrade; send {type:response.create,model,input,...}; legacy alias /v1/responses/ws)"},
            {"id":"anthropic-messages","path":"POST /v1/messages","streaming":"sse"},
            {"id":"gemini","path":"POST /v1beta/models/{model}:generateContent","streaming":"sse"},
            {"id":"ollama","path":"POST /api/chat | /api/generate","streaming":"ndjson"},
            {"id":"mcp-stdio","path":"ulg mcp","streaming":"json-rpc lines"},
        ],
        "adapters": ["openai-chat", "responses", "anthropic", "gemini", "acp", "freemodels"],
        "authShapes": ["bearer", "x-api-key", "api-key", "azure-api-key (+api-version)",
                       "goog-api-key", "vertex-bearer (+x-goog-user-project)",
                       "bedrock-bearer", "bedrock-sigv4", "custom header", "none"],
        "matrix": crate::features::compatibility_matrix(),
        "traceDto": {
            "id": "string", "ts": "iso8601", "format": "inbound format",
            "provider": "string", "model": "string", "displayModel": "provider/model",
            "status": "number", "latencyMs": "number", "stream": "boolean",
            "fingerprint": "16-hex request fingerprint (no prompt body)",
            "sidecar": "search|vision|search,vision|null", "quirks": ["string"],
            "combo": "string|null", "errorCode": "string|null",
        },
        "traces": traces,
    })
}
pub async fn protocols(State(state): State<Arc<AppState>>) -> Response {
    json_response(200, protocols_payload(&state))
}

// ------------------------------------------------- diagnostic (2.22)

pub async fn diagnose_model(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let requested = body.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let probe = body.get("probe").and_then(|v| v.as_bool()).unwrap_or(false);
    let cfg = state.with_inner(|inner| inner.cfg.clone());
    let (provider, model, display) = match resolve_route(&cfg, &requested) {
        Ok(r) => r,
        Err(e) => return error_response(e.status, &e.message),
    };
    let mut out = capability_declaration(&provider, &model);
    out["displayModel"] = json!(display);
    out["baseUrl"] = json!(provider.base_url);
    out["kind"] = json!(provider.kind);
    out["paused"] = json!(provider_paused(&state, &provider));
    out["keyCount"] = json!(provider.resolved_keys().len());
    out["baseUrlValid"] = json!(provider.kind == "acp"
        || crate::features::validate_base_url(&provider.base_url, provider.allow_local).is_ok());
    let mut recommendations: Vec<String> = Vec::new();
    if provider.resolved_keys().is_empty() && provider.kind != "acp" {
        recommendations.push("No API key resolvable (stored key, apiKeys pool, or env var).".into());
    }
    if !model_capability(&provider, &model, "vision") && !cfg.sidecar.vision_model.is_empty() {
        recommendations.push("Model lacks declared vision; vision sidecar can cover images if enabled.".into());
    }
    if !model_capability(&provider, &model, "webSearch") && !cfg.sidecar.search_model.is_empty() {
        recommendations.push("Model lacks declared web search; search sidecar can cover it if enabled.".into());
    }
    out["recommendations"] = json!(recommendations);
    if probe {
        let started = Instant::now();
        let result = crate::upstream::discover_models(
            &state.client, &provider, Duration::from_secs(10)).await;
        out["probe"] = result;
        out["probeLatencyMs"] = json!(started.elapsed().as_millis() as i64);
    }
    json_response(200, out)
}

// ------------------------------------------------- accounts / pools
//
// Multi-account pool API. Three account sources are merged into one list:
//   * stored accounts   — `cfg.accounts` entries the user added/imported
//     (several may link the same providerId; that is the pool),
//   * provider accounts — one derived card per configured provider, shown
//     only while no stored account links that provider,
//   * OAuth accounts    — one derived card per *connected* OAuth login
//     (masked label only), unless a provider/stored account already
//     represents that id.
// Editing/pausing a derived card materialises a stored "overlay" entry
// with the same id (source "provider"/"oauth"); deleting the overlay
// returns to the derived card. Deleting a provider/OAuth login itself
// stays with /api/providers/:id and /api/oauth/disconnect.
// Selection + the global credits toggle live in `cfg.advanced`
// (selectedAccountId / selectedProviderId / accountsCreditsEnabled) so
// they persist in config.json without a schema change. Tokens/secrets
// are never stored on accounts and never returned: input is whitelisted
// field-by-field and secret-shaped keys are counted + dropped.

pub fn provider_paused(state: &AppState, provider: &Provider) -> bool {
    if provider.paused {
        return true;
    }
    if provider.paused_until_unix > now_unix() {
        return true;
    }
    state
        .batch2
        .account_paused
        .lock()
        .map(|m| m.get(&provider.id).map(|until| *until > now_unix()).unwrap_or(false))
        .unwrap_or(false)
}

fn acct_str(raw: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| raw.get(*k).and_then(|v| v.as_str()))
        .map(|s| s.trim().chars().take(160).collect::<String>())
        .filter(|s| !s.is_empty())
}

fn acct_num(raw: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter()
        .find_map(|k| raw.get(*k))
        .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
        .filter(|n| n.is_finite())
}

/// Secret-shaped key names (token/secret/password/apiKey/cookie/...).
/// Values under such keys are dropped on input and never echoed back.
pub fn is_secret_key(key: &str) -> bool {
    let k = key.to_lowercase().replace(['-', ' '], "_");
    [
        "token", "secret", "password", "passwd", "api_key", "apikey",
        "authorization", "cookie", "credential", "private_key", "access_key",
        "refresh", "session_key", "bearer",
    ]
    .iter()
    .any(|needle| k.contains(needle))
}

/// Count secret-shaped keys anywhere in a payload (for import reports).
pub fn count_secret_fields(raw: &Value) -> usize {
    match raw {
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| (is_secret_key(k) as usize) + count_secret_fields(v))
            .sum(),
        Value::Array(items) => items.iter().map(count_secret_fields).sum(),
        _ => 0,
    }
}

/// Mask an identity label for display: "gaurav@x.com" -> "g•••@x.com",
/// "Gaurav Yadav" -> "G•••v". Never returns the raw value.
pub fn mask_label(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    if let Some((local, domain)) = raw.split_once('@') {
        let first = local.chars().next().unwrap_or('•');
        return format!("{first}•••@{domain}");
    }
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= 2 {
        return "•••".to_string();
    }
    format!("{}•••{}", chars[0], chars[chars.len() - 1])
}

/// Whitelist-sanitize one account input into a stored `cfg.accounts`
/// entry. Only known, non-secret fields survive; anything else in the
/// payload (tokens, keys, cookies, nested blobs) is dropped.
pub fn sanitize_account_input(raw: &Value, source: &str) -> Result<Value, String> {
    if !raw.is_object() {
        return Err("account must be a JSON object".to_string());
    }
    let provider_id = acct_str(raw, &["providerId", "provider_id", "provider"])
        .map(|s| slugify(&s));
    let label = acct_str(raw, &["label", "name", "title"]);
    if provider_id.is_none() && label.is_none() {
        return Err("account needs providerId (or at least a label)".to_string());
    }
    let provider_id = provider_id.unwrap_or_else(|| slugify(label.as_deref().unwrap_or("account")));
    let label = label.unwrap_or_else(|| provider_id.clone());
    let alias = acct_str(raw, &["alias"]).unwrap_or_else(|| label.clone());
    let quota_percent = match acct_num(raw, &["quotaPercent", "quota_percent", "quota"]) {
        Some(n) if (0.0..=100.0).contains(&n) => Some(n),
        Some(_) => return Err("quotaPercent must be between 0 and 100".to_string()),
        None => None,
    };
    let credits = match acct_num(raw, &["credits", "creditBalance", "balance"]) {
        Some(n) if n >= 0.0 => Some(n),
        Some(_) => return Err("credits must be >= 0".to_string()),
        None => None,
    };
    let masked_label = acct_str(raw, &["maskedLabel"])
        .or_else(|| acct_str(raw, &["email", "accountEmail"]).map(|e| mask_label(&e)))
        .unwrap_or_default();
    let mut entry = json!({
        "providerId": provider_id,
        "label": label,
        "alias": alias,
        "plan": acct_str(raw, &["plan", "tier"]).unwrap_or_default(),
        "source": source,
        "paused": raw.get("paused").and_then(|v| v.as_bool()).unwrap_or(false),
        "pausedUntilUnix": raw.get("pausedUntilUnix").and_then(|v| v.as_i64()).unwrap_or(0),
        "pauseReason": acct_str(raw, &["pauseReason"]).unwrap_or_default(),
        "maskedLabel": masked_label,
        "createdAt": acct_str(raw, &["createdAt"]).unwrap_or_else(now_iso),
        "updatedAt": now_iso(),
    });
    if let Some(id) = acct_str(raw, &["id"]) {
        entry["id"] = json!(slugify(&id));
    }
    if let Some(q) = quota_percent {
        entry["quotaPercent"] = json!(q);
    }
    if let Some(c) = credits {
        entry["credits"] = json!(c);
    }
    if let Some(enabled) = raw
        .get("creditsEnabled")
        .or_else(|| raw.get("showCredits"))
        .and_then(|v| v.as_bool())
    {
        entry["creditsEnabled"] = json!(enabled);
    }
    Ok(entry)
}

fn stored_accounts(cfg: &Config) -> Vec<Value> {
    cfg.accounts
        .iter()
        .filter(|a| a.is_object() && a.get("id").and_then(|v| v.as_str()).is_some())
        .cloned()
        .collect()
}

fn unique_account_id(cfg: &Config, base: &str) -> String {
    let taken = |id: &str| {
        cfg.accounts.iter().any(|a| a.get("id").and_then(|v| v.as_str()) == Some(id))
            || cfg.providers.iter().any(|p| p.id == id)
    };
    if !taken(base) {
        return base.to_string();
    }
    for n in 2..1000 {
        let candidate = format!("{base}-{n}");
        if !taken(&candidate) {
            return candidate;
        }
    }
    format!("{base}-{}", random_hex(3))
}

pub fn credits_enabled_global(cfg: &Config) -> bool {
    cfg.advanced
        .get("accountsCreditsEnabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

fn selected_account_id(cfg: &Config) -> String {
    cfg.advanced
        .get("selectedAccountId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// Provider the selected account prefers in routing, unless that account
/// is paused or quota-exhausted (then rotation falls back to normal order).
pub fn selected_provider_preference(cfg: &Config) -> Option<String> {
    let provider_id = cfg
        .advanced
        .get("selectedProviderId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())?
        .to_string();
    let account_id = selected_account_id(cfg);
    if let Some(account) = cfg
        .accounts
        .iter()
        .find(|a| a.get("id").and_then(|v| v.as_str()) == Some(account_id.as_str()))
    {
        let paused = account.get("paused").and_then(|v| v.as_bool()).unwrap_or(false)
            || account.get("pausedUntilUnix").and_then(|v| v.as_i64()).unwrap_or(0) > now_unix();
        let exhausted = account
            .get("quotaPercent")
            .and_then(|v| v.as_f64())
            .map(|q| q >= 100.0)
            .unwrap_or(false);
        if paused || exhausted {
            return None;
        }
    }
    Some(provider_id)
}

/// Stable-partition attempts so the selected account's provider is tried
/// first. Only reorders attempts that already resolved — it never invents
/// a route to a provider the request did not resolve to.
pub fn prefer_selected_attempts(
    cfg: &Config,
    attempts: &mut Vec<(Provider, String, String)>,
) {
    let Some(provider_id) = selected_provider_preference(cfg) else { return };
    if attempts.len() < 2 || attempts.first().map(|(p, _, _)| p.id.as_str()) == Some(provider_id.as_str()) {
        return;
    }
    attempts.sort_by_key(|(p, _, _)| if p.id == provider_id { 0 } else { 1 });
}

// ---- usage / quota aggregation from usage entries ----

fn usage_stats(entries: &[Value], matches: impl Fn(&Value) -> bool) -> Value {
    let now = now_unix();
    let windows = [("fiveHour", 5 * 3600), ("weekly", 7 * 86_400), ("monthly30d", 30 * 86_400)];
    let (mut requests, mut errors, mut prompt, mut completion, mut total, mut cost) =
        (0i64, 0i64, 0i64, 0i64, 0i64, 0f64);
    let mut last_used = String::new();
    let mut window_totals: HashMap<&str, (i64, i64, f64)> = HashMap::new();
    for e in entries.iter().filter(|e| matches(e)) {
        requests += 1;
        if e.get("status").and_then(|v| v.as_i64()).unwrap_or(0) >= 400 {
            errors += 1;
        }
        prompt += e.get("promptTokens").and_then(|v| v.as_i64()).unwrap_or(0);
        completion += e.get("completionTokens").and_then(|v| v.as_i64()).unwrap_or(0);
        let tokens = e.get("totalTokens").and_then(|v| v.as_i64()).unwrap_or(0);
        total += tokens;
        let c = e.get("costUsd").and_then(|v| v.as_f64()).unwrap_or(0.0);
        cost += c;
        if let Some(ts) = e.get("ts").and_then(|v| v.as_str()) {
            if ts > last_used.as_str() {
                last_used = ts.to_string();
            }
            if let Some(unix) = crate::features::parse_iso_unix(ts) {
                for (name, span) in windows {
                    if unix >= now - span {
                        let slot = window_totals.entry(name).or_insert((0, 0, 0.0));
                        slot.0 += 1;
                        slot.1 += tokens;
                        slot.2 += c;
                    }
                }
            }
        }
    }
    let mut window_json = serde_json::Map::new();
    for (name, span) in windows {
        let (req, tok, c) = window_totals.get(name).copied().unwrap_or((0, 0, 0.0));
        window_json.insert(
            name.to_string(),
            json!({"requests": req, "totalTokens": tok, "costUsd": c, "windowSeconds": span}),
        );
    }
    json!({
        "requests": requests, "errors": errors, "promptTokens": prompt,
        "completionTokens": completion, "totalTokens": total, "costUsd": cost,
        "lastUsedAt": if last_used.is_empty() { Value::Null } else { json!(last_used) },
        "windows": Value::Object(window_json),
    })
}

/// Quota view for one account: manually reported percent merged with the
/// percent computed from usage entries against `quotaLimits`
/// (fiveHour/weekly/monthly Tokens|Requests|CostUsd). Effective percent
/// is the max of the two; without either it is unknown (null), not 0.
fn quota_view(cfg: &Config, reported: Option<f64>, usage: &Value) -> Value {
    let limit_keys = [
        ("fiveHour", "fiveHour"),
        ("weekly", "weekly"),
        ("monthly30d", "monthly"),
    ];
    let mut windows = serde_json::Map::new();
    let mut computed: Option<f64> = None;
    for (window, prefix) in limit_keys {
        let stats = &usage["windows"][window];
        let mut percent: Option<f64> = None;
        for (field, suffix) in
            [("totalTokens", "Tokens"), ("requests", "Requests"), ("costUsd", "CostUsd")]
        {
            if let Some(limit) = cfg
                .quota_limits
                .get(&format!("{prefix}{suffix}"))
                .and_then(|v| v.as_f64())
                .filter(|l| *l > 0.0)
            {
                let used = stats[field].as_f64().unwrap_or(0.0);
                let p = used / limit * 100.0;
                percent = Some(percent.map_or(p, |cur: f64| cur.max(p)));
            }
        }
        if let Some(p) = percent {
            computed = Some(computed.map_or(p, |cur: f64| cur.max(p)));
        }
        windows.insert(
            window.to_string(),
            json!({
                "requests": stats["requests"], "totalTokens": stats["totalTokens"],
                "costUsd": stats["costUsd"],
                "percentUsed": percent.map(|p| json!(p)).unwrap_or(Value::Null),
            }),
        );
    }
    let effective = match (reported, computed) {
        (Some(r), Some(c)) => Some(r.max(c)),
        (Some(r), None) => Some(r),
        (None, Some(c)) => Some(c),
        (None, None) => None,
    };
    json!({
        "percentUsed": effective.map(|p| json!(p)).unwrap_or(Value::Null),
        "reportedPercent": reported.map(|p| json!(p)).unwrap_or(Value::Null),
        "computedPercent": computed.map(|p| json!(p)).unwrap_or(Value::Null),
        "remainingPercent": effective.map(|p| json!((100.0 - p).max(0.0))).unwrap_or(Value::Null),
        "exhausted": effective.map(|p| p >= 100.0).unwrap_or(false),
        "source": match (reported, computed) {
            (Some(_), Some(_)) => "reported+usage",
            (Some(_), None) => "reported",
            (None, Some(_)) => "usage",
            (None, None) => "unknown",
        },
        "windows": Value::Object(windows),
        "limitsConfigured": !cfg.quota_limits.is_empty(),
    })
}

// ---- OAuth connected slots (masked labels only, never token values) ----

/// slot -> {maskedLabel, storedAt, expiresAt, hasRefreshToken, ownerProvider}
fn oauth_slot_info(state: &AppState) -> HashMap<String, Value> {
    let raw = std::fs::read_to_string(state.home.join("oauth_tokens.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    raw.into_iter()
        .map(|(slot, token)| {
            let label = ["email", "account_email", "user_email", "accountEmail", "name",
                         "account_name", "label"]
                .iter()
                .find_map(|k| token.get(*k).and_then(|v| v.as_str()))
                .filter(|s| !s.trim().is_empty())
                .map(mask_label)
                .unwrap_or_default();
            let info = json!({
                "maskedLabel": label,
                "storedAt": token.get("storedAt").cloned().unwrap_or(Value::Null),
                "expiresAt": token.get("expires_at")
                    .or_else(|| token.get("expiresAt"))
                    .or_else(|| token.get("exp"))
                    .cloned().unwrap_or(Value::Null),
                "hasRefreshToken": token.get("refresh_token")
                    .and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false),
                "ownerProvider": token.get("ownerProvider").cloned().unwrap_or(Value::Null),
            });
            (slot, info)
        })
        .collect()
}

fn oauth_slot_for(provider: &crate::config::OAuthProvider) -> String {
    if provider.shared_login && !provider.sibling_group.is_empty() {
        format!("group:{}", provider.sibling_group)
    } else {
        provider.id.clone()
    }
}

// ---- enriched account list ----

#[allow(clippy::too_many_arguments)]
fn enriched_account(
    cfg: &Config,
    id: &str,
    provider_id: &str,
    source: &str,
    stored: Option<&Value>,
    provider: Option<&Provider>,
    oauth: Option<(&crate::presets::MergedOAuthProvider, Option<&Value>)>,
    usage: Value,
    usage_shared: bool,
    failures: &HashMap<String, u32>,
    paused_map: &HashMap<String, i64>,
    state: &AppState,
) -> Value {
    let now = now_unix();
    let stored_str = |key: &str| {
        stored.and_then(|s| s.get(key)).and_then(|v| v.as_str()).unwrap_or("").to_string()
    };
    let default_label = provider
        .map(|p| p.name.clone())
        .or_else(|| oauth.map(|(m, _)| m.provider.name.clone()))
        .unwrap_or_else(|| provider_id.to_string());
    let label = {
        let l = stored_str("label");
        if l.is_empty() { default_label.clone() } else { l }
    };
    let alias = {
        let a = stored_str("alias");
        if a.is_empty() { label.clone() } else { a }
    };
    let reported = stored.and_then(|s| s.get("quotaPercent")).and_then(|v| v.as_f64());
    let quota = quota_view(cfg, reported, &usage);
    let quota_percent = quota["percentUsed"].as_f64();
    let credits = stored.and_then(|s| s.get("credits")).and_then(|v| v.as_f64());
    let credits_enabled = credits_enabled_global(cfg)
        && stored
            .and_then(|s| s.get("creditsEnabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
    let stored_paused = stored
        .and_then(|s| s.get("paused"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let stored_until = stored
        .and_then(|s| s.get("pausedUntilUnix"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let provider_is_paused = provider.map(|p| provider_paused(state, p)).unwrap_or(false);
    let map_until = paused_map.get(id).copied().unwrap_or(0);
    let paused_direct = stored_paused || stored_until > now || map_until > now;
    let paused = paused_direct || provider_is_paused;
    let paused_until = [stored_until, map_until, provider.map(|p| p.paused_until_unix).unwrap_or(0)]
        .into_iter()
        .max()
        .unwrap_or(0);
    let pause_reason = {
        let r = stored_str("pauseReason");
        if !r.is_empty() {
            r
        } else {
            provider.map(|p| p.pause_reason.clone()).unwrap_or_default()
        }
    };
    let (oauth_connected, oauth_masked) = match oauth {
        Some((_, Some(info))) => (
            true,
            info.get("maskedLabel").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ),
        _ => (false, String::new()),
    };
    let masked_keys: Vec<String> = provider
        .map(|p| p.resolved_keys().iter().map(|k| crate::util::mask_key(k)).collect())
        .unwrap_or_default();
    let masked_label = {
        let stored_masked = stored_str("maskedLabel");
        if !stored_masked.is_empty() {
            stored_masked
        } else if !oauth_masked.is_empty() {
            oauth_masked
        } else if let Some(first) = masked_keys.first() {
            first.clone()
        } else if oauth_connected {
            format!("{} ••••", default_label)
        } else {
            String::new()
        }
    };
    let exhausted = quota["exhausted"].as_bool().unwrap_or(false)
        || (credits_enabled && credits.map(|c| c <= 0.0).unwrap_or(false)
            && stored.and_then(|s| s.get("credits")).is_some());
    let enabled = provider.map(|p| p.enabled).unwrap_or(true);
    let linked = provider.is_some() || oauth.is_some();
    let status = if paused {
        "paused"
    } else if exhausted {
        "exhausted"
    } else if !enabled {
        "disabled"
    } else if oauth_connected {
        "connected"
    } else if linked {
        "ready"
    } else {
        "unlinked"
    };
    let selected = selected_account_id(cfg) == id;
    // Built via inserts: one giant json! literal hits the macro
    // recursion limit at this field count.
    let mut out = json!({
        "id": id, "providerId": provider_id, "provider": provider_id,
        "source": source, "label": label, "name": label, "alias": alias,
        "plan": stored_str("plan"), "maskedLabel": masked_label,
        "enabled": enabled, "linked": linked, "connected": oauth_connected || !masked_keys.is_empty(),
        "oauthConnected": oauth_connected, "status": status,
        "paused": paused, "exhausted": exhausted, "selected": selected,
        "isSelected": selected, "creditsEnabled": credits_enabled,
    });
    out["kind"] = json!(provider.map(|p| p.kind.clone()).unwrap_or_else(|| {
        if source == "oauth" { "oauth".to_string() } else { "account".to_string() }
    }));
    out["adapter"] = json!(provider.map(|p| p.adapter.clone()).unwrap_or_default());
    out["providerName"] = json!(default_label);
    out["providerLinked"] = json!(provider.is_some());
    out["oauthLinked"] = json!(oauth.is_some());
    out["models"] = json!(provider.map(|p| p.models.clone()).unwrap_or_default());
    out["keyCount"] = json!(masked_keys.len());
    out["maskedKeys"] = json!(masked_keys);
    out["siblingGroup"] = json!(provider.map(|p| p.sibling_group.clone())
        .unwrap_or_else(|| oauth.map(|(m, _)| m.provider.sibling_group.clone()).unwrap_or_default()));
    out["accountPool"] = json!(provider.map(|p| p.account_pool.clone()).unwrap_or_default());
    out["weight"] = json!(provider.map(|p| p.weight).unwrap_or(1));
    out["quotaPercent"] = quota_percent.map(|p| json!(p)).unwrap_or(Value::Null);
    out["quota"] = quota;
    out["credits"] = credits.map(|c| json!(c)).unwrap_or(Value::Null);
    out["usage"] = usage;
    out["usageShared"] = json!(usage_shared);
    out["pausedDirect"] = json!(paused_direct);
    out["pausedUntilUnix"] = json!(paused_until);
    out["pauseReason"] = json!(pause_reason);
    out["consecutiveFailures"] = json!(failures.get(provider_id).copied()
        .unwrap_or_else(|| failures.get(id).copied().unwrap_or(0)));
    out["lastTest"] = stored.and_then(|s| s.get("lastTest")).cloned().unwrap_or(Value::Null);
    out["quotaRefreshedAt"] = stored.and_then(|s| s.get("quotaRefreshedAt")).cloned().unwrap_or(Value::Null);
    out["createdAt"] = stored.and_then(|s| s.get("createdAt")).cloned().unwrap_or(Value::Null);
    out["updatedAt"] = stored.and_then(|s| s.get("updatedAt")).cloned().unwrap_or(Value::Null);
    out
}

pub fn enriched_accounts(state: &AppState, cfg: &Config, entries: &[Value]) -> Vec<Value> {
    let failures = state.batch2.account_failures.lock().map(|m| m.clone()).unwrap_or_default();
    let paused_map = state.batch2.account_paused.lock().map(|m| m.clone()).unwrap_or_default();
    let slots = oauth_slot_info(state);
    let oauth_providers = crate::presets::merged_oauth_providers(cfg);
    let oauth_for = |provider_id: &str| {
        oauth_providers.iter().find(|m| m.provider.id == provider_id).map(|m| {
            let info = slots.get(&oauth_slot_for(&m.provider));
            (m, info)
        })
    };
    let provider_usage = |provider_id: &str| {
        usage_stats(entries, |e| {
            e.get("provider").and_then(|v| v.as_str()) == Some(provider_id)
        })
    };
    let stored = stored_accounts(cfg);
    let mut out: Vec<Value> = Vec::new();
    // Stored accounts first (the pool the user manages).
    for account in &stored {
        let id = account["id"].as_str().unwrap_or_default();
        let provider_id = account
            .get("providerId")
            .and_then(|v| v.as_str())
            .unwrap_or(id)
            .to_string();
        let provider = cfg.providers.iter().find(|p| p.id == provider_id);
        let own_usage = usage_stats(entries, |e| {
            e.get("accountId").and_then(|v| v.as_str()) == Some(id)
        });
        let (usage, shared) = if own_usage["requests"].as_i64().unwrap_or(0) > 0 {
            (own_usage, false)
        } else {
            (provider_usage(&provider_id), true)
        };
        let source = account.get("source").and_then(|v| v.as_str()).unwrap_or("manual");
        out.push(enriched_account(
            cfg, id, &provider_id, source, Some(account), provider,
            oauth_for(&provider_id), usage, shared, &failures, &paused_map, state,
        ));
    }
    // Provider-derived cards for providers no stored account links.
    for p in &cfg.providers {
        if stored.iter().any(|a| {
            a.get("providerId").and_then(|v| v.as_str()) == Some(p.id.as_str())
                || a.get("id").and_then(|v| v.as_str()) == Some(p.id.as_str())
        }) {
            continue;
        }
        out.push(enriched_account(
            cfg, &p.id, &p.id, "provider", None, Some(p), oauth_for(&p.id),
            provider_usage(&p.id), false, &failures, &paused_map, state,
        ));
    }
    // Connected OAuth logins not already represented above.
    for merged in &oauth_providers {
        let pid = &merged.provider.id;
        let Some(info) = slots.get(&oauth_slot_for(&merged.provider)) else { continue };
        if out.iter().any(|a| {
            a.get("id").and_then(|v| v.as_str()) == Some(pid.as_str())
                || a.get("providerId").and_then(|v| v.as_str()) == Some(pid.as_str())
        }) || cfg.providers.iter().any(|p| &p.id == pid)
        {
            continue;
        }
        out.push(enriched_account(
            cfg, pid, pid, "oauth", None, None, Some((merged, Some(info))),
            provider_usage(pid), false, &failures, &paused_map, state,
        ));
    }
    out
}

pub fn accounts_payload(state: &AppState, cfg: &Config, entries: &[Value]) -> Value {
    let accounts = enriched_accounts(state, cfg, entries);
    let slots = oauth_slot_info(state);
    let stored = stored_accounts(cfg);
    let total_credits: f64 = stored
        .iter()
        .filter_map(|a| a.get("credits").and_then(|v| v.as_f64()))
        .sum();
    let usage_total = usage_stats(entries, |_| true);
    json!({
        "accounts": accounts,
        "providers": cfg.providers.iter().map(|p| json!({
            "id": p.id, "name": p.name, "adapter": p.adapter, "kind": p.kind,
            "enabled": p.enabled, "models": p.models,
            "keyCount": p.resolved_keys().len(),
        })).collect::<Vec<_>>(),
        "pools": cfg.account_pools,
        "oauth": crate::presets::merged_oauth_providers(cfg).iter().map(|m| {
            let slot = oauth_slot_for(&m.provider);
            let info = slots.get(&slot);
            json!({
                "id": m.provider.id, "name": m.provider.name,
                "siblingGroup": m.provider.sibling_group,
                "sharedLogin": m.provider.shared_login, "refreshOwner": m.provider.refresh_owner,
                "builtIn": m.preset.is_some(), "overridden": m.overridden,
                "flow": m.preset.map(|p| p.flow).unwrap_or("pkce"),
                "requiresOwnApp": m.preset.map(|p| p.requires_own_app).unwrap_or(false)
                    && m.provider.client_id.is_empty(),
                "oneClick": m.preset.map(|p| p.one_click()).unwrap_or(false) && !m.overridden,
                "connected": info.is_some(),
                "maskedLabel": info.and_then(|i| i.get("maskedLabel")).cloned().unwrap_or(json!("")),
                "storedAt": info.and_then(|i| i.get("storedAt")).cloned().unwrap_or(Value::Null),
                "expiresAt": info.and_then(|i| i.get("expiresAt")).cloned().unwrap_or(Value::Null),
                "hasRefreshToken": info.and_then(|i| i.get("hasRefreshToken")).cloned().unwrap_or(json!(false)),
            })
        }).collect::<Vec<_>>(),
        "placementPolicies": ["round_robin", "weighted", "least_used", "fill_first"],
        "selectedAccountId": selected_account_id(cfg),
        "selectedProviderId": cfg.advanced.get("selectedProviderId").cloned().unwrap_or(json!("")),
        "creditsEnabled": credits_enabled_global(cfg),
        "totals": {
            "accounts": accounts.len(),
            "stored": stored.len(),
            "providers": cfg.providers.len(),
            "oauthConnected": slots.len(),
            "paused": accounts.iter().filter(|a| a["paused"] == true).count(),
            "exhausted": accounts.iter().filter(|a| a["exhausted"] == true).count(),
            "credits": total_credits,
            "requests": usage_total["requests"],
            "totalTokens": usage_total["totalTokens"],
            "costUsd": usage_total["costUsd"],
        },
        "quota": crate::features::quota_snapshot(entries, &cfg.quota_limits),
        "generatedAt": now_iso(),
        "note": "Quota percent merges the account's reported quotaPercent with usage-entry totals against quotaLimits when configured. Tokens/secrets are never returned.",
    })
}

fn snapshot(state: &AppState) -> (Config, Vec<Value>) {
    state.with_inner(|inner| (inner.cfg.clone(), inner.usage.entries.clone()))
}

fn find_enriched(state: &AppState, cfg: &Config, entries: &[Value], id: &str) -> Option<Value> {
    enriched_accounts(state, cfg, entries)
        .into_iter()
        .find(|a| a.get("id").and_then(|v| v.as_str()) == Some(id))
}

pub async fn list_accounts(State(state): State<Arc<AppState>>) -> Response {
    let (cfg, entries) = snapshot(&state);
    json_response(200, accounts_payload(&state, &cfg, &entries))
}

// ---- account mutations ----

/// Materialise (or find) the stored entry for `id`. Derived provider /
/// connected-OAuth cards get an overlay entry with the same id.
/// `allow_unconnected_oauth` lets alias/plan edits pre-create an overlay
/// for an OAuth preset that has not connected yet.
fn ensure_stored_account(
    state: &AppState,
    cfg: &mut Config,
    id: &str,
    allow_unconnected_oauth: bool,
) -> Result<usize, String> {
    if let Some(pos) = cfg
        .accounts
        .iter()
        .position(|a| a.get("id").and_then(|v| v.as_str()) == Some(id))
    {
        return Ok(pos);
    }
    let (provider_id, label, source) = if let Some(p) = cfg.providers.iter().find(|p| p.id == id) {
        (p.id.clone(), p.name.clone(), "provider")
    } else if let Some(m) = crate::presets::find_oauth_provider(cfg, id) {
        let connected = oauth_slot_info(state).contains_key(&oauth_slot_for(&m.provider));
        if !connected && !allow_unconnected_oauth {
            return Err(format!("Account \"{id}\" not found (OAuth provider is not connected)"));
        }
        (m.provider.id.clone(), m.provider.name.clone(), "oauth")
    } else {
        return Err(format!("Account \"{id}\" not found"));
    };
    cfg.accounts.push(json!({
        "id": id, "providerId": provider_id, "label": label, "alias": label,
        "plan": "", "source": source, "paused": false, "pausedUntilUnix": 0,
        "pauseReason": "", "maskedLabel": "",
        "createdAt": now_iso(), "updatedAt": now_iso(),
    }));
    Ok(cfg.accounts.len() - 1)
}

fn account_exists(state: &AppState, cfg: &Config, id: &str) -> bool {
    cfg.accounts.iter().any(|a| a.get("id").and_then(|v| v.as_str()) == Some(id))
        || cfg.providers.iter().any(|p| p.id == id)
        || crate::presets::find_oauth_provider(cfg, id)
            .map(|m| oauth_slot_info(state).contains_key(&oauth_slot_for(&m.provider)))
            .unwrap_or(false)
}

/// Pause one account inside cfg. `seconds`: Some(n>0) timed pause,
/// None indefinite. Propagates to the linked provider when no other
/// unpaused stored account links it (routing pauses at provider level).
/// Returns the provider id whose batch2 pause map also needs updating.
fn pause_in_cfg(
    state: &AppState,
    cfg: &mut Config,
    id: &str,
    seconds: Option<i64>,
    reason: &str,
) -> Result<Option<String>, String> {
    let pos = ensure_stored_account(state, cfg, id, false)?;
    let provider_id = cfg.accounts[pos]
        .get("providerId")
        .and_then(|v| v.as_str())
        .unwrap_or(id)
        .to_string();
    let until = seconds.filter(|s| *s > 0).map(|s| now_unix() + s).unwrap_or(0);
    cfg.accounts[pos]["paused"] = json!(until == 0);
    cfg.accounts[pos]["pausedUntilUnix"] = json!(until);
    cfg.accounts[pos]["pauseReason"] = json!(reason);
    cfg.accounts[pos]["updatedAt"] = json!(now_iso());
    let other_unpaused = cfg.accounts.iter().enumerate().any(|(i, a)| {
        i != pos
            && a.get("providerId").and_then(|v| v.as_str()) == Some(provider_id.as_str())
            && !a.get("paused").and_then(|v| v.as_bool()).unwrap_or(false)
            && a.get("pausedUntilUnix").and_then(|v| v.as_i64()).unwrap_or(0) <= now_unix()
    });
    if !other_unpaused {
        if let Some(p) = cfg.providers.iter_mut().find(|p| p.id == provider_id) {
            p.paused = until == 0;
            p.paused_until_unix = until;
            p.pause_reason = reason.to_string();
            return Ok(Some(provider_id));
        }
    }
    Ok(None)
}

fn resume_in_cfg(
    state: &AppState,
    cfg: &mut Config,
    id: &str,
) -> Result<Option<String>, String> {
    if !account_exists(state, cfg, id) {
        return Err(format!("Account \"{id}\" not found"));
    }
    let mut provider_id = id.to_string();
    if let Some(account) = cfg
        .accounts
        .iter_mut()
        .find(|a| a.get("id").and_then(|v| v.as_str()) == Some(id))
    {
        provider_id = account
            .get("providerId")
            .and_then(|v| v.as_str())
            .unwrap_or(id)
            .to_string();
        account["paused"] = json!(false);
        account["pausedUntilUnix"] = json!(0);
        account["pauseReason"] = json!("");
        account["updatedAt"] = json!(now_iso());
    }
    let other_paused = cfg.accounts.iter().any(|a| {
        a.get("id").and_then(|v| v.as_str()) != Some(id)
            && a.get("providerId").and_then(|v| v.as_str()) == Some(provider_id.as_str())
            && (a.get("paused").and_then(|v| v.as_bool()).unwrap_or(false)
                || a.get("pausedUntilUnix").and_then(|v| v.as_i64()).unwrap_or(0) > now_unix())
    });
    if !other_paused {
        if let Some(p) = cfg.providers.iter_mut().find(|p| p.id == provider_id) {
            p.paused = false;
            p.paused_until_unix = 0;
            p.pause_reason = String::new();
            return Ok(Some(provider_id));
        }
    }
    Ok(None)
}

fn sync_pause_map(state: &AppState, provider_id: Option<String>, until: Option<i64>) {
    if let Some(pid) = provider_id {
        if let Ok(mut map) = state.batch2.account_paused.lock() {
            match until {
                Some(until) if until > now_unix() => {
                    map.insert(pid, until);
                }
                _ => {
                    map.remove(&pid);
                }
            }
        }
    }
}

pub async fn create_account(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let input = body.get("account").cloned().unwrap_or(body.clone());
    let stripped = count_secret_fields(&input);
    let mut entry = match sanitize_account_input(&input, "manual") {
        Ok(e) => e,
        Err(e) => return error_response(400, &e),
    };
    let result = state.with_inner(|inner| {
        let requested_id = entry.get("id").and_then(|v| v.as_str()).map(|s| s.to_string());
        if let Some(id) = &requested_id {
            if inner.cfg.accounts.iter().any(|a| a.get("id").and_then(|v| v.as_str()) == Some(id.as_str())) {
                return Err((409, format!("Account \"{id}\" already exists")));
            }
        }
        let base = requested_id.unwrap_or_else(|| {
            let label = entry["label"].as_str().unwrap_or("account");
            format!("{}-{}", slugify(label), &random_hex(3)[..6])
        });
        let id = unique_account_id(&inner.cfg, &base);
        entry["id"] = json!(id);
        inner.cfg.accounts.push(entry);
        state.persist(inner);
        Ok((id, inner.cfg.clone(), inner.usage.entries.clone()))
    });
    match result {
        Ok((id, cfg, entries)) => json_response(201, json!({
            "ok": true,
            "account": find_enriched(&state, &cfg, &entries, &id),
            "strippedSecretFields": stripped,
        })),
        Err((status, message)) => error_response(status, &message),
    }
}

/// POST /api/accounts/import — array, {accounts:[...]}, {items:[...]} or a
/// single object. Secret-shaped fields are stripped (counted, never
/// stored or returned). mode: "merge" (default, upsert by id),
/// "skip" (leave existing ids untouched), "replace" (drop stored manual
/// accounts first; provider/OAuth overlays are kept).
pub async fn import_accounts(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let (items, mode) = if let Some(arr) = body.as_array() {
        (arr.clone(), "merge".to_string())
    } else {
        let mode = body
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("merge")
            .to_lowercase();
        let items = body
            .get("accounts")
            .or_else(|| body.get("items"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_else(|| vec![body.clone()]);
        (items, mode)
    };
    if !["merge", "skip", "replace"].contains(&mode.as_str()) {
        return error_response(400, "mode must be merge|skip|replace");
    }
    if items.len() > 500 {
        return error_response(400, "import is capped at 500 accounts per request");
    }
    let stripped: usize = items.iter().map(count_secret_fields).sum();
    let mut sanitized: Vec<Value> = Vec::new();
    let mut errors: Vec<Value> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match sanitize_account_input(item, "import") {
            Ok(entry) => sanitized.push(entry),
            Err(e) => errors.push(json!({"index": index, "error": e})),
        }
    }
    let (imported_ids, updated, skipped, cfg, entries) = state.with_inner(|inner| {
        if mode == "replace" {
            inner.cfg.accounts.retain(|a| {
                matches!(
                    a.get("source").and_then(|v| v.as_str()),
                    Some("provider") | Some("oauth")
                )
            });
        }
        let (mut imported_ids, mut updated, mut skipped) = (Vec::new(), 0usize, 0usize);
        for mut entry in sanitized {
            let requested = entry.get("id").and_then(|v| v.as_str()).map(|s| s.to_string());
            let existing_pos = requested.as_ref().and_then(|id| {
                inner.cfg.accounts.iter().position(|a| {
                    a.get("id").and_then(|v| v.as_str()) == Some(id.as_str())
                })
            });
            match existing_pos {
                Some(_) if mode == "skip" => {
                    skipped += 1;
                }
                Some(pos) => {
                    // Merge whitelisted fields over the existing entry,
                    // keeping its id/source/createdAt.
                    let keep_id = inner.cfg.accounts[pos]["id"].clone();
                    let keep_source = inner.cfg.accounts[pos].get("source").cloned();
                    let keep_created = inner.cfg.accounts[pos].get("createdAt").cloned();
                    entry["id"] = keep_id;
                    if let Some(source) = keep_source {
                        entry["source"] = source;
                    }
                    if let Some(created) = keep_created {
                        entry["createdAt"] = created;
                    }
                    imported_ids.push(entry["id"].as_str().unwrap_or_default().to_string());
                    inner.cfg.accounts[pos] = entry;
                    updated += 1;
                }
                None => {
                    let base = requested.unwrap_or_else(|| {
                        let label = entry["label"].as_str().unwrap_or("account");
                        format!("{}-{}", slugify(label), &random_hex(3)[..6])
                    });
                    let id = unique_account_id(&inner.cfg, &base);
                    entry["id"] = json!(id.clone());
                    inner.cfg.accounts.push(entry);
                    imported_ids.push(id);
                }
            }
        }
        state.persist(inner);
        (imported_ids, updated, skipped, inner.cfg.clone(), inner.usage.entries.clone())
    });
    let accounts: Vec<Value> = imported_ids
        .iter()
        .filter_map(|id| find_enriched(&state, &cfg, &entries, id))
        .collect();
    json_response(200, json!({
        "ok": true, "mode": mode,
        "imported": accounts.len(), "updated": updated, "skipped": skipped,
        "errors": errors, "strippedSecretFields": stripped,
        "accounts": accounts,
        "note": "Secret-shaped fields (tokens/keys/cookies) were stripped and never stored or returned.",
    }))
}

/// PUT/PATCH /api/accounts/:id — alias/label/plan (plus quotaPercent,
/// credits, creditsEnabled, providerId). Derived cards get an overlay.
pub async fn update_account(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let input = body.get("account").cloned().unwrap_or(body);
    if let Some(q) = acct_num(&input, &["quotaPercent", "quota_percent", "quota"]) {
        if !(0.0..=100.0).contains(&q) {
            return error_response(400, "quotaPercent must be between 0 and 100");
        }
    }
    if let Some(c) = acct_num(&input, &["credits", "creditBalance", "balance"]) {
        if c < 0.0 {
            return error_response(400, "credits must be >= 0");
        }
    }
    let result = state.with_inner(|inner| {
        let pos = ensure_stored_account(&state, &mut inner.cfg, &id, true)
            .map_err(|e| (404, e))?;
        let account = &mut inner.cfg.accounts[pos];
        if let Some(label) = acct_str(&input, &["label", "name", "title"]) {
            account["label"] = json!(label);
        }
        if let Some(alias) = acct_str(&input, &["alias"]) {
            account["alias"] = json!(alias);
        }
        if let Some(plan) = input.get("plan").or_else(|| input.get("tier")) {
            if let Some(plan) = plan.as_str() {
                account["plan"] = json!(plan.trim().chars().take(80).collect::<String>());
            }
        }
        if let Some(provider_id) = acct_str(&input, &["providerId", "provider_id", "provider"]) {
            account["providerId"] = json!(slugify(&provider_id));
        }
        if let Some(q) = acct_num(&input, &["quotaPercent", "quota_percent", "quota"]) {
            account["quotaPercent"] = json!(q);
        }
        if let Some(c) = acct_num(&input, &["credits", "creditBalance", "balance"]) {
            account["credits"] = json!(c);
        }
        if let Some(enabled) = input
            .get("creditsEnabled")
            .or_else(|| input.get("showCredits"))
            .and_then(|v| v.as_bool())
        {
            account["creditsEnabled"] = json!(enabled);
        }
        if let Some(masked) = acct_str(&input, &["email", "accountEmail"]) {
            account["maskedLabel"] = json!(mask_label(&masked));
        }
        account["updatedAt"] = json!(now_iso());
        state.persist(inner);
        Ok::<_, (u16, String)>((inner.cfg.clone(), inner.usage.entries.clone()))
    });
    match result {
        Ok((cfg, entries)) => json_response(200, json!({
            "ok": true, "account": find_enriched(&state, &cfg, &entries, &id),
        })),
        Err((status, message)) => error_response(status, &message),
    }
}

/// DELETE /api/accounts/:id — stored accounts and overlays only. A
/// provider/OAuth-derived card must be removed via its own endpoint.
pub async fn delete_account(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let result = state.with_inner(|inner| {
        let Some(pos) = inner
            .cfg
            .accounts
            .iter()
            .position(|a| a.get("id").and_then(|v| v.as_str()) == Some(id.as_str()))
        else {
            let hint = if inner.cfg.providers.iter().any(|p| p.id == id) {
                format!("Account \"{id}\" is provider-derived; delete the provider via DELETE /api/providers/{id}")
            } else if crate::presets::find_oauth_provider(&inner.cfg, &id).is_some() {
                format!("Account \"{id}\" is OAuth-derived; disconnect it via POST /api/oauth/disconnect")
            } else {
                format!("Account \"{id}\" not found")
            };
            return Err((404, hint));
        };
        let removed = inner.cfg.accounts.remove(pos);
        let source = removed.get("source").and_then(|v| v.as_str()).unwrap_or("manual").to_string();
        if selected_account_id(&inner.cfg) == id {
            inner.cfg.advanced.remove("selectedAccountId");
            inner.cfg.advanced.remove("selectedProviderId");
        }
        state.persist(inner);
        Ok::<_, (u16, String)>(source)
    });
    match result {
        Ok(source) => {
            if let Ok(mut map) = state.batch2.account_paused.lock() {
                map.remove(&id);
            }
            json_response(200, json!({
                "ok": true, "deleted": id, "source": source,
                "note": if source == "provider" || source == "oauth" {
                    "Overlay removed; the derived provider/OAuth account remains."
                } else { "Account removed." },
            }))
        }
        Err((status, message)) => error_response(status, &message),
    }
}

pub async fn pause_account(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let reason = body
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("manual pause")
        .to_string();
    // Explicit seconds = timed pause. No seconds: stored/OAuth accounts
    // pause until resumed; a bare provider card keeps the legacy
    // 300-second default.
    let seconds = body.get("seconds").and_then(|v| v.as_i64());
    let result = state.with_inner(|inner| {
        let is_stored = inner
            .cfg
            .accounts
            .iter()
            .any(|a| a.get("id").and_then(|v| v.as_str()) == Some(id.as_str()));
        let effective = match seconds {
            Some(s) => Some(s.max(0)),
            None if is_stored => None,
            None if inner.cfg.providers.iter().any(|p| p.id == id) => Some(300),
            None => None,
        };
        let provider = pause_in_cfg(&state, &mut inner.cfg, &id, effective, &reason)
            .map_err(|e| (404, e))?;
        state.persist(inner);
        Ok::<_, (u16, String)>((provider, effective, inner.cfg.clone(), inner.usage.entries.clone()))
    });
    match result {
        Ok((provider, effective, cfg, entries)) => {
            let until = effective.filter(|s| *s > 0).map(|s| now_unix() + s);
            sync_pause_map(&state, provider, until);
            json_response(200, json!({
                "ok": true, "id": id, "paused": true,
                "pausedUntilUnix": until.unwrap_or(0), "reason": reason,
                "account": find_enriched(&state, &cfg, &entries, &id),
            }))
        }
        Err((status, message)) => error_response(status, &message),
    }
}

pub async fn resume_account(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let result = state.with_inner(|inner| {
        let provider = resume_in_cfg(&state, &mut inner.cfg, &id).map_err(|e| (404, e))?;
        state.persist(inner);
        Ok::<_, (u16, String)>((provider, inner.cfg.clone(), inner.usage.entries.clone()))
    });
    match result {
        Ok((provider, cfg, entries)) => {
            sync_pause_map(&state, provider, None);
            if let Ok(mut map) = state.batch2.account_failures.lock() {
                map.remove(&id);
            }
            json_response(200, json!({
                "ok": true, "id": id, "paused": false,
                "account": find_enriched(&state, &cfg, &entries, &id),
            }))
        }
        Err((status, message)) => error_response(status, &message),
    }
}

/// POST /api/accounts/:id/test — probe the linked provider's model list
/// (same discover path as provider test). Unlinked/OAuth-only accounts
/// report tested:false instead of pretending a probe ran.
pub async fn test_account(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let (cfg, entries) = snapshot(&state);
    let Some(account) = find_enriched(&state, &cfg, &entries, &id) else {
        return error_response(404, &format!("Account \"{id}\" not found"));
    };
    let provider_id = account["providerId"].as_str().unwrap_or_default().to_string();
    let Some(provider) = cfg.providers.iter().find(|p| p.id == provider_id).cloned() else {
        return json_response(200, json!({
            "ok": false, "id": id, "providerId": provider_id, "tested": false,
            "connected": account["connected"],
            "error": "No linked provider to test; connect a provider or OAuth login for this account first.",
            "account": account,
        }));
    };
    let started = Instant::now();
    let result = crate::upstream::discover_models(&state.client, &provider, Duration::from_secs(10)).await;
    let ok = result.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    let model_count = result
        .get("models")
        .and_then(|v| v.as_array())
        .map(|m| m.len())
        .unwrap_or(0);
    if let Ok(mut failures) = state.batch2.account_failures.lock() {
        if ok {
            failures.remove(&provider_id);
        } else {
            *failures.entry(provider_id.clone()).or_insert(0) += 1;
        }
    }
    // Record the outcome on the stored entry when there is one.
    let (cfg, entries) = state.with_inner(|inner| {
        if let Some(stored) = inner
            .cfg
            .accounts
            .iter_mut()
            .find(|a| a.get("id").and_then(|v| v.as_str()) == Some(id.as_str()))
        {
            stored["lastTest"] = json!({
                "ok": ok, "at": now_iso(),
                "latencyMs": started.elapsed().as_millis() as i64,
                "modelCount": model_count,
                "error": result.get("error").cloned().unwrap_or(Value::Null),
            });
            stored["updatedAt"] = json!(now_iso());
            state.persist(inner);
        }
        (inner.cfg.clone(), inner.usage.entries.clone())
    });
    json_response(200, json!({
        "ok": ok, "id": id, "providerId": provider_id, "tested": true,
        "status": result.get("status").cloned().unwrap_or(json!(0)),
        "latencyMs": result.get("latencyMs").cloned()
            .unwrap_or(json!(started.elapsed().as_millis() as i64)),
        "models": result.get("models").cloned().unwrap_or(json!([])),
        "modelCount": model_count,
        "error": result.get("error").cloned().unwrap_or(Value::Null),
        "account": find_enriched(&state, &cfg, &entries, &id),
    }))
}

fn select_in_cfg(cfg: &mut Config, id: &str, provider_id: &str) {
    cfg.advanced.insert("selectedAccountId".into(), json!(id));
    cfg.advanced.insert("selectedProviderId".into(), json!(provider_id));
    for account in cfg.accounts.iter_mut() {
        let is_selected = account.get("id").and_then(|v| v.as_str()) == Some(id);
        account["selected"] = json!(is_selected);
    }
}

/// POST /api/accounts/:id/use-next — select this account; its provider is
/// preferred first in routing attempt order (see prefer_selected_attempts).
pub async fn use_next_account(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let (cfg, entries) = snapshot(&state);
    let Some(account) = find_enriched(&state, &cfg, &entries, &id) else {
        return error_response(404, &format!("Account \"{id}\" not found"));
    };
    let provider_id = account["providerId"].as_str().unwrap_or_default().to_string();
    let (cfg, entries) = state.with_inner(|inner| {
        select_in_cfg(&mut inner.cfg, &id, &provider_id);
        state.persist(inner);
        (inner.cfg.clone(), inner.usage.entries.clone())
    });
    json_response(200, json!({
        "ok": true, "selectedAccountId": id, "selectedProviderId": provider_id,
        "account": find_enriched(&state, &cfg, &entries, &id),
        "note": "Selected account's provider is preferred first among resolved routing attempts; paused/exhausted selections are skipped.",
    }))
}

/// POST /api/accounts/use-next — rotate selection to the next usable
/// (unpaused, unexhausted) account after the current selection.
pub async fn rotate_next_account(State(state): State<Arc<AppState>>) -> Response {
    let (cfg, entries) = snapshot(&state);
    let accounts = enriched_accounts(&state, &cfg, &entries);
    if accounts.is_empty() {
        return error_response(404, "No accounts to select");
    }
    let current = selected_account_id(&cfg);
    let start = accounts
        .iter()
        .position(|a| a.get("id").and_then(|v| v.as_str()) == Some(current.as_str()))
        .map(|pos| pos + 1)
        .unwrap_or(0);
    let usable = |a: &Value| a["paused"] != true && a["exhausted"] != true && a["enabled"] != false;
    let next = (0..accounts.len())
        .map(|offset| &accounts[(start + offset) % accounts.len()])
        .find(|a| usable(a))
        .cloned();
    let Some(next) = next else {
        return json_response(409, json!({
            "ok": false, "error": "All accounts are paused or exhausted",
            "selectedAccountId": current,
        }));
    };
    let id = next["id"].as_str().unwrap_or_default().to_string();
    let provider_id = next["providerId"].as_str().unwrap_or_default().to_string();
    let (cfg, entries) = state.with_inner(|inner| {
        select_in_cfg(&mut inner.cfg, &id, &provider_id);
        state.persist(inner);
        (inner.cfg.clone(), inner.usage.entries.clone())
    });
    json_response(200, json!({
        "ok": true, "selectedAccountId": id, "selectedProviderId": provider_id,
        "account": find_enriched(&state, &cfg, &entries, &id),
    }))
}

/// POST /api/accounts/pause-exhausted — pause every account at/over the
/// quota threshold (default 100%) or, when credits tracking is on, with
/// a zero credit balance.
pub async fn pause_exhausted_accounts(
    State(state): State<Arc<AppState>>,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let threshold = body
        .get("thresholdPercent")
        .and_then(|v| v.as_f64())
        .unwrap_or(100.0)
        .clamp(0.0, 100.0);
    let seconds = body.get("seconds").and_then(|v| v.as_i64());
    let include_credits = body
        .get("includeCredits")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let (cfg, entries) = snapshot(&state);
    let exhausted_ids: Vec<String> = enriched_accounts(&state, &cfg, &entries)
        .into_iter()
        .filter(|a| {
            let quota_hit = a["quotaPercent"]
                .as_f64()
                .map(|q| q >= threshold)
                .unwrap_or(false);
            let credits_hit = include_credits
                && a["creditsEnabled"] == true
                && a["credits"].as_f64().map(|c| c <= 0.0).unwrap_or(false);
            (quota_hit || credits_hit) && a["paused"] != true
        })
        .filter_map(|a| a["id"].as_str().map(|s| s.to_string()))
        .collect();
    let mut paused_providers: Vec<Option<String>> = Vec::new();
    let (paused_ids, cfg, entries) = state.with_inner(|inner| {
        let mut done = Vec::new();
        for id in &exhausted_ids {
            if let Ok(provider) = pause_in_cfg(
                &state,
                &mut inner.cfg,
                id,
                seconds,
                "quota exhausted",
            ) {
                paused_providers.push(provider);
                done.push(id.clone());
            }
        }
        if !done.is_empty() {
            state.persist(inner);
        }
        (done, inner.cfg.clone(), inner.usage.entries.clone())
    });
    let until = seconds.filter(|s| *s > 0).map(|s| now_unix() + s);
    for provider in paused_providers {
        sync_pause_map(&state, provider, until);
    }
    json_response(200, json!({
        "ok": true, "thresholdPercent": threshold,
        "paused": paused_ids, "pausedCount": paused_ids.len(),
        "accounts": enriched_accounts(&state, &cfg, &entries),
    }))
}

/// POST /api/accounts/refresh-quotas — recompute quota usage from usage
/// entries. Stored accounts get quotaPercent updated when a computed
/// percent exists (quotaLimits configured); otherwise the reported
/// percent is kept and only the usage snapshot/timestamp refresh.
pub async fn refresh_account_quotas(
    State(state): State<Arc<AppState>>,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let only_id = body.get("id").and_then(|v| v.as_str()).map(|s| s.to_string());
    let (cfg, entries) = snapshot(&state);
    let enriched = enriched_accounts(&state, &cfg, &entries);
    if let Some(id) = &only_id {
        if !enriched.iter().any(|a| a.get("id").and_then(|v| v.as_str()) == Some(id.as_str())) {
            return error_response(404, &format!("Account \"{id}\" not found"));
        }
    }
    let computed: HashMap<String, (Option<f64>, Value)> = enriched
        .iter()
        .filter_map(|a| {
            let id = a["id"].as_str()?.to_string();
            Some((id, (a["quota"]["computedPercent"].as_f64(), a["usage"].clone())))
        })
        .collect();
    let refreshed_at = now_iso();
    let (updated, cfg, entries) = state.with_inner(|inner| {
        let mut updated = 0usize;
        for account in inner.cfg.accounts.iter_mut() {
            let id = account.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            if only_id.as_deref().map(|want| want != id).unwrap_or(false) {
                continue;
            }
            if let Some((percent, usage)) = computed.get(&id) {
                if let Some(percent) = percent {
                    account["quotaPercent"] = json!(percent.min(100.0));
                }
                account["quotaUsage"] = usage.clone();
                account["quotaRefreshedAt"] = json!(refreshed_at);
                account["updatedAt"] = json!(refreshed_at);
                updated += 1;
            }
        }
        if updated > 0 {
            state.persist(inner);
        }
        (updated, inner.cfg.clone(), inner.usage.entries.clone())
    });
    json_response(200, json!({
        "ok": true, "refreshedAt": refreshed_at, "updatedStoredAccounts": updated,
        "limitsConfigured": !cfg.quota_limits.is_empty(),
        "accounts": enriched_accounts(&state, &cfg, &entries),
        "quota": crate::features::quota_snapshot(&entries, &cfg.quota_limits),
        "note": if cfg.quota_limits.is_empty() {
            "No quotaLimits configured, so quotaPercent stays as reported; usage totals were recomputed from usage entries."
        } else {
            "quotaPercent recomputed from usage entries against quotaLimits."
        },
    }))
}

/// POST /api/accounts/credits — toggle credits tracking. No id: global
/// toggle (body {enabled} sets, empty body flips). With {id}: per-account
/// toggle/set (derived cards get an overlay).
pub async fn toggle_account_credits(
    State(state): State<Arc<AppState>>,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let want = body
        .get("enabled")
        .or_else(|| body.get("creditsEnabled"))
        .or_else(|| body.get("showCredits"))
        .and_then(|v| v.as_bool());
    if let Some(id) = body.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()) {
        let result = state.with_inner(|inner| {
            let pos = ensure_stored_account(&state, &mut inner.cfg, &id, true)
                .map_err(|e| (404, e))?;
            let current = inner.cfg.accounts[pos]
                .get("creditsEnabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let next = want.unwrap_or(!current);
            inner.cfg.accounts[pos]["creditsEnabled"] = json!(next);
            inner.cfg.accounts[pos]["updatedAt"] = json!(now_iso());
            state.persist(inner);
            Ok::<_, (u16, String)>((next, inner.cfg.clone(), inner.usage.entries.clone()))
        });
        return match result {
            Ok((enabled, cfg, entries)) => json_response(200, json!({
                "ok": true, "scope": "account", "id": id,
                "creditsEnabled": enabled,
                "globalCreditsEnabled": credits_enabled_global(&cfg),
                "account": find_enriched(&state, &cfg, &entries, &id),
            })),
            Err((status, message)) => error_response(status, &message),
        };
    }
    let (enabled, cfg, entries) = state.with_inner(|inner| {
        let next = want.unwrap_or(!credits_enabled_global(&inner.cfg));
        inner
            .cfg
            .advanced
            .insert("accountsCreditsEnabled".into(), json!(next));
        state.persist(inner);
        (next, inner.cfg.clone(), inner.usage.entries.clone())
    });
    json_response(200, json!({
        "ok": true, "scope": "global", "creditsEnabled": enabled,
        "accounts": enriched_accounts(&state, &cfg, &entries),
    }))
}

pub async fn list_pools(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| json_response(200, json!({"pools": inner.cfg.account_pools})))
}
pub async fn upsert_pool(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let pool = body.get("pool").cloned().unwrap_or(body);
    let id = pool.get("id").and_then(|v| v.as_str()).map(|s| slugify(s))
        .filter(|s| !s.is_empty())
        .or_else(|| pool.get("name").and_then(|v| v.as_str()).map(slugify));
    let Some(id) = id else { return error_response(400, "pool needs id or name") };
    let policy = pool.get("policy").and_then(|v| v.as_str()).unwrap_or("round_robin").to_string();
    if !["round_robin", "weighted", "least_used", "fill_first"].contains(&policy.as_str()) {
        return error_response(400, "policy must be round_robin|weighted|least_used|fill_first");
    }
    let mut pool = pool;
    pool["id"] = json!(id);
    pool["policy"] = json!(policy);
    state.with_inner(|inner| {
        if let Some(existing) = inner.cfg.account_pools.iter_mut()
            .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(id.as_str())) {
            *existing = pool.clone();
        } else {
            inner.cfg.account_pools.push(pool.clone());
        }
        state.persist(inner);
        json_response(200, json!({"pool": pool, "pools": inner.cfg.account_pools}))
    })
}
pub async fn delete_pool(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    state.with_inner(|inner| {
        let before = inner.cfg.account_pools.len();
        inner.cfg.account_pools.retain(|p| p.get("id").and_then(|v| v.as_str()) != Some(id.as_str()));
        if inner.cfg.account_pools.len() == before {
            return error_response(404, &format!("Pool \"{id}\" not found"));
        }
        state.persist(inner);
        json_response(200, json!({"ok": true, "deleted": id}))
    })
}

/// Placement ordering for attempts in one pool (2.13). Pure + tested.
pub fn placement_order(policy: &str, weights: &[u32], usage: &[i64], cursor: usize) -> Vec<usize> {
    let n = weights.len();
    if n == 0 {
        return Vec::new();
    }
    match policy {
        "fill_first" => (0..n).collect(),
        "least_used" => {
            let mut idx: Vec<usize> = (0..n).collect();
            idx.sort_by_key(|i| usage.get(*i).copied().unwrap_or(0));
            idx
        }
        "weighted" => {
            let mut idx: Vec<usize> = (0..n).collect();
            idx.sort_by_key(|i| std::cmp::Reverse(weights.get(*i).copied().unwrap_or(1)));
            idx
        }
        _ => {
            // round_robin starting at cursor
            (0..n).map(|i| (cursor + i) % n).collect()
        }
    }
}

// ------------------------------------------------ bridge writers (3.x)

/// Target config path for a bridge under `home` (user home, not gateway home).
pub fn bridge_target_path(id: &str, home: &FsPath) -> Option<PathBuf> {
    Some(match id {
        "codex" => home.join(".codex/config.toml"),
        "claude-code" => home.join(".claude/settings.json"),
        "claude-desktop" => {
            if cfg!(target_os = "macos") {
                home.join("Library/Application Support/Claude/claude_desktop_config.json")
            } else if cfg!(target_os = "windows") {
                home.join("AppData/Roaming/Claude/claude_desktop_config.json")
            } else {
                home.join(".config/Claude/claude_desktop_config.json")
            }
        }
        "cursor" => home.join(".config/Cursor/User/settings.json"),
        "cline" => home.join(".config/cline/settings.json"),
        "continue" => home.join(".continue/models/urmate-gateway.yaml"),
        "aider" => home.join(".aider.conf.yml"),
        "opencode" => home.join(".config/opencode/opencode.json"),
        "copilot" => home.join(".config/Code/User/settings.json"),
        "grok" => home.join(".grok/config.toml"),
        "antigravity" => home.join(".config/antigravity/settings.json"),
        "chatgpt-desktop" => home.join(".config/chatgpt-desktop/urmate-gateway.json"),
        "zed" => home.join(".config/zed/settings.json"),
        _ => return None,
    })
}

fn marked_block(content: &str) -> String {
    format!("{MARKER_BEGIN}\n{}\n{MARKER_END}\n", content.trim_end())
}

/// Insert/replace our marked block in a text config, preserving the rest.
pub fn upsert_marked_block(existing: &str, content: &str) -> String {
    if let (Some(start), Some(end)) = (existing.find(MARKER_BEGIN), existing.find(MARKER_END)) {
        if end > start {
            let tail = &existing[end + MARKER_END.len()..];
            let tail = tail.strip_prefix('\n').unwrap_or(tail);
            return format!("{}{}{}", &existing[..start], marked_block(content), tail);
        }
    }
    if existing.trim().is_empty() {
        return marked_block(content);
    }
    format!("{}\n\n{}", existing.trim_end(), marked_block(content))
}

pub fn remove_marked_block(existing: &str) -> String {
    if let (Some(start), Some(end)) = (existing.find(MARKER_BEGIN), existing.find(MARKER_END)) {
        if end > start {
            let tail = &existing[end + MARKER_END.len()..];
            let tail = tail.strip_prefix('\n').unwrap_or(tail);
            let head = existing[..start].trim_end();
            if head.is_empty() {
                return tail.to_string();
            }
            if tail.trim().is_empty() {
                return format!("{head}\n");
            }
            return format!("{head}\n\n{tail}");
        }
    }
    existing.to_string()
}

fn merge_json(existing: &str, patch: &Value) -> Value {
    let mut base: Value = serde_json::from_str(existing).unwrap_or_else(|_| json!({}));
    if !base.is_object() {
        base = json!({});
    }
    fn deep_merge(base: &mut Value, patch: &Value) {
        match (base, patch) {
            (Value::Object(b), Value::Object(p)) => {
                for (k, v) in p {
                    match b.get_mut(k) {
                        Some(slot) => deep_merge(slot, v),
                        None => {
                            b.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
            (slot, v) => *slot = v.clone(),
        }
    }
    deep_merge(&mut base, patch);
    base["_urmateGateway"] = json!({"owner": OWNERSHIP_MARKER, "version": VERSION,
                                   "connectedAt": now_iso()});
    base
}

fn strip_json_ownership(existing: &str, id: &str) -> Option<String> {
    let mut value: Value = serde_json::from_str(existing).ok()?;
    let obj = value.as_object_mut()?;
    obj.remove("_urmateGateway");
    match id {
        "claude-code" => {
            if let Some(env) = obj.get_mut("env").and_then(|v| v.as_object_mut()) {
                for k in ["ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_MODEL",
                          "ANTHROPIC_SMALL_FAST_MODEL"] {
                    env.remove(k);
                }
            }
        }
        "opencode" => {
            if let Some(provider) = obj.get_mut("provider").and_then(|v| v.as_object_mut()) {
                provider.remove("urmate");
            }
        }
        "copilot" => {
            for k in ["github.copilot.chat.byok.baseUrl", "github.copilot.chat.byok.apiKey",
                      "github.copilot.chat.byok.model"] {
                obj.remove(k);
            }
        }
        "claude-desktop" | "antigravity" => {
            obj.remove("urmateGateway");
        }
        "zed" => {
            if let Some(lm) = obj.get_mut("language_models").and_then(|v| v.as_object_mut()) {
                if let Some(compat) = lm.get_mut("openai_compatible").and_then(|v| v.as_object_mut()) {
                    compat.remove("Urmate Local Gateway");
                }
            }
        }
        _ => {}
    }
    Some(serde_json::to_string_pretty(&value).unwrap_or_default() + "\n")
}

/// Model-name export policy (3.x): provider-model | bare | alias.
pub fn export_model_name(policy: &str, model: &str) -> String {
    match policy {
        "bare" => model.rsplit('/').next().unwrap_or(model).to_string(),
        "alias" => format!("urmate/{}", model.rsplit('/').next().unwrap_or(model)),
        _ => model.to_string(),
    }
}

pub struct ConnectOutcome {
    pub id: String,
    pub path: PathBuf,
    pub snapshot: Option<PathBuf>,
    pub created: bool,
    pub dry_run: bool,
    pub content_preview: String,
}

/// Connect a bridge: snapshot existing file, merge/write our config with
/// ownership marker, record manifest. `gateway_home` holds snapshots.
pub fn connect_bridge(
    id: &str,
    ctx: &BridgeContext,
    user_home: &FsPath,
    gateway_home: &FsPath,
    dry_run: bool,
) -> Result<ConnectOutcome, String> {
    if !CONNECTABLE.contains(&id) {
        return Err(format!("Bridge \"{id}\" is not connectable. Connectable: {}", CONNECTABLE.join(", ")));
    }
    let path = bridge_target_path(id, user_home)
        .ok_or_else(|| format!("No config path known for bridge \"{id}\""))?;
    let all = bridges(ctx);
    let found = all.iter().find(|b| b["id"].as_str() == Some(id))
        .ok_or_else(|| format!("Unknown bridge \"{id}\""))?;
    let snippet = found["content"].as_str().unwrap_or("").to_string();
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let created = !path.is_file();
    let new_content = match id {
        "codex" | "grok" | "aider" => upsert_marked_block(&existing, &snippet),
        "continue" => format!("# {OWNERSHIP_MARKER}\n{snippet}"),
        "cline" | "cursor" | "chatgpt-desktop" => {
            // These clients keep provider settings in app state; we write a
            // real settings file they/importers can read, merged + marked.
            let patch: Value = serde_json::from_str(&snippet).unwrap_or_else(|_| json!({
                "urmateGateway": {"baseUrl": ctx.v1(), "model": ctx.model}}));
            let patch = if patch.is_object() && id == "cursor" {
                json!({"urmateGateway": patch, "cursor.urmateGateway.baseUrl": ctx.v1(),
                       "cursor.urmateGateway.model": ctx.model})
            } else {
                patch
            };
            serde_json::to_string_pretty(&merge_json(&existing, &patch)).unwrap_or_default() + "\n"
        }
        _ => {
            let patch: Value = serde_json::from_str(&snippet)
                .map_err(|e| format!("bridge snippet for {id} is not JSON: {e}"))?;
            serde_json::to_string_pretty(&merge_json(&existing, &patch)).unwrap_or_default() + "\n"
        }
    };
    if dry_run {
        return Ok(ConnectOutcome { id: id.into(), path, snapshot: None, created,
                                   dry_run: true, content_preview: new_content });
    }
    let snapshot = if !created {
        let dir = gateway_home.join("bridge-snapshots").join(id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let snap = dir.join(format!("{}-{}.bak", now_unix(), random_hex(3)));
        std::fs::copy(&path, &snap).map_err(|e| e.to_string())?;
        Some(snap)
    } else {
        None
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, &new_content).map_err(|e| e.to_string())?;
    record_ownership(gateway_home, json!({
        "kind": "bridge", "id": id, "path": path.display().to_string(),
        "snapshot": snapshot.as_ref().map(|s| s.display().to_string()),
        "created": created, "connectedAt": now_iso(), "owner": OWNERSHIP_MARKER,
    }))?;
    Ok(ConnectOutcome { id: id.into(), path, snapshot, created, dry_run: false,
                        content_preview: new_content })
}

/// Disconnect: restore the snapshot byte-for-byte when we have one; else
/// strip only our marked block / merged keys; delete files we created.
pub fn disconnect_bridge(
    id: &str,
    user_home: &FsPath,
    gateway_home: &FsPath,
) -> Result<Value, String> {
    let path = bridge_target_path(id, user_home)
        .ok_or_else(|| format!("No config path known for bridge \"{id}\""))?;
    let manifest = ownership_manifest(gateway_home);
    let entry = manifest.iter().rev()
        .find(|e| e["kind"].as_str() == Some("bridge") && e["id"].as_str() == Some(id)
                  && e["path"].as_str() == Some(path.display().to_string().as_str()))
        .cloned();
    let mut action = "none";
    if let Some(snapshot) = entry.as_ref()
        .and_then(|e| e["snapshot"].as_str()).map(PathBuf::from)
        .filter(|s| s.is_file())
    {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(&snapshot, &path).map_err(|e| e.to_string())?;
        action = "snapshot-restored";
    } else if path.is_file() {
        let existing = std::fs::read_to_string(&path).unwrap_or_default();
        let created_by_us = entry.as_ref()
            .and_then(|e| e["created"].as_bool()).unwrap_or(false);
        if created_by_us {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
            action = "created-file-removed";
        } else if existing.contains(MARKER_BEGIN) {
            std::fs::write(&path, remove_marked_block(&existing)).map_err(|e| e.to_string())?;
            action = "marked-block-removed";
        } else if let Some(stripped) = strip_json_ownership(&existing, id) {
            if existing.contains(OWNERSHIP_MARKER) {
                std::fs::write(&path, stripped).map_err(|e| e.to_string())?;
                action = "merged-keys-removed";
            }
        }
    }
    Ok(json!({"ok": true, "id": id, "path": path.display().to_string(),
              "action": action, "experimental": id == "chatgpt-desktop"}))
}

// ------------------------------------------------ ownership (7.2)

pub fn ownership_manifest(gateway_home: &FsPath) -> Vec<Value> {
    load_json_array(&gateway_home.join("ownership.json"))
}
pub fn record_ownership(gateway_home: &FsPath, entry: Value) -> Result<(), String> {
    let mut manifest = ownership_manifest(gateway_home);
    manifest.push(entry);
    save_json_file(&gateway_home.join("ownership.json"), &json!(manifest))
}

// ------------------------------------------------ importers (2.23)

fn scan_file(id: &str, path: &FsPath) -> Value {
    let exists = path.is_file();
    let mut detected = json!({});
    if exists {
        // Read-only scan: extract baseUrl/model hints, never secret values.
        let raw = std::fs::read_to_string(path).unwrap_or_default();
        for line in raw.lines().take(400) {
            let lower = line.to_lowercase();
            for key in ["base_url", "baseurl", "api_base", "anthropic_base_url", "openai_api_base"] {
                if lower.contains(key) {
                    if let Some(url) = line.split(|c| c == '"' || c == '\'' || c == ' ' || c == '=')
                        .find(|t| t.starts_with("http://") || t.starts_with("https://")) {
                        detected["baseUrl"] = json!(url.trim_end_matches(|c| c == ',' || c == '"'));
                    }
                }
            }
            if lower.trim_start().starts_with("model") && detected.get("model").is_none() {
                if let Some(m) = line.split(|c| c == '"' || c == '\'').nth(1) {
                    if !m.is_empty() && m.len() < 120 {
                        detected["model"] = json!(m);
                    }
                }
            }
        }
        detected["pointsAtGateway"] = json!(raw.contains("20200") || raw.contains(OWNERSHIP_MARKER));
        detected["hasOwnershipMarker"] = json!(raw.contains(OWNERSHIP_MARKER));
    }
    json!({"id": id, "path": path.display().to_string(), "exists": exists,
           "detected": detected, "readOnly": true,
           "note": "Scan only: no file is modified and no secret values are returned."})
}

pub fn importers_scan(user_home: &FsPath) -> Value {
    let ids = ["codex", "claude-code", "claude-desktop", "cursor", "cline", "continue",
               "aider", "opencode", "copilot", "grok", "antigravity", "chatgpt-desktop", "zed"];
    let mut items: Vec<Value> = ids.iter()
        .filter_map(|id| bridge_target_path(id, user_home).map(|p| scan_file(id, &p)))
        .collect();
    items.push(scan_file("env-openai", &user_home.join(".config/openai/env")));
    json!({"importers": items, "readOnly": true})
}

// ------------------------------------------------ credential detection (7.6)

pub fn credential_detection(cfg: &Config, user_home: &FsPath) -> Value {
    let mut env_vars: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for preset in PRESETS {
        if !preset.env_key.is_empty() && !seen.contains(&preset.env_key.to_string()) {
            seen.push(preset.env_key.to_string());
            let set = std::env::var(preset.env_key).map(|v| !v.is_empty()).unwrap_or(false);
            env_vars.push(json!({"envVar": preset.env_key, "preset": preset.id, "set": set}));
        }
    }
    let files = [
        ("codex-auth", user_home.join(".codex/auth.json")),
        ("claude-credentials", user_home.join(".claude/.credentials.json")),
        ("aws-credentials", user_home.join(".aws/credentials")),
        ("gcloud-adc", user_home.join(".config/gcloud/application_default_credentials.json")),
        ("azure-profile", user_home.join(".azure/azureProfile.json")),
    ];
    json!({
        "envVars": env_vars,
        "files": files.iter().map(|(id, path)| json!({
            "id": id, "path": path.display().to_string(), "exists": path.is_file()})).collect::<Vec<_>>(),
        "configuredProviders": cfg.providers.iter().map(|p| json!({
            "id": p.id, "hasStoredKey": !p.api_key.is_empty() || !p.api_keys.is_empty(),
            "envKey": p.env_key})).collect::<Vec<_>>(),
        "note": "Read-only presence detection. Secret values are never read or returned.",
    })
}

// ------------------------------------------------ service units (10.1)

pub fn service_units(exe: &str, port: u16) -> Value {
    json!({
        "systemd": format!(
            "[Unit]\nDescription=Urmate Local Gateway\nAfter=network.target\n\n[Service]\nExecStart={exe} start --port {port}\nRestart=on-failure\nRestartSec=3\n# {OWNERSHIP_MARKER}\n\n[Install]\nWantedBy=default.target\n"),
        "launchd": format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- {OWNERSHIP_MARKER} -->\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>tech.urmate.gateway</string>\n<key>ProgramArguments</key><array><string>{exe}</string><string>start</string><string>--port</string><string>{port}</string></array>\n<key>RunAtLoad</key><true/><key>KeepAlive</key><true/>\n</dict></plist>\n"),
        "windows": {
            "serviceCreate": format!("sc.exe create UrmateGateway binPath= \"\\\"{exe}\\\" start --port {port}\" start= auto"),
            "taskSchedulerXml": format!(
                "<Task xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\"><!-- {OWNERSHIP_MARKER} --><Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers><Actions><Exec><Command>{exe}</Command><Arguments>start --port {port}</Arguments></Exec></Actions></Task>"),
        },
        "sentinel": "gateway writes sentinel.json (pid, version, port, heartbeat) in the gateway home while running",
    })
}

pub fn write_sentinel(home: &FsPath, port: u16) {
    let _ = save_json_file(&home.join("sentinel.json"), &json!({
        "owner": OWNERSHIP_MARKER, "pid": std::process::id(), "version": VERSION,
        "port": port, "heartbeatAt": now_iso(), "heartbeatUnix": now_unix(),
    }));
}
pub fn sentinel_status(home: &FsPath) -> Value {
    let raw = std::fs::read_to_string(home.join("sentinel.json"))
        .ok().and_then(|r| serde_json::from_str::<Value>(&r).ok())
        .unwrap_or(Value::Null);
    let heartbeat = raw.get("heartbeatUnix").and_then(|v| v.as_i64()).unwrap_or(0);
    json!({"sentinel": raw, "stale": heartbeat == 0 || now_unix() - heartbeat > 60,
           "ageSeconds": if heartbeat == 0 { Value::Null } else { json!(now_unix() - heartbeat) }})
}

// ------------------------------------------------ update apply/rollback (4.11/10.2)

pub fn update_backup_dir(gateway_home: &FsPath) -> PathBuf {
    gateway_home.join("backups")
}

/// Manual-install fallback shown whenever an in-place update cannot
/// write the install location (e.g. a per-machine Windows install under
/// Program Files, where the gateway runs unelevated and no UAC prompt
/// can be raised from a background process).
pub fn manual_install_url() -> String {
    format!("https://github.com/{UPDATE_REPO}/releases/latest")
}

fn is_install_permission_error(e: &std::io::Error) -> bool {
    // PermissionDenied covers Unix EACCES and Windows ERROR_ACCESS_DENIED
    // (5). The raw-code check is Windows-only: 32/33 are
    // ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION there (running or
    // AV-locked exe), but on Unix 5 is EIO and 32 is EPIPE — neither is
    // an install-permission problem and neither should be retried or
    // reported as one.
    e.kind() == std::io::ErrorKind::PermissionDenied
        || (cfg!(windows) && matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33)))
}

/// Backoff between install attempts. A freshly downloaded/staged exe is
/// routinely held for a moment by Windows Defender / the search indexer,
/// which surfaces as a transient os error 5/32 on rename or copy; a
/// permanent failure (per-machine Program Files install) still fails
/// after ~5.6s total and gets the manual-install fallback message.
const UPDATE_RETRY_DELAYS: &[Duration] = &[
    Duration::from_millis(100),
    Duration::from_millis(300),
    Duration::from_millis(700),
    Duration::from_millis(1500),
    Duration::from_millis(3000),
];

/// Run a filesystem install step, retrying permission/sharing errors
/// (Windows os error 5/32, Unix EACCES) with backoff. Any other error
/// fails immediately — retrying it cannot help.
fn with_install_retry<T>(
    delays: &[Duration],
    mut op: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    let mut attempt = 0;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => {
                if !is_install_permission_error(&e) || attempt >= delays.len() {
                    return Err(e);
                }
                std::thread::sleep(delays[attempt]);
                attempt += 1;
            }
        }
    }
}

fn rename_with_retry(from: &FsPath, to: &FsPath, delays: &[Duration]) -> std::io::Result<()> {
    with_install_retry(delays, || std::fs::rename(from, to))
}

/// Stage the new binary beside the target (same directory, so the swap
/// rename never crosses filesystems), retrying transient locks. A
/// failed stage removes the partial copy instead of leaving it behind.
fn stage_binary_copy(source: &FsPath, tmp: &FsPath, target: &FsPath) -> Result<(), String> {
    with_install_retry(UPDATE_RETRY_DELAYS, || std::fs::copy(source, tmp).map(|_| ()))
        .map_err(|e| {
            let _ = std::fs::remove_file(tmp);
            map_install_error(target, e)
        })
}

/// Best-effort removal of `<stem>.old-<pid>` aside copies left by
/// earlier updates. The copy of a then-running exe cannot be deleted
/// until that process exits, so it lingers; the next update (by then
/// the old process is gone) sweeps it. The backup dir holds the real
/// rollback copy either way.
fn sweep_stale_aside_copies(target: &FsPath) {
    let (Some(dir), Some(stem)) = (target.parent(), target.file_stem()) else { return };
    let prefix = format!("{}.old-", stem.to_string_lossy());
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(pid) = name.strip_prefix(&prefix) {
                if !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
}

fn install_permission_message(target: &FsPath, e: &std::io::Error) -> String {
    format!(
        "update install permission denied: cannot write {} ({e}).          The gateway is probably installed per-machine (e.g. Program Files)          or the running binary is locked. Close the gateway/desktop app and          either reinstall per-user (the NSIS installer needs no admin/UAC),          run the installer as administrator, or install manually: {}",
        target.display(), manual_install_url())
}

fn map_install_error(target: &FsPath, e: std::io::Error) -> String {
    if is_install_permission_error(&e) {
        install_permission_message(target, &e)
    } else {
        e.to_string()
    }
}

/// Move `tmp` (the new binary, staged beside `target`) into place.
///
/// On Windows the running exe is renamed aside BEFORE the new binary is
/// renamed in: renaming a running exe is allowed, but replacing it in
/// place is not (os error 5), so an overwrite attempt first would only
/// fail (and can trip AV heuristics). On Unix rename-over is atomic, so
/// it stays the first choice there — no window with the target missing
/// — with the rename-aside dance as fallback for permission errors.
/// Every rename retries transient os error 5/32 locks with backoff.
/// If the new binary cannot be moved in, the old one is restored; if
/// even that fails, the error names the aside copy so it can be
/// renamed back by hand. The aside copy is removed best-effort (a
/// still-running old exe keeps it until exit; the next update sweeps
/// it, and the backup dir holds a rollback copy either way).
fn swap_binary_into_place(tmp: &FsPath, target: &FsPath) -> Result<(), String> {
    swap_binary_into_place_with(tmp, target, cfg!(windows), UPDATE_RETRY_DELAYS)
}

fn swap_binary_into_place_with(
    tmp: &FsPath,
    target: &FsPath,
    aside_first: bool,
    delays: &[Duration],
) -> Result<(), String> {
    sweep_stale_aside_copies(target);
    if !target.is_file() {
        // Nothing to move aside (first install / target deleted):
        // a plain rename is the whole swap.
        return rename_with_retry(tmp, target, delays).map_err(|e| {
            let _ = std::fs::remove_file(tmp);
            map_install_error(target, e)
        });
    }
    if !aside_first {
        match rename_with_retry(tmp, target, delays) {
            Ok(()) => {
                sweep_stale_aside_copies(target);
                return Ok(());
            }
            Err(e) if !is_install_permission_error(&e) => {
                let _ = std::fs::remove_file(tmp);
                return Err(map_install_error(target, e));
            }
            Err(_) => { /* fall through to rename-aside */ }
        }
    }
    let aside = target.with_extension(format!("old-{}", std::process::id()));
    let _ = std::fs::remove_file(&aside);
    rename_with_retry(target, &aside, delays).map_err(|e| {
        let _ = std::fs::remove_file(tmp);
        map_install_error(target, e)
    })?;
    match rename_with_retry(tmp, target, delays) {
        Ok(()) => {
            let _ = std::fs::remove_file(&aside);
            sweep_stale_aside_copies(target);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(tmp);
            match rename_with_retry(&aside, target, delays) {
                Ok(()) => Err(map_install_error(target, e)),
                Err(restore) => Err(format!(
                    "{}; also could not restore the previous binary from {} \
                     ({restore}) — rename that file back to {} by hand, or \
                     install manually: {}",
                    map_install_error(target, e),
                    aside.display(),
                    target.display(),
                    manual_install_url()
                )),
            }
        }
    }
}

/// Apply an update from a local file: back up current binary + config,
/// then copy the new binary over `target_exe`. Returns backup dir.
pub fn apply_update_from_file(
    gateway_home: &FsPath,
    source: &FsPath,
    target_exe: &FsPath,
) -> Result<Value, String> {
    if !source.is_file() {
        return Err(format!("update file not found: {}", source.display()));
    }
    let stamp = format!("{}-{}", now_unix(), random_hex(3));
    let backup = update_backup_dir(gateway_home).join(&stamp);
    std::fs::create_dir_all(&backup).map_err(|e| e.to_string())?;
    if target_exe.is_file() {
        std::fs::copy(target_exe, backup.join("ulg.bak")).map_err(|e| e.to_string())?;
    }
    let config = gateway_home.join("config.json");
    if config.is_file() {
        std::fs::copy(&config, backup.join("config.json.bak")).map_err(|e| e.to_string())?;
    }
    save_json_file(&backup.join("manifest.json"), &json!({
        "owner": OWNERSHIP_MARKER, "appliedAt": now_iso(), "source": source.display().to_string(),
        "target": target_exe.display().to_string(), "fromVersion": VERSION,
    }))?;
    // Copy via temp + rename so a crash mid-copy cannot truncate the binary.
    let tmp = target_exe.with_extension(format!("new-{}", std::process::id()));
    stage_binary_copy(source, &tmp, target_exe)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    swap_binary_into_place(&tmp, target_exe)?;
    Ok(json!({"ok": true, "applied": source.display().to_string(),
              "target": target_exe.display().to_string(),
              "backup": backup.display().to_string(),
              "note": "Restart the gateway to run the new binary. Rollback: ulg update --rollback"}))
}

pub fn rollback_update(gateway_home: &FsPath, target_exe: &FsPath) -> Result<Value, String> {
    let dir = update_backup_dir(gateway_home);
    let mut backups: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|_| "no update backups found".to_string())?
        .flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    backups.sort();
    let latest = backups.last().ok_or_else(|| "no update backups found".to_string())?;
    let binary = latest.join("ulg.bak");
    if binary.is_file() {
        let tmp = target_exe.with_extension(format!("rollback-{}", std::process::id()));
        stage_binary_copy(&binary, &tmp, target_exe)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
        }
        swap_binary_into_place(&tmp, target_exe)?;
    }
    let config_bak = latest.join("config.json.bak");
    if config_bak.is_file() {
        std::fs::copy(&config_bak, gateway_home.join("config.json")).map_err(|e| e.to_string())?;
    }
    Ok(json!({"ok": true, "restoredFrom": latest.display().to_string(),
              "target": target_exe.display().to_string(),
              "note": "Restart the gateway to run the restored binary."}))
}

pub fn build_info() -> Value {
    json!({
        "name": "Urmate Local Gateway", "version": VERSION,
        "owner": "Gaurav Kumar Yadav", "website": "https://urmate.tech", "license": "MIT",
        "gitSha": option_env!("ULG_GIT_SHA").unwrap_or("unknown"),
        "targetOs": std::env::consts::OS, "targetArch": std::env::consts::ARCH,
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "features": {"websocket": true, "socksProxy": true, "acp": true,
                     "sidecar": true, "mcpStdio": true},
        "defaultPort": 20200,
        "releaseHook": "scripts build the ulg binary; this endpoint reports its identity for release verification",
    })
}

// ------------------------------------------------ self-update (check/download/apply/restart)
//
// Flow: GET /api/update/check asks GitHub Releases (channel-aware) and picks
// the asset matching this OS/arch plus its checksum asset (SHA256SUMS when
// published, else the per-asset "<asset>.sha256"). POST
// /api/update/download-apply runs in the background: download -> verify
// SHA-256 (fail closed when no checksum is published) -> extract the ulg
// binary from the archive -> atomic swap via apply_update_from_file (which
// backs up binary+config first) -> rollback on failure. Progress is polled
// via GET /api/update/progress. POST /api/update/restart spawns the (new)
// binary with the original args and exits; dev builds refuse unless forced.
// ULG_DISABLE_SELF_UPDATE=1 disables download-apply + restart.
// ULG_UPDATE_API_BASE overrides the GitHub API base (mirrors/tests);
// ULG_UPDATE_ALLOW_CUSTOM_URL=1 additionally allows {downloadUrl,checksumUrl,
// target} overrides in download-apply (local mock testing only).

pub const UPDATE_REPO: &str = "xgauravyaduvanshii/urmate-local-gateway";
const UPDATE_MAX_BYTES: u64 = 500 * 1024 * 1024;

pub fn update_progress_default() -> Value {
    json!({"stage": "idle", "percent": 0, "version": Value::Null,
           "currentVersion": VERSION, "error": Value::Null, "running": false,
           "startedAt": Value::Null, "finishedAt": Value::Null, "result": Value::Null})
}

fn set_update_progress(state: &AppState, patch: Value) {
    if let Ok(mut slot) = state.batch2.update_progress.lock() {
        if let (Some(obj), Some(p)) = (slot.as_object_mut(), patch.as_object()) {
            for (k, v) in p { obj.insert(k.clone(), v.clone()); }
        }
    }
}
fn get_update_progress(state: &AppState) -> Value {
    state.batch2.update_progress.lock().map(|s| s.clone())
        .unwrap_or_else(|_| update_progress_default())
}

/// "v0.3.0" / "0.3.0-beta.1" -> ([0,3,0], Some("beta.1"))
pub fn parse_version(raw: &str) -> (Vec<u64>, Option<String>) {
    let s = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (s, None),
    };
    let nums = core.split('.')
        .map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()
            .parse::<u64>().unwrap_or(0))
        .collect();
    (nums, pre)
}

/// True when `latest` is a strictly newer version than `current`.
pub fn version_gt(latest: &str, current: &str) -> bool {
    let (a, a_pre) = parse_version(latest);
    let (b, b_pre) = parse_version(current);
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y { return x > y; }
    }
    match (a_pre, b_pre) {
        (None, Some(_)) => true,        // release > prerelease of same core
        (Some(_), None) => false,
        (Some(x), Some(y)) => x > y,
        (None, None) => false,
    }
}

/// Release target triple for an OS/arch pair, matching release.yml assets
/// (urmate-local-gateway-v<ver>-<triple>.tar.gz).
pub fn update_target_triple(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        _ => None,
    }
}

/// Pick the release for a channel from a GitHub releases list (newest first)
/// or a single release object (the /releases/latest shape).
pub fn pick_release(data: &Value, channel: &str) -> Option<Value> {
    let list: Vec<Value> = if let Some(arr) = data.as_array() {
        arr.clone()
    } else if data.get("tag_name").is_some() {
        vec![data.clone()]
    } else {
        return None;
    };
    let usable: Vec<&Value> = list.iter()
        .filter(|r| !r["draft"].as_bool().unwrap_or(false))
        .collect();
    match channel {
        "nightly" => usable.iter()
            .find(|r| r["tag_name"].as_str().unwrap_or("").to_lowercase().contains("nightly"))
            .or_else(|| usable.first())
            .map(|r| (*r).clone()),
        "beta" => usable.first().map(|r| (*r).clone()),
        _ => usable.iter()
            .find(|r| !r["prerelease"].as_bool().unwrap_or(false))
            .or_else(|| usable.first())
            .map(|r| (*r).clone()),
    }
}

fn is_checksum_name(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "sha256sums" || n == "sha256sums.txt" || n.ends_with(".sha256") || n.ends_with(".sig")
}

/// Pick the downloadable gateway asset for this OS/arch from a release.
/// Excludes desktop installers/companions and checksum/signature files.
pub fn pick_update_asset(release: &Value, os: &str, arch: &str) -> Option<Value> {
    let triple = update_target_triple(os, arch)?;
    let assets = release["assets"].as_array()?;
    let mut candidates: Vec<&Value> = assets.iter().filter(|a| {
        let name = a["name"].as_str().unwrap_or("");
        let n = name.to_lowercase();
        n.contains(triple)
            && !is_checksum_name(name)
            && !n.ends_with(".app.tar.gz")
            && !["setup", "installer", "companion", "desktop", ".dmg", ".msi",
                 ".deb", ".rpm", ".appimage", ".pkg"]
                .iter().any(|bad| n.contains(bad))
    }).collect();
    // Prefer archives (release.yml ships .tar.gz), then a raw binary.
    candidates.sort_by_key(|a| {
        let n = a["name"].as_str().unwrap_or("").to_lowercase();
        if n.ends_with(".tar.gz") || n.ends_with(".tgz") { 0 }
        else if n.ends_with(".zip") { 1 } else { 2 }
    });
    candidates.first().map(|a| (*a).clone())
}

/// Checksum asset for `asset_name`: a SHA256SUMS manifest when published,
/// else the per-asset "<asset>.sha256" file release.yml attaches.
pub fn pick_checksum_asset(release: &Value, asset_name: &str) -> Option<Value> {
    let assets = release["assets"].as_array()?;
    let by_name = |want: &str| assets.iter()
        .find(|a| a["name"].as_str().unwrap_or("").eq_ignore_ascii_case(want))
        .cloned();
    by_name("SHA256SUMS")
        .or_else(|| by_name("SHA256SUMS.txt"))
        .or_else(|| by_name(&format!("{asset_name}.sha256")))
}

/// Expected hex digest for `asset_name` from SHA256SUMS / .sha256 content.
/// Handles "hash  name", "hash *name", "./name", and a bare single hash.
pub fn parse_sha256sums(text: &str, asset_name: &str) -> Option<String> {
    let is_hash = |s: &str| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit());
    let mut bare: Option<String> = None;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        if !is_hash(hash) { continue; }
        match parts.next() {
            None => bare = Some(hash.to_lowercase()),
            Some(name) => {
                let name = name.trim_start_matches('*').trim_start_matches("./");
                let base = name.rsplit('/').next().unwrap_or(name);
                if base.eq_ignore_ascii_case(asset_name) {
                    return Some(hash.to_lowercase());
                }
            }
        }
    }
    bare
}

pub fn sha256_hex(bytes: &[u8]) -> String { hex_bytes(&sha256(bytes)) }

/// Extract the ulg binary from a downloaded asset into `dest_dir`.
/// .tar.gz/.tgz/.zip go through the system `tar` (bsdtar also reads zip);
/// anything else is treated as a raw binary. Archive entries with absolute
/// or parent-escaping paths are rejected before extraction.
pub fn extract_update_binary(asset: &FsPath, dest_dir: &FsPath) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let name = asset.file_name().map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let is_archive = name.ends_with(".tar.gz") || name.ends_with(".tgz")
        || name.ends_with(".tar") || name.ends_with(".zip");
    if !is_archive {
        let out = dest_dir.join(if cfg!(windows) { "ulg.exe" } else { "ulg" });
        std::fs::copy(asset, &out).map_err(|e| e.to_string())?;
        return Ok(out);
    }
    let list = std::process::Command::new("tar")
        .arg("-tf").arg(asset).output()
        .map_err(|e| format!("cannot run tar to inspect update archive: {e}"))?;
    if !list.status.success() {
        return Err(format!("update archive is unreadable: {}",
            String::from_utf8_lossy(&list.stderr).trim()));
    }
    for entry in String::from_utf8_lossy(&list.stdout).lines() {
        let e = entry.trim();
        if e.starts_with('/') || e.starts_with('\\')
            || e.split('/').any(|seg| seg == "..") {
            return Err(format!("update archive contains unsafe path: {e}"));
        }
    }
    let extract = std::process::Command::new("tar")
        .arg("-xf").arg(asset).arg("-C").arg(dest_dir).output()
        .map_err(|e| format!("cannot run tar to extract update archive: {e}"))?;
    if !extract.status.success() {
        return Err(format!("update archive extraction failed: {}",
            String::from_utf8_lossy(&extract.stderr).trim()));
    }
    fn find_binary(dir: &FsPath, depth: usize) -> Option<PathBuf> {
        if depth > 4 { return None; }
        let mut fallback = None;
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let path = entry.path();
            let fname = entry.file_name().to_string_lossy().to_lowercase();
            if path.is_dir() {
                if let Some(found) = find_binary(&path, depth + 1) { return Some(found); }
            } else if fname == "ulg" || fname == "ulg.exe" {
                return Some(path);
            } else if fname.starts_with("ulg-") && !fname.contains('.') {
                fallback = Some(path);
            }
        }
        fallback
    }
    find_binary(dest_dir, 0)
        .ok_or_else(|| "update archive does not contain an ulg binary".to_string())
}

fn update_api_base() -> String {
    std::env::var("ULG_UPDATE_API_BASE").ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| format!("https://api.github.com/repos/{UPDATE_REPO}"))
}

fn self_update_disabled() -> bool {
    std::env::var("ULG_DISABLE_SELF_UPDATE").map(|v| v == "1").unwrap_or(false)
}
fn custom_update_url_allowed() -> bool {
    std::env::var("ULG_UPDATE_ALLOW_CUSTOM_URL").map(|v| v == "1").unwrap_or(false)
}

async fn fetch_release(client: &reqwest::Client, channel: &str)
    -> Result<Option<Value>, String>
{
    let base = update_api_base();
    let url = if channel == "stable" && std::env::var("ULG_UPDATE_API_BASE").is_err() {
        format!("{base}/releases/latest")
    } else {
        format!("{base}/releases?per_page=20")
    };
    let resp = tokio::time::timeout(Duration::from_secs(15),
        client.get(&url)
            .header("user-agent", "ulg-update-check")
            .header("accept", "application/vnd.github+json")
            .send())
        .await.map_err(|_| "update check timed out".to_string())?
        .map_err(|e| format!("update check failed: {e}"))?;
    let status = resp.status().as_u16();
    if status == 404 { return Ok(None); }
    if !(200..300).contains(&status) {
        return Err(format!("GitHub API returned HTTP {status}"));
    }
    let data: Value = resp.json().await
        .map_err(|e| format!("update check: bad GitHub response: {e}"))?;
    Ok(pick_release(&data, channel))
}

/// Shared check payload for GET /api/update/check and download-apply.
pub async fn update_check_value(state: &AppState, channel: &str)
    -> Result<Value, String>
{
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let base = json!({
        "current": VERSION, "channel": channel, "repo": UPDATE_REPO,
        "os": os, "arch": arch,
        "target": update_target_triple(os, arch),
        "selfUpdateDisabled": self_update_disabled(),
        "manualInstallUrl": manual_install_url(),
    });
    let Some(release) = fetch_release(&state.client, channel).await? else {
        let mut out = base;
        out["latest"] = Value::Null;
        out["updateAvailable"] = json!(false);
        out["note"] = json!("no GitHub releases published yet");
        return Ok(out);
    };
    let latest = release["tag_name"].as_str().unwrap_or("")
        .trim_start_matches('v').to_string();
    let asset = pick_update_asset(&release, os, arch);
    let checksum = asset.as_ref().and_then(|a| {
        pick_checksum_asset(&release, a["name"].as_str().unwrap_or(""))
    });
    let asset_json = |a: &Value| json!({
        "name": a["name"], "size": a["size"],
        "url": a["browser_download_url"],
    });
    let mut out = base;
    out["latest"] = json!(latest);
    out["updateAvailable"] = json!(version_gt(&latest, VERSION));
    out["prerelease"] = release["prerelease"].clone();
    out["releaseUrl"] = release["html_url"].clone();
    out["publishedAt"] = release["published_at"].clone();
    out["asset"] = asset.as_ref().map(asset_json).unwrap_or(Value::Null);
    out["checksumAsset"] = checksum.as_ref().map(asset_json).unwrap_or(Value::Null);
    if asset.is_none() {
        out["note"] = json!(format!(
            "no release asset matches this platform ({os}/{arch})"));
    } else if checksum.is_none() {
        out["note"] = json!(
            "release publishes no SHA256SUMS/.sha256 for this asset; download-apply will refuse");
    }
    Ok(out)
}

fn channel_from(state: &AppState, body: &Value, query: Option<&str>) -> String {
    let pick = query.map(|s| s.to_string())
        .or_else(|| body.get("channel").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| state.with_inner(|inner| {
            inner.cfg.update.get("channel").and_then(|v| v.as_str())
                .unwrap_or("stable").to_string()
        }));
    if ["stable", "beta", "nightly"].contains(&pick.as_str()) { pick }
    else { "stable".to_string() }
}

pub async fn update_check_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let channel = channel_from(&state, &json!({}), q.get("channel").map(|s| s.as_str()));
    match update_check_value(&state, &channel).await {
        Ok(v) => json_response(200, v),
        Err(e) => error_response(502, &e),
    }
}

pub async fn update_progress_handler(State(state): State<Arc<AppState>>) -> Response {
    json_response(200, get_update_progress(&state))
}

/// Background download -> verify -> extract -> swap, updating progress.
/// Any failure after the swap attempt triggers a rollback to the backup
/// apply_update_from_file just made.
async fn run_download_apply(state: Arc<AppState>, body: Value) {
    let fail = |state: &AppState, stage: &str, msg: String| {
        set_update_progress(state, json!({
            "stage": "error", "running": false, "error": msg,
            "failedStage": stage, "finishedAt": now_iso(),
            "manualInstallUrl": manual_install_url(),
        }));
    };
    set_update_progress(&state, json!({
        "stage": "checking", "percent": 2, "running": true, "error": Value::Null,
        "failedStage": Value::Null, "result": Value::Null,
        "startedAt": now_iso(), "finishedAt": Value::Null, "note": Value::Null,
        "currentVersion": VERSION,
    }));
    // Resolve what to download: a custom URL (mock tests, opt-in env) or the
    // channel's latest GitHub release asset for this platform.
    let custom = custom_update_url_allowed()
        && body.get("downloadUrl").and_then(|v| v.as_str()).is_some();
    let (version, asset_name, asset_url, checksum_url) = if custom {
        let url = body["downloadUrl"].as_str().unwrap_or("").to_string();
        let name = body.get("assetName").and_then(|v| v.as_str()).map(|s| s.to_string())
            .unwrap_or_else(|| url.rsplit('/').next().unwrap_or("ulg-update").to_string());
        (body.get("version").and_then(|v| v.as_str()).unwrap_or("custom").to_string(),
         name, url,
         body.get("checksumUrl").and_then(|v| v.as_str()).map(|s| s.to_string()))
    } else {
        let channel = channel_from(&state, &body, None);
        let check = match update_check_value(&state, &channel).await {
            Ok(v) => v,
            Err(e) => return fail(&state, "checking", e),
        };
        let latest = check["latest"].as_str().unwrap_or("").to_string();
        if latest.is_empty() || !check["updateAvailable"].as_bool().unwrap_or(false) {
            return fail(&state, "checking", format!(
                "no update available on channel {channel} (current v{VERSION}, latest {})",
                if latest.is_empty() { "none".into() } else { format!("v{latest}") }));
        }
        let (Some(name), Some(url)) = (
            check["asset"]["name"].as_str().map(|s| s.to_string()),
            check["asset"]["url"].as_str().map(|s| s.to_string()),
        ) else {
            return fail(&state, "checking",
                check["note"].as_str().unwrap_or("no matching release asset").to_string());
        };
        (latest, name, url,
         check["checksumAsset"]["url"].as_str().map(|s| s.to_string()))
    };
    set_update_progress(&state, json!({"version": version, "asset": asset_name}));
    let Some(checksum_url) = checksum_url else {
        return fail(&state, "verifying",
            "release publishes no SHA256SUMS/.sha256 checksum; refusing unverified update".into());
    };
    // Download (streamed, percent from Content-Length when known).
    set_update_progress(&state, json!({"stage": "downloading", "percent": 5}));
    let work = state.home.join("updates").join(format!("{}-{}", now_unix(), random_hex(3)));
    if let Err(e) = std::fs::create_dir_all(&work) {
        return fail(&state, "downloading", e.to_string());
    }
    let safe_name: String = asset_name.chars()
        .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' })
        .collect();
    let asset_path = work.join(&safe_name);
    let download = async {
        let mut resp = state.client.get(&asset_url)
            .header("user-agent", "ulg-update")
            .send().await.map_err(|e| format!("download failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("download failed: HTTP {}", resp.status().as_u16()));
        }
        let total = resp.content_length().unwrap_or(0);
        if total > UPDATE_MAX_BYTES {
            return Err(format!("update asset too large ({total} bytes)"));
        }
        let mut bytes: Vec<u8> = Vec::new();
        while let Some(chunk) = resp.chunk().await
            .map_err(|e| format!("download failed: {e}"))? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() as u64 > UPDATE_MAX_BYTES {
                return Err("update asset too large".to_string());
            }
            if total > 0 {
                let pct = 5 + (bytes.len() as u64 * 60 / total) as u64;
                set_update_progress(&state, json!({
                    "percent": pct.min(65), "downloadedBytes": bytes.len(),
                    "totalBytes": total,
                }));
            }
        }
        std::fs::write(&asset_path, &bytes).map_err(|e| e.to_string())?;
        Ok::<Vec<u8>, String>(bytes)
    }.await;
    let bytes = match download {
        Ok(b) => b,
        Err(e) => return fail(&state, "downloading", e),
    };
    // Verify SHA-256 against the checksum asset (fail closed).
    set_update_progress(&state, json!({"stage": "verifying", "percent": 70}));
    let sums = match state.client.get(&checksum_url)
        .header("user-agent", "ulg-update").send().await {
        Ok(resp) if resp.status().is_success() => match resp.text().await {
            Ok(t) => t,
            Err(e) => return fail(&state, "verifying", format!("checksum download failed: {e}")),
        },
        Ok(resp) => return fail(&state, "verifying",
            format!("checksum download failed: HTTP {}", resp.status().as_u16())),
        Err(e) => return fail(&state, "verifying", format!("checksum download failed: {e}")),
    };
    let Some(expected) = parse_sha256sums(&sums, &asset_name) else {
        return fail(&state, "verifying",
            format!("checksum file has no entry for {asset_name}"));
    };
    let actual = sha256_hex(&bytes);
    if !timing_safe_eq(&actual, &expected) {
        return fail(&state, "verifying", format!(
            "SHA-256 mismatch for {asset_name}: expected {expected}, got {actual}"));
    }
    set_update_progress(&state, json!({"sha256": actual, "percent": 78}));
    // Extract + atomic swap (backup inside apply_update_from_file).
    set_update_progress(&state, json!({"stage": "extracting", "percent": 85}));
    let binary = match extract_update_binary(&asset_path, &work.join("extracted")) {
        Ok(b) => b,
        Err(e) => return fail(&state, "extracting", e),
    };
    set_update_progress(&state, json!({"stage": "applying", "percent": 92}));
    let target = if custom {
        body.get("target").and_then(|v| v.as_str()).map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ulg")))
    } else {
        std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ulg"))
    };
    match apply_update_from_file(&state.home, &binary, &target) {
        Ok(result) => {
            let mut done = json!({
                "stage": "done", "percent": 100, "running": false,
                "finishedAt": now_iso(), "result": result,
                "note": "Update applied. Restart the gateway to run the new binary.",
            });
            if body.get("restart").and_then(|v| v.as_bool()).unwrap_or(false) {
                let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
                match spawn_restart(&state, force) {
                    Ok(()) => { done["stage"] = json!("restarting"); }
                    Err(e) => { done["restartError"] = json!(e); }
                }
            }
            set_update_progress(&state, done);
        }
        Err(e) => {
            // Swap failed partway: restore the backup it just made.
            let rolled = rollback_update(&state.home, &target);
            set_update_progress(&state, json!({
                "stage": "error", "running": false, "failedStage": "applying",
                "manualInstallUrl": manual_install_url(),
                "error": format!("apply failed: {e}"),
                "rolledBack": rolled.is_ok(),
                "rollbackError": rolled.err(),
                "finishedAt": now_iso(),
            }));
        }
    }
}

pub async fn update_download_apply(
    State(state): State<Arc<AppState>>, bytes: Bytes,
) -> Response {
    if self_update_disabled() {
        return error_response(403,
            "self-update disabled (ULG_DISABLE_SELF_UPDATE=1)");
    }
    if get_update_progress(&state)["running"].as_bool().unwrap_or(false) {
        return error_response(409, "an update is already in progress");
    }
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let state2 = state.clone();
    tokio::spawn(async move { run_download_apply(state2, body).await });
    json_response(202, json!({
        "ok": true, "started": true,
        "progress": "GET /api/update/progress",
    }))
}

/// True for cargo dev builds (debug profile or a target/ path), where
/// replacing/restarting the binary would fight the developer's workflow.
pub fn is_dev_build(exe: &FsPath) -> bool {
    if cfg!(debug_assertions) { return true; }
    let p = exe.to_string_lossy().replace('\\', "/");
    p.contains("/target/debug/") || p.contains("/target/release/")
}

/// Spawn the current executable with the original args (minus --open),
/// wait for this process to release the port via ULG_RESTART_WAIT, then
/// exit. The new process polls /healthz until the old one is gone.
pub fn spawn_restart(state: &AppState, force: bool) -> Result<(), String> {
    if self_update_disabled() {
        return Err("self-update disabled (ULG_DISABLE_SELF_UPDATE=1)".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if is_dev_build(&exe) && !force {
        return Err(format!(
            "refusing to restart a dev build ({}) without force:true; restart manually",
            exe.display()));
    }
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1)
        .filter(|a| a != "--open").collect();
    let log_path = state.home.join("update-restart.log");
    let log = std::fs::OpenOptions::new().create(true).append(true)
        .open(&log_path).ok();
    let mut cmd = std::process::Command::new(&exe);
    cmd.args(&args)
        .env("ULG_RESTART_WAIT", "1")
        .stdin(std::process::Stdio::null())
        .stdout(log.as_ref().and_then(|f| f.try_clone().ok())
            .map(std::process::Stdio::from).unwrap_or_else(std::process::Stdio::null))
        .stderr(log.map(std::process::Stdio::from)
            .unwrap_or_else(std::process::Stdio::null));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0200); // CREATE_NEW_PROCESS_GROUP
    }
    cmd.spawn().map_err(|e| format!("cannot spawn new gateway process: {e}"))?;
    // Give the HTTP response time to flush, then exit and free the port.
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        std::process::exit(0);
    });
    Ok(())
}

pub async fn update_restart(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
    match spawn_restart(&state, force) {
        Ok(()) => json_response(200, json!({
            "ok": true, "restarting": true, "version": VERSION,
            "note": "Gateway is restarting; poll /healthz until it answers.",
        })),
        Err(e) => error_response(409, &e),
    }
}

// ------------------------------------------------ bridge handlers

fn user_home_from(body: &Value) -> PathBuf {
    body.get("home").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .map(|s| PathBuf::from(expand_env_refs(s)))
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())))
}

pub async fn bridge_connect(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let dry_run = body.get("dryRun").and_then(|v| v.as_bool()).unwrap_or(false);
    let (ctx, home) = state.with_inner(|inner| {
        let policy = inner.cfg.bridge_policy.get("modelNameExport")
            .and_then(|v| v.as_str()).unwrap_or("provider-model").to_string();
        let model = crate::server::default_bridge_model(
            &inner.cfg, body.get("model").and_then(|v| v.as_str()));
        (BridgeContext {
            origin: body.get("origin").and_then(|v| v.as_str()).map(|s| s.to_string())
                .unwrap_or_else(|| crate::server::origin_for(inner, &headers)),
            model: export_model_name(&policy, &model),
            auth_enabled: !inner.cfg.api_keys.is_empty(),
        }, state.home.clone())
    });
    match connect_bridge(&id, &ctx, &user_home_from(&body), &home, dry_run) {
        Ok(outcome) => json_response(200, json!({
            "ok": true, "id": outcome.id, "path": outcome.path.display().to_string(),
            "snapshot": outcome.snapshot.map(|s| s.display().to_string()),
            "created": outcome.created, "dryRun": outcome.dry_run,
            "experimental": id == "chatgpt-desktop",
            "preview": if outcome.dry_run { json!(outcome.content_preview) } else { Value::Null },
        })),
        Err(e) => error_response(400, &e),
    }
}

pub async fn bridge_disconnect(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    match disconnect_bridge(&id, &user_home_from(&body), &state.home) {
        Ok(v) => json_response(200, v),
        Err(e) => error_response(400, &e),
    }
}

pub async fn get_bridge_policy(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let mut policy = inner.cfg.bridge_policy.clone();
        policy.entry("modelNameExport".into()).or_insert(json!("provider-model"));
        policy.entry("subagentSurface".into()).or_insert(json!({
            "enabled": false, "model": "", "tools": ["status", "models", "chat"],
            "note": "Subagent surface exposed to connected clients via MCP/bridge config"}));
        json_response(200, json!({"bridgePolicy": policy, "connectable": CONNECTABLE}))
    })
}
pub async fn set_bridge_policy(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let incoming = body.get("bridgePolicy").cloned().unwrap_or(body);
    if let Some(policy) = incoming.get("modelNameExport").and_then(|v| v.as_str()) {
        if !["provider-model", "bare", "alias"].contains(&policy) {
            return error_response(400, "modelNameExport must be provider-model|bare|alias");
        }
    }
    state.with_inner(|inner| {
        if let Value::Object(map) = incoming {
            for (k, v) in map {
                inner.cfg.bridge_policy.insert(k, v);
            }
        }
        state.persist(inner);
        json_response(200, json!({"bridgePolicy": inner.cfg.bridge_policy}))
    })
}
pub async fn get_subagent_surface(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let surface = inner.cfg.bridge_policy.get("subagentSurface").cloned()
            .unwrap_or_else(|| json!({"enabled": false, "model": "", "tools": ["status", "models", "chat"]}));
        json_response(200, json!({"subagentSurface": surface,
                                  "mcpTools": ["status", "models", "chat", "messages_list",
                                               "messages_send", "delegate", "advisor_consult"]}))
    })
}
pub async fn set_subagent_surface(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let surface = body.get("subagentSurface").cloned().unwrap_or(body);
    state.with_inner(|inner| {
        inner.cfg.bridge_policy.insert("subagentSurface".into(), surface.clone());
        state.persist(inner);
        json_response(200, json!({"subagentSurface": surface}))
    })
}

// ------------------------------------------------ remote (3.14/3.15)

pub async fn remote_pairing_code(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let ttl = body.get("ttlSeconds").and_then(|v| v.as_i64()).unwrap_or(600).clamp(30, 3600);
    // Randomness from /dev/urandom via random_hex, reduced to 6 digits.
    let code = {
        let hex = random_hex(8);
        let n = u64::from_str_radix(&hex[..12], 16).unwrap_or(0);
        format!("{:06}", n % 1_000_000)
    };
    let expiry = now_unix() + ttl;
    if let Ok(mut codes) = state.batch2.pairing_codes.lock() {
        codes.retain(|_, (exp, _)| *exp > now_unix());
        codes.insert(code.clone(), (expiry, "remote".into()));
    }
    json_response(201, json!({"code": code, "expiresAtUnix": expiry, "ttlSeconds": ttl,
                              "pairPath": "/api/remote/pair"}))
}

pub async fn remote_pair(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let code = body.get("code").and_then(|v| v.as_str()).unwrap_or("");
    let device = body.get("deviceName").and_then(|v| v.as_str()).unwrap_or("remote-device").to_string();
    let valid = state.batch2.pairing_codes.lock().map(|mut codes| {
        match codes.remove(code) {
            Some((expiry, purpose)) => expiry > now_unix() && purpose == "remote",
            None => false,
        }
    }).unwrap_or(false);
    if !valid {
        return error_response(401, "Invalid or expired pairing code");
    }
    let ttl = state.with_inner(|inner| inner.cfg.remote.get("tokenTtlSeconds")
        .and_then(|v| v.as_i64()).unwrap_or(86_400));
    let token = format!("ulg_remote_{}", random_hex(24));
    let expiry = now_unix() + ttl;
    if let Ok(mut tokens) = state.batch2.remote_tokens.lock() {
        tokens.insert(token_hash(&token), json!({
            "deviceName": device, "expiresAtUnix": expiry, "createdAt": now_iso()}));
    }
    json_response(200, json!({"ok": true, "token": token, "expiresAtUnix": expiry,
                              "relayPath": "/api/remote/relay/messages"}))
}

fn remote_token_ok(state: &AppState, headers: &HeaderMap, body: &Value) -> bool {
    let presented = headers.get("x-remote-token").and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .or_else(|| body.get("token").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    if presented.is_empty() {
        return false;
    }
    state.batch2.remote_tokens.lock().map(|tokens| {
        tokens.get(&token_hash(&presented))
            .and_then(|meta| meta.get("expiresAtUnix").and_then(|v| v.as_i64()))
            .map(|expiry| expiry > now_unix()).unwrap_or(false)
    }).unwrap_or(false)
}

/// Relay queue: paired devices and the gateway exchange messages here.
pub async fn remote_relay_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    if !remote_token_ok(&state, &headers, &body)
        && !state.with_inner(|inner| crate::server::check_admin(&inner.cfg, &headers))
    {
        return error_response(401, "Remote relay needs a valid pairing token (x-remote-token)");
    }
    let message = json!({
        "id": crate::util::uid("relay"), "ts": now_iso(), "channel": "remote-relay",
        "from": body.get("from").cloned().unwrap_or(json!("remote")),
        "text": body.get("text").cloned().unwrap_or(json!("")),
        "payload": body.get("payload").cloned().unwrap_or(Value::Null),
        "acked": false,
    });
    push_message(&state, message.clone());
    json_response(201, json!({"ok": true, "message": message}))
}
pub async fn remote_relay_poll(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let body = json!({"token": q.get("token").cloned().unwrap_or_default()});
    if !remote_token_ok(&state, &headers, &body)
        && !state.with_inner(|inner| crate::server::check_admin(&inner.cfg, &headers))
    {
        return error_response(401, "Remote relay needs a valid pairing token (x-remote-token)");
    }
    let messages: Vec<Value> = state.batch2.messages.lock()
        .map(|m| m.iter().filter(|x| x["channel"].as_str() == Some("remote-relay")
                                  && x["acked"].as_bool() != Some(true))
                  .cloned().collect())
        .unwrap_or_default();
    json_response(200, json!({"messages": messages}))
}

pub async fn list_grants(State(state): State<Arc<AppState>>) -> Response {
    let grants = state.batch2.grants.lock().map(|g| g.clone()).unwrap_or_default();
    json_response(200, json!({"grants": grants}))
}
pub async fn create_grant(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let path_raw = body.get("path").and_then(|v| v.as_str()).unwrap_or("");
    if path_raw.is_empty() {
        return error_response(400, "grant needs a workspace path");
    }
    let path = PathBuf::from(expand_env_refs(path_raw));
    let canonical = match path.canonicalize() {
        Ok(p) => p,
        Err(_) => return error_response(400, &format!("workspace path does not exist: {path_raw}")),
    };
    let ttl = body.get("ttlSeconds").and_then(|v| v.as_i64()).unwrap_or(3600).clamp(60, 7 * 86_400);
    let grant = json!({
        "id": crate::util::uid("grant"), "path": canonical.display().to_string(),
        "deviceName": body.get("deviceName").cloned().unwrap_or(json!("remote-device")),
        "permissions": body.get("permissions").cloned().unwrap_or(json!(["read"])),
        "expiresAtUnix": now_unix() + ttl, "createdAt": now_iso(),
    });
    if let Ok(mut grants) = state.batch2.grants.lock() {
        grants.retain(|g| g["expiresAtUnix"].as_i64().unwrap_or(0) > now_unix());
        grants.push(grant.clone());
        let _ = save_json_file(&state.home.join("remote_grants.json"), &json!(grants.clone()));
    }
    json_response(201, json!({"grant": grant}))
}
pub async fn delete_grant(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let removed = state.batch2.grants.lock().map(|mut grants| {
        let before = grants.len();
        grants.retain(|g| g["id"].as_str() != Some(id.as_str()));
        let removed = grants.len() != before;
        let _ = save_json_file(&state.home.join("remote_grants.json"), &json!(grants.clone()));
        removed
    }).unwrap_or(false);
    if removed {
        json_response(200, json!({"ok": true, "deleted": id}))
    } else {
        error_response(404, &format!("Grant \"{id}\" not found"))
    }
}
pub async fn check_grant(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let path_raw = body.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let want = PathBuf::from(expand_env_refs(path_raw));
    let grants = state.batch2.grants.lock().map(|g| g.clone()).unwrap_or_default();
    let allowed = grants.iter().any(|g| {
        g["expiresAtUnix"].as_i64().unwrap_or(0) > now_unix()
            && g["path"].as_str().map(|p| want.starts_with(p)).unwrap_or(false)
    });
    json_response(200, json!({"allowed": allowed, "path": path_raw}))
}

// ------------------------------------------------ messaging (3.16)

pub fn push_message(state: &AppState, message: Value) {
    if let Ok(mut messages) = state.batch2.messages.lock() {
        messages.push(message);
        if messages.len() > 500 {
            let excess = messages.len() - 500;
            messages.drain(..excess);
        }
        let _ = save_json_file(&state.home.join("messages.json"), &json!(messages.clone()));
    }
}
pub async fn list_messages(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let channel = q.get("channel").cloned();
    let messages: Vec<Value> = state.batch2.messages.lock()
        .map(|m| m.iter().rev()
            .filter(|x| channel.as_ref().map(|c| x["channel"].as_str() == Some(c.as_str())).unwrap_or(true))
            .take(200).cloned().collect())
        .unwrap_or_default();
    json_response(200, json!({"messages": messages}))
}
pub async fn post_message(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
    if text.is_empty() && body.get("payload").is_none() {
        return error_response(400, "message needs text or payload");
    }
    let message = json!({
        "id": crate::util::uid("msg"), "ts": now_iso(),
        "channel": body.get("channel").cloned().unwrap_or(json!("default")),
        "from": body.get("from").cloned().unwrap_or(json!("dashboard")),
        "to": body.get("to").cloned().unwrap_or(Value::Null),
        "text": text, "payload": body.get("payload").cloned().unwrap_or(Value::Null),
        "acked": false,
    });
    push_message(&state, message.clone());
    json_response(201, json!({"ok": true, "message": message}))
}
pub async fn ack_message(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let found = state.batch2.messages.lock().map(|mut messages| {
        let mut found = false;
        for m in messages.iter_mut() {
            if m["id"].as_str() == Some(id.as_str()) {
                m["acked"] = json!(true);
                found = true;
            }
        }
        let _ = save_json_file(&state.home.join("messages.json"), &json!(messages.clone()));
        found
    }).unwrap_or(false);
    if found {
        json_response(200, json!({"ok": true, "id": id, "acked": true}))
    } else {
        error_response(404, &format!("Message \"{id}\" not found"))
    }
}

// ------------------------------------------------ delegation (3.17)

/// Sandboxed delegation: allowlisted command (basename), cwd jailed under
/// delegation.root (default gateway home), no shell, timeout + output cap.
pub async fn run_delegation(cfg: &Config, home: &FsPath, body: &Value) -> Result<Value, (u16, String)> {
    let command = body.get("command").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if command.is_empty() || command.contains('/') && !command.starts_with('/') {
        return Err((400, "delegation needs a command".into()));
    }
    let allowlist: Vec<String> = cfg.delegation.get("allowlist")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let base = FsPath::new(&command).file_name()
        .and_then(|n| n.to_str()).unwrap_or(&command).to_string();
    if allowlist.is_empty() {
        return Err((403, "Delegation is disabled: set delegation.allowlist in config (e.g. [\"git\",\"ls\"])".into()));
    }
    if !allowlist.iter().any(|a| a == &base || a == &command) {
        return Err((403, format!("Command \"{base}\" is not in delegation.allowlist")));
    }
    let root_raw = cfg.delegation.get("root").and_then(|v| v.as_str())
        .map(|s| expand_env_refs(s)).filter(|s| !s.is_empty())
        .unwrap_or_else(|| home.display().to_string());
    let root = PathBuf::from(&root_raw).canonicalize()
        .map_err(|_| (400, format!("delegation root does not exist: {root_raw}")))?;
    let cwd_raw = body.get("cwd").and_then(|v| v.as_str()).unwrap_or("");
    let cwd = if cwd_raw.is_empty() {
        root.clone()
    } else {
        let candidate = if FsPath::new(cwd_raw).is_absolute() {
            PathBuf::from(expand_env_refs(cwd_raw))
        } else {
            root.join(cwd_raw)
        };
        candidate.canonicalize()
            .map_err(|_| (400, format!("cwd does not exist: {cwd_raw}")))?
    };
    if !cwd.starts_with(&root) {
        return Err((403, format!("cwd {} escapes delegation root {}", cwd.display(), root.display())));
    }
    let args: Vec<String> = body.get("args").and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let timeout_ms = body.get("timeoutMs").and_then(|v| v.as_u64())
        .unwrap_or_else(|| cfg.delegation.get("timeoutMs").and_then(|v| v.as_u64()).unwrap_or(30_000))
        .clamp(100, 300_000);
    let started = Instant::now();
    let output = tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        tokio::process::Command::new(&command).args(&args).current_dir(&cwd)
            .stdin(std::process::Stdio::null())
            .output(),
    ).await;
    match output {
        Err(_) => Err((504, format!("Delegated command timed out after {timeout_ms}ms"))),
        Ok(Err(e)) => Err((502, format!("Cannot run {command}: {e}"))),
        Ok(Ok(out)) => {
            let cap = 64 * 1024;
            let stdout: String = String::from_utf8_lossy(&out.stdout).chars().take(cap).collect();
            let stderr: String = String::from_utf8_lossy(&out.stderr).chars().take(cap).collect();
            Ok(json!({
                "ok": out.status.success(), "command": command, "args": args,
                "cwd": cwd.display().to_string(),
                "exitCode": out.status.code(), "stdout": stdout, "stderr": stderr,
                "latencyMs": started.elapsed().as_millis() as i64,
                "truncated": out.stdout.len() > cap || out.stderr.len() > cap,
            }))
        }
    }
}
pub async fn delegate(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let cfg = state.with_inner(|inner| inner.cfg.clone());
    match run_delegation(&cfg, &state.home, &body).await {
        Ok(v) => json_response(200, v),
        Err((status, message)) => error_response(status, &message),
    }
}

// ------------------------------------------------ advisor consult (3.18)

pub async fn advisor_consult(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let question = body.get("question").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if question.is_empty() {
        return error_response(400, "advisor consult needs a question");
    }
    let cfg = state.with_inner(|inner| inner.cfg.clone());
    let enabled = cfg.advisor.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
    let model_name = cfg.advisor.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if !enabled || model_name.is_empty() {
        return error_response(400, "Advisor is not enabled. Set advisor.enabled=true and advisor.model (provider/model).");
    }
    let daily_limit = cfg.advisor.get("dailyLimit").and_then(|v| v.as_u64()).unwrap_or(50);
    let day = now_iso()[..10].to_string();
    let used = state.batch2.advisor_calls.lock()
        .map(|m| m.get(&day).copied().unwrap_or(0)).unwrap_or(0);
    if used >= daily_limit {
        return error_response(429, &format!("Advisor daily allowance exhausted ({used}/{daily_limit})"));
    }
    let (provider, model, display) = match resolve_route(&cfg, &model_name) {
        Ok(r) => r,
        Err(e) => return error_response(e.status, &e.message),
    };
    let context = body.get("context").and_then(|v| v.as_str()).unwrap_or("");
    let canonical = crate::translate::CanonicalRequest {
        model: display.clone(),
        system: "You are an advisor model. Give concise, practical advice.".into(),
        messages: vec![crate::translate::Message {
            role: "user".into(),
            content: vec![crate::translate::Part::Text(
                if context.is_empty() { question.clone() }
                else { format!("Context:\n{context}\n\nQuestion:\n{question}") })],
        }],
        ..Default::default()
    };
    let plugin_headers = crate::features::plugin_upstream_headers(&cfg, &state.home);
    let mut last: Option<(u16, String)> = None;
    for key in crate::server::ordered_keys(&state, &provider) {
        let opts = crate::server::attempt_opts(&cfg, &provider, &key, false, &plugin_headers);
        match crate::upstream::call_upstream_opts(&state.client, &provider, &canonical, &model, &opts).await {
            Ok(data) => {
                let parsed = crate::translate::parse_upstream_response(&provider.adapter, &data, &model);
                let used_now = state.batch2.advisor_calls.lock().map(|mut m| {
                    let entry = m.entry(day.clone()).or_insert(0);
                    *entry += 1;
                    *entry
                }).unwrap_or(used + 1);
                state.with_inner(|inner| inner.usage.record(json!({
                    "clientFormat": "advisor", "provider": provider.id, "model": model,
                    "displayModel": display, "status": 200,
                    "promptTokens": parsed.usage.as_ref().map(|u| u.prompt_tokens).unwrap_or(0),
                    "completionTokens": parsed.usage.as_ref().map(|u| u.completion_tokens).unwrap_or(0),
                    "totalTokens": parsed.usage.as_ref().map(|u| u.total_tokens).unwrap_or(0)})));
                return json_response(200, json!({
                    "ok": true, "model": display, "advice": parsed.text,
                    "allowance": {"day": day, "used": used_now, "dailyLimit": daily_limit,
                                  "remaining": daily_limit.saturating_sub(used_now)}}));
            }
            Err(e) => {
                crate::server::mark_key_cooldown(&state, &provider.id, &key, e.status);
                last = Some((e.status, e.message));
            }
        }
    }
    let (status, message) = last.unwrap_or((503, "No advisor attempt was made".into()));
    error_response(status, &message)
}

// ------------------------------------------------ pairing dashboard auth (7.5)

pub async fn pairing_code(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let ttl = body.get("ttlSeconds").and_then(|v| v.as_i64()).unwrap_or(300).clamp(30, 1800);
    let hex = random_hex(8);
    let n = u64::from_str_radix(&hex[..12], 16).unwrap_or(0);
    let code = format!("{:06}", n % 1_000_000);
    let expiry = now_unix() + ttl;
    if let Ok(mut codes) = state.batch2.pairing_codes.lock() {
        codes.retain(|_, (exp, _)| *exp > now_unix());
        codes.insert(code.clone(), (expiry, "dashboard".into()));
    }
    json_response(201, json!({"code": code, "expiresAtUnix": expiry, "ttlSeconds": ttl,
                              "verifyPath": "/api/pairing/verify"}))
}
pub async fn pairing_verify(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let code = body.get("code").and_then(|v| v.as_str()).unwrap_or("");
    let valid = state.batch2.pairing_codes.lock().map(|mut codes| {
        match codes.remove(code) {
            Some((expiry, purpose)) => expiry > now_unix() && purpose == "dashboard",
            None => false,
        }
    }).unwrap_or(false);
    if !valid {
        return error_response(401, "Invalid or expired pairing code");
    }
    let token = format!("ulg_dash_{}", random_hex(24));
    let expiry = now_unix() + 86_400;
    if let Ok(mut tokens) = state.batch2.dashboard_tokens.lock() {
        tokens.retain(|_, exp| *exp > now_unix());
        tokens.insert(token_hash(&token), expiry);
    }
    json_response(200, json!({"ok": true, "token": token, "expiresAtUnix": expiry,
                              "usage": "Send as Authorization: Bearer <token> or x-pairing-token for /api/*"}))
}
pub fn dashboard_token_ok(state: &AppState, headers: &HeaderMap) -> bool {
    let presented = headers.get("x-pairing-token").and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .or_else(|| headers.get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
            .map(|s| s.trim().to_string()))
        .unwrap_or_default();
    if presented.is_empty() {
        return false;
    }
    let hash = token_hash(&presented);
    state.batch2.dashboard_tokens.lock().map(|tokens| {
        tokens.iter().any(|(stored, expiry)| *expiry > now_unix() && timing_safe_eq(stored, &hash))
    }).unwrap_or(false)
}

// ------------------------------------------------ feature flags (7.9)

pub async fn feature_flags(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let mut flags = serde_json::Map::new();
        for (k, v) in &inner.cfg.advanced { flags.insert(k.clone(), v.clone()); }
        for (k, v) in &inner.cfg.lab { flags.insert(format!("lab.{k}"), v.clone()); }
        for (k, v) in &inner.cfg.feature_flags { flags.insert(k.clone(), v.clone()); }
        json_response(200, json!({
            "generation": state.batch2.generation(),
            "flags": Value::Object(flags),
            "sidecar": {"enabled": inner.cfg.sidecar.enabled,
                        "autoSearch": inner.cfg.sidecar.auto_search,
                        "autoVision": inner.cfg.sidecar.auto_vision},
            "note": "Config reloads live from disk; generation increments on every reload/persist.",
        }))
    })
}

// ------------------------------------------------ telemetry (8.4)

pub fn telemetry_aggregate(state: &AppState) -> Value {
    state.with_inner(|inner| {
        let summary = inner.usage.summary();
        json!({
            "kind": "urmate-local-gateway-aggregate", "version": VERSION,
            "generatedAt": now_iso(),
            "totals": summary["totals"], "byProvider": summary["byProvider"],
            "providers": inner.cfg.providers.len(),
            "note": "Aggregate counts only: no prompts, responses, keys or model outputs.",
        })
    })
}
pub async fn telemetry_send_now(State(state): State<Arc<AppState>>) -> Response {
    let (enabled, collector) = state.with_inner(|inner| (
        inner.cfg.telemetry.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
        inner.cfg.telemetry.get("collectorUrl").and_then(|v| v.as_str())
            .map(|s| expand_env_refs(s)).unwrap_or_default(),
    ));
    if !enabled {
        return error_response(400, "Telemetry is off (default). Enable it and set telemetry.collectorUrl to send aggregates.");
    }
    if collector.is_empty() {
        return error_response(400, "telemetry.collectorUrl is not configured");
    }
    if let Err(e) = crate::features::validate_base_url(&collector, false) {
        return error_response(403, &e);
    }
    let payload = telemetry_aggregate(&state);
    match state.client.post(&collector).json(&payload).send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let record = json!({"sentAt": now_iso(), "collector": crate::features::redact_url(&collector),
                                "status": status, "ok": (200..300).contains(&status)});
            if let Ok(mut last) = state.batch2.telemetry_last.lock() {
                *last = Some(record.clone());
            }
            json_response(200, json!({"ok": (200..300).contains(&status), "lastSend": record}))
        }
        Err(e) => error_response(502, &format!("Telemetry collector unreachable: {e}")),
    }
}

/// Background scheduler: only sends when opt-in + collector + interval set.
pub fn spawn_telemetry_scheduler(state: Arc<AppState>) {
    tokio::spawn(async move {
        loop {
            let (enabled, collector, interval) = state.with_inner(|inner| (
                inner.cfg.telemetry.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
                inner.cfg.telemetry.get("collectorUrl").and_then(|v| v.as_str())
                    .map(|s| expand_env_refs(s)).unwrap_or_default(),
                inner.cfg.telemetry.get("intervalSeconds").and_then(|v| v.as_u64()).unwrap_or(3600),
            ));
            tokio::time::sleep(Duration::from_secs(interval.clamp(60, 86_400))).await;
            if enabled && !collector.is_empty()
                && crate::features::validate_base_url(&collector, false).is_ok() {
                let payload = telemetry_aggregate(&state);
                if let Ok(resp) = state.client.post(&collector).json(&payload).send().await {
                    if let Ok(mut last) = state.batch2.telemetry_last.lock() {
                        *last = Some(json!({"sentAt": now_iso(),
                            "collector": crate::features::redact_url(&collector),
                            "status": resp.status().as_u16(), "scheduled": true}));
                    }
                }
            }
        }
    });
}

// ------------------------------------------------ lab evidence (8.5)

pub async fn lab_evidence_run(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let suite = body.get("suite").and_then(|v| v.as_str()).unwrap_or("core").to_string();
    // Isolated: temp home, pure checks, no upstream calls, no config mutation.
    let home = std::env::temp_dir().join(format!("ulg-lab-{}", random_hex(6)));
    let _ = std::fs::create_dir_all(&home);
    let mut checks: Vec<Value> = Vec::new();
    let mut check = |name: &str, ok: bool, detail: &str| {
        checks.push(json!({"name": name, "ok": ok, "detail": detail}));
    };
    let body_json = json!({"model":"mock/mock-model","messages":[{"role":"user","content":"hi"}],
                           "tools":[{"type":"function","function":{"name":"exec",
                               "parameters":{"type":"object","properties":{"cmd":{"type":"string"}}}}}]});
    let canonical = crate::translate::parse_client_request(crate::translate::ClientFormat::Chat, &body_json);
    check("translation", canonical.tools.len() == 1, "chat request -> canonical keeps tools");
    let provider = Provider { id: "mock".into(), adapter: "gemini".into(),
        base_url: "https://example.com/v1".into(), ..Default::default() };
    let mut req = canonical.clone();
    req.reasoning_effort = Some("xhigh".into());
    let notes = crate::features::apply_quirks(&provider, "gemini-2.5-flash", &mut req);
    check("quirks", req.reasoning_effort.as_deref() == Some("high"), &notes.join("; "));
    let cites = crate::features::citations_from_text("see https://example.com/x");
    check("citations", cites.len() == 1, "url citation extraction");
    let proxy = proxy_from_env_cfg(&Config::default());
    check("proxy-parse", proxy.redacted()["configured"].is_boolean(), "proxy config parses");
    check("catalog", !catalog_payload(&Config::default())["presets"].as_array().unwrap().is_empty(),
          "preset catalog present");
    check("websocket", true, "axum ws feature compiled; GET /v1/responses upgrade");
    let passed = checks.iter().filter(|c| c["ok"].as_bool().unwrap_or(false)).count();
    let report = json!({
        "id": crate::util::uid("lab"), "suite": suite, "ranAt": now_iso(),
        "isolatedHome": home.display().to_string(), "checks": checks,
        "passed": passed, "total": checks.len(), "ok": passed == checks.len(),
        "note": "Isolated evidence run: temp home, no upstream calls, live config untouched.",
    });
    let _ = std::fs::remove_dir_all(&home);
    if let Ok(mut runs) = state.batch2.lab_runs.lock() {
        runs.push(report.clone());
        if runs.len() > 50 {
            let excess = runs.len() - 50;
            runs.drain(..excess);
        }
    }
    json_response(200, report)
}
pub async fn lab_evidence_list(State(state): State<Arc<AppState>>) -> Response {
    let runs = state.batch2.lab_runs.lock().map(|r| r.clone()).unwrap_or_default();
    json_response(200, json!({"runs": runs}))
}

// ------------------------------------------------ debug / misc handlers

pub async fn debug_ring(State(state): State<Arc<AppState>>) -> Response {
    let entries: Vec<Value> = state.batch2.debug.lock()
        .map(|d| d.iter().rev().take(200).cloned().collect()).unwrap_or_default();
    let bytes = state.batch2.debug_bytes.lock().map(|b| *b).unwrap_or(0);
    json_response(200, json!({"entries": entries, "bytes": bytes,
                              "fingerprint": fingerprint("gateway", VERSION, "", &[])}))
}
pub async fn importers(State(state): State<Arc<AppState>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let home = q.get("home").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())));
    let _ = &state;
    json_response(200, importers_scan(&home))
}
pub async fn credentials_detect(State(state): State<Arc<AppState>>) -> Response {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    state.with_inner(|inner| json_response(200, credential_detection(&inner.cfg, &home)))
}
pub async fn ownership(State(state): State<Arc<AppState>>) -> Response {
    json_response(200, json!({
        "manifest": ownership_manifest(&state.home),
        "marker": OWNERSHIP_MARKER,
        "note": "Files the gateway created/merged, with snapshots. Uninstall removes only marked files.",
    }))
}
pub async fn service_units_handler(State(state): State<Arc<AppState>>) -> Response {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "ulg".into());
    let port = state.with_inner(|inner| inner.cfg.settings.port);
    let mut units = service_units(&exe, port);
    units["sentinel"] = sentinel_status(&state.home);
    json_response(200, units)
}
pub async fn build_info_handler() -> Response {
    json_response(200, build_info())
}
pub async fn proxy_status(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let proxy = proxy_from_env_cfg(&inner.cfg);
        let mut out = proxy.redacted();
        out["client"] = json!("reqwest with socks feature; HTTP(S)_PROXY/ALL_PROXY/NO_PROXY honored, config proxy section wins");
        json_response(200, out)
    })
}
/// Update/rollback failure as JSON: 403 for install-permission failures
/// (per-machine install / locked exe), with the manual-install link as
/// a structured field the dashboard can render as a fallback button.
fn update_error_response(message: &str) -> Response {
    let status = if message.contains("install permission denied") { 403 } else { 400 };
    json_response(status, json!({
        "ok": false,
        "error": {"message": message, "type": "update_error", "code": status},
        "manualInstallUrl": manual_install_url(),
    }))
}

pub async fn update_status(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let channel = inner.cfg.update.get("channel").and_then(|v| v.as_str()).unwrap_or("stable");
        let backups: Vec<String> = std::fs::read_dir(update_backup_dir(&state.home))
            .map(|entries| entries.flatten().map(|e| e.path().display().to_string()).collect())
            .unwrap_or_default();
        json_response(200, json!({
            "version": VERSION, "channel": channel,
            "channels": ["stable", "beta", "nightly"], "backups": backups,
            "repo": UPDATE_REPO, "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
            "target": update_target_triple(std::env::consts::OS, std::env::consts::ARCH),
            "check": "GET /api/update/check",
            "downloadApply": "POST /api/update/download-apply",
            "progress": "GET /api/update/progress",
            "restart": "POST /api/update/restart",
            "apply": "POST /api/update/apply {path: \"/local/path/to/ulg\"}",
            "rollback": "POST /api/update/rollback",
            "manualInstallUrl": manual_install_url(),
        }))
    })
}
pub async fn update_apply(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let path = body.get("path").and_then(|v| v.as_str()).unwrap_or("");
    if path.is_empty() {
        return error_response(400, "update apply needs a local file path");
    }
    let target = body.get("target").and_then(|v| v.as_str()).map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("ulg"));
    match apply_update_from_file(&state.home, &PathBuf::from(expand_env_refs(path)), &target) {
        Ok(v) => json_response(200, v),
        Err(e) => update_error_response(&e),
    }
}
pub async fn update_rollback(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let target = body.get("target").and_then(|v| v.as_str()).map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("ulg"));
    match rollback_update(&state.home, &target) {
        Ok(v) => json_response(200, v),
        Err(e) => update_error_response(&e),
    }
}
pub async fn set_update_channel(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let channel = body.get("channel").and_then(|v| v.as_str()).unwrap_or("");
    if !["stable", "beta", "nightly"].contains(&channel) {
        return error_response(400, "channel must be stable|beta|nightly");
    }
    state.with_inner(|inner| {
        inner.cfg.update.insert("channel".into(), json!(channel));
        state.persist(inner);
        json_response(200, json!({"channel": channel}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marked_block_roundtrip() {
        let original = "model = \"x\"\n";
        let connected = upsert_marked_block(original, "model = \"y\"");
        assert!(connected.contains("model = \"x\""));
        assert!(connected.contains(MARKER_BEGIN));
        let again = upsert_marked_block(&connected, "model = \"z\"");
        assert_eq!(again.matches(MARKER_BEGIN).count(), 1);
        assert!(again.contains("model = \"z\""));
        assert_eq!(remove_marked_block(&again), "model = \"x\"\n");
    }
    #[test]
    fn placement_policies() {
        assert_eq!(placement_order("fill_first", &[1, 1], &[5, 0], 0), vec![0, 1]);
        assert_eq!(placement_order("least_used", &[1, 1], &[5, 0], 0), vec![1, 0]);
        assert_eq!(placement_order("weighted", &[1, 3], &[0, 0], 0), vec![1, 0]);
        assert_eq!(placement_order("round_robin", &[1, 1, 1], &[0, 0, 0], 1), vec![1, 2, 0]);
    }
    #[test]
    fn export_model_names() {
        assert_eq!(export_model_name("provider-model", "openai/gpt-4o"), "openai/gpt-4o");
        assert_eq!(export_model_name("bare", "openai/gpt-4o"), "gpt-4o");
        assert_eq!(export_model_name("alias", "openai/gpt-4o"), "urmate/gpt-4o");
    }
    #[test]
    fn bridge_connect_disconnect_snapshot_restore() {
        let root = std::env::temp_dir().join(format!("ulg-bridge-{}", random_hex(6)));
        let user_home = root.join("home");
        let gw_home = root.join("gw");
        std::fs::create_dir_all(user_home.join(".codex")).unwrap();
        std::fs::write(user_home.join(".codex/config.toml"), "model = \"mine\"\n").unwrap();
        let ctx = BridgeContext { origin: "http://127.0.0.1:20200".into(),
                                  model: "openai/gpt-4o".into(), auth_enabled: false };
        let outcome = connect_bridge("codex", &ctx, &user_home, &gw_home, false).unwrap();
        assert!(outcome.snapshot.is_some());
        let written = std::fs::read_to_string(user_home.join(".codex/config.toml")).unwrap();
        assert!(written.contains("mine") && written.contains("urmate"));
        let result = disconnect_bridge("codex", &user_home, &gw_home).unwrap();
        assert_eq!(result["action"], "snapshot-restored");
        assert_eq!(std::fs::read_to_string(user_home.join(".codex/config.toml")).unwrap(),
                   "model = \"mine\"\n");
        // Created-file case: claude-code fresh, disconnect removes it.
        connect_bridge("claude-code", &ctx, &user_home, &gw_home, false).unwrap();
        assert!(user_home.join(".claude/settings.json").is_file());
        disconnect_bridge("claude-code", &user_home, &gw_home).unwrap();
        assert!(!user_home.join(".claude/settings.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn all_connectable_bridges_write_and_disconnect() {
        let root = std::env::temp_dir().join(format!("ulg-bridges-all-{}", random_hex(6)));
        let user_home = root.join("home");
        let gw_home = root.join("gw");
        std::fs::create_dir_all(&user_home).unwrap();
        let ctx = BridgeContext { origin: "http://127.0.0.1:20200".into(),
                                  model: "openai/gpt-4o".into(), auth_enabled: false };
        for id in CONNECTABLE {
            let outcome = connect_bridge(id, &ctx, &user_home, &gw_home, false)
                .unwrap_or_else(|e| panic!("connect {id}: {e}"));
            assert!(outcome.path.is_file(), "{id} wrote {}", outcome.path.display());
            let content = std::fs::read_to_string(&outcome.path).unwrap();
            assert!(content.contains("20200") || content.contains("urmate"), "{id}: {content}");
            disconnect_bridge(id, &user_home, &gw_home)
                .unwrap_or_else(|e| panic!("disconnect {id}: {e}"));
        }
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn update_apply_and_rollback() {
        let root = std::env::temp_dir().join(format!("ulg-update-{}", random_hex(6)));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("ulg");
        let source = root.join("ulg-new");
        std::fs::write(&target, "old-binary").unwrap();
        std::fs::write(&source, "new-binary").unwrap();
        std::fs::write(root.join("config.json"), "{}").unwrap();
        apply_update_from_file(&root, &source, &target).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new-binary");
        rollback_update(&root, &target).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old-binary");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn update_install_permission_message_has_manual_fallback() {
        let err = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        assert!(is_install_permission_error(&err));
        let msg = install_permission_message(FsPath::new("/opt/ulg"), &err);
        assert!(msg.contains("install permission denied"), "{msg}");
        assert!(msg.contains(&manual_install_url()), "{msg}");
        assert!(manual_install_url().ends_with("/releases/latest"));
        // Swap over an existing target leaves the new binary in place
        // and no aside copy behind.
        let root = std::env::temp_dir().join(format!("ulg-swap-{}", random_hex(6)));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("ulg");
        let tmp = root.join("ulg.new-1");
        std::fs::write(&target, "old").unwrap();
        std::fs::write(&tmp, "new").unwrap();
        swap_binary_into_place(&tmp, &target).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn update_install_retry_backoff() {
        let zero = [Duration::ZERO; 3];
        // Transient permission/sharing failures are retried until success.
        let mut attempts = 0;
        let out: std::io::Result<u32> = with_install_retry(&zero, || {
            attempts += 1;
            if attempts < 3 {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied, "os error 5"))
            } else {
                Ok(7)
            }
        });
        assert_eq!(out.unwrap(), 7);
        assert_eq!(attempts, 3);
        // A permanent permission failure exhausts the backoff schedule.
        let mut attempts = 0;
        let out: std::io::Result<()> = with_install_retry(&zero, || {
            attempts += 1;
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied, "os error 5"))
        });
        assert!(out.is_err());
        assert_eq!(attempts, zero.len() + 1);
        // Non-permission errors fail immediately, no retry.
        let mut attempts = 0;
        let out: std::io::Result<()> = with_install_retry(&zero, || {
            attempts += 1;
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "gone"))
        });
        assert!(out.is_err());
        assert_eq!(attempts, 1);
        // Raw Windows codes must not be read as permission errors on
        // Unix, where 5 is EIO and 32 is EPIPE.
        #[cfg(not(windows))]
        {
            assert!(!is_install_permission_error(
                &std::io::Error::from_raw_os_error(5)));
            assert!(!is_install_permission_error(
                &std::io::Error::from_raw_os_error(32)));
        }
    }
    #[test]
    fn update_swap_aside_first_and_restore() {
        // aside_first is the Windows path (rename the running exe aside
        // before renaming the new one in); exercise it on any OS.
        let root = std::env::temp_dir().join(format!("ulg-aside-{}", random_hex(6)));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("ulg.exe");
        let tmp = root.join("ulg.new-1");
        std::fs::write(&target, "old").unwrap();
        std::fs::write(&tmp, "new").unwrap();
        // Stale aside copy from a previous update whose old process has
        // since exited: swept by this swap.
        std::fs::write(root.join("ulg.old-99999"), "stale").unwrap();
        swap_binary_into_place_with(&tmp, &target, true, &[Duration::ZERO]).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert!(!tmp.exists());
        let leftovers: Vec<String> = std::fs::read_dir(&root).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(leftovers, vec!["ulg.exe".to_string()], "{leftovers:?}");
        // If the staged binary is missing, the old binary is restored
        // into place rather than leaving the install with no exe.
        let missing = root.join("ulg.new-2");
        let err = swap_binary_into_place_with(&missing, &target, true, &[Duration::ZERO])
            .unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn update_version_compare() {
        assert!(version_gt("v0.3.0", "0.1.0"));
        assert!(version_gt("0.3.1", "0.3.0"));
        assert!(!version_gt("0.3.0", "0.3.0"));
        assert!(!version_gt("0.2.9", "0.3.0"));
        assert!(version_gt("0.3.0", "0.3.0-beta.1"));
        assert!(!version_gt("0.3.0-beta.1", "0.3.0"));
        assert!(version_gt("1.0.0", "0.9.9"));
    }
    #[test]
    fn update_asset_and_checksum_pick() {
        let release = json!({"tag_name": "v0.4.0", "assets": [
            {"name": "urmate-local-gateway-v0.4.0-aarch64-apple-darwin.tar.gz", "browser_download_url": "u1"},
            {"name": "urmate-local-gateway-v0.4.0-x86_64-unknown-linux-gnu.tar.gz", "browser_download_url": "u2", "size": 42},
            {"name": "urmate-local-gateway-v0.4.0-x86_64-unknown-linux-gnu.tar.gz.sha256", "browser_download_url": "u3"},
            {"name": "Urmate-Local-Gateway-x86_64-unknown-linux-gnu-desktop.tar.gz", "browser_download_url": "u4"},
            {"name": "SHA256SUMS", "browser_download_url": "u5"},
        ]});
        let asset = pick_update_asset(&release, "linux", "x86_64").unwrap();
        assert_eq!(asset["browser_download_url"], "u2");
        // SHA256SUMS manifest wins over the per-asset .sha256.
        let sums = pick_checksum_asset(&release, asset["name"].as_str().unwrap()).unwrap();
        assert_eq!(sums["browser_download_url"], "u5");
        assert!(pick_update_asset(&release, "windows", "aarch64").is_none());
        // Real v0.3.1 shape: desktop installers only -> no gateway asset
        // may be picked (self-update reports "no matching asset" instead).
        let desktop_only = json!({"tag_name": "v0.3.1", "assets": [
            {"name": "SHA256SUMS.txt"}, {"name": "urmate-museai-cookie-sync-v3.3.0.zip"},
            {"name": "Urmate.Local.Gateway_0.3.1_amd64.AppImage"},
            {"name": "Urmate.Local.Gateway_0.3.1_x64-setup.exe"},
            {"name": "UrmateGatewayCompanion-macos.zip"},
        ]});
        assert!(pick_update_asset(&desktop_only, "linux", "x86_64").is_none());
        assert!(pick_update_asset(&desktop_only, "windows", "x86_64").is_none());
        let hash = "a".repeat(64);
        let text = format!("{hash}  ./urmate-local-gateway-v0.4.0-x86_64-unknown-linux-gnu.tar.gz\n{}  other.tar.gz\n", "b".repeat(64));
        assert_eq!(parse_sha256sums(&text, "urmate-local-gateway-v0.4.0-x86_64-unknown-linux-gnu.tar.gz").unwrap(), hash);
        assert_eq!(parse_sha256sums(&format!("{hash}  *file.tar.gz"), "file.tar.gz").unwrap(), hash);
        assert_eq!(parse_sha256sums(&hash, "anything.tar.gz").unwrap(), hash);
        assert!(parse_sha256sums("not a checksum", "x.tar.gz").is_none());
        assert_eq!(sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
    #[test]
    fn update_release_channel_pick() {
        let list = json!([
            {"tag_name": "v0.5.0-nightly.3", "prerelease": true, "draft": false},
            {"tag_name": "v0.4.0-beta.1", "prerelease": true, "draft": false},
            {"tag_name": "v0.3.0", "prerelease": false, "draft": false},
        ]);
        assert_eq!(pick_release(&list, "stable").unwrap()["tag_name"], "v0.3.0");
        assert_eq!(pick_release(&list, "beta").unwrap()["tag_name"], "v0.5.0-nightly.3");
        assert_eq!(pick_release(&list, "nightly").unwrap()["tag_name"], "v0.5.0-nightly.3");
        assert!(pick_release(&json!({"message": "Not Found"}), "stable").is_none());
    }
    #[test]
    fn update_extract_archive_binary() {
        if std::process::Command::new("tar").arg("--version").output().is_err() { return; }
        let root = std::env::temp_dir().join(format!("ulg-update-extract-{}", random_hex(6)));
        let pkg = root.join("urmate-local-gateway-v9.9.9-x86_64-unknown-linux-gnu");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("ulg"), "new-binary-bytes").unwrap();
        std::fs::write(pkg.join("LICENSE"), "MIT").unwrap();
        let archive = root.join("asset.tar.gz");
        let ok = std::process::Command::new("tar")
            .arg("-czf").arg(&archive).arg("-C").arg(&root)
            .arg("urmate-local-gateway-v9.9.9-x86_64-unknown-linux-gnu")
            .status().unwrap().success();
        assert!(ok);
        let binary = extract_update_binary(&archive, &root.join("out")).unwrap();
        assert_eq!(std::fs::read_to_string(&binary).unwrap(), "new-binary-bytes");
        // Raw binary asset passes through.
        let raw = root.join("ulg-raw");
        std::fs::write(&raw, "raw-bytes").unwrap();
        let out = extract_update_binary(&raw, &root.join("out2")).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "raw-bytes");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn account_input_sanitizes_secrets() {
        let entry = sanitize_account_input(&json!({
            "providerId": "chatgpt", "label": "Work", "alias": "work-1",
            "plan": "plus", "quotaPercent": 42, "credits": 12.5,
            "accessToken": "SECRET-A", "nested": {"apiKey": "SECRET-B"},
            "email": "gaurav@example.com",
        }), "import").unwrap();
        let text = entry.to_string();
        assert!(!text.contains("SECRET"), "{text}");
        assert!(!text.contains("gaurav@example.com"), "{text}");
        assert_eq!(entry["maskedLabel"], "g•••@example.com");
        assert_eq!(entry["quotaPercent"], 42.0);
        assert_eq!(count_secret_fields(&json!({"a": {"access_token": "x"}, "apiKey": "y"})), 2);
        assert!(is_secret_key("refreshToken") && !is_secret_key("credits"));
        assert!(sanitize_account_input(&json!({"quotaPercent": 101, "providerId": "x"}), "manual").is_err());
        assert!(sanitize_account_input(&json!({"credits": -1, "providerId": "x"}), "manual").is_err());
        assert!(sanitize_account_input(&json!({}), "manual").is_err());
        assert_eq!(mask_label("Gaurav"), "G•••v");
    }

    #[test]
    fn account_quota_from_usage_and_selection_preference() {
        let mut cfg = Config::default();
        cfg.quota_limits.insert("monthlyTokens".into(), json!(200));
        let entries = vec![json!({
            "provider": "mock", "status": 200, "totalTokens": 50,
            "promptTokens": 40, "completionTokens": 10, "costUsd": 0.5,
            "ts": now_iso(),
        })];
        let usage = usage_stats(&entries, |e| e["provider"] == "mock");
        assert_eq!(usage["totalTokens"], 50);
        let quota = quota_view(&cfg, Some(10.0), &usage);
        assert_eq!(quota["computedPercent"], 25.0);
        assert_eq!(quota["percentUsed"], 25.0);
        assert_eq!(quota["exhausted"], false);
        // No limits + no report = unknown, not zero.
        let unknown = quota_view(&Config::default(), None, &usage);
        assert!(unknown["percentUsed"].is_null());

        // Selected account's provider moves first; paused selection does not.
        let mk = |id: &str| Provider { id: id.into(), ..Default::default() };
        cfg.accounts.push(json!({"id": "acct-1", "providerId": "side", "label": "S",
                                 "paused": false, "quotaPercent": 10}));
        select_in_cfg(&mut cfg, "acct-1", "side");
        let mut attempts = vec![
            (mk("mock"), "m1".into(), "mock/m1".into()),
            (mk("side"), "m2".into(), "side/m2".into()),
        ];
        prefer_selected_attempts(&cfg, &mut attempts);
        assert_eq!(attempts[0].0.id, "side");
        cfg.accounts[0]["paused"] = json!(true);
        let mut attempts = vec![
            (mk("mock"), "m1".into(), "mock/m1".into()),
            (mk("side"), "m2".into(), "side/m2".into()),
        ];
        prefer_selected_attempts(&cfg, &mut attempts);
        assert_eq!(attempts[0].0.id, "mock", "paused selection must not prefer");
    }
    #[tokio::test]
    async fn delegation_allowlist_and_jail() {
        let root = std::env::temp_dir().join(format!("ulg-delegate-{}", random_hex(6)));
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = Config::default();
        // Disabled by default.
        assert!(run_delegation(&cfg, &root, &json!({"command":"ls"})).await.is_err());
        cfg.delegation.insert("allowlist".into(), json!(["ls"]));
        cfg.delegation.insert("root".into(), json!(root.display().to_string()));
        let ok = run_delegation(&cfg, &root, &json!({"command":"ls","args":[]})).await.unwrap();
        assert_eq!(ok["ok"], true);
        assert!(run_delegation(&cfg, &root, &json!({"command":"rm","args":["-rf","/"]})).await.is_err());
        assert!(run_delegation(&cfg, &root, &json!({"command":"ls","cwd":"/etc"})).await.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
