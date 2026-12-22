//! Codex integration API end-to-end: status / connect / reload-models /
//! shim / disconnect against a throwaway user home (body overrides), so
//! the real `~/.codex` is never touched.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use serde_json::{json, Value};
use urmate_gateway::config::{normalize_provider, Config};
use urmate_gateway::server::{build_app, AppState};

#[tokio::test]
async fn codex_api_connect_reload_shim_disconnect() {
    let root = std::env::temp_dir().join(format!(
        "ulg-codex-api-{}",
        urmate_gateway::util::random_hex(6)
    ));
    let user_home = root.join("home");
    let gw_home = root.join("gw");
    std::fs::create_dir_all(user_home.join(".codex")).unwrap();
    std::fs::create_dir_all(&gw_home).unwrap();
    let original = "model = \"gpt-5\"\nmodel_provider = \"openai\"\n";
    std::fs::write(user_home.join(".codex/config.toml"), original).unwrap();
    // Fake real Codex binary for the shim to wrap.
    let real_dir = root.join("realbin");
    std::fs::create_dir_all(&real_dir).unwrap();
    let real = real_dir.join("codex");
    std::fs::write(&real, "#!/bin/sh\necho real-codex\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut cfg = Config::default();
    cfg.providers.push(
        normalize_provider(
            &json!({"id": "mock", "name": "Mock", "adapter": "openai-chat",
                    "baseUrl": "http://127.0.0.1:9/v1",
                    "models": ["mock-model", "mock-mini"]}),
            None,
        )
        .unwrap(),
    );
    cfg.default_model = "mock/mock-model".into();
    let state = AppState::new(gw_home.clone(), cfg);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, build_app(state)).await;
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let body = json!({
        "home": user_home.display().to_string(),
        "pathDirs": [
            user_home.join(".local/bin").display().to_string(),
            real_dir.display().to_string(),
        ],
    });

    // Status before connect: disconnected, models known, commands present.
    // (GET status reads the real home; the POSTs below carry overrides, so
    // assert on their returned status payloads instead.)
    let reload_early = client
        .post(format!("{base}/api/codex/reload-models"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(reload_early.status().as_u16(), 409);

    let connected: Value = client
        .post(format!("{base}/api/codex/connect"))
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(connected["state"], "connected", "{connected}");
    assert_eq!(connected["modelCount"], 2);
    assert_eq!(connected["commands"]["launch"], "codex");
    assert_eq!(connected["commands"]["profile"], "codex --profile urmate");
    let config = std::fs::read_to_string(user_home.join(".codex/config.toml")).unwrap();
    assert!(config.contains("model_provider = \"urmate\""), "{config}");
    assert!(config.contains("model_catalog_json = "));
    assert!(config.contains("[model_providers.urmate]"));
    let catalog: Value = serde_json::from_str(
        &std::fs::read_to_string(user_home.join(".codex/urmate-catalog.json")).unwrap(),
    )
    .unwrap();
    let slugs: Vec<&str> = catalog["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["slug"].as_str().unwrap())
        .collect();
    assert_eq!(slugs, vec!["mock/mock-model", "mock/mock-mini"]);

    // Reload models: catalog regenerated, still connected, no dup tables.
    let reloaded: Value = client
        .post(format!("{base}/api/codex/reload-models"))
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reloaded["state"], "connected", "{reloaded}");
    assert_eq!(reloaded["action"], "models-reloaded");
    let config = std::fs::read_to_string(user_home.join(".codex/config.toml")).unwrap();
    assert_eq!(config.matches("[model_providers.urmate]").count(), 1);

    // Shim install + status, then uninstall via action.
    let shimmed: Value = client
        .post(format!("{base}/api/codex/shim"))
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(shimmed["shim"]["installed"], true, "{shimmed}");
    #[cfg(unix)]
    assert_eq!(shimmed["shim"]["healthy"], true, "{shimmed}");
    let mut unshim_body = body.clone();
    unshim_body["action"] = json!("uninstall");
    let unshimmed: Value = client
        .post(format!("{base}/api/codex/shim"))
        .json(&unshim_body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unshimmed["shim"]["installed"], false);

    // Disconnect restores the user's original root settings.
    let disconnected: Value = client
        .post(format!("{base}/api/codex/disconnect"))
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disconnected["state"], "disconnected", "{disconnected}");
    let restored = std::fs::read_to_string(user_home.join(".codex/config.toml")).unwrap();
    assert_eq!(restored, original);
    assert!(!user_home.join(".codex/urmate-catalog.json").exists());
    assert!(!user_home.join(".codex/urmate.config.toml").exists());

    let _ = std::fs::remove_dir_all(&root);
}
