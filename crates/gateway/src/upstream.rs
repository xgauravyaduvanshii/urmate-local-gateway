//! Upstream provider calls (non-streaming, streaming SSE, model discovery).
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

use crate::config::Provider;
use crate::translate::{
    build_upstream_payload, parse_stream_event, parse_tool_calls, parse_upstream_response,
    CanonicalRequest, Delta,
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
    let style = crate::features::auth_style(provider);
    if style == "vertex-bearer" && !base.contains(":generateContent") && !base.contains(":streamGenerateContent") {
        // Vertex AI shape: {base}/publishers/google/models/{model}:generateContent
        // (base is .../v1/projects/{p}/locations/{r}); if base already ends
        // with /models, append only the model action.
        let m = percent_encode(model.strip_prefix("models/").unwrap_or(model));
        let action = if stream { "streamGenerateContent?alt=sse" } else { "generateContent" };
        if base.ends_with("/models") {
            return format!("{base}/{m}:{action}");
        }
        if base.contains("/publishers/") {
            return format!("{base}/models/{m}:{action}");
        }
        return format!("{base}/publishers/google/models/{m}:{action}");
    }
    let url = match provider.adapter.as_str() {
        // FreeModels is POSTed at the base root itself.
        "freemodels" => format!("{base}/"),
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
    };
    if style == "azure-api-key" {
        let version = if provider.api_version.is_empty() { "2024-10-21" } else { &provider.api_version };
        if !url.contains("api-version=") {
            let sep = if url.contains('?') { '&' } else { '?' };
            return format!("{url}{sep}api-version={version}");
        }
    }
    url
}

/// Build an HTTP client honoring proxy config (1.25). reqwest `socks`
/// feature is compiled in, so socks5:// proxies work; NO_PROXY entries
/// become reqwest no_proxy rules. Falls back to a plain client on error
/// (doctor reports the proxy config either way).
pub fn proxied_client(cfg: &crate::config::Config, connect_timeout: Duration) -> reqwest::Client {
    let proxy = crate::features::proxy_from_env_cfg(cfg);
    let mut builder = reqwest::Client::builder().connect_timeout(connect_timeout);
    if proxy.any() {
        let no_proxy = if proxy.no_proxy.is_empty() { None }
            else { reqwest::NoProxy::from_string(&proxy.no_proxy.join(",")) };
        let add = |builder: reqwest::ClientBuilder, make: &dyn Fn(&str) -> Result<reqwest::Proxy, reqwest::Error>, url: &Option<String>| {
            if let Some(url) = url {
                if let Ok(mut p) = make(url) {
                    if let Some(np) = no_proxy.clone() { p = p.no_proxy(Some(np)); }
                    return builder.proxy(p);
                }
            }
            builder
        };
        builder = add(builder, &|u: &str| reqwest::Proxy::http(u), &proxy.http);
        builder = add(builder, &|u: &str| reqwest::Proxy::https(u), &proxy.https);
        builder = add(builder, &|u: &str| reqwest::Proxy::all(u), &proxy.all);
    }
    builder.build().unwrap_or_else(|_| reqwest::Client::new())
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
    let freemodels = provider.adapter == "freemodels";
    req = req.header("content-type", "application/json").header(
        "accept",
        if freemodels { "text/event-stream" } else { "application/json, text/event-stream" },
    );
    if let Some(timeout) = opts.timeout {
        req = req.timeout(timeout);
    }
    let key = opts
        .api_key
        .clone()
        .unwrap_or_else(|| provider.resolved_key());
    let style = crate::features::auth_style(provider);
    if freemodels {
        // No authorization header is ever sent to FreeModels, even if
        // a key was stored on the provider by mistake.
    } else if style == "bedrock-sigv4" {
        // Signed in call sites that know the payload (see sign_bedrock);
        // here only the date/content headers are set by that path.
    } else if let Some((name, value)) =
        crate::features::auth_header_for(&style, &provider.auth_header, &key)
    {
        req = req.header(name, value);
    }
    if provider.adapter == "anthropic" || style == "bedrock-bearer" {
        req = req.header("anthropic-version", "2023-06-01");
    }
    if style == "vertex-bearer" && !provider.project_id.is_empty() {
        req = req.header("x-goog-user-project", provider.project_id.clone());
    }
    if style == "azure-api-key" && !provider.api_version.is_empty() {
        // Also sent as query param by upstream_url; header form is accepted too.
        req = req.header("api-version", provider.api_version.clone());
    }
    if let Some(headers) = &provider.headers {
        for (k, v) in headers {
            req = req.header(k.as_str(), crate::config::expand_env_refs(v));
        }
    }
    for (k, v) in &opts.extra_headers {
        req = req.header(k.as_str(), v.as_str());
    }
    if freemodels {
        // Applied last so provider/plugin headers cannot override the
        // origin the FreeModels endpoint expects.
        req = req.header("origin", "https://freeaimodels.online");
    }
    req
}

/// Bedrock SigV4 signing when authStyle=bedrock-sigv4 and AWS credentials
/// are in the environment; otherwise a no-op (bearer shape is used).
fn sign_bedrock(
    mut req: reqwest::RequestBuilder,
    provider: &Provider,
    url: &str,
    payload: &Value,
) -> reqwest::RequestBuilder {
    if crate::features::auth_style(provider) != "bedrock-sigv4" {
        return req;
    }
    let (Ok(access), Ok(secret)) = (
        std::env::var("AWS_ACCESS_KEY_ID"),
        std::env::var("AWS_SECRET_ACCESS_KEY"),
    ) else {
        return req;
    };
    if access.is_empty() || secret.is_empty() {
        return req;
    }
    let region = if provider.region.is_empty() {
        std::env::var("AWS_REGION").unwrap_or_else(|_| "us-east-1".into())
    } else {
        provider.region.clone()
    };
    let (host, path) = match crate::features::parse_url_host(url) {
        Some((_, host, port)) => {
            let host = match port { Some(p) => format!("{host}:{p}"), None => host };
            let path = url.splitn(4, '/').nth(3).map(|p| format!("/{p}")).unwrap_or_else(|| "/".into());
            let path = path.split('?').next().unwrap_or("/").to_string();
            (host, path)
        }
        None => return req,
    };
    // amz date from now_iso: 2026-12-22T04:53:27.000Z -> 20261222T045327Z
    let iso = crate::util::now_iso();
    let amz_date = format!("{}T{}Z", iso[..10].replace('-', ""), iso[11..19].replace(':', ""));
    let body = payload.to_string();
    for (name, value) in crate::features::sigv4_headers(
        &access, &secret,
        std::env::var("AWS_SESSION_TOKEN").ok().as_deref(),
        &region, "bedrock", &host, &path, body.as_bytes(), &amz_date,
    ) {
        req = req.header(name, value);
    }
    req
}

fn guard(provider: &Provider) -> Result<(), UpstreamError> {
    if provider.kind == "acp" || provider.adapter == "acp" {
        return Ok(());
    }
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


/// Aggregate a FreeModels SSE body into an OpenAI-shaped chat
/// completion. The stream must terminate with `[DONE]`; a truncated
/// stream is an upstream error, never a partial success. When the
/// client offered tools, a prompt-emulated tool-call reply becomes
/// real `tool_calls`.
pub fn aggregate_freemodels_sse(
    text: &str,
    canonical: &CanonicalRequest,
    model: &str,
) -> Result<Value, UpstreamError> {
    let mut content = String::new();
    let mut saw_done = false;
    for line in text.lines() {
        let Some(data) = line.trim().strip_prefix("data:") else { continue };
        let data = data.trim();
        if data == "[DONE]" {
            saw_done = true;
            break;
        }
        if data.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(data) else { continue };
        if let Some(err) = value.get("error") {
            let msg = err.get("message").and_then(|v| v.as_str()).unwrap_or("upstream error");
            return Err(UpstreamError { status: 502, message: format!("FreeModels error: {msg}") });
        }
        if let Some(delta) = value
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("delta"))
            .and_then(|d| d.get("content"))
            .and_then(|v| v.as_str())
        {
            content.push_str(delta);
        }
    }
    if !saw_done {
        return Err(UpstreamError {
            status: 502,
            message: "FreeModels stream ended without [DONE]".into(),
        });
    }
    let calls = if canonical.tools.is_empty() {
        None
    } else {
        parse_tool_calls(&content, &canonical.tools)
    };
    let (message, finish) = match calls {
        Some(calls) => (
            json!({"role": "assistant", "content": Value::Null,
                   "tool_calls": calls.iter().map(|c| json!({
                       "id": c.id, "type": "function",
                       "function": {"name": c.name, "arguments": c.arguments}}))
                       .collect::<Vec<_>>()}),
            "tool_calls",
        ),
        None => (json!({"role": "assistant", "content": content}), "stop"),
    };
    Ok(json!({
        "id": crate::util::uid("chatcmpl"), "object": "chat.completion",
        "model": model,
        "choices": [{"index": 0, "message": message, "finish_reason": finish}],
    }))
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
    let mut canonical = canonical.clone();
    crate::features::apply_quirks(provider, model, &mut canonical);
    if provider.kind == "acp" || provider.adapter == "acp" {
        return acp_call(provider, &canonical, model, opts, None).await;
    }
    let payload = build_upstream_payload(&provider.adapter, &canonical, model);
    let url = upstream_url(provider, model, false);
    let mut req = apply_headers_opts(client.post(&url), provider, opts);
    req = sign_bedrock(req, provider, &url, &payload);
    let resp = req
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
    if provider.adapter == "freemodels" {
        // Upstream always streams SSE (stream:true), even for a
        // non-streaming client request: aggregate it here.
        return aggregate_freemodels_sse(&text, &canonical, model);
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
    let mut canonical = canonical;
    crate::features::apply_quirks(&provider, &model, &mut canonical);
    if provider.kind == "acp" || provider.adapter == "acp" {
        match acp_call(&provider, &canonical, &model, &opts, Some(tx.clone())).await {
            Ok(_) => { let _ = tx.send(Ok(Delta::Finish { finish_reason: "stop".into(), usage: None })); }
            Err(e) => { let _ = tx.send(Err(e)); }
        }
        return;
    }
    let payload = build_upstream_payload(&provider.adapter, &canonical, &model);
    // No total-request timeout on streams (it would kill long generations);
    // opts.timeout bounds the initial response + per-chunk idle time.
    let mut send_opts = opts.clone();
    send_opts.timeout = None;
    let stream_url = upstream_url(&provider, &model, true);
    let send_req = sign_bedrock(
        apply_headers_opts(client.post(&stream_url), &provider, &send_opts),
        &provider, &stream_url, &payload);
    let send = send_req.json(&payload).send();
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
    // FreeModels: the stream must end with [DONE]. With client tools
    // the text is buffered instead of passed through, so a
    // prompt-emulated tool-call reply can become real tool deltas.
    let freemodels = provider.adapter == "freemodels";
    let buffer_tools = freemodels && !canonical.tools.is_empty();
    let mut saw_done = false;
    let mut tool_text = String::new();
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
            if raw.lines().any(|l| l.trim() == "data: [DONE]" || l.trim() == "data:[DONE]") {
                saw_done = true;
            }
            if buffer_tools {
                for line in raw.lines() {
                    if let Some(data) = line.trim().strip_prefix("data:") {
                        let data = data.trim();
                        if data == "[DONE]" || data.is_empty() { continue; }
                        if let Ok(value) = serde_json::from_str::<Value>(data) {
                            if let Some(delta) = value.get("choices")
                                .and_then(|c| c.get(0)).and_then(|c| c.get("delta"))
                                .and_then(|d| d.get("content")).and_then(|v| v.as_str()) {
                                tool_text.push_str(delta);
                            }
                        }
                    }
                }
                if saw_done { break; }
                continue;
            }
            if !emit_sse_block(&provider.adapter, &raw, &tx) {
                return; // [DONE]
            }
        }
        if saw_done && buffer_tools {
            break;
        }
    }
    if !buffer.trim().is_empty() && !buffer_tools {
        let raw = std::mem::take(&mut buffer);
        if raw.lines().any(|l| l.trim() == "data: [DONE]" || l.trim() == "data:[DONE]") {
            saw_done = true;
        }
        emit_sse_block(&provider.adapter, &raw, &tx);
    }
    if freemodels && !saw_done {
        let _ = tx.send(Ok(Delta::Error(
            "FreeModels stream ended without [DONE]".into())));
        return;
    }
    if buffer_tools {
        match parse_tool_calls(&tool_text, &canonical.tools) {
            Some(calls) => {
                for (i, c) in calls.into_iter().enumerate() {
                    let _ = tx.send(Ok(Delta::Tool {
                        index: Some(i as i64), id: Some(c.id),
                        name: Some(c.name), args_delta: c.arguments,
                    }));
                }
                let _ = tx.send(Ok(Delta::Finish {
                    finish_reason: "tool_calls".into(), usage: None }));
            }
            None => {
                if !tool_text.is_empty() {
                    let _ = tx.send(Ok(Delta::Text(tool_text)));
                }
                let _ = tx.send(Ok(Delta::Finish {
                    finish_reason: "stop".into(), usage: None }));
            }
        }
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
    if provider.kind == "acp" || provider.adapter == "acp" {
        return Err(UpstreamError { status: 501,
            message: "ACP providers do not support embeddings/images relay".into() });
    }
    if provider.adapter == "freemodels" {
        return Err(UpstreamError { status: 501,
            message: "FreeModels supports chat only (no embeddings/images relay)".into() });
    }
    let url = format!("{}/{}", trim_slash(&provider.base_url), path.trim_start_matches('/'));
    let resp = sign_bedrock(apply_headers_opts(client.post(&url), provider, opts), provider, &url, body)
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
    if provider.kind == "acp" || provider.adapter == "acp" {
        return json!({"ok": true, "status": 200, "latencyMs": 0,
                      "models": provider.models, "kind": "acp",
                      "note": "ACP stdio agent; models are the configured list"});
    }
    if provider.adapter == "freemodels" {
        // No /models endpoint upstream: discovery is the static list.
        // (The provider Test button does a real chat probe instead.)
        let models = if provider.models.is_empty() {
            vec!["gpt-6-astra".to_string()]
        } else {
            provider.models.clone()
        };
        return json!({"ok": true, "status": 200, "latencyMs": 0,
                      "models": models, "kind": "freemodels",
                      "note": "FreeModels model list is static; use Test for a live chat probe"});
    }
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
        p.adapter = "gemini".into();
        p.auth_style = "vertex-bearer".into();
        p.base_url = "https://us-central1-aiplatform.googleapis.com/v1/projects/proj/locations/us-central1".into();
        assert_eq!(
            upstream_url(&p, "gemini-2.5-flash", false),
            "https://us-central1-aiplatform.googleapis.com/v1/projects/proj/locations/us-central1/publishers/google/models/gemini-2.5-flash:generateContent"
        );
        p.auth_style = String::new();
        p.base_url = "https://generativelanguage.googleapis.com/v1beta".into();
        p.adapter = "freemodels".into();
        p.base_url = "https://freemodels-chat.freemodels.workers.dev".into();
        assert_eq!(upstream_url(&p, "gpt-6-astra", true),
                   "https://freemodels-chat.freemodels.workers.dev/");
        p.adapter = "gemini".into();
        p.base_url = "https://generativelanguage.googleapis.com/v1beta".into();
        assert_eq!(
            upstream_url(&p, "models/gemini-2.5-flash", true),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
    }

    #[test]
    fn freemodels_sse_aggregation_requires_done() {
        let canonical = CanonicalRequest::default();
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"O\"}}]}\n\n\
                   data: {\"choices\":[{\"delta\":{\"content\":\"K\"}}]}\n\n\
                   data: [DONE]\n\n";
        let v = aggregate_freemodels_sse(sse, &canonical, "gpt-6-astra").unwrap();
        assert_eq!(v["choices"][0]["message"]["content"], "OK");
        assert_eq!(v["choices"][0]["finish_reason"], "stop");
        let truncated = "data: {\"choices\":[{\"delta\":{\"content\":\"O\"}}]}\n\n";
        assert!(aggregate_freemodels_sse(truncated, &canonical, "gpt-6-astra").is_err());
    }
}

// ---------- ACP / stdio child-process provider (2.8 / 9.5) ----------

/// Flatten a canonical request to a prompt for an ACP agent.
pub fn acp_prompt(canonical: &CanonicalRequest) -> String {
    let mut out = String::new();
    if !canonical.system.is_empty() {
        out.push_str(&canonical.system);
        out.push_str("\n\n");
    }
    for msg in &canonical.messages {
        for part in &msg.content {
            match part {
                crate::translate::Part::Text(t) => {
                    out.push_str(&format!("{}: {t}\n", msg.role));
                }
                crate::translate::Part::ToolResult { content, .. } => {
                    out.push_str(&format!("tool result: {content}\n"));
                }
                crate::translate::Part::Image { url, .. } => {
                    out.push_str(&format!("[image: {}]\n", url.as_deref().unwrap_or("inline data")));
                }
                _ => {}
            }
        }
    }
    out.trim().to_string()
}

/// Extract assistant text from an ACP JSON-RPC message (notification or
/// result), tolerating the common shapes agents emit.
pub fn acp_text_of(msg: &Value) -> Option<String> {
    fn dig(v: &Value) -> Option<String> {
        match v {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Array(items) => {
                let parts: Vec<String> = items.iter().filter_map(dig).collect();
                if parts.is_empty() { None } else { Some(parts.concat()) }
            }
            Value::Object(map) => {
                for key in ["text", "content", "message", "output", "result", "update", "delta"] {
                    if let Some(found) = map.get(key).and_then(dig) {
                        // Avoid echoing the prompt back from session updates.
                        if map.get("sessionUpdate").and_then(|v| v.as_str()) == Some("user_message_chunk") {
                            return None;
                        }
                        return Some(found);
                    }
                }
                None
            }
            _ => None,
        }
    }
    let params = msg.get("params").unwrap_or(msg);
    if params.get("sessionUpdate").and_then(|v| v.as_str()) == Some("user_message_chunk") {
        return None;
    }
    dig(params.get("update").unwrap_or(params))
        .or_else(|| msg.get("result").and_then(dig))
}

async fn acp_read_until(
    lines: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    want_id: i64,
    wait: Duration,
) -> Option<Value> {
    use tokio::io::AsyncBufReadExt;
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match tokio::time::timeout(remaining, lines.next_line()).await {
            Ok(Ok(Some(line))) => {
                if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                    if msg.get("id").and_then(|v| v.as_i64()) == Some(want_id) {
                        return Some(msg);
                    }
                }
            }
            _ => return None,
        }
    }
}

async fn acp_call(
    provider: &Provider,
    canonical: &CanonicalRequest,
    model: &str,
    opts: &AttemptOpts,
    tx: Option<UnboundedSender<Result<Delta, UpstreamError>>>,
) -> Result<Value, UpstreamError> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    if provider.command.trim().is_empty() {
        return Err(UpstreamError { status: 400,
            message: format!("ACP provider \"{}\" has no command configured", provider.id) });
    }
    let mut cmd = tokio::process::Command::new(crate::config::expand_env_refs(&provider.command));
    cmd.args(&provider.args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    if !provider.cwd.is_empty() {
        cmd.current_dir(crate::config::expand_env_refs(&provider.cwd));
    }
    let mut child = cmd.spawn().map_err(|e| UpstreamError {
        status: 502,
        message: format!("Cannot spawn ACP agent \"{}\" ({}): {e}", provider.id, provider.command),
    })?;
    let mut stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let mut lines = BufReader::new(stdout).lines();
    let prompt = acp_prompt(canonical);
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":1,"clientInfo":{"name":"urmate-local-gateway","version":env!("CARGO_PKG_VERSION")},
            "clientCapabilities":{}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{
            "cwd": if provider.cwd.is_empty() { ".".to_string() } else { provider.cwd.clone() },
            "mcpServers":[]}}),
        json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{
            "sessionId":"ulg-session","model":model,
            "prompt":[{"type":"text","text":prompt}]}}),
        // Tolerant fallback shape for simple stdio agents.
        json!({"jsonrpc":"2.0","id":4,"method":"prompt","params":{
            "model":model,"prompt":prompt,
            "messages": canonical.messages.iter().map(|m| json!({
                "role": m.role,
                "content": m.content.iter().filter_map(|p| match p {
                    crate::translate::Part::Text(t) => Some(t.clone()), _ => None,
                }).collect::<Vec<_>>().join("\n")})).collect::<Vec<_>>()}}),
    ];
    let timeout = opts.timeout.unwrap_or(Duration::from_secs(120));
    let run = async {
        // Staged ACP handshake: initialize -> session/new (capture the
        // agent-assigned sessionId) -> session/prompt. Simple agents that
        // only answer the fallback "prompt" method still work via the
        // fallback send in the read loop below.
        let _ = stdin.write_all(format!("{}\n", requests[0]).as_bytes()).await;
        let _ = stdin.flush().await;
        let _ = acp_read_until(&mut lines, 1, Duration::from_millis(800)).await;
        let _ = stdin.write_all(format!("{}\n", requests[1]).as_bytes()).await;
        let _ = stdin.flush().await;
        let session = acp_read_until(&mut lines, 2, Duration::from_millis(800)).await;
        let session_id = session.as_ref()
            .and_then(|m| m.get("result"))
            .and_then(|r| r.get("sessionId").or_else(|| r.get("session_id")))
            .and_then(|v| v.as_str()).unwrap_or("ulg-session").to_string();
        let mut prompt_req = requests[2].clone();
        prompt_req["params"]["sessionId"] = json!(session_id);
        let _ = stdin.write_all(format!("{prompt_req}\n").as_bytes()).await;
        let _ = stdin.flush().await;
        let mut text = String::new();
        let mut sent_fallback = false;
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() { break; }
            // Give ACP agents a short window; if nothing arrived, try fallback.
            let wait = if text.is_empty() && !sent_fallback {
                remaining.min(Duration::from_millis(1500))
            } else { remaining };
            match tokio::time::timeout(wait, lines.next_line()).await {
                Ok(Ok(Some(line))) => {
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                    if let Some(chunk) = acp_text_of(&msg) {
                        // Results often repeat the full text; avoid doubling.
                        if !text.ends_with(&chunk) {
                            text.push_str(&chunk);
                            if let Some(tx) = &tx {
                                let _ = tx.send(Ok(Delta::Text(chunk)));
                            }
                        }
                    }
                    let id = msg.get("id").and_then(|v| v.as_i64());
                    if (id == Some(3) || id == Some(4)) && msg.get("result").is_some() {
                        break;
                    }
                    if msg.get("error").is_some() && id == Some(3) && !sent_fallback {
                        sent_fallback = true;
                        let _ = stdin.write_all(format!("{}\n", requests[3]).as_bytes()).await;
                        let _ = stdin.flush().await;
                    }
                }
                Ok(Ok(None)) => break, // EOF
                Ok(Err(_)) => break,
                Err(_) => {
                    if !sent_fallback && text.is_empty() {
                        sent_fallback = true;
                        let _ = stdin.write_all(format!("{}\n", requests[3]).as_bytes()).await;
                        let _ = stdin.flush().await;
                        continue;
                    }
                    break;
                }
            }
        }
        text
    };
    let text = tokio::time::timeout(timeout + Duration::from_secs(2), run).await
        .unwrap_or_default();
    let _ = child.kill().await;
    if text.trim().is_empty() {
        return Err(UpstreamError { status: 502, message: format!(
            "ACP agent \"{}\" produced no output (command: {})", provider.id, provider.command) });
    }
    Ok(json!({
        "id": crate::util::uid("acp"), "model": model,
        "choices": [{"message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": crate::util::estimate_tokens(&prompt),
                  "completion_tokens": crate::util::estimate_tokens(&text),
                  "total_tokens": crate::util::estimate_tokens(&prompt) + crate::util::estimate_tokens(&text)}
    }))
}

#[cfg(test)]
mod acp_tests {
    use super::*;
    #[test]
    fn acp_text_extraction() {
        let notif = json!({"jsonrpc":"2.0","method":"session/update","params":{
            "sessionId":"s","update":{"sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":"hello "}}}});
        assert_eq!(acp_text_of(&notif).as_deref(), Some("hello "));
        let result = json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn","text":"done"}});
        assert_eq!(acp_text_of(&result).as_deref(), Some("done"));
        let echo = json!({"params":{"update":{"sessionUpdate":"user_message_chunk",
            "content":{"type":"text","text":"prompt echo"}}}});
        assert_eq!(acp_text_of(&echo), None);
    }
    #[tokio::test]
    async fn acp_stdio_child_process() {
        // A tiny shell agent answering the fallback "prompt" method.
        let script = "while IFS= read -r line; do case \"$line\" in *'\"method\":\"prompt\"'*) echo '{\"jsonrpc\":\"2.0\",\"id\":4,\"result\":{\"text\":\"acp hello\"}}';; esac; done";
        let provider = Provider {
            id: "acp-test".into(), kind: "acp".into(), adapter: "acp".into(),
            command: "sh".into(), args: vec!["-c".into(), script.into()],
            ..Default::default()
        };
        let canonical = CanonicalRequest {
            messages: vec![crate::translate::Message { role: "user".into(),
                content: vec![crate::translate::Part::Text("hi".into())] }],
            ..Default::default()
        };
        let data = acp_call(&provider, &canonical, "agent-model",
                            &AttemptOpts { timeout: Some(Duration::from_secs(10)), ..Default::default() },
                            None).await.unwrap();
        assert_eq!(data["choices"][0]["message"]["content"], "acp hello");
    }
}
