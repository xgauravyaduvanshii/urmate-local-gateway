//! Sandboxed child-process runner.
//! MIT (c) Gaurav Kumar Yadav, urmate.tech
//!
//! Runs one command with a scrubbed environment (only a small allowlist
//! plus explicitly passed variables), a hard timeout, and capped output
//! capture. The gateway uses this when a tool/agent command must not
//! inherit provider keys or the gateway's own environment.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Environment variables a child may inherit by default. Everything else
/// (API keys, tokens, gateway config) is stripped unless the caller
/// passes it explicitly via `extra_env`.
pub const ENV_ALLOWLIST: &[&str] = &[
    "PATH", "HOME", "LANG", "LC_ALL", "TERM", "TMPDIR", "TEMP", "TMP", "USER", "LOGNAME",
    "SystemRoot", "WINDIR", "COMSPEC", "PATHEXT", "USERPROFILE", "APPDATA", "LOCALAPPDATA",
];

#[derive(Debug, Clone)]
pub struct RunSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub extra_env: Vec<(String, String)>,
    pub stdin_data: Option<Vec<u8>>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

impl Default for RunSpec {
    fn default() -> Self {
        RunSpec {
            program: String::new(),
            args: Vec::new(),
            cwd: None,
            extra_env: Vec::new(),
            stdin_data: None,
            timeout: Duration::from_secs(120),
            max_output_bytes: 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunResult {
    /// Exit code, or `None` if the process was killed (timeout/signal).
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub duration_ms: u128,
}

fn read_capped(mut pipe: impl Read + Send + 'static, cap: usize) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut truncated = false;
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len() + n <= cap {
                        buf.extend_from_slice(&chunk[..n]);
                    } else {
                        let keep = cap.saturating_sub(buf.len());
                        buf.extend_from_slice(&chunk[..keep]);
                        truncated = true;
                        // Keep draining so the child never blocks on a full pipe.
                    }
                }
                Err(_) => break,
            }
        }
        (buf, truncated)
    })
}

pub fn run(spec: &RunSpec) -> Result<RunResult, String> {
    if spec.program.is_empty() {
        return Err("no program given".into());
    }
    let started = Instant::now();
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .env_clear()
        .stdin(if spec.stdin_data.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in ENV_ALLOWLIST {
        if let Ok(v) = std::env::var(key) {
            cmd.env(key, v);
        }
    }
    for (k, v) in &spec.extra_env {
        cmd.env(k, v);
    }
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    let mut child: Child = cmd
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", spec.program))?;

    if let Some(data) = &spec.stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let data = data.clone();
            std::thread::spawn(move || {
                let _ = stdin.write_all(&data);
            });
        }
    }
    let out_thread = child.stdout.take().map(|p| read_capped(p, spec.max_output_bytes));
    let err_thread = child.stderr.take().map(|p| read_capped(p, spec.max_output_bytes));

    let deadline = started + spec.timeout;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    break child.wait().map_err(|e| format!("wait: {e}"))?;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(format!("wait: {e}")),
        }
    };

    let (stdout, stdout_truncated) = out_thread
        .map(|t| t.join().unwrap_or_default())
        .unwrap_or_default();
    let (stderr, stderr_truncated) = err_thread
        .map(|t| t.join().unwrap_or_default())
        .unwrap_or_default();

    Ok(RunResult {
        exit_code: if timed_out { None } else { status.code() },
        timed_out,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        stdout_truncated,
        stderr_truncated,
        duration_ms: started.elapsed().as_millis(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> RunSpec {
        #[cfg(windows)]
        {
            RunSpec {
                program: "cmd".into(),
                args: vec!["/C".into(), script.into()],
                ..Default::default()
            }
        }
        #[cfg(not(windows))]
        {
            RunSpec {
                program: "sh".into(),
                args: vec!["-c".into(), script.into()],
                ..Default::default()
            }
        }
    }

    #[test]
    fn runs_and_captures() {
        let r = run(&shell("echo hello-ulg")).unwrap();
        assert_eq!(r.exit_code, Some(0));
        assert!(r.stdout.contains("hello-ulg"), "stdout: {}", r.stdout);
        assert!(!r.timed_out);
    }

    #[test]
    fn env_is_scrubbed_but_explicit_vars_pass() {
        std::env::set_var("ULG_TEST_SECRET", "should-not-leak");
        #[cfg(not(windows))]
        let script = "echo \"secret=[$ULG_TEST_SECRET] explicit=[$ULG_EXPLICIT]\"";
        #[cfg(windows)]
        let script = "echo secret=[%ULG_TEST_SECRET%] explicit=[%ULG_EXPLICIT%]";
        let mut spec = shell(script);
        spec.extra_env = vec![("ULG_EXPLICIT".into(), "yes".into())];
        let r = run(&spec).unwrap();
        assert!(!r.stdout.contains("should-not-leak"), "stdout: {}", r.stdout);
        assert!(r.stdout.contains("explicit=[yes]"), "stdout: {}", r.stdout);
        std::env::remove_var("ULG_TEST_SECRET");
    }

    #[test]
    fn timeout_kills_child() {
        #[cfg(not(windows))]
        let mut spec = shell("sleep 5");
        #[cfg(windows)]
        let mut spec = shell("ping -n 6 127.0.0.1 >nul");
        spec.timeout = Duration::from_millis(200);
        let r = run(&spec).unwrap();
        assert!(r.timed_out);
        assert_eq!(r.exit_code, None);
    }

    #[test]
    fn output_is_capped() {
        #[cfg(not(windows))]
        let mut spec = shell("printf 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'");
        #[cfg(windows)]
        let mut spec = shell("echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        spec.max_output_bytes = 8;
        let r = run(&spec).unwrap();
        assert!(r.stdout.len() <= 8);
        assert!(r.stdout_truncated);
    }
}
