//! ulg — Urmate Local Gateway CLI.
//! Commands: start | gui | init | status | providers | models | bridges
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use clap::{Parser, Subcommand};
use serde_json::json;
use std::time::Duration;
use urmate_gateway::bridges::{bridges, bridges_payload, BridgeContext};
use urmate_gateway::config::{config_path, init_config, load_config};
use urmate_gateway::presets::PRESETS;
use urmate_gateway::server::{aggregate_models, serve, AppState};

#[derive(Parser)]
#[command(
    name = "ulg",
    version,
    about = "Urmate Local Gateway — local AI provider gateway (OpenAI Chat / Responses / Anthropic Messages) with dashboard. By Gaurav Kumar Yadav (urmate.tech).",
    long_about = "Urmate Local Gateway — by Gaurav Kumar Yadav (urmate.tech)\n\n\
        Serves POST /v1/chat/completions, POST /v1/responses, POST /v1/messages and\n\
        GET /v1/models on 127.0.0.1:20200, routing \"provider/model\" to any of 60+\n\
        provider presets with cross-format translation and tool-call passthrough.\n\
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
    Status,
    /// List configured providers (or all presets with --presets)
    Providers {
        /// List the built-in provider presets instead
        #[arg(long)]
        presets: bool,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// List models from configured providers (provider/model)
    Models {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Print client bridge config (codex, claude-code, cursor, cline, opencode, …)
    Bridges {
        /// Client id, e.g. codex (omit to list all)
        client: Option<String>,
        /// Model to embed as provider/model (default: configured default/first model)
        #[arg(long)]
        model: Option<String>,
        /// Print JSON
        #[arg(long)]
        json: bool,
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
        Some(Command::Status) => {
            let (_, port, url) = listen_addr(cli);
            let cfg = load_config()?;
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
            let client = reqwest::Client::new();
            let health = tokio::time::timeout(
                Duration::from_secs(2),
                client.get(format!("http://127.0.0.1:{port}/healthz")).send(),
            )
            .await;
            match health {
                Ok(Ok(resp)) => {
                    let data: serde_json::Value =
                        resp.json().await.unwrap_or_else(|_| json!({}));
                    println!(
                        "Server    : running at {url} (v{}, uptime {}s, {} models)",
                        data.get("version").and_then(|v| v.as_str()).unwrap_or("?"),
                        data.get("uptimeSeconds").and_then(|v| v.as_u64()).unwrap_or(0),
                        data.get("models").and_then(|v| v.as_u64()).unwrap_or(0),
                    );
                }
                _ => println!(
                    "Server    : not running (start it with \"ulg start\", dashboard would be {url})"
                ),
            }
            Ok(())
        }
        Some(Command::Providers { presets, json: as_json }) => {
            if *presets {
                if *as_json {
                    println!("{}", serde_json::to_string_pretty(&json!({"presets": PRESETS})).unwrap());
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
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "providers": cfg.providers.iter().map(|p| p.public_json()).collect::<Vec<_>>()
                    }))
                    .unwrap()
                );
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
        Some(Command::Models { json: as_json }) => {
            let cfg = load_config()?;
            let models = aggregate_models(&cfg, false);
            if *as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({"models": models})).unwrap()
                );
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
                .unwrap_or_else(|| {
                    if !cfg.default_model.is_empty() {
                        cfg.default_model.clone()
                    } else {
                        cfg.providers
                            .iter()
                            .filter(|p| p.enabled)
                            .find_map(|p| p.models.first().map(|m| format!("{}/{}", p.id, m)))
                            .unwrap_or_else(|| "openai/gpt-4o-mini".to_string())
                    }
                });
            let ctx = BridgeContext {
                origin: format!("http://127.0.0.1:{port}"),
                model,
                auth_enabled: !cfg.api_keys.is_empty(),
            };
            let all = bridges(&ctx);
            match client {
                None => {
                    if *as_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&bridges_payload(&ctx)).unwrap()
                        );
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
                        println!("{}", serde_json::to_string_pretty(found).unwrap());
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
    }
}
