//! End-to-end Codex bridge verification with a mock upstream.
//! Simulates what Codex sends (Responses API, exec tool, streaming),
//! through providers speaking OpenAI Chat, OpenAI Responses and Anthropic.
//! Owner: Gaurav Kumar Yadav — urmate.tech, MIT.

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use urmate_gateway::config::{normalize_provider, Config};
use urmate_gateway::server::{build_app, AppState};

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

/// Mock upstream speaking all three dialects on one port.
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
                let (method, path, body) = loop {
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
                            let body = text[head_end + 4..head_end + 4 + content_length]
                                .to_string();
                            break (method, path, body);
                        }
                    }
                };
                let parsed: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                seen.lock().unwrap().push((path.clone(), parsed.clone()));
                let stream = parsed.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
                let (content_type, payload) = if method == "GET" && path.ends_with("/models") {
                    ("application/json", json!({"data":[{"id":"mock-model"}]}).to_string())
                } else if path.ends_with("/chat/completions") {
                    let has_tool_result = parsed
                        .get("messages")
                        .and_then(|m| m.as_array())
                        .map(|ms| ms.iter().any(|m| m["role"] == "tool"))
                        .unwrap_or(false);
                    if stream {
                        (
                            "text/event-stream",
                            concat!(
                                "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"tool_calls\":[{\"index\":0,\"id\":\"call_exec_1\",\"type\":\"function\",\"function\":{\"name\":\"exec_command\",\"arguments\":\"\"}}]},\"finish_reason\":null}]}\n\n",
                                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"cmd\\\":\\\"ls\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
                                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":20,\"completion_tokens\":8,\"total_tokens\":28}}\n\n",
                                "data: [DONE]\n\n"
                            )
                            .to_string(),
                        )
                    } else if has_tool_result {
                        (
                            "application/json",
                            json!({"id":"chatcmpl-2","model":"mock-model","choices":[{
                                "message":{"role":"assistant","content":"done: file.txt"},
                                "finish_reason":"stop"}],
                                "usage":{"prompt_tokens":30,"completion_tokens":4,"total_tokens":34}})
                            .to_string(),
                        )
                    } else {
                        (
                            "application/json",
                            json!({"id":"chatcmpl-1","model":"mock-model","choices":[{
                                "message":{"role":"assistant","content":null,"tool_calls":[{
                                    "id":"call_exec_1","type":"function",
                                    "function":{"name":"exec_command",
                                        "arguments":"{\"cmd\":\"ls\"}"}}]},
                                "finish_reason":"tool_calls"}],
                                "usage":{"prompt_tokens":20,"completion_tokens":8,"total_tokens":28}})
                            .to_string(),
                        )
                    }
                } else if path.ends_with("/responses") {
                    let has_output = parsed
                        .get("input")
                        .and_then(|m| m.as_array())
                        .map(|items| {
                            items.iter().any(|i| i["type"] == "function_call_output")
                        })
                        .unwrap_or(false);
                    if stream {
                        (
                            "text/event-stream",
                            concat!(
                                "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"status\":\"in_progress\",\"output\":[]}}\n\n",
                                "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_exec_1\",\"name\":\"exec_command\",\"arguments\":\"\"}}\n\n",
                                "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"delta\":\"{\\\"cmd\\\":\\\"ls\\\"}\"}\n\n",
                                "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"output\":[{\"type\":\"function_call\",\"call_id\":\"call_exec_1\",\"name\":\"exec_command\",\"arguments\":\"{\\\"cmd\\\":\\\"ls\\\"}\"}],\"usage\":{\"input_tokens\":20,\"output_tokens\":8,\"total_tokens\":28}}}\n\n"
                            )
                            .to_string(),
                        )
                    } else if has_output {
                        (
                            "application/json",
                            json!({"id":"resp_2","object":"response","status":"completed",
                                "model":"mock-model","output":[{"type":"message","id":"msg_2",
                                    "role":"assistant","content":[{"type":"output_text",
                                    "text":"done: file.txt"}]}],
                                "usage":{"input_tokens":30,"output_tokens":4,"total_tokens":34}})
                            .to_string(),
                        )
                    } else {
                        (
                            "application/json",
                            json!({"id":"resp_1","object":"response","status":"completed",
                                "model":"mock-model","output":[{"type":"function_call","id":"fc_1",
                                    "call_id":"call_exec_1","name":"exec_command",
                                    "arguments":"{\"cmd\":\"ls\"}","status":"completed"}],
                                "usage":{"input_tokens":20,"output_tokens":8,"total_tokens":28}})
                            .to_string(),
                        )
                    }
                } else if path.ends_with("/messages") {
                    let has_tool_result = body.contains("tool_result");
                    if has_tool_result {
                        (
                            "application/json",
                            json!({"id":"msg_2","type":"message","role":"assistant",
                                "model":"mock-model",
                                "content":[{"type":"text","text":"done: file.txt"}],
                                "stop_reason":"end_turn",
                                "usage":{"input_tokens":30,"output_tokens":4}})
                            .to_string(),
                        )
                    } else {
                        (
                            "application/json",
                            json!({"id":"msg_1","type":"message","role":"assistant",
                                "model":"mock-model",
                                "content":[{"type":"tool_use","id":"toolu_1",
                                    "name":"exec_command","input":{"cmd":"ls"}}],
                                "stop_reason":"tool_use",
                                "usage":{"input_tokens":20,"output_tokens":8}})
                            .to_string(),
                        )
                    }
                } else {
                    ("application/json", json!({"error":{"message":"not found"}}).to_string())
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), seen)
}

async fn spawn_gateway(mock_base: &str) -> String {
    let home = std::env::temp_dir().join(format!(
        "ulg-e2e-{}",
        urmate_gateway::util::random_hex(6)
    ));
    let mut cfg = Config::default();
    for (id, adapter) in [
        ("mock", "openai-chat"),
        ("mockresp", "responses"),
        ("mockclaude", "anthropic"),
    ] {
        cfg.providers.push(
            normalize_provider(
                &json!({"id": id, "name": id, "adapter": adapter,
                    "baseUrl": format!("{mock_base}/v1"), "models": ["mock-model"]}),
                None,
            )
            .unwrap(),
        );
    }
    cfg.default_model = "mock/mock-model".into();
    let state = AppState::new(home, cfg);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, build_app(state)).await;
    });
    format!("http://{addr}")
}

/// The shape Codex sends: instructions, input items, exec tool, streaming flag.
fn codex_request(model: &str, stream: bool) -> Value {
    json!({
        "model": model,
        "instructions": "You are Codex, a coding agent. Use exec_command to inspect the workspace.",
        "input": [
            {"type":"message","role":"user","content":[
                {"type":"input_text","text":"List the files in this project."}]}
        ],
        "tools": [{
            "type": "function",
            "name": "exec_command",
            "description": "Run a shell command",
            "parameters": {"type":"object",
                "properties":{"cmd":{"type":"string"}},
                "required":["cmd"], "additionalProperties": false}
        }],
        "tool_choice": "auto",
        "parallel_tool_calls": true,
        "stream": stream
    })
}

#[tokio::test]
async fn codex_exec_tool_roundtrip_via_chat_provider() {
    let (mock, seen) = spawn_mock().await;
    let gw = spawn_gateway(&mock).await;
    let client = reqwest::Client::new();

    // 1) Codex asks; model answers with an exec_command function call.
    let resp: Value = client
        .post(format!("{gw}/v1/responses"))
        .json(&codex_request("mock/mock-model", false))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resp["object"], "response");
    assert_eq!(resp["model"], "mock/mock-model");
    let call = &resp["output"][0];
    assert_eq!(call["type"], "function_call");
    assert_eq!(call["name"], "exec_command");
    assert_eq!(call["call_id"], "call_exec_1");
    assert_eq!(call["arguments"], "{\"cmd\":\"ls\"}");
    assert_eq!(resp["usage"]["total_tokens"], 28);

    // The upstream saw a Chat payload with system + tools translated.
    let snapshot = seen.lock().unwrap().clone();
    let (_, upstream) = snapshot.iter().find(|(p, _)| p.ends_with("/chat/completions")).unwrap();
    assert_eq!(upstream["model"], "mock-model");
    assert_eq!(upstream["messages"][0]["role"], "system");
    assert_eq!(upstream["tools"][0]["function"]["name"], "exec_command");

    // 2) Codex executes and sends function_call_output back.
    let mut followup = codex_request("mock/mock-model", false);
    followup["input"] = json!([
        {"type":"message","role":"user","content":[
            {"type":"input_text","text":"List the files in this project."}]},
        {"type":"function_call","call_id":"call_exec_1","name":"exec_command",
         "arguments":"{\"cmd\":\"ls\"}"},
        {"type":"function_call_output","call_id":"call_exec_1","output":"file.txt"}
    ]);
    let resp: Value = client
        .post(format!("{gw}/v1/responses"))
        .json(&followup)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resp["output_text"], "done: file.txt");
    // Upstream received assistant tool_calls + role=tool result.
    let seen_snapshot = seen.lock().unwrap().clone();
    let (_, upstream) = seen_snapshot
        .iter()
        .rev()
        .find(|(p, _)| p.ends_with("/chat/completions"))
        .unwrap();
    let messages = upstream["messages"].as_array().unwrap();
    assert!(messages.iter().any(|m| m["tool_calls"][0]["id"] == "call_exec_1"));
    assert!(messages
        .iter()
        .any(|m| m["role"] == "tool" && m["tool_call_id"] == "call_exec_1" && m["content"] == "file.txt"));
}

#[tokio::test]
async fn codex_streaming_tool_call_via_chat_and_responses_providers() {
    let (mock, _seen) = spawn_mock().await;
    let gw = spawn_gateway(&mock).await;
    let client = reqwest::Client::new();
    for model in ["mock/mock-model", "mockresp/mock-model"] {
        let text = client
            .post(format!("{gw}/v1/responses"))
            .json(&codex_request(model, true))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(text.contains("response.created"), "{model}: {text}");
        assert!(text.contains("response.output_item.added"), "{model}: {text}");
        assert!(text.contains("exec_command"), "{model}: {text}");
        assert!(
            text.contains("response.function_call_arguments.delta"),
            "{model}: {text}"
        );
        assert!(
            text.contains("response.function_call_arguments.done"),
            "{model}: {text}"
        );
        assert!(text.contains("response.completed"), "{model}: {text}");
        assert!(text.contains("call_exec_1"), "{model}: {text}");
    }
    // Chat-wire Codex (older builds): streaming tool_calls chunks.
    let text = client
        .post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model":"mock/mock-model","stream":true,
            "messages":[{"role":"user","content":"ls"}],
            "tools":[{"type":"function","function":{"name":"exec_command",
                "parameters":{"type":"object","properties":{"cmd":{"type":"string"}}}}}]}))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(text.contains("tool_calls"), "{text}");
    assert!(text.contains("[DONE]"), "{text}");
}

#[tokio::test]
async fn cross_format_anthropic_and_chat_clients() {
    let (mock, _seen) = spawn_mock().await;
    let gw = spawn_gateway(&mock).await;
    let client = reqwest::Client::new();

    // Anthropic client -> OpenAI Chat provider.
    let resp: Value = client
        .post(format!("{gw}/v1/messages"))
        .json(&json!({"model":"mock/mock-model","max_tokens":256,
            "system":"be brief",
            "messages":[{"role":"user","content":"list files"}],
            "tools":[{"name":"exec_command","description":"run",
                "input_schema":{"type":"object","properties":{"cmd":{"type":"string"}}}}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resp["type"], "message");
    assert_eq!(resp["content"][0]["type"], "tool_use");
    assert_eq!(resp["content"][0]["input"]["cmd"], "ls");
    assert_eq!(resp["stop_reason"], "tool_use");

    // Chat client -> Anthropic provider.
    let resp: Value = client
        .post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model":"mockclaude/mock-model",
            "messages":[{"role":"user","content":"list files"}],
            "tools":[{"type":"function","function":{"name":"exec_command",
                "parameters":{"type":"object","properties":{"cmd":{"type":"string"}}}}}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let call = &resp["choices"][0]["message"]["tool_calls"][0];
    assert_eq!(call["function"]["name"], "exec_command");
    assert_eq!(resp["choices"][0]["finish_reason"], "tool_calls");

    // Responses client -> Anthropic provider (Codex routing to a Claude provider).
    let resp: Value = client
        .post(format!("{gw}/v1/responses"))
        .json(&codex_request("mockclaude/mock-model", false))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resp["output"][0]["type"], "function_call");
    assert_eq!(resp["output"][0]["name"], "exec_command");
}

#[tokio::test]
async fn management_api_and_bridges() {
    let (mock, _seen) = spawn_mock().await;
    let gw = spawn_gateway(&mock).await;
    let client = reqwest::Client::new();

    let root = client.get(format!("{gw}/")).send().await.unwrap();
    assert_eq!(root.status().as_u16(), 200);
    assert!(root.text().await.unwrap().contains("Urmate Local Gateway"));

    let health: Value = client.get(format!("{gw}/healthz")).send().await.unwrap().json().await.unwrap();
    assert_eq!(health["ok"], true);
    assert_eq!(health["name"], "Urmate Local Gateway");

    let models: Value = client.get(format!("{gw}/v1/models")).send().await.unwrap().json().await.unwrap();
    let ids: Vec<&str> = models["data"].as_array().unwrap().iter()
        .filter_map(|m| m["id"].as_str()).collect();
    assert!(ids.contains(&"mock/mock-model"), "{ids:?}");

    let presets: Value = client.get(format!("{gw}/api/presets")).send().await.unwrap().json().await.unwrap();
    assert!(presets["presets"].as_array().unwrap().len() >= 60);

    // Codex bridge ready to paste, both wire APIs, model routed.
    let bridges: Value = client
        .get(format!("{gw}/api/bridges?model=mock/mock-model"))
        .send().await.unwrap().json().await.unwrap();
    let codex = bridges["bridges"].as_array().unwrap()
        .iter().find(|b| b["id"] == "codex").unwrap();
    let content = codex["content"].as_str().unwrap();
    assert!(content.contains("[model_providers.urmate]"));
    assert!(content.contains("wire_api = \"responses\""));
    assert!(content.contains("model = \"mock/mock-model\""));
    assert!(content.contains(&format!("base_url = \"{gw}/v1\"")));
    assert!(codex["variants"]["chat"]["content"].as_str().unwrap().contains("wire_api = \"chat\""));
    assert!(codex["install"].as_str().unwrap().contains("~/.codex/config.toml"));

    // Provider CRUD with masked keys + discovery against the mock.
    let created: Value = client
        .post(format!("{gw}/api/providers"))
        .json(&json!({"presetId":"openai","apiKey":"sk-secret-123456"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(created["provider"]["id"], "openai");
    assert_eq!(created["provider"]["apiKey"], "sk-s••••3456");
    assert!(!created.to_string().contains("secret"));

    let discovered: Value = client
        .post(format!("{gw}/api/providers/mock/discover"))
        .json(&json!({}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(discovered["ok"], true);
    assert_eq!(discovered["models"][0], "mock-model");

    let overview: Value = client.get(format!("{gw}/api/overview")).send().await.unwrap().json().await.unwrap();
    assert_eq!(overview["status"]["ok"], true);

    // Gateway key auth: create a key, then /v1 requires it.
    let key: Value = client
        .post(format!("{gw}/api/keys"))
        .json(&json!({}))
        .send().await.unwrap().json().await.unwrap();
    let key = key["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("ulg-"));
    let denied = client.get(format!("{gw}/v1/models")).send().await.unwrap();
    assert_eq!(denied.status().as_u16(), 401);
    let allowed = client
        .get(format!("{gw}/v1/models"))
        .header("authorization", format!("Bearer {key}"))
        .send().await.unwrap();
    assert_eq!(allowed.status().as_u16(), 200);
    // Codex-style: env_key bearer on /v1/responses.
    let resp = client
        .post(format!("{gw}/v1/responses"))
        .header("authorization", format!("Bearer {key}"))
        .json(&codex_request("mock/mock-model", false))
        .send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 200);
}
