//! End-to-end verifier: probes a running gateway the way a client would.
//! MIT (c) Gaurav Kumar Yadav, urmate.tech
//!
//! Checks: `/healthz` identity fields (ownership proof — this really is
//! Urmate Local Gateway, not some other process on the port),
//! `/api/status`, `/api/overview`, `/v1/models` (401 is acceptable when
//! gateway auth is on and no key was supplied), the dashboard HTML, and
//! optionally a real chat completion when `--model` is given.

use crate::http::{get, request, Url};
use crate::json::{parse, Value};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct VerifyOptions {
    pub base: Url,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub timeout: Duration,
}

impl Default for VerifyOptions {
    fn default() -> Self {
        VerifyOptions {
            base: Url::parse("http://127.0.0.1:20200").unwrap(),
            model: None,
            api_key: None,
            timeout: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub duration_ms: u128,
}

#[derive(Debug, Clone)]
pub struct VerifyReport {
    pub base: String,
    pub checks: Vec<Check>,
}

impl VerifyReport {
    pub fn all_ok(&self) -> bool {
        self.checks.iter().all(|c| c.ok)
    }
    pub fn to_json(&self) -> Value {
        Value::obj(vec![
            ("base", Value::s(self.base.clone())),
            ("ok", Value::Bool(self.all_ok())),
            (
                "checks",
                Value::Arr(
                    self.checks
                        .iter()
                        .map(|c| {
                            Value::obj(vec![
                                ("name", Value::s(c.name.clone())),
                                ("ok", Value::Bool(c.ok)),
                                ("detail", Value::s(c.detail.clone())),
                                ("durationMs", Value::Num(c.duration_ms as f64)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

fn timed<F: FnOnce() -> Result<String, String>>(name: &str, f: F) -> Check {
    let started = Instant::now();
    match f() {
        Ok(detail) => Check {
            name: name.into(),
            ok: true,
            detail,
            duration_ms: started.elapsed().as_millis(),
        },
        Err(detail) => Check {
            name: name.into(),
            ok: false,
            detail,
            duration_ms: started.elapsed().as_millis(),
        },
    }
}

pub fn verify(opts: &VerifyOptions) -> VerifyReport {
    let mut checks = Vec::new();
    let auth_headers: Vec<(String, String)> = opts
        .api_key
        .as_ref()
        .map(|k| vec![("Authorization".to_string(), format!("Bearer {k}"))])
        .unwrap_or_default();

    checks.push(timed("healthz identity", || {
        let r = get(&opts.base.join("/healthz"), opts.timeout)?;
        if r.status != 200 {
            return Err(format!("HTTP {}", r.status));
        }
        let v = parse(&r.body).map_err(|e| format!("bad JSON: {e}"))?;
        // Ownership proof: the process on this port must identify as ours.
        if v.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err("healthz ok != true".into());
        }
        if v.get("name").and_then(Value::as_str) != Some("Urmate Local Gateway") {
            return Err(format!(
                "unexpected gateway name: {:?} (foreign process on this port?)",
                v.get("name").and_then(Value::as_str)
            ));
        }
        let version = v.get("version").and_then(Value::as_str).unwrap_or("?");
        let providers = v.get("providers").and_then(Value::as_i64).unwrap_or(0);
        let models = v.get("models").and_then(Value::as_i64).unwrap_or(0);
        Ok(format!("version {version}, {providers} providers, {models} models"))
    }));

    checks.push(timed("api status", || {
        let r = get(&opts.base.join("/api/status"), opts.timeout)?;
        if r.status != 200 {
            return Err(format!("HTTP {}", r.status));
        }
        let v = parse(&r.body).map_err(|e| format!("bad JSON: {e}"))?;
        if v.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err("status ok != true".into());
        }
        Ok(format!(
            "uptime {}s, auth {}",
            v.get("uptimeSeconds").and_then(Value::as_i64).unwrap_or(0),
            v.get("authEnabled").and_then(Value::as_bool).unwrap_or(false)
        ))
    }));

    checks.push(timed("api overview", || {
        let r = get(&opts.base.join("/api/overview"), opts.timeout)?;
        if r.status != 200 {
            return Err(format!("HTTP {}", r.status));
        }
        let v = parse(&r.body).map_err(|e| format!("bad JSON: {e}"))?;
        let requests = v
            .get("usage")
            .and_then(|u| u.get("requests"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        Ok(format!("usage requests so far: {requests}"))
    }));

    checks.push(timed("v1 models", || {
        let r = request(
            "GET",
            &opts.base.join("/v1/models"),
            &auth_headers,
            None,
            opts.timeout,
        )?;
        if r.status == 401 && opts.api_key.is_none() {
            return Ok("401 (gateway auth on, no key supplied — acceptable)".into());
        }
        if r.status != 200 {
            return Err(format!("HTTP {}", r.status));
        }
        let v = parse(&r.body).map_err(|e| format!("bad JSON: {e}"))?;
        let n = v.get("data").and_then(Value::as_arr).map(|a| a.len()).unwrap_or(0);
        Ok(format!("{n} models listed"))
    }));

    checks.push(timed("dashboard html", || {
        let r = get(&opts.base.join("/"), opts.timeout)?;
        if r.status != 200 {
            return Err(format!("HTTP {}", r.status));
        }
        if !r.body.to_lowercase().contains("<html") {
            return Err("root did not return HTML".into());
        }
        Ok(format!("{} bytes of HTML", r.body.len()))
    }));

    if let Some(model) = &opts.model {
        let model = model.clone();
        checks.push(timed("chat completion", || {
            let body = Value::obj(vec![
                ("model", Value::s(model.clone())),
                (
                    "messages",
                    Value::Arr(vec![Value::obj(vec![
                        ("role", Value::s("user")),
                        ("content", Value::s("Reply with the single word: pong")),
                    ])]),
                ),
                ("max_tokens", Value::Num(16.0)),
                ("stream", Value::Bool(false)),
            ])
            .to_string_compact();
            let r = request(
                "POST",
                &opts.base.join("/v1/chat/completions"),
                &auth_headers,
                Some(&body),
                Duration::from_secs(120),
            )?;
            if r.status != 200 {
                return Err(format!("HTTP {}: {}", r.status, truncate(&r.body, 200)));
            }
            let v = parse(&r.body).map_err(|e| format!("bad JSON: {e}"))?;
            let content = v
                .get("choices")
                .and_then(Value::as_arr)
                .and_then(|c| c.first())
                .and_then(|c| c.get("message"))
                .and_then(|m| m.get("content"))
                .and_then(Value::as_str)
                .ok_or("no choices[0].message.content")?;
            Ok(format!("model replied: {}", truncate(content, 80)))
        }));
    }

    VerifyReport { base: format!("http://{}", opts.base.authority()), checks }
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        format!("{}…", &s[..max])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Spin a one-shot mock gateway answering the verifier's probes.
    fn mock_gateway() -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let (status, ctype, body) = if req.contains("/healthz") || req.contains("/api/status") {
                    (
                        "200 OK",
                        "application/json",
                        r#"{"ok":true,"name":"Urmate Local Gateway","version":"0.3.0","providers":2,"models":5,"uptimeSeconds":42,"authEnabled":false}"#,
                    )
                } else if req.contains("/api/overview") {
                    ("200 OK", "application/json", r#"{"usage":{"requests":7}}"#)
                } else if req.contains("/v1/models") {
                    ("200 OK", "application/json", r#"{"object":"list","data":[{"id":"a/b"}]}"#)
                } else {
                    ("200 OK", "text/html", "<html><body>dashboard</body></html>")
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        Url::parse(&format!("http://127.0.0.1:{port}")).unwrap()
    }

    #[test]
    fn verify_against_mock_gateway() {
        let opts = VerifyOptions { base: mock_gateway(), ..Default::default() };
        let report = verify(&opts);
        assert!(report.all_ok(), "checks: {:?}", report.checks);
        assert_eq!(report.checks.len(), 5);
    }

    #[test]
    fn verify_fails_when_nothing_listens() {
        // Bind then drop to get a (very likely) closed port.
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let opts = VerifyOptions {
            base: Url::parse(&format!("http://127.0.0.1:{port}")).unwrap(),
            timeout: Duration::from_millis(300),
            ..Default::default()
        };
        let report = verify(&opts);
        assert!(!report.all_ok());
    }
}
