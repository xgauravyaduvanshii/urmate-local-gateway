//! Multi-account pool API integration tests: enriched GET (stored +
//! provider + OAuth-connected masked labels, quota from usage, credits),
//! add/import (secrets stripped), update/delete, pause/resume/test,
//! use-next selection + routing preference, pause-exhausted,
//! refresh-quotas and the credits toggle.
//! Owner: Gaurav Kumar Yadav — urmate.tech, MIT.

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use urmate_gateway::config::{normalize_provider, Config};
use urmate_gateway::server::{build_app, AppState};

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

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
                            let body = text[head_end + 4..head_end + 4 + content_length].to_string();
                            break (method, path, body);
                        }
                    }
                };
                let parsed: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                seen.lock().unwrap().push((format!("{method} {path}"), parsed.clone()));
                let payload = if path.ends_with("/models") {
                    json!({"data": [{"id": "mock-model"}, {"id": "side-model"}]}).to_string()
                } else {
                    let model = parsed.get("model").and_then(|v| v.as_str()).unwrap_or("");
                    json!({
                        "id": "chatcmpl-1", "model": model,
                        "choices": [{"message": {"role": "assistant", "content": "hello"},
                                     "finish_reason": "stop"}],
                        "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12}
                    })
                    .to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), seen)
}

async fn spawn_gateway(mock_base: &str) -> (String, std::path::PathBuf) {
    let home = std::env::temp_dir().join(format!(
        "ulg-accounts-{}",
        urmate_gateway::util::random_hex(6)
    ));
    std::fs::create_dir_all(&home).unwrap();
    // Connected OAuth login with secrets that must never be returned.
    std::fs::write(
        home.join("oauth_tokens.json"),
        json!({"chatgpt": {
            "access_token": "SECRET-ACCESS-XYZ",
            "refresh_token": "SECRET-REFRESH-XYZ",
            "email": "gaurav@example.com",
            "storedAt": "2026-12-22T00:00:00.000Z",
        }})
        .to_string(),
    )
    .unwrap();
    // Prior usage for provider "mock": 50 tokens against a 100 monthly cap.
    std::fs::write(
        home.join("usage.jsonl"),
        format!(
            "{}\n",
            json!({"provider": "mock", "model": "mock-model", "status": 200,
                   "promptTokens": 40, "completionTokens": 10, "totalTokens": 50,
                   "costUsd": 0.5, "ts": urmate_gateway::util::now_iso()})
        ),
    )
    .unwrap();
    let mut cfg = Config::default();
    for (id, model) in [("mock", "mock-model"), ("side", "side-model")] {
        cfg.providers.push(
            normalize_provider(
                &json!({"id": id, "name": id, "adapter": "openai-chat",
                        "baseUrl": format!("{mock_base}/v1"), "apiKey": "test-key-123456",
                        "models": [model]}),
                None,
            )
            .unwrap(),
        );
    }
    cfg.default_model = "mock/mock-model".into();
    cfg.quota_limits.insert("monthlyTokens".into(), json!(100));
    cfg.combos.push(serde_json::from_value(json!({
        "id": "pool-combo", "name": "pool-combo",
        "targets": [{"model": "side/side-model"}, {"model": "mock/mock-model"}],
    })).unwrap());
    let state = AppState::new(home.clone(), cfg);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, build_app(state)).await;
    });
    (format!("http://{addr}"), home)
}

fn account<'a>(payload: &'a Value, id: &str) -> &'a Value {
    payload["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id)
        .unwrap_or_else(|| panic!("account {id} missing in {payload}"))
}

#[tokio::test]
async fn multi_account_pool_api() {
    let (mock, seen) = spawn_mock().await;
    let (gw, home) = spawn_gateway(&mock).await;
    let client = reqwest::Client::new();

    // Enriched GET: provider cards + connected OAuth masked label + quota.
    let payload: Value = client.get(format!("{gw}/api/accounts")).send().await.unwrap().json().await.unwrap();
    let text = payload.to_string();
    assert!(!text.contains("SECRET"), "secrets leaked: {text}");
    assert!(!text.contains("gaurav@example.com"), "raw email leaked: {text}");
    assert!(!text.contains("test-key-123456"), "provider key leaked: {text}");
    let oauth = account(&payload, "chatgpt");
    assert_eq!(oauth["source"], "oauth");
    assert_eq!(oauth["connected"], true);
    assert_eq!(oauth["maskedLabel"], "g•••@example.com");
    let mock_acct = account(&payload, "mock");
    assert_eq!(mock_acct["source"], "provider");
    assert_eq!(mock_acct["quotaPercent"], 50.0, "50/100 monthly tokens: {mock_acct}");
    assert_eq!(mock_acct["usage"]["totalTokens"], 50);
    assert_eq!(payload["totals"]["oauthConnected"], 1);
    assert_eq!(payload["creditsEnabled"], true);

    // Add a stored account linked to mock (secret field stripped).
    let created_resp = client.post(format!("{gw}/api/accounts"))
        .json(&json!({"id": "mock-a", "providerId": "mock", "label": "Mock A",
                      "alias": "a", "plan": "plus", "quotaPercent": 10, "credits": 25,
                      "accessToken": "SECRET-ADD"}))
        .send().await.unwrap();
    assert_eq!(created_resp.status().as_u16(), 201);
    let created: Value = created_resp.json().await.unwrap();
    assert_eq!(created["strippedSecretFields"], 1);
    assert!(!created.to_string().contains("SECRET-ADD"));
    assert_eq!(created["account"]["quotaPercent"], 50.0, "usage percent wins over reported 10");
    assert_eq!(created["account"]["credits"], 25.0);
    // Duplicate id -> 409; invalid quota -> 400.
    let dup = client.post(format!("{gw}/api/accounts"))
        .json(&json!({"id": "mock-a", "providerId": "mock"})).send().await.unwrap();
    assert_eq!(dup.status().as_u16(), 409);
    let bad = client.post(format!("{gw}/api/accounts"))
        .json(&json!({"providerId": "mock", "quotaPercent": 101})).send().await.unwrap();
    assert_eq!(bad.status().as_u16(), 400);

    // Provider card for mock is replaced by the stored pool account.
    let payload: Value = client.get(format!("{gw}/api/accounts")).send().await.unwrap().json().await.unwrap();
    assert!(payload["accounts"].as_array().unwrap().iter().all(|a| a["id"] != "mock"));
    assert_eq!(account(&payload, "mock-a")["providerLinked"], true);

    // Import: array form with nested secrets, then object form.
    let imported: Value = client.post(format!("{gw}/api/accounts/import"))
        .json(&json!([
            {"id": "side-a", "providerId": "side", "label": "Side A", "plan": "free",
             "credits": 5, "refreshToken": "SECRET-IMPORT", "auth": {"apiKey": "SECRET-IMPORT-2"}},
            {"providerId": "acme", "label": "Acme exhausted", "quotaPercent": 100, "credits": 0},
            {"quotaPercent": 10},
        ]))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(imported["imported"], 2, "{imported}");
    assert_eq!(imported["errors"].as_array().unwrap().len(), 1);
    assert!(imported["strippedSecretFields"].as_u64().unwrap() >= 2);
    assert!(!imported.to_string().contains("SECRET-IMPORT"));
    let config_text = std::fs::read_to_string(home.join("config.json")).unwrap();
    assert!(!config_text.contains("SECRET"), "secret persisted: {config_text}");
    let acme_id = imported["accounts"].as_array().unwrap().iter()
        .find(|a| a["providerId"] == "acme").unwrap()["id"].as_str().unwrap().to_string();

    // Update alias/label/plan (PATCH stored, PUT provider overlay for side
    // is represented by side-a already, so PUT the OAuth card instead).
    let updated: Value = client.patch(format!("{gw}/api/accounts/mock-a"))
        .json(&json!({"alias": "main", "plan": "pro"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(updated["account"]["alias"], "main");
    assert_eq!(updated["account"]["plan"], "pro");
    let oauth_updated: Value = client.put(format!("{gw}/api/accounts/chatgpt"))
        .json(&json!({"alias": "chat", "plan": "plus"})).send().await.unwrap().json().await.unwrap();
    assert_eq!(oauth_updated["account"]["alias"], "chat");
    assert_eq!(oauth_updated["account"]["maskedLabel"], "g•••@example.com");

    // Pause/resume stored account (indefinite) + provider propagation.
    let paused: Value = client.post(format!("{gw}/api/accounts/mock-a/pause"))
        .json(&json!({})).send().await.unwrap().json().await.unwrap();
    assert_eq!(paused["account"]["paused"], true);
    let resumed: Value = client.post(format!("{gw}/api/accounts/mock-a/resume"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(resumed["paused"], false);
    assert_eq!(resumed["account"]["paused"], false);

    // Test linked provider; unlinked account reports tested:false.
    let tested: Value = client.post(format!("{gw}/api/accounts/mock-a/test"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(tested["tested"], true, "{tested}");
    assert_eq!(tested["ok"], true);
    assert!(tested["modelCount"].as_u64().unwrap() >= 1);
    let untested: Value = client.post(format!("{gw}/api/accounts/{acme_id}/test"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(untested["tested"], false);
    assert_eq!(untested["ok"], false);

    // use-next selects mock-a; routing prefers its provider (mock) over
    // the combo's listed first target (side).
    let selected: Value = client.post(format!("{gw}/api/accounts/mock-a/use-next"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(selected["selectedProviderId"], "mock");
    assert_eq!(selected["account"]["selected"], true);
    seen.lock().unwrap().clear();
    let chat: Value = client.post(format!("{gw}/v1/chat/completions"))
        .json(&json!({"model": "pool-combo",
                      "messages": [{"role": "user", "content": "hi"}]}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(chat["choices"][0]["message"]["content"], "hello", "{chat}");
    let first_model = seen.lock().unwrap().iter()
        .find(|(path, _)| path.contains("chat/completions"))
        .map(|(_, body)| body["model"].as_str().unwrap_or("").to_string());
    assert_eq!(first_model.as_deref(), Some("mock-model"),
               "selected provider must be tried first: {:?}", seen.lock().unwrap());

    // Rotate selection to the next usable account.
    let rotated: Value = client.post(format!("{gw}/api/accounts/use-next"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(rotated["ok"], true, "{rotated}");
    assert_ne!(rotated["selectedAccountId"], "mock-a");

    // Refresh quotas recomputes stored quotaPercent from usage.
    let refreshed: Value = client.post(format!("{gw}/api/accounts/refresh-quotas"))
        .json(&json!({})).send().await.unwrap().json().await.unwrap();
    assert_eq!(refreshed["ok"], true);
    assert!(refreshed["updatedStoredAccounts"].as_u64().unwrap() >= 1);
    assert!(account(&refreshed, "mock-a")["quotaRefreshedAt"].is_string());

    // Pause exhausted (acme at 100% / zero credits).
    let exhausted: Value = client.post(format!("{gw}/api/accounts/pause-exhausted"))
        .json(&json!({})).send().await.unwrap().json().await.unwrap();
    assert!(exhausted["paused"].as_array().unwrap().iter().any(|id| id == &acme_id),
            "{exhausted}");
    assert_eq!(account(&exhausted, &acme_id)["paused"], true);

    // Credits toggle: global flip, explicit set, per-account.
    let toggled: Value = client.post(format!("{gw}/api/accounts/credits"))
        .json(&json!({})).send().await.unwrap().json().await.unwrap();
    assert_eq!(toggled["creditsEnabled"], false);
    let toggled: Value = client.post(format!("{gw}/api/accounts/credits"))
        .json(&json!({"enabled": true})).send().await.unwrap().json().await.unwrap();
    assert_eq!(toggled["creditsEnabled"], true);
    let per_account: Value = client.post(format!("{gw}/api/accounts/credits"))
        .json(&json!({"id": "mock-a", "enabled": false})).send().await.unwrap().json().await.unwrap();
    assert_eq!(per_account["scope"], "account");
    assert_eq!(per_account["account"]["creditsEnabled"], false);

    // Delete stored account; provider-derived card refuses with a hint.
    let deleted: Value = client.delete(format!("{gw}/api/accounts/side-a"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(deleted["ok"], true);
    let payload: Value = client.get(format!("{gw}/api/accounts")).send().await.unwrap().json().await.unwrap();
    assert_eq!(account(&payload, "side")["source"], "provider",
               "provider card returns once no stored account links it");
    let refused = client.delete(format!("{gw}/api/accounts/side")).send().await.unwrap();
    assert_eq!(refused.status().as_u16(), 404);
    let missing = client.get(format!("{gw}/api/accounts")).send().await.unwrap();
    assert_eq!(missing.status().as_u16(), 200);
    let not_found = client.post(format!("{gw}/api/accounts/nope/pause"))
        .json(&json!({})).send().await.unwrap();
    assert_eq!(not_found.status().as_u16(), 404);
}
