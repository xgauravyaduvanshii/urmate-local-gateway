//! Batch-2 integration tests: sidecar injection + citations, idempotency
//! replay refusal, upload reduction, max-output recovery, WebSocket
//! Responses, bridge connect/disconnect, catalog/protocols/accounts,
//! remote pairing/relay/grants, messaging, delegation, advisor, ACP,
//! Azure auth shape, fallback/decision routing, telemetry/lab/update.
//! Owner: Gaurav Kumar Yadav — urmate.tech, MIT.

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use urmate_gateway::config::{normalize_provider, Config};
use urmate_gateway::server::{build_app, AppState};

type Seen = Arc<Mutex<Vec<(String, String, Value)>>>;

async fn spawn_mock() -> (String, Seen) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { break };
            let seen = seen2.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 16384];
                let (method, path, headers, body) = loop {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(head_end) = text.find("\r\n\r\n") {
                        let head = &text[..head_end];
                        let content_length: usize = head
                            .lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if text.len() >= head_end + 4 + content_length {
                            let mut parts = head.split_whitespace();
                            let method = parts.next().unwrap_or("").to_string();
                            let path = parts.next().unwrap_or("").to_string();
                            let body = text[head_end + 4..head_end + 4 + content_length].to_string();
                            break (method, path, head.to_lowercase(), body);
                        }
                    }
                };
                let parsed: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                seen.lock().unwrap().push((path.clone(), headers.clone(), parsed.clone()));
                let model = parsed.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let raw = parsed.to_string();
                let stream = parsed.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
                let (status, content_type, payload) = if path.contains("/oauth/token") {
                    (200, "application/json",
                     json!({"access_token":"at-1","refresh_token":"rt-1","token_type":"Bearer","expires_in":3600}).to_string())
                } else if path.contains("/collector") {
                    (200, "application/json", json!({"ok":true}).to_string())
                } else if model == "fail-model" {
                    (500, "application/json", json!({"error":{"message":"boom"}}).to_string())
                } else if stream {
                    (200, "text/event-stream", concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"hello \"},\"finish_reason\":null}]}\n\n",
                        "data: {\"choices\":[{\"delta\":{\"content\":\"world\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2,\"total_tokens\":7}}\n\n",
                        "data: [DONE]\n\n").to_string())
                } else {
                    let (text, finish) = match model.as_str() {
                        "search-model" => ("Found it at https://example.com/source today.", "stop"),
                        "vision-model" => ("a red square on white", "stop"),
                        "decision-model" => ("mock/mock-model", "stop"),
                        "advisor-model" => ("Use the simpler design.", "stop"),
                        "length-model" if raw.contains("Continue exactly") => ("world", "stop"),
                        "length-model" => ("hello ", "length"),
                        _ => ("hello world", "stop"),
                    };
                    (200, "application/json", json!({
                        "id": "chatcmpl-1", "model": model,
                        "choices": [{"message": {"role": "assistant", "content": text},
                                     "finish_reason": finish}],
                        "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12}
                    }).to_string())
                };
                let _ = method;
                let response = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), seen)
}

async fn spawn_gateway(mock_base: &str, configure: impl FnOnce(&mut Config, &std::path::Path)) -> (String, std::path::PathBuf) {
    let home = std::env::temp_dir().join(format!(
        "ulg-batch2-{}", urmate_gateway::util::random_hex(6)));
    std::fs::create_dir_all(&home).unwrap();
    let mut cfg = Config::default();
    cfg.providers.push(normalize_provider(&json!({
        "id": "mock", "name": "mock", "adapter": "openai-chat",
        "baseUrl": format!("{mock_base}/v1"), "apiKey": "test-key",
        "models": ["mock-model", "fail-model", "length-model"],
        "capabilities": {"vision": false, "webSearch": false},
    }), None).unwrap());
    cfg.providers.push(normalize_provider(&json!({
        "id": "side", "name": "side", "adapter": "openai-chat",
        "baseUrl": format!("{mock_base}/v1"), "apiKey": "test-key",
        "models": ["search-model", "vision-model", "decision-model", "advisor-model"],
    }), None).unwrap());
    cfg.default_model = "mock/mock-model".into();
    cfg.sidecar.search_model = "side/search-model".into();
    cfg.sidecar.vision_model = "side/vision-model".into();
    cfg.sidecar.enabled = true;
    cfg.sidecar.auto_search = true;
    cfg.sidecar.auto_vision = true;
    configure(&mut cfg, &home);
    let state = AppState::new(home.clone(), cfg);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, build_app(state)).await;
    });
    (format!("http://{addr}"), home)
}

#[tokio::test]
async fn sidecar_injection_citations_and_idempotency() {
    let (mock, seen) = spawn_mock().await;
    let (gw, _home) = spawn_gateway(&mock, |_, _| {}).await;
    let client = reqwest::Client::new();

    // Vision sidecar: target lacks vision, image replaced by description.
    let resp: Value = client.post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model": "mock/mock-model", "messages": [
            {"role": "user", "content": [
                {"type": "text", "text": "what is this?"},
                {"type": "image_url", "image_url": {"url": "https://example.com/x.png"}}]}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resp["choices"][0]["message"]["content"], "hello world");
    {
        let seen = seen.lock().unwrap();
        assert!(seen.iter().any(|(_, _, b)| b["model"] == "vision-model"), "vision sidecar called");
        let target = seen.iter().rev().find(|(_, _, b)| b["model"] == "mock-model").unwrap();
        assert!(target.2.to_string().contains("red square"), "description injected: {}", target.2);
        assert!(!target.2.to_string().contains("x.png"), "image removed for text model");
    }

    // Search sidecar + citation repair on Responses format.
    let resp: Value = client.post(format!("{gw}/v1/responses"))
        .json(&json!({"model": "mock/mock-model", "input": "latest news?",
                      "tools": [{"type": "web_search_preview"}]}))
        .send().await.unwrap().json().await.unwrap();
    let annotations = &resp["output"][0]["content"][0]["annotations"];
    assert_eq!(annotations[0]["type"], "url_citation", "{resp}");
    assert_eq!(annotations[0]["url"], "https://example.com/source");

    // Idempotency: same key+body replays without a second upstream call.
    let before = seen.lock().unwrap().len();
    let body = json!({"model": "mock/mock-model",
                      "messages": [{"role": "user", "content": "hi"}]});
    let first = client.post(format!("{gw}/v1/chat/completions"))
        .header("idempotency-key", "key-1").json(&body).send().await.unwrap();
    assert_eq!(first.headers().get("x-ulg-sidecar").map(|v| v.to_str().unwrap_or("")), Some(""));
    let first_body: Value = first.json().await.unwrap();
    let second = client.post(format!("{gw}/v1/chat/completions"))
        .header("idempotency-key", "key-1").json(&body).send().await.unwrap();
    assert_eq!(second.headers().get("x-ulg-idempotent-replay").unwrap(), "true");
    let second_body: Value = second.json().await.unwrap();
    assert_eq!(first_body["choices"], second_body["choices"]);
    assert_eq!(seen.lock().unwrap().len(), before + 1, "upstream called once");
    // Same key, different body -> 409, still no upstream call.
    let conflict = client.post(format!("{gw}/v1/chat/completions"))
        .header("idempotency-key", "key-1")
        .json(&json!({"model": "mock/mock-model",
                      "messages": [{"role": "user", "content": "different"}]}))
        .send().await.unwrap();
    assert_eq!(conflict.status().as_u16(), 409);
    assert_eq!(seen.lock().unwrap().len(), before + 1);
}

#[tokio::test]
async fn upload_reduction_max_output_fallback_decision() {
    let (mock, seen) = spawn_mock().await;
    let (gw, _home) = spawn_gateway(&mock, |cfg, _| {
        cfg.upload_reduction.insert("enabled".into(), json!(true));
        cfg.upload_reduction.insert("keepImages".into(), json!(0));
        cfg.upload_reduction.insert("toolResultMaxChars".into(), json!(50));
        cfg.max_output_recovery.insert("enabled".into(), json!(true));
        cfg.fallback_policy.insert("enabled".into(), json!(true));
        cfg.fallback_policy.insert("models".into(), json!(["mock/mock-model"]));
        cfg.decision_routing.insert("enabled".into(), json!(true));
        cfg.decision_routing.insert("model".into(), json!("side/decision-model"));
        cfg.decision_routing.insert("candidates".into(),
            json!(["mock/fail-model", "mock/mock-model"]));
    }).await;
    let client = reqwest::Client::new();

    // Max-output recovery concatenates the continuation.
    let resp: Value = client.post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model": "mock/length-model",
                      "messages": [{"role": "user", "content": "write"}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resp["choices"][0]["message"]["content"], "hello world", "{resp}");

    // Fallback: fail-model 500s, fallback mock-model answers.
    let resp: Value = client.post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model": "mock/fail-model",
                      "messages": [{"role": "user", "content": "hi"}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resp["choices"][0]["message"]["content"], "hello world", "{resp}");

    // Decision routing was consulted (fail-open ordering still succeeds).
    assert!(seen.lock().unwrap().iter().any(|(_, _, b)| b["model"] == "decision-model"));
}

#[tokio::test]
async fn websocket_responses_real() {
    let (mock, _seen) = spawn_mock().await;
    let (gw, _home) = spawn_gateway(&mock, |_, _| {}).await;
    let addr = gw.trim_start_matches("http://").to_string();
    let mut socket = tokio::net::TcpStream::connect(&addr).await.unwrap();
    let handshake = format!(
        "GET /v1/responses/ws HTTP/1.1\r\nhost: {addr}\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nsec-websocket-version: 13\r\n\r\n");
    socket.write_all(handshake.as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 65536];
    let mut received = Vec::new();
    // Read handshake response headers first.
    let n = socket.read(&mut buf).await.unwrap();
    received.extend_from_slice(&buf[..n]);
    let head = String::from_utf8_lossy(&received).to_string();
    assert!(head.contains("101"), "upgrade accepted: {head}");
    let header_end = head.find("\r\n\r\n").unwrap() + 4;
    let mut pending: Vec<u8> = received[header_end..].to_vec();

    // Send a masked text frame: response.create
    let payload = json!({"type": "response.create", "response": {
        "model": "mock/mock-model", "input": "hi"}}).to_string();
    let mask = [1u8, 2, 3, 4];
    let mut frame = vec![0x81u8];
    if payload.len() < 126 {
        frame.push(0x80 | payload.len() as u8);
    } else {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    frame.extend(payload.bytes().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    socket.write_all(&frame).await.unwrap();

    // Collect server frames until response.completed or timeout.
    let mut text = String::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        // Parse complete frames from pending.
        loop {
            if pending.len() < 2 { break; }
            let len0 = pending[1] & 0x7f;
            let (header_len, payload_len) = match len0 {
                126 => {
                    if pending.len() < 4 { break; }
                    (4, u16::from_be_bytes([pending[2], pending[3]]) as usize)
                }
                127 => {
                    if pending.len() < 10 { break; }
                    (10, u64::from_be_bytes(pending[2..10].try_into().unwrap()) as usize)
                }
                n => (2, n as usize),
            };
            if pending.len() < header_len + payload_len { break; }
            let data: Vec<u8> = pending.drain(..header_len + payload_len)
                .skip(header_len).collect();
            text.push_str(&String::from_utf8_lossy(&data));
            text.push('\n');
        }
        if text.contains("response.completed") || tokio::time::Instant::now() > deadline {
            break;
        }
        let mut chunk = vec![0u8; 16384];
        match tokio::time::timeout(std::time::Duration::from_secs(2), socket.read(&mut chunk)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => pending.extend_from_slice(&chunk[..n]),
            _ => break,
        }
    }
    assert!(text.contains("session.created"), "{text}");
    assert!(text.contains("hello"), "{text}");
    assert!(text.contains("response.completed"), "{text}");
}

#[tokio::test]
async fn management_batch2_surface() {
    let (mock, seen) = spawn_mock().await;
    let user_home = std::env::temp_dir().join(format!("ulg-userhome-{}", urmate_gateway::util::random_hex(6)));
    std::fs::create_dir_all(user_home.join(".codex")).unwrap();
    std::fs::write(user_home.join(".codex/config.toml"), "model = \"mine\"\n").unwrap();
    let user_home2 = user_home.clone();
    let (gw, home) = spawn_gateway(&mock, move |cfg, _| {
        cfg.advisor.insert("enabled".into(), json!(true));
        cfg.advisor.insert("model".into(), json!("side/advisor-model"));
        cfg.advisor.insert("dailyLimit".into(), json!(5));
        cfg.delegation.insert("allowlist".into(), json!(["ls"]));
        cfg.delegation.insert("root".into(), json!(user_home2.display().to_string()));
        cfg.telemetry.insert("enabled".into(), json!(true));
        cfg.telemetry.insert("collectorUrl".into(), json!(format!("{}/collector", "PLACEHOLDER")));
    }).await;
    // Fix collector URL to the mock (placeholder replaced via settings API path:
    // telemetry section is config-only, so set it through the API).
    let client = reqwest::Client::new();
    let _ = client.post(format!("{gw}/api/telemetry"))
        .json(&json!({"enabled": true, "collectorUrl": format!("{mock}/collector")}))
        .send().await.unwrap();

    for path in ["/api/catalog", "/api/registry", "/api/protocols", "/api/free-models",
                 "/api/accounts", "/api/feature-flags", "/api/system/memory",
                 "/api/debug", "/api/importers/scan", "/api/credentials/detect",
                 "/api/ownership", "/api/service/units", "/api/system/build-info",
                 "/api/system/proxy", "/api/update", "/api/bridges/policy",
                 "/api/bridges/subagent-surface"] {
        let resp = client.get(format!("{gw}{path}")).send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 200, "{path}");
    }
    let catalog: Value = client.get(format!("{gw}/api/catalog")).send().await.unwrap().json().await.unwrap();
    assert!(catalog["models"].as_array().unwrap().iter()
        .any(|m| m["id"] == "mock/mock-model" && m["contextWindow"].as_u64().unwrap() > 0));
    let memory: Value = client.get(format!("{gw}/api/system/memory")).send().await.unwrap().json().await.unwrap();
    assert!(memory["stores"]["usage"]["entries"]["budgetBytes"].as_u64().unwrap() > 0, "{memory}");

    let diag: Value = client.post(format!("{gw}/api/models/diagnose"))
        .json(&json!({"model": "mock/mock-model"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(diag["displayModel"], "mock/mock-model");
    assert!(diag["effortLadder"].is_array());

    // Bridge connect/disconnect with snapshot restore.
    let connected: Value = client.post(format!("{gw}/api/bridges/codex/connect"))
        .json(&json!({"home": user_home.display().to_string()}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(connected["ok"], true, "{connected}");
    assert!(connected["snapshot"].is_string());
    let written = std::fs::read_to_string(user_home.join(".codex/config.toml")).unwrap();
    assert!(written.contains("mine") && written.contains("urmate"), "{written}");
    let disconnected: Value = client.post(format!("{gw}/api/bridges/codex/disconnect"))
        .json(&json!({"home": user_home.display().to_string()}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(disconnected["action"], "snapshot-restored");
    assert_eq!(std::fs::read_to_string(user_home.join(".codex/config.toml")).unwrap(),
               "model = \"mine\"\n");

    // Accounts pause/resume + pool.
    let paused: Value = client.post(format!("{gw}/api/accounts/mock/pause"))
        .json(&json!({"seconds": 60})).send().await.unwrap().json().await.unwrap();
    assert_eq!(paused["ok"], true);
    let resumed: Value = client.post(format!("{gw}/api/accounts/mock/resume"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resumed["paused"], false);
    let pool: Value = client.post(format!("{gw}/api/account-pools"))
        .json(&json!({"id": "main", "policy": "least_used", "providers": ["mock", "side"]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(pool["pool"]["policy"], "least_used");

    // Remote pairing + relay + grants.
    let code: Value = client.post(format!("{gw}/api/remote/pairing-code"))
        .json(&json!({})).send().await.unwrap().json().await.unwrap();
    let paired: Value = client.post(format!("{gw}/api/remote/pair"))
        .json(&json!({"code": code["code"], "deviceName": "phone"}))
        .send().await.unwrap().json().await.unwrap();
    let token = paired["token"].as_str().unwrap().to_string();
    let relay = client.post(format!("{gw}/api/remote/relay/messages"))
        .header("x-remote-token", &token)
        .json(&json!({"text": "from phone"})).send().await.unwrap();
    assert_eq!(relay.status().as_u16(), 201);
    let poll: Value = client.get(format!("{gw}/api/remote/relay/poll"))
        .header("x-remote-token", &token).send().await.unwrap().json().await.unwrap();
    assert_eq!(poll["messages"].as_array().unwrap().len(), 1);
    let grant: Value = client.post(format!("{gw}/api/remote/grants"))
        .json(&json!({"path": user_home.display().to_string(), "permissions": ["read"]}))
        .send().await.unwrap().json().await.unwrap();
    assert!(grant["grant"]["id"].is_string(), "{grant}");
    let check: Value = client.post(format!("{gw}/api/remote/grants/check"))
        .json(&json!({"path": user_home.join("file.txt").display().to_string()}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(check["allowed"], true);

    // Messaging + delegation + advisor.
    let msg: Value = client.post(format!("{gw}/api/messages"))
        .json(&json!({"channel": "ops", "text": "hello queue"}))
        .send().await.unwrap().json().await.unwrap();
    let ack: Value = client.post(format!("{gw}/api/messages/{}/ack", msg["message"]["id"].as_str().unwrap()))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(ack["acked"], true);
    let delegated: Value = client.post(format!("{gw}/api/delegate"))
        .json(&json!({"command": "ls", "args": []})).send().await.unwrap().json().await.unwrap();
    assert_eq!(delegated["ok"], true, "{delegated}");
    let refused = client.post(format!("{gw}/api/delegate"))
        .json(&json!({"command": "rm", "args": ["-rf", "/"]})).send().await.unwrap();
    assert_eq!(refused.status().as_u16(), 403);
    let advice: Value = client.post(format!("{gw}/api/advisor/consult"))
        .json(&json!({"question": "which design?"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(advice["advice"], "Use the simpler design.", "{advice}");
    assert_eq!(advice["allowance"]["remaining"], 4);

    // Telemetry aggregate send + lab evidence.
    let sent: Value = client.post(format!("{gw}/api/telemetry/send-now"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(sent["ok"], true, "{sent}");
    assert!(seen.lock().unwrap().iter().any(|(p, _, b)| p.contains("/collector")
        && b["kind"] == "urmate-local-gateway-aggregate"));
    let lab: Value = client.post(format!("{gw}/api/lab/evidence/run"))
        .json(&json!({"suite": "core"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(lab["ok"], true, "{lab}");

    // Update apply/rollback via API on a temp target binary.
    let target = home.join("ulg-target");
    let source = home.join("ulg-source");
    std::fs::write(&target, "old").unwrap();
    std::fs::write(&source, "new").unwrap();
    let applied: Value = client.post(format!("{gw}/api/update/apply"))
        .json(&json!({"path": source.display().to_string(),
                      "target": target.display().to_string()}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(applied["ok"], true, "{applied}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
    let rolled: Value = client.post(format!("{gw}/api/update/rollback"))
        .json(&json!({"target": target.display().to_string()}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(rolled["ok"], true);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
    let _ = std::fs::remove_dir_all(&user_home);
}

#[tokio::test]
async fn acp_provider_and_azure_auth_shape() {
    let (mock, seen) = spawn_mock().await;
    let script = "while IFS= read -r line; do case \"$line\" in *'\"method\":\"prompt\"'*) echo '{\"jsonrpc\":\"2.0\",\"id\":4,\"result\":{\"text\":\"acp hello\"}}';; esac; done";
    let script = script.to_string();
    let (gw, _home) = spawn_gateway(&mock, move |cfg, _| {
        cfg.providers.push(normalize_provider(&json!({
            "id": "agent", "name": "agent", "kind": "acp", "adapter": "acp",
            "command": "sh", "args": ["-c", script], "models": ["agent-model"],
        }), None).unwrap());
    }).await;
    let client = reqwest::Client::new();
    let resp: Value = client.post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model": "agent/agent-model",
                      "messages": [{"role": "user", "content": "hi"}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resp["choices"][0]["message"]["content"], "acp hello", "{resp}");
    let _ = seen;

    let (mock2, seen2) = spawn_mock().await;
    let mock2_clone = mock2.clone();
    let (gw2, _home2) = spawn_gateway(&mock2, move |cfg, _| {
        cfg.providers.push(normalize_provider(&json!({
            "id": "azure", "name": "azure", "adapter": "openai-chat",
            "baseUrl": format!("{mock2_clone}/v1"), "apiKey": "azure-key",
            "authStyle": "azure-api-key", "apiVersion": "2024-10-21",
            "models": ["gpt-4o"],
        }), None).unwrap());
    }).await;
    let resp: Value = client.post(format!("{gw2}/v1/chat/completions"))
        .json(&json!({"model": "azure/gpt-4o",
                      "messages": [{"role": "user", "content": "hi"}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resp["choices"][0]["message"]["content"], "hello world");
    let seen2 = seen2.lock().unwrap();
    let azure_req = seen2.iter().rev().find(|(_, _, b)| b["model"] == "gpt-4o").unwrap();
    assert!(azure_req.0.contains("api-version=2024-10-21"), "path {}", azure_req.0);
    assert!(azure_req.1.contains("api-key: azure-key"), "headers {}", azure_req.1);
}

#[tokio::test]
async fn pairing_dashboard_auth_and_oauth_siblings() {
    let (mock, _seen) = spawn_mock().await;
    let mock_clone = mock.clone();
    let (gw, home) = spawn_gateway(&mock, move |cfg, _| {
        cfg.admin_keys.push("admin-secret".into());
        cfg.oauth_providers.push(urmate_gateway::config::OAuthProvider {
            id: "sib-a".into(), name: "Sibling A".into(),
            auth_url: "https://example.com/authorize".into(),
            token_url: format!("{mock_clone}/oauth/token"),
            client_id: "cid".into(), scopes: vec!["read".into()],
            sibling_group: "fam".into(), shared_login: true, refresh_owner: true,
            ..Default::default()
        });
        cfg.oauth_providers.push(urmate_gateway::config::OAuthProvider {
            id: "sib-b".into(), name: "Sibling B".into(),
            auth_url: "https://example.com/authorize".into(),
            token_url: format!("{mock_clone}/oauth/token"),
            client_id: "cid".into(), scopes: vec!["read".into()],
            sibling_group: "fam".into(), shared_login: true, refresh_owner: false,
            ..Default::default()
        });
    }).await;
    // Seed a shared token slot as if sibling A had connected.
    std::fs::write(home.join("oauth_tokens.json"),
        json!({"group:fam": {"access_token": "at-0", "refresh_token": "rt-0"}}).to_string()).unwrap();
    let client = reqwest::Client::new();
    // Admin API locked without admin key.
    let locked = client.get(format!("{gw}/api/overview")).send().await.unwrap();
    assert_eq!(locked.status().as_u16(), 401);
    // Pairing code (admin) -> verify (open) -> dashboard token works.
    let code: Value = client.post(format!("{gw}/api/pairing/code"))
        .header("x-admin-key", "admin-secret").json(&json!({}))
        .send().await.unwrap().json().await.unwrap();
    let verified: Value = client.post(format!("{gw}/api/pairing/verify"))
        .json(&json!({"code": code["code"]})).send().await.unwrap().json().await.unwrap();
    let token = verified["token"].as_str().unwrap().to_string();
    let overview = client.get(format!("{gw}/api/overview"))
        .header("x-pairing-token", &token).send().await.unwrap();
    assert_eq!(overview.status().as_u16(), 200);
    // OAuth siblings: B connected via shared slot, B cannot refresh, A can.
    let oauth: Value = client.get(format!("{gw}/api/oauth"))
        .header("x-admin-key", "admin-secret").send().await.unwrap().json().await.unwrap();
    let sib_b = oauth["providers"].as_array().unwrap().iter()
        .find(|p| p["id"] == "sib-b").unwrap();
    assert_eq!(sib_b["connected"], true, "{oauth}");
    let refused = client.post(format!("{gw}/api/oauth/refresh"))
        .header("x-admin-key", "admin-secret")
        .json(&json!({"provider": "sib-b"})).send().await.unwrap();
    assert_eq!(refused.status().as_u16(), 403);
    let refreshed: Value = client.post(format!("{gw}/api/oauth/refresh"))
        .header("x-admin-key", "admin-secret")
        .json(&json!({"provider": "sib-a"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(refreshed["refreshed"], true, "{refreshed}");
    assert_eq!(refreshed["tokenSlot"], "group:fam");
}

#[tokio::test]
async fn combo_budget_and_upload_header() {
    let (mock, _seen) = spawn_mock().await;
    let (gw, _home) = spawn_gateway(&mock, |cfg, _| {
        cfg.upload_reduction.insert("enabled".into(), json!(true));
        cfg.upload_reduction.insert("keepImages".into(), json!(0));
        cfg.combos.push(urmate_gateway::config::Combo {
            id: "capped".into(), name: "capped".into(),
            targets: vec![urmate_gateway::config::ComboTarget {
                model: "mock/mock-model".into(), weight: 1 }],
            strategy: "failover".into(), enabled: true,
            budget_tokens: 1, ..Default::default()
        });
    }).await;
    let client = reqwest::Client::new();
    let resp = client.post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model": "mock/mock-model", "messages": [
            {"role": "user", "content": [
                {"type": "text", "text": "hi"},
                {"type": "image_url", "image_url": {"url": "https://example.com/x.png"}}]}]}))
        .send().await.unwrap();
    let note = resp.headers().get("x-ulg-upload-reduction")
        .map(|v| v.to_str().unwrap_or("").to_string()).unwrap_or_default();
    assert!(note.contains("images:1"), "upload header: {note}");
    // First combo call spends >1 token; second is refused by budget.
    let first = client.post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model": "combo/capped",
                      "messages": [{"role": "user", "content": "hi"}]}))
        .send().await.unwrap();
    assert_eq!(first.status().as_u16(), 200);
    let second = client.post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model": "combo/capped",
                      "messages": [{"role": "user", "content": "hi again"}]}))
        .send().await.unwrap();
    assert_eq!(second.status().as_u16(), 429);
}
