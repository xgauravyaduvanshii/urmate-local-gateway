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

pub const ADAPTERS: [&str; 6] = ["openai-chat", "anthropic", "responses", "gemini", "acp", "freemodels"];

/// Normalize adapter aliases ("openai", "chat", "openai-responses", ...).
pub fn normalize_adapter(raw: &str) -> String {
    match raw.trim().to_lowercase().replace('_', "-").as_str() {
        "anthropic" | "claude" | "messages" => "anthropic".into(),
        "responses" | "openai-responses" | "response" => "responses".into(),
        "gemini" | "google" | "google-gemini" => "gemini".into(),
        "acp" | "stdio" | "agent-client-protocol" => "acp".into(),
        "freemodels" | "free-models" | "fmodels" => "freemodels".into(),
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
    /// Key pool: rotated round-robin, cooled down on 429/401.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub api_keys: Vec<String>,
    /// Allow metadata/link-local base URLs (SSRF guard opt-out, local dev).
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_local: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// "http" (default) | "acp" (stdio child-process agent, see command/args).
    #[serde(default = "http_kind", skip_serializing_if = "is_http_kind")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    /// Auth shape: bearer|x-api-key|api-key|azure-api-key|goog-api-key|
    /// bedrock-bearer|bedrock-sigv4|vertex-bearer|none|<custom header name via authHeader>
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub auth_style: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub auth_header: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub api_version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub region: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_id: String,
    /// Declared capabilities: vision, webSearch, tools, reasoning,
    /// structuredOutput, embeddings, images (bool) + free-form extras.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub capabilities: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effort_ladder: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub quirks: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sibling_group: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account_pool: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub paused: bool,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub paused_until_unix: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pause_reason: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub free_model: bool,
    #[serde(default = "one_u32", skip_serializing_if = "is_one_u32")]
    pub weight: u32,
}
pub fn http_kind() -> String { "http".into() }
pub fn is_http_kind(k: &String) -> bool { k.is_empty() || k == "http" }
pub fn is_zero_i64(v: &i64) -> bool { *v == 0 }
pub fn is_one_u32(v: &u32) -> bool { *v == 1 }

pub fn is_false(b: &bool) -> bool { !*b }

/// Expand `${VAR}` references from the environment (missing vars -> empty).
pub fn expand_env_refs(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let name = &after[..end];
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    out.push_str(&std::env::var(name).unwrap_or_default());
                } else {
                    out.push_str(&rest[start..start + 2 + end + 1]);
                }
                rest = &after[end + 1..];
            }
            None => { out.push_str(&rest[start..]); rest = ""; }
        }
    }
    out.push_str(rest);
    out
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
            api_keys: Vec::new(),
            allow_local: false,
            timeout_ms: None,
            kind: "http".into(), command: String::new(), args: Vec::new(), cwd: String::new(),
            auth_style: String::new(), auth_header: String::new(), api_version: String::new(),
            region: String::new(), project_id: String::new(), capabilities: BTreeMap::new(),
            context_window: None, max_output_tokens: None, effort_ladder: Vec::new(),
            quirks: BTreeMap::new(), sibling_group: String::new(), account_pool: String::new(),
            paused: false, paused_until_unix: 0, pause_reason: String::new(),
            free_model: false, weight: 1,
        }
    }
}

impl Provider {
    /// All usable keys: pool first, then single key, env refs expanded.
    pub fn resolved_keys(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for raw in self.api_keys.iter().chain(std::iter::once(&self.api_key)) {
            let k = expand_env_refs(raw).trim().to_string();
            if !k.is_empty() && !out.contains(&k) { out.push(k); }
        }
        if out.is_empty() {
            let single = self.env_fallback_key();
            if !single.is_empty() { out.push(single); }
        }
        out
    }

    fn env_fallback_key(&self) -> String {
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

    /// Stored key, else `$env_key`, else the preset's env var.
    pub fn resolved_key(&self) -> String {
        if !self.api_key.is_empty() {
            return expand_env_refs(&self.api_key);
        }
        if let Some(k) = self.api_keys.first() {
            let k = expand_env_refs(k);
            if !k.is_empty() { return k; }
        }
        self.env_fallback_key()
    }

    /// Dashboard-safe view: key masked, never the raw secret.
    pub fn public_json(&self) -> Value {
        let masked = mask_key(&self.api_key);
        let mut v = serde_json::to_value(self).unwrap_or(Value::Null);
        if let Value::Object(ref mut m) = v {
            m.insert("apiKey".into(), Value::String(masked.clone()));
            m.insert("apiKeyMasked".into(), Value::String(masked));
            m.insert("hasApiKey".into(), Value::Bool(!self.api_key.is_empty()));
            m.insert("hasKey".into(), Value::Bool(!self.api_key.is_empty() || !self.api_keys.is_empty()));
            m.insert("apiKeys".into(), Value::Array(self.api_keys.iter().map(|k| Value::String(mask_key(k))).collect()));
            m.insert("apiKeyCount".into(), Value::from(self.resolved_keys().len()));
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
    #[serde(default = "default_request_timeout_ms")]
    pub request_timeout_ms: u64,
    #[serde(default = "default_stream_timeout_ms")]
    pub stream_timeout_ms: u64,
    #[serde(default = "default_connect_timeout_ms")]
    pub connect_timeout_ms: u64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

pub fn default_request_timeout_ms() -> u64 { 120_000 }
pub fn default_stream_timeout_ms() -> u64 { 300_000 }
pub fn default_connect_timeout_ms() -> u64 { 15_000 }

impl Default for Settings {
    fn default() -> Self {
        Settings {
            host: "127.0.0.1".into(),
            port: 20200,
            log_level: "info".into(),
            request_timeout_ms: default_request_timeout_ms(),
            stream_timeout_ms: default_stream_timeout_ms(),
            connect_timeout_ms: default_connect_timeout_ms(),
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ComboTarget { pub model: String, #[serde(default = "one_u32")] pub weight: u32 }
pub fn one_u32() -> u32 { 1 }

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Combo {
    pub id: String,
    pub name: String,
    pub targets: Vec<ComboTarget>,
    /// "failover" (listed order) | "weighted" (smooth weighted round-robin start)
    #[serde(default = "failover_strategy")]
    pub strategy: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Per-target cooldown after a retryable failure (seconds, 0 = off).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub cooldown_seconds: u64,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub budget_tokens: i64,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub budget_usd: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub policy: BTreeMap<String, Value>,
}
pub fn is_zero_u64(v: &u64) -> bool { *v == 0 }
pub fn is_zero_f64(v: &f64) -> bool { *v == 0.0 }
pub fn failover_strategy() -> String { "failover".into() }
pub fn default_true() -> bool { true }

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Price {
    /// "provider/model", bare model, "provider/*" or "*"
    pub model: String,
    pub input_per_1m: f64,
    pub output_per_1m: f64,
    #[serde(default = "usd")]
    pub currency: String,
}
pub fn usd() -> String { "USD".into() }

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub default_model: String,
    pub settings: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct OAuthProvider {
    pub id: String,
    pub name: String,
    pub auth_url: String,
    pub token_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device_url: String,
    pub client_id: String,
    /// Name of env var holding the client secret (never stored inline).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_secret_env: String,
    pub scopes: Vec<String>,
    /// Siblings sharing one login/token slot (2.12).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sibling_group: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub shared_login: bool,
    /// Only the refresh owner may refresh the shared token.
    #[serde(default, skip_serializing_if = "is_false")]
    pub refresh_owner: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Sidecar {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub search_model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub vision_model: String,
    /// Master opt-in for automatic pre-call sidecar injection (1.10/1.11).
    #[serde(default, skip_serializing_if = "is_false")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_search: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_vision: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub providers: Vec<Provider>,
    /// Gateway API keys clients must present (empty = no auth, local only).
    pub api_keys: Vec<String>,
    /// Admin keys for /api/* management (empty = local dashboard open).
    /// Separate from gateway keys: a gateway key never grants admin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub admin_keys: Vec<String>,
    pub default_model: String,
    pub settings: Settings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub combos: Vec<Combo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pricing: Vec<Price>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub oauth_providers: Vec<OAuthProvider>,
    #[serde(default)]
    pub sidecar: Sidecar,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub advisor: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub advanced: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lab: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub quota_limits: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub telemetry: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub capture_sessions: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plugins_dir: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_plugins: Vec<String>,
    // Batch-2 sections (all opt-in / default-empty, preserved verbatim).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub account_pools: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fallback_policy: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub decision_routing: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub proxy: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub upload_reduction: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub max_output_recovery: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub remote: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub messaging: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub delegation: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub feature_flags: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub update: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bridge_policy: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub memory: BTreeMap<String, Value>,
}

/// User home from the environment. Windows GUI processes normally have
/// no `HOME` (that is a Unix/Git-Bash variable); the native variable is
/// `USERPROFILE`. Consulting only `HOME` made the desktop build fall
/// back to a *relative* `./.urmate-gateway` under whatever directory the
/// app happened to be launched from — config landed in the install
/// folder and child processes spawned with a different working
/// directory (the tunl sidecar) resolved the same relative path
/// somewhere else entirely and died with ENOENT (exit code 1).
fn user_home_from_env(home: Option<String>, userprofile: Option<String>, windows: bool) -> Option<PathBuf> {
    let pick = |v: Option<String>| v.filter(|s| !s.trim().is_empty()).map(PathBuf::from);
    if windows {
        pick(userprofile).or_else(|| pick(home))
    } else {
        pick(home).or_else(|| pick(userprofile))
    }
}

/// Make a path absolute (joining the current directory when needed) and
/// drop `.` components, so paths handed to child processes mean the
/// same thing regardless of the child's working directory.
pub fn absolutize(path: PathBuf) -> PathBuf {
    let joined = if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(path)
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        if component != std::path::Component::CurDir {
            out.push(component.as_os_str());
        }
    }
    out
}

pub fn gateway_home() -> PathBuf {
    match std::env::var("ULG_CONFIG").map(|v| std::path::PathBuf::from(v.clone()).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or(v)).or_else(|_| std::env::var("URMATE_GATEWAY_HOME")) {
        Ok(v) if !v.trim().is_empty() => absolutize(PathBuf::from(v)),
        _ => {
            let home = user_home_from_env(
                std::env::var("HOME").ok(),
                std::env::var("USERPROFILE").ok(),
                cfg!(windows),
            )
            .unwrap_or_else(|| PathBuf::from("."));
            absolutize(home.join(".urmate-gateway"))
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
    let kind_raw = str_field(o, &["kind"]).unwrap_or("").trim().to_lowercase();
    let adapter_raw = str_field(o, &["adapter", "dialect"]).unwrap_or("");
    let kind = if kind_raw == "acp" || adapter_raw.eq_ignore_ascii_case("acp") {
        "acp".to_string()
    } else {
        "http".to_string()
    };
    let command = str_field(o, &["command"]).unwrap_or("").trim().to_string();
    if kind == "acp" {
        if command.is_empty() {
            return Err(format!("provider \"{name}\" kind=acp needs a command"));
        }
    } else {
        if base_url.is_empty() {
            return Err(format!("provider \"{name}\" needs a baseUrl"));
        }
        if !(base_url.starts_with("http://") || base_url.starts_with("https://"))
            || base_url.contains(char::is_whitespace)
        {
            return Err(format!("provider \"{name}\" has an invalid baseUrl: {base_url}"));
        }
    }
    let str_list = |keys: &[&str]| -> Vec<String> {
        keys.iter().find_map(|k| o.get(*k)).and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|x| x.to_string())).collect())
            .unwrap_or_default()
    };
    let map_field = |keys: &[&str]| -> BTreeMap<String, Value> {
        keys.iter().find_map(|k| o.get(*k)).and_then(|v| v.as_object())
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    };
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
        api_keys: o.get("apiKeys").or_else(|| o.get("api_keys"))
            .and_then(|v| v.as_array())
            .map(|items| items.iter().filter_map(|k| k.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty() && !crate::util::is_masked_key(s)).collect())
            .unwrap_or_default(),
        allow_local: o.get("allowLocal").and_then(|v| v.as_bool()).unwrap_or(false),
        timeout_ms: o.get("timeoutMs").and_then(|v| v.as_u64()).filter(|v| *v > 0),
        kind,
        command,
        args: str_list(&["args"]),
        cwd: str_field(o, &["cwd"]).unwrap_or("").to_string(),
        auth_style: str_field(o, &["authStyle", "auth_style"]).unwrap_or("").trim().to_lowercase(),
        auth_header: str_field(o, &["authHeader", "auth_header"]).unwrap_or("").trim().to_string(),
        api_version: str_field(o, &["apiVersion", "api_version"]).unwrap_or("").trim().to_string(),
        region: str_field(o, &["region"]).unwrap_or("").trim().to_string(),
        project_id: str_field(o, &["projectId", "project_id", "project"]).unwrap_or("").trim().to_string(),
        capabilities: map_field(&["capabilities"]),
        context_window: o.get("contextWindow").and_then(|v| v.as_u64()).filter(|v| *v > 0),
        max_output_tokens: o.get("maxOutputTokens").and_then(|v| v.as_u64()).filter(|v| *v > 0),
        effort_ladder: str_list(&["effortLadder", "effort_ladder"]),
        quirks: map_field(&["quirks"]),
        sibling_group: str_field(o, &["siblingGroup"]).unwrap_or("").to_string(),
        account_pool: str_field(o, &["accountPool", "pool"]).unwrap_or("").to_string(),
        paused: o.get("paused").and_then(|v| v.as_bool()).unwrap_or(false),
        paused_until_unix: o.get("pausedUntilUnix").and_then(|v| v.as_i64()).unwrap_or(0),
        pause_reason: str_field(o, &["pauseReason"]).unwrap_or("").to_string(),
        free_model: o.get("freeModel").or_else(|| o.get("free")).and_then(|v| v.as_bool()).unwrap_or(false),
        weight: o.get("weight").and_then(|v| v.as_u64()).map(|v| (v as u32).max(1)).unwrap_or(1),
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
    let parse_vec = |key: &str| -> Vec<Value> {
        o.get(key).and_then(|v| v.as_array()).cloned().unwrap_or_default()
    };
    for item in parse_vec("combos") {
        if let Ok(mut c) = serde_json::from_value::<Combo>(item.clone()) {
            if c.id.is_empty() { c.id = slugify(&c.name); }
            c.targets.retain(|t| !t.model.trim().is_empty());
            for t in &mut c.targets { if t.weight == 0 { t.weight = 1; } }
            if !c.id.is_empty() && !c.targets.is_empty() { cfg.combos.push(c); }
        }
    }
    for item in parse_vec("pricing") {
        if let Ok(p) = serde_json::from_value::<Price>(item) {
            if !p.model.is_empty() { cfg.pricing.push(p); }
        }
    }
    for item in parse_vec("profiles") {
        if let Ok(mut p) = serde_json::from_value::<Profile>(item) {
            if p.id.is_empty() { p.id = slugify(&p.name); }
            if !p.id.is_empty() { cfg.profiles.push(p); }
        }
    }
    for item in parse_vec("oauthProviders") {
        if let Ok(mut p) = serde_json::from_value::<OAuthProvider>(item) {
            if p.id.is_empty() { p.id = slugify(&p.name); }
            if !p.id.is_empty() { cfg.oauth_providers.push(p); }
        }
    }
    if let Some(Value::Array(keys)) = o.get("adminKeys") {
        cfg.admin_keys = keys.iter().filter_map(|k| k.as_str().map(|s| s.to_string()))
            .filter(|s| !s.is_empty()).collect();
    }
    if let Some(Value::Object(m)) = o.get("aliases") {
        cfg.aliases = m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect();
    }
    if let Some(v) = o.get("sidecar") {
        if let Ok(sc) = serde_json::from_value::<Sidecar>(v.clone()) { cfg.sidecar = sc; }
    }
    cfg.account_pools = parse_vec("accountPools");
    cfg.accounts = parse_vec("accounts");
    for (key, slot) in [("advisor", &mut cfg.advisor), ("advanced", &mut cfg.advanced),
                        ("lab", &mut cfg.lab), ("quotaLimits", &mut cfg.quota_limits),
                        ("telemetry", &mut cfg.telemetry),
                        ("fallbackPolicy", &mut cfg.fallback_policy),
                        ("decisionRouting", &mut cfg.decision_routing),
                        ("proxy", &mut cfg.proxy),
                        ("uploadReduction", &mut cfg.upload_reduction),
                        ("maxOutputRecovery", &mut cfg.max_output_recovery),
                        ("remote", &mut cfg.remote), ("messaging", &mut cfg.messaging),
                        ("delegation", &mut cfg.delegation),
                        ("featureFlags", &mut cfg.feature_flags),
                        ("update", &mut cfg.update),
                        ("bridgePolicy", &mut cfg.bridge_policy),
                        ("memory", &mut cfg.memory)] {
        if let Some(Value::Object(m)) = o.get(key) {
            *slot = m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        }
    }
    cfg.capture_sessions = o.get("captureSessions").and_then(|v| v.as_bool()).unwrap_or(false);
    cfg.plugins_dir = o.get("pluginsDir").and_then(|v| v.as_str()).unwrap_or("").to_string();
    cfg.disabled_plugins = parse_vec("disabledPlugins").iter()
        .filter_map(|v| v.as_str().map(|s| s.to_string())).collect();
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
    if cfg.settings.request_timeout_ms == 0 { cfg.settings.request_timeout_ms = default_request_timeout_ms(); }
    if cfg.settings.stream_timeout_ms == 0 { cfg.settings.stream_timeout_ms = default_stream_timeout_ms(); }
    if cfg.settings.connect_timeout_ms == 0 { cfg.settings.connect_timeout_ms = default_connect_timeout_ms(); }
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

    #[test]
    fn windows_home_uses_userprofile_and_paths_are_absolute() {
        // Windows GUI: HOME unset, USERPROFILE set (the desktop bug).
        assert_eq!(
            user_home_from_env(None, Some(r"C:\Users\gaurav".into()), true),
            Some(PathBuf::from(r"C:\Users\gaurav"))
        );
        // A Git-Bash HOME must not shadow the native profile on Windows.
        assert_eq!(
            user_home_from_env(
                Some("/c/Users/gaurav".into()),
                Some(r"C:\Users\gaurav".into()),
                true
            ),
            Some(PathBuf::from(r"C:\Users\gaurav"))
        );
        assert_eq!(
            user_home_from_env(Some("/home/gaurav".into()), None, false),
            Some(PathBuf::from("/home/gaurav"))
        );
        assert_eq!(user_home_from_env(Some("  ".into()), None, false), None);
        let abs = absolutize(PathBuf::from("./.urmate-gateway/tunl"));
        assert!(abs.is_absolute(), "relative home must absolutize: {abs:?}");
        assert!(!abs.to_string_lossy().contains("/./"));
    }
}
