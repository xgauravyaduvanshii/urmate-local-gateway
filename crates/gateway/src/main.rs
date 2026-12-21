//! ulg — Urmate Local Gateway CLI.
//! Commands: start | gui | init | status | health | ready | stop |
//! providers | provider | models | bridges | connect | combo | account |
//! alias | catalog | profile | service | shim | update | uninstall |
//! capabilities | doctor | telemetry | lab | mcp
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;
use urmate_gateway::bridges::{bridges, bridges_payload, BridgeContext};
use urmate_gateway::config::{
    config_path, gateway_home, init_config, load_config, normalize_provider, save_config,
    Combo, ComboTarget, Profile,
};
use urmate_gateway::features::validate_base_url;
use urmate_gateway::mgmt::capabilities_payload;
use urmate_gateway::presets::{get_preset, PRESETS};
use urmate_gateway::server::{aggregate_models, resolve_route, serve, AppState};
use urmate_gateway::translate::{
    parse_client_request, parse_upstream_response, ClientFormat,
};
use urmate_gateway::upstream::{call_upstream, discover_models};

const REPO: &str = "xgauravyaduvanshii/urmate-local-gateway";

#[derive(Parser)]
#[command(
    name = "ulg",
    version,
    about = "Urmate Local Gateway — local AI provider gateway (OpenAI Chat / Responses / Anthropic Messages / Gemini / Ollama) with dashboard. By Gaurav Kumar Yadav (urmate.tech).",
    long_about = "Urmate Local Gateway — by Gaurav Kumar Yadav (urmate.tech)\n\n\
        Serves POST /v1/chat/completions, POST /v1/responses, POST /v1/messages,\n\
        Gemini /v1beta and Ollama /api/* on 127.0.0.1:20200, routing \"provider/model\"\n\
        (or combo/<id>) to any of 60+ provider presets with cross-format translation.\n\
        Config: ~/.urmate-gateway/config.json (override with $URMATE_GATEWAY_HOME)."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Port to listen on (default 20200, or $PORT)
    #[arg(long, short, global = true)]
    port: Option<u16>,
    /// Host to bind (default 127.0.0.1, or $HOST)
    #[arg(long, global = true)]
    host: Option<String>,
}

#[derive(Subcommand)]
enum Command {
    /// Start the gateway + dashboard (default)
    Start {
        /// Also open the dashboard in your browser
        #[arg(long)]
        open: bool,
    },
    /// Open the dashboard in your browser (prints the URL)
    Gui {
        /// Only print the URL, do not open a browser
        #[arg(long)]
        no_open: bool,
    },
    /// Create ~/.urmate-gateway/config.json if it does not exist
    Init {
        /// Overwrite an existing config
        #[arg(long, short)]
        force: bool,
    },
    /// Show whether the gateway is running, plus config summary
    Status {
        #[arg(long)]
        json: bool,
    },
    /// GET /healthz of the running gateway
    Health {
        #[arg(long)]
        json: bool,
    },
    /// GET /readyz of the running gateway
    Ready {
        #[arg(long)]
        json: bool,
    },
    /// Stop the running gateway (via pid file)
    Stop {
        #[arg(long)]
        json: bool,
    },
    /// List configured providers (or all presets with --presets)
    Providers {
        #[arg(long)]
        presets: bool,
        #[arg(long)]
        json: bool,
    },
    /// Manage providers: list | add | remove | test
    Provider {
        #[command(subcommand)]
        action: ProviderAction,
    },
    /// List models from configured providers (provider/model)
    Models {
        #[arg(long)]
        json: bool,
    },
    /// Print client bridge config (codex, claude-code, cursor, …)
    Bridges {
        client: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Write a client config snippet file (codex, claude-code, …)
    Connect {
        client: String,
        /// Output path (default ~/.urmate-gateway/connect/<client>.<ext>)
        #[arg(long)]
        out: Option<String>,
        #[arg(long)]
        model: Option<String>,
    },
    /// Manage combos (virtual models with failover / weighted routing)
    Combo {
        #[command(subcommand)]
        action: ComboAction,
    },
    /// List accounts (providers + key pools + OAuth connections)
    Account {
        #[command(subcommand)]
        action: AccountAction,
    },
    /// Manage model aliases
    Alias {
        #[command(subcommand)]
        action: AliasAction,
    },
    /// Browse the provider preset catalog
    Catalog {
        /// Optional search text
        query: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Manage profiles (default model + settings bundles)
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    /// systemd user service: install | status | uninstall
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
    /// ~/.local/bin/ulg shim: install | uninstall
    Shim {
        #[command(subcommand)]
        action: ShimAction,
    },
    /// Check GitHub releases for a newer version
    Update {
        #[arg(long)]
        json: bool,
    },
    /// Remove service + shim (config kept unless --purge --yes)
    Uninstall {
        #[arg(long)]
        purge: bool,
        #[arg(long)]
        yes: bool,
    },
    /// Print gateway capabilities
    Capabilities {
        #[arg(long)]
        json: bool,
    },
    /// Diagnose config, providers, SSRF guard, port and dashboard
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Telemetry consent: on | off | status (nothing is sent by this build)
    Telemetry {
        #[command(subcommand)]
        action: TelemetryAction,
    },
    /// Lab feature flags: status | enable | disable
    Lab {
        #[command(subcommand)]
        action: LabAction,
    },
    /// MCP server over stdio (JSON-RPC): tools status, models, chat
    Mcp,
}

#[derive(Subcommand)]
enum ProviderAction {
    List {
        #[arg(long)]
        json: bool,
    },
    Add {
        /// Preset id (see `ulg catalog`) or a display name
        name: String,
        #[arg(long)]
        adapter: Option<String>,
        #[arg(long)]
        base_url: Option<String>,
        #[arg(long)]
        api_key: Option<String>,
        /// Comma-separated model ids
        #[arg(long)]
        models: Option<String>,
        #[arg(long)]
        id: Option<String>,
    },
    Remove {
        id: String,
    },
    Test {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum ComboAction {
    List {
        #[arg(long)]
        json: bool,
    },
    Add {
        id: String,
        /// Target provider/model, optionally :weight (repeatable)
        #[arg(long = "target", required = true)]
        targets: Vec<String>,
        /// failover | weighted
        #[arg(long, default_value = "failover")]
        strategy: String,
        #[arg(long)]
        name: Option<String>,
    },
    Remove {
        id: String,
    },
}

#[derive(Subcommand)]
enum AccountAction {
    List {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum AliasAction {
    List {
        #[arg(long)]
        json: bool,
    },
    Add {
        alias: String,
        target: String,
    },
    Remove {
        alias: String,
    },
}

#[derive(Subcommand)]
enum ProfileAction {
    List {
        #[arg(long)]
        json: bool,
    },
    Add {
        name: String,
        #[arg(long)]
        default_model: Option<String>,
    },
    Remove {
        id: String,
    },
    Apply {
        id: String,
    },
}

#[derive(Subcommand)]
enum ServiceAction {
    Install {
        /// Only write the unit file, do not run systemctl
        #[arg(long)]
        no_activate: bool,
    },
    Status {
        #[arg(long)]
        json: bool,
    },
    Uninstall {
        #[arg(long)]
        no_activate: bool,
    },
}

#[derive(Subcommand)]
enum ShimAction {
    Install,
    Uninstall,
}

#[derive(Subcommand)]
enum TelemetryAction {
    On,
    Off,
    Status {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum LabAction {
    Status {
        #[arg(long)]
        json: bool,
    },
    Enable {
        flag: String,
    },
    Disable {
        flag: String,
    },
}

fn listen_addr(cli: &Cli) -> (String, u16, String) {
    let cfg = load_config().unwrap_or_default();
    let host = cli
        .host
        .clone()
        .or_else(|| std::env::var("HOST").ok())
        .unwrap_or_else(|| cfg.settings.host.clone());
    let port = cli
        .port
        .or_else(|| std::env::var("PORT").ok().and_then(|v| v.parse().ok()))
        .unwrap_or(cfg.settings.port);
    let display = if host == "0.0.0.0" || host == "::" { "127.0.0.1" } else { &host };
    (host.clone(), port, format!("http://{display}:{port}/"))
}

fn open_browser(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "start"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener)
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

fn print_json(value: &Value) {
    println!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
}

async fn http_get_json(url: &str) -> Option<(u16, Value)> {
    let client = reqwest::Client::new();
    let resp = tokio::time::timeout(Duration::from_secs(3), client.get(url).send())
        .await
        .ok()?
        .ok()?;
    let status = resp.status().as_u16();
    let data: Value = resp.json().await.unwrap_or_else(|_| json!({}));
    Some((status, data))
}

fn default_model(cfg: &urmate_gateway::config::Config) -> String {
    if !cfg.default_model.is_empty() {
        return cfg.default_model.clone();
    }
    cfg.providers
        .iter()
        .filter(|p| p.enabled)
        .find_map(|p| p.models.first().map(|m| format!("{}/{}", p.id, m)))
        .unwrap_or_else(|| "openai/gpt-4o-mini".to_string())
}

fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(&cli).await {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

async fn run(cli: &Cli) -> Result<(), String> {
    match &cli.command {
        None | Some(Command::Start { .. }) => {
            let open = matches!(cli.command, Some(Command::Start { open: true }));
            let (host, port, url) = listen_addr(cli);
            let state = AppState::from_home()?;
            if open {
                open_browser(&url);
            }
            serve(&host, port, state).await
        }
        Some(Command::Gui { no_open }) => {
            let (_, _, url) = listen_addr(cli);
            println!("{url}");
            if !no_open {
                open_browser(&url);
            }
            Ok(())
        }
        Some(Command::Init { force }) => {
            let (path, created, _) = init_config(*force)?;
            if created {
                println!(
                    "Created config: {}\nNext: run \"ulg start\", open the dashboard, and add a provider.",
                    path.display()
                );
            } else {
                println!(
                    "Config already exists: {} (use \"ulg init --force\" to reset it)",
                    path.display()
                );
            }
            Ok(())
        }
        Some(Command::Status { json: as_json }) => {
            let (_, port, url) = listen_addr(cli);
            let cfg = load_config()?;
            let health = http_get_json(&format!("http://127.0.0.1:{port}/healthz")).await;
            if *as_json {
                print_json(&json!({
                    "configPath": config_path().display().to_string(),
                    "providers": cfg.providers.len(),
                    "enabledProviders": cfg.providers.iter().filter(|p| p.enabled).count(),
                    "combos": cfg.combos.len(),
                    "defaultModel": cfg.default_model,
                    "authEnabled": !cfg.api_keys.is_empty(),
                    "adminAuthEnabled": !cfg.admin_keys.is_empty(),
                    "running": health.is_some(),
                    "url": url,
                    "health": health.map(|(_, v)| v).unwrap_or(Value::Null),
                }));
                return Ok(());
            }
            println!("Config    : {}", config_path().display());
            println!(
                "Providers : {} enabled / {} total",
                cfg.providers.iter().filter(|p| p.enabled).count(),
                cfg.providers.len()
            );
            println!(
                "Default   : {}",
                if cfg.default_model.is_empty() { "(none set)" } else { &cfg.default_model }
            );
            println!(
                "Auth      : {}",
                if cfg.api_keys.is_empty() {
                    "off (no gateway keys)".to_string()
                } else {
                    format!("on ({} gateway key(s))", cfg.api_keys.len())
                }
            );
            match health {
                Some((_, data)) => println!(
                    "Server    : running at {url} (v{}, uptime {}s, {} models)",
                    data.get("version").and_then(|v| v.as_str()).unwrap_or("?"),
                    data.get("uptimeSeconds").and_then(|v| v.as_u64()).unwrap_or(0),
                    data.get("models").and_then(|v| v.as_u64()).unwrap_or(0),
                ),
                None => println!(
                    "Server    : not running (start it with \"ulg start\", dashboard would be {url})"
                ),
            }
            Ok(())
        }
        Some(Command::Health { json: as_json }) => {
            let (_, port, _) = listen_addr(cli);
            match http_get_json(&format!("http://127.0.0.1:{port}/healthz")).await {
                Some((status, data)) => {
                    if *as_json {
                        print_json(&data);
                    } else {
                        println!("healthy (HTTP {status}, v{})", data["version"].as_str().unwrap_or("?"));
                    }
                    Ok(())
                }
                None => Err(format!("gateway not reachable on 127.0.0.1:{port} (start: ulg start)")),
            }
        }
        Some(Command::Ready { json: as_json }) => {
            let (_, port, _) = listen_addr(cli);
            match http_get_json(&format!("http://127.0.0.1:{port}/readyz")).await {
                Some((status, data)) => {
                    if *as_json {
                        print_json(&data);
                    } else if status == 200 {
                        println!("ready");
                    } else {
                        println!("not ready: no enabled provider configured");
                    }
                    if status == 200 {
                        Ok(())
                    } else {
                        Err("not ready".into())
                    }
                }
                None => Err(format!("gateway not reachable on 127.0.0.1:{port} (start: ulg start)")),
            }
        }
        Some(Command::Stop { json: as_json }) => {
            let pid_file = gateway_home().join("gateway.pid");
            let pid: i64 = std::fs::read_to_string(&pid_file)
                .map_err(|_| "no pid file — gateway does not look running (or was started elsewhere)".to_string())?
                .trim()
                .parse()
                .map_err(|_| "pid file is corrupt".to_string())?;
            let sent = std::process::Command::new("kill")
                .arg(pid.to_string())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if *as_json {
                print_json(&json!({"ok": sent, "pid": pid, "signal": "TERM"}));
            } else if sent {
                println!("Sent SIGTERM to gateway pid {pid}");
            } else {
                println!("Could not signal pid {pid} (already stopped?)");
            }
            let _ = std::fs::remove_file(&pid_file);
            Ok(())
        }
        Some(Command::Providers { presets, json: as_json }) => {
            if *presets {
                if *as_json {
                    print_json(&json!({"presets": PRESETS}));
                } else {
                    println!("{} provider presets:", PRESETS.len());
                    for p in PRESETS {
                        println!("  {:<24} {:<38} {:<12} {}", p.id, p.name, p.adapter, p.base_url);
                    }
                }
                return Ok(());
            }
            let cfg = load_config()?;
            if *as_json {
                print_json(&json!({
                    "providers": cfg.providers.iter().map(|p| p.public_json()).collect::<Vec<_>>()
                }));
            } else if cfg.providers.is_empty() {
                println!("No providers configured yet. Run \"ulg start\" and add one in the dashboard,");
                println!("or list presets with \"ulg providers --presets\".");
            } else {
                for p in &cfg.providers {
                    println!(
                        "  {:<24} {:<12} {} ({} models{})",
                        p.id,
                        p.adapter,
                        p.base_url,
                        p.models.len(),
                        if p.enabled { "" } else { ", disabled" }
                    );
                }
            }
            Ok(())
        }
        Some(Command::Provider { action }) => provider_action(action).await,
        Some(Command::Models { json: as_json }) => {
            let cfg = load_config()?;
            let models = aggregate_models(&cfg, false);
            if *as_json {
                print_json(&json!({"models": models}));
            } else if models.is_empty() {
                println!("No models yet — add a provider first (\"ulg start\" + dashboard).");
            } else {
                for m in &models {
                    println!(
                        "  {}{}",
                        m.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                        if m.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true) {
                            ""
                        } else {
                            " (disabled)"
                        }
                    );
                }
                if !cfg.default_model.is_empty() {
                    println!("Default: {}", cfg.default_model);
                }
            }
            Ok(())
        }
        Some(Command::Bridges { client, model, json: as_json }) => {
            let (_, port, _) = listen_addr(cli);
            let cfg = load_config()?;
            let model = model
                .clone()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| default_model(&cfg));
            let ctx = BridgeContext {
                origin: format!("http://127.0.0.1:{port}"),
                model,
                auth_enabled: !cfg.api_keys.is_empty(),
            };
            let all = bridges(&ctx);
            match client {
                None => {
                    if *as_json {
                        print_json(&bridges_payload(&ctx));
                    } else {
                        println!("Client bridges (ulg bridges <client> to print its config):");
                        for b in &all {
                            println!(
                                "  {:<16} {}",
                                b.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                                b.get("name").and_then(|v| v.as_str()).unwrap_or("")
                            );
                        }
                    }
                    Ok(())
                }
                Some(id) => {
                    let Some(found) = all
                        .iter()
                        .find(|b| b.get("id").and_then(|v| v.as_str()) == Some(id.as_str()))
                    else {
                        return Err(format!(
                            "Unknown bridge \"{id}\". Available: {}",
                            all.iter()
                                .filter_map(|b| b.get("id").and_then(|v| v.as_str()))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    };
                    if *as_json {
                        print_json(found);
                    } else {
                        println!(
                            "# {} — paste into {}",
                            found.get("name").and_then(|v| v.as_str()).unwrap_or(id),
                            found.get("path").and_then(|v| v.as_str()).unwrap_or("")
                        );
                        println!("{}", found.get("content").and_then(|v| v.as_str()).unwrap_or(""));
                        if let Some(install) = found.get("install").and_then(|v| v.as_str()) {
                            if !install.is_empty() {
                                println!("# Install:\n{install}");
                            }
                        }
                        if let Some(notes) = found.get("notes").and_then(|v| v.as_array()) {
                            for note in notes {
                                if let Some(n) = note.as_str() {
                                    println!("# Note: {n}");
                                }
                            }
                        }
                    }
                    Ok(())
                }
            }
        }
        Some(Command::Connect { client, out, model }) => {
            let (_, port, _) = listen_addr(cli);
            let cfg = load_config()?;
            let model = model
                .clone()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| default_model(&cfg));
            let ctx = BridgeContext {
                origin: format!("http://127.0.0.1:{port}"),
                model,
                auth_enabled: !cfg.api_keys.is_empty(),
            };
            let all = bridges(&ctx);
            let Some(found) = all
                .iter()
                .find(|b| b.get("id").and_then(|v| v.as_str()) == Some(client.as_str()))
            else {
                return Err(format!(
                    "Unknown client \"{client}\". Available: {}",
                    all.iter()
                        .filter_map(|b| b.get("id").and_then(|v| v.as_str()))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            };
            let ext = match found.get("language").and_then(|v| v.as_str()).unwrap_or("txt") {
                "toml" => "toml",
                "json" => "json",
                "yaml" => "yaml",
                "bash" => "sh",
                "python" => "py",
                _ => "txt",
            };
            let path = out
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| gateway_home().join("connect").join(format!("{client}.{ext}")));
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let header = format!(
                "# Urmate Local Gateway — {} snippet\n# Paste into: {}\n",
                found.get("name").and_then(|v| v.as_str()).unwrap_or(client),
                found.get("path").and_then(|v| v.as_str()).unwrap_or("")
            );
            let content = found.get("content").and_then(|v| v.as_str()).unwrap_or("");
            std::fs::write(&path, format!("{header}{content}\n")).map_err(|e| e.to_string())?;
            println!("Wrote {} snippet: {}", client, path.display());
            println!("Target config: {}", found.get("path").and_then(|v| v.as_str()).unwrap_or("(see snippet)"));
            Ok(())
        }
        Some(Command::Combo { action }) => combo_action(action),
        Some(Command::Account { action }) => match action {
            AccountAction::List { json: as_json } => {
                let cfg = load_config()?;
                let connected: Vec<String> =
                    std::fs::read_to_string(gateway_home().join("oauth_tokens.json"))
                        .ok()
                        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                        .and_then(|v| v.as_object().map(|o| o.keys().cloned().collect()))
                        .unwrap_or_default();
                if *as_json {
                    print_json(&json!({
                        "accounts": cfg.providers.iter().map(|p| json!({
                            "provider": p.id, "name": p.name, "adapter": p.adapter,
                            "enabled": p.enabled, "models": p.models.len(),
                            "keyCount": p.resolved_keys().len(),
                        })).collect::<Vec<_>>(),
                        "oauth": cfg.oauth_providers.iter().map(|p| json!({
                            "id": p.id, "name": p.name,
                            "connected": connected.contains(&p.id),
                        })).collect::<Vec<_>>(),
                    }));
                } else {
                    for p in &cfg.providers {
                        println!(
                            "  {:<24} {:<12} {} key(s), {} models{}",
                            p.id,
                            p.adapter,
                            p.resolved_keys().len(),
                            p.models.len(),
                            if p.enabled { "" } else { " (disabled)" }
                        );
                    }
                    for p in &cfg.oauth_providers {
                        println!(
                            "  oauth:{:<18} {}",
                            p.id,
                            if connected.contains(&p.id) { "connected" } else { "not connected" }
                        );
                    }
                    if cfg.providers.is_empty() && cfg.oauth_providers.is_empty() {
                        println!("No accounts yet — add a provider (ulg provider add <preset>).");
                    }
                }
                Ok(())
            }
        },
        Some(Command::Alias { action }) => alias_action(action),
        Some(Command::Catalog { query, json: as_json }) => {
            let q = query.clone().unwrap_or_default().to_lowercase();
            let matches: Vec<_> = PRESETS
                .iter()
                .filter(|p| {
                    q.is_empty()
                        || p.id.to_lowercase().contains(&q)
                        || p.name.to_lowercase().contains(&q)
                        || p.adapter.contains(&q)
                })
                .collect();
            if *as_json {
                print_json(&json!({"presets": matches}));
            } else {
                println!("{} provider presets{}:", matches.len(), if q.is_empty() { "".into() } else { format!(" matching \"{q}\"") });
                for p in matches {
                    println!("  {:<24} {:<38} {:<12} {}", p.id, p.name, p.adapter, p.base_url);
                }
            }
            Ok(())
        }
        Some(Command::Profile { action }) => profile_action(action),
        Some(Command::Service { action }) => service_action(action, cli),
        Some(Command::Shim { action }) => shim_action(action),
        Some(Command::Update { json: as_json }) => update_check(*as_json).await,
        Some(Command::Uninstall { purge, yes }) => {
            let _ = service_action(&ServiceAction::Uninstall { no_activate: false }, cli);
            let _ = shim_action(&ShimAction::Uninstall);
            if *purge {
                if !yes {
                    return Err("--purge deletes ~/.urmate-gateway (config, usage, keys). Re-run with --purge --yes to confirm.".into());
                }
                let home = gateway_home();
                std::fs::remove_dir_all(&home).map_err(|e| e.to_string())?;
                println!("Removed {}", home.display());
            } else {
                println!("Config kept at {} (use --purge --yes to delete).", gateway_home().display());
            }
            println!("Uninstalled service + shim. The ulg binary itself was not deleted.");
            Ok(())
        }
        Some(Command::Capabilities { json: as_json }) => {
            let caps = capabilities_payload();
            if *as_json {
                print_json(&caps);
            } else {
                println!("Urmate Local Gateway v{}", caps["version"].as_str().unwrap_or(""));
                println!("Inbound : {}", caps["inbound"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default());
                println!("Adapters: {}", caps["adapters"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default());
                if let Some(features) = caps["features"].as_object() {
                    for (k, v) in features {
                        println!("  {k}: {v}");
                    }
                }
            }
            Ok(())
        }
        Some(Command::Doctor { json: as_json }) => doctor(cli, *as_json).await,
        Some(Command::Telemetry { action }) => telemetry_action(action),
        Some(Command::Lab { action }) => lab_action(action),
        Some(Command::Mcp) => mcp_stdio().await,
    }
}

async fn provider_action(action: &ProviderAction) -> Result<(), String> {
    match action {
        ProviderAction::List { json: as_json } => {
            let cfg = load_config()?;
            if *as_json {
                print_json(&json!({"providers": cfg.providers.iter().map(|p| p.public_json()).collect::<Vec<_>>()}));
            } else {
                for p in &cfg.providers {
                    println!("  {:<24} {:<12} {} ({} models{})", p.id, p.adapter, p.base_url, p.models.len(), if p.enabled { "" } else { ", disabled" });
                }
                if cfg.providers.is_empty() {
                    println!("No providers. Try: ulg provider add openai --api-key sk-…");
                }
            }
            Ok(())
        }
        ProviderAction::Add { name, adapter, base_url, api_key, models, id } => {
            let mut cfg = load_config()?;
            let preset = get_preset(name);
            let mut input = json!({"name": name});
            if let Some(preset) = preset {
                input = json!({
                    "id": preset.id, "name": preset.name, "adapter": preset.adapter,
                    "baseUrl": preset.base_url, "models": preset.models,
                    "presetId": preset.id, "envKey": preset.env_key,
                });
            }
            if let Some(v) = adapter { input["adapter"] = json!(v); }
            if let Some(v) = base_url { input["baseUrl"] = json!(v); }
            if let Some(v) = api_key { input["apiKey"] = json!(v); }
            if let Some(v) = id { input["id"] = json!(v); }
            if let Some(v) = models {
                input["models"] = json!(v.split(',').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect::<Vec<_>>());
            }
            let ids: std::collections::HashSet<String> =
                cfg.providers.iter().map(|p| p.id.clone()).collect();
            if let Some(want_id) = input.get("id").and_then(|v| v.as_str()) {
                if ids.contains(want_id) {
                    return Err(format!("Provider \"{want_id}\" already exists (ulg provider remove {want_id} first)"));
                }
            }
            let provider = normalize_provider(&input, Some(&ids))?;
            validate_base_url(&provider.base_url, provider.allow_local)?;
            println!(
                "Added provider {} ({} {}, {} models)",
                provider.id, provider.adapter, provider.base_url, provider.models.len()
            );
            cfg.providers.push(provider);
            save_config(&cfg)?;
            Ok(())
        }
        ProviderAction::Remove { id } => {
            let mut cfg = load_config()?;
            if !cfg.providers.iter().any(|p| &p.id == id) {
                return Err(format!("Provider \"{id}\" not found"));
            }
            cfg.providers.retain(|p| &p.id != id);
            if cfg.default_model.starts_with(&format!("{id}/")) {
                cfg.default_model = String::new();
            }
            save_config(&cfg)?;
            println!("Removed provider {id}");
            Ok(())
        }
        ProviderAction::Test { id, json: as_json } => {
            let cfg = load_config()?;
            let provider = cfg
                .providers
                .iter()
                .find(|p| &p.id == id)
                .cloned()
                .ok_or_else(|| format!("Provider \"{id}\" not found"))?;
            let client = reqwest::Client::new();
            let result = discover_models(&client, &provider, Duration::from_secs(15)).await;
            if *as_json {
                print_json(&result);
            } else if result["ok"].as_bool().unwrap_or(false) {
                println!(
                    "{}: ok ({} models, {}ms)",
                    id,
                    result["models"].as_array().map(|a| a.len()).unwrap_or(0),
                    result["latencyMs"].as_i64().unwrap_or(0)
                );
            } else {
                println!("{id}: failed — {}", result["error"].as_str().unwrap_or("unknown error"));
            }
            Ok(())
        }
    }
}

fn combo_action(action: &ComboAction) -> Result<(), String> {
    match action {
        ComboAction::List { json: as_json } => {
            let cfg = load_config()?;
            if *as_json {
                print_json(&json!({"combos": cfg.combos}));
            } else if cfg.combos.is_empty() {
                println!("No combos. Try: ulg combo add fast --target openai/gpt-4o-mini --target anthropic/claude-haiku-4-5");
            } else {
                for c in &cfg.combos {
                    println!(
                        "  combo/{:<20} {:<9} {}",
                        c.id,
                        c.strategy,
                        c.targets
                            .iter()
                            .map(|t| format!("{}:{}", t.model, t.weight))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
            }
            Ok(())
        }
        ComboAction::Add { id, targets, strategy, name } => {
            let mut cfg = load_config()?;
            if cfg.combos.iter().any(|c| &c.id == id) {
                return Err(format!("Combo \"{id}\" already exists"));
            }
            let parsed: Vec<ComboTarget> = targets
                .iter()
                .map(|t| {
                    // model:weight — only split when the tail is a number
                    // and the head still looks like provider/model.
                    if let Some((model, weight)) = t.rsplit_once(':') {
                        if let Ok(w) = weight.parse::<u32>() {
                            if model.contains('/') {
                                return ComboTarget { model: model.to_string(), weight: w.max(1) };
                            }
                        }
                    }
                    ComboTarget { model: t.clone(), weight: 1 }
                })
                .collect();
            let combo = Combo {
                id: id.clone(),
                name: name.clone().unwrap_or_else(|| id.clone()),
                targets: parsed,
                strategy: if strategy == "weighted" { "weighted".into() } else { "failover".into() },
                enabled: true,
            };
            println!("Added combo/{} ({}, {} targets)", combo.id, combo.strategy, combo.targets.len());
            cfg.combos.push(combo);
            save_config(&cfg)?;
            Ok(())
        }
        ComboAction::Remove { id } => {
            let mut cfg = load_config()?;
            if !cfg.combos.iter().any(|c| &c.id == id) {
                return Err(format!("Combo \"{id}\" not found"));
            }
            cfg.combos.retain(|c| &c.id != id);
            save_config(&cfg)?;
            println!("Removed combo/{id}");
            Ok(())
        }
    }
}

fn alias_action(action: &AliasAction) -> Result<(), String> {
    match action {
        AliasAction::List { json: as_json } => {
            let cfg = load_config()?;
            if *as_json {
                print_json(&json!({"aliases": cfg.aliases}));
            } else {
                for (alias, target) in &cfg.aliases {
                    println!("  {alias} -> {target}");
                }
                if cfg.aliases.is_empty() {
                    println!("No aliases. Try: ulg alias add fast openai/gpt-4o-mini");
                }
            }
            Ok(())
        }
        AliasAction::Add { alias, target } => {
            let mut cfg = load_config()?;
            cfg.aliases.insert(alias.clone(), target.clone());
            save_config(&cfg)?;
            println!("Alias {alias} -> {target}");
            Ok(())
        }
        AliasAction::Remove { alias } => {
            let mut cfg = load_config()?;
            if cfg.aliases.remove(alias).is_none() {
                return Err(format!("Alias \"{alias}\" not found"));
            }
            save_config(&cfg)?;
            println!("Removed alias {alias}");
            Ok(())
        }
    }
}

fn profile_action(action: &ProfileAction) -> Result<(), String> {
    match action {
        ProfileAction::List { json: as_json } => {
            let cfg = load_config()?;
            if *as_json {
                print_json(&json!({"profiles": cfg.profiles}));
            } else {
                for p in &cfg.profiles {
                    println!("  {:<20} {} (default: {})", p.id, p.name, p.default_model);
                }
                if cfg.profiles.is_empty() {
                    println!("No profiles. Try: ulg profile add work --default-model openai/gpt-4o");
                }
            }
            Ok(())
        }
        ProfileAction::Add { name, default_model } => {
            let mut cfg = load_config()?;
            let profile = Profile {
                id: urmate_gateway::util::slugify(name),
                name: name.clone(),
                default_model: default_model.clone().unwrap_or_default(),
                settings: Default::default(),
            };
            if cfg.profiles.iter().any(|p| p.id == profile.id) {
                return Err(format!("Profile \"{}\" already exists", profile.id));
            }
            println!("Added profile {}", profile.id);
            cfg.profiles.push(profile);
            save_config(&cfg)?;
            Ok(())
        }
        ProfileAction::Remove { id } => {
            let mut cfg = load_config()?;
            if !cfg.profiles.iter().any(|p| &p.id == id) {
                return Err(format!("Profile \"{id}\" not found"));
            }
            cfg.profiles.retain(|p| &p.id != id);
            save_config(&cfg)?;
            println!("Removed profile {id}");
            Ok(())
        }
        ProfileAction::Apply { id } => {
            let mut cfg = load_config()?;
            let profile = cfg
                .profiles
                .iter()
                .find(|p| &p.id == id)
                .cloned()
                .ok_or_else(|| format!("Profile \"{id}\" not found"))?;
            if !profile.default_model.is_empty() {
                cfg.default_model = profile.default_model.clone();
            }
            for (k, v) in &profile.settings {
                cfg.settings.extra.insert(k.clone(), v.clone());
            }
            save_config(&cfg)?;
            println!("Applied profile {id} (default model: {})", cfg.default_model);
            Ok(())
        }
    }
}

fn unit_path() -> PathBuf {
    home_dir().join(".config/systemd/user/urmate-gateway.service")
}

fn systemctl(args: &[&str]) {
    let _ = std::process::Command::new("systemctl")
        .arg("--user")
        .args(args)
        .status();
}

fn service_action(action: &ServiceAction, cli: &Cli) -> Result<(), String> {
    match action {
        ServiceAction::Install { no_activate } => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let (_, port, _) = listen_addr(cli);
            let unit = format!(
                "[Unit]\nDescription=Urmate Local Gateway\nAfter=network.target\n\n\
                 [Service]\nExecStart={} start --port {port}\nRestart=on-failure\nRestartSec=3\n\n\
                 [Install]\nWantedBy=default.target\n",
                exe.display()
            );
            let path = unit_path();
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, unit).map_err(|e| e.to_string())?;
            println!("Wrote {}", path.display());
            if !no_activate {
                systemctl(&["daemon-reload"]);
                systemctl(&["enable", "--now", "urmate-gateway.service"]);
                println!("Enabled + started urmate-gateway.service (systemctl --user status urmate-gateway)");
            }
            Ok(())
        }
        ServiceAction::Status { json: as_json } => {
            let path = unit_path();
            let installed = path.is_file();
            let active = std::process::Command::new("systemctl")
                .args(["--user", "is-active", "urmate-gateway.service"])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_else(|_| "unknown".into());
            if *as_json {
                print_json(&json!({"unit": path.display().to_string(), "installed": installed, "active": active}));
            } else {
                println!("Unit     : {} ({})", path.display(), if installed { "installed" } else { "not installed" });
                println!("Active   : {active}");
            }
            Ok(())
        }
        ServiceAction::Uninstall { no_activate } => {
            if !no_activate {
                systemctl(&["disable", "--now", "urmate-gateway.service"]);
            }
            let path = unit_path();
            if path.is_file() {
                std::fs::remove_file(&path).map_err(|e| e.to_string())?;
                println!("Removed {}", path.display());
            } else {
                println!("No systemd user unit installed");
            }
            if !no_activate {
                systemctl(&["daemon-reload"]);
            }
            Ok(())
        }
    }
}

fn shim_path() -> PathBuf {
    home_dir().join(".local/bin/ulg")
}

fn shim_action(action: &ShimAction) -> Result<(), String> {
    match action {
        ShimAction::Install => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let path = shim_path();
            if exe == path {
                println!("Already running from {} — no shim needed", path.display());
                return Ok(());
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(
                &path,
                format!("#!/bin/sh\n# Urmate Local Gateway shim (ulg shim uninstall removes this)\nexec \"{}\" \"$@\"\n", exe.display()),
            )
            .map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
            }
            println!("Installed shim {} -> {}", path.display(), exe.display());
            println!("Make sure ~/.local/bin is on your PATH.");
            Ok(())
        }
        ShimAction::Uninstall => {
            let path = shim_path();
            if path.is_file() {
                let content = std::fs::read_to_string(&path).unwrap_or_default();
                if content.contains("Urmate Local Gateway shim") {
                    std::fs::remove_file(&path).map_err(|e| e.to_string())?;
                    println!("Removed shim {}", path.display());
                } else {
                    println!("{} exists but is not our shim — left untouched", path.display());
                }
            } else {
                println!("No shim installed");
            }
            Ok(())
        }
    }
}

async fn update_check(as_json: bool) -> Result<(), String> {
    let current = env!("CARGO_PKG_VERSION");
    let client = reqwest::Client::builder()
        .user_agent("ulg-update-check")
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let resp = tokio::time::timeout(Duration::from_secs(10), client.get(&url).send())
        .await
        .map_err(|_| "update check timed out".to_string())?
        .map_err(|e| format!("update check failed: {e}"))?;
    let status = resp.status().as_u16();
    let data: Value = resp.json().await.unwrap_or(json!({}));
    if status == 404 {
        if as_json {
            print_json(&json!({"current": current, "latest": Value::Null, "updateAvailable": false,
                               "note": "no GitHub releases published yet"}));
        } else {
            println!("Current v{current}. No GitHub releases published yet for {REPO}.");
        }
        return Ok(());
    }
    if !(200..300).contains(&status) {
        return Err(format!("GitHub API returned HTTP {status}"));
    }
    let latest = data["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    let available = !latest.is_empty() && latest != current;
    if as_json {
        print_json(&json!({
            "current": current, "latest": latest, "updateAvailable": available,
            "releaseUrl": data["html_url"],
            "note": "Check-only: download the new build from the release page; ulg does not self-replace.",
        }));
    } else if available {
        println!("Update available: v{current} -> v{latest}");
        println!("Download: {}", data["html_url"].as_str().unwrap_or(""));
        println!("(Check-only — ulg does not self-replace its binary.)");
    } else {
        println!("Up to date (v{current}).");
    }
    Ok(())
}

async fn doctor(cli: &Cli, as_json: bool) -> Result<(), String> {
    let (_, port, url) = listen_addr(cli);
    let mut checks: Vec<Value> = Vec::new();
    let mut check = |name: &str, ok: bool, detail: String| {
        checks.push(json!({"name": name, "ok": ok, "detail": detail}));
    };
    let cfg = match load_config() {
        Ok(cfg) => {
            check("config", true, config_path().display().to_string());
            cfg
        }
        Err(e) => {
            check("config", false, e);
            Default::default()
        }
    };
    let enabled = cfg.providers.iter().filter(|p| p.enabled).count();
    check(
        "providers",
        enabled > 0,
        format!("{enabled} enabled / {} total", cfg.providers.len()),
    );
    for p in &cfg.providers {
        match validate_base_url(&p.base_url, p.allow_local) {
            Ok(()) => check(&format!("ssrf:{}", p.id), true, p.base_url.clone()),
            Err(e) => check(&format!("ssrf:{}", p.id), false, e),
        }
        check(
            &format!("key:{}", p.id),
            !p.resolved_keys().is_empty(),
            format!("{} key(s) resolvable", p.resolved_keys().len()),
        );
    }
    check("combos", true, format!("{} combo(s)", cfg.combos.len()));
    check(
        "auth",
        true,
        if cfg.api_keys.is_empty() {
            "gateway auth off (local only)".into()
        } else {
            format!("{} gateway key(s)", cfg.api_keys.len())
        },
    );
    check(
        "admin-auth",
        true,
        if cfg.admin_keys.is_empty() {
            "admin API open locally (set adminKeys to lock it)".into()
        } else {
            format!("{} admin key(s)", cfg.admin_keys.len())
        },
    );
    let health = http_get_json(&format!("http://127.0.0.1:{port}/healthz")).await;
    check(
        "server",
        health.is_some(),
        health
            .as_ref()
            .map(|_| format!("running at {url}"))
            .unwrap_or_else(|| format!("not running on port {port} (ulg start)")),
    );
    let ready = http_get_json(&format!("http://127.0.0.1:{port}/readyz")).await;
    check(
        "ready",
        ready.as_ref().map(|(s, _)| *s == 200).unwrap_or(false),
        ready
            .map(|(s, _)| format!("HTTP {s}"))
            .unwrap_or_else(|| "unreachable".into()),
    );
    let all_ok = checks.iter().all(|c| c["ok"].as_bool().unwrap_or(false));
    if as_json {
        print_json(&json!({"ok": all_ok, "checks": checks}));
    } else {
        for c in &checks {
            println!(
                "  [{}] {:<18} {}",
                if c["ok"].as_bool().unwrap_or(false) { "ok" } else { "!!" },
                c["name"].as_str().unwrap_or(""),
                c["detail"].as_str().unwrap_or("")
            );
        }
        println!("{}", if all_ok { "All checks passed." } else { "Some checks need attention (see !! above)." });
    }
    Ok(())
}

fn telemetry_action(action: &TelemetryAction) -> Result<(), String> {
    match action {
        TelemetryAction::On | TelemetryAction::Off => {
            let enabled = matches!(action, TelemetryAction::On);
            let mut cfg = load_config()?;
            cfg.telemetry.insert("enabled".into(), json!(enabled));
            cfg.telemetry.insert("consent".into(), json!(enabled));
            save_config(&cfg)?;
            println!(
                "Telemetry consent {} (nothing is sent anywhere by this build; preference only).",
                if enabled { "on" } else { "off" }
            );
            Ok(())
        }
        TelemetryAction::Status { json: as_json } => {
            let cfg = load_config()?;
            let enabled = cfg.telemetry.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
            if *as_json {
                print_json(&json!({"enabled": enabled, "consent": enabled}));
            } else {
                println!("Telemetry: {}", if enabled { "on (consent recorded)" } else { "off" });
            }
            Ok(())
        }
    }
}

fn lab_action(action: &LabAction) -> Result<(), String> {
    match action {
        LabAction::Status { json: as_json } => {
            let cfg = load_config()?;
            if *as_json {
                print_json(&json!({"lab": cfg.lab}));
            } else if cfg.lab.is_empty() {
                println!("No lab flags set. Try: ulg lab enable websocketResponses");
            } else {
                for (k, v) in &cfg.lab {
                    println!("  {k}: {v}");
                }
            }
            Ok(())
        }
        LabAction::Enable { flag } | LabAction::Disable { flag } => {
            let enabled = matches!(action, LabAction::Enable { .. });
            let mut cfg = load_config()?;
            cfg.lab.insert(flag.clone(), json!(enabled));
            save_config(&cfg)?;
            println!("Lab flag {flag}: {}", if enabled { "enabled" } else { "disabled" });
            Ok(())
        }
    }
}

// ---------- MCP stdio (JSON-RPC) ----------

async fn mcp_stdio() -> Result<(), String> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let id = request.get("id").cloned();
        let method = request.get("method").and_then(|v| v.as_str()).unwrap_or("");
        if id.is_none() {
            continue; // notification
        }
        let result = mcp_dispatch(method, request.get("params").cloned().unwrap_or(json!({}))).await;
        let response = match result {
            Ok(value) => json!({"jsonrpc": "2.0", "id": id, "result": value}),
            Err((code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        };
        writeln!(stdout, "{response}").map_err(|e| e.to_string())?;
        stdout.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn mcp_dispatch(method: &str, params: Value) -> Result<Value, (i64, String)> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2024-11-05")),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "urmate-local-gateway", "version": env!("CARGO_PKG_VERSION")},
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": [
            {"name": "status", "description": "Gateway status: providers, models, default model, auth",
             "inputSchema": {"type": "object", "properties": {}}},
            {"name": "models", "description": "List routable models (provider/model and combo/<id>)",
             "inputSchema": {"type": "object", "properties": {}}},
            {"name": "chat", "description": "Chat with a model through the gateway",
             "inputSchema": {"type": "object", "properties": {
                 "model": {"type": "string", "description": "provider/model or combo/<id> (default: configured default)"},
                 "prompt": {"type": "string"},
                 "system": {"type": "string"}
             }, "required": ["prompt"]}},
        ]})),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let text = mcp_tool(name, &args).await?;
            Ok(json!({"content": [{"type": "text", "text": text}], "isError": false}))
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    }
}

async fn mcp_tool(name: &str, args: &Value) -> Result<String, (i64, String)> {
    let cfg = load_config().map_err(|e| (-32000, e))?;
    match name {
        "status" => Ok(json!({
            "name": "Urmate Local Gateway",
            "version": env!("CARGO_PKG_VERSION"),
            "providers": cfg.providers.len(),
            "enabledProviders": cfg.providers.iter().filter(|p| p.enabled).count(),
            "models": aggregate_models(&cfg, true).len(),
            "combos": cfg.combos.len(),
            "defaultModel": cfg.default_model,
            "authEnabled": !cfg.api_keys.is_empty(),
            "port": cfg.settings.port,
        })
        .to_string()),
        "models" => Ok(json!({"models": aggregate_models(&cfg, true)}).to_string()),
        "chat" => {
            let prompt = args.get("prompt").and_then(|v| v.as_str()).unwrap_or("");
            if prompt.is_empty() {
                return Err((-32602, "chat tool needs a prompt".into()));
            }
            let requested = args.get("model").and_then(|v| v.as_str()).unwrap_or("");
            let (provider, model, display) =
                resolve_route(&cfg, requested).map_err(|e| (-32000, e.message))?;
            let mut messages = Vec::new();
            if let Some(system) = args.get("system").and_then(|v| v.as_str()) {
                messages.push(json!({"role": "system", "content": system}));
            }
            messages.push(json!({"role": "user", "content": prompt}));
            let body = json!({"model": display, "messages": messages});
            let canonical = parse_client_request(ClientFormat::Chat, &body);
            let client = reqwest::Client::new();
            let data = call_upstream(&client, &provider, &canonical, &model)
                .await
                .map_err(|e| (-32000, e.message))?;
            let parsed = parse_upstream_response(&provider.adapter, &data, &model);
            Ok(parsed.text)
        }
        _ => Err((-32602, format!("unknown tool: {name}"))),
    }
}
