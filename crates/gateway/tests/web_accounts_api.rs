//! Web multi-account + Grok Web + FreeModels API integration tests.
//! Owner: Gaurav Kumar Yadav — urmate.tech, MIT.

use serde_json::{json, Value};
use urmate_gateway::config::Config;
use urmate_gateway::server::{build_app, AppState};

async fn spawn_gateway() -> (String, std::path::PathBuf) {
    let home = std::env::temp_dir().join(format!(
        "ulg-web-accounts-{}", urmate_gateway::util::random_hex(6)));
    std::fs::create_dir_all(&home).unwrap();
    let state = AppState::new(home.clone(), Config::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, build_app(state)).await;
    });
    (format!("http://{addr}"), home)
}

#[tokio::test]
async fn web_accounts_grok_and_freemodels_api() {
    let (gw, home) = spawn_gateway().await;
    let client = reqwest::Client::new();

    // Presets include FreeModels (free, no key) and Grok Web local.
    let presets: Value = client.get(format!("{gw}/api/presets"))
        .send().await.unwrap().json().await.unwrap();
    let list = presets["presets"].as_array().cloned()
        .unwrap_or_else(|| presets.as_array().cloned().unwrap_or_default());
    let fmodels = list.iter().find(|p| p["id"] == "fmodels")
        .expect("fmodels preset");
    assert_eq!(fmodels["adapter"], "freemodels");
    assert_eq!(fmodels["category"], "free");
    assert_eq!(fmodels["requiresApiKey"], false);
    assert!(list.iter().any(|p| p["id"] == "grok-web-local"));

    // Grok status: stopped, models listed, no cookie yet.
    let status: Value = client.get(format!("{gw}/api/grokweb/status"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(status["providerId"], "grokweb");
    assert_eq!(status["port"], 8770);
    assert_eq!(status["models"][0], "grok-fast");
    assert_eq!(status["cookieConfigured"], false);

    // Default account is listed first for every web provider.
    for provider in ["museai", "geminiweb", "chatgptweb", "claudeweb", "grokweb"] {
        let payload: Value = client
            .get(format!("{gw}/api/web-accounts/{provider}"))
            .send().await.unwrap().json().await.unwrap();
        assert_eq!(payload["accounts"][0]["id"], "default", "{provider}");
        assert_eq!(payload["accounts"][0]["isDefault"], true);
    }

    // Add a Grok account with a generated password (shown once).
    let created: Value = client.post(format!("{gw}/api/web-accounts/grokweb"))
        .json(&json!({"label": "Work"}))
        .send().await.unwrap().json().await.unwrap();
    let generated = created["generatedPassword"].as_str()
        .expect("generated password returned once").to_string();
    assert!(generated.len() >= 12);
    let work = created["accounts"].as_array().unwrap().iter()
        .find(|a| a["label"] == "Work").unwrap().clone();
    assert_eq!(work["cookieConfigured"], false);
    assert!(work["port"].as_u64().unwrap() > 8770);

    // Listing never returns the password or its hash.
    let listed: Value = client.get(format!("{gw}/api/web-accounts/grokweb"))
        .send().await.unwrap().json().await.unwrap();
    let text = listed.to_string();
    assert!(!text.contains(&generated), "password leaked in list");
    assert!(!text.contains("passwordHash"), "hash leaked in list");
    let stored = std::fs::read_to_string(home.join("grokweb/accounts.json")).unwrap();
    assert!(!stored.contains(&generated), "raw password persisted");

    // Duplicate label and reserved label are rejected.
    let dup = client.post(format!("{gw}/api/web-accounts/grokweb"))
        .json(&json!({"label": "work"})).send().await.unwrap();
    assert_eq!(dup.status().as_u16(), 409);
    let reserved = client.post(format!("{gw}/api/web-accounts/grokweb"))
        .json(&json!({"label": "Default"})).send().await.unwrap();
    assert_eq!(reserved.status().as_u16(), 400);

    // Labelled cookie sync routes into the isolated account config,
    // Grok-whitelisted; the default config is untouched.
    let synced: Value = client.post(format!("{gw}/api/grokweb/cookie-sync"))
        .json(&json!({"password": generated, "accountLabel": "Work",
                      "cookie": "sso=aaa; evil=drop-me; x-userid=user-1"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(synced["ok"], true, "{synced}");
    assert_eq!(synced["account"], "Work");
    let account_cfg = std::fs::read_to_string(
        home.join("grokweb/accounts/work/config.json")).unwrap();
    assert!(account_cfg.contains("sso=aaa"));
    assert!(!account_cfg.contains("evil"));
    assert!(!home.join("grokweb/config.json").exists());

    // Wrong password for the label is rejected, never defaulted.
    let wrong = client.post(format!("{gw}/api/grokweb/cookie-sync"))
        .json(&json!({"password": "wrong-password", "accountLabel": "Work",
                      "cookie": "sso=bbb"}))
        .send().await.unwrap();
    assert_eq!(wrong.status().as_u16(), 401);

    // Pause / resume / delete.
    let paused: Value = client
        .post(format!("{gw}/api/web-accounts/grokweb/work/pause"))
        .json(&json!({})).send().await.unwrap().json().await.unwrap();
    let work = paused["accounts"].as_array().unwrap().iter()
        .find(|a| a["id"] == "work").unwrap();
    assert_eq!(work["paused"], true);
    assert_eq!(work["usable"], false);
    let resumed: Value = client
        .post(format!("{gw}/api/web-accounts/grokweb/work/resume"))
        .json(&json!({})).send().await.unwrap().json().await.unwrap();
    let work = resumed["accounts"].as_array().unwrap().iter()
        .find(|a| a["id"] == "work").unwrap();
    assert_eq!(work["usable"], true);
    assert_eq!(work["cookieConfigured"], true);
    let deleted: Value = client
        .delete(format!("{gw}/api/web-accounts/grokweb/work"))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(deleted["deleted"], "work");
    assert!(!home.join("grokweb/accounts/work").exists());

    // FreeModels provider: discovery is the static list (no network).
    let created: Value = client.post(format!("{gw}/api/providers"))
        .json(&json!({"id": "fmodels", "name": "FreeModels",
                      "adapter": "freemodels",
                      "baseUrl": "https://freemodels-chat.freemodels.workers.dev",
                      "models": ["gpt-6-astra"], "presetId": "fmodels",
                      "enabled": true}))
        .send().await.unwrap().json().await.unwrap();
    assert!(created.to_string().contains("fmodels"), "{created}");
    let discovered: Value = client
        .post(format!("{gw}/api/providers/fmodels/discover"))
        .json(&json!({})).send().await.unwrap().json().await.unwrap();
    assert_eq!(discovered["ok"], true, "{discovered}");
    assert_eq!(discovered["models"], json!(["gpt-6-astra"]));

    let _ = std::fs::remove_dir_all(&home);
}
