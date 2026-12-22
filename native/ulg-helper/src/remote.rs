//! Remote-workspace helper: jailed file access (+ optional allowlisted
//! exec) over line-delimited JSON-RPC on TCP.
//! MIT (c) Gaurav Kumar Yadav, urmate.tech
//!
//! Security model:
//! - Binds loopback by default; a non-loopback bind requires an explicit
//!   flag *and* a bearer token.
//! - Every request must carry the token (`"token"` field) when one is set;
//!   the server refuses to start non-loopback without one.
//! - All paths are jailed under `--root`: canonicalization + prefix check,
//!   `..` escapes and symlink escapes are rejected.
//! - `exec` is off unless `--allow-exec` names the exact programs allowed,
//!   and runs through the scrubbed-env child runner.

use crate::json::{parse, Value};
use crate::runner::{run, RunSpec};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

pub const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct RemoteConfig {
    pub root: PathBuf,
    pub token: Option<String>,
    pub allow_exec: Vec<String>,
}

impl RemoteConfig {
    pub fn new(root: PathBuf) -> Result<Self, String> {
        let root = root
            .canonicalize()
            .map_err(|e| format!("workspace root {}: {e}", root.display()))?;
        Ok(RemoteConfig { root, token: None, allow_exec: Vec::new() })
    }
}

/// Resolve `rel` inside the jail. Rejects absolute paths, `..` escapes and
/// symlink escapes (for paths that exist; for new files the parent chain
/// is canonicalized and checked).
pub fn jail_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err(format!("absolute paths are not allowed: {rel}"));
    }
    let mut joined = root.to_path_buf();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(c) => joined.push(c),
            Component::CurDir => {}
            Component::ParentDir => {
                if !joined.pop() || !joined.starts_with(root) {
                    return Err(format!("path escapes workspace: {rel}"));
                }
            }
            _ => return Err(format!("invalid path: {rel}")),
        }
    }
    if !joined.starts_with(root) {
        return Err(format!("path escapes workspace: {rel}"));
    }
    // Symlink check: canonicalize the deepest existing ancestor.
    let mut ancestor = joined.as_path();
    loop {
        match ancestor.canonicalize() {
            Ok(canon) => {
                if !canon.starts_with(root) {
                    return Err(format!("path escapes workspace via symlink: {rel}"));
                }
                break;
            }
            Err(_) => match ancestor.parent() {
                Some(p) => ancestor = p,
                None => break,
            },
        }
    }
    Ok(joined)
}

fn rpc_error(id: &Value, code: i64, message: &str) -> String {
    Value::obj(vec![
        ("jsonrpc", Value::s("2.0")),
        ("id", id.clone()),
        (
            "error",
            Value::obj(vec![
                ("code", Value::Num(code as f64)),
                ("message", Value::s(message)),
            ]),
        ),
    ])
    .to_string_compact()
}

fn rpc_result(id: &Value, result: Value) -> String {
    Value::obj(vec![
        ("jsonrpc", Value::s("2.0")),
        ("id", id.clone()),
        ("result", result),
    ])
    .to_string_compact()
}

/// Handle one JSON-RPC request line against the workspace. Pure with
/// respect to the network, so it is unit-testable.
pub fn handle_request(cfg: &RemoteConfig, line: &str) -> String {
    let msg = match parse(line.trim()) {
        Ok(v) => v,
        Err(e) => return rpc_error(&Value::Null, -32700, &format!("parse error: {e}")),
    };
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    if let Some(expected) = &cfg.token {
        let provided = msg.get("token").and_then(Value::as_str).unwrap_or("");
        if !constant_time_eq(provided.as_bytes(), expected.as_bytes()) {
            return rpc_error(&id, -32001, "unauthorized: bad or missing token");
        }
    }
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let path_param = |params: &Value| -> Result<PathBuf, String> {
        let rel = params
            .get("path")
            .and_then(Value::as_str)
            .ok_or("missing params.path")?;
        jail_path(&cfg.root, rel)
    };

    let result: Result<Value, String> = (|| match method {
        "ping" => Ok(Value::obj(vec![
            ("ok", Value::Bool(true)),
            ("root", Value::s(cfg.root.display().to_string())),
        ])),
        "fs.list" => {
            let dir = path_param(&params)?;
            let mut entries = Vec::new();
            for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let meta = entry.metadata().ok();
                entries.push(Value::obj(vec![
                    ("name", Value::s(entry.file_name().to_string_lossy().into_owned())),
                    ("isDir", Value::Bool(meta.as_ref().map(|m| m.is_dir()).unwrap_or(false))),
                    (
                        "size",
                        Value::Num(meta.as_ref().map(|m| m.len() as f64).unwrap_or(0.0)),
                    ),
                ]));
            }
            entries.sort_by(|a, b| {
                a.get("name").and_then(Value::as_str).cmp(&b.get("name").and_then(Value::as_str))
            });
            Ok(Value::obj(vec![("entries", Value::Arr(entries))]))
        }
        "fs.read" => {
            let file = path_param(&params)?;
            let meta = std::fs::metadata(&file).map_err(|e| e.to_string())?;
            if meta.len() > MAX_READ_BYTES {
                return Err(format!("file too large ({} bytes, cap {MAX_READ_BYTES})", meta.len()));
            }
            let content = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
            Ok(Value::obj(vec![
                ("content", Value::s(content)),
                ("size", Value::Num(meta.len() as f64)),
            ]))
        }
        "fs.write" => {
            let file = path_param(&params)?;
            let content = params
                .get("content")
                .and_then(Value::as_str)
                .ok_or("missing params.content")?;
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                // Re-check the jail after creating parents (symlink race guard).
                let canon = parent.canonicalize().map_err(|e| e.to_string())?;
                if !canon.starts_with(&cfg.root) {
                    return Err("path escapes workspace".into());
                }
            }
            std::fs::write(&file, content).map_err(|e| e.to_string())?;
            Ok(Value::obj(vec![("bytesWritten", Value::Num(content.len() as f64))]))
        }
        "fs.stat" => {
            let p = path_param(&params)?;
            let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
            Ok(Value::obj(vec![
                ("isDir", Value::Bool(meta.is_dir())),
                ("size", Value::Num(meta.len() as f64)),
            ]))
        }
        "exec" => {
            let program = params
                .get("program")
                .and_then(Value::as_str)
                .ok_or("missing params.program")?;
            let program_name = Path::new(program)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| program.to_string());
            if !cfg.allow_exec.iter().any(|a| a == &program_name || a == program) {
                return Err(format!(
                    "exec not allowed for '{program_name}' (server --allow-exec list: {:?})",
                    cfg.allow_exec
                ));
            }
            let args: Vec<String> = params
                .get("args")
                .and_then(Value::as_arr)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let timeout_ms = params
                .get("timeoutMs")
                .and_then(Value::as_f64)
                .unwrap_or(60_000.0)
                .clamp(100.0, 600_000.0) as u64;
            let r = run(&RunSpec {
                program: program.to_string(),
                args,
                cwd: Some(cfg.root.display().to_string()),
                timeout: Duration::from_millis(timeout_ms),
                ..Default::default()
            })?;
            Ok(Value::obj(vec![
                (
                    "exitCode",
                    r.exit_code.map(|c| Value::Num(c as f64)).unwrap_or(Value::Null),
                ),
                ("timedOut", Value::Bool(r.timed_out)),
                ("stdout", Value::s(r.stdout)),
                ("stderr", Value::s(r.stderr)),
            ]))
        }
        other => Err(format!("method not found: {other}")),
    })();

    match result {
        Ok(v) => rpc_result(&id, v),
        Err(e) => rpc_error(&id, -32000, &e),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// Serve forever (one thread per connection, line-delimited JSON-RPC).
pub fn serve(cfg: RemoteConfig, bind: &str, allow_non_loopback: bool) -> Result<(), String> {
    if !crate::is_loopback_addr(bind) {
        if !allow_non_loopback {
            return Err(format!(
                "refusing non-loopback bind {bind} without --allow-non-loopback"
            ));
        }
        if cfg.token.is_none() {
            return Err("non-loopback bind requires a token (--token-env / --token-file)".into());
        }
    }
    let listener = TcpListener::bind(bind).map_err(|e| format!("bind {bind}: {e}"))?;
    eprintln!(
        "ulg-helper remote: serving {} on {bind} (exec allowlist: {:?})",
        cfg.root.display(),
        cfg.allow_exec
    );
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let cfg = cfg.clone();
                std::thread::spawn(move || handle_connection(cfg, stream));
            }
            Err(e) => eprintln!("ulg-helper remote: accept error: {e}"),
        }
    }
    Ok(())
}

fn handle_connection(cfg: RemoteConfig, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(300)));
    let Ok(mut writer) = stream.try_clone() else { return };
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let response = handle_request(&cfg, &line);
        if writeln!(writer, "{response}").is_err() {
            break;
        }
        let _ = writer.flush();
    }
}

/// Client side: send one request, return the parsed response.
pub fn call(addr: &str, token: Option<&str>, method: &str, params: Value) -> Result<Value, String> {
    let mut stream = TcpStream::connect(addr).map_err(|e| format!("connect {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let mut pairs = vec![
        ("jsonrpc", Value::s("2.0")),
        ("id", Value::Num(1.0)),
        ("method", Value::s(method)),
        ("params", params),
    ];
    if let Some(t) = token {
        pairs.push(("token", Value::s(t)));
    }
    let req = Value::obj(pairs).to_string_compact();
    writeln!(stream, "{req}").map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    parse(line.trim()).map_err(|e| format!("bad response: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ulg-helper-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn jail_rejects_escapes() {
        let root = temp_root("jail");
        let cfg = RemoteConfig::new(root.clone()).unwrap();
        assert!(jail_path(&cfg.root, "a/b.txt").is_ok());
        assert!(jail_path(&cfg.root, "../outside.txt").is_err());
        assert!(jail_path(&cfg.root, "a/../../outside.txt").is_err());
        assert!(jail_path(&cfg.root, "/etc/passwd").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn jail_rejects_symlink_escape() {
        let root = temp_root("symlink");
        std::os::unix::fs::symlink("/etc", root.join("escape")).unwrap();
        let cfg = RemoteConfig::new(root.clone()).unwrap();
        assert!(jail_path(&cfg.root, "escape/passwd").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn write_read_list_roundtrip_and_token() {
        let root = temp_root("roundtrip");
        let mut cfg = RemoteConfig::new(root.clone()).unwrap();
        cfg.token = Some("s3cret".into());

        let denied = handle_request(
            &cfg,
            r#"{"jsonrpc":"2.0","id":1,"method":"fs.list","params":{"path":"."}}"#,
        );
        assert!(parse(&denied).unwrap().get("error").is_some());

        let write = handle_request(
            &cfg,
            r#"{"jsonrpc":"2.0","id":2,"token":"s3cret","method":"fs.write","params":{"path":"sub/note.txt","content":"hello"}}"#,
        );
        assert!(parse(&write).unwrap().get("result").is_some(), "{write}");

        let read = handle_request(
            &cfg,
            r#"{"jsonrpc":"2.0","id":3,"token":"s3cret","method":"fs.read","params":{"path":"sub/note.txt"}}"#,
        );
        let v = parse(&read).unwrap();
        assert_eq!(
            v.get("result").unwrap().get("content").unwrap().as_str(),
            Some("hello")
        );

        let escape = handle_request(
            &cfg,
            r#"{"jsonrpc":"2.0","id":4,"token":"s3cret","method":"fs.read","params":{"path":"../x"}}"#,
        );
        assert!(parse(&escape).unwrap().get("error").is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn exec_requires_allowlist() {
        let root = temp_root("exec");
        let cfg = RemoteConfig::new(root.clone()).unwrap();
        let out = handle_request(
            &cfg,
            r#"{"jsonrpc":"2.0","id":1,"method":"exec","params":{"program":"echo","args":["hi"]}}"#,
        );
        assert!(parse(&out).unwrap().get("error").is_some(), "{out}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
