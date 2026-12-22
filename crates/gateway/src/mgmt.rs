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
        "adapters": ["openai-chat", "responses", "anthropic", "gemini", "acp", "freemodels"],
        "features": {
            "combos": true, "weightedRoundRobin": true, "keyPools": true,
            "quota": true, "pricing": true, "structuredOutputValidation": true,
            "reasoningCarryOver": true, "embeddingsRelay": true,
            "imageGenerationRelay": true, "plugins": true, "oauthPkce": true,
            "oauthDevice": true, "mcpStdio": true, "sidecar": true,
            "websocketResponses": true,
            "websocketNote": "GET /v1/responses WebSocket upgrade; send {type:response.create,model,input,...} (legacy alias /v1/responses/ws)",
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
            "POST /api/sidecar/vision", "GET /v1/responses (WebSocket upgrade)",
            "GET /api/catalog", "GET /api/protocols", "GET /api/free-models",
            "POST /api/models/diagnose", "GET /api/accounts",
            "POST /api/bridges/{id}/connect", "POST /api/bridges/{id}/disconnect",
            "GET /api/codex/status", "POST /api/codex/connect",
            "POST /api/codex/disconnect", "POST /api/codex/reload-models",
            "POST /api/codex/shim",
            "POST /api/advisor/consult", "POST /api/delegate",
            "GET /api/messages", "GET /api/feature-flags", "GET /api/debug",
        ],
    })
}

pub async fn capabilities() -> Response {
    json_response(200, capabilities_payload())
}

// ---------- OAuth (built-in presets + user providers, no secrets) ----------
//
// Built-in presets (crate::presets::OAUTH_PRESETS) are merged with the
// user's `oauthProviders` config; a user entry with a preset's id
// overrides it. One-click presets carry only public client ids for
// PKCE/device flows (or, for OpenRouter, no client id at all; for
// ChatGPT, OpenAI's dynamic-registration entrypoint). Own-app
// templates ship endpoints/scopes only and cannot connect until the
// user pastes their own client id. Client secrets are never seeded,
// accepted, or stored inline — only an env-var name for user providers.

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
/// Looks through built-in presets merged with user providers.
pub fn oauth_token_slot(cfg: &crate::config::Config, provider_id: &str) -> String {
    match crate::presets::find_oauth_provider(cfg, provider_id) {
        Some(m) if m.provider.shared_login && !m.provider.sibling_group.is_empty() => {
            format!("group:{}", m.provider.sibling_group)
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

fn stored_oauth_token(state: &AppState, provider_id: &str) -> Option<Value> {
    let slot = state.with_inner(|inner| oauth_token_slot(&inner.cfg, provider_id));
    load_oauth_tokens(state).get(&slot).cloned()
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
    let slot = state.with_inner(|inner| oauth_token_slot(&inner.cfg, provider_id));
    let mut stored = token.clone();
    // Refresh responses may omit fields the connection still needs
    // (ChatGPT issued client id / host id / retained id_token): carry
    // them over from the previous token instead of losing the login.
    if let Some(previous) = all.get(&slot) {
        for key in ["client_id", "ext_agent_host_id", "id_token"] {
            if stored.get(key).is_none() {
                if let Some(v) = previous.get(key) {
                    stored[key] = v.clone();
                }
            }
        }
    }
    stored["storedAt"] = json!(now_iso());
    stored["ownerProvider"] = json!(provider_id);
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

/// Stable per-install identifier persisted next to the tokens (0600):
/// ChatGPT's `ext_agent_host_id` and Kimi's `X-Msh-Device-Id`. These
/// identify this gateway install, never the user.
fn persisted_install_id(state: &AppState, file: &str) -> String {
    let path = state.home.join(file);
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let existing = existing.trim().to_string();
        if existing.len() >= 32 && existing.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return existing;
        }
    }
    let hex = random_hex(16);
    let id = format!(
        "{}-{}-4{}-a{}-{}",
        &hex[0..8], &hex[8..12], &hex[13..16], &hex[17..20], &hex[20..32]
    );
    let _ = std::fs::create_dir_all(&state.home);
    if std::fs::write(&path, &id).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
    id
}

/// Extra headers a preset's endpoints require. Kimi's device/token
/// endpoints route on the X-Msh-* device headers; the platform value
/// must be the Kimi Code product identifier, everything else describes
/// this gateway truthfully.
fn oauth_request_headers(
    state: &AppState,
    merged: &crate::presets::MergedOAuthProvider,
) -> Vec<(String, String)> {
    let mut headers = vec![(
        "user-agent".to_string(),
        format!("UrmateLocalGateway/{VERSION}"),
    )];
    if merged.provider.id == "kimi-code" {
        let hostname = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_else(|_| "urmate-gateway".to_string());
        let hostname: String = hostname
            .chars()
            .filter(|c| c.is_ascii_graphic() || *c == ' ')
            .take(64)
            .collect();
        headers.push(("x-msh-platform".into(), "kimi_code_cli".into()));
        headers.push(("x-msh-version".into(), VERSION.to_string()));
        headers.push(("x-msh-device-name".into(), hostname));
        headers.push((
            "x-msh-device-model".into(),
            format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        ));
        headers.push(("x-msh-os-version".into(), std::env::consts::OS.to_string()));
        headers.push((
            "x-msh-device-id".into(),
            persisted_install_id(state, "oauth_device_id.txt"),
        ));
    }
    headers
}

/// Public view of one OAuth provider (preset, override, or user-only).
/// Never includes a secret value — only the env-var *name* a user
/// provider's secret is read from, and whether it is currently set.
fn oauth_provider_view(
    merged: &crate::presets::MergedOAuthProvider,
    connected: &[String],
) -> Value {
    let p = &merged.provider;
    let preset = merged.preset;
    let flow = preset.map(|x| x.flow).unwrap_or(if p.device_url.is_empty() {
        "pkce"
    } else {
        "device"
    });
    let requires_own_app = preset.map(|x| x.requires_own_app).unwrap_or(false)
        && p.client_id.is_empty();
    // Connect can start right now: a public client id is present, or
    // the flow needs none (OpenRouter).
    let connectable = !p.client_id.is_empty()
        || matches!(flow, "openrouter-pkce" | "cursor-poll" | "command-code" | "orcarouter-pkce" | "manual-token");
    let device_flow = !p.device_url.is_empty();
    // Browser PKCE is only offered where the redirect can actually be
    // registered/accepted; device-only presets (xAI/Kimi/Qwen) do not
    // pretend a browser flow works with our callback.
    let browser_flow = !p.auth_url.is_empty()
        && (matches!(
            flow,
            "chatgpt-dynamic" | "openrouter-pkce" | "pkce" | "own-app-pkce" | "own-app-device"
                | "cursor-poll" | "command-code" | "orcarouter-pkce" | "manual-pkce" | "manual-token"
        ) || preset.map(|x| x.callback_port).unwrap_or(0) > 0);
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
        "builtIn": preset.is_some(),
        "overridden": merged.overridden,
        "flow": flow,
        "preferredFlow": if flow.contains("device") { "device" } else { "pkce" },
        "deviceFlow": device_flow,
        "browserFlow": browser_flow,
        "requiresOwnApp": requires_own_app,
        "oneClick": preset.map(|x| x.one_click()).unwrap_or(false) && !merged.overridden,
        "connectable": connectable,
        "refreshable": flow != "openrouter-pkce",
        "callbackPort": preset.map(|x| x.callback_port).unwrap_or(0),
        "callbackPath": preset.map(|x| x.callback_path).unwrap_or("/callback"),
        "redirectUri": match preset {
            Some(x) if x.callback_port > 0 =>
                format!("http://127.0.0.1:{}{}", x.callback_port, x.callback_path),
            _ => String::new(),
        },
        "description": preset.map(|x| x.description).unwrap_or(""),
        "sourceUrl": preset.map(|x| x.source_url).unwrap_or(""),
        "setupUrl": preset.map(|x| x.setup_url).unwrap_or(""),
    })
}

pub async fn oauth_list(State(state): State<Arc<AppState>>) -> Response {
    let connected = oauth_connected(&state);
    state.with_inner(|inner| {
        json_response(
            200,
            json!({
                "providers": crate::presets::merged_oauth_providers(&inner.cfg).iter()
                    .map(|m| oauth_provider_view(m, &connected)).collect::<Vec<_>>(),
                "note": "Built-in one-click presets use public-client PKCE/device flows (no client secret). Own-app templates need your own registered app's client id. A user oauthProviders entry with a preset's id overrides that preset.",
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
    // OpenRouter's PKCE flow genuinely has no client id; every other
    // provider (including own-app templates) needs one to connect.
    let client_id_optional = existing.map(|p| p.id.as_str()) == Some("openrouter");
    if (client_id.is_empty() && !client_id_optional)
        || client_id.len() > 512
        || client_id.chars().any(|c| c.is_whitespace())
    {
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
    let device_url = validate_oauth_url("deviceUrl", &text("deviceUrl"), false)?;
    // Device-only providers (Kimi/Qwen presets) have no authorize URL.
    let auth_url = validate_oauth_url("authUrl", &text("authUrl"), device_url.is_empty())?;
    Ok(OAuthProvider {
        id,
        name,
        auth_url,
        token_url: validate_oauth_url("tokenUrl", &text("tokenUrl"), true)?,
        device_url,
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

/// POST /api/oauth/providers — add one user OAuth provider to config.json.
/// Built-in preset ids are edited (PUT) instead, which saves an override.
pub async fn oauth_create_provider(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = match parse_body(&bytes) {
        Ok(b) => b,
        Err(e) => return error_response(e.status, &e.message),
    };
    let provider = match oauth_provider_from_body(&body, None) {
        Ok(p) => p,
        Err(e) => return error_response(400, &e),
    };
    if crate::presets::get_oauth_preset(&provider.id).is_some() {
        return error_response(
            409,
            &format!(
                "\"{}\" is a built-in OAuth preset; edit it instead to save your own override",
                provider.id
            ),
        );
    }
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
        let merged = crate::presets::MergedOAuthProvider {
            provider: provider.clone(),
            preset: None,
            overridden: false,
        };
        json_response(201, json!({"provider": oauth_provider_view(&merged, &connected)}))
    })
}

/// PUT /api/oauth/providers/:id — replace one OAuth provider's settings.
/// For a built-in preset this saves a user override (the preset itself
/// is never mutated); for an own-app template this is how the user's
/// own client id is supplied.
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
        crate::presets::find_oauth_provider(&inner.cfg, &id)
    });
    let Some(existing) = existing else {
        return error_response(404, &format!("OAuth provider \"{id}\" is not configured"));
    };
    let provider = match oauth_provider_from_body(&body, Some(&existing.provider)) {
        Ok(p) => p,
        Err(e) => return error_response(400, &e),
    };
    let connected = oauth_connected(&state);
    state.with_inner(|inner| {
        match inner.cfg.oauth_providers.iter().position(|p| p.id == id) {
            Some(pos) => inner.cfg.oauth_providers[pos] = provider.clone(),
            None => inner.cfg.oauth_providers.push(provider.clone()),
        }
        state.persist(inner);
        let merged = crate::presets::find_oauth_provider(&inner.cfg, &id)
            .unwrap_or(crate::presets::MergedOAuthProvider {
                provider: provider.clone(),
                preset: existing.preset,
                overridden: existing.preset.is_some(),
            });
        json_response(200, json!({"provider": oauth_provider_view(&merged, &connected)}))
    })
}

/// DELETE /api/oauth/providers/:id — remove a user provider (its stored
/// token too, unless a sibling still shares the slot), or remove a user
/// override of a built-in preset (reverting to the preset, token kept).
/// A built-in preset itself cannot be removed; disconnect it instead.
pub async fn oauth_delete_provider(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    enum Outcome {
        NotFound,
        BuiltIn,
        Reverted,
        Removed(String, bool),
    }
    let outcome = state.with_inner(|inner| {
        let Some(merged) = crate::presets::find_oauth_provider(&inner.cfg, &id) else {
            return Outcome::NotFound;
        };
        if merged.preset.is_some() && !merged.overridden {
            return Outcome::BuiltIn;
        }
        let slot = oauth_token_slot(&inner.cfg, &id);
        let Some(pos) = inner.cfg.oauth_providers.iter().position(|p| p.id == id) else {
            return Outcome::NotFound;
        };
        inner.cfg.oauth_providers.remove(pos);
        if merged.preset.is_some() {
            state.persist(inner);
            return Outcome::Reverted;
        }
        let slot_still_used = crate::presets::merged_oauth_providers(&inner.cfg)
            .iter()
            .any(|m| oauth_token_slot(&inner.cfg, &m.provider.id) == slot);
        state.persist(inner);
        Outcome::Removed(slot, slot_still_used)
    });
    match outcome {
        Outcome::NotFound => {
            error_response(404, &format!("OAuth provider \"{id}\" is not configured"))
        }
        Outcome::BuiltIn => error_response(
            400,
            &format!(
                "\"{id}\" is a built-in OAuth preset and cannot be removed; disconnect it instead"
            ),
        ),
        Outcome::Reverted => {
            json_response(200, json!({"ok": true, "deleted": id, "revertedToPreset": true, "tokenDeleted": false}))
        }
        Outcome::Removed(slot, slot_still_used) => {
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
    }
}

/// POST /api/oauth/disconnect {provider} — delete the stored token.
/// For a shared-login provider this disconnects every sibling on the slot.
/// Built-in presets disconnect the same way (the preset stays listed).
pub async fn oauth_disconnect(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let provider_id = body.get("provider").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if provider_id.is_empty() {
        return error_response(400, "disconnect needs {provider}");
    }
    let (configured, slot) = state.with_inner(|inner| {
        (
            crate::presets::find_oauth_provider(&inner.cfg, &provider_id).is_some(),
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

fn own_app_error(merged: &crate::presets::MergedOAuthProvider) -> Option<String> {
    if merged.provider.client_id.is_empty()
        && !matches!(merged.preset.map(|p| p.flow),
            Some("openrouter-pkce" | "cursor-poll" | "command-code" | "orcarouter-pkce" | "manual-token"))
    {
        Some(format!(
            "\"{}\" needs your own registered app: create one (see the preset's setup link), then Edit it and paste its client id. No shared client id is seeded for this provider.",
            merged.provider.name
        ))
    } else {
        None
    }
}

fn oauth_start_inner(
    state: &Arc<AppState>,
    provider_id: &str,
    redirect_uri: &str,
) -> Result<Value, (u16, String)> {
    let merged = state.with_inner(|inner| {
        crate::presets::find_oauth_provider(&inner.cfg, provider_id)
    });
    let Some(merged) = merged else {
        return Err((404, format!("OAuth provider \"{provider_id}\" is not configured")));
    };
    let provider = &merged.provider;
    if let Some(message) = own_app_error(&merged) {
        return Err((400, message));
    }
    if provider.auth_url.is_empty() {
        return Err((400, format!(
            "OAuth provider \"{provider_id}\" is device-flow only; use Connect (device code) instead"
        )));
    }
    validate_base_url(&provider.auth_url, false).map_err(|e| (403, e))?;
    let flow = merged.preset.map(|p| p.flow).unwrap_or("pkce");
    let port = state.with_inner(|inner| inner.cfg.settings.port);
    // Sign in with ChatGPT only accepts http://127.0.0.1:<port>/auth/callback
    // (any port, exact host/path), whatever the dashboard suggested.
    let preset_port = merged.preset.map(|x| x.callback_port).unwrap_or(0);
    let preset_path = merged.preset.map(|x| x.callback_path).unwrap_or("/callback");
    let redirect_uri = if preset_port > 0 {
        // Each provider's OAuth completes on its OWN callback port.
        format!("http://127.0.0.1:{preset_port}{preset_path}")
    } else if flow == "chatgpt-dynamic" {
        format!("http://127.0.0.1:{port}/auth/callback")
    } else if flow == "manual-pkce" {
        "https://login.microsoftonline.com/common/oauth2/nativeclient".to_string()
    } else if redirect_uri.is_empty() {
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
    let enc = crate::util::percent_encode;
    let sep = if provider.auth_url.contains('?') { '&' } else { '?' };
    let mut effective_client_id = provider.client_id.clone();
    let mut nonce = String::new();
    let auth_url = match flow {
        "openrouter-pkce" => format!(
            "{}{}callback_url={}&code_challenge={}&code_challenge_method=S256&state={}&key_label={}",
            provider.auth_url,
            sep,
            enc(&redirect_uri),
            enc(&challenge),
            enc(&state_token),
            enc("Urmate Local Gateway"),
        ),
        "chatgpt-dynamic" => {
            // Returning sign-in reuses the issued client id stored with
            // the token; first sign-in registers via dynamic_agent_client.
            let stored = stored_oauth_token(state, provider_id);
            let issued = stored
                .as_ref()
                .and_then(|t| t.get("client_id"))
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty() && *v != "dynamic_agent_client")
                .map(|v| v.to_string());
            let host_id = format!(
                "urn:uuid:{}",
                persisted_install_id(state, "oauth_host_id.txt")
            );
            nonce = random_hex(16);
            let mut url = format!(
                "{}{}response_type=code&redirect_uri={}&scope={}&state={}&nonce={}&code_challenge={}&code_challenge_method=S256&resource={}&ext_agent_host_id={}",
                provider.auth_url,
                sep,
                enc(&redirect_uri),
                enc(&provider.scopes.join(" ")),
                enc(&state_token),
                enc(&nonce),
                enc(&challenge),
                enc("https://api.openai.com/v1"),
                enc(&host_id),
            );
            match &issued {
                Some(client_id) => {
                    effective_client_id = client_id.clone();
                    url.push_str(&format!("&client_id={}", enc(client_id)));
                    if let Some(id_token) = stored
                        .as_ref()
                        .and_then(|t| t.get("id_token"))
                        .and_then(|v| v.as_str())
                        .filter(|v| !v.is_empty())
                    {
                        url.push_str(&format!("&id_token_hint={}", enc(id_token)));
                    }
                }
                None => {
                    effective_client_id = "dynamic_agent_client".to_string();
                    url.push_str(&format!(
                        "&client_id=dynamic_agent_client&agent_name_hint={}",
                        enc("Urmate Local Gateway")
                    ));
                }
            }
            url
        }
        "cursor-poll" => format!(
            "{}{}challenge={}&uuid={}&mode=login&redirectTarget=cli",
            provider.auth_url, sep, enc(&challenge), enc(&state_token)),
        "command-code" => format!(
            "{}{}callback={}&state={}",
            provider.auth_url, sep, enc(&redirect_uri), enc(&state_token)),
        "orcarouter-pkce" => format!(
            "{}{}callback_url={}&code_challenge={}&code_challenge_method=S256&state={}&app_name={}&scope=api",
            provider.auth_url, sep, enc(&redirect_uri), enc(&challenge), enc(&state_token),
            enc("Urmate Local Gateway")),
        "manual-token" if provider.id == "devin" => format!(
            "{}{}response_type=token&client_id={}&redirect_uri=show-auth-token&state={}&prompt=login&no_redirect=true",
            provider.auth_url, sep, enc(&provider.client_id), enc(&state_token)),
        "manual-token" => provider.auth_url.clone(),
        _ => format!(
            "{}{}response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
            provider.auth_url,
            sep,
            enc(&provider.client_id),
            enc(&redirect_uri),
            enc(&provider.scopes.join(" ")),
            enc(&state_token),
            enc(&challenge),
        ),
    };
    if let Ok(mut pending) = state.oauth_pending.lock() {
        pending.retain(|_, p| p.created.elapsed().as_secs() < 900);
        pending.insert(
            state_token.clone(),
            OAuthPending {
                provider_id: provider.id.clone(),
                code_verifier: verifier,
                redirect_uri: redirect_uri.clone(),
                created: Instant::now(),
                client_id: effective_client_id,
                nonce,
            },
        );
    }
    let mut auth_url = auth_url;
    if let Some(preset) = merged.preset {
        for (k, v) in preset.auth_params {
            auth_url.push_str(&format!("&{}={}", enc(k), enc(v)));
        }
        if preset.callback_port > 0 {
            spawn_oauth_callback_listener(state.clone(), preset.callback_port,
                preset.callback_path.to_string(), provider.id.clone());
        }
    }
    if flow == "cursor-poll" {
        if let Ok(mut pending) = state.oauth_pending.lock() {
            // verifier was stored under state_token above; alias for poll
            if let Some(p) = pending.get(&state_token).map(|p| OAuthPending {
                provider_id: p.provider_id.clone(), code_verifier: p.code_verifier.clone(),
                redirect_uri: String::new(), created: Instant::now(),
                client_id: String::new(), nonce: String::new(),
            }) {
                pending.insert(format!("cursor:{state_token}"), p);
            }
        }
    }
    Ok(json!({
        "provider": provider.id,
        "authUrl": auth_url,
        "deviceCode": if flow == "cursor-poll" { json!(state_token) } else { Value::Null },
        "callbackPort": preset_port,
        "state": state_token,
        "redirectUri": redirect_uri,
        "codeChallengeMethod": "S256",
        "flow": flow,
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

/// Save an OpenRouter API key obtained via its PKCE sign-in into the
/// OpenRouter provider row (creating it from the preset if needed), so
/// Connect actually makes models usable.
fn wire_openrouter_provider(state: &AppState, key: &str) -> bool {
    state.with_inner(|inner| {
        if let Some(provider) = inner.cfg.providers.iter_mut().find(|p| p.id == "openrouter") {
            provider.api_key = key.to_string();
            provider.enabled = true;
            state.persist(inner);
            return true;
        }
        let Some(preset) = crate::presets::get_preset("openrouter") else {
            return false;
        };
        inner.cfg.providers.push(crate::config::Provider {
            id: preset.id.to_string(),
            name: preset.name.to_string(),
            adapter: preset.adapter.to_string(),
            base_url: preset.base_url.to_string(),
            api_key: key.to_string(),
            models: preset.models.iter().map(|m| m.to_string()).collect(),
            enabled: true,
            preset_id: Some(preset.id.to_string()),
            ..Default::default()
        });
        state.persist(inner);
        true
    })
}

async fn oauth_token_exchange(
    state: &AppState,
    provider_id: &str,
    form: Vec<(String, String)>,
) -> Result<Value, (u16, String)> {
    oauth_token_exchange_as(state, provider_id, form, None).await
}

/// Exchange a GitHub access token for a Copilot API token
/// (GET api.github.com/copilot_internal/v2/token). The returned
/// `endpoints.api` is only trusted for https *.githubcopilot.com.
/// A loopback token_url (tests/dev mocks) exchanges on that origin.
async fn exchange_copilot_token(
    state: &AppState,
    provider: &crate::config::OAuthProvider,
    github_access: &str,
) -> Result<Value, (u16, String)> {
    let url = if provider.token_url.contains("://127.0.0.1")
        || provider.token_url.contains("://localhost") {
        let origin = provider.token_url.split('/').take(3).collect::<Vec<_>>().join("/");
        format!("{origin}/copilot_internal/v2/token")
    } else {
        "https://api.github.com/copilot_internal/v2/token".to_string()
    };
    let resp = state.client.get(&url)
        .header("authorization", format!("token {github_access}"))
        .header("editor-version", "urmate-local-gateway/0.1.0")
        .header("editor-plugin-version", "urmate-local-gateway/0.1.0")
        .header("copilot-integration-id", "vscode-chat")
        .header("user-agent", "urmate-local-gateway")
        .header("accept", "application/json")
        .send().await
        .map_err(|e| (502, format!("Copilot token exchange failed: {e}")))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let mut data: Value = serde_json::from_str(&text).unwrap_or(json!({}));
    if !(200..300).contains(&status)
        || data.get("token").and_then(|v| v.as_str()).map_or(true, |v| v.is_empty()) {
        return Err((if (200..300).contains(&status) { 502 } else { status },
                    "Copilot token exchange rejected (active Copilot subscription required)".into()));
    }
    let api = data.get("endpoints").and_then(|e| e.get("api"))
        .and_then(|v| v.as_str()).unwrap_or("");
    let trusted = api.starts_with("https://")
        && api.trim_start_matches("https://").split('/').next()
            .map(|h| h == "api.githubcopilot.com" || h.ends_with(".githubcopilot.com"))
            .unwrap_or(false);
    data["apiBaseUrl"] = json!(if trusted { api } else { "https://api.githubcopilot.com" });
    Ok(data)
}

/// Token exchange / device poll / refresh. `client_id_override` is the
/// issued ChatGPT client id from the registration callback; otherwise
/// the stored issued id (refresh) or the configured public client id
/// is used. No client secret is sent unless a user provider names an
/// env var holding their own.
async fn oauth_token_exchange_as(
    state: &AppState,
    provider_id: &str,
    form: Vec<(String, String)>,
    client_id_override: Option<String>,
) -> Result<Value, (u16, String)> {
    let merged = state.with_inner(|inner| {
        crate::presets::find_oauth_provider(&inner.cfg, provider_id)
    });
    let Some(merged) = merged else {
        return Err((404, format!("OAuth provider \"{provider_id}\" is not configured")));
    };
    let provider = merged.provider.clone();
    let flow = merged.preset.map(|p| p.flow).unwrap_or("");
    validate_base_url(&provider.token_url, false).map_err(|e| (403, e))?;
    let headers = oauth_request_headers(state, &merged);

    // OpenRouter exchanges the code for an API key over JSON, with no
    // client id/secret at all.
    if flow == "openrouter-pkce" || flow == "orcarouter-pkce" {
        let get = |key: &str| {
            form.iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let mut request = state
            .client
            .post(&provider.token_url)
            .header("content-type", "application/json")
            .header("accept", "application/json");
        for (name, value) in &headers {
            request = request.header(name.as_str(), value.as_str());
        }
        let resp = request
            .body(
                json!({
                    "code": get("code"),
                    "code_verifier": get("code_verifier"),
                    "code_challenge_method": "S256",
                })
                .to_string(),
            )
            .send()
            .await
            .map_err(|e| (502, format!("OAuth token exchange failed: {e}")))?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        let data: Value = serde_json::from_str(&text).unwrap_or(json!({"raw": text}));
        let key = data
            .get("key")
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())
            .map(|v| v.to_string());
        let Some(key) = key else {
            let message = data
                .get("error_description")
                .or_else(|| data.get("error"))
                .and_then(|v| v.as_str())
                .unwrap_or("OpenRouter key exchange rejected")
                .to_string();
            return Err((if (200..300).contains(&status) { 502 } else { status }, message));
        };
        let wired = flow == "openrouter-pkce" && wire_openrouter_provider(state, &key);
        save_oauth_token(
            state,
            &provider.id,
            &json!({"access_token": key, "token_type": "api_key"}),
        )
        .map_err(|e| (500, e))?;
        return Ok(json!({
            "ok": true,
            "provider": provider.id,
            "connected": true,
            "tokenType": "api_key",
            "expiresIn": Value::Null,
            "scope": Value::Null,
            "providerWired": wired,
            "note": if wired {
                "API key saved into your OpenRouter provider and stored in oauth_tokens.json (0600); never returned by the API."
            } else {
                "API key stored in oauth_tokens.json (0600) and never returned by the API."
            },
        }));
    }

    let stored_client_id = if flow == "chatgpt-dynamic" {
        stored_oauth_token(state, provider_id)
            .and_then(|t| t.get("client_id").and_then(|v| v.as_str()).map(|v| v.to_string()))
            .filter(|v| !v.is_empty() && v != "dynamic_agent_client")
    } else {
        None
    };
    let client_id = client_id_override
        .clone()
        .or(stored_client_id)
        .unwrap_or_else(|| provider.client_id.clone());
    let mut form = form;
    form.push(("client_id".into(), client_id.clone()));
    if let Some(preset) = merged.preset {
        for (key, value) in preset.token_params {
            form.push((key.to_string(), value.to_string()));
        }
    }
    if flow == "chatgpt-dynamic"
        && !form.iter().any(|(k, _)| k == "resource")
    {
        form.push(("resource".into(), "https://api.openai.com/v1".into()));
    }
    // Anthropic's public-client exchange is JSON (grant_type,
    // client_id, code, state, redirect_uri, code_verifier) and never
    // carries a secret, even if an override names a secret env var.
    let anthropic_json = matches!(provider.id.as_str(), "anthropic" | "anthropic2");
    if !anthropic_json && !provider.client_secret_env.is_empty() {
        if let Ok(secret) = std::env::var(&provider.client_secret_env) {
            if !secret.is_empty() {
                form.push(("client_secret".into(), secret));
            }
        }
    }
    let (body, content_type) = if anthropic_json {
        let mut obj = serde_json::Map::new();
        for (k, v) in &form {
            if matches!(k.as_str(), "grant_type" | "client_id" | "code" | "state"
                        | "redirect_uri" | "code_verifier" | "refresh_token") {
                obj.insert(k.clone(), json!(v));
            }
        }
        (Value::Object(obj).to_string(), "application/json")
    } else {
        (form.iter()
            .map(|(k, v)| format!("{}={}", crate::util::percent_encode(k), crate::util::percent_encode(v)))
            .collect::<Vec<_>>().join("&"),
         "application/x-www-form-urlencoded")
    };
    let mut request = state
        .client
        .post(&provider.token_url)
        .header("content-type", content_type)
        .header("accept", "application/json");
    for (name, value) in &headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let resp = request
        .body(body)
        .send()
        .await
        .map_err(|e| (502, format!("OAuth token exchange failed: {e}")))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let mut data: Value = serde_json::from_str(&text).unwrap_or(json!({"raw": text}));
    // Some providers (GitHub) report OAuth errors with HTTP 200.
    let oauth_error = data
        .get("error")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string());
    if !(200..300).contains(&status) || oauth_error.is_some() {
        let description = data
            .get("error_description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let message = match (oauth_error, description.is_empty()) {
            (Some(error), false) => format!("{error}: {description}"),
            (Some(error), true) => error,
            (None, false) => description,
            (None, true) => "OAuth token exchange rejected".to_string(),
        };
        return Err((if (200..300).contains(&status) { 400 } else { status }, message));
    }
    if data.get("access_token").and_then(|v| v.as_str()).map_or(true, |v| v.is_empty()) {
        return Err((502, "OAuth token response contained no access_token".into()));
    }
    if provider.id == "github-copilot" {
        // The GitHub grant is not the inference credential: exchange
        // it for the short-lived Copilot API token and keep the
        // durable GitHub grant (refresh token, else the GitHub access
        // token itself) as refresh_token for re-exchange.
        let github_access = data["access_token"].as_str().unwrap_or_default().to_string();
        let durable = data.get("refresh_token").and_then(|v| v.as_str())
            .filter(|v| !v.is_empty()).unwrap_or(&github_access).to_string();
        let copilot = exchange_copilot_token(state, &provider, &github_access).await?;
        data = json!({
            "access_token": copilot["token"],
            "refresh_token": durable,
            "token_type": "Bearer",
            "expires_in": copilot.get("refresh_in").cloned().unwrap_or(Value::Null),
            "expires_at": copilot.get("expires_at").cloned().unwrap_or(Value::Null),
            "apiBaseUrl": copilot["apiBaseUrl"],
            "scope": data.get("scope").cloned().unwrap_or(json!("read:user")),
        });
    }
    if flow == "chatgpt-dynamic" {
        data["client_id"] = json!(client_id);
        data["ext_agent_host_id"] = json!(format!(
            "urn:uuid:{}",
            persisted_install_id(state, "oauth_host_id.txt")
        ));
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
    // ChatGPT dynamic registration: the callback issues the client id
    // the exchange must use. `dynamic_agent_client` itself never
    // exchanges. On re-sign-in a different issued id is rejected.
    let mut client_id_override = None;
    if pending.client_id == "dynamic_agent_client" {
        match q.get("client_id").filter(|v| !v.is_empty()) {
            Some(issued) => client_id_override = Some(issued.clone()),
            None => {
                return error_response(
                    400,
                    "ChatGPT registration callback carried no issued client_id; registration incomplete, start again",
                )
            }
        }
    } else if !pending.client_id.is_empty() {
        if let Some(returned) = q.get("client_id").filter(|v| !v.is_empty()) {
            if *returned != pending.client_id {
                return error_response(
                    400,
                    "OAuth callback client_id does not match the pending sign-in; start again",
                );
            }
            client_id_override = Some(returned.clone());
        }
    }
    let mut exchange_form = vec![
        ("grant_type".into(), "authorization_code".into()),
        ("code".into(), code),
        ("redirect_uri".into(), pending.redirect_uri.clone()),
        ("code_verifier".into(), pending.code_verifier.clone()),
    ];
    if matches!(pending.provider_id.as_str(), "anthropic" | "anthropic2") {
        exchange_form.push(("state".into(), state_token.clone()));
    }
    match oauth_token_exchange_as(
        &state,
        &pending.provider_id,
        exchange_form,
        client_id_override,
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
    let merged = state.with_inner(|inner| {
        crate::presets::find_oauth_provider(&inner.cfg, provider_id)
    });
    let Some(merged) = merged else {
        return error_response(404, &format!("OAuth provider \"{provider_id}\" is not configured"));
    };
    if let Some(message) = own_app_error(&merged) {
        return error_response(400, &message);
    }
    let provider = merged.provider.clone();
    if provider.device_url.is_empty() {
        return error_response(400, &format!("OAuth provider \"{provider_id}\" has no deviceUrl configured"));
    }
    if let Err(e) = validate_base_url(&provider.device_url, false) {
        return error_response(403, &e);
    }
    if merged.preset.map(|p| p.flow) == Some("kiro-device") {
        // Kiro social device authorization is JSON, clientId kiro-cli.
        let resp = state.client.post(&provider.device_url)
            .header("content-type", "application/json").header("accept", "application/json")
            .body(json!({"clientId": "kiro-cli", "loginProvider": "Google"}).to_string())
            .send().await;
        return match resp {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let text = resp.text().await.unwrap_or_default();
                let mut data: Value = serde_json::from_str(&text).unwrap_or(json!({"raw": text}));
                // Normalize to the dashboard's device shape.
                if data.get("device_code").is_none() {
                    if let Some(dc) = data.get("deviceCode").cloned() { data["device_code"] = dc; }
                }
                if data.get("user_code").is_none() {
                    if let Some(uc) = data.get("userCode").cloned() { data["user_code"] = uc; }
                }
                if data.get("verification_uri").is_none() {
                    if let Some(v) = data.get("verificationUriComplete")
                        .or_else(|| data.get("verificationUri")).cloned() {
                        data["verification_uri"] = v;
                    }
                }
                data["provider"] = json!(provider.id);
                json_response(if (200..300).contains(&status) { 200 } else { status }, data)
            }
            Err(e) => error_response(502, &format!("OAuth device request failed: {e}")),
        };
    }
    let mut form: Vec<(String, String)> = vec![("client_id".into(), provider.client_id.clone())];
    if !provider.scopes.is_empty() {
        form.push(("scope".into(), provider.scopes.join(" ")));
    }
    if let Some(preset) = merged.preset {
        for (key, value) in preset.device_params {
            form.push((key.to_string(), value.to_string()));
        }
    }
    // Qwen's device flow is PKCE-bound: challenge now, verifier at poll
    // time (kept server-side, keyed by the device code).
    let device_pkce = merged.preset.map(|p| p.device_pkce).unwrap_or(false);
    let mut verifier = String::new();
    if device_pkce {
        verifier = crate::features::base64url(&{
            let hex = random_hex(32);
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0))
                .collect::<Vec<u8>>()
        });
        form.push(("code_challenge".into(), pkce_challenge(&verifier)));
        form.push(("code_challenge_method".into(), "S256".into()));
    }
    let body = form
        .iter()
        .map(|(k, v)| format!("{}={}", crate::util::percent_encode(k), crate::util::percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let mut request = state
        .client
        .post(&provider.device_url)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json");
    for (name, value) in oauth_request_headers(&state, &merged) {
        request = request.header(name.as_str(), value.as_str());
    }
    let resp = request.body(body).send().await;
    match resp {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let mut data: Value = serde_json::from_str(&text).unwrap_or(json!({"raw": text}));
            if (200..300).contains(&status) && device_pkce {
                if let Some(device_code) = data
                    .get("device_code")
                    .and_then(|v| v.as_str())
                    .filter(|v| !v.is_empty())
                    .map(|v| v.to_string())
                {
                    if let Ok(mut pending) = state.oauth_pending.lock() {
                        pending.retain(|_, p| p.created.elapsed().as_secs() < 1800);
                        pending.insert(
                            format!("device:{device_code}"),
                            OAuthPending {
                                provider_id: provider.id.clone(),
                                code_verifier: verifier,
                                redirect_uri: String::new(),
                                created: Instant::now(),
                                client_id: String::new(),
                                nonce: String::new(),
                            },
                        );
                    }
                }
            }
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
    // Cursor poll: deviceCode carries "<uuid>:<verifier>" from start.
    {
        let is_cursor = state.with_inner(|inner| {
            crate::presets::find_oauth_provider(&inner.cfg, provider_id)
                .and_then(|m| m.preset).map(|p| p.flow) == Some("cursor-poll")
        });
        if is_cursor {
            let pending = state.oauth_pending.lock().ok()
                .and_then(|map| map.get(&format!("cursor:{device_code}"))
                    .map(|p| p.code_verifier.clone()));
            let Some(verifier) = pending else {
                return error_response(400, "Unknown or expired Cursor sign-in; start again");
            };
            let url = format!("https://api2.cursor.sh/auth/poll?uuid={}&verifier={}",
                crate::util::percent_encode(device_code), crate::util::percent_encode(&verifier));
            return match state.client.get(&url).header("accept", "application/json").send().await {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let text = resp.text().await.unwrap_or_default();
                    let data: Value = serde_json::from_str(&text).unwrap_or(json!({}));
                    let access = data.get("accessToken").or_else(|| data.get("access_token"))
                        .and_then(|v| v.as_str()).unwrap_or("").to_string();
                    if access.is_empty() {
                        let pending_poll = status == 404 || status == 202;
                        return json_response(if pending_poll { 200 } else { status },
                            json!({"ok": false, "pending": pending_poll,
                                   "error": if pending_poll { "authorization_pending" } else { "Cursor sign-in rejected" }}));
                    }
                    let refresh = data.get("refreshToken").or_else(|| data.get("refresh_token"))
                        .and_then(|v| v.as_str()).unwrap_or(&access).to_string();
                    let _ = save_oauth_token(&state, provider_id,
                        &json!({"access_token": access, "refresh_token": refresh, "token_type": "Bearer"}));
                    if let Ok(mut map) = state.oauth_pending.lock() {
                        map.remove(&format!("cursor:{device_code}"));
                    }
                    json_response(200, json!({"ok": true, "provider": provider_id, "connected": true}))
                }
                Err(e) => error_response(502, &format!("Cursor poll failed: {e}")),
            };
        }
        let is_kiro = state.with_inner(|inner| {
            crate::presets::find_oauth_provider(&inner.cfg, provider_id)
                .and_then(|m| m.preset).map(|p| p.flow) == Some("kiro-device")
        });
        if is_kiro {
            let resp = state.client
                .post("https://prod.us-east-1.auth.desktop.kiro.dev/oauth/device/poll")
                .header("content-type", "application/json").header("accept", "application/json")
                .body(json!({"clientId": "kiro-cli", "deviceCode": device_code}).to_string())
                .send().await;
            return match resp {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let text = resp.text().await.unwrap_or_default();
                    let data: Value = serde_json::from_str(&text).unwrap_or(json!({}));
                    let access = data.get("accessToken").or_else(|| data.get("access_token"))
                        .and_then(|v| v.as_str()).unwrap_or("").to_string();
                    if access.is_empty() {
                        let pending_poll = status == 400 || status == 404 || status == 202;
                        return json_response(if pending_poll { 200 } else { status },
                            json!({"ok": false, "pending": pending_poll, "error": "authorization_pending"}));
                    }
                    let refresh = data.get("refreshToken").or_else(|| data.get("refresh_token"))
                        .and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let _ = save_oauth_token(&state, provider_id,
                        &json!({"access_token": access, "refresh_token": refresh, "token_type": "Bearer"}));
                    json_response(200, json!({"ok": true, "provider": provider_id, "connected": true}))
                }
                Err(e) => error_response(502, &format!("Kiro poll failed: {e}")),
            };
        }
    }
    let pending_key = format!("device:{device_code}");
    let verifier = state
        .oauth_pending
        .lock()
        .ok()
        .and_then(|map| map.get(&pending_key).map(|p| p.code_verifier.clone()))
        .unwrap_or_default();
    let mut form = vec![
        ("grant_type".into(), "urn:ietf:params:oauth:grant-type:device_code".into()),
        ("device_code".into(), device_code.to_string()),
    ];
    if !verifier.is_empty() {
        form.push(("code_verifier".into(), verifier));
    }
    match oauth_token_exchange(&state, provider_id, form).await {
        Ok(v) => {
            if let Ok(mut pending) = state.oauth_pending.lock() {
                pending.remove(&pending_key);
            }
            json_response(200, v)
        }
        Err((status, message)) => {
            // authorization_pending / slow_down are normal poll states.
            let pending = message.contains("authorization_pending") || message.contains("slow_down");
            if !pending {
                if let Ok(mut map) = state.oauth_pending.lock() {
                    map.remove(&pending_key);
                }
            }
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
    let Some(merged) = crate::presets::find_oauth_provider(&cfg, &provider_id) else {
        return error_response(404, &format!("OAuth provider \"{provider_id}\" is not configured"));
    };
    let provider = merged.provider.clone();
    if merged.preset.map(|p| p.flow) == Some("openrouter-pkce") {
        return error_response(
            400,
            "OpenRouter sign-in returns an API key, which does not refresh; reconnect to mint a new key",
        );
    }
    if provider.shared_login && !provider.sibling_group.is_empty() && !provider.refresh_owner {
        let all = crate::presets::merged_oauth_providers(&cfg);
        let owner_exists = all.iter().any(|m| {
            m.provider.sibling_group == provider.sibling_group && m.provider.refresh_owner
        });
        let first_sibling = all.iter()
            .find(|m| m.provider.sibling_group == provider.sibling_group)
            .map(|m| m.provider.id.clone());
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
            "No stored refresh_token for \"{provider_id}\" (slot {slot}); connect first"));
    }
    // Copilot with a classic GitHub grant: the stored refresh_token
    // IS the durable GitHub access token, so re-exchange it directly
    // instead of sending it as an OAuth refresh grant. Expiring-token
    // grants (ghr_) go through the normal refresh exchange below,
    // which re-exchanges for a Copilot token on success.
    if provider_id == "github-copilot" && !refresh_token.starts_with("ghr_") {
        return match exchange_copilot_token(&state, &provider, &refresh_token).await {
            Ok(copilot) => {
                let data = json!({
                    "access_token": copilot["token"],
                    "refresh_token": refresh_token,
                    "token_type": "Bearer",
                    "expires_in": copilot.get("refresh_in").cloned().unwrap_or(Value::Null),
                    "expires_at": copilot.get("expires_at").cloned().unwrap_or(Value::Null),
                    "apiBaseUrl": copilot["apiBaseUrl"],
                });
                match save_oauth_token(&state, &provider_id, &data) {
                    Ok(()) => json_response(200, json!({
                        "ok": true, "provider": provider_id, "connected": true,
                        "refreshed": true, "tokenSlot": slot })),
                    Err(e) => error_response(500, &e),
                }
            }
            Err((status, message)) => error_response(status, &message),
        };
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


/// Per-provider OAuth callback listener: each browser-flow provider
/// completes on ITS OWN port/path (e.g. 1455/auth/callback,
/// 54545/callback, 5959/callback, 51121/callback, 51733/callback,
/// 56121/callback). One-shot: serves until the matching callback
/// arrives or 15 minutes pass, then closes. Command Code POSTs JSON
/// {apiKey,userId,state}; others GET ?code&state.
fn spawn_oauth_callback_listener(
    state: Arc<AppState>, port: u16, path: String, provider_id: String,
) {
    tokio::spawn(async move {
        let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("oauth callback listener {provider_id} port {port}: {e}");
                return;
            }
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(900);
        loop {
            let accepted = tokio::time::timeout_at(deadline, listener.accept()).await;
            let Ok(Ok((mut stream, _))) = accepted else { return };
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = vec![0u8; 65536];
            let n = match stream.read(&mut buf).await { Ok(n) => n, Err(_) => continue };
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();
            let mut parts = raw.splitn(2, "\r\n\r\n");
            let head = parts.next().unwrap_or("").to_string();
            let body = parts.next().unwrap_or("").to_string();
            let request_line = head.lines().next().unwrap_or("").to_string();
            let mut it = request_line.split_whitespace();
            let method = it.next().unwrap_or("").to_string();
            let target = it.next().unwrap_or("").to_string();
            let (req_path, query) = match target.split_once('?') {
                Some((a, b)) => (a.to_string(), b.to_string()),
                None => (target.clone(), String::new()),
            };
            let cors = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\n";
            if method == "OPTIONS" {
                let _ = stream.write_all(format!("HTTP/1.1 204 No Content\r\n{cors}Content-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
                continue;
            }
            if req_path != path {
                let _ = stream.write_all(format!("HTTP/1.1 404 Not Found\r\n{cors}Content-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
                continue;
            }
            let mut params: HashMap<String, String> = HashMap::new();
            for pair in query.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    params.insert(k.to_string(), crate::util::percent_decode(v));
                }
            }
            // Command Code: POST JSON carrying the API key directly.
            if method == "POST" {
                if let Ok(v) = serde_json::from_str::<Value>(&body) {
                    let st = v.get("state").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let api_key = v.get("apiKey").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let pending = state.oauth_pending.lock().ok()
                        .and_then(|mut m| m.remove(&st));
                    if pending.is_some() && !api_key.is_empty() {
                        let _ = save_oauth_token(&state, &provider_id, &json!({
                            "access_token": api_key, "refresh_token": api_key,
                            "token_type": "api_key",
                            "accountId": v.get("userId").cloned().unwrap_or(Value::Null),
                        }));
                        let payload = "{\"success\":true}";
                        let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\n{cors}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).as_bytes()).await;
                        return;
                    }
                }
                let payload = "{\"success\":false}";
                let _ = stream.write_all(format!("HTTP/1.1 400 Bad Request\r\n{cors}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).as_bytes()).await;
                continue;
            }
            // Standard GET ?code&state — reuse the gateway callback logic
            // by exchanging directly with the pending PKCE verifier.
            let code = params.get("code").cloned().unwrap_or_default();
            let st = params.get("state").cloned().unwrap_or_default();
            let pending = state.oauth_pending.lock().ok()
                .and_then(|mut m| m.remove(&st));
            let html_ok = "<!doctype html><html><body style=\"font-family:sans-serif;background:#0a0a0a;color:#eee;text-align:center;padding-top:15vh\"><h2>Sign-in complete</h2><p>You can close this tab and return to Urmate Local Gateway.</p></body></html>";
            let html_err = "<!doctype html><html><body style=\"font-family:sans-serif;background:#0a0a0a;color:#eee;text-align:center;padding-top:15vh\"><h2>Sign-in failed</h2><p>Return to Urmate Local Gateway and try again.</p></body></html>";
            let Some(pending) = pending else {
                let _ = stream.write_all(format!("HTTP/1.1 400 Bad Request\r\n{cors}Content-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html_err}", html_err.len()).as_bytes()).await;
                continue;
            };
            if code.is_empty() {
                let _ = stream.write_all(format!("HTTP/1.1 400 Bad Request\r\n{cors}Content-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html_err}", html_err.len()).as_bytes()).await;
                continue;
            }
            let mut exchange_form = vec![
                ("grant_type".into(), "authorization_code".into()),
                ("code".into(), code),
                ("redirect_uri".into(), pending.redirect_uri.clone()),
                ("code_verifier".into(), pending.code_verifier.clone()),
            ];
            if matches!(pending.provider_id.as_str(), "anthropic" | "anthropic2") {
                exchange_form.push(("state".into(), st.clone()));
            }
            let result = oauth_token_exchange_as(&state, &pending.provider_id,
                exchange_form, None).await;
            let (status, html) = if result.is_ok() { ("200 OK", html_ok) } else { ("400 Bad Request", html_err) };
            let _ = stream.write_all(format!("HTTP/1.1 {status}\r\n{cors}Content-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len()).as_bytes()).await;
            return;
        }
    });
}

/// POST /api/oauth/manual {provider, value} — finish manual flows:
/// M365 paste of final redirect URL/code (exchanged with pending PKCE),
/// Devin/Zed/WorkBuddy/DeepSeek paste of the shown token.
pub async fn oauth_manual(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let provider_id = body.get("provider").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let value = body.get("value").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if provider_id.is_empty() || value.is_empty() {
        return error_response(400, "manual sign-in needs provider and value");
    }
    let merged = state.with_inner(|inner| {
        crate::presets::find_oauth_provider(&inner.cfg, &provider_id)
    });
    let Some(merged) = merged else {
        return error_response(404, &format!("OAuth provider \"{provider_id}\" is not configured"));
    };
    let flow = merged.preset.map(|p| p.flow).unwrap_or("");
    if matches!(flow, "manual-pkce" | "pkce" | "own-app-pkce") {
        // Extract code (+state) from pasted URL, code#state, or bare code.
        let mut code = value.clone();
        let mut st = String::new();
        if let Some((_, q)) = value.split_once('?') {
            for pair in q.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    match k {
                        "code" => code = crate::util::percent_decode(v),
                        "state" => st = crate::util::percent_decode(v),
                        _ => {}
                    }
                }
            }
        }
        if let Some((c, frag)) = code.clone().split_once('#') {
            if !c.is_empty() { code = c.to_string(); }
            if st.is_empty() && !frag.is_empty() { st = frag.to_string(); }
        }
        let pending = state.oauth_pending.lock().ok().and_then(|mut m| {
            if !st.is_empty() { m.remove(&st) } else {
                let key = m.iter().find(|(_, p)| p.provider_id == provider_id)
                    .map(|(k, _)| k.clone());
                key.and_then(|k| m.remove(&k))
            }
        });
        let Some(pending) = pending else {
            return error_response(400, "No pending sign-in for this provider; click Connect first, then paste");
        };
        let mut exchange_form = vec![
            ("grant_type".into(), "authorization_code".into()),
            ("code".into(), code),
            ("redirect_uri".into(), pending.redirect_uri.clone()),
            ("code_verifier".into(), pending.code_verifier.clone()),
        ];
        if matches!(provider_id.as_str(), "anthropic" | "anthropic2") && !st.is_empty() {
            exchange_form.push(("state".into(), st));
        }
        return match oauth_token_exchange_as(&state, &provider_id, exchange_form, None).await {
            Ok(v) => json_response(200, v),
            Err((status, message)) => error_response(status, &message),
        };
    }
    if flow != "manual-token" {
        return error_response(400, "This provider does not use manual paste sign-in");
    }
    // Token may arrive inside a pasted URL.
    let mut token = value.clone();
    for key in ["token=", "access_token=", "auth_token="] {
        if let Some(idx) = value.find(key) {
            token = value[idx + key.len()..].split(['&', '#', ' ', '"']).next()
                .unwrap_or("").to_string();
            token = crate::util::percent_decode(&token);
            break;
        }
    }
    if token.len() < 8 || token.chars().any(|c| c.is_whitespace()) {
        return error_response(400, "That does not look like a usable token");
    }
    match save_oauth_token(&state, &provider_id, &json!({
        "access_token": token, "refresh_token": token, "token_type": "Bearer",
    })) {
        Ok(()) => json_response(200, json!({"ok": true, "provider": provider_id, "connected": true})),
        Err(e) => error_response(500, &e),
    }
}
