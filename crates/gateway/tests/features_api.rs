//! Integration tests for the platform features: Gemini/Ollama inbound,
//! embeddings/images relay, combos + key pools, quota/pricing, management
//! APIs, OAuth start, plugins, sidecar and the admin/gateway key split.
//! Owner: Gaurav Kumar Yadav — urmate.tech, MIT.

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use urmate_gateway::config::{normalize_provider, Combo, ComboTarget, Config, OAuthProvider, Price};
use urmate_gateway::server::{build_app, AppState};

type Seen = Arc<Mutex<Vec<(String, String, Value)>>>; // (path, headers-lower, body)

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
                let mut chunk = [0u8; 8192];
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
                            let body =
                                text[head_end + 4..head_end + 4 + content_length].to_string();
                            break (method, path, head.to_lowercase(), body);
                        }
                    }
                };
                let parsed: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                seen.lock()
                    .unwrap()
                    .push((path.clone(), headers.clone(), parsed.clone()));
                let stream = parsed.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
                let bad_key = headers.contains("authorization: bearer bad-key");
                let fail_model =
                    parsed.get("model").and_then(|v| v.as_str()) == Some("fail-model");
                let (status, content_type, payload) = if bad_key {
                    (429, "application/json", json!({"error":{"message":"rate limited"}}).to_string())
                } else if fail_model {
                    (500, "application/json", json!({"error":{"message":"boom"}}).to_string())
                } else if method == "GET" && path.ends_with("/models") {
                    (200, "application/json", json!({"data":[{"id":"mock-model"}]}).to_string())
                } else if path.ends_with("/embeddings") {
                    (
                        200,
                        "application/json",
                        json!({"object":"list","model":"mock-model",
                               "data":[{"object":"embedding","index":0,"embedding":[0.1,0.2,0.3]}],
                               "usage":{"prompt_tokens":4,"total_tokens":4}})
                        .to_string(),
                    )
                } else if path.ends_with("/images/generations") {
                    (
                        200,
                        "application/json",
                        json!({"created":1,"data":[{"url":"https://example.com/img.png"}]})
                            .to_string(),
                    )
                } else if path.ends_with("/chat/completions") && stream {
                    (
                        200,
                        "text/event-stream",
                        concat!(
                            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"thinking…\"},\"finish_reason\":null}]}\n\n",
                            "data: {\"choices\":[{\"delta\":{\"content\":\"hello \"},\"finish_reason\":null}]}\n\n",
                            "data: {\"choices\":[{\"delta\":{\"content\":\"world\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2,\"total_tokens\":12}}\n\n",
                            "data: [DONE]\n\n"
                        )
                        .to_string(),
                    )
                } else if path.ends_with("/chat/completions") {
                    // Echo a JSON object when structured output is requested.
                    let structured = parsed.get("response_format").is_some();
                    (
                        200,
                        "application/json",
                        json!({"id":"chatcmpl-1","model":"mock-model","choices":[{
                            "message":{"role":"assistant",
                                "content": if structured { "{\"answer\":42}" } else { "hello world" },
                                "reasoning_content":"because"},
                            "finish_reason":"stop"}],
                            "usage":{"prompt_tokens":10,"completion_tokens":2,"total_tokens":12}})
                        .to_string(),
                    )
                } else {
                    (404, "application/json", json!({"error":{"message":"nope"}}).to_string())
                };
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

async fn spawn_gateway(mock_base: &str, configure: impl FnOnce(&mut Config, &std::path::Path)) -> String {
    let home = std::env::temp_dir().join(format!(
        "ulg-features-{}",
        urmate_gateway::util::random_hex(6)
    ));
    std::fs::create_dir_all(&home).unwrap();
    let mut cfg = Config::default();
    for id in ["mock", "mock2"] {
        cfg.providers.push(
            normalize_provider(
                &json!({"id": id, "name": id, "adapter": "openai-chat",
                    "baseUrl": format!("{mock_base}/v1"),
                    "apiKeys": ["bad-key", "good-key"],
                    "models": ["mock-model", "fail-model"]}),
                None,
            )
            .unwrap(),
        );
    }
    cfg.default_model = "mock/mock-model".into();
    cfg.pricing.push(Price {
        model: "mock/mock-model".into(),
        input_per_1m: 1_000_000.0,
        output_per_1m: 2_000_000.0,
        currency: "USD".into(),
    });
    cfg.combos.push(Combo {
        id: "resilient".into(),
        name: "Resilient".into(),
        targets: vec![
            ComboTarget { model: "mock/fail-model".into(), weight: 1 },
            ComboTarget { model: "mock2/mock-model".into(), weight: 1 },
        ],
        strategy: "failover".into(),
        enabled: true,
        ..Default::default()
    });
    cfg.sidecar.search_model = "mock/mock-model".into();
    cfg.sidecar.vision_model = "mock/mock-model".into();
    cfg.oauth_providers.push(OAuthProvider {
        id: "example".into(),
        name: "Example".into(),
        auth_url: "https://example.com/oauth/authorize".into(),
        token_url: format!("{mock_base}/oauth/token"),
        device_url: format!("{mock_base}/oauth/device"),
        client_id: "client-123".into(),
        client_secret_env: String::new(),
        scopes: vec!["read".into()],
        ..Default::default()
    });
    configure(&mut cfg, &home);
    let state = AppState::new(home, cfg);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, build_app(state)).await;
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn gemini_and_ollama_inbound() {
    let (mock, _seen) = spawn_mock().await;
    let gw = spawn_gateway(&mock, |_, _| {}).await;
    let client = reqwest::Client::new();

    let models: Value = client
        .get(format!("{gw}/v1beta/models"))
        .send().await.unwrap().json().await.unwrap();
    assert!(models["models"].as_array().unwrap().iter().any(|m| m["name"] == "models/mock/mock-model"));

    let resp: Value = client
        .post(format!("{gw}/v1beta/models/mock/mock-model:generateContent"))
        .json(&json!({"contents":[{"role":"user","parts":[{"text":"hi"}]}],
                      "generationConfig":{"temperature":0.2}}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resp["candidates"][0]["content"]["parts"][1]["text"], "hello world");
    assert_eq!(resp["candidates"][0]["finishReason"], "STOP");
    assert_eq!(resp["usageMetadata"]["totalTokenCount"], 12);

    let text = client
        .post(format!("{gw}/v1beta/models/mock/mock-model:streamGenerateContent?alt=sse"))
        .json(&json!({"contents":[{"parts":[{"text":"hi"}]}]}))
        .send().await.unwrap().text().await.unwrap();
    assert!(text.contains("hello "), "{text}");
    assert!(text.contains("STOP"), "{text}");

    let version: Value = client.get(format!("{gw}/api/version")).send().await.unwrap().json().await.unwrap();
    assert!(version["version"].is_string());
    let tags: Value = client.get(format!("{gw}/api/tags")).send().await.unwrap().json().await.unwrap();
    assert!(tags["models"].as_array().unwrap().iter().any(|m| m["name"] == "mock/mock-model"));

    let chat: Value = client
        .post(format!("{gw}/api/chat"))
        .json(&json!({"model":"mock/mock-model","stream":false,
                      "messages":[{"role":"user","content":"hi"}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(chat["message"]["content"], "hello world");
    assert_eq!(chat["done"], true);
    assert_eq!(chat["eval_count"], 2);

    // Ollama streams NDJSON by default.
    let ndjson = client
        .post(format!("{gw}/api/generate"))
        .json(&json!({"model":"mock/mock-model","prompt":"hi"}))
        .send().await.unwrap().text().await.unwrap();
    let lines: Vec<Value> = ndjson.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    assert!(lines.iter().any(|l| l["response"] == "hello "), "{ndjson}");
    assert_eq!(lines.last().unwrap()["done"], true);

    let show: Value = client
        .post(format!("{gw}/api/show"))
        .json(&json!({"model":"mock/mock-model"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(show["model"], "mock/mock-model");
}

#[tokio::test]
async fn combos_key_pool_embeddings_images_pricing_quota() {
    let (mock, seen) = spawn_mock().await;
    let gw = spawn_gateway(&mock, |_, _| {}).await;
    let client = reqwest::Client::new();

    // Combo failover: mock/fail-model 500s (after key rotation), mock2 answers.
    let resp = client
        .post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model":"combo/resilient","messages":[{"role":"user","content":"hi"}]}))
        .send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(resp.headers()["x-ulg-provider"], "mock2");
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "hello world");
    assert_eq!(body["choices"][0]["message"]["reasoning_content"], "because");

    // Key pool: first key is bad (429) for a plain request too — rotation
    // must still land on the good key.
    let resp: Value = client
        .post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model":"mock/mock-model","messages":[{"role":"user","content":"hi"}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resp["choices"][0]["message"]["content"], "hello world");

    // Structured output validation header.
    let resp = client
        .post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model":"mock/mock-model","messages":[{"role":"user","content":"hi"}],
                      "response_format":{"type":"json_schema","json_schema":{"name":"x",
                        "schema":{"type":"object","required":["answer"],
                                  "properties":{"answer":{"type":"integer"}}}}}}))
        .send().await.unwrap();
    assert_eq!(resp.headers()["x-ulg-structured-output"], "valid");

    let emb: Value = client
        .post(format!("{gw}/v1/embeddings"))
        .json(&json!({"model":"mock/mock-model","input":"hello"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(emb["data"][0]["embedding"][0], 0.1);

    let img: Value = client
        .post(format!("{gw}/v1/images/generations"))
        .json(&json!({"model":"mock/mock-model","prompt":"a cat"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(img["data"][0]["url"], "https://example.com/img.png");

    // Pricing: 10 prompt @ $1/token + 2 completion @ $2/token = $14 per
    // priced mock request (combo request went to mock2, unpriced).
    let usage: Value = client.get(format!("{gw}/api/usage")).send().await.unwrap().json().await.unwrap();
    assert!(usage["costUsd"].as_f64().unwrap() >= 14.0, "{usage}");
    let pricing: Value = client.get(format!("{gw}/api/pricing")).send().await.unwrap().json().await.unwrap();
    assert_eq!(pricing["pricing"][0]["model"], "mock/mock-model");

    let quota: Value = client.get(format!("{gw}/api/quota")).send().await.unwrap().json().await.unwrap();
    assert!(quota["windows"]["fiveHour"]["requests"].as_i64().unwrap() >= 4);
    assert!(quota["windows"]["weekly"]["totalTokens"].as_i64().unwrap() > 0);
    assert!(quota["windows"]["monthly30d"].is_object());

    // Combos CRUD.
    let created = client
        .post(format!("{gw}/api/combos"))
        .json(&json!({"id":"weighted-one","strategy":"weighted","targets":[
            {"model":"mock/mock-model","weight":3},{"model":"mock2/mock-model","weight":1}]}))
        .send().await.unwrap();
    assert_eq!(created.status().as_u16(), 201);
    let resp: Value = client
        .post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model":"weighted-one","messages":[{"role":"user","content":"hi"}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resp["choices"][0]["message"]["content"], "hello world");
    let deleted = client.delete(format!("{gw}/api/combos/weighted-one")).send().await.unwrap();
    assert_eq!(deleted.status().as_u16(), 200);

    // Plugin header injection was not configured here; upstream saw keys.
    let snapshot = seen.lock().unwrap().clone();
    assert!(snapshot.iter().any(|(_, h, _)| h.contains("authorization: bearer good-key")));
}

#[tokio::test]
async fn management_surface_oauth_plugins_sidecar() {
    let (mock, seen) = spawn_mock().await;
    let gw = spawn_gateway(&mock, |cfg, home| {
        let plugin_dir = home.join("plugins").join("hdr");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("manifest.json"),
            json!({"id":"hdr","name":"Header injector","version":"1.0.0",
                   "hooks":{"upstreamHeaders":{"x-plugin-test":"injected"}}})
            .to_string(),
        )
        .unwrap();
        cfg.capture_sessions = true;
    })
    .await;
    let client = reqwest::Client::new();

    let ready = client.get(format!("{gw}/readyz")).send().await.unwrap();
    assert_eq!(ready.status().as_u16(), 200);

    for path in [
        "/api/system/memory",
        "/api/connections",
        "/api/integrations",
        "/api/advisor",
        "/api/sessions",
        "/api/storage",
        "/api/startup",
        "/api/profiles",
        "/api/compatibility",
        "/api/advanced",
        "/api/telemetry",
        "/api/plugins",
        "/api/lab",
        "/api/capabilities",
        "/api/oauth",
        "/api/aliases",
        "/api/logs?level=info",
        "/api/usage?provider=mock",
    ] {
        let resp = client.get(format!("{gw}{path}")).send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 200, "{path}");
    }

    let plugins: Value = client.get(format!("{gw}/api/plugins")).send().await.unwrap().json().await.unwrap();
    assert_eq!(plugins["plugins"][0]["id"], "hdr");
    assert_eq!(plugins["plugins"][0]["enabled"], true);

    // Sidecar search relays through the configured model; plugin header
    // must reach the upstream.
    let search: Value = client
        .post(format!("{gw}/api/sidecar/search"))
        .json(&json!({"query":"what is urmate?"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(search["text"], "hello world");
    let vision: Value = client
        .post(format!("{gw}/api/sidecar/vision"))
        .json(&json!({"prompt":"describe","imageUrl":"https://example.com/x.png"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(vision["text"], "hello world");
    let snapshot = seen.lock().unwrap().clone();
    assert!(
        snapshot.iter().any(|(_, h, _)| h.contains("x-plugin-test: injected")),
        "plugin header not injected"
    );

    // Session capture was opted in (completions are captured).
    let _ = client
        .post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model":"mock/mock-model","messages":[{"role":"user","content":"capture me"}]}))
        .send().await.unwrap();
    let sessions: Value = client.get(format!("{gw}/api/sessions")).send().await.unwrap().json().await.unwrap();
    assert_eq!(sessions["captureEnabled"], true);
    assert!(!sessions["sessions"].as_array().unwrap().is_empty());

    // Profiles CRUD + apply.
    let created = client
        .post(format!("{gw}/api/profiles"))
        .json(&json!({"name":"Work","defaultModel":"mock2/mock-model"}))
        .send().await.unwrap();
    assert_eq!(created.status().as_u16(), 201);
    let applied: Value = client
        .post(format!("{gw}/api/profiles/work/apply"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(applied["defaultModel"], "mock2/mock-model");

    // OAuth PKCE start builds a proper authorize URL.
    let start: Value = client
        .get(format!("{gw}/api/oauth/start?provider=example"))
        .send().await.unwrap().json().await.unwrap();
    let auth_url = start["authUrl"].as_str().unwrap();
    assert!(auth_url.contains("code_challenge="), "{auth_url}");
    assert!(auth_url.contains("code_challenge_method=S256"));
    assert!(auth_url.contains("client_id=client-123"));

    // WS scaffold is an honest 426 with fallback.
    let ws = client.get(format!("{gw}/v1/responses/ws")).send().await.unwrap();
    assert_eq!(ws.status().as_u16(), 426);
    let ws_body: Value = ws.json().await.unwrap();
    assert_eq!(ws_body["error"]["errorCode"], "upgrade_required");
}

#[tokio::test]
async fn admin_gateway_key_split_and_ssrf() {
    let (mock, _seen) = spawn_mock().await;
    let gw = spawn_gateway(&mock, |cfg, _| {
        cfg.api_keys = vec!["gw-key".into()];
        cfg.admin_keys = vec!["admin-key".into()];
    })
    .await;
    let client = reqwest::Client::new();

    // Gateway key works for /v1 but not for management.
    let ok = client
        .get(format!("{gw}/v1/models"))
        .header("authorization", "Bearer gw-key")
        .send().await.unwrap();
    assert_eq!(ok.status().as_u16(), 200);
    let denied = client
        .get(format!("{gw}/api/providers"))
        .header("authorization", "Bearer gw-key")
        .send().await.unwrap();
    assert_eq!(denied.status().as_u16(), 401);
    let admin = client
        .get(format!("{gw}/api/providers"))
        .header("x-admin-key", "admin-key")
        .send().await.unwrap();
    assert_eq!(admin.status().as_u16(), 200);
    // Admin key is not a gateway key.
    let not_gateway = client
        .get(format!("{gw}/v1/models"))
        .header("authorization", "Bearer admin-key")
        .send().await.unwrap();
    assert_eq!(not_gateway.status().as_u16(), 401);

    // SSRF: metadata base URL rejected at create time.
    let ssrf = client
        .post(format!("{gw}/api/providers"))
        .header("x-admin-key", "admin-key")
        .json(&json!({"name":"evil","baseUrl":"http://169.254.169.254/latest","models":["x"]}))
        .send().await.unwrap();
    assert_eq!(ssrf.status().as_u16(), 403);
    let body: Value = ssrf.json().await.unwrap();
    assert_eq!(body["error"]["errorCode"], "ssrf_blocked");
}
