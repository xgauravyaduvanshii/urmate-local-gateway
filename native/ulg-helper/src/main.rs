// ulg-helper — native helper for Urmate Local Gateway.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Subcommands:
//   ping [--base URL]                      probe the gateway /healthz
//   acp [--base URL] [--model M]           ACP host (JSON-RPC over stdio)
//   run [opts] -- <program> [args...]      sandboxed child runner (JSON out)
//   remote serve --root DIR [opts]         remote-workspace server
//   remote call --addr A --method M [...]  remote-workspace client
//   verify [--base URL] [--model M]        end-to-end gateway verifier
//
// Secrets are only ever taken from environment variables named by the
// caller (--api-key-env / --token-env), never from argv or config files.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;
use ulg_helper::acp::{gateway_completer, AcpConfig, AcpHost};
use ulg_helper::http::{get, Url};
use ulg_helper::json::{parse, Value};
use ulg_helper::remote::{call, serve, RemoteConfig};
use ulg_helper::runner::{run, RunSpec};
use ulg_helper::verify::{verify, VerifyOptions};

const USAGE: &str = "\
ulg-helper — native helper for Urmate Local Gateway (MIT, Gaurav Kumar Yadav, urmate.tech)

USAGE:
  ulg-helper ping [--base http://127.0.0.1:20200]
  ulg-helper acp [--base URL] [--model provider/model] [--api-key-env VAR]
  ulg-helper run [--timeout-ms N] [--cwd DIR] [--env K=V]... [--max-output-bytes N]
                 [--stdin-file FILE] -- <program> [args...]
  ulg-helper remote serve --root DIR [--bind 127.0.0.1:20201]
                 [--token-env VAR | --token-file FILE]
                 [--allow-exec prog]... [--allow-non-loopback]
  ulg-helper remote call --addr 127.0.0.1:20201 --method fs.list
                 [--params '{...}'] [--token-env VAR]
  ulg-helper verify [--base URL] [--model provider/model] [--api-key-env VAR] [--json]
  ulg-helper --version | --help
";

struct Args {
    rest: Vec<String>,
}

impl Args {
    fn new(rest: Vec<String>) -> Self {
        Args { rest }
    }
    fn flag(&mut self, name: &str) -> Option<String> {
        let pos = self.rest.iter().position(|a| a == name)?;
        if pos + 1 < self.rest.len() {
            let v = self.rest[pos + 1].clone();
            self.rest.drain(pos..=pos + 1);
            Some(v)
        } else {
            self.rest.remove(pos);
            None
        }
    }
    fn flags(&mut self, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(v) = self.flag(name) {
            out.push(v);
        }
        out
    }
    fn switch(&mut self, name: &str) -> bool {
        if let Some(pos) = self.rest.iter().position(|a| a == name) {
            self.rest.remove(pos);
            true
        } else {
            false
        }
    }
}

fn base_url(args: &mut Args) -> Result<Url, String> {
    let raw = args
        .flag("--base")
        .unwrap_or_else(|| format!("http://{}", ulg_helper::GATEWAY_ADDR));
    let url = Url::parse(&raw)?;
    if !ulg_helper::is_loopback_addr(&url.authority()) {
        return Err(format!(
            "refusing non-loopback gateway base {raw} (helper is loopback-only)"
        ));
    }
    Ok(url)
}

fn secret_from_env(args: &mut Args, flag: &str) -> Option<String> {
    args.flag(flag).and_then(|var| std::env::var(var).ok())
}

fn cmd_ping(mut args: Args) -> Result<i32, String> {
    let base = base_url(&mut args)?;
    match get(&base.join("/healthz"), Duration::from_secs(3)) {
        Ok(r) if r.status == 200 => {
            let v = parse(&r.body).unwrap_or(Value::Null);
            println!(
                "gateway ok: {} {} at http://{}",
                v.get("name").and_then(Value::as_str).unwrap_or("?"),
                v.get("version").and_then(Value::as_str).unwrap_or("?"),
                base.authority()
            );
            Ok(0)
        }
        Ok(r) => {
            eprintln!("gateway at http://{} returned HTTP {}", base.authority(), r.status);
            Ok(1)
        }
        Err(e) => {
            eprintln!("gateway not reachable at http://{}: {e}", base.authority());
            Ok(1)
        }
    }
}

fn cmd_acp(mut args: Args) -> Result<i32, String> {
    let base = base_url(&mut args)?;
    let model = args.flag("--model").unwrap_or_else(|| "default".into());
    let api_key = secret_from_env(&mut args, "--api-key-env");
    let mut host = AcpHost::new(
        AcpConfig { model, ..Default::default() },
        gateway_completer(base, api_key),
    );
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        for response in host.handle_line(&line) {
            writeln!(out, "{response}").map_err(|e| e.to_string())?;
        }
        out.flush().map_err(|e| e.to_string())?;
    }
    Ok(0)
}

fn cmd_run(mut args: Args) -> Result<i32, String> {
    let timeout_ms: u64 = args
        .flag("--timeout-ms")
        .map(|v| v.parse().map_err(|_| format!("bad --timeout-ms {v}")))
        .transpose()?
        .unwrap_or(120_000);
    let cwd = args.flag("--cwd");
    let max_output: usize = args
        .flag("--max-output-bytes")
        .map(|v| v.parse().map_err(|_| format!("bad --max-output-bytes {v}")))
        .transpose()?
        .unwrap_or(1024 * 1024);
    let stdin_data = match args.flag("--stdin-file") {
        Some(f) => Some(std::fs::read(&f).map_err(|e| format!("read {f}: {e}"))?),
        None => None,
    };
    let mut extra_env = Vec::new();
    for kv in args.flags("--env") {
        let (k, v) = kv
            .split_once('=')
            .ok_or_else(|| format!("--env expects K=V, got {kv}"))?;
        extra_env.push((k.to_string(), v.to_string()));
    }
    // Everything after `--` is the command; without `--`, the remainder is.
    let command: Vec<String> = match args.rest.iter().position(|a| a == "--") {
        Some(pos) => args.rest[pos + 1..].to_vec(),
        None => args.rest.clone(),
    };
    let (program, cmd_args) = command
        .split_first()
        .ok_or("run: no program given (expected `run [opts] -- <program> [args...]`)")?;
    let result = run(&RunSpec {
        program: program.clone(),
        args: cmd_args.to_vec(),
        cwd,
        extra_env,
        stdin_data,
        timeout: Duration::from_millis(timeout_ms),
        max_output_bytes: max_output,
    })?;
    let json = Value::obj(vec![
        (
            "exitCode",
            result.exit_code.map(|c| Value::Num(c as f64)).unwrap_or(Value::Null),
        ),
        ("timedOut", Value::Bool(result.timed_out)),
        ("stdout", Value::s(result.stdout)),
        ("stderr", Value::s(result.stderr)),
        ("stdoutTruncated", Value::Bool(result.stdout_truncated)),
        ("stderrTruncated", Value::Bool(result.stderr_truncated)),
        ("durationMs", Value::Num(result.duration_ms as f64)),
    ]);
    println!("{}", json.to_string_compact());
    Ok(result.exit_code.unwrap_or(124))
}

fn cmd_remote(mut args: Args) -> Result<i32, String> {
    let sub = args.rest.first().cloned().unwrap_or_default();
    args.rest.drain(..1.min(args.rest.len()));
    match sub.as_str() {
        "serve" => {
            let root = args
                .flag("--root")
                .ok_or("remote serve requires --root DIR")?;
            let bind = args.flag("--bind").unwrap_or_else(|| "127.0.0.1:20201".into());
            let allow_non_loopback = args.switch("--allow-non-loopback");
            let mut cfg = RemoteConfig::new(PathBuf::from(root))?;
            cfg.allow_exec = args.flags("--allow-exec");
            cfg.token = match (args.flag("--token-env"), args.flag("--token-file")) {
                (Some(var), _) => Some(
                    std::env::var(&var)
                        .map_err(|_| format!("token env var {var} is not set"))?,
                ),
                (None, Some(file)) => Some(
                    std::fs::read_to_string(&file)
                        .map_err(|e| format!("read token file {file}: {e}"))?
                        .trim()
                        .to_string(),
                ),
                (None, None) => None,
            };
            serve(cfg, &bind, allow_non_loopback)?;
            Ok(0)
        }
        "call" => {
            let addr = args.flag("--addr").unwrap_or_else(|| "127.0.0.1:20201".into());
            let method = args.flag("--method").ok_or("remote call requires --method")?;
            let params = match args.flag("--params") {
                Some(raw) => parse(&raw).map_err(|e| format!("bad --params JSON: {e}"))?,
                None => Value::obj(vec![]),
            };
            let token = secret_from_env(&mut args, "--token-env");
            let resp = call(&addr, token.as_deref(), &method, params)?;
            println!("{}", resp.to_string_compact());
            Ok(if resp.get("error").is_some() { 1 } else { 0 })
        }
        _ => Err("usage: ulg-helper remote <serve|call> [opts]".into()),
    }
}

fn cmd_verify(mut args: Args) -> Result<i32, String> {
    let base = base_url(&mut args)?;
    let model = args.flag("--model");
    let api_key = secret_from_env(&mut args, "--api-key-env");
    let as_json = args.switch("--json");
    let report = verify(&VerifyOptions { base, model, api_key, ..Default::default() });
    if as_json {
        println!("{}", report.to_json().to_string_compact());
    } else {
        println!("Verifying gateway at {}", report.base);
        for check in &report.checks {
            println!(
                "  [{}] {:<18} {} ({} ms)",
                if check.ok { "ok" } else { "FAIL" },
                check.name,
                check.detail,
                check.duration_ms
            );
        }
        println!("{}", if report.all_ok() { "All checks passed." } else { "Some checks FAILED." });
    }
    Ok(if report.all_ok() { 0 } else { 1 })
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, rest) = match argv.split_first() {
        Some((c, r)) => (c.clone(), r.to_vec()),
        None => {
            eprint!("{USAGE}");
            std::process::exit(2);
        }
    };
    let result = match cmd.as_str() {
        "--version" | "-V" | "version" => {
            println!("ulg-helper {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        "--help" | "-h" | "help" => {
            print!("{USAGE}");
            Ok(0)
        }
        "ping" => cmd_ping(Args::new(rest)),
        "acp" => cmd_acp(Args::new(rest)),
        "run" => cmd_run(Args::new(rest)),
        "remote" => cmd_remote(Args::new(rest)),
        "verify" => cmd_verify(Args::new(rest)),
        other => Err(format!("unknown subcommand: {other}\n\n{USAGE}")),
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("ulg-helper: {e}");
            std::process::exit(2);
        }
    }
}
