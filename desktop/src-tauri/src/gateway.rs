// Loopback gateway probing for the desktop shell.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Deliberately dependency-free (raw HTTP/1.1 over TcpStream): the shell
// only ever talks to 127.0.0.1:20200 and must stay small/auditable.

use serde::Deserialize;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub const GATEWAY_HOST: &str = "127.0.0.1";
pub const GATEWAY_PORT: u16 = 20200;
pub const GATEWAY_URL: &str = "http://127.0.0.1:20200";

/// Identity fields from `GET /healthz`. `name`/`owner` are the ownership
/// proof: a process answering on 20200 is only treated as *our* gateway
/// if it identifies as Urmate Local Gateway by Gaurav Kumar Yadav.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct Health {
    pub ok: Option<bool>,
    pub name: Option<String>,
    pub owner: Option<String>,
    pub version: Option<String>,
    pub providers: Option<u64>,
    #[serde(rename = "enabledProviders")]
    pub enabled_providers: Option<u64>,
    pub models: Option<u64>,
    #[serde(rename = "uptimeSeconds")]
    pub uptime_seconds: Option<u64>,
    #[serde(rename = "authEnabled")]
    pub auth_enabled: Option<bool>,
}

impl Health {
    pub fn is_ours(&self) -> bool {
        self.ok == Some(true)
            && self.name.as_deref() == Some("Urmate Local Gateway")
            && self.owner.as_deref() == Some("Gaurav Kumar Yadav")
    }
}

/// What is currently answering (or not) on the gateway port.
#[derive(Debug, Clone, PartialEq)]
pub enum Probe {
    /// Our gateway, with its identity payload.
    Ours(Health),
    /// Something answers HTTP but does not identify as our gateway.
    /// Never kill or fight it; surface the conflict to the user.
    Foreign,
    /// Nothing listening / not answering.
    Down,
}

impl PartialEq for Health {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.version == other.version && self.ok == other.ok
    }
}

/// Blocking GET returning (status, body). Call via spawn_blocking.
pub fn http_get(path: &str, timeout: Duration) -> Option<(u16, String)> {
    let addr = format!("{GATEWAY_HOST}:{GATEWAY_PORT}").parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {GATEWAY_HOST}:{GATEWAY_PORT}\r\nConnection: close\r\nAccept: application/json\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw).ok()?;
    let (head, body) = raw.split_once("\r\n\r\n")?;
    let status: u16 = head.lines().next()?.split_whitespace().nth(1)?.parse().ok()?;
    // The gateway sets Content-Length; chunked is handled defensively.
    let body = if head.to_lowercase().contains("transfer-encoding: chunked") {
        decode_chunked(body)
    } else {
        body.to_string()
    };
    Some((status, body))
}

fn decode_chunked(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some(nl) = rest.find("\r\n") else { break };
        let Ok(size) = usize::from_str_radix(rest[..nl].trim().split(';').next().unwrap_or("0"), 16)
        else {
            break;
        };
        if size == 0 {
            break;
        }
        let start = nl + 2;
        let end = (start + size).min(rest.len());
        out.push_str(&rest[start..end]);
        rest = &rest[(end + 2).min(rest.len())..];
    }
    out
}

pub fn probe_blocking() -> Probe {
    match http_get("/healthz", Duration::from_millis(600)) {
        Some((200, body)) => match serde_json::from_str::<Health>(&body) {
            Ok(health) if health.is_ours() => Probe::Ours(health),
            _ => Probe::Foreign,
        },
        Some(_) => Probe::Foreign,
        None => Probe::Down,
    }
}

pub async fn probe() -> Probe {
    tauri::async_runtime::spawn_blocking(probe_blocking)
        .await
        .unwrap_or(Probe::Down)
}

pub async fn is_healthy() -> bool {
    matches!(probe().await, Probe::Ours(_))
}

/// Accounts/quota summary for the tray, from `/api/overview` + `/api/quota`.
#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub providers_enabled: u64,
    pub providers_total: u64,
    pub models: u64,
    pub requests: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub quota_line: Option<String>,
}

pub fn summary_blocking() -> Option<Summary> {
    let (_, body) = http_get("/api/overview", Duration::from_secs(2))?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    let providers = v.get("providers").and_then(|p| p.as_array());
    let providers_total = providers.map(|p| p.len() as u64).unwrap_or(0);
    let providers_enabled = providers
        .map(|p| {
            p.iter()
                .filter(|x| x.get("enabled").and_then(|e| e.as_bool()) == Some(true))
                .count() as u64
        })
        .unwrap_or(0);
    let usage = v.get("usage");
    let get_u64 = |key: &str| {
        usage
            .and_then(|u| u.get(key))
            .and_then(|x| x.as_u64())
            .unwrap_or(0)
    };
    // Quota shape is gateway-defined; render a compact line from whatever
    // numeric limit fields are present instead of assuming a schema.
    let quota_line = http_get("/api/quota", Duration::from_secs(2)).and_then(|(_, b)| {
        let q: serde_json::Value = serde_json::from_str(&b).ok()?;
        let obj = q.as_object()?;
        let mut parts: Vec<String> = Vec::new();
        for (k, val) in obj.iter().take(4) {
            if let Some(n) = val.as_f64() {
                parts.push(format!("{k}: {n}"));
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(format!("Quota — {}", parts.join(" · ")))
        }
    });
    Some(Summary {
        providers_enabled,
        providers_total,
        models: v
            .get("models")
            .and_then(|m| m.as_array())
            .map(|m| m.len() as u64)
            .unwrap_or(0),
        requests: get_u64("requests"),
        total_tokens: get_u64("totalTokens"),
        cost_usd: usage
            .and_then(|u| u.get("costUsd"))
            .and_then(|x| x.as_f64())
            .unwrap_or(0.0),
        quota_line,
    })
}

pub async fn summary() -> Option<Summary> {
    tauri::async_runtime::spawn_blocking(summary_blocking)
        .await
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_proof_requires_identity_fields() {
        let ours: Health = serde_json::from_str(
            r#"{"ok":true,"name":"Urmate Local Gateway","owner":"Gaurav Kumar Yadav","version":"0.3.0"}"#,
        )
        .unwrap();
        assert!(ours.is_ours());
        let foreign: Health =
            serde_json::from_str(r#"{"ok":true,"name":"something else"}"#).unwrap();
        assert!(!foreign.is_ours());
        let not_ok: Health = serde_json::from_str(
            r#"{"ok":false,"name":"Urmate Local Gateway","owner":"Gaurav Kumar Yadav"}"#,
        )
        .unwrap();
        assert!(!not_ok.is_ours());
    }

    #[test]
    fn chunked_decode() {
        assert_eq!(decode_chunked("5\r\nhello\r\n0\r\n\r\n"), "hello");
    }
}
