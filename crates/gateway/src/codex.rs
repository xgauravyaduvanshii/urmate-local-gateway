//! Codex integration: connect the Muse to this gateway by writing
//! `~/.codex/config.toml` (root `model` / `model_provider` /
//! `model_catalog_json` keys plus a `[model_providers.urmate]` table), a
//! `urmate` profile (`~/.codex/urmate.config.toml`, used with
//! `codex --profile urmate`) and a model catalog
//! (`~/.codex/urmate-catalog.json`) generated from the gateway's enabled
//! provider models + combos, so every enabled model shows up in Codex's
//! model picker as `provider/model`.
//!
//! Safety rules: existing files are backed up under
//! `<gateway-home>/codex-backups/` before any write, writes are atomic
//! (temp file + rename in the same directory), symlinked config files are
//! refused, only lines/tables this integration owns are removed on
//! disconnect (the user's previous root model/provider/catalog values are
//! restored from the journal in `<gateway-home>/codex-integration.json`),
//! and unrelated config content is preserved verbatim.
//!
//! The launcher shim is a small `codex` wrapper installed into
//! `~/.local/bin` (never overwriting a non-ours file): it makes sure the
//! gateway answers on `/healthz` (starting it via the `ulg` binary when it
//! does not), exports a placeholder `ULG_API_KEY` when gateway auth is off,
//! then `exec`s the real Codex binary found on `PATH` at install time.
//! Internal Codex subcommands (login, help, update, …) pass straight
//! through without starting the gateway.
//!
//! Hooks: this integration generates no Codex hooks. A user's own
//! `[[hooks.UserPromptSubmit]]` / `[[hooks.Stop]]` tables in config.toml
//! (and `hooks.json`, which is never touched) are preserved verbatim
//! across connect/reload/disconnect and surfaced in status, so a
//! "hook failed (exit 1)" report points at the hook command itself.
//!
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::config::{expand_env_refs, Config};
use crate::server::{error_response, json_response, parse_body, AppState};
use crate::util::{now_iso, now_unix, random_hex};

pub const PROVIDER_ID: &str = "urmate";
pub const PROFILE_NAME: &str = "urmate";
pub const CATALOG_FILE: &str = "urmate-catalog.json";
pub const ENV_KEY: &str = "ULG_API_KEY";
const MARKER: &str = "# Urmate Local Gateway — managed Codex integration (dashboard: Clients → Codex; disconnect restores your previous settings)";
const SHIM_MARKER: &str = "urmate-local-gateway codex launcher shim";
const OLD_BLOCK_BEGIN: &str = "# >>> urmate-local-gateway >>>";
const OLD_BLOCK_END: &str = "# <<< urmate-local-gateway <<<";
const OWNED_ROOT_KEYS: [&str; 3] = ["model", "model_provider", "model_catalog_json"];
const KNOWN_EFFORTS: [&str; 7] = ["minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

#[derive(Debug)]
pub struct CodexError {
    pub status: u16,
    pub message: String,
}
impl CodexError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        CodexError { status, message: message.into() }
    }
    fn bad(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }
}
impl From<String> for CodexError {
    fn from(message: String) -> Self {
        CodexError::bad(message)
    }
}
type CResult<T> = Result<T, CodexError>;

#[derive(Debug, Clone)]
pub struct CodexOptions {
    pub user_home: PathBuf,
    pub codex_home: Option<PathBuf>,
    pub shim_dir: Option<PathBuf>,
    pub path_dirs: Option<Vec<PathBuf>>,
    pub real_codex: Option<PathBuf>,
    pub model: Option<String>,
    pub dry_run: bool,
    pub restore_backup: bool,
    pub remove_shim: bool,
}

pub fn default_user_home() -> PathBuf {
    std::env::var("HOME")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var("USERPROFILE").ok().filter(|v| !v.trim().is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

impl Default for CodexOptions {
    fn default() -> Self {
        CodexOptions {
            user_home: default_user_home(),
            codex_home: None,
            shim_dir: None,
            path_dirs: None,
            real_codex: None,
            model: None,
            dry_run: false,
            restore_backup: false,
            remove_shim: false,
        }
    }
}

impl CodexOptions {
    pub fn from_body(body: &Value) -> Self {
        let mut opts = CodexOptions::default();
        let path_of = |keys: &[&str]| -> Option<PathBuf> {
            keys.iter()
                .find_map(|k| body.get(k).and_then(|v| v.as_str()))
                .filter(|s| !s.trim().is_empty())
                .map(|s| PathBuf::from(expand_env_refs(s.trim())))
        };
        if let Some(home) = path_of(&["home", "userHome"]) {
            opts.user_home = home;
        }
        opts.codex_home = path_of(&["codexHome", "codex_home"]);
        opts.shim_dir = path_of(&["shimDir", "shim_dir"]);
        opts.real_codex = path_of(&["realCodexPath", "realCodex"]);
        if let Some(dirs) = body.get("pathDirs").and_then(|v| v.as_array()) {
            opts.path_dirs = Some(
                dirs.iter()
                    .filter_map(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| PathBuf::from(expand_env_refs(s.trim())))
                    .collect(),
            );
        }
        opts.model = body
            .get("model")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        opts.dry_run = body.get("dryRun").and_then(|v| v.as_bool()).unwrap_or(false);
        opts.restore_backup = body
            .get("restoreBackup")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        opts.remove_shim = body
            .get("removeShim")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        opts
    }

    fn codex_home(&self) -> PathBuf {
        if let Some(home) = &self.codex_home {
            return home.clone();
        }
        if let Ok(raw) = std::env::var("CODEX_HOME") {
            let raw = raw.trim();
            if !raw.is_empty() {
                return PathBuf::from(expand_env_refs(raw));
            }
        }
        self.user_home.join(".codex")
    }

    fn shim_dir(&self) -> PathBuf {
        self.shim_dir
            .clone()
            .unwrap_or_else(|| self.user_home.join(".local").join("bin"))
    }

    fn path_dirs(&self) -> Vec<PathBuf> {
        if let Some(dirs) = &self.path_dirs {
            return dirs.clone();
        }
        std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
struct Paths {
    codex_home: PathBuf,
    config: PathBuf,
    profile: PathBuf,
    catalog: PathBuf,
    journal: PathBuf,
    backups: PathBuf,
}

fn paths(gateway_home: &Path, opts: &CodexOptions) -> Paths {
    let codex_home = opts.codex_home();
    Paths {
        config: codex_home.join("config.toml"),
        profile: codex_home.join(format!("{PROFILE_NAME}.config.toml")),
        catalog: codex_home.join(CATALOG_FILE),
        journal: gateway_home.join("codex-integration.json"),
        backups: gateway_home.join("codex-backups"),
        codex_home,
    }
}

/// Loopback origin Codex should talk to (never a tunnel/public host: the
/// config file lives on this machine).
pub fn gateway_origin(cfg: &Config) -> String {
    let host = cfg.settings.host.trim();
    let host = if host.is_empty() || host == "0.0.0.0" || host == "::" || host == "localhost" {
        "127.0.0.1"
    } else {
        host
    };
    format!("http://{host}:{}", cfg.settings.port)
}

// ------------------------------------------------------------- catalog

#[derive(Debug, Clone)]
pub struct CatalogModel {
    pub slug: String,
    pub provider_id: String,
    pub provider_name: String,
    pub adapter: String,
    pub model: String,
    pub context_window: u64,
    pub vision: bool,
    pub tools: bool,
    pub web_search: bool,
    pub efforts: Vec<String>,
}

fn cap_bool(provider: &crate::config::Provider, key: &str) -> Option<bool> {
    provider.capabilities.get(key).and_then(|v| v.as_bool())
}

/// Enabled provider models + enabled combos, in picker order (the gateway
/// default model first when it is enabled).
pub fn enabled_models(cfg: &Config) -> Vec<CatalogModel> {
    let mut out: Vec<CatalogModel> = Vec::new();
    for p in cfg.providers.iter().filter(|p| p.enabled && !p.paused) {
        for m in &p.models {
            let slug = format!("{}/{m}", p.id);
            if out.iter().any(|e| e.slug == slug) {
                continue;
            }
            let mut efforts: Vec<String> = p
                .effort_ladder
                .iter()
                .map(|e| e.trim().to_lowercase())
                .filter(|e| KNOWN_EFFORTS.contains(&e.as_str()))
                .collect();
            efforts.dedup();
            if efforts.is_empty() {
                efforts = ["low", "medium", "high", "xhigh"].iter().map(|s| s.to_string()).collect();
            }
            out.push(CatalogModel {
                slug,
                provider_id: p.id.clone(),
                provider_name: if p.name.is_empty() { p.id.clone() } else { p.name.clone() },
                adapter: p.adapter.clone(),
                model: m.clone(),
                context_window: p.context_window.filter(|v| *v > 0).unwrap_or(128_000),
                vision: cap_bool(p, "vision").unwrap_or(false),
                tools: cap_bool(p, "tools").unwrap_or(true),
                web_search: cap_bool(p, "webSearch").unwrap_or(false),
                efforts,
            });
        }
    }
    for c in cfg.combos.iter().filter(|c| c.enabled) {
        let slug = format!("combo/{}", c.id);
        if out.iter().any(|e| e.slug == slug) {
            continue;
        }
        out.push(CatalogModel {
            slug,
            provider_id: "combo".into(),
            provider_name: if c.name.is_empty() { c.id.clone() } else { c.name.clone() },
            adapter: "combo".into(),
            model: c.id.clone(),
            context_window: 128_000,
            vision: false,
            tools: true,
            web_search: false,
            efforts: ["low", "medium", "high", "xhigh"].iter().map(|s| s.to_string()).collect(),
        });
    }
    if let Some(pos) = out.iter().position(|e| e.slug == cfg.default_model.trim()) {
        let first = out.remove(pos);
        out.insert(0, first);
    }
    out
}

fn pick_default_model(
    cfg: &Config,
    models: &[CatalogModel],
    requested: Option<&str>,
) -> CResult<String> {
    if models.is_empty() {
        return Err(CodexError::bad(
            "No enabled models to feed Codex. Enable a provider with at least one model in the dashboard (Providers / Models), then connect again.",
        ));
    }
    if let Some(want) = requested {
        if models.iter().any(|m| m.slug == want) {
            return Ok(want.to_string());
        }
        return Err(CodexError::bad(format!(
            "Model \"{want}\" is not an enabled gateway model. Enabled: {}",
            models.iter().map(|m| m.slug.as_str()).collect::<Vec<_>>().join(", ")
        )));
    }
    let configured = cfg.default_model.trim();
    if models.iter().any(|m| m.slug == configured) {
        return Ok(configured.to_string());
    }
    Ok(models[0].slug.clone())
}

/// One Codex model-catalog entry. Field set follows the strict catalog
/// shape current Codex builds parse (slug/display_name/description,
/// shell_type, visibility, reasoning levels, context window triple,
/// truncation policy, modalities, …); unknown capability claims are never
/// invented — vision/search come only from declared provider capabilities.
pub fn catalog_entry(model: &CatalogModel, priority: usize) -> Value {
    let context = model.context_window.max(8_192);
    let levels: Vec<Value> = model
        .efforts
        .iter()
        .map(|e| {
            json!({
                "effort": e,
                "description": match e.as_str() {
                    "minimal" => "Fastest, minimal reasoning",
                    "low" => "Fast, light reasoning",
                    "medium" => "Balanced reasoning",
                    "high" => "Deep reasoning",
                    "xhigh" => "Extra-deep reasoning",
                    "max" => "Maximum reasoning",
                    _ => "Ultra reasoning",
                },
            })
        })
        .collect();
    let default_effort = if model.efforts.iter().any(|e| e == "medium") {
        "medium"
    } else {
        model.efforts.first().map(|s| s.as_str()).unwrap_or("medium")
    };
    let mut entry = json!({
        "slug": model.slug,
        "display_name": model.slug,
        "description": format!("{} via Urmate Local Gateway ({} · {})",
                               model.model, model.provider_name, model.adapter),
        "shell_type": "unified_exec",
        "visibility": "list",
        "supported_in_api": true,
        "priority": priority,
        "base_instructions": "You are a helpful coding assistant.",
        "supports_reasoning_summaries": false,
        "default_reasoning_summary": "none",
        "support_verbosity": true,
        "default_verbosity": "low",
        "apply_patch_tool_type": "freeform",
        "truncation_policy": {"mode": "tokens", "limit": 10000},
        "supports_parallel_tool_calls": model.tools,
        "supports_image_detail_original": false,
        "experimental_supported_tools": [],
        "input_modalities": if model.vision { json!(["text", "image"]) } else { json!(["text"]) },
        "context_window": context,
        "max_context_window": context,
        "effective_context_window_percent": 95,
        "auto_compact_token_limit": (context as f64 * 0.9) as u64,
        "comp_hash": Value::Null,
        "node_repl_disabled": false,
        "node_repl_auto_review_required": false,
        "include_plugin_usage_instructions": false,
        "include_apps_usage_instructions": true,
        "supports_search_tool": model.web_search,
        "supported_reasoning_levels": levels,
        "default_reasoning_level": default_effort,
    });
    if model.web_search {
        entry["web_search_tool_type"] = json!("text_and_image");
    }
    entry
}

pub fn catalog_json(models: &[CatalogModel]) -> Value {
    json!({
        "models": models.iter().enumerate()
            .map(|(i, m)| catalog_entry(m, i)).collect::<Vec<_>>(),
    })
}

// ------------------------------------------------------------- TOML bits

pub fn toml_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Parse a TOML string value at the start of `rest` (basic or literal).
fn parse_toml_string(rest: &str) -> Option<String> {
    let rest = rest.trim_start();
    if let Some(body) = rest.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = body.chars();
        loop {
            match chars.next()? {
                '"' => return Some(out),
                '\\' => match chars.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'u' => {
                        let hex: String = chars.by_ref().take(4).collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    'U' => {
                        let hex: String = chars.by_ref().take(8).collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                },
                c => out.push(c),
            }
        }
    }
    if let Some(body) = rest.strip_prefix('\'') {
        let end = body.find('\'')?;
        return Some(body[..end].to_string());
    }
    None
}

/// `key.path = value` at line start -> (key path segments, value text).
fn assignment(line: &str) -> Option<(Vec<String>, &str)> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') || trimmed.starts_with('[') {
        return None;
    }
    let eq = trimmed.find('=')?;
    let key_part = trimmed[..eq].trim();
    if key_part.is_empty() {
        return None;
    }
    let mut segments = Vec::new();
    for seg in key_part.split('.') {
        let seg = seg.trim();
        let seg = if (seg.starts_with('"') && seg.ends_with('"') && seg.len() >= 2)
            || (seg.starts_with('\'') && seg.ends_with('\'') && seg.len() >= 2)
        {
            parse_toml_string(seg)?
        } else if !seg.is_empty()
            && seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            seg.to_string()
        } else {
            return None;
        };
        segments.push(seg);
    }
    Some((segments, trimmed[eq + 1..].trim_start()))
}

/// Table header `[a.b.c]` (not array-of-tables) -> segments.
fn table_header(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') || trimmed.starts_with("[[") {
        return None;
    }
    let end = trimmed.find(']')?;
    let rest = trimmed[end + 1..].trim();
    if !rest.is_empty() && !rest.starts_with('#') {
        return None;
    }
    let inner = &trimmed[1..end];
    let mut segments = Vec::new();
    for seg in inner.split('.') {
        let seg = seg.trim();
        let seg = if (seg.starts_with('"') && seg.ends_with('"') && seg.len() >= 2)
            || (seg.starts_with('\'') && seg.ends_with('\'') && seg.len() >= 2)
        {
            parse_toml_string(seg)?
        } else if !seg.is_empty()
            && seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            seg.to_string()
        } else {
            return None;
        };
        segments.push(seg);
    }
    Some(segments)
}

fn is_owned_section(segments: &[String]) -> bool {
    (segments.len() >= 2
        && segments[0] == "model_providers"
        && segments[1] == PROVIDER_ID)
        || (segments.len() >= 2 && segments[0] == "profiles" && segments[1] == PROFILE_NAME)
}

/// Root-level (pre-first-table) assignments with string values, structural
/// lines only (multiline strings are skipped, never misread as keys).
fn root_string_assignments(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut multiline: Option<&str> = None;
    for line in content.lines() {
        if let Some(delim) = multiline {
            if line.contains(delim) {
                multiline = None;
            }
            continue;
        }
        if table_header(line).is_some() || line.trim_start().starts_with("[[") {
            break;
        }
        if let Some((segments, value)) = assignment(line) {
            if segments.len() == 1 {
                if let Some(parsed) = parse_toml_string(value) {
                    out.push((segments[0].clone(), parsed));
                }
            }
        }
        for delim in ["\"\"\"", "'''"] {
            if line.matches(delim).count() % 2 == 1 {
                multiline = Some(delim);
            }
        }
    }
    out
}

fn root_value<'a>(assignments: &'a [(String, String)], key: &str) -> Option<&'a str> {
    assignments
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// The user's own root routing values, for journaling before we overwrite
/// them. Values that already point at this gateway are not "previous".
#[derive(Debug, Clone, Default)]
struct PreviousRoot {
    model: Option<String>,
    model_provider: Option<String>,
    model_catalog_json: Option<String>,
}

impl PreviousRoot {
    fn from_config(content: &str) -> Self {
        let assignments = root_string_assignments(content);
        let provider = root_value(&assignments, "model_provider").map(|s| s.to_string());
        if provider.as_deref() == Some(PROVIDER_ID) {
            return PreviousRoot::default();
        }
        PreviousRoot {
            model: root_value(&assignments, "model").map(|s| s.to_string()),
            model_provider: provider,
            model_catalog_json: root_value(&assignments, "model_catalog_json")
                .filter(|v| !v.ends_with(CATALOG_FILE))
                .map(|s| s.to_string()),
        }
    }
    fn to_json(&self) -> Value {
        json!({
            "model": self.model,
            "modelProvider": self.model_provider,
            "modelCatalogJson": self.model_catalog_json,
        })
    }
    fn from_json(value: &Value) -> Self {
        let get = |k: &str| {
            value
                .get(k)
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty())
        };
        PreviousRoot {
            model: get("model"),
            model_provider: get("modelProvider"),
            model_catalog_json: get("modelCatalogJson"),
        }
    }
    fn root_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(model) = &self.model {
            lines.push(format!("model = {}", toml_string(model)));
        }
        if let Some(provider) = &self.model_provider {
            lines.push(format!("model_provider = {}", toml_string(provider)));
        }
        if let Some(catalog) = &self.model_catalog_json {
            lines.push(format!("model_catalog_json = {}", toml_string(catalog)));
        }
        lines
    }
}

/// Remove everything this integration owns from a config document: the old
/// marked bridge block, our root keys, the `[model_providers.urmate]`
/// table (and child tables), a legacy `[profiles.urmate]` table and dotted
/// `model_providers.urmate = {…}` assignments. Everything else is kept
/// byte-for-byte, including multiline strings that merely look like keys.
pub fn strip_owned(content: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut section_owned = false;
    let mut in_root = true;
    let mut multiline: Option<&str> = None;
    let mut in_old_block = false;
    let mut skip_brace_depth: i64 = 0;
    for line in content.lines() {
        let trimmed = line.trim();
        if in_old_block {
            if trimmed == OLD_BLOCK_END {
                in_old_block = false;
            }
            continue;
        }
        if trimmed == OLD_BLOCK_BEGIN {
            in_old_block = true;
            continue;
        }
        if skip_brace_depth > 0 {
            skip_brace_depth += line.matches('{').count() as i64
                - line.matches('}').count() as i64;
            continue;
        }
        if let Some(delim) = multiline {
            if !section_owned {
                kept.push(line);
            }
            if line.contains(delim) {
                multiline = None;
            }
            continue;
        }
        if let Some(segments) = table_header(line) {
            in_root = false;
            section_owned = is_owned_section(&segments);
            if section_owned {
                if kept.last().map(|l| l.trim()) == Some(MARKER) {
                    kept.pop();
                }
                continue;
            }
            kept.push(line);
            continue;
        }
        if trimmed.starts_with("[[") {
            in_root = false;
            section_owned = false;
            kept.push(line);
            continue;
        }
        if section_owned {
            continue;
        }
        if in_root {
            if let Some((segments, value)) = assignment(line) {
                let owned_root =
                    segments.len() == 1 && OWNED_ROOT_KEYS.contains(&segments[0].as_str());
                let owned_dotted = segments.len() >= 2
                    && segments[0] == "model_providers"
                    && segments[1] == PROVIDER_ID;
                if owned_root || owned_dotted {
                    if kept.last().map(|l| l.trim()) == Some(MARKER) {
                        kept.pop();
                    }
                    let depth = value.matches('{').count() as i64
                        - value.matches('}').count() as i64;
                    if depth > 0 {
                        skip_brace_depth = depth;
                    }
                    continue;
                }
            }
        }
        kept.push(line);
        for delim in ["\"\"\"", "'''"] {
            if line.matches(delim).count() % 2 == 1 {
                multiline = Some(delim);
            }
        }
    }
    let mut out = kept.join("\n");
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn provider_table(origin: &str, auth_enabled: bool) -> String {
    let mut lines = vec![
        MARKER.to_string(),
        format!("[model_providers.{PROVIDER_ID}]"),
        "name = \"Urmate Local Gateway\"".to_string(),
        format!("base_url = {}", toml_string(&format!("{origin}/v1"))),
        "wire_api = \"responses\"".to_string(),
        // The gateway is the auth boundary; Codex must not demand a
        // ChatGPT login to use a local provider.
        "requires_openai_auth = false".to_string(),
        "supports_websockets = true".to_string(),
    ];
    if auth_enabled {
        // Only when gateway keys exist: Codex sends
        // `Authorization: Bearer $ULG_API_KEY` and errors clearly when the
        // variable is unset instead of silently sending no key.
        lines.push(format!("env_key = {}", toml_string(ENV_KEY)));
    }
    lines.join("\n") + "\n"
}

fn root_block(model: &str, catalog: &Path) -> String {
    format!(
        "{MARKER}\nmodel = {}\nmodel_provider = {}\nmodel_catalog_json = {}\n",
        toml_string(model),
        toml_string(PROVIDER_ID),
        toml_string(&catalog.display().to_string()),
    )
}

/// Full connected config: our root keys first (root keys must precede any
/// table), then the user's preserved document, then the provider table.
pub fn build_config(
    existing: &str,
    model: &str,
    catalog: &Path,
    origin: &str,
    auth_enabled: bool,
) -> String {
    let body = strip_owned(existing);
    let body = body.trim_start_matches('\n');
    let mut out = root_block(model, catalog);
    if !body.trim().is_empty() {
        out.push('\n');
        out.push_str(body);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push('\n');
    out.push_str(&provider_table(origin, auth_enabled));
    out
}

/// Disconnected config: owned lines removed, previous root values back.
fn build_restored(existing: &str, previous: &PreviousRoot) -> String {
    let body = strip_owned(existing);
    let body = body.trim_start_matches('\n');
    let previous_lines = previous.root_lines();
    let mut out = String::new();
    if !previous_lines.is_empty() {
        out.push_str(&previous_lines.join("\n"));
        out.push('\n');
        if !body.trim().is_empty() {
            out.push('\n');
        }
    }
    out.push_str(body);
    out
}

/// Profile file content. Everything unmanaged from a previous `urmate`
/// profile is carried over — root keys AND tables (a `[hooks]` /
/// `[[hooks.Stop]]` table the user put in the profile must survive a
/// reconnect, not silently vanish; the original is backed up anyway).
fn build_profile(
    existing: Option<&str>,
    model: &str,
    catalog: &Path,
    origin: &str,
    auth_enabled: bool,
) -> String {
    let mut out = format!(
        "# Urmate Local Gateway profile — use with: codex --profile {PROFILE_NAME}\n{}",
        root_block(model, catalog)
    );
    if let Some(old) = existing {
        let carried = strip_owned(old);
        let carried: Vec<&str> = carried
            .lines()
            .filter(|line| {
                let trimmed = line.trim();
                trimmed != MARKER
                    && !trimmed.starts_with("# Urmate Local Gateway profile")
                    && trimmed != "# Kept from your previous urmate profile:"
            })
            .collect();
        let carried = carried.join("\n");
        let carried = carried.trim_matches('\n');
        if !carried.trim().is_empty() {
            out.push_str("# Kept from your previous urmate profile:\n");
            out.push_str(carried);
            out.push('\n');
        }
    }
    out.push('\n');
    out.push_str(&provider_table(origin, auth_enabled));
    out
}

/// Existing user Codex hooks, for status/diagnosis only. This integration
/// never generates, edits or removes hooks: `[[hooks.<Event>]]` /
/// `[hooks.<Event>]` tables and a root `hooks = {…}` in config.toml are
/// preserved verbatim by connect/reload/disconnect, and `hooks.json`
/// next to the config is never touched. When Codex reports e.g.
/// "UserPromptSubmit hook failed" (exit 1), the failing command is the
/// user's own hook — surfacing what exists is how that gets found.
pub fn detect_hooks(config: &str, codex_home: &Path) -> Value {
    let mut events: Vec<String> = Vec::new();
    let mut config_hooks = false;
    let mut in_root = true;
    let mut multiline: Option<&str> = None;
    for line in config.lines() {
        if let Some(delim) = multiline {
            if line.contains(delim) {
                multiline = None;
            }
            continue;
        }
        let trimmed = line.trim_start();
        // Array-of-tables: [[hooks.UserPromptSubmit]] /
        // [[hooks.UserPromptSubmit.hooks]]
        if let Some(inner) = trimmed
            .strip_prefix("[[")
            .and_then(|rest| rest.split("]]").next())
        {
            in_root = false;
            let segments: Vec<&str> = inner.split('.').map(|s| s.trim()).collect();
            if segments.len() >= 2 && segments[0] == "hooks" {
                config_hooks = true;
                let event = segments[1].trim_matches(|c| c == '"' || c == '\'');
                if !event.is_empty() && !events.iter().any(|e| e == event) {
                    events.push(event.to_string());
                }
            }
            continue;
        }
        if let Some(segments) = table_header(line) {
            in_root = false;
            if segments.len() >= 2 && segments[0] == "hooks" {
                config_hooks = true;
                if !events.iter().any(|e| e == &segments[1]) {
                    events.push(segments[1].clone());
                }
            }
            continue;
        }
        if in_root {
            if let Some((segments, _)) = assignment(line) {
                if segments.len() == 1 && segments[0] == "hooks" {
                    config_hooks = true;
                }
            }
        }
        for delim in ["\"\"\"", "'''"] {
            if line.matches(delim).count() % 2 == 1 {
                multiline = Some(delim);
            }
        }
    }
    let hooks_json_path = codex_home.join("hooks.json");
    let mut hooks_json = false;
    if let Ok(raw) = std::fs::read_to_string(&hooks_json_path) {
        hooks_json = true;
        if let Ok(value) = serde_json::from_str::<Value>(&raw) {
            if let Some(map) = value.get("hooks").and_then(|h| h.as_object()) {
                for event in map.keys() {
                    if !events.iter().any(|e| e == event) {
                        events.push(event.clone());
                    }
                }
            }
        }
    }
    json!({
        "present": config_hooks || hooks_json,
        "events": events,
        "configHooks": config_hooks,
        "hooksJson": hooks_json,
        "hooksJsonPath": hooks_json_path.display().to_string(),
        "managedByGateway": false,
    })
}

// ------------------------------------------------------------- file IO

fn refuse_symlink(path: &Path) -> CResult<()> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(CodexError::bad(format!(
                "{} is a symbolic link; refusing to write through it. Replace it with a regular file or point CODEX_HOME at the real directory.",
                path.display()
            )));
        }
        if meta.is_dir() {
            return Err(CodexError::bad(format!(
                "{} is a directory; expected a file.",
                path.display()
            )));
        }
    }
    Ok(())
}

fn read_optional(path: &Path) -> CResult<Option<String>> {
    refuse_symlink(path)?;
    match std::fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(CodexError::bad(format!("Cannot read {}: {e}", path.display()))),
    }
}

/// Atomic write: temp file in the same directory, fsync, rename over the
/// target, preserving the existing file's permissions when there is one.
fn write_atomic(path: &Path, content: &str, default_mode: u32) -> CResult<()> {
    refuse_symlink(path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| CodexError::bad(format!("Cannot create {}: {e}", parent.display())))?;
    }
    let tmp = path.with_file_name(format!(
        ".{}.ulg-tmp-{}",
        path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
        random_hex(4)
    ));
    std::fs::write(&tmp, content)
        .map_err(|e| CodexError::bad(format!("Cannot write {}: {e}", tmp.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(default_mode);
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = default_mode;
    if let Ok(file) = std::fs::File::open(&tmp) {
        let _ = file.sync_all();
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        CodexError::bad(format!("Cannot replace {}: {e}", path.display()))
    })
}

fn remove_if_exists(path: &Path) -> CResult<bool> {
    refuse_symlink(path)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(CodexError::bad(format!("Cannot remove {}: {e}", path.display()))),
    }
}

/// Copy the current config/profile/catalog into a fresh timestamped
/// backup directory (only files that exist and are about to change).
/// Returns the backup directory, if anything was backed up. Keeps the
/// newest 10 backup directories.
fn backup_files(
    paths: &Paths,
    planned: &[(&Path, Option<&str>)],
) -> CResult<Option<PathBuf>> {
    let mut todo: Vec<(&Path, String)> = Vec::new();
    for (path, new_content) in planned {
        if let Some(current) = read_optional(path)? {
            if Some(current.as_str()) != *new_content {
                todo.push((path, current));
            }
        }
    }
    if todo.is_empty() {
        return Ok(None);
    }
    let dir = paths
        .backups
        .join(format!("{}-{}", now_unix(), random_hex(3)));
    std::fs::create_dir_all(&dir)
        .map_err(|e| CodexError::bad(format!("Cannot create backup {}: {e}", dir.display())))?;
    let mut manifest = json!({"createdAt": now_iso(), "files": {}});
    for (path, content) in &todo {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        std::fs::write(dir.join(&name), content)
            .map_err(|e| CodexError::bad(format!("Cannot back up {}: {e}", path.display())))?;
        manifest["files"][name] = json!(path.display().to_string());
    }
    let _ = std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).unwrap_or_default(),
    );
    // Prune old backups, newest 10 stay.
    if let Ok(entries) = std::fs::read_dir(&paths.backups) {
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        while dirs.len() > 10 {
            let oldest = dirs.remove(0);
            let _ = std::fs::remove_dir_all(oldest);
        }
    }
    Ok(Some(dir))
}

fn read_journal(paths: &Paths) -> Value {
    std::fs::read_to_string(&paths.journal)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .filter(|v: &Value| v.is_object())
        .unwrap_or_else(|| json!({}))
}

fn write_journal(paths: &Paths, journal: &Value) -> CResult<()> {
    if let Some(parent) = paths.journal.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            CodexError::bad(format!("Cannot create {}: {e}", parent.display()))
        })?;
    }
    write_atomic(
        &paths.journal,
        &(serde_json::to_string_pretty(journal).unwrap_or_default() + "\n"),
        0o600,
    )
}

// ------------------------------------------------------------- shim

fn shim_file_name() -> &'static str {
    if cfg!(windows) {
        "codex.cmd"
    } else {
        "codex"
    }
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn file_contains_marker(path: &Path) -> bool {
    std::fs::read(path)
        .map(|bytes| {
            String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]).contains(SHIM_MARKER)
        })
        .unwrap_or(false)
}

fn codex_candidate_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["codex.exe", "codex.cmd", "codex.ps1", "codex"]
    } else {
        &["codex"]
    }
}

/// First real Codex on the search path, skipping the shim directory and
/// any wrapper carrying our marker (so the shim never wraps itself).
pub fn find_real_codex(opts: &CodexOptions) -> Option<PathBuf> {
    if let Some(real) = &opts.real_codex {
        if real.is_file() && !file_contains_marker(real) {
            return Some(real.clone());
        }
        return None;
    }
    let shim_dir = opts.shim_dir();
    for dir in opts.path_dirs() {
        if dir == shim_dir {
            continue;
        }
        for name in codex_candidate_names() {
            let candidate = dir.join(name);
            if is_executable(&candidate) && !file_contains_marker(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Would a bare `codex` in a fresh shell resolve to our shim first?
fn shim_wins_path(opts: &CodexOptions) -> bool {
    let shim_dir = opts.shim_dir();
    for dir in opts.path_dirs() {
        for name in codex_candidate_names() {
            let candidate = dir.join(name);
            if is_executable(&candidate) {
                return dir == shim_dir && file_contains_marker(&candidate);
            }
        }
    }
    false
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// PowerShell single-quoted literal: an apostrophe in a Windows path
/// (e.g. `C:\Users\O'Brien\...`) must be doubled or the generated
/// `codex.ps1` is a parse error and every launch exits 1.
fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Literal text inside a generated `.cmd` file: `%` starts a variable
/// expansion in batch files, so a path containing it must be doubled.
fn cmd_literal(value: &str) -> String {
    value.replace('%', "%%")
}

fn gateway_exe() -> String {
    std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "ulg".into())
}

/// Unix launcher wrapper. Own implementation: health-check the gateway,
/// start it in the background when it is down, then exec the real Codex.
/// Internal subcommands never start the gateway.
pub fn unix_shim_script(real: &Path, origin: &str, port: u16, auth_enabled: bool) -> String {
    let key_line = if auth_enabled {
        "# Gateway auth is on: export ULG_API_KEY=<your gateway key> before running codex."
            .to_string()
    } else {
        format!(": \"${{{ENV_KEY}:=ulg-local}}\"\nexport {ENV_KEY}")
    };
    format!(
        r#"#!/bin/sh
# {SHIM_MARKER} v2 — installed by Urmate Local Gateway (dashboard: Clients -> Codex).
# urmate-real-codex: {real}
# Remove with: ulg codex shim uninstall   (bypass once with ULG_CODEX_SHIM_BYPASS=1)
REAL_CODEX={real_q}
if [ ! -x "$REAL_CODEX" ]; then
  echo "urmate: real Codex not found at $REAL_CODEX; reinstall Codex, then run: ulg codex shim install" >&2
  exit 127
fi
if [ -n "$ULG_CODEX_SHIM_ACTIVE" ] || [ -n "$ULG_CODEX_SHIM_BYPASS" ]; then
  exec "$REAL_CODEX" "$@"
fi
export ULG_CODEX_SHIM_ACTIVE=1
{key_line}
# First positional argument decides: internal commands pass straight through.
sub=""
skip=0
for arg in "$@"; do
  if [ "$skip" = 1 ]; then skip=0; continue; fi
  case "$arg" in
    --) break ;;
    -c|--config|-m|--model|-p|--profile|-s|--sandbox|-C|--cd|-a|--ask-for-approval|-i|--image|--enable|--disable|--add-dir|--remote|--remote-auth-token-env|--local-provider)
      skip=1 ;;
    --help|-h|--version|-V) sub="$arg"; break ;;
    -*) ;;
    *) sub="$arg"; break ;;
  esac
done
case "$sub" in
  login|logout|help|--help|-h|--version|-V|update|completion|doctor|features|mcp|plugin|sandbox|debug|app-server|exec-server|cloud|apply|archive|unarchive|delete|fork)
    exec "$REAL_CODEX" "$@" ;;
esac
# Make sure the gateway is up; start it detached when it is not.
# Fail open: no curl, no HOME, gateway down or slow — Codex still
# launches (its own hooks must never inherit a shim failure).
if command -v curl >/dev/null 2>&1 && ! curl -fsS -m 2 {origin_q}/healthz >/dev/null 2>&1; then
  log_dir="${{HOME:-/tmp}}/.urmate-gateway"
  mkdir -p "$log_dir" 2>/dev/null || log_dir=/tmp
  nohup {exe_q} start --port {port} >>"$log_dir/codex-shim.log" 2>&1 &
  i=0
  while [ "$i" -lt 25 ]; do
    curl -fsS -m 1 {origin_q}/healthz >/dev/null 2>&1 && break
    i=$((i + 1)); sleep 0.2
  done
  if ! curl -fsS -m 1 {origin_q}/healthz >/dev/null 2>&1; then
    echo "urmate: gateway did not come up at {origin}; launching Codex anyway (see ~/.urmate-gateway/codex-shim.log, or run: ulg codex disconnect)" >&2
  fi
fi
exec "$REAL_CODEX" "$@"
"#,
        real = real.display(),
        real_q = sh_quote(&real.display().to_string()),
        origin_q = sh_quote(origin),
        exe_q = sh_quote(&gateway_exe()),
    )
}

/// Windows CMD wrapper (same contract as the Unix shim).
///
/// Fail-open rules learned the hard way: no `goto` inside a parenthesised
/// `for` block (cmd.exe misparses it), no `timeout` (it errors with
/// "Input redirection is not supported" when stdin is redirected, as it
/// is for Codex hook processes, leaving ERRORLEVEL=1), `call` the real
/// Codex (npm installs `codex.cmd`; invoking it without `call` transfers
/// control and never returns, so a hook script that shells out to
/// `codex` loses its own exit path), and always launch Codex even when
/// the gateway never comes up.
pub fn windows_shim_script(real: &Path, origin: &str, port: u16, auth_enabled: bool) -> String {
    let key_line = if auth_enabled {
        format!("rem Gateway auth is on: set {ENV_KEY}=<your gateway key> before running codex.")
    } else {
        format!("if not defined {ENV_KEY} set \"{ENV_KEY}=ulg-local\"")
    };
    let lines = [
        "@echo off".to_string(),
        format!("rem {SHIM_MARKER} v2 - installed by Urmate Local Gateway (dashboard: Clients - Codex)."),
        format!("rem urmate-real-codex: {}", real.display()),
        "rem Remove with: ulg codex shim uninstall".to_string(),
        // A caller with delayed expansion on (cmd /V:ON) must not expand
        // `!...!` sequences inside paths below.
        "setlocal DisableDelayedExpansion".to_string(),
        format!("set \"REAL_CODEX={}\"", cmd_literal(&real.display().to_string())),
        "if exist \"%REAL_CODEX%\" goto have_codex".to_string(),
        "echo urmate: real Codex not found at \"%REAL_CODEX%\"; reinstall Codex, then run: ulg codex shim install 1>&2".to_string(),
        "exit /b 127".to_string(),
        ":have_codex".to_string(),
        "if defined ULG_CODEX_SHIM_ACTIVE goto run".to_string(),
        "if defined ULG_CODEX_SHIM_BYPASS goto run".to_string(),
        "set \"ULG_CODEX_SHIM_ACTIVE=1\"".to_string(),
        key_line,
        format!("curl -fsS -m 2 \"{origin}/healthz\" >nul 2>&1"),
        "if not errorlevel 1 goto run".to_string(),
        format!(
            "start \"\" /b \"{}\" start --port {port} >nul 2>&1",
            cmd_literal(&gateway_exe())
        ),
        "rem brief wait (~5s) for the gateway to answer; ping is the sleep".to_string(),
        "set /a ULG_TRIES=0".to_string(),
        ":ulg_wait".to_string(),
        "set /a ULG_TRIES+=1".to_string(),
        format!("curl -fsS -m 1 \"{origin}/healthz\" >nul 2>&1"),
        "if not errorlevel 1 goto run".to_string(),
        "if %ULG_TRIES% GEQ 10 goto ulg_giveup".to_string(),
        "ping -n 2 127.0.0.1 >nul 2>&1".to_string(),
        "goto ulg_wait".to_string(),
        ":ulg_giveup".to_string(),
        format!("echo urmate: gateway did not come up at {origin}; launching Codex anyway. 1>&2"),
        ":run".to_string(),
        "call \"%REAL_CODEX%\" %*".to_string(),
        "set \"ULG_EXIT=%ERRORLEVEL%\"".to_string(),
        // %ULG_EXIT% expands before endlocal runs (whole line is parsed
        // first), so Codex's real exit code survives the setlocal scope.
        "endlocal & exit /b %ULG_EXIT%".to_string(),
    ];
    lines.join("\r\n") + "\r\n"
}

/// PowerShell companion wrapper for shells that prefer `codex.ps1`.
///
/// Fail-open: a profile with `$ErrorActionPreference = 'Stop'`, a gateway
/// that is down, or a stale gateway exe path must never abort the launch
/// with exit 1 before real Codex runs — Codex surfaces that as hook /
/// session failures. Paths are single-quote-escaped (apostrophes in
/// `C:\Users\O'Brien\...`), and a `$null` `$LASTEXITCODE` (real Codex
/// was a `.ps1` that set none) exits 0, not an error.
pub fn powershell_shim_script(real: &Path, origin: &str, port: u16, auth_enabled: bool) -> String {
    let key_line = if auth_enabled {
        format!("# Gateway auth is on: $env:{ENV_KEY} = '<your gateway key>' before running codex.")
    } else {
        format!("if (-not $env:{ENV_KEY}) {{ $env:{ENV_KEY} = 'ulg-local' }}")
    };
    format!(
        "# {SHIM_MARKER} v2 - installed by Urmate Local Gateway.\n\
         # urmate-real-codex: {real}\n\
         $ErrorActionPreference = 'Continue'\n\
         $RealCodex = {real_q}\n\
         if (-not (Test-Path -LiteralPath $RealCodex)) {{\n\
         \x20 Write-Host \"urmate: real Codex not found at $RealCodex; reinstall Codex, then run: ulg codex shim install\"\n\
         \x20 exit 127\n\
         }}\n\
         if (-not $env:ULG_CODEX_SHIM_ACTIVE -and -not $env:ULG_CODEX_SHIM_BYPASS) {{\n\
         \x20 $env:ULG_CODEX_SHIM_ACTIVE = '1'\n\
         \x20 {key_line}\n\
         \x20 try {{ Invoke-WebRequest -UseBasicParsing -TimeoutSec 2 '{origin}/healthz' | Out-Null }}\n\
         \x20 catch {{\n\
         \x20   try {{ Start-Process -WindowStyle Hidden -FilePath {exe_q} -ArgumentList 'start','--port','{port}' }} catch {{}}\n\
         \x20   for ($i = 0; $i -lt 25; $i++) {{\n\
         \x20     Start-Sleep -Milliseconds 200\n\
         \x20     try {{ Invoke-WebRequest -UseBasicParsing -TimeoutSec 1 '{origin}/healthz' | Out-Null; break }} catch {{}}\n\
         \x20   }}\n\
         \x20 }}\n\
         }}\n\
         & $RealCodex @args\n\
         $UlgExit = $LASTEXITCODE\n\
         if ($null -eq $UlgExit) {{ $UlgExit = 0 }}\n\
         exit $UlgExit\n",
        real = real.display(),
        real_q = ps_quote(&real.display().to_string()),
        exe_q = ps_quote(&gateway_exe()),
    )
}

fn shim_status(cfg: &Config, gateway_home: &Path, opts: &CodexOptions, journal: &Value) -> Value {
    let shim_dir = opts.shim_dir();
    let shim_path = shim_dir.join(shim_file_name());
    let installed = shim_path.is_file() && file_contains_marker(&shim_path);
    let journal_real = journal
        .get("shim")
        .and_then(|s| s.get("realCodexPath"))
        .and_then(|v| v.as_str())
        .map(PathBuf::from);
    let script_real = if installed {
        std::fs::read_to_string(&shim_path).ok().and_then(|raw| {
            raw.lines()
                .find_map(|l| l.split("urmate-real-codex:").nth(1))
                .map(|p| PathBuf::from(p.trim()))
        })
    } else {
        None
    };
    let real = script_real
        .or(journal_real)
        .filter(|p| p.is_file())
        .or_else(|| find_real_codex(opts));
    let on_path = opts.path_dirs().iter().any(|d| *d == shim_dir);
    let wins = installed && shim_wins_path(opts);
    let _ = (cfg, gateway_home);
    json!({
        "installed": installed,
        "path": shim_path.display().to_string(),
        "dir": shim_dir.display().to_string(),
        "realCodexPath": real.as_ref().map(|p| p.display().to_string()),
        "realCodexFound": real.is_some(),
        "onPath": on_path,
        "winsPath": wins,
        "healthy": installed && wins && real.is_some(),
    })
}

pub fn install_shim(
    cfg: &Config,
    gateway_home: &Path,
    opts: &CodexOptions,
) -> CResult<Value> {
    let paths = paths(gateway_home, opts);
    let shim_dir = opts.shim_dir();
    let shim_path = shim_dir.join(shim_file_name());
    refuse_symlink(&shim_path)?;
    if shim_path.is_file() && !file_contains_marker(&shim_path) {
        return Err(CodexError::bad(format!(
            "{} already exists and is not an Urmate shim; refusing to overwrite it. Move it aside or choose another shim directory.",
            shim_path.display()
        )));
    }
    let real = find_real_codex(opts).ok_or_else(|| {
        CodexError::bad(
            "No real Codex binary found on PATH to wrap. Install Codex first (npm i -g @openai/codex), make sure `codex --version` works in a fresh shell, then install the shim again.",
        )
    })?;
    let origin = gateway_origin(cfg);
    let auth_enabled = !cfg.api_keys.is_empty();
    if opts.dry_run {
        return Ok(json!({
            "ok": true, "action": "shim-install", "dryRun": true,
            "shim": shim_status(cfg, gateway_home, opts, &read_journal(&paths)),
            "wouldWrite": shim_path.display().to_string(),
            "realCodexPath": real.display().to_string(),
        }));
    }
    std::fs::create_dir_all(&shim_dir).map_err(|e| {
        CodexError::bad(format!("Cannot create {}: {e}", shim_dir.display()))
    })?;
    if cfg!(windows) {
        write_atomic(
            &shim_path,
            &windows_shim_script(&real, &origin, cfg.settings.port, auth_enabled),
            0o755,
        )?;
        let ps1 = shim_dir.join("codex.ps1");
        if !ps1.is_file() || file_contains_marker(&ps1) {
            write_atomic(
                &ps1,
                &powershell_shim_script(&real, &origin, cfg.settings.port, auth_enabled),
                0o755,
            )?;
        }
    } else {
        write_atomic(
            &shim_path,
            &unix_shim_script(&real, &origin, cfg.settings.port, auth_enabled),
            0o755,
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(
                &shim_path,
                std::fs::Permissions::from_mode(0o755),
            );
        }
    }
    let mut journal = read_journal(&paths);
    journal["shim"] = json!({
        "installed": true,
        "path": shim_path.display().to_string(),
        "realCodexPath": real.display().to_string(),
        "installedAt": now_iso(),
        "origin": origin,
        "authEnabled": auth_enabled,
    });
    write_journal(&paths, &journal)?;
    let mut status = status(cfg, gateway_home, opts);
    status["action"] = json!("shim-installed");
    status["ok"] = json!(true);
    if !status["shim"]["winsPath"].as_bool().unwrap_or(false) {
        status["warning"] = json!(format!(
            "Shim installed at {} but a bare `codex` does not resolve to it yet. Add {} to the front of PATH (see commands.pathExport), then open a new shell.",
            shim_path.display(),
            shim_dir.display()
        ));
    }
    Ok(status)
}

pub fn uninstall_shim(
    cfg: &Config,
    gateway_home: &Path,
    opts: &CodexOptions,
) -> CResult<Value> {
    let paths = paths(gateway_home, opts);
    let shim_dir = opts.shim_dir();
    let mut removed = Vec::new();
    for name in [shim_file_name(), "codex.ps1"] {
        let candidate = shim_dir.join(name);
        if candidate.is_file() && file_contains_marker(&candidate) {
            if remove_if_exists(&candidate)? {
                removed.push(candidate.display().to_string());
            }
        }
    }
    let mut journal = read_journal(&paths);
    journal["shim"] = json!({"installed": false, "removedAt": now_iso()});
    write_journal(&paths, &journal)?;
    let mut status = status(cfg, gateway_home, opts);
    status["action"] = json!("shim-uninstalled");
    status["ok"] = json!(true);
    status["removed"] = json!(removed);
    Ok(status)
}

// ------------------------------------------------------------- status

fn catalog_slugs(path: &Path) -> Option<Vec<String>> {
    let raw = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    let models = value.get("models")?.as_array()?;
    Some(
        models
            .iter()
            .filter_map(|m| m.get("slug").and_then(|v| v.as_str()).map(|s| s.to_string()))
            .collect(),
    )
}

fn provider_table_value<'a>(content: &'a str, key: &str) -> Option<String> {
    let mut in_table = false;
    let mut multiline: Option<&str> = None;
    for line in content.lines() {
        if let Some(delim) = multiline {
            if line.contains(delim) {
                multiline = None;
            }
            continue;
        }
        if let Some(segments) = table_header(line) {
            in_table = segments.len() == 2
                && segments[0] == "model_providers"
                && segments[1] == PROVIDER_ID;
            continue;
        }
        if in_table {
            if let Some((segments, value)) = assignment(line) {
                if segments.len() == 1 && segments[0] == key {
                    return parse_toml_string(value);
                }
            }
        }
        for delim in ["\"\"\"", "'''"] {
            if line.matches(delim).count() % 2 == 1 {
                multiline = Some(delim);
            }
        }
    }
    None
}

pub fn commands(cfg: &Config, opts: &CodexOptions, default_model: &str) -> Value {
    let shim_dir = opts.shim_dir();
    let auth_enabled = !cfg.api_keys.is_empty();
    json!({
        "launch": "codex",
        "profile": format!("codex --profile {PROFILE_NAME}"),
        "model": format!("codex --model {}", sh_quote(default_model)),
        "exportKey": if auth_enabled {
            format!("export {ENV_KEY}='<your gateway key from the API Keys page>'")
        } else {
            format!("export {ENV_KEY}='ulg-local'")
        },
        "pathExport": format!("export PATH={}:\"$PATH\"", sh_quote(&shim_dir.display().to_string())),
        "connect": "ulg codex connect",
        "disconnect": "ulg codex disconnect",
        "reloadModels": "ulg codex reload-models",
        "shim": "ulg codex shim install",
        "status": "ulg codex status",
        "verify": "codex debug models",
    })
}

pub fn status(cfg: &Config, gateway_home: &Path, opts: &CodexOptions) -> Value {
    let paths = paths(gateway_home, opts);
    let journal = read_journal(&paths);
    let models = enabled_models(cfg);
    let slugs: Vec<String> = models.iter().map(|m| m.slug.clone()).collect();
    let default_model = pick_default_model(cfg, &models, opts.model.as_deref())
        .unwrap_or_else(|_| cfg.default_model.clone());
    let origin = gateway_origin(cfg);
    let auth_enabled = !cfg.api_keys.is_empty();
    let config_content = std::fs::read_to_string(&paths.config).unwrap_or_default();
    let assignments = root_string_assignments(&config_content);
    let root_provider = root_value(&assignments, "model_provider").map(|s| s.to_string());
    let root_model = root_value(&assignments, "model").map(|s| s.to_string());
    let root_catalog = root_value(&assignments, "model_catalog_json").map(|s| s.to_string());
    let table_base = provider_table_value(&config_content, "base_url");
    let table_env_key = provider_table_value(&config_content, "env_key");
    let catalog_on_disk = catalog_slugs(&paths.catalog);
    let profile_content = std::fs::read_to_string(&paths.profile).unwrap_or_default();
    let profile_ours = profile_content.contains(MARKER);

    let mut drift: Vec<String> = Vec::new();
    let connected_root = root_provider.as_deref() == Some(PROVIDER_ID);
    if connected_root {
        if table_base.as_deref() != Some(format!("{origin}/v1").as_str()) {
            drift.push(format!(
                "provider base_url is {} but the gateway is at {origin}/v1",
                table_base.as_deref().unwrap_or("(missing)")
            ));
        }
        if root_catalog.as_deref() != Some(paths.catalog.display().to_string().as_str()) {
            drift.push("model_catalog_json does not point at the generated catalog".into());
        }
        match &catalog_on_disk {
            None => drift.push("model catalog file is missing or unreadable".into()),
            Some(on_disk) => {
                let mut a = on_disk.clone();
                let mut b = slugs.clone();
                a.sort();
                b.sort();
                if a != b {
                    drift.push(format!(
                        "catalog has {} models but {} are enabled — reload models",
                        on_disk.len(),
                        slugs.len()
                    ));
                }
            }
        }
        if auth_enabled && table_env_key.as_deref() != Some(ENV_KEY) {
            drift.push(format!(
                "gateway auth is on but the provider table has no env_key = \"{ENV_KEY}\" — reload models"
            ));
        }
        if !auth_enabled && table_env_key.is_some() {
            drift.push("gateway auth is off but the provider table still requires an env key — reload models".into());
        }
        if !profile_ours {
            drift.push("urmate profile file is missing".into());
        }
    }
    let state = if connected_root && drift.is_empty() {
        "connected"
    } else if connected_root {
        "drift"
    } else if profile_ours || paths.catalog.is_file() {
        "partial"
    } else {
        "disconnected"
    };
    let shim = shim_status(cfg, gateway_home, opts, &journal);
    let mut warnings: Vec<String> = Vec::new();
    if auth_enabled && connected_root {
        warnings.push(format!(
            "Gateway auth is on: export {ENV_KEY}=<your gateway key> in the shell that launches Codex (the shim does not embed secrets)."
        ));
    }
    if shim["installed"].as_bool() == Some(true)
        && shim["winsPath"].as_bool() != Some(true)
    {
        warnings.push(
            "The Codex shim is installed but does not win PATH yet; add its directory to the front of PATH and open a new shell.".into(),
        );
    }
    if shim["realCodexFound"].as_bool() != Some(true) {
        warnings.push(
            "No real Codex binary found on PATH. Install Codex (npm i -g @openai/codex) before using the shim.".into(),
        );
    }
    let hooks = detect_hooks(&config_content, &paths.codex_home);
    if hooks["present"].as_bool() == Some(true) {
        let events = hooks["events"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|e| e.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        warnings.push(format!(
            "Existing Codex hooks detected{} — Urmate does not generate or modify hooks; connect preserves them verbatim. If Codex reports a hook failed (exit 1), that hook command itself is failing: check its interpreter/path (Windows paths need quoting) or make it fail-open by ending it with exit 0.",
            if events.is_empty() {
                String::new()
            } else {
                format!(" ({events})")
            }
        ));
    }
    json!({
        "ok": true,
        "state": state,
        "connected": connected_root,
        "drift": drift,
        "warnings": warnings,
        "origin": origin,
        "baseUrl": format!("{origin}/v1"),
        "authEnabled": auth_enabled,
        "envKey": ENV_KEY,
        "envKeyRequired": auth_enabled,
        "defaultModel": default_model,
        "rootModel": root_model,
        "rootProvider": root_provider,
        "enabledModelCount": slugs.len(),
        "models": slugs,
        "codexHome": paths.codex_home.display().to_string(),
        "configPath": paths.config.display().to_string(),
        "configExists": paths.config.is_file(),
        "profilePath": paths.profile.display().to_string(),
        "profileExists": paths.profile.is_file(),
        "profileName": PROFILE_NAME,
        "catalogPath": paths.catalog.display().to_string(),
        "catalogExists": paths.catalog.is_file(),
        "catalogModelCount": catalog_on_disk.as_ref().map(|v| v.len()),
        "catalogSyncedAt": journal.get("catalogSyncedAt").cloned().unwrap_or(Value::Null),
        "connectedAt": journal.get("connectedAt").cloned().unwrap_or(Value::Null),
        "backupDir": journal.get("backupDir").cloned().unwrap_or(Value::Null),
        "shim": shim,
        "hooks": hooks,
        "commands": commands(cfg, opts, &default_model),
        "note": "Restart Codex (or start a new session) after connecting or reloading models so it loads the catalog.",
    })
}

// ------------------------------------------------- connect / reload

fn connect_inner(
    cfg: &Config,
    gateway_home: &Path,
    opts: &CodexOptions,
    action: &str,
) -> CResult<Value> {
    let paths = paths(gateway_home, opts);
    if paths.codex_home.is_file() {
        return Err(CodexError::bad(format!(
            "Codex home {} is a file, not a directory.",
            paths.codex_home.display()
        )));
    }
    let models = enabled_models(cfg);
    let default_model = pick_default_model(cfg, &models, opts.model.as_deref())?;
    let origin = gateway_origin(cfg);
    let auth_enabled = !cfg.api_keys.is_empty();
    let existing_config = read_optional(&paths.config)?;
    let existing_profile = read_optional(&paths.profile)?;
    let existing_catalog = read_optional(&paths.catalog)?;
    let journal = read_journal(&paths);
    let was_connected = journal.get("connected").and_then(|v| v.as_bool()).unwrap_or(false)
        || root_string_assignments(existing_config.as_deref().unwrap_or_default())
            .iter()
            .any(|(k, v)| k == "model_provider" && v == PROVIDER_ID);
    if action == "reload-models" && !was_connected {
        return Err(CodexError::new(
            409,
            "Codex is not connected yet. Connect Codex first, then reload models after changing providers.",
        ));
    }
    let previous = if was_connected && journal.get("previous").is_some() {
        PreviousRoot::from_json(&journal["previous"])
    } else {
        PreviousRoot::from_config(existing_config.as_deref().unwrap_or_default())
    };
    let catalog_content =
        serde_json::to_string_pretty(&catalog_json(&models)).unwrap_or_default() + "\n";
    let profile_content = build_profile(
        existing_profile.as_deref(),
        &default_model,
        &paths.catalog,
        &origin,
        auth_enabled,
    );
    let config_content = build_config(
        existing_config.as_deref().unwrap_or_default(),
        &default_model,
        &paths.catalog,
        &origin,
        auth_enabled,
    );
    if opts.dry_run {
        return Ok(json!({
            "ok": true, "action": action, "dryRun": true,
            "defaultModel": default_model,
            "modelCount": models.len(),
            "models": models.iter().map(|m| m.slug.clone()).collect::<Vec<_>>(),
            "wouldWrite": [
                paths.catalog.display().to_string(),
                paths.profile.display().to_string(),
                paths.config.display().to_string(),
            ],
            "configPreview": config_content,
            "profilePreview": profile_content,
            "catalogPreview": catalog_content,
        }));
    }
    let backup = backup_files(
        &paths,
        &[
            (paths.catalog.as_path(), Some(catalog_content.as_str())),
            (paths.profile.as_path(), Some(profile_content.as_str())),
            (paths.config.as_path(), Some(config_content.as_str())),
        ],
    )?;
    // Catalog first, then profile, then config: config.toml must never
    // point at a catalog that does not exist yet.
    write_atomic(&paths.catalog, &catalog_content, 0o644)?;
    write_atomic(&paths.profile, &profile_content, 0o600)?;
    write_atomic(&paths.config, &config_content, 0o600)?;
    let mut journal = journal;
    journal["connected"] = json!(true);
    if !was_connected || journal.get("connectedAt").is_none() {
        journal["connectedAt"] = json!(now_iso());
        journal["configExisted"] = json!(existing_config.is_some());
        journal["profileExisted"] = json!(existing_profile.is_some());
        journal["catalogExisted"] = json!(existing_catalog.is_some());
    }
    journal["catalogSyncedAt"] = json!(now_iso());
    journal["modelCount"] = json!(models.len());
    journal["defaultModel"] = json!(default_model);
    journal["origin"] = json!(origin);
    journal["previous"] = previous.to_json();
    // The journal backup must stay the pre-connect snapshot that
    // disconnect restores from; reload-time backups are reported in the
    // response but never replace it.
    if let Some(dir) = &backup {
        if !was_connected || journal.get("backupDir").is_none() {
            journal["backupDir"] = json!(dir.display().to_string());
        }
    }
    write_journal(&paths, &journal)?;
    // Reload also refreshes an installed shim (origin/auth may have moved).
    let mut shim_refreshed = false;
    if action == "reload-models" {
        let shim_path = opts.shim_dir().join(shim_file_name());
        if shim_path.is_file() && file_contains_marker(&shim_path) {
            let mut shim_opts = opts.clone();
            shim_opts.dry_run = false;
            if install_shim(cfg, gateway_home, &shim_opts).is_ok() {
                shim_refreshed = true;
            }
        }
    }
    let mut result = status(cfg, gateway_home, opts);
    result["action"] = json!(if action == "reload-models" {
        "models-reloaded"
    } else {
        "connected"
    });
    result["ok"] = json!(true);
    result["modelCount"] = json!(models.len());
    result["shimRefreshed"] = json!(shim_refreshed);
    if let Some(dir) = backup {
        result["backupDir"] = json!(dir.display().to_string());
    }
    Ok(result)
}

pub fn connect(cfg: &Config, gateway_home: &Path, opts: &CodexOptions) -> CResult<Value> {
    connect_inner(cfg, gateway_home, opts, "connect")
}

pub fn reload_models(cfg: &Config, gateway_home: &Path, opts: &CodexOptions) -> CResult<Value> {
    connect_inner(cfg, gateway_home, opts, "reload-models")
}

pub fn disconnect(cfg: &Config, gateway_home: &Path, opts: &CodexOptions) -> CResult<Value> {
    let paths = paths(gateway_home, opts);
    let existing_config = read_optional(&paths.config)?;
    let existing_profile = read_optional(&paths.profile)?;
    let existing_catalog = read_optional(&paths.catalog)?;
    let journal = read_journal(&paths);
    let previous = journal
        .get("previous")
        .map(PreviousRoot::from_json)
        .unwrap_or_default();
    if opts.dry_run {
        return Ok(json!({
            "ok": true, "action": "disconnect", "dryRun": true,
            "restoreBackup": opts.restore_backup,
            "configPreview": existing_config.as_deref()
                .map(|c| build_restored(c, &previous)),
        }));
    }
    // Back up the connected state too, so a disconnect is itself undoable.
    let backup = backup_files(
        &paths,
        &[
            (paths.catalog.as_path(), None),
            (paths.profile.as_path(), None),
            (paths.config.as_path(), None),
        ],
    )?;
    let mut actions: Vec<String> = Vec::new();
    if opts.restore_backup {
        let backup_dir = journal
            .get("backupDir")
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
            .filter(|d| d.is_dir());
        match backup_dir {
            Some(dir) => {
                for (target, name, existed_key) in [
                    (&paths.config, "config.toml", "configExisted"),
                    (&paths.profile, &format!("{PROFILE_NAME}.config.toml"), "profileExisted"),
                    (&paths.catalog, CATALOG_FILE, "catalogExisted"),
                ] {
                    let saved = dir.join(name);
                    let existed = journal
                        .get(existed_key)
                        .and_then(|v| v.as_bool())
                        .unwrap_or(saved.is_file());
                    if existed && !saved.is_file() {
                        // Unchanged at connect time, so nothing was backed
                        // up; the current file already is the original.
                        actions.push(format!("kept {} (unchanged at connect)", target.display()));
                    } else if existed && saved.is_file() {
                        let content = std::fs::read_to_string(&saved).map_err(|e| {
                            CodexError::bad(format!("Cannot read backup {}: {e}", saved.display()))
                        })?;
                        write_atomic(target, &content, 0o600)?;
                        actions.push(format!("restored {}", target.display()));
                    } else if remove_if_exists(target)? {
                        actions.push(format!("removed {}", target.display()));
                    }
                }
            }
            None => {
                return Err(CodexError::bad(
                    "No backup directory recorded for this Codex connection; disconnect without restoreBackup to strip the managed lines instead.",
                ));
            }
        }
    } else {
        if let Some(config) = &existing_config {
            let restored = build_restored(config, &previous);
            let created_by_us = journal
                .get("configExisted")
                .and_then(|v| v.as_bool())
                .map(|existed| !existed)
                .unwrap_or(false);
            if restored.trim().is_empty() && created_by_us {
                if remove_if_exists(&paths.config)? {
                    actions.push(format!("removed {}", paths.config.display()));
                }
            } else if restored != *config {
                write_atomic(&paths.config, &restored, 0o600)?;
                actions.push(format!("restored {}", paths.config.display()));
            }
        }
        // Profile: restore a pre-connect profile from backup when we
        // replaced one; otherwise remove ours.
        let profile_backup = journal
            .get("backupDir")
            .and_then(|v| v.as_str())
            .map(|d| PathBuf::from(d).join(format!("{PROFILE_NAME}.config.toml")))
            .filter(|p| p.is_file());
        let profile_existed = journal
            .get("profileExisted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if profile_existed {
            if let Some(saved) = profile_backup {
                let content = std::fs::read_to_string(&saved).map_err(|e| {
                    CodexError::bad(format!("Cannot read backup {}: {e}", saved.display()))
                })?;
                write_atomic(&paths.profile, &content, 0o600)?;
                actions.push(format!("restored {}", paths.profile.display()));
            }
        } else if existing_profile
            .as_deref()
            .map(|c| c.contains(MARKER))
            .unwrap_or(false)
            && remove_if_exists(&paths.profile)?
        {
            actions.push(format!("removed {}", paths.profile.display()));
        }
        let catalog_backup = journal
            .get("backupDir")
            .and_then(|v| v.as_str())
            .map(|d| PathBuf::from(d).join(CATALOG_FILE))
            .filter(|p| p.is_file());
        let catalog_existed = journal
            .get("catalogExisted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if catalog_existed {
            if let Some(saved) = catalog_backup {
                let content = std::fs::read_to_string(&saved).map_err(|e| {
                    CodexError::bad(format!("Cannot read backup {}: {e}", saved.display()))
                })?;
                write_atomic(&paths.catalog, &content, 0o644)?;
                actions.push(format!("restored {}", paths.catalog.display()));
            }
        } else if existing_catalog.is_some() && remove_if_exists(&paths.catalog)? {
            actions.push(format!("removed {}", paths.catalog.display()));
        }
    }
    let mut journal = journal;
    journal["connected"] = json!(false);
    journal["disconnectedAt"] = json!(now_iso());
    if let Some(dir) = &backup {
        journal["lastDisconnectBackupDir"] = json!(dir.display().to_string());
    }
    write_journal(&paths, &journal)?;
    if opts.remove_shim {
        let _ = uninstall_shim(cfg, gateway_home, opts);
        actions.push("removed Codex shim".into());
    }
    let mut result = status(cfg, gateway_home, opts);
    result["action"] = json!("disconnected");
    result["ok"] = json!(true);
    result["actions"] = json!(actions);
    if let Some(dir) = backup {
        result["disconnectBackupDir"] = json!(dir.display().to_string());
    }
    Ok(result)
}

// ------------------------------------------------------------- handlers

fn opts_and_cfg(state: &Arc<AppState>, body: &Value) -> (Config, PathBuf, CodexOptions) {
    let cfg = state.with_inner(|inner| inner.cfg.clone());
    (cfg, state.home.clone(), CodexOptions::from_body(body))
}

fn respond(result: CResult<Value>) -> Response {
    match result {
        Ok(value) => json_response(200, value),
        Err(e) => error_response(e.status, &e.message),
    }
}

pub async fn api_status(State(state): State<Arc<AppState>>) -> Response {
    let (cfg, home, opts) = opts_and_cfg(&state, &json!({}));
    json_response(200, status(&cfg, &home, &opts))
}

pub async fn api_connect(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let (cfg, home, opts) = opts_and_cfg(&state, &body);
    respond(connect(&cfg, &home, &opts))
}

pub async fn api_disconnect(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let (cfg, home, opts) = opts_and_cfg(&state, &body);
    respond(disconnect(&cfg, &home, &opts))
}

pub async fn api_reload_models(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let (cfg, home, opts) = opts_and_cfg(&state, &body);
    respond(reload_models(&cfg, &home, &opts))
}

pub async fn api_shim(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let (cfg, home, opts) = opts_and_cfg(&state, &body);
    let action = body
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("install")
        .to_lowercase();
    match action.as_str() {
        "install" | "repair" | "refresh" => respond(install_shim(&cfg, &home, &opts)),
        "uninstall" | "remove" => respond(uninstall_shim(&cfg, &home, &opts)),
        other => error_response(
            400,
            &format!("Unknown shim action \"{other}\"; use install or uninstall."),
        ),
    }
}

pub async fn api_shim_uninstall(State(state): State<Arc<AppState>>, bytes: Bytes) -> Response {
    let body = parse_body(&bytes).unwrap_or(json!({}));
    let (cfg, home, opts) = opts_and_cfg(&state, &body);
    respond(uninstall_shim(&cfg, &home, &opts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{normalize_provider, Combo, ComboTarget};

    fn cfg_with_models() -> Config {
        let mut cfg = Config::default();
        cfg.providers = vec![
            normalize_provider(&json!({
                "id": "anthropic", "name": "Anthropic", "adapter": "anthropic",
                "baseUrl": "https://api.anthropic.com", "apiKey": "sk-test",
                "models": ["claude-sonnet-4-20250514"], "enabled": true,
                "capabilities": {"vision": true, "tools": true},
                "contextWindow": 200000,
            }), None)
            .unwrap(),
            normalize_provider(&json!({
                "id": "ollama", "name": "Ollama", "adapter": "openai-chat",
                "baseUrl": "http://127.0.0.1:11434/v1", "models": ["llama3.1"],
                "enabled": false,
            }), None)
            .unwrap(),
        ];
        cfg.combos = vec![Combo {
            id: "fast".into(),
            name: "Fast".into(),
            targets: vec![ComboTarget {
                model: "anthropic/claude-sonnet-4-20250514".into(),
                weight: 1,
            }],
            enabled: true,
            ..Combo::default()
        }];
        cfg.default_model = "anthropic/claude-sonnet-4-20250514".into();
        cfg
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ulg-codex-{tag}-{}", random_hex(6)));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn opts_for(root: &Path) -> CodexOptions {
        CodexOptions {
            user_home: root.join("home"),
            ..CodexOptions::default()
        }
    }

    #[test]
    fn catalog_from_enabled_models_only() {
        let cfg = cfg_with_models();
        let models = enabled_models(&cfg);
        let slugs: Vec<&str> = models.iter().map(|m| m.slug.as_str()).collect();
        assert_eq!(slugs, vec!["anthropic/claude-sonnet-4-20250514", "combo/fast"]);
        let catalog = catalog_json(&models);
        let first = &catalog["models"][0];
        assert_eq!(first["slug"], "anthropic/claude-sonnet-4-20250514");
        assert_eq!(first["display_name"], "anthropic/claude-sonnet-4-20250514");
        assert_eq!(first["shell_type"], "unified_exec");
        assert_eq!(first["visibility"], "list");
        assert_eq!(first["context_window"], 200000);
        assert_eq!(first["input_modalities"], json!(["text", "image"]));
        assert_eq!(first["default_reasoning_level"], "medium");
        assert!(first["supported_reasoning_levels"].as_array().unwrap().len() >= 4);
        assert_eq!(catalog["models"][1]["slug"], "combo/fast");
        assert_eq!(catalog["models"][1]["priority"], 1);
    }

    #[test]
    fn strip_owned_preserves_user_config() {
        let existing = concat!(
            "# my config\n",
            "model = \"gpt-5\"\n",
            "model_provider = \"openai\"\n",
            "approval_policy = \"on-request\"\n",
            "instructions = \"\"\"\nmodel_provider = \"fake\"\n[model_providers.urmate]\n\"\"\"\n",
            "\n[model_providers.urmate]\nname = \"old\"\nbase_url = \"http://127.0.0.1:1/v1\"\n",
            "\n[model_providers.mine]\nname = \"Mine\"\nbase_url = \"https://example.com/v1\"\n",
            "\n[profiles.work]\nmodel = \"gpt-5\"\n",
        );
        let stripped = strip_owned(existing);
        assert!(!stripped.contains("127.0.0.1:1"), "{stripped}");
        assert!(stripped.contains("[model_providers.mine]"));
        assert!(stripped.contains("[profiles.work]"));
        assert!(stripped.contains("approval_policy"));
        // Multiline string content survives verbatim, fake keys included.
        assert!(stripped.contains("model_provider = \"fake\""));
        assert!(!stripped.contains("model = \"gpt-5\"\nmodel_provider = \"openai\""));
        let previous = PreviousRoot::from_config(existing);
        assert_eq!(previous.model.as_deref(), Some("gpt-5"));
        assert_eq!(previous.model_provider.as_deref(), Some("openai"));
    }

    #[test]
    fn connect_reload_disconnect_round_trip() {
        let root = temp_root("roundtrip");
        let home = root.join("home");
        let gw = root.join("gw");
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        let original = "model = \"gpt-5\"\nmodel_provider = \"openai\"\napproval_policy = \"never\"\n\n[model_providers.mine]\nname = \"Mine\"\nbase_url = \"https://example.com/v1\"\nwire_api = \"responses\"\n";
        std::fs::write(home.join(".codex/config.toml"), original).unwrap();
        let cfg = cfg_with_models();
        let opts = opts_for(&root);

        let before = status(&cfg, &gw, &opts);
        assert_eq!(before["state"], "disconnected");
        assert_eq!(before["enabledModelCount"], 2);
        // Reload before connect is a conflict, not a silent write.
        assert_eq!(reload_models(&cfg, &gw, &opts).unwrap_err().status, 409);

        let connected = connect(&cfg, &gw, &opts).unwrap();
        assert_eq!(connected["state"], "connected", "{connected}");
        assert_eq!(connected["modelCount"], 2);
        let config = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert!(config.contains("model = \"anthropic/claude-sonnet-4-20250514\""), "{config}");
        assert!(config.contains("model_provider = \"urmate\""));
        assert!(config.contains("model_catalog_json = "));
        assert!(config.contains("urmate-catalog.json"));
        assert!(config.contains("[model_providers.urmate]"));
        assert!(config.contains("base_url = \"http://127.0.0.1:20200/v1\""));
        assert!(config.contains("wire_api = \"responses\""));
        assert!(config.contains("requires_openai_auth = false"));
        assert!(!config.contains("env_key"), "auth off must not require env key: {config}");
        // User content preserved, exactly one provider table.
        assert!(config.contains("approval_policy = \"never\""));
        assert!(config.contains("[model_providers.mine]"));
        assert_eq!(config.matches("[model_providers.urmate]").count(), 1);
        assert_eq!(config.matches("model_provider =").count(), 1);
        let profile = std::fs::read_to_string(home.join(".codex/urmate.config.toml")).unwrap();
        assert!(profile.contains("model_provider = \"urmate\""));
        let catalog: Value = serde_json::from_str(
            &std::fs::read_to_string(home.join(".codex/urmate-catalog.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(catalog["models"].as_array().unwrap().len(), 2);
        // Backup of the original exists.
        let backup_dir = connected["backupDir"].as_str().unwrap().to_string();
        assert_eq!(
            std::fs::read_to_string(Path::new(&backup_dir).join("config.toml")).unwrap(),
            original
        );

        // Enable another model -> drift, then reload fixes the catalog.
        let mut cfg2 = cfg.clone();
        cfg2.providers[1].enabled = true;
        let drifted = status(&cfg2, &gw, &opts);
        assert_eq!(drifted["state"], "drift", "{drifted}");
        let reloaded = reload_models(&cfg2, &gw, &opts).unwrap();
        assert_eq!(reloaded["state"], "connected");
        assert_eq!(reloaded["modelCount"], 3);
        let config2 = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert_eq!(config2.matches("[model_providers.urmate]").count(), 1);
        assert_eq!(config2.matches("model_provider =").count(), 1);

        // Disconnect restores previous root values, keeps user tables,
        // removes profile + catalog.
        let disconnected = disconnect(&cfg2, &gw, &opts).unwrap();
        assert_eq!(disconnected["state"], "disconnected", "{disconnected}");
        let restored = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert!(restored.contains("model = \"gpt-5\""), "{restored}");
        assert!(restored.contains("model_provider = \"openai\""));
        assert!(restored.contains("approval_policy = \"never\""));
        assert!(restored.contains("[model_providers.mine]"));
        assert!(!restored.contains("model_providers.urmate"));
        assert!(!restored.contains("model_catalog_json"));
        assert!(!home.join(".codex/urmate.config.toml").exists());
        assert!(!home.join(".codex/urmate-catalog.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn connect_fresh_home_and_auth_env_key() {
        let root = temp_root("fresh");
        let gw = root.join("gw");
        let mut cfg = cfg_with_models();
        cfg.api_keys = vec!["ulg-secret".into()];
        let opts = opts_for(&root);
        let connected = connect(&cfg, &gw, &opts).unwrap();
        assert_eq!(connected["state"], "connected");
        assert_eq!(connected["authEnabled"], true);
        let config =
            std::fs::read_to_string(root.join("home/.codex/config.toml")).unwrap();
        assert!(config.contains("env_key = \"ULG_API_KEY\""), "{config}");
        // No secret ever lands in the Codex config.
        assert!(!config.contains("ulg-secret"));
        let disconnected = disconnect(&cfg, &gw, &opts).unwrap();
        assert_eq!(disconnected["state"], "disconnected");
        // Config was created by us and nothing else remains: removed.
        assert!(!root.join("home/.codex/config.toml").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn connect_without_enabled_models_fails_clean() {
        let root = temp_root("empty");
        let gw = root.join("gw");
        let cfg = Config::default();
        let opts = opts_for(&root);
        let err = connect(&cfg, &gw, &opts).unwrap_err();
        assert_eq!(err.status, 400);
        assert!(!root.join("home/.codex/config.toml").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn shim_install_wrap_and_uninstall() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("shim");
        let home = root.join("home");
        let gw = root.join("gw");
        let real_dir = root.join("realbin");
        std::fs::create_dir_all(&real_dir).unwrap();
        let real = real_dir.join("codex");
        std::fs::write(&real, "#!/bin/sh\necho real-codex \"$@\"\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
        let shim_dir = home.join(".local/bin");
        let opts = CodexOptions {
            user_home: home.clone(),
            path_dirs: Some(vec![shim_dir.clone(), real_dir.clone()]),
            ..CodexOptions::default()
        };
        let cfg = cfg_with_models();
        let installed = install_shim(&cfg, &gw, &opts).unwrap();
        assert_eq!(installed["shim"]["installed"], true, "{installed}");
        assert_eq!(installed["shim"]["healthy"], true, "{installed}");
        assert_eq!(
            installed["shim"]["realCodexPath"].as_str().unwrap(),
            real.display().to_string()
        );
        let script = std::fs::read_to_string(shim_dir.join("codex")).unwrap();
        assert!(script.contains(SHIM_MARKER));
        assert!(script.contains("/healthz"));
        assert!(script.contains("exec \"$REAL_CODEX\""));
        assert!(script.contains("ULG_CODEX_SHIM_BYPASS"));
        // The shim actually runs the real binary (bypass skips gateway ensure).
        let out = std::process::Command::new(shim_dir.join("codex"))
            .args(["--version"])
            .env("ULG_CODEX_SHIM_BYPASS", "1")
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("real-codex --version"));
        // Reinstall is a refresh, never a self-wrap.
        let again = install_shim(&cfg, &gw, &opts).unwrap();
        assert_eq!(again["shim"]["realCodexPath"].as_str().unwrap(), real.display().to_string());
        // A non-ours file in the shim dir is never overwritten.
        let other_dir = root.join("otherbin");
        std::fs::create_dir_all(&other_dir).unwrap();
        std::fs::write(other_dir.join("codex"), "#!/bin/sh\necho mine\n").unwrap();
        let opts2 = CodexOptions {
            shim_dir: Some(other_dir.clone()),
            ..opts.clone()
        };
        assert!(install_shim(&cfg, &gw, &opts2).is_err());
        assert!(std::fs::read_to_string(other_dir.join("codex")).unwrap().contains("mine"));
        // Uninstall removes only our wrapper.
        let removed = uninstall_shim(&cfg, &gw, &opts).unwrap();
        assert_eq!(removed["shim"]["installed"], false);
        assert!(!shim_dir.join("codex").exists());
        assert!(real.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shim_templates_carry_no_secrets() {
        let real = Path::new("/opt/codex/bin/codex");
        for script in [
            unix_shim_script(real, "http://127.0.0.1:20200", 20200, true),
            windows_shim_script(real, "http://127.0.0.1:20200", 20200, true),
            powershell_shim_script(real, "http://127.0.0.1:20200", 20200, true),
        ] {
            assert!(script.contains(SHIM_MARKER));
            assert!(script.contains("/opt/codex/bin/codex"));
            assert!(!script.contains("ulg-local"), "auth-on shim must not fake a key");
        }
    }

    #[test]
    fn shim_templates_fail_open_on_windows_paths() {
        // Apostrophe + spaces + % in a Windows profile path: the exact
        // shape that used to make codex.ps1 a parse error (exit 1) and
        // codex.cmd expand a bogus variable.
        let real = Path::new(r"C:\Users\O'Brien %USER%\AppData\Roaming\npm\codex.cmd");
        let cmd = windows_shim_script(real, "http://127.0.0.1:20200", 20200, false);
        assert!(cmd.contains(r#"set "REAL_CODEX=C:\Users\O'Brien %%USER%%\AppData\Roaming\npm\codex.cmd""#), "{cmd}");
        // npm's codex.cmd must be `call`ed or control never returns to
        // the caller (e.g. a hook script that shells out to `codex`).
        assert!(cmd.contains("call \"%REAL_CODEX%\" %*"), "{cmd}");
        assert!(cmd.contains("endlocal & exit /b %ULG_EXIT%"), "{cmd}");
        // No goto-in-for-block, no `timeout` (errors under redirected
        // stdin, as in hook processes, leaving ERRORLEVEL=1).
        assert!(!cmd.contains("timeout /t"), "{cmd}");
        assert!(!cmd.contains("for /l"), "{cmd}");
        assert!(cmd.contains("\r\n"), "cmd files need CRLF: {cmd:?}");

        let ps = powershell_shim_script(real, "http://127.0.0.1:20200", 20200, false);
        assert!(
            ps.contains(r"$RealCodex = 'C:\Users\O''Brien %USER%\AppData\Roaming\npm\codex.cmd'"),
            "{ps}"
        );
        // Gateway down / stale exe / EAP=Stop profile must not abort the
        // launch before real Codex runs.
        assert!(ps.contains("$ErrorActionPreference = 'Continue'"), "{ps}");
        assert!(ps.contains("try { Start-Process"), "{ps}");
        assert!(ps.contains("if ($null -eq $UlgExit) { $UlgExit = 0 }"), "{ps}");

        let unix = unix_shim_script(
            Path::new("/home/o'brien/.local/bin/codex"),
            "http://127.0.0.1:20200",
            20200,
            false,
        );
        assert!(unix.contains("command -v curl"), "{unix}");
        assert!(unix.contains("launching Codex anyway"), "{unix}");
    }

    #[cfg(unix)]
    #[test]
    fn unix_shim_launches_codex_when_gateway_down() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("shimdown");
        let real = root.join("codex-real");
        std::fs::write(&real, "#!/bin/sh\necho real-ran \"$@\"\nexit 7\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
        let shim = root.join("codex");
        // Port 1: nothing answers /healthz, gateway start cannot fix it.
        std::fs::write(
            &shim,
            unix_shim_script(&real, "http://127.0.0.1:1", 1, false),
        )
        .unwrap();
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = std::process::Command::new(&shim)
            .args(["exec", "hi"])
            .env("HOME", &root)
            .env_remove("ULG_CODEX_SHIM_ACTIVE")
            .env_remove("ULG_CODEX_SHIM_BYPASS")
            .output()
            .unwrap();
        // Fail open: Codex still launches and ITS exit code propagates,
        // the shim never substitutes a failure of its own (exit 1).
        assert_eq!(out.status.code(), Some(7), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("real-ran exec hi"));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("launching Codex anyway"),
            "{out:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn user_hooks_survive_connect_reload_disconnect() {
        let root = temp_root("hooks");
        let home = root.join("home");
        let gw = root.join("gw");
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        // Realistic user hooks: array-of-tables, Windows + POSIX command
        // paths, `=` and braces inside command strings, CRLF endings.
        let hooks_toml = concat!(
            "[features]\r\n",
            "hooks = true\r\n",
            "\r\n",
            "[[hooks.UserPromptSubmit]]\r\n",
            "[[hooks.UserPromptSubmit.hooks]]\r\n",
            "type = \"command\"\r\n",
            "command = 'python \"C:\\Users\\Gaurav\\.codex\\hooks\\prompt.py\" --mode=fast {json}'\r\n",
            "timeout = 5\r\n",
            "\r\n",
            "[[hooks.Stop]]\r\n",
            "[[hooks.Stop.hooks]]\r\n",
            "type = \"command\"\r\n",
            "command = \"bash ~/.codex/hooks/stop.sh || exit 0\"\r\n",
        );
        let original = format!("model = \"gpt-5\"\nmodel_provider = \"openai\"\n\n{hooks_toml}");
        std::fs::write(home.join(".codex/config.toml"), &original).unwrap();
        let hooks_json = "{\n  \"hooks\": {\n    \"SessionStart\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"echo hi\"}]}]\n  }\n}\n";
        std::fs::write(home.join(".codex/hooks.json"), hooks_json).unwrap();
        // Hooks a user put in a previous urmate profile survive too.
        std::fs::write(
            home.join(".codex/urmate.config.toml"),
            "model = \"old/model\"\n\n[[hooks.Stop]]\n[[hooks.Stop.hooks]]\ntype = \"command\"\ncommand = \"echo profile-stop\"\n",
        )
        .unwrap();

        let cfg = cfg_with_models();
        let opts = opts_for(&root);
        let connected = connect(&cfg, &gw, &opts).unwrap();
        assert_eq!(connected["hooks"]["present"], true, "{connected}");
        assert_eq!(connected["hooks"]["managedByGateway"], false);
        let events: Vec<&str> = connected["hooks"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e.as_str())
            .collect();
        assert!(events.contains(&"UserPromptSubmit"), "{events:?}");
        assert!(events.contains(&"Stop"), "{events:?}");
        assert!(events.contains(&"SessionStart"), "{events:?}");

        for round in 0..2 {
            if round == 1 {
                reload_models(&cfg, &gw, &opts).unwrap();
            }
            let config = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
            assert!(config.contains("[[hooks.UserPromptSubmit]]"), "{config}");
            assert!(config.contains("[[hooks.Stop]]"), "{config}");
            assert!(
                config.contains(
                    r#"command = 'python "C:\Users\Gaurav\.codex\hooks\prompt.py" --mode=fast {json}'"#
                ),
                "{config}"
            );
            assert!(config.contains("command = \"bash ~/.codex/hooks/stop.sh || exit 0\""));
            assert!(config.contains("hooks = true"));
            // hooks.json is never touched, byte for byte.
            assert_eq!(
                std::fs::read_to_string(home.join(".codex/hooks.json")).unwrap(),
                hooks_json
            );
            let profile =
                std::fs::read_to_string(home.join(".codex/urmate.config.toml")).unwrap();
            assert!(profile.contains("command = \"echo profile-stop\""), "{profile}");
            assert_eq!(profile.matches("[model_providers.urmate]").count(), 1);
        }

        disconnect(&cfg, &gw, &opts).unwrap();
        let restored = std::fs::read_to_string(home.join(".codex/config.toml")).unwrap();
        assert!(restored.contains("[[hooks.UserPromptSubmit]]"), "{restored}");
        assert!(restored.contains("[[hooks.Stop]]"), "{restored}");
        assert!(restored.contains("model_provider = \"openai\""), "{restored}");
        assert_eq!(
            std::fs::read_to_string(home.join(".codex/hooks.json")).unwrap(),
            hooks_json
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
