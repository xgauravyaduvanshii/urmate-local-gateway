//! Config persistence: `~/.urmate-gateway/config.json`
//! (override dir with `$URMATE_GATEWAY_HOME`). JSON shape is compatible with
//! the Node build of Urmate Local Gateway.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use crate::presets::get_preset;
use crate::util::{mask_key, slugify, trim_slash};

pub const ADAPTERS: [&str; 4] = ["openai-chat", "anthropic", "responses", "gemini"];

/// Normalize adapter aliases ("openai", "chat", "openai-responses", ...).
pub fn normalize_adapter(raw: &str) -> String {
    match raw.trim().to_lowercase().replace('_', "-").as_str() {
        "anthropic" | "claude" | "messages" => "anthropic".into(),
        "responses" | "openai-responses" | "response" => "responses".into(),
        "gemini" | "google" | "google-gemini" => "gemini".into(),
        _ => "openai-chat".into(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub adapter: String,
    pub base_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key: String,
    pub models: Vec<String>,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<String>,
    /// Env var to read the key from when `api_key` is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
}

impl Default for Provider {
    fn default() -> Self {
        Provider {
            id: String::new(),
            name: String::new(),
            adapter: "openai-chat".into(),
            base_url: String::new(),
            api_key: String::new(),
            models: Vec::new(),
            enabled: true,
            preset_id: None,
            env_key: None,
            headers: None,
        }
    }
}

impl Provider {
    /// Stored key, else `$env_key`, else the preset's env var.
    pub fn resolved_key(&self) -> String {
        if !self.api_key.is_empty() {
            return self.api_key.clone();
        }
        let env_name = self
            .env_key
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.preset_id
                    .as_deref()
                    .and_then(get_preset)
                    .map(|p| p.env_key.to_string())
                    .filter(|s| !s.is_empty())
            });
        match env_name {
            Some(name) => std::env::var(&name).unwrap_or_default(),
            None => String::new(),
        }
    }

    /// Dashboard-safe view: key masked, never the raw secret.
    pub fn public_json(&self) -> Value {
        let masked = mask_key(&self.api_key);
        let mut v = serde_json::to_value(self).unwrap_or(Value::Null);
        if let Value::Object(ref mut m) = v {
            m.insert("apiKey".into(), Value::String(masked.clone()));
            m.insert("apiKeyMasked".into(), Value::String(masked));
            m.insert("hasApiKey".into(), Value::Bool(!self.api_key.is_empty()));
            m.insert("hasKey".into(), Value::Bool(!self.api_key.is_empty()));
            m.insert(
                "envKeySet".into(),
                Value::Bool(
                    self.env_key
                        .as_deref()
                        .map(|n| std::env::var(n).map(|v| !v.is_empty()).unwrap_or(false))
                        .unwrap_or(false),
                ),
            );
        }
        v
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub host: String,
    pub port: u16,
    pub log_level: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            host: "127.0.0.1".into(),
            port: 20200,
            log_level: "info".into(),
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub providers: Vec<Provider>,
    /// Gateway API keys clients must present (empty = no auth, local only).
    pub api_keys: Vec<String>,
    pub default_model: String,
    pub settings: Settings,
}

pub fn gateway_home() -> PathBuf {
    match std::env::var("URMATE_GATEWAY_HOME") {
        Ok(v) if !v.trim().is_empty() => PathBuf::from(v),
        _ => {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            PathBuf::from(home).join(".urmate-gateway")
        }
    }
}

pub fn config_path_in(home: &std::path::Path) -> PathBuf {
    home.join("config.json")
}
pub fn config_path() -> PathBuf {
    config_path_in(&gateway_home())
}

fn normalize_models(raw: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(Value::Array(items)) = raw {
        for m in items {
            let id = match m {
                Value::String(s) => Some(s.clone()),
                Value::Object(o) => o
                    .get("id")
                    .or_else(|| o.get("name"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                _ => None,
            };
            if let Some(id) = id {
                if !id.is_empty() && !out.contains(&id) {
                    out.push(id);
                }
            }
        }
    }
    out
}

fn str_field<'a>(o: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| o.get(*k).and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
}

/// Build a validated Provider from arbitrary dashboard/CLI JSON.
/// `existing_ids` uniquifies the slug when creating a new provider.
pub fn normalize_provider(
    raw: &Value,
    existing_ids: Option<&HashSet<String>>,
) -> Result<Provider, String> {
    let o = raw
        .as_object()
        .ok_or_else(|| "provider must be an object".to_string())?;
    let name = str_field(o, &["name", "id"])
        .unwrap_or("Provider")
        .trim()
        .to_string();
    let mut id = slugify(str_field(o, &["id"]).unwrap_or(&name));
    if let Some(ids) = existing_ids {
        let base = id.clone();
        let mut n = 2;
        while ids.contains(&id) {
            id = format!("{base}-{n}");
            n += 1;
        }
    }
    let base_url = trim_slash(
        str_field(o, &["baseUrl", "base_url"]).unwrap_or("").trim(),
    )
    .to_string();
    if base_url.is_empty() {
        return Err(format!("provider \"{name}\" needs a baseUrl"));
    }
    if !(base_url.starts_with("http://") || base_url.starts_with("https://"))
        || base_url.contains(char::is_whitespace)
    {
        return Err(format!("provider \"{name}\" has an invalid baseUrl: {base_url}"));
    }
    let headers = o.get("headers").and_then(|h| h.as_object()).map(|h| {
        h.iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    v.as_str().map(|s| s.to_string()).unwrap_or_else(|| v.to_string()),
                )
            })
            .collect::<BTreeMap<_, _>>()
    });
    Ok(Provider {
        id,
        name,
        adapter: normalize_adapter(str_field(o, &["adapter", "dialect"]).unwrap_or("openai-chat")),
        base_url,
        api_key: str_field(o, &["apiKey", "api_key"]).unwrap_or("").to_string(),
        models: normalize_models(o.get("models")),
        enabled: o.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
        preset_id: str_field(o, &["presetId", "preset_id"]).map(|s| s.to_string()),
        env_key: str_field(o, &["envKey", "env_key"]).map(|s| s.to_string()),
        headers,
    })
}

pub fn normalize_config(raw: &Value) -> Config {
    let mut cfg = Config::default();
    let Some(o) = raw.as_object() else { return cfg };
    let mut ids = HashSet::new();
    if let Some(Value::Array(providers)) = o.get("providers") {
        for p in providers {
            if let Ok(np) = normalize_provider(p, Some(&ids)) {
                ids.insert(np.id.clone());
                cfg.providers.push(np);
            }
        }
    }
    if let Some(Value::Array(keys)) = o.get("apiKeys") {
        cfg.api_keys = keys
            .iter()
            .filter_map(|k| match k {
                Value::String(s) => Some(s.clone()),
                Value::Object(m) => m.get("key").and_then(|v| v.as_str()).map(|s| s.into()),
                _ => None,
            })
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(dm) = o.get("defaultModel").and_then(|v| v.as_str()) {
        cfg.default_model = dm.to_string();
    }
    if let Some(s) = o.get("settings") {
        if let Ok(settings) = serde_json::from_value::<Settings>(s.clone()) {
            cfg.settings = settings;
        }
    }
    if cfg.settings.host.is_empty() {
        cfg.settings.host = "127.0.0.1".into();
    }
    if cfg.settings.port == 0 {
        cfg.settings.port = 20200;
    }
    cfg
}

pub fn load_config_from(home: &std::path::Path) -> Result<Config, String> {
    std::fs::create_dir_all(home).map_err(|e| e.to_string())?;
    let file = config_path_in(home);
    if !file.exists() {
        let cfg = Config::default();
        save_config_to(home, &cfg)?;
        return Ok(cfg);
    }
    let raw = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let value: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("Failed to parse {}: {e}", file.display()))?;
    Ok(normalize_config(&value))
}

pub fn load_config() -> Result<Config, String> {
    load_config_from(&gateway_home())
}

pub fn save_config_to(home: &std::path::Path, cfg: &Config) -> Result<Config, String> {
    std::fs::create_dir_all(home).map_err(|e| e.to_string())?;
    let normalized = normalize_config(&serde_json::to_value(cfg).unwrap_or(Value::Null));
    let file = config_path_in(home);
    let tmp = home.join(format!("config.json.tmp-{}", std::process::id()));
    let body = serde_json::to_string_pretty(&normalized).map_err(|e| e.to_string())? + "\n";
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    Ok(normalized)
}

pub fn save_config(cfg: &Config) -> Result<Config, String> {
    save_config_to(&gateway_home(), cfg)
}

/// Create config if missing (or overwrite with `force`). Returns (path, created, config).
pub fn init_config(force: bool) -> Result<(PathBuf, bool, Config), String> {
    let home = gateway_home();
    std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    let file = config_path_in(&home);
    if file.exists() && !force {
        return Ok((file, false, load_config_from(&home)?));
    }
    let cfg = save_config_to(&home, &Config::default())?;
    Ok((file, true, cfg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_normalization_and_masking() {
        let p = normalize_provider(
            &json!({"name":"My OpenAI","adapter":"openai-responses","baseUrl":"https://api.openai.com/v1/",
                    "apiKey":"sk-secret-123456","models":["gpt-4o",{"id":"gpt-4o-mini"},"gpt-4o"]}),
            None,
        )
        .unwrap();
        assert_eq!(p.id, "my-openai");
        assert_eq!(p.adapter, "responses");
        assert_eq!(p.base_url, "https://api.openai.com/v1");
        assert_eq!(p.models, vec!["gpt-4o", "gpt-4o-mini"]);
        let public = p.public_json();
        assert_eq!(public["apiKey"], "sk-s••••3456");
        assert_eq!(public["hasApiKey"], true);
        assert!(!public.to_string().contains("secret"));
    }

    #[test]
    fn config_roundtrip_temp_home() {
        let home = std::env::temp_dir().join(format!("ulg-test-{}", crate::util::random_hex(6)));
        let mut cfg = load_config_from(&home).unwrap();
        assert_eq!(cfg.settings.port, 20200);
        cfg.default_model = "openai/gpt-4o".into();
        cfg.api_keys.push("ulg-test".into());
        save_config_to(&home, &cfg).unwrap();
        let again = load_config_from(&home).unwrap();
        assert_eq!(again.default_model, "openai/gpt-4o");
        assert_eq!(again.api_keys, vec!["ulg-test"]);
        let _ = std::fs::remove_dir_all(&home);
    }
}
