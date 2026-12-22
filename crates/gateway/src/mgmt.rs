//! Management API handlers: combos, pricing, quota, aliases, system,
//! connections (drift), integrations, advisor, sessions, storage,
//! startup, profiles, compatibility, advanced flags, telemetry consent,
//! plugins, lab, capabilities and generic OAuth (PKCE + device flow).
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Uri};
use axum::response::Response;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use crate::bridges::{bridges, BridgeContext};
use crate::config::{expand_env_refs, Combo, OAuthProvider, Price, Profile};
use crate::features::{
    compatibility_matrix, list_plugins, pkce_challenge, quota_snapshot, validate_base_url,
};
use crate::server::{
    aggregate_models, error_response, json_response, parse_body, status_payload, AppState,
    OAuthPending, VERSION,
};
use crate::util::{now_iso, random_hex, slugify};

fn combo_from_body(body: &Value, existing_id: Option<&str>) -> Result<Combo, String> {
    let mut combo: Combo =
        serde_json::from_value(body.clone()).map_err(|e| format!("invalid combo: {e}"))?;
    if let Some(id) = existing_id {
        combo.id = id.to_string();
    }
    if combo.id.is_empty() {
        combo.id = slugify(&combo.name);
    } else {
        combo.id = slugify(&combo.id);
    }
    if combo.name.is_empty() {
        combo.name = combo.id.clone();
    }
    combo.targets.retain(|t| !t.model.trim().is_empty());
    for t in &mut combo.targets {
        if t.weight == 0 {
            t.weight = 1;
        }
    }
    if combo.targets.is_empty() {
        return Err("combo needs at least one target {model, weight}".into());
    }
    if combo.strategy != "weighted" {
        combo.strategy = "failover".into();
    }
    Ok(combo)
}

pub async fn list_combos(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| json_response(200, json!({"combos": inner.cfg.combos})))
}

pub async fn create_combo(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let combo = match combo_from_body(&body, None) {
        Ok(c) => c,
        Err(e) => return error_response(400, &e),
    };
    state.with_inner(|inner| {
        if inner.cfg.combos.iter().any(|c| c.id == combo.id) {
            return error_response(409, &format!("Combo \"{}\" already exists", combo.id));
        }
        inner.cfg.combos.push(combo.clone());
        state.persist(inner);
        json_response(201, json!({"combo": combo}))
    })
}

pub async fn get_combo(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    state.with_inner(|inner| match inner.cfg.combos.iter().find(|c| c.id == id) {
        Some(c) => json_response(200, json!({"combo": c})),
        None => error_response(404, &format!("Combo \"{id}\" not found")),
    })
}

pub async fn update_combo(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let combo = match combo_from_body(&body, Some(&id)) {
        Ok(c) => c,
        Err(e) => return error_response(400, &e),
    };
    state.with_inner(|inner| {
        let Some(pos) = inner.cfg.combos.iter().position(|c| c.id == id) else {
            return error_response(404, &format!("Combo \"{id}\" not found"));
        };
        inner.cfg.combos[pos] = combo.clone();
        state.persist(inner);
        json_response(200, json!({"combo": combo}))
    })
}

pub async fn delete_combo(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    state.with_inner(|inner| {
        if !inner.cfg.combos.iter().any(|c| c.id == id) {
            return error_response(404, &format!("Combo \"{id}\" not found"));
        }
        inner.cfg.combos.retain(|c| c.id != id);
        state.persist(inner);
        json_response(200, json!({"ok": true, "deleted": id}))
    })
}

// ---------- pricing / quota / aliases ----------

pub async fn list_pricing(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        json_response(
            200,
            json!({"pricing": inner.cfg.pricing,
                   "note": "USD per 1M tokens. Model keys: provider/model, bare model, provider/* or *."}),
        )
    })
}

pub async fn upsert_pricing(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let items: Vec<Value> = match body.get("pricing").and_then(|v| v.as_array()) {
        Some(list) => list.clone(),
        None => vec![body],
    };
    let mut prices: Vec<Price> = Vec::new();
    for item in items {
        match serde_json::from_value::<Price>(item) {
            Ok(p) if !p.model.is_empty() => prices.push(p),
            _ => return error_response(400, "pricing entry needs model, inputPer1m, outputPer1m"),
        }
    }
    state.with_inner(|inner| {
        for price in prices {
            if let Some(existing) = inner.cfg.pricing.iter_mut().find(|p| p.model == price.model) {
                *existing = price;
            } else {
                inner.cfg.pricing.push(price);
            }
        }
        state.persist(inner);
        json_response(200, json!({"pricing": inner.cfg.pricing}))
    })
}

pub async fn delete_pricing(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let model = q
        .get("model")
        .cloned()
        .or_else(|| body.get("model").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    if model.is_empty() {
        return error_response(400, "pass ?model=provider/model to delete a price");
    }
    state.with_inner(|inner| {
        let before = inner.cfg.pricing.len();
        inner.cfg.pricing.retain(|p| p.model != model);
        if inner.cfg.pricing.len() == before {
            return error_response(404, &format!("No pricing for \"{model}\""));
        }
        state.persist(inner);
        json_response(200, json!({"ok": true, "deleted": model, "pricing": inner.cfg.pricing}))
    })
}

pub async fn quota(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        json_response(
            200,
            quota_snapshot(&inner.usage.entries, &inner.cfg.quota_limits),
        )
    })
}

pub async fn list_aliases(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| json_response(200, json!({"aliases": inner.cfg.aliases})))
}

pub async fn upsert_alias(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let alias = body.get("alias").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let target = body.get("target").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if alias.is_empty() || target.is_empty() {
        return error_response(400, "alias needs {alias, target}");
    }
    state.with_inner(|inner| {
        inner.cfg.aliases.insert(alias, target);
        state.persist(inner);
        json_response(200, json!({"aliases": inner.cfg.aliases}))
    })
}

pub async fn delete_alias(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let alias = q
        .get("alias")
        .cloned()
        .or_else(|| body.get("alias").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    state.with_inner(|inner| {
        if inner.cfg.aliases.remove(&alias).is_none() {
            return error_response(404, &format!("Alias \"{alias}\" not found"));
        }
        state.persist(inner);
        json_response(200, json!({"ok": true, "aliases": inner.cfg.aliases}))
    })
}

// ---------- system / storage / startup ----------

fn file_size(path: &std::path::Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

pub async fn system_memory(State(state): State<Arc<AppState>>) -> Response {
    let rss_kb = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|raw| {
            raw.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
        })
        .unwrap_or(0);
    let sessions_bytes: usize = state.sessions.lock()
        .map(|s| s.iter().map(|v| v.to_string().len() + 1).sum()).unwrap_or(0);
    let sessions_count = state.sessions.lock().map(|s| s.len()).unwrap_or(0);
    let debug_bytes = state.batch2.debug_bytes.lock().map(|b| *b).unwrap_or(0);
    let idem_count = state.batch2.idem.lock().map(|m| m.len()).unwrap_or(0);
    state.with_inner(|inner| {
        let config_bytes = file_size(&crate::config::config_path_in(&state.home));
        json_response(
            200,
            json!({
                "rssBytes": rss_kb * 1024,
                "rssMb": (rss_kb as f64) / 1024.0,
                "uptimeSeconds": state.started.elapsed().as_secs(),
                "usageEntriesInMemory": inner.usage.entries.len(),
                "logsInMemory": inner.usage.logs.len(),
                "sessionsInMemory": sessions_count,
                "providers": inner.cfg.providers.len(),
                "pid": std::process::id(),
                "stores": {
                    "usage": inner.usage.memory_json(),
                    "sessions": {"count": sessions_count, "bytes": sessions_bytes,
                                 "budgetBytes": inner.cfg.memory.get("sessionsBudgetBytes")
                                     .and_then(|v| v.as_u64()).unwrap_or(1024 * 1024),
                                 "maxCount": 500},
                    "debugRing": {"bytes": debug_bytes,
                                  "budgetBytes": inner.cfg.memory.get("debugBudgetBytes")
                                      .and_then(|v| v.as_u64()).unwrap_or(512 * 1024)},
                    "idempotency": {"records": idem_count},
                    "configBytes": config_bytes,
                },
                "generation": state.batch2.generation(),
            }),
        )
    })
}

pub async fn storage(State(state): State<Arc<AppState>>) -> Response {
    let home = state.home.clone();
    let mut files = Vec::new();
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(&home) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                let size = file_size(&path);
                total += size;
                files.push(json!({
                    "name": entry.file_name().to_string_lossy(),
                    "bytes": size,
                }));
            }
        }
    }
    files.sort_by_key(|f| f["name"].as_str().unwrap_or("").to_string());
    json_response(
        200,
        json!({"gatewayHome": home.display().to_string(), "totalBytes": total, "files": files}),
    )
}

pub async fn startup(State(state): State<Arc<AppState>>) -> Response {
    let home_dir = std::env::var("HOME").unwrap_or_default();
    let unit = std::path::PathBuf::from(&home_dir)
        .join(".config/systemd/user/urmate-gateway.service");
    let shim = std::path::PathBuf::from(&home_dir).join(".local/bin/ulg");
    state.with_inner(|inner| {
        json_response(
            200,
            json!({
                "host": inner.cfg.settings.host,
                "port": inner.cfg.settings.port,
                "systemdUserUnit": unit.display().to_string(),
                "systemdUnitInstalled": unit.is_file(),
                "shim": shim.display().to_string(),
                "shimInstalled": shim.is_file(),
                "pidFile": state.home.join("gateway.pid").display().to_string(),
                "running": true,
                "install": "ulg service install",
                "uninstall": "ulg service uninstall",
            }),
        )
    })
}

// ---------- connections drift / integrations ----------

pub async fn connections(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    state.with_inner(|inner| {
        let host = headers
            .get(axum::http::header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("127.0.0.1:20200")
            .to_string();
        let origin = format!("http://{host}");
        let model = if !inner.cfg.default_model.is_empty() {
            inner.cfg.default_model.clone()
        } else {
            aggregate_models(&inner.cfg, true)
                .first()
                .and_then(|m| m["id"].as_str().map(|s| s.to_string()))
                .unwrap_or_else(|| "openai/gpt-4o-mini".into())
        };
        let ctx = BridgeContext {
            origin: origin.clone(),
            model: model.clone(),
            auth_enabled: !inner.cfg.api_keys.is_empty(),
        };
        let home_dir = std::env::var("HOME").unwrap_or_default();
        // Known on-disk client configs we can drift-check (read-only,
        // content never returned — only presence/match booleans).
        let known: HashMap<&str, String> = HashMap::from([
            ("codex", format!("{home_dir}/.codex/config.toml")),
            ("claude-code", format!("{home_dir}/.claude/settings.json")),
            ("opencode", format!("{home_dir}/.config/opencode/opencode.json")),
            ("continue", format!("{home_dir}/.continue/config.yaml")),
            ("zed", format!("{home_dir}/.config/zed/settings.json")),
        ]);
        let items: Vec<Value> = bridges(&ctx)
            .into_iter()
            .map(|b| {
                let id = b["id"].as_str().unwrap_or("").to_string();
                let (exists, points_here, model_matches, status) = match known.get(id.as_str()) {
                    Some(path) => {
                        let content = std::fs::read_to_string(path).unwrap_or_default();
                        let exists = std::path::Path::new(path).is_file();
                        let points = exists
                            && (content.contains(&origin)
                                || content.contains(&format!("{origin}/v1")));
                        let model_ok = exists && content.contains(&model);
                        let status = if !exists {
                            "not_installed"
                        } else if points && model_ok {
                            "ok"
                        } else {
                            "drift"
                        };
                        (exists, points, model_ok, status)
                    }
                    None => (false, false, false, "manual"),
                };
                json!({
                    "id": id,
                    "name": b["name"],
                    "status": status,
                    "configPath": known.get(id.as_str()).cloned().unwrap_or_else(|| b["path"].as_str().unwrap_or("").to_string()),
                    "configExists": exists,
                    "pointsAtGateway": points_here,
                    "modelMatches": model_matches,
                    "expectedOrigin": origin,
                    "expectedModel": model,
                })
            })
            .collect();
        json_response(
            200,
            json!({"origin": origin, "model": model, "connections": items,
                   "note": "Drift = config file exists but does not point at this gateway/model. Re-run: ulg connect <client>"}),
        )
    })
}

pub async fn integrations(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let port = inner.cfg.settings.port;
        let origin = format!("http://127.0.0.1:{port}");
        let model = if !inner.cfg.default_model.is_empty() {
            inner.cfg.default_model.clone()
        } else {
            "openai/gpt-4o-mini".into()
        };
        let ctx = BridgeContext {
            origin: origin.clone(),
            model,
            auth_enabled: !inner.cfg.api_keys.is_empty(),
        };
        json_response(
            200,
            json!({
                "origin": origin,
                "endpoints": {
                    "openaiChat": format!("{origin}/v1/chat/completions"),
                    "openaiResponses": format!("{origin}/v1/responses"),
                    "anthropicMessages": format!("{origin}/v1/messages"),
                    "gemini": format!("{origin}/v1beta/models/{{model}}:generateContent"),
                    "ollama": format!("{origin}/api/chat"),
                    "embeddings": format!("{origin}/v1/embeddings"),
                    "images": format!("{origin}/v1/images/generations"),
                    "models": format!("{origin}/v1/models"),
                },
                "clients": bridges(&ctx).iter().map(|b| json!({
                    "id": b["id"], "name": b["name"], "description": b["description"],
                    "path": b["path"], "format": b["format"],
                })).collect::<Vec<_>>(),
            }),
        )
    })
}

// ---------- advisor / sessions / profiles ----------

pub async fn get_advisor(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let mut advisor = inner.cfg.advisor.clone();
        advisor.entry("enabled".into()).or_insert(json!(false));
        advisor.entry("model".into()).or_insert(json!(""));
        advisor
            .entry("note".into())
            .or_insert(json!("POST /api/advisor/consult {question} calls the advisor model within its daily allowance."));
        let day = now_iso()[..10].to_string();
        let used = state.batch2.advisor_calls.lock()
            .map(|m| m.get(&day).copied().unwrap_or(0)).unwrap_or(0);
        let limit = advisor.get("dailyLimit").and_then(|v| v.as_u64()).unwrap_or(50);
        json_response(200, json!({"advisor": advisor,
            "allowance": {"day": day, "used": used, "dailyLimit": limit,
                          "remaining": limit.saturating_sub(used)}}))
    })
}

pub async fn set_advisor(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    state.with_inner(|inner| {
        let incoming = body.get("advisor").cloned().unwrap_or(body);
        if let Value::Object(map) = incoming {
            for (k, v) in map {
                inner.cfg.advisor.insert(k, v);
            }
        }
        state.persist(inner);
        json_response(200, json!({"advisor": inner.cfg.advisor}))
    })
}

pub async fn list_sessions(State(state): State<Arc<AppState>>) -> Response {
    let capture = state.with_inner(|inner| inner.cfg.capture_sessions);
    let sessions: Vec<Value> = state
        .sessions
        .lock()
        .map(|s| s.iter().rev().take(200).cloned().collect())
        .unwrap_or_default();
    json_response(
        200,
        json!({"captureEnabled": capture, "sessions": sessions,
               "note": "Opt-in only. Stores 200-char prompt/response previews, never full bodies or keys."}),
    )
}

pub async fn set_session_capture(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let enabled = body
        .get("captureSessions")
        .or_else(|| body.get("enabled"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    state.with_inner(|inner| {
        inner.cfg.capture_sessions = enabled;
        state.persist(inner);
        json_response(200, json!({"captureEnabled": enabled}))
    })
}

pub async fn clear_sessions(State(state): State<Arc<AppState>>) -> Response {
    if let Ok(mut sessions) = state.sessions.lock() {
        sessions.clear();
    }
    let _ = std::fs::remove_file(state.home.join("sessions.jsonl"));
    json_response(200, json!({"ok": true}))
}

fn profile_from_body(body: &Value, existing_id: Option<&str>) -> Result<Profile, String> {
    let mut profile: Profile =
        serde_json::from_value(body.clone()).map_err(|e| format!("invalid profile: {e}"))?;
    if let Some(id) = existing_id {
        profile.id = id.to_string();
    }
    if profile.id.is_empty() {
        profile.id = slugify(&profile.name);
    } else {
        profile.id = slugify(&profile.id);
    }
    if profile.name.is_empty() {
        profile.name = profile.id.clone();
    }
    if profile.id.is_empty() {
        return Err("profile needs a name".into());
    }
    Ok(profile)
}

pub async fn list_profiles(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| json_response(200, json!({"profiles": inner.cfg.profiles})))
}

pub async fn create_profile(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let profile = match profile_from_body(&body, None) {
        Ok(p) => p,
        Err(e) => return error_response(400, &e),
    };
    state.with_inner(|inner| {
        if inner.cfg.profiles.iter().any(|p| p.id == profile.id) {
            return error_response(409, &format!("Profile \"{}\" already exists", profile.id));
        }
        inner.cfg.profiles.push(profile.clone());
        state.persist(inner);
        json_response(201, json!({"profile": profile}))
    })
}

pub async fn get_profile(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    state.with_inner(|inner| match inner.cfg.profiles.iter().find(|p| p.id == id) {
        Some(p) => json_response(200, json!({"profile": p})),
        None => error_response(404, &format!("Profile \"{id}\" not found")),
    })
}

pub async fn update_profile(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let profile = match profile_from_body(&body, Some(&id)) {
        Ok(p) => p,
        Err(e) => return error_response(400, &e),
    };
    state.with_inner(|inner| {
        let Some(pos) = inner.cfg.profiles.iter().position(|p| p.id == id) else {
            return error_response(404, &format!("Profile \"{id}\" not found"));
        };
        inner.cfg.profiles[pos] = profile.clone();
        state.persist(inner);
        json_response(200, json!({"profile": profile}))
    })
}

pub async fn delete_profile(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    state.with_inner(|inner| {
        if !inner.cfg.profiles.iter().any(|p| p.id == id) {
            return error_response(404, &format!("Profile \"{id}\" not found"));
        }
        inner.cfg.profiles.retain(|p| p.id != id);
        state.persist(inner);
        json_response(200, json!({"ok": true, "deleted": id}))
    })
}

pub async fn apply_profile(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    state.with_inner(|inner| {
        let Some(profile) = inner.cfg.profiles.iter().find(|p| p.id == id).cloned() else {
            return error_response(404, &format!("Profile \"{id}\" not found"));
        };
        if !profile.default_model.is_empty() {
            inner.cfg.default_model = profile.default_model.clone();
        }
        for (k, v) in &profile.settings {
            match k.as_str() {
                "logLevel" => {
                    if let Some(l) = v.as_str() {
                        inner.cfg.settings.log_level = l.to_string();
                    }
                }
                "requestTimeoutMs" => {
                    if let Some(n) = v.as_u64() {
                        inner.cfg.settings.request_timeout_ms = n;
                    }
                }
                "streamTimeoutMs" => {
                    if let Some(n) = v.as_u64() {
                        inner.cfg.settings.stream_timeout_ms = n;
                    }
                }
                _ => {
                    inner.cfg.settings.extra.insert(k.clone(), v.clone());
                }
            }
        }
        state.persist(inner);
        json_response(
            200,
            json!({"ok": true, "applied": profile.id, "defaultModel": inner.cfg.default_model}),
        )
    })
}

// ---------- compatibility / advanced / telemetry / plugins / lab ----------

pub async fn compatibility() -> Response {
    json_response(200, compatibility_matrix())
}

fn advanced_defaults() -> Value {
    json!({
        "structuredOutputEmulation": false,
        "captureSessions": false,
        "keyPoolCooldownSeconds429": 60,
        "keyPoolCooldownSeconds401": 300,
        "ssrfGuard": true,
        "comboFailover": true,
        "sidecarAuto": false,
        "uploadReduction": false,
        "maxOutputRecovery": false,
        "autoPauseThreshold": 3,
        "autoPauseSeconds": 300,
    })
}

pub async fn get_advanced(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        let mut flags = advanced_defaults();
        for (k, v) in &inner.cfg.advanced {
            flags[k] = v.clone();
        }
        json_response(
            200,
            json!({"advanced": flags,
                   "timeouts": {
                       "requestTimeoutMs": inner.cfg.settings.request_timeout_ms,
                       "streamTimeoutMs": inner.cfg.settings.stream_timeout_ms,
                       "connectTimeoutMs": inner.cfg.settings.connect_timeout_ms,
                   }}),
        )
    })
}

pub async fn set_advanced(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    state.with_inner(|inner| {
        let incoming = body.get("advanced").cloned().unwrap_or(body.clone());
        if let Value::Object(map) = incoming {
            for (k, v) in map {
                match k.as_str() {
                    "requestTimeoutMs" => {
                        if let Some(n) = v.as_u64() {
                            inner.cfg.settings.request_timeout_ms = n;
                        }
                    }
                    "streamTimeoutMs" => {
                        if let Some(n) = v.as_u64() {
                            inner.cfg.settings.stream_timeout_ms = n;
                        }
                    }
                    "connectTimeoutMs" => {
                        if let Some(n) = v.as_u64() {
                            inner.cfg.settings.connect_timeout_ms = n;
                        }
                    }
                    _ => {
                        inner.cfg.advanced.insert(k, v);
                    }
                }
            }
        }
        state.persist(inner);
        json_response(200, json!({"advanced": inner.cfg.advanced}))
    })
}

pub async fn get_telemetry(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        json_response(
            200,
            json!({
                "enabled": inner.cfg.telemetry.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
                "consent": inner.cfg.telemetry.get("consent").and_then(|v| v.as_bool()).unwrap_or(false),
                "collectorUrl": inner.cfg.telemetry.get("collectorUrl")
                    .and_then(|v| v.as_str()).map(crate::features::redact_url),
                "intervalSeconds": inner.cfg.telemetry.get("intervalSeconds")
                    .and_then(|v| v.as_u64()).unwrap_or(3600),
                "lastSend": state.batch2.telemetry_last.lock().map(|l| l.clone()).unwrap_or(None),
                "note": "Off by default. When enabled with a collectorUrl, only aggregate counts are sent (no prompts/keys).",
            }),
        )
    })
}

pub async fn set_telemetry(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let enabled = body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
    state.with_inner(|inner| {
        inner.cfg.telemetry.insert("enabled".into(), json!(enabled));
        inner.cfg.telemetry.insert("consent".into(), json!(enabled));
        if let Some(url) = body.get("collectorUrl").and_then(|v| v.as_str()) {
            inner.cfg.telemetry.insert("collectorUrl".into(), json!(url));
        }
        if let Some(interval) = body.get("intervalSeconds").and_then(|v| v.as_u64()) {
            inner.cfg.telemetry.insert("intervalSeconds".into(), json!(interval));
        }
        inner.cfg.telemetry.insert("updatedAt".into(), json!(now_iso()));
        state.persist(inner);
        json_response(200, json!({"enabled": enabled, "consent": enabled,
            "collectorConfigured": inner.cfg.telemetry.contains_key("collectorUrl")}))
    })
}

pub async fn list_plugins_handler(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        json_response(
            200,
            json!({"plugins": list_plugins(&inner.cfg, &state.home),
                   "pluginsDir": crate::features::plugins_dir(&inner.cfg, &state.home).display().to_string(),
                   "note": "Drop <id>/manifest.json with hooks.upstreamHeaders to inject headers into upstream requests."}),
        )
    })
}

pub async fn toggle_plugin(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let enabled = body.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
    state.with_inner(|inner| {
        if enabled {
            inner.cfg.disabled_plugins.retain(|p| p != &id);
        } else if !inner.cfg.disabled_plugins.contains(&id) {
            inner.cfg.disabled_plugins.push(id.clone());
        }
        state.persist(inner);
        json_response(
            200,
            json!({"ok": true, "id": id, "enabled": enabled,
                   "plugins": list_plugins(&inner.cfg, &state.home)}),
        )
    })
}

pub async fn get_lab(State(state): State<Arc<AppState>>) -> Response {
    state.with_inner(|inner| {
        json_response(
            200,
            json!({"lab": inner.cfg.lab,
                   "features": ["websocketResponses", "mcpStdio", "sidecarSearch", "sidecarVision"],
                   "status": status_payload(&state, inner)}),
        )
    })
}

pub async fn set_lab(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    state.with_inner(|inner| {
        let incoming = body.get("lab").cloned().unwrap_or(body);
        if let Value::Object(map) = incoming {
            for (k, v) in map {
                inner.cfg.lab.insert(k, v);
            }
        }
        state.persist(inner);
        json_response(200, json!({"lab": inner.cfg.lab}))
    })
}

pub fn capabilities_payload() -> Value {
    json!({
        "name": "Urmate Local Gateway",
        "version": VERSION,
        "inbound": ["openai-chat", "openai-responses", "anthropic-messages",
                    "gemini", "ollama-chat", "ollama-generate"],
        "adapters": ["openai-chat", "responses", "anthropic", "gemini"],
        "features": {
            "combos": true, "weightedRoundRobin": true, "keyPools": true,
            "quota": true, "pricing": true, "structuredOutputValidation": true,
            "reasoningCarryOver": true, "embeddingsRelay": true,
            "imageGenerationRelay": true, "plugins": true, "oauthPkce": true,
            "oauthDevice": true, "mcpStdio": true, "sidecar": true,
            "websocketResponses": true,
            "websocketNote": "GET /v1/responses/ws; send {type:response.create,response:{...}}",
            "sidecarAutoInject": true, "idempotencyReplayRefusal": true,
            "uploadReduction": true, "maxOutputRecovery": true,
            "outboundProxy": true, "acpStdio": true, "bridgeConnect": true,
            "remotePairing": true, "messagingQueue": true, "delegationSandbox": true,
        },
        "endpoints": [
            "GET /healthz", "GET /readyz", "GET /v1/models",
            "POST /v1/chat/completions", "POST /v1/responses", "POST /v1/messages",
            "POST /v1/embeddings", "POST /v1/images/generations",
            "GET /v1beta/models", "POST /v1beta/models/{model}:generateContent",
            "POST /v1beta/models/{model}:streamGenerateContent",
            "GET /api/version", "GET /api/tags", "POST /api/show",
            "POST /api/chat", "POST /api/generate",
            "GET /api/combos", "GET /api/pricing", "GET /api/quota",
            "GET /api/usage", "GET /api/logs", "GET /api/compatibility",
            "GET /api/capabilities", "POST /api/sidecar/search",
            "POST /api/sidecar/vision", "GET /v1/responses/ws",
            "GET /api/catalog", "GET /api/protocols", "GET /api/free-models",
            "POST /api/models/diagnose", "GET /api/accounts",
            "POST /api/bridges/{id}/connect", "POST /api/bridges/{id}/disconnect",
            "POST /api/advisor/consult", "POST /api/delegate",
            "GET /api/messages", "GET /api/feature-flags", "GET /api/debug",
        ],
    })
}

pub async fn capabilities() -> Response {
    json_response(200, capabilities_payload())
}

// ---------- OAuth (generic, config-driven, no provider secrets) ----------

fn oauth_token_path(state: &AppState) -> std::path::PathBuf {
    state.home.join("oauth_tokens.json")
}

fn oauth_connected(state: &AppState) -> Vec<String> {
    std::fs::read_to_string(oauth_token_path(state))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.as_object().map(|o| o.keys().cloned().collect()))
        .unwrap_or_default()
}

/// Shared-login slot (2.12): siblings with sharedLogin store/read one token
/// under "group:<siblingGroup>"; everyone else uses their provider id.
pub fn oauth_token_slot(cfg: &crate::config::Config, provider_id: &str) -> String {
    match cfg.oauth_providers.iter().find(|p| p.id == provider_id) {
        Some(p) if p.shared_login && !p.sibling_group.is_empty() => {
            format!("group:{}", p.sibling_group)
        }
        _ => provider_id.to_string(),
    }
}
fn load_oauth_tokens(state: &AppState) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(oauth_token_path(state))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}
fn write_oauth_tokens(
    state: &AppState,
    all: serde_json::Map<String, Value>,
) -> Result<(), String> {
    let path = oauth_token_path(state);
    let tmp = state.home.join(format!("oauth_tokens.json.tmp-{}", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(&Value::Object(all)).unwrap_or_default())
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

fn save_oauth_token(state: &AppState, provider_id: &str, token: &Value) -> Result<(), String> {
    let mut all = load_oauth_tokens(state);
    let mut stored = token.clone();
    stored["storedAt"] = json!(now_iso());
    stored["ownerProvider"] = json!(provider_id);
    let slot = state.with_inner(|inner| oauth_token_slot(&inner.cfg, provider_id));
    all.insert(slot, stored);
    write_oauth_tokens(state, all)
}

/// Remove one stored token slot. Returns whether a token was present.
fn remove_oauth_token(state: &AppState, slot: &str) -> Result<bool, String> {
    let mut all = load_oauth_tokens(state);
    if all.remove(slot).is_none() {
        return Ok(false);
    }
    write_oauth_tokens(state, all)?;
    Ok(true)
}

/// Public view of one configured OAuth provider. Never includes a secret
/// value — only the env-var *name* the secret is read from, and whether
/// that variable is currently set.
fn oauth_provider_view(p: &OAuthProvider, connected: &[String]) -> Value {
    json!({
        "id": p.id, "name": p.name, "authUrl": p.auth_url,
        "tokenUrl": p.token_url, "deviceUrl": p.device_url,
        "clientId": p.client_id, "scopes": p.scopes,
        "clientSecretEnv": p.client_secret_env,
        "hasClientSecretEnv": !p.client_secret_env.is_empty()
            && std::env::var(&p.client_secret_env).map(|v| !v.is_empty()).unwrap_or(false),
        "connected": connected.contains(&p.id)
            || (p.shared_login && !p.sibling_group.is_empty()
                && connected.contains(&format!("group:{}", p.sibling_group))),
        "siblingGroup": p.sibling_group, "sharedLogin": p.shared_login,
        "refreshOwner": p.refresh_owner,
        "tokenSlot": if p.shared_login && !p.sibling_group.is_empty() {
            format!("group:{}", p.sibling_group) } else { p.id.clone() },
    })
}

pub async fn oauth_list(State(state): State<Arc<AppState>>) -> Response {
    let connected = oauth_connected(&state);
    state.with_inner(|inner| {
        json_response(
            200,
            json!({
                "providers": inner.cfg.oauth_providers.iter()
                    .map(|p| oauth_provider_view(p, &connected)).collect::<Vec<_>>(),
                "note": "Configure oauthProviders in config.json or POST /api/oauth/providers. Client secrets are read from the named env var, never stored inline.",
            }),
        )
    })
}

/// OAuth endpoint URLs must be https (plain http only for loopback dev
/// servers), carry no embedded credentials or fragment, and pass the
/// shared SSRF/metadata-host guard.
fn validate_oauth_url(field: &str, url: &str, required: bool) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() {
        return if required {
            Err(format!("{field} is required"))
        } else {
            Ok(String::new())
        };
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) || url.contains('#') {
        return Err(format!("{field} must be a single URL without spaces or a fragment"));
    }
    validate_base_url(url, false).map_err(|e| format!("{field}: {e}"))?;
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("{field} must start with https://"))?;
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    if authority.contains('@') {
        return Err(format!("{field} must not embed credentials"));
    }
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or("").to_ascii_lowercase()
    } else {
        authority.split(':').next().unwrap_or("").to_ascii_lowercase()
    };
    if host.is_empty() {
        return Err(format!("{field} has no host"));
    }
    let loopback = matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1");
    if scheme != "https" && !(scheme == "http" && loopback) {
        return Err(format!(
            "{field} must use https:// (http:// is allowed only for localhost)"
        ));
    }
    Ok(url.to_string())
}

fn oauth_provider_from_body(
    body: &Value,
    existing: Option<&OAuthProvider>,
) -> Result<OAuthProvider, String> {
    // A secret value must never be accepted or persisted — only the name
    // of the environment variable that holds it.
    for key in ["clientSecret", "client_secret"] {
        if body.get(key).and_then(|v| v.as_str()).is_some_and(|v| !v.trim().is_empty()) {
            return Err(
                "clientSecret is not accepted: set the secret in an environment variable \
                 and pass only its name as clientSecretEnv"
                    .into(),
            );
        }
    }
    let text = |key: &str| body.get(key).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let name = text("name");
    if name.is_empty() || name.chars().count() > 120 {
        return Err("name is required (max 120 characters)".into());
    }
    let id = match existing {
        Some(p) => p.id.clone(),
        None => {
            let raw = text("id");
            if raw.is_empty() { slugify(&name) } else { raw }
        }
    };
    let id_ok = !id.is_empty()
        && id.len() <= 64
        && id.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !id_ok {
        return Err("id must be 1-64 chars of a-z, 0-9, '-' or '_' and start with a letter or digit".into());
    }
    let client_id = text("clientId");
    if client_id.is_empty() || client_id.len() > 512 || client_id.chars().any(|c| c.is_whitespace()) {
        return Err("clientId is required and must not contain spaces".into());
    }
    let client_secret_env = text("clientSecretEnv");
    let env_ok = client_secret_env.is_empty()
        || (client_secret_env.len() <= 128
            && client_secret_env.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && client_secret_env.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    if !env_ok {
        return Err("clientSecretEnv must be an environment variable name like MY_PROVIDER_SECRET (not the secret itself)".into());
    }
    let mut scopes: Vec<String> = Vec::new();
    let raw_scopes: Vec<String> = match body.get("scopes") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        Some(Value::String(s)) => s.split(|c: char| c.is_whitespace() || c == ',').map(|s| s.to_string()).collect(),
        _ => Vec::new(),
    };
    for scope in raw_scopes {
        let scope = scope.trim().to_string();
        if scope.is_empty() {
            continue;
        }
        if scope.len() > 256
            || !scope.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:/".contains(c))
        {
            return Err(format!("invalid scope \"{scope}\""));
        }
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }
    if scopes.len() > 32 {
        return Err("at most 32 scopes".into());
    }
    Ok(OAuthProvider {
        id,
        name,
        auth_url: validate_oauth_url("authUrl", &text("authUrl"), true)?,
        token_url: validate_oauth_url("tokenUrl", &text("tokenUrl"), true)?,
        device_url: validate_oauth_url("deviceUrl", &text("deviceUrl"), false)?,
        client_id,
        client_secret_env,
        scopes,
        // Sibling/shared-login wiring is config-file territory; the
        // configure form does not edit it, so keep what is already there.
        sibling_group: existing.map(|p| p.sibling_group.clone()).unwrap_or_default(),
        shared_login: existing.map(|p| p.shared_login).unwrap_or(false),
        refresh_owner: existing.map(|p| p.refresh_owner).unwrap_or(false),
    })
}

/// POST /api/oauth/providers — add one OAuth provider to config.json.
pub async fn oauth_create_provider(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let provider = match oauth_provider_from_body(&body, None) {
        Ok(p) => p,
        Err(e) => return error_response(400, &e),
    };
    let connected = oauth_connected(&state);
    state.with_inner(|inner| {
        if inner.cfg.oauth_providers.iter().any(|p| p.id == provider.id) {
            return error_response(
                409,
                &format!("OAuth provider \"{}\" already exists; edit it instead", provider.id),
            );
        }
        inner.cfg.oauth_providers.push(provider.clone());
        state.persist(inner);
        json_response(201, json!({"provider": oauth_provider_view(&provider, &connected)}))
    })
}

/// PUT /api/oauth/providers/:id — replace one OAuth provider's settings.
pub async fn oauth_update_provider(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let existing = state.with_inner(|inner| {
        inner.cfg.oauth_providers.iter().find(|p| p.id == id).cloned()
    });
    let Some(existing) = existing else {
        return error_response(404, &format!("OAuth provider \"{id}\" is not configured"));
    };
    let provider = match oauth_provider_from_body(&body, Some(&existing)) {
        Ok(p) => p,
        Err(e) => return error_response(400, &e),
    };
    let connected = oauth_connected(&state);
    state.with_inner(|inner| {
        let Some(pos) = inner.cfg.oauth_providers.iter().position(|p| p.id == id) else {
            return error_response(404, &format!("OAuth provider \"{id}\" is not configured"));
        };
        inner.cfg.oauth_providers[pos] = provider.clone();
        state.persist(inner);
        json_response(200, json!({"provider": oauth_provider_view(&provider, &connected)}))
    })
}

/// DELETE /api/oauth/providers/:id — remove the configuration. The stored
/// token is deleted too, unless a sibling still shares its slot.
pub async fn oauth_delete_provider(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let removed = state.with_inner(|inner| {
        let Some(pos) = inner.cfg.oauth_providers.iter().position(|p| p.id == id) else {
            return None;
        };
        let slot = oauth_token_slot(&inner.cfg, &id);
        inner.cfg.oauth_providers.remove(pos);
        let slot_still_used = inner
            .cfg
            .oauth_providers
            .iter()
            .any(|p| oauth_token_slot(&inner.cfg, &p.id) == slot);
        state.persist(inner);
        Some((slot, slot_still_used))
    });
    let Some((slot, slot_still_used)) = removed else {
        return error_response(404, &format!("OAuth provider \"{id}\" is not configured"));
    };
    if let Ok(mut pending) = state.oauth_pending.lock() {
        pending.retain(|_, p| p.provider_id != id);
    }
    let token_deleted = if slot_still_used {
        false
    } else {
        remove_oauth_token(&state, &slot).unwrap_or(false)
    };
    json_response(200, json!({"ok": true, "deleted": id, "tokenDeleted": token_deleted}))
}

/// POST /api/oauth/disconnect {provider} — delete the stored token.
/// For a shared-login provider this disconnects every sibling on the slot.
pub async fn oauth_disconnect(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let provider_id = body.get("provider").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if provider_id.is_empty() {
        return error_response(400, "disconnect needs {provider}");
    }
    let (configured, slot) = state.with_inner(|inner| {
        (
            inner.cfg.oauth_providers.iter().any(|p| p.id == provider_id),
            oauth_token_slot(&inner.cfg, &provider_id),
        )
    });
    if let Ok(mut pending) = state.oauth_pending.lock() {
        pending.retain(|_, p| p.provider_id != provider_id);
    }
    match remove_oauth_token(&state, &slot) {
        Ok(disconnected) => {
            if !configured && !disconnected {
                return error_response(
                    404,
                    &format!("OAuth provider \"{provider_id}\" is not configured"),
                );
            }
            json_response(
                200,
                json!({"ok": true, "provider": provider_id, "connected": false,
                       "disconnected": disconnected, "tokenSlot": slot}),
            )
        }
        Err(e) => error_response(500, &e),
    }
}

fn oauth_start_inner(
    state: &AppState,
    provider_id: &str,
    redirect_uri: &str,
) -> Result<Value, (u16, String)> {
    let provider = state.with_inner(|inner| {
        inner
            .cfg
            .oauth_providers
            .iter()
            .find(|p| p.id == provider_id)
            .cloned()
    });
    let Some(provider) = provider else {
        return Err((404, format!("OAuth provider \"{provider_id}\" is not configured (oauthProviders in config.json)")));
    };
    validate_base_url(&provider.auth_url, false).map_err(|e| (403, e))?;
    let redirect_uri = if redirect_uri.is_empty() {
        let port = state.with_inner(|inner| inner.cfg.settings.port);
        format!("http://127.0.0.1:{port}/api/oauth/callback")
    } else {
        redirect_uri.to_string()
    };
    let state_token = random_hex(24);
    let verifier = crate::features::base64url(&{
        let hex = random_hex(32);
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0))
            .collect::<Vec<u8>>()
    });
    let challenge = pkce_challenge(&verifier);
    if let Ok(mut pending) = state.oauth_pending.lock() {
        pending.retain(|_, p| p.created.elapsed().as_secs() < 900);
        pending.insert(
            state_token.clone(),
            OAuthPending {
                provider_id: provider.id.clone(),
                code_verifier: verifier,
                redirect_uri: redirect_uri.clone(),
                created: Instant::now(),
            },
        );
    }
    let sep = if provider.auth_url.contains('?') { '&' } else { '?' };
    let enc = crate::util::percent_encode;
    let auth_url = format!(
        "{}{}response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        provider.auth_url,
        sep,
        enc(&provider.client_id),
        enc(&redirect_uri),
        enc(&provider.scopes.join(" ")),
        enc(&state_token),
        enc(&challenge),
    );
    Ok(json!({
        "provider": provider.id,
        "authUrl": auth_url,
        "state": state_token,
        "redirectUri": redirect_uri,
        "codeChallengeMethod": "S256",
    }))
}

pub async fn oauth_start(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    match oauth_start_inner(
        &state,
        q.get("provider").map(|s| s.as_str()).unwrap_or(""),
        q.get("redirect_uri").map(|s| s.as_str()).unwrap_or(""),
    ) {
        Ok(v) => json_response(200, v),
        Err((status, message)) => error_response(status, &message),
    }
}

pub async fn oauth_start_post(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    match oauth_start_inner(
        &state,
        body.get("provider").and_then(|v| v.as_str()).unwrap_or(""),
        body.get("redirectUri")
            .or_else(|| body.get("redirect_uri"))
            .and_then(|v| v.as_str())
            .unwrap_or(""),
    ) {
        Ok(v) => json_response(200, v),
        Err((status, message)) => error_response(status, &message),
    }
}

async fn oauth_token_exchange(
    state: &AppState,
    provider_id: &str,
    form: Vec<(String, String)>,
) -> Result<Value, (u16, String)> {
    let provider = state.with_inner(|inner| {
        inner
            .cfg
            .oauth_providers
            .iter()
            .find(|p| p.id == provider_id)
            .cloned()
    });
    let Some(provider) = provider else {
        return Err((404, format!("OAuth provider \"{provider_id}\" is not configured")));
    };
    validate_base_url(&provider.token_url, false).map_err(|e| (403, e))?;
    let mut form = form;
    form.push(("client_id".into(), provider.client_id.clone()));
    if !provider.client_secret_env.is_empty() {
        if let Ok(secret) = std::env::var(&provider.client_secret_env) {
            if !secret.is_empty() {
                form.push(("client_secret".into(), secret));
            }
        }
    }
    let body = form
        .iter()
        .map(|(k, v)| format!("{}={}", crate::util::percent_encode(k), crate::util::percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let resp = state
        .client
        .post(&provider.token_url)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| (502, format!("OAuth token exchange failed: {e}")))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let data: Value = serde_json::from_str(&text).unwrap_or(json!({"raw": text}));
    if !(200..300).contains(&status) {
        let message = data
            .get("error_description")
            .or_else(|| data.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("OAuth token exchange rejected")
            .to_string();
        return Err((status, message));
    }
    save_oauth_token(state, &provider.id, &data).map_err(|e| (500, e))?;
    Ok(json!({
        "ok": true,
        "provider": provider.id,
        "connected": true,
        "tokenType": data.get("token_type").cloned().unwrap_or(json!("Bearer")),
        "expiresIn": data.get("expires_in").cloned().unwrap_or(Value::Null),
        "scope": data.get("scope").cloned().unwrap_or(Value::Null),
        "note": "Access token stored in oauth_tokens.json (0600) and never returned by the API.",
    }))
}

pub async fn oauth_callback(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
    uri: Uri,
) -> Response {
    let _ = uri;
    if let Some(error) = q.get("error") {
        return error_response(400, &format!("OAuth provider returned error: {error}"));
    }
    let code = q.get("code").cloned().unwrap_or_default();
    let state_token = q.get("state").cloned().unwrap_or_default();
    if code.is_empty() || state_token.is_empty() {
        return error_response(400, "OAuth callback needs code and state");
    }
    let pending = state
        .oauth_pending
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&state_token));
    let Some(pending) = pending else {
        return error_response(400, "Unknown or expired OAuth state. Start again via /api/oauth/start.");
    };
    match oauth_token_exchange(
        &state,
        &pending.provider_id,
        vec![
            ("grant_type".into(), "authorization_code".into()),
            ("code".into(), code),
            ("redirect_uri".into(), pending.redirect_uri.clone()),
            ("code_verifier".into(), pending.code_verifier.clone()),
        ],
    )
    .await
    {
        Ok(v) => json_response(200, v),
        Err((status, message)) => error_response(status, &message),
    }
}

pub async fn oauth_device(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let provider_id = body.get("provider").and_then(|v| v.as_str()).unwrap_or("");
    let provider = state.with_inner(|inner| {
        inner
            .cfg
            .oauth_providers
            .iter()
            .find(|p| p.id == provider_id)
            .cloned()
    });
    let Some(provider) = provider else {
        return error_response(404, &format!("OAuth provider \"{provider_id}\" is not configured"));
    };
    if provider.device_url.is_empty() {
        return error_response(400, &format!("OAuth provider \"{provider_id}\" has no deviceUrl configured"));
    }
    if let Err(e) = validate_base_url(&provider.device_url, false) {
        return error_response(403, &e);
    }
    let form = format!(
        "client_id={}&scope={}",
        crate::util::percent_encode(&provider.client_id),
        crate::util::percent_encode(&provider.scopes.join(" "))
    );
    let resp = state
        .client
        .post(&provider.device_url)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(form)
        .send()
        .await;
    match resp {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let mut data: Value = serde_json::from_str(&text).unwrap_or(json!({"raw": text}));
            data["provider"] = json!(provider.id);
            data["poll"] = json!({"method": "POST", "path": "/api/oauth/device/poll",
                                  "body": {"provider": provider.id, "deviceCode": "<device_code from this response>"}});
            json_response(if (200..300).contains(&status) { 200 } else { status }, data)
        }
        Err(e) => error_response(502, &format!("OAuth device request failed: {e}")),
    }
}

pub async fn oauth_device_poll(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let provider_id = body.get("provider").and_then(|v| v.as_str()).unwrap_or("");
    let device_code = body
        .get("deviceCode")
        .or_else(|| body.get("device_code"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if device_code.is_empty() {
        return error_response(400, "device poll needs deviceCode");
    }
    match oauth_token_exchange(
        &state,
        provider_id,
        vec![
            ("grant_type".into(), "urn:ietf:params:oauth:grant-type:device_code".into()),
            ("device_code".into(), device_code.to_string()),
        ],
    )
    .await
    {
        Ok(v) => json_response(200, v),
        Err((status, message)) => {
            // authorization_pending / slow_down are normal poll states.
            let pending = message.contains("authorization_pending") || message.contains("slow_down");
            json_response(
                if pending { 200 } else { status },
                json!({"ok": false, "pending": pending, "error": message}),
            )
        }
    }
}

// Keep expand_env_refs referenced for header/env expansion in mgmt views.
#[allow(dead_code)]
fn _env(v: &str) -> String {
    expand_env_refs(v)
}

/// OAuth refresh with sibling ownership (2.12): only the refresh owner
/// (refreshOwner=true, or the first sibling in the group) may refresh a
/// shared token; siblings read the shared slot.
pub async fn oauth_refresh(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let provider_id = body.get("provider").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let cfg = state.with_inner(|inner| inner.cfg.clone());
    let Some(provider) = cfg.oauth_providers.iter().find(|p| p.id == provider_id).cloned() else {
        return error_response(404, &format!("OAuth provider \"{provider_id}\" is not configured"));
    };
    if provider.shared_login && !provider.sibling_group.is_empty() && !provider.refresh_owner {
        let owner_exists = cfg.oauth_providers.iter().any(|p| {
            p.sibling_group == provider.sibling_group && p.refresh_owner
        });
        let first_sibling = cfg.oauth_providers.iter()
            .find(|p| p.sibling_group == provider.sibling_group)
            .map(|p| p.id.clone());
        if owner_exists || first_sibling.as_deref() != Some(provider_id.as_str()) {
            return error_response(403, &format!(
                "Provider \"{provider_id}\" is not the refresh owner for sibling group \"{}\"; refresh via the owner",
                provider.sibling_group));
        }
    }
    let slot = oauth_token_slot(&cfg, &provider_id);
    let refresh_token = load_oauth_tokens(&state).get(&slot)
        .and_then(|t| t.get("refresh_token")).and_then(|v| v.as_str())
        .unwrap_or("").to_string();
    if refresh_token.is_empty() {
        return error_response(400, &format!(
            "No stored refresh_token for \"{provider_id}\" (slot {slot}); connect via /api/oauth/start first"));
    }
    match oauth_token_exchange(&state, &provider_id, vec![
        ("grant_type".into(), "refresh_token".into()),
        ("refresh_token".into(), refresh_token),
    ]).await {
        Ok(mut v) => {
            v["refreshed"] = json!(true);
            v["tokenSlot"] = json!(slot);
            json_response(200, v)
        }
        Err((status, message)) => error_response(status, &message),
    }
}
