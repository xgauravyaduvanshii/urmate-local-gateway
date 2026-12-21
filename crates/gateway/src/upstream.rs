//! Upstream provider calls (non-streaming, streaming SSE, model discovery).
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

use crate::config::Provider;
use crate::translate::{
    build_upstream_payload, parse_stream_event, parse_upstream_response, CanonicalRequest, Delta,
};
use crate::util::{percent_encode, trim_slash};

#[derive(Debug)]
pub struct UpstreamError {
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for UpstreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for UpstreamError {}

pub fn upstream_url(provider: &Provider, model: &str, stream: bool) -> String {
    let base = trim_slash(&provider.base_url);
    match provider.adapter.as_str() {
        "anthropic" => format!("{base}/messages"),
        "responses" => format!("{base}/responses"),
        "gemini" => {
            let m = percent_encode(model.strip_prefix("models/").unwrap_or(model));
            if stream {
                format!("{base}/models/{m}:streamGenerateContent?alt=sse")
            } else {
                format!("{base}/models/{m}:generateContent")
            }
        }
        _ => format!("{base}/chat/completions"),
    }
}

/// Per-attempt overrides: pooled key, timeout, plugin-injected headers.
#[derive(Debug, Clone, Default)]
pub struct AttemptOpts {
    pub api_key: Option<String>,
    pub timeout: Option<Duration>,
    pub extra_headers: Vec<(String, String)>,
}

fn apply_headers(
    req: reqwest::RequestBuilder,
    provider: &Provider,
) -> reqwest::RequestBuilder {
    apply_headers_opts(req, provider, &AttemptOpts::default())
}

fn apply_headers_opts(
    mut req: reqwest::RequestBuilder,
    provider: &Provider,
    opts: &AttemptOpts,
) -> reqwest::RequestBuilder {
    req = req
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream");
    if let Some(timeout) = opts.timeout {
        req = req.timeout(timeout);
    }
    let key = opts
        .api_key
        .clone()
        .unwrap_or_else(|| provider.resolved_key());
    match provider.adapter.as_str() {
        "anthropic" => {
            if !key.is_empty() {
                req = req.header("x-api-key", key);
            }
            req = req.header("anthropic-version", "2023-06-01");
        }
        "gemini" => {
            if !key.is_empty() {
                req = req.header("x-goog-api-key", key);
            }
        }
        _ => {
            if !key.is_empty() {
                req = req.header("authorization", format!("Bearer {key}"));
            }
        }
    }
    if let Some(headers) = &provider.headers {
        for (k, v) in headers {
            req = req.header(k.as_str(), crate::config::expand_env_refs(v));
        }
    }
    for (k, v) in &opts.extra_headers {
        req = req.header(k.as_str(), v.as_str());
    }
    req
}

fn guard(provider: &Provider) -> Result<(), UpstreamError> {
    crate::features::validate_base_url(&provider.base_url, provider.allow_local)
        .map_err(|message| UpstreamError { status: 403, message })
}

fn extract_error_message(data: Option<&Value>, fallback: &str) -> String {
    if let Some(data) = data {
        if let Some(msg) = data
            .get("error")
            .and_then(|e| e.get("message").or_else(|| e.get("type")))
            .and_then(|v| v.as_str())
        {
            if !msg.is_empty() {
                return msg.to_string();
            }
        }
        if let Some(msg) = data.get("message").and_then(|v| v.as_str()) {
            if !msg.is_empty() {
                return msg.to_string();
            }
        }
    }
    fallback.chars().take(500).collect()
}

fn unreachable(provider: &Provider, e: &reqwest::Error) -> UpstreamError {
    if e.is_timeout() {
        return UpstreamError {
            status: 504,
            message: format!("Provider \"{}\" timed out: {e}", provider.id),
        };
    }
    UpstreamError {
        status: 502,
        message: format!(
            "Cannot reach provider \"{}\" at {}: {e}",
            provider.id, provider.base_url
        ),
    }
}

/// Non-streaming upstream call. Returns parsed JSON.
pub async fn call_upstream(
    client: &reqwest::Client,
    provider: &Provider,
    canonical: &CanonicalRequest,
    model: &str,
) -> Result<Value, UpstreamError> {
    call_upstream_opts(client, provider, canonical, model, &AttemptOpts::default()).await
}

pub async fn call_upstream_opts(
    client: &reqwest::Client,
    provider: &Provider,
    canonical: &CanonicalRequest,
    model: &str,
    opts: &AttemptOpts,
) -> Result<Value, UpstreamError> {
    guard(provider)?;
    let payload = build_upstream_payload(&provider.adapter, canonical, model);
    let resp = apply_headers_opts(
        client.post(upstream_url(provider, model, false)),
        provider,
        opts,
    )
    .json(&payload)
    .send()
    .await
    .map_err(|e| unreachable(provider, &e))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let data: Option<Value> = serde_json::from_str(&text).ok();
    if !(200..300).contains(&status) {
        return Err(UpstreamError {
            status: if (400..600).contains(&status) { status } else { 502 },
            message: extract_error_message(
                data.as_ref(),
                if text.is_empty() { "Upstream error" } else { &text },
            ),
        });
    }
    data.ok_or_else(|| UpstreamError {
        status: 502,
        message: format!("Provider \"{}\" returned a non-JSON response", provider.id),
    })
}

/// Streaming upstream call: sends canonical deltas on `tx`.
/// The first item is `Err` if the upstream rejects before streaming,
/// so the server can still answer with a JSON error.
pub async fn stream_upstream(
    client: reqwest::Client,
    provider: Provider,
    canonical: CanonicalRequest,
    model: String,
    tx: UnboundedSender<Result<Delta, UpstreamError>>,
) {
    stream_upstream_opts(client, provider, canonical, model, AttemptOpts::default(), tx).await
}

pub async fn stream_upstream_opts(
    client: reqwest::Client,
    provider: Provider,
    canonical: CanonicalRequest,
    model: String,
    opts: AttemptOpts,
    tx: UnboundedSender<Result<Delta, UpstreamError>>,
) {
    if let Err(e) = guard(&provider) {
        let _ = tx.send(Err(e));
        return;
    }
    let payload = build_upstream_payload(&provider.adapter, &canonical, &model);
    // No total-request timeout on streams (it would kill long generations);
    // opts.timeout bounds the initial response + per-chunk idle time.
    let mut send_opts = opts.clone();
    send_opts.timeout = None;
    let send = apply_headers_opts(
        client.post(upstream_url(&provider, &model, true)),
        &provider,
        &send_opts,
    )
    .json(&payload)
    .send();
    let resp = match opts.timeout {
        Some(t) => match tokio::time::timeout(t, send).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let _ = tx.send(Err(unreachable(&provider, &e)));
                return;
            }
            Err(_) => {
                let _ = tx.send(Err(UpstreamError {
                    status: 504,
                    message: format!(
                        "Provider \"{}\" timed out waiting for stream start",
                        provider.id
                    ),
                }));
                return;
            }
        },
        None => match send.await {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Err(unreachable(&provider, &e)));
                return;
            }
        },
    };
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        let text = resp.text().await.unwrap_or_default();
        let data: Option<Value> = serde_json::from_str(&text).ok();
        let _ = tx.send(Err(UpstreamError {
            status: if (400..600).contains(&status) { status } else { 502 },
            message: extract_error_message(
                data.as_ref(),
                if text.is_empty() { "Upstream error" } else { &text },
            ),
        }));
        return;
    }
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if !content_type.contains("text/event-stream") {
        // Upstream ignored stream:true and sent plain JSON — replay as deltas.
        let text = resp.text().await.unwrap_or_default();
        let Some(data) = serde_json::from_str::<Value>(&text).ok() else {
            let _ = tx.send(Err(UpstreamError {
                status: 502,
                message: format!("Provider \"{}\" returned a non-JSON response", provider.id),
            }));
            return;
        };
        let parsed = parse_upstream_response(&provider.adapter, &data, &model);
        if !parsed.text.is_empty() {
            let _ = tx.send(Ok(Delta::Text(parsed.text)));
        }
        for (i, tc) in parsed.tool_calls.into_iter().enumerate() {
            let _ = tx.send(Ok(Delta::Tool {
                index: Some(i as i64),
                id: Some(tc.id),
                name: Some(tc.name),
                args_delta: tc.arguments,
            }));
        }
        let _ = tx.send(Ok(Delta::Finish {
            finish_reason: parsed.finish_reason,
            usage: parsed.usage,
        }));
        return;
    }
    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();
    loop {
        let next = match opts.timeout {
            Some(t) => match tokio::time::timeout(t, stream.next()).await {
                Ok(n) => n,
                Err(_) => {
                    let _ = tx.send(Ok(Delta::Error(format!(
                        "upstream stream idle timeout after {}ms",
                        t.as_millis()
                    ))));
                    return;
                }
            },
            None => stream.next().await,
        };
        let Some(chunk) = next else { break };
        match chunk {
            Ok(bytes) => buffer.push_str(&String::from_utf8_lossy(&bytes)),
            Err(e) => {
                let _ = tx.send(Ok(Delta::Error(format!("upstream stream error: {e}"))));
                return;
            }
        }
        loop {
            let Some((idx, sep_len)) = find_sse_boundary(&buffer) else { break };
            let raw: String = buffer.drain(..idx).collect();
            buffer.drain(..sep_len);
            if !emit_sse_block(&provider.adapter, &raw, &tx) {
                return; // [DONE]
            }
        }
    }
    if !buffer.trim().is_empty() {
        let raw = std::mem::take(&mut buffer);
        emit_sse_block(&provider.adapter, &raw, &tx);
    }
}

fn find_sse_boundary(buffer: &str) -> Option<(usize, usize)> {
    let bytes = buffer.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                return Some((i, 2));
            }
            if i + 2 < bytes.len() && bytes[i + 1] == b'\r' && bytes[i + 2] == b'\n' {
                return Some((i, 3));
            }
        }
        if bytes[i] == b'\r' && i + 3 < bytes.len() && &bytes[i..i + 4] == b"\r\n\r\n" {
            return Some((i, 4));
        }
        i += 1;
    }
    None
}

/// Returns false when the stream is finished ([DONE]).
fn emit_sse_block(
    adapter: &str,
    raw: &str,
    tx: &UnboundedSender<Result<Delta, UpstreamError>>,
) -> bool {
    let mut event: Option<String> = None;
    let mut data_lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        if let Some(v) = line.strip_prefix("event:") {
            event = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("data:") {
            data_lines.push(v.strip_prefix(' ').unwrap_or(v).to_string());
        }
    }
    if data_lines.is_empty() {
        return true;
    }
    let data = data_lines.join("\n");
    if data.trim() == "[DONE]" {
        return false;
    }
    if let Ok(value) = serde_json::from_str::<Value>(&data) {
        for delta in parse_stream_event(adapter, event.as_deref(), &value) {
            if tx.send(Ok(delta)).is_err() {
                return false;
            }
        }
    }
    true
}

/// GET {baseUrl}/models discovery (Gemini uses the same path).
/// Generic JSON relay to `{baseUrl}/{path}` (embeddings, image
/// generations, ...). Only OpenAI-shaped adapters make sense here;
/// the caller rejects others.
pub async fn relay_json(
    client: &reqwest::Client,
    provider: &Provider,
    path: &str,
    body: &Value,
    opts: &AttemptOpts,
) -> Result<Value, UpstreamError> {
    guard(provider)?;
    let url = format!("{}/{}", trim_slash(&provider.base_url), path.trim_start_matches('/'));
    let resp = apply_headers_opts(client.post(&url), provider, opts)
        .json(body)
        .send()
        .await
        .map_err(|e| unreachable(provider, &e))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let data: Option<Value> = serde_json::from_str(&text).ok();
    if !(200..300).contains(&status) {
        return Err(UpstreamError {
            status: if (400..600).contains(&status) { status } else { 502 },
            message: extract_error_message(
                data.as_ref(),
                if text.is_empty() { "Upstream error" } else { &text },
            ),
        });
    }
    data.ok_or_else(|| UpstreamError {
        status: 502,
        message: format!("Provider \"{}\" returned a non-JSON response", provider.id),
    })
}

pub async fn discover_models(
    client: &reqwest::Client,
    provider: &Provider,
    timeout: Duration,
) -> Value {
    let started = Instant::now();
    if let Err(e) = guard(provider) {
        return json!({"ok": false, "status": e.status, "latencyMs": 0, "models": [],
            "error": e.message});
    }
    let url = format!("{}/models", trim_slash(&provider.base_url));
    let result = tokio::time::timeout(
        timeout,
        apply_headers(client.get(&url), provider).send(),
    )
    .await;
    let latency = started.elapsed().as_millis() as i64;
    let resp = match result {
        Err(_) => {
            return json!({"ok": false, "status": 0, "latencyMs": latency, "models": [],
                "error": format!("Timed out after {}ms", timeout.as_millis())})
        }
        Ok(Err(e)) => {
            return json!({"ok": false, "status": 0, "latencyMs": latency, "models": [],
                "error": format!("Cannot reach {url}: {e}")})
        }
        Ok(Ok(r)) => r,
    };
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let data: Option<Value> = serde_json::from_str(&text).ok();
    let latency = started.elapsed().as_millis() as i64;
    if !(200..300).contains(&status) {
        return json!({"ok": false, "status": status, "latencyMs": latency, "models": [],
            "error": extract_error_message(data.as_ref(),
                if text.is_empty() { "HTTP error" } else { &text })});
    }
    let mut models: Vec<String> = Vec::new();
    let mut push = |id: String| {
        let id = id.strip_prefix("models/").unwrap_or(&id).to_string();
        if !id.is_empty() && !models.contains(&id) {
            models.push(id);
        }
    };
    if let Some(data) = &data {
        let list = data
            .get("data")
            .and_then(|v| v.as_array())
            .or_else(|| data.get("models").and_then(|v| v.as_array()))
            .or_else(|| data.as_array());
        if let Some(items) = list {
            for m in items {
                match m {
                    Value::String(s) => push(s.clone()),
                    _ => {
                        if let Some(id) = m
                            .get("id")
                            .or_else(|| m.get("name"))
                            .and_then(|v| v.as_str())
                        {
                            push(id.to_string());
                        }
                    }
                }
            }
        }
    }
    json!({"ok": true, "status": status, "latencyMs": latency, "models": models})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Provider;

    #[test]
    fn urls_per_adapter() {
        let mut p = Provider {
            base_url: "https://api.openai.com/v1/".into(),
            adapter: "openai-chat".into(),
            ..Default::default()
        };
        assert_eq!(upstream_url(&p, "gpt-4o", false), "https://api.openai.com/v1/chat/completions");
        p.adapter = "responses".into();
        assert_eq!(upstream_url(&p, "gpt-4o", true), "https://api.openai.com/v1/responses");
        p.adapter = "anthropic".into();
        p.base_url = "https://api.anthropic.com/v1".into();
        assert_eq!(upstream_url(&p, "claude", false), "https://api.anthropic.com/v1/messages");
        p.adapter = "gemini".into();
        p.base_url = "https://generativelanguage.googleapis.com/v1beta".into();
        assert_eq!(
            upstream_url(&p, "models/gemini-2.5-flash", true),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
    }
}
