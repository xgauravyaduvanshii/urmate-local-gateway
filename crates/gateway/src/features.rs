//! Platform features: error taxonomy, SSRF guard, combos (weighted
//! round-robin), pricing/cost, quota windows, structured-output
//! validation, OAuth PKCE helpers and plugin manifests.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::config::{expand_env_refs, Combo, Config, Price};
use crate::util::now_unix;

// ---------- error taxonomy ----------

/// Stable machine-readable error code for a status (+ optional message hints).
pub fn error_code(status: u16, message: &str) -> &'static str {
    let m = message.to_lowercase();
    if m.contains("ssrf") || m.contains("metadata") && m.contains("blocked") {
        return "ssrf_blocked";
    }
    if m.contains("no enabled provider") {
        return "no_provider_configured";
    }
    if m.contains("is disabled") {
        return "provider_disabled";
    }
    if m.contains("timed out") || m.contains("timeout") {
        return "upstream_timeout";
    }
    if m.contains("cannot reach") {
        return "upstream_unreachable";
    }
    if m.contains("context") && (m.contains("length") || m.contains("too long")) {
        return "context_length_exceeded";
    }
    if m.contains("not configured") {
        return "not_configured";
    }
    match status {
        400 => "invalid_request",
        401 => "unauthorized",
        403 => "forbidden",
        404 => "not_found",
        409 => "conflict",
        413 => "payload_too_large",
        426 => "upgrade_required",
        429 => "rate_limited",
        500 => "internal_error",
        501 => "not_implemented",
        502 => "upstream_error",
        503 => "service_unavailable",
        504 => "upstream_timeout",
        _ if status >= 500 => "upstream_error",
        _ => "invalid_request",
    }
}

pub fn error_type(status: u16) -> &'static str {
    match status {
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        429 => "rate_limit_error",
        400 | 409 | 413 | 426 => "invalid_request_error",
        _ => "api_error",
    }
}

pub fn is_retryable(status: u16) -> bool {
    matches!(status, 401 | 408 | 429) || status >= 500
}

// ---------- SSRF guard ----------

/// Extract (scheme, host, port) from a URL without a url-parser dependency.
pub fn parse_url_host(url: &str) -> Option<(String, String, Option<u16>)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if let Some(stripped) = authority.strip_prefix('[') {
        let (host, tail) = stripped.split_once(']')?;
        let port = tail.strip_prefix(':').and_then(|p| p.parse().ok());
        return Some((scheme.to_lowercase(), host.to_lowercase(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() => {
            Some((scheme.to_lowercase(), host.to_lowercase(), port.parse().ok()))
        }
        _ => Some((scheme.to_lowercase(), authority.to_lowercase(), None)),
    }
}

fn ipv4_octets(host: &str) -> Option<[u8; 4]> {
    // Handles dotted decimal plus integer/hex/octal single-number forms.
    if let Ok(n) = host.parse::<u32>() {
        return Some(n.to_be_bytes());
    }
    if let Some(hex) = host.strip_prefix("0x") {
        if let Ok(n) = u32::from_str_radix(hex, 16) {
            return Some(n.to_be_bytes());
        }
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0u8; 4];
    for (i, part) in parts.iter().enumerate() {
        let v = if let Some(hex) = part.strip_prefix("0x") {
            u32::from_str_radix(hex, 16).ok()?
        } else if part.len() > 1 && part.starts_with('0') {
            u32::from_str_radix(part, 8).ok()?
        } else {
            part.parse::<u32>().ok()?
        };
        if v > 255 {
            return None;
        }
        out[i] = v as u8;
    }
    Some(out)
}

pub fn is_metadata_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_lowercase();
    if matches!(
        host.as_str(),
        "metadata.google.internal" | "metadata" | "instance-data"
    ) {
        return true;
    }
    if let Some(ip) = ipv4_octets(&host) {
        // Cloud metadata endpoints + whole link-local range.
        return ip[0] == 169 && ip[1] == 254
            || ip == [100, 100, 100, 200]
            || ip == [192, 0, 0, 192];
    }
    // IPv6 metadata / link-local.
    host == "fd00:ec2::254" || host.starts_with("fe80:")
}

/// Reject provider base URLs pointing at cloud metadata endpoints unless
/// the provider explicitly opts in with `allowLocal`. Loopback/private
/// LAN providers (local Ollama etc.) stay allowed — this is a local
/// gateway. Note: DNS names are checked literally; a name resolving to a
/// metadata IP via DNS rebinding is out of scope for this guard.
pub fn validate_base_url(url: &str, allow_local: bool) -> Result<(), String> {
    let (scheme, host, _) =
        parse_url_host(url).ok_or_else(|| format!("invalid baseUrl: {url}"))?;
    if scheme != "http" && scheme != "https" {
        return Err(format!("baseUrl scheme must be http/https: {url}"));
    }
    if host.is_empty() {
        return Err(format!("baseUrl has no host: {url}"));
    }
    if !allow_local && is_metadata_host(&host) {
        return Err(format!(
            "SSRF guard: baseUrl host \"{host}\" is a cloud metadata endpoint and is blocked. \
             Set allowLocal=true on the provider only if this is intentional local development."
        ));
    }
    Ok(())
}

// ---------- combos: smooth weighted round-robin ----------

/// One smooth-WRR step (nginx algorithm). `current` is per-target state,
/// mutated in place; returns the picked index.
pub fn smooth_wrr_pick(weights: &[u32], current: &mut [i64]) -> usize {
    let total: i64 = weights.iter().map(|w| *w as i64).sum();
    let mut best = 0usize;
    for i in 0..weights.len() {
        current[i] += weights[i] as i64;
        if current[i] > current[best] {
            best = i;
        }
    }
    current[best] -= total;
    best
}

pub fn find_combo<'a>(cfg: &'a Config, requested: &str) -> Option<&'a Combo> {
    let want = requested.trim();
    let bare = want.strip_prefix("combo/").unwrap_or(want);
    cfg.combos
        .iter()
        .find(|c| c.enabled && (c.id == bare || c.name == bare || want == format!("combo/{}", c.id)))
}

// ---------- pricing / cost ----------

pub fn price_for<'a>(
    pricing: &'a [Price],
    provider: &str,
    model: &str,
    display: &str,
) -> Option<&'a Price> {
    let provider_wild = format!("{provider}/*");
    pricing
        .iter()
        .find(|p| p.model == display)
        .or_else(|| pricing.iter().find(|p| p.model == model))
        .or_else(|| pricing.iter().find(|p| p.model == provider_wild))
        .or_else(|| pricing.iter().find(|p| p.model == "*"))
}

pub fn cost_for(
    pricing: &[Price],
    provider: &str,
    model: &str,
    display: &str,
    prompt_tokens: i64,
    completion_tokens: i64,
) -> Option<f64> {
    let p = price_for(pricing, provider, model, display)?;
    Some(
        (prompt_tokens as f64 * p.input_per_1m + completion_tokens as f64 * p.output_per_1m)
            / 1_000_000.0,
    )
}

// ---------- time / quota ----------

/// Parse `2026-12-22T04:43:04.000Z` (our now_iso shape) to unix seconds.
pub fn parse_iso_unix(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |from: usize, to: usize| ts.get(from..to)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    // Days-from-civil (Howard Hinnant).
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let mp = if mo > 2 { mo - 3 } else { mo + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + sec)
}

fn window_stats(entries: &[Value], since: i64) -> Value {
    let (mut requests, mut errors, mut prompt, mut completion, mut total, mut cost) =
        (0i64, 0i64, 0i64, 0i64, 0i64, 0f64);
    let mut by_provider: BTreeMap<String, Value> = BTreeMap::new();
    for e in entries {
        let ts = e
            .get("ts")
            .and_then(|v| v.as_str())
            .and_then(parse_iso_unix)
            .unwrap_or(0);
        if ts < since {
            continue;
        }
        requests += 1;
        let status = e.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
        if status >= 400 {
            errors += 1;
        }
        prompt += e.get("promptTokens").and_then(|v| v.as_i64()).unwrap_or(0);
        completion += e.get("completionTokens").and_then(|v| v.as_i64()).unwrap_or(0);
        let tokens = e.get("totalTokens").and_then(|v| v.as_i64()).unwrap_or(0);
        total += tokens;
        let c = e.get("costUsd").and_then(|v| v.as_f64()).unwrap_or(0.0);
        cost += c;
        let provider = e.get("provider").and_then(|v| v.as_str()).unwrap_or("unknown");
        let slot = by_provider
            .entry(provider.to_string())
            .or_insert_with(|| json!({"requests":0,"totalTokens":0,"costUsd":0.0}));
        slot["requests"] = json!(slot["requests"].as_i64().unwrap_or(0) + 1);
        slot["totalTokens"] = json!(slot["totalTokens"].as_i64().unwrap_or(0) + tokens);
        slot["costUsd"] = json!(slot["costUsd"].as_f64().unwrap_or(0.0) + c);
    }
    json!({"requests": requests, "errors": errors, "promptTokens": prompt,
           "completionTokens": completion, "totalTokens": total, "costUsd": cost,
           "byProvider": by_provider})
}

/// Quota snapshots over rolling 5h / 7d / 30d windows from usage entries.
/// Limits come from config `quotaLimits` ({fiveHourTokens, weeklyTokens,
/// monthlyTokens, fiveHourRequests, ...}); absent limit = unlimited.
pub fn quota_snapshot(entries: &[Value], limits: &BTreeMap<String, Value>) -> Value {
    let now = now_unix();
    let windows = [
        ("fiveHour", 5 * 3600, "fiveHour"),
        ("weekly", 7 * 86_400, "weekly"),
        ("monthly30d", 30 * 86_400, "monthly"),
    ];
    let mut out = serde_json::Map::new();
    for (name, span, limit_prefix) in windows {
        let mut stats = window_stats(entries, now - span);
        for (field, suffix) in [("totalTokens", "Tokens"), ("requests", "Requests"), ("costUsd", "CostUsd")] {
            let key = format!("{limit_prefix}{suffix}");
            if let Some(limit) = limits.get(&key).and_then(|v| v.as_f64()) {
                let used = stats[field].as_f64().unwrap_or(0.0);
                stats[format!("{field}Limit")] = json!(limit);
                stats[format!("{field}Remaining")] = json!((limit - used).max(0.0));
                stats[format!("{field}PercentUsed")] =
                    json!(if limit > 0.0 { used / limit * 100.0 } else { 0.0 });
            }
        }
        stats["windowSeconds"] = json!(span);
        out.insert(name.to_string(), stats);
    }
    json!({"generatedAt": crate::util::now_iso(), "windows": Value::Object(out),
           "limits": limits, "note": "Rolling windows computed from local usage entries (last 500 kept in memory)."})
}

// ---------- structured output validation ----------

/// Validate model text against a canonical response_format
/// ({type:"json_object"} or {type:"json_schema",json_schema:{schema}}).
/// Returns Ok(true)=valid, Ok(false)=not applicable, Err(reason)=invalid.
pub fn validate_structured(text: &str, response_format: Option<&Value>) -> Result<bool, String> {
    let Some(rf) = response_format else { return Ok(false) };
    let ty = rf.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if ty != "json_object" && ty != "json_schema" {
        return Ok(false);
    }
    let trimmed = text.trim();
    let body = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|t| t.trim().trim_end_matches("```").trim())
        .unwrap_or(trimmed);
    let value: Value =
        serde_json::from_str(body).map_err(|e| format!("response is not valid JSON: {e}"))?;
    if ty == "json_object" && !value.is_object() {
        return Err("response_format json_object requires a JSON object".into());
    }
    if ty == "json_schema" {
        let schema = rf
            .get("json_schema")
            .and_then(|j| j.get("schema"))
            .or_else(|| rf.get("schema"));
        if let Some(schema) = schema {
            check_schema(&value, schema, "$")?;
        }
    }
    Ok(true)
}

fn check_schema(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    if let Some(ty) = schema.get("type").and_then(|v| v.as_str()) {
        let ok = match ty {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "number" => value.is_number(),
            "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            _ => true,
        };
        if !ok {
            return Err(format!("{path}: expected type {ty}"));
        }
    }
    if let Some(required) = schema.get("required").and_then(|v| v.as_array()) {
        for key in required.iter().filter_map(|k| k.as_str()) {
            if value.get(key).is_none() {
                return Err(format!("{path}: missing required property \"{key}\""));
            }
        }
    }
    if let (Some(props), Some(obj)) = (
        schema.get("properties").and_then(|v| v.as_object()),
        value.as_object(),
    ) {
        for (key, subschema) in props {
            if let Some(v) = obj.get(key) {
                check_schema(v, subschema, &format!("{path}.{key}"))?;
            }
        }
        if schema.get("additionalProperties").and_then(|v| v.as_bool()) == Some(false) {
            for key in obj.keys() {
                if !props.contains_key(key) {
                    return Err(format!("{path}: unexpected property \"{key}\""));
                }
            }
        }
    }
    if let (Some(items), Some(arr)) = (schema.get("items"), value.as_array()) {
        for (i, v) in arr.iter().enumerate() {
            check_schema(v, items, &format!("{path}[{i}]"))?;
        }
    }
    if let Some(allowed) = schema.get("enum").and_then(|v| v.as_array()) {
        if !allowed.contains(value) {
            return Err(format!("{path}: value not in enum"));
        }
    }
    Ok(())
}

/// System-prompt emulation note used when native structured output is
/// emulated (config advanced.structuredOutputEmulation=true).
pub fn structured_emulation_note(response_format: &Value) -> String {
    let schema = response_format
        .get("json_schema")
        .and_then(|j| j.get("schema"))
        .map(|s| format!(" It must match this JSON schema: {s}"))
        .unwrap_or_default();
    format!(
        "Respond with ONLY a single valid JSON value — no markdown fences, no commentary.{schema}"
    )
}

// ---------- OAuth PKCE (pure SHA-256 + base64url, no new deps) ----------

pub fn base64url(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 63] as char);
        }
    }
    out
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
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
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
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
            let ch = (e & f) ^ (!e & g);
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
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn pkce_challenge(verifier: &str) -> String {
    base64url(&sha256(verifier.as_bytes()))
}

// ---------- plugins ----------

pub fn plugins_dir(cfg: &Config, home: &Path) -> PathBuf {
    if cfg.plugins_dir.trim().is_empty() {
        home.join("plugins")
    } else {
        PathBuf::from(expand_env_refs(&cfg.plugins_dir))
    }
}

/// Scan `<plugins>/<id>/manifest.json` (or `<plugins>/<id>.json`).
/// Manifest: {id,name,version,description,hooks:{upstreamHeaders:{k:v}}}.
/// Header values may use ${ENV} refs. This is the upstream rewrite hook:
/// enabled plugins' headers are injected into every upstream request.
pub fn list_plugins(cfg: &Config, home: &Path) -> Vec<Value> {
    let dir = plugins_dir(cfg, home);
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else { return out };
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join("manifest.json").is_file() {
            paths.push(path.join("manifest.json"));
        } else if path.extension().and_then(|e| e.to_str()) == Some("json") {
            paths.push(path);
        }
    }
    paths.sort();
    for path in paths {
        let Ok(raw) = std::fs::read_to_string(&path) else { continue };
        let Ok(mut manifest) = serde_json::from_str::<Value>(&raw) else { continue };
        let fallback_id = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("plugin")
            .to_string();
        let id = manifest
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or(&fallback_id)
            .to_string();
        manifest["id"] = json!(id);
        manifest["enabled"] = json!(!cfg.disabled_plugins.contains(&id));
        manifest["manifestPath"] = json!(path.display().to_string());
        out.push(manifest);
    }
    out
}

pub fn plugin_upstream_headers(cfg: &Config, home: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for plugin in list_plugins(cfg, home) {
        if plugin.get("enabled").and_then(|v| v.as_bool()) != Some(true) {
            continue;
        }
        if let Some(headers) = plugin
            .get("hooks")
            .and_then(|h| h.get("upstreamHeaders"))
            .and_then(|h| h.as_object())
        {
            for (k, v) in headers {
                if let Some(v) = v.as_str() {
                    out.push((k.clone(), expand_env_refs(v)));
                }
            }
        }
    }
    out
}

// ---------- compatibility matrix ----------

pub fn compatibility_matrix() -> Value {
    let inbound = ["chat", "responses", "anthropic", "gemini", "ollama"];
    let adapters = ["openai-chat", "responses", "anthropic", "gemini"];
    let mut matrix = serde_json::Map::new();
    for i in inbound {
        let mut row = serde_json::Map::new();
        for a in adapters {
            row.insert(
                a.to_string(),
                json!({
                    "chat": true, "streaming": true, "tools": true, "images": true,
                    "structuredOutput": if a == "anthropic" { "output_config.format" }
                        else if a == "gemini" { "responseSchema" }
                        else if a == "responses" { "text.format" } else { "response_format" },
                    "reasoning": "effort forwarded; reasoning content/items carried over where the dialect supports them",
                    "embeddings": a == "openai-chat" || a == "responses",
                    "imageGeneration": a == "openai-chat" || a == "responses",
                }),
            );
        }
        matrix.insert(i.to_string(), Value::Object(row));
    }
    json!({"inbound": inbound, "adapters": adapters, "matrix": matrix,
           "notes": [
             "Structured output is validated locally after generation (x-ulg-structured-output header); set advanced.structuredOutputEmulation=true to also inject a JSON-only system instruction.",
             "Opaque reasoning items are preserved verbatim for Responses upstreams and as thinking/reasoning_content/thought parts for other dialects.",
             "Embeddings and image generation relay only to OpenAI-shaped upstreams; Anthropic/Gemini adapters return 501 not_implemented."
           ]})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_blocks_metadata_allows_local() {
        assert!(validate_base_url("http://169.254.169.254/latest", false).is_err());
        assert!(validate_base_url("http://2852039166/latest", false).is_err()); // integer form
        assert!(validate_base_url("http://metadata.google.internal/", false).is_err());
        assert!(validate_base_url("http://100.100.100.200/", false).is_err());
        assert!(validate_base_url("http://[fd00:ec2::254]/", false).is_err());
        assert!(validate_base_url("http://169.254.169.254/", true).is_ok());
        assert!(validate_base_url("http://127.0.0.1:11434/v1", false).is_ok());
        assert!(validate_base_url("https://api.openai.com/v1", false).is_ok());
        assert!(validate_base_url("ftp://example.com", false).is_err());
    }

    #[test]
    fn wrr_weighted_distribution() {
        let weights = [3u32, 1];
        let mut current = [0i64; 2];
        let picks: Vec<usize> = (0..8).map(|_| smooth_wrr_pick(&weights, &mut current)).collect();
        assert_eq!(picks.iter().filter(|p| **p == 0).count(), 6);
        assert_eq!(picks.iter().filter(|p| **p == 1).count(), 2);
    }

    #[test]
    fn pricing_match_and_cost() {
        let pricing = vec![
            Price { model: "*".into(), input_per_1m: 1.0, output_per_1m: 2.0, currency: "USD".into() },
            Price { model: "openai/gpt-4o".into(), input_per_1m: 2.5, output_per_1m: 10.0, currency: "USD".into() },
        ];
        let cost = cost_for(&pricing, "openai", "gpt-4o", "openai/gpt-4o", 1_000_000, 500_000).unwrap();
        assert!((cost - 7.5).abs() < 1e-9);
        assert!(cost_for(&[], "x", "y", "x/y", 1, 1).is_none());
    }

    #[test]
    fn quota_windows_and_iso_parse() {
        assert_eq!(parse_iso_unix("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_iso_unix("2026-12-22T04:43:04.000Z"), Some(1797914584));
        let recent = json!({"ts": crate::util::now_iso(), "status": 200, "provider": "mock",
            "promptTokens": 10, "completionTokens": 5, "totalTokens": 15, "costUsd": 0.01});
        let old = json!({"ts": "2020-01-01T00:00:00.000Z", "status": 500, "provider": "mock",
            "totalTokens": 999});
        let snap = quota_snapshot(&[recent, old], &BTreeMap::from([("fiveHourTokens".into(), json!(100))]));
        assert_eq!(snap["windows"]["fiveHour"]["totalTokens"], 15);
        assert_eq!(snap["windows"]["fiveHour"]["totalTokensRemaining"], 85.0);
        assert_eq!(snap["windows"]["monthly30d"]["requests"], 1);
    }

    #[test]
    fn pkce_rfc7636_vector() {
        // RFC 7636 appendix B.
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(base64url(b"hello?"), "aGVsbG8_");
    }

    #[test]
    fn structured_validation() {
        let rf = json!({"type":"json_schema","json_schema":{"name":"x","schema":{
            "type":"object","required":["a"],"properties":{"a":{"type":"integer"}},
            "additionalProperties":false}}});
        assert_eq!(validate_structured("{\"a\":1}", Some(&rf)), Ok(true));
        assert!(validate_structured("{\"a\":\"no\"}", Some(&rf)).is_err());
        assert!(validate_structured("{\"b\":1}", Some(&rf)).is_err());
        assert!(validate_structured("not json", Some(&rf)).is_err());
        assert_eq!(validate_structured("hi", None), Ok(false));
    }

    #[test]
    fn error_taxonomy() {
        assert_eq!(error_code(429, "slow down"), "rate_limited");
        assert_eq!(error_code(502, "Cannot reach provider"), "upstream_unreachable");
        assert_eq!(error_code(503, "No enabled provider is configured"), "no_provider_configured");
        assert_eq!(error_type(401), "authentication_error");
    }
}
