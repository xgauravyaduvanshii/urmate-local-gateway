//! Integration tests for built-in OAuth presets: merged listing,
//! own-app templates, ChatGPT dynamic registration, OpenRouter PKCE
//! key wiring, device-flow PKCE (Qwen shape) and preset overrides.
//! Owner: Gaurav Kumar Yadav — urmate.tech, MIT.

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use urmate_gateway::config::Config;
use urmate_gateway::server::{build_app, AppState};

type Seen = Arc<Mutex<Vec<(String, String, String)>>>; // (path, headers-lower, body)

async fn spawn_mock_oauth() -> (String, Seen) {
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
                let (path, headers, body) = loop {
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
                            let path = head
                                .split_whitespace()
                                .nth(1)
                                .unwrap_or("")
                                .to_string();
                            let body =
                                text[head_end + 4..head_end + 4 + content_length].to_string();
                            break (path, head.to_lowercase(), body);
                        }
                    }
                };
                seen.lock().unwrap().push((path.clone(), headers, body.clone()));
                let (status, payload) = if path.ends_with("/api/v1/auth/keys") {
                    (200, json!({"key": "sk-or-test123"}).to_string())
                } else if path.ends_with("/oauth/device") {
                    (
                        200,
                        json!({"device_code": "dev-1", "user_code": "ABCD-1234",
                               "verification_uri": "https://example.com/device",
                               "expires_in": 900, "interval": 5})
                        .to_string(),
                    )
                } else if path.ends_with("/copilot_internal/v2/token") {
                    (200, json!({"token": "copilot-at-1", "refresh_in": 1500,
                                 "endpoints": {"api": "https://api.githubcopilot.com"}})
                        .to_string())
                } else if path.ends_with("/oauth/token") || path.ends_with("/access_token") {
                    if body.contains("device_code=pending") {
                        (400, json!({"error": "authorization_pending"}).to_string())
                    } else {
                        (
                            200,
                            json!({"access_token": "at-1", "refresh_token": "rt-1",
                                   "token_type": "Bearer", "expires_in": 3600,
                                   "scope": "openid profile"})
                            .to_string(),
                        )
                    }
                } else {
                    (404, json!({"error": "nope"}).to_string())
                };
                let response = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), seen)
}

async fn spawn_gateway() -> String {
    let home = std::env::temp_dir().join(format!(
        "ulg-oauth-presets-{}",
        urmate_gateway::util::random_hex(6)
    ));
    std::fs::create_dir_all(&home).unwrap();
    let state = AppState::new(home, Config::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, build_app(state)).await;
    });
    format!("http://{addr}")
}

fn find<'a>(list: &'a Value, id: &str) -> &'a Value {
    list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap_or_else(|| panic!("provider {id} missing in {list}"))
}

#[tokio::test]
async fn oauth_presets_listed_and_own_app_gated() {
    let gw = spawn_gateway().await;
    let client = reqwest::Client::new();

    let list: Value = client
        .get(format!("{gw}/api/oauth"))
        .send().await.unwrap().json().await.unwrap();
    let chatgpt = find(&list, "chatgpt");
    assert_eq!(chatgpt["builtIn"], true);
    assert_eq!(chatgpt["oneClick"], true);
    assert_eq!(chatgpt["connectable"], true);
    assert_eq!(chatgpt["clientId"], "dynamic_agent_client");
    assert_eq!(chatgpt["flow"], "chatgpt-dynamic");

    let openrouter = find(&list, "openrouter");
    assert_eq!(openrouter["clientId"], "");
    assert_eq!(openrouter["connectable"], true);
    assert_eq!(openrouter["refreshable"], false);

    for id in ["xai-grok", "kimi-code", "qwen-code"] {
        let p = find(&list, id);
        assert_eq!(p["oneClick"], true, "{id}");
        assert_eq!(p["preferredFlow"], "device", "{id}");
        assert!(!p["clientId"].as_str().unwrap().is_empty(), "{id}");
    }
    // xAI also offers browser PKCE on its own callback port 56121.
    let xai = find(&list, "xai-grok");
    assert_eq!(xai["browserFlow"], true);
    assert_eq!(xai["callbackPort"], 56121);
    // Full reference OAuth set is listed with own callback ports.
    for (id, port) in [("chatgpt-codex", 1455), ("anthropic", 54545),
                       ("google-antigravity", 51121), ("command-code", 5959),
                       ("orcarouter", 51733)] {
        assert_eq!(find(&list, id)["callbackPort"], port, "{id}");
    }
    for id in ["nous", "meta-muse", "cursor", "m365-copilot", "kiro",
               "devin", "zed", "workbuddy-ai", "dsh-account", "github-copilot"] {
        assert_eq!(find(&list, id)["builtIn"], true, "{id}");
    }

    // One-click: public-client PKCE/device, exact public client ids.
    for (id, client_id, flow) in [
        ("github", "Iv1.b507a08c87ecfe98", "device"),
        ("github-copilot", "Iv1.b507a08c87ecfe98", "device"),
        ("anthropic", "9d1c250a-e61b-44d9-88ed-5944d1962f5e", "pkce"),
        ("anthropic2", "9d1c250a-e61b-44d9-88ed-5944d1962f5e", "pkce"),
    ] {
        let p = find(&list, id);
        assert_eq!(p["oneClick"], true, "{id}");
        assert_eq!(p["requiresOwnApp"], false, "{id}");
        assert_eq!(p["connectable"], true, "{id}");
        assert_eq!(p["clientId"], client_id, "{id}");
        assert_eq!(p["flow"], flow, "{id}");
    }
    assert_eq!(find(&list, "anthropic")["authUrl"], "https://claude.ai/oauth/authorize");
    assert_eq!(find(&list, "anthropic")["tokenUrl"], "https://api.anthropic.com/v1/oauth/token");
    assert_eq!(find(&list, "anthropic2")["callbackPort"], 54545);
    assert_eq!(find(&list, "github-copilot")["deviceUrl"], "https://github.com/login/device/code");

    // Own-app: secret required (Antigravity/Google) or no public
    // client exists (Hugging Face). No client id seeded.
    for id in ["huggingface", "google-gemini", "google-antigravity"] {
        let p = find(&list, id);
        assert_eq!(p["requiresOwnApp"], true, "{id}");
        assert_eq!(p["oneClick"], false, "{id}");
        assert_eq!(p["connectable"], false, "{id}");
        assert_eq!(p["clientId"], "", "{id}");
        assert!(!p["setupUrl"].as_str().unwrap().is_empty(), "{id}");
    }

    // No client secret / Google client material is ever seeded.
    let raw = list.to_string();
    for banned in ["apps.googleusercontent.com", "GOCSPX", "client_secret"] {
        assert!(!raw.contains(banned), "seeded secret material: {banned}");
    }

    // Own-app template cannot connect until the user supplies a client id.
    let denied = client
        .post(format!("{gw}/api/oauth/device"))
        .json(&json!({"provider": "huggingface"}))
        .send().await.unwrap();
    assert_eq!(denied.status().as_u16(), 400);
    let denied_body: Value = denied.json().await.unwrap();
    assert!(denied_body.to_string().contains("your own registered app"), "{denied_body}");

    // A built-in preset cannot be deleted, only disconnected.
    let deleted = client
        .delete(format!("{gw}/api/oauth/providers/xai-grok"))
        .send().await.unwrap();
    assert_eq!(deleted.status().as_u16(), 400);

    // Creating a provider with a preset id is refused (edit instead).
    let created = client
        .post(format!("{gw}/api/oauth/providers"))
        .json(&json!({"id": "chatgpt", "name": "Fake", "authUrl": "https://example.com/a",
                      "tokenUrl": "https://example.com/t", "clientId": "x"}))
        .send().await.unwrap();
    assert_eq!(created.status().as_u16(), 409);
}

#[tokio::test]
async fn chatgpt_dynamic_registration_and_openrouter_pkce() {
    let (mock, seen) = spawn_mock_oauth().await;
    let gw = spawn_gateway().await;
    let client = reqwest::Client::new();

    // Point the ChatGPT preset at the mock via a user override (same
    // shape as the preset; this also proves overrides merge).
    let put = client
        .put(format!("{gw}/api/oauth/providers/chatgpt"))
        .json(&json!({
            "name": "ChatGPT (Sign in with ChatGPT)",
            "authUrl": format!("{mock}/oauth/authorize"),
            "tokenUrl": format!("{mock}/oauth/token"),
            "clientId": "dynamic_agent_client",
            "scopes": ["openid", "profile", "email", "offline_access",
                       "resource.invoke", "chatgpt.tokens.use.direct"]
        }))
        .send().await.unwrap();
    assert_eq!(put.status().as_u16(), 200);

    let start: Value = client
        .post(format!("{gw}/api/oauth/start"))
        .json(&json!({"provider": "chatgpt", "redirectUri": "http://127.0.0.1:9/api/oauth/callback"}))
        .send().await.unwrap().json().await.unwrap();
    let auth_url = start["authUrl"].as_str().unwrap().to_string();
    assert!(auth_url.contains("client_id=dynamic_agent_client"), "{auth_url}");
    assert!(auth_url.contains("agent_name_hint=Urmate%20Local%20Gateway"), "{auth_url}");
    assert!(auth_url.contains("ext_agent_host_id=urn%3Auuid%3A"), "{auth_url}");
    assert!(auth_url.contains("resource=https%3A%2F%2Fapi.openai.com%2Fv1"), "{auth_url}");
    // Redirect is forced to the /auth/callback loopback shape.
    assert!(start["redirectUri"].as_str().unwrap().ends_with("/auth/callback"), "{start}");
    let state = start["state"].as_str().unwrap().to_string();

    // Callback without the issued client id is incomplete registration.
    let incomplete = client
        .get(format!("{gw}/auth/callback?code=abc&state={state}"))
        .send().await.unwrap();
    assert_eq!(incomplete.status().as_u16(), 400);

    // Fresh attempt, callback carries the issued client id.
    let start: Value = client
        .post(format!("{gw}/api/oauth/start"))
        .json(&json!({"provider": "chatgpt"}))
        .send().await.unwrap().json().await.unwrap();
    let state = start["state"].as_str().unwrap().to_string();
    let callback: Value = client
        .get(format!("{gw}/auth/callback?code=abc&state={state}&client_id=oaiapp_test"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(callback["connected"], true, "{callback}");
    let token_calls: Vec<String> = seen
        .lock().unwrap().iter()
        .filter(|(path, _, _)| path.ends_with("/oauth/token"))
        .map(|(_, _, body)| body.clone())
        .collect();
    assert_eq!(token_calls.len(), 1, "{token_calls:?}");
    assert!(token_calls[0].contains("client_id=oaiapp_test"), "{}", token_calls[0]);
    assert!(!token_calls[0].contains("dynamic_agent_client"), "{}", token_calls[0]);
    assert!(token_calls[0].contains("resource=https%3A%2F%2Fapi.openai.com%2Fv1"), "{}", token_calls[0]);

    // Returning sign-in reuses the issued id, no agent_name_hint.
    let start: Value = client
        .post(format!("{gw}/api/oauth/start"))
        .json(&json!({"provider": "chatgpt"}))
        .send().await.unwrap().json().await.unwrap();
    let auth_url = start["authUrl"].as_str().unwrap();
    assert!(auth_url.contains("client_id=oaiapp_test"), "{auth_url}");
    assert!(!auth_url.contains("agent_name_hint"), "{auth_url}");

    // Refresh also uses the issued id.
    let refreshed: Value = client
        .post(format!("{gw}/api/oauth/refresh"))
        .json(&json!({"provider": "chatgpt"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(refreshed["refreshed"], true, "{refreshed}");
    let last = seen.lock().unwrap().last().unwrap().2.clone();
    assert!(last.contains("grant_type=refresh_token"), "{last}");
    assert!(last.contains("client_id=oaiapp_test"), "{last}");

    // OpenRouter PKCE: no client id anywhere, key wired into provider.
    let put = client
        .put(format!("{gw}/api/oauth/providers/openrouter"))
        .json(&json!({
            "name": "OpenRouter",
            "authUrl": format!("{mock}/auth"),
            "tokenUrl": format!("{mock}/api/v1/auth/keys"),
            "clientId": "",
            "scopes": []
        }))
        .send().await.unwrap();
    assert_eq!(put.status().as_u16(), 200);
    let start: Value = client
        .post(format!("{gw}/api/oauth/start"))
        .json(&json!({"provider": "openrouter"}))
        .send().await.unwrap().json().await.unwrap();
    let auth_url = start["authUrl"].as_str().unwrap().to_string();
    assert!(auth_url.contains("callback_url="), "{auth_url}");
    assert!(auth_url.contains("code_challenge="), "{auth_url}");
    assert!(!auth_url.contains("client_id"), "{auth_url}");
    let state = start["state"].as_str().unwrap().to_string();
    let callback: Value = client
        .get(format!("{gw}/api/oauth/callback?code=or-code&state={state}"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(callback["connected"], true, "{callback}");
    assert_eq!(callback["providerWired"], true, "{callback}");
    assert!(!callback.to_string().contains("sk-or-test123"), "key leaked: {callback}");

    let providers: Value = client
        .get(format!("{gw}/api/providers"))
        .send().await.unwrap().json().await.unwrap();
    let openrouter = providers["providers"]
        .as_array().unwrap().iter()
        .find(|p| p["id"] == "openrouter")
        .expect("openrouter provider wired");
    assert_eq!(openrouter["hasApiKey"], true);
    assert!(!providers.to_string().contains("sk-or-test123"), "key leaked in providers");
}

#[tokio::test]
async fn device_pkce_and_preset_override_reset() {
    let (mock, seen) = spawn_mock_oauth().await;
    let gw = spawn_gateway().await;
    let client = reqwest::Client::new();

    // Qwen-shaped device flow: PKCE challenge on device request,
    // verifier (server-side only) on poll.
    let put = client
        .put(format!("{gw}/api/oauth/providers/qwen-code"))
        .json(&json!({
            "name": "Qwen Code",
            "authUrl": "",
            "tokenUrl": format!("{mock}/oauth/token"),
            "deviceUrl": format!("{mock}/oauth/device"),
            "clientId": "qwen-code-cli",
            "scopes": ["model:invoke", "profile:read"]
        }))
        .send().await.unwrap();
    assert_eq!(put.status().as_u16(), 200);

    let device: Value = client
        .post(format!("{gw}/api/oauth/device"))
        .json(&json!({"provider": "qwen-code"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(device["user_code"], "ABCD-1234", "{device}");
    let device_body = seen.lock().unwrap().last().unwrap().2.clone();
    assert!(device_body.contains("client_id=qwen-code-cli"), "{device_body}");
    assert!(device_body.contains("code_challenge="), "{device_body}");
    assert!(device_body.contains("code_challenge_method=S256"), "{device_body}");
    assert!(!device_body.contains("code_verifier"), "{device_body}");

    let pending: Value = client
        .post(format!("{gw}/api/oauth/device/poll"))
        .json(&json!({"provider": "qwen-code", "deviceCode": "pending"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(pending["pending"], true, "{pending}");

    let poll: Value = client
        .post(format!("{gw}/api/oauth/device/poll"))
        .json(&json!({"provider": "qwen-code", "deviceCode": "dev-1"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(poll["connected"], true, "{poll}");
    let poll_body = seen.lock().unwrap().last().unwrap().2.clone();
    assert!(poll_body.contains("code_verifier="), "{poll_body}");
    assert!(poll_body.contains("client_id=qwen-code-cli"), "{poll_body}");

    // Removing the override reverts to the built-in preset, token kept.
    let deleted: Value = client
        .delete(format!("{gw}/api/oauth/providers/qwen-code"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(deleted["revertedToPreset"], true, "{deleted}");
    assert_eq!(deleted["tokenDeleted"], false, "{deleted}");
    let list: Value = client
        .get(format!("{gw}/api/oauth"))
        .send().await.unwrap().json().await.unwrap();
    let qwen = find(&list, "qwen-code");
    assert_eq!(qwen["overridden"], false);
    assert_eq!(qwen["tokenUrl"], "https://auth.qwen.ai/api/oauth/token");
    assert_eq!(qwen["connected"], true);

    // Disconnect works on a built-in preset and keeps it listed.
    let disconnected: Value = client
        .post(format!("{gw}/api/oauth/disconnect"))
        .json(&json!({"provider": "qwen-code"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(disconnected["disconnected"], true, "{disconnected}");
    let list: Value = client
        .get(format!("{gw}/api/oauth"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(find(&list, "qwen-code")["connected"], false);
}

#[tokio::test]
async fn anthropic_json_pkce_and_copilot_device_exchange() {
    let (mock, seen) = spawn_mock_oauth().await;
    let gw = spawn_gateway().await;
    let client = reqwest::Client::new();

    // Anthropic: PKCE start carries code=true + exact public client;
    // token exchange is JSON with state, never a secret.
    let put = client
        .put(format!("{gw}/api/oauth/providers/anthropic"))
        .json(&json!({
            "name": "Anthropic Claude",
            "authUrl": format!("{mock}/oauth/authorize"),
            "tokenUrl": format!("{mock}/v1/oauth/token"),
            "clientId": "9d1c250a-e61b-44d9-88ed-5944d1962f5e",
            "scopes": ["org:create_api_key", "user:profile", "user:inference"]
        }))
        .send().await.unwrap();
    assert_eq!(put.status().as_u16(), 200);
    let start: Value = client
        .post(format!("{gw}/api/oauth/start"))
        .json(&json!({"provider": "anthropic"}))
        .send().await.unwrap().json().await.unwrap();
    let auth_url = start["authUrl"].as_str().unwrap().to_string();
    assert!(auth_url.contains("client_id=9d1c250a-e61b-44d9-88ed-5944d1962f5e"), "{auth_url}");
    assert!(auth_url.contains("code=true"), "{auth_url}");
    assert!(auth_url.contains("code_challenge_method=S256"), "{auth_url}");
    assert_eq!(start["redirectUri"], "http://127.0.0.1:54545/callback");
    let state = start["state"].as_str().unwrap().to_string();
    let callback: Value = client
        .get(format!("{gw}/api/oauth/callback?code=ant-code&state={state}"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(callback["connected"], true, "{callback}");
    let (headers, body) = seen.lock().unwrap().iter()
        .find(|(path, _, _)| path.ends_with("/v1/oauth/token"))
        .map(|(_, h, b)| (h.clone(), b.clone())).unwrap();
    assert!(headers.contains("content-type: application/json"), "{headers}");
    let sent: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(sent["grant_type"], "authorization_code");
    assert_eq!(sent["client_id"], "9d1c250a-e61b-44d9-88ed-5944d1962f5e");
    assert_eq!(sent["code"], "ant-code");
    assert_eq!(sent["state"], state);
    assert_eq!(sent["redirect_uri"], "http://127.0.0.1:54545/callback");
    assert!(!sent["code_verifier"].as_str().unwrap().is_empty());
    assert!(sent.get("client_secret").is_none(), "{sent}");

    // Copilot: device poll, then copilot_internal exchange with the
    // GitHub token; refresh re-exchanges the durable grant.
    let put = client
        .put(format!("{gw}/api/oauth/providers/github-copilot"))
        .json(&json!({
            "name": "Muse",
            "authUrl": format!("{mock}/login/oauth/authorize"),
            "tokenUrl": format!("{mock}/login/oauth/access_token"),
            "deviceUrl": format!("{mock}/oauth/device"),
            "clientId": "Iv1.b507a08c87ecfe98",
            "scopes": ["read:user"]
        }))
        .send().await.unwrap();
    assert_eq!(put.status().as_u16(), 200);
    let device: Value = client
        .post(format!("{gw}/api/oauth/device"))
        .json(&json!({"provider": "github-copilot"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(device["user_code"], "ABCD-1234", "{device}");
    let poll: Value = client
        .post(format!("{gw}/api/oauth/device/poll"))
        .json(&json!({"provider": "github-copilot", "deviceCode": "dev-1"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(poll["connected"], true, "{poll}");
    assert!(!poll.to_string().contains("copilot-at-1"), "token leaked: {poll}");
    let copilot_calls: Vec<String> = seen.lock().unwrap().iter()
        .filter(|(path, _, _)| path.ends_with("/copilot_internal/v2/token"))
        .map(|(_, h, _)| h.clone()).collect();
    assert_eq!(copilot_calls.len(), 1, "{copilot_calls:?}");
    assert!(copilot_calls[0].contains("authorization: token at-1"), "{}", copilot_calls[0]);
    assert!(copilot_calls[0].contains("copilot-integration-id: vscode-chat"), "{}", copilot_calls[0]);

    let refreshed: Value = client
        .post(format!("{gw}/api/oauth/refresh"))
        .json(&json!({"provider": "github-copilot"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(refreshed["refreshed"], true, "{refreshed}");
    let copilot_calls = seen.lock().unwrap().iter()
        .filter(|(path, _, _)| path.ends_with("/copilot_internal/v2/token")).count();
    assert_eq!(copilot_calls, 2);
}
