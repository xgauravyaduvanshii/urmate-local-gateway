//! ACP (Agent Client Protocol) host: JSON-RPC 2.0 over stdio lines.
//! MIT (c) Gaurav Kumar Yadav, urmate.tech
//!
//! Lets ACP-speaking editors/clients use the local gateway as an agent:
//! `initialize`, `session/new`, `session/prompt` (forwarded to the
//! gateway's OpenAI-compatible `/v1/chat/completions`), `session/cancel`
//! and `ping`. Prompt results are also streamed back as
//! `session/update` notifications, per the protocol shape.
//!
//! The transport is line-delimited JSON on stdin/stdout. The completion
//! call is injected so the protocol logic is unit-testable offline.

use crate::json::{parse, Value};
use std::collections::HashMap;

pub const ACP_PROTOCOL_VERSION: u64 = 1;

#[derive(Debug, Clone)]
pub struct AcpConfig {
    pub model: String,
    pub agent_name: String,
    pub agent_version: String,
}

impl Default for AcpConfig {
    fn default() -> Self {
        AcpConfig {
            model: "default".into(),
            agent_name: "Urmate Local Gateway".into(),
            agent_version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}

#[derive(Debug, Default)]
struct Session {
    history: Vec<(String, String)>, // (role, text)
    cancelled: bool,
}

pub struct AcpHost<F>
where
    F: FnMut(&str, &[(String, String)]) -> Result<String, String>,
{
    config: AcpConfig,
    sessions: HashMap<String, Session>,
    next_session: u64,
    /// (model, messages) -> assistant text. Injected for testability;
    /// production wiring posts to the loopback gateway.
    complete: F,
}

impl<F> AcpHost<F>
where
    F: FnMut(&str, &[(String, String)]) -> Result<String, String>,
{
    pub fn new(config: AcpConfig, complete: F) -> Self {
        AcpHost { config, sessions: HashMap::new(), next_session: 1, complete }
    }

    /// Handle one input line; returns zero or more output lines
    /// (notifications first, then the response).
    pub fn handle_line(&mut self, line: &str) -> Vec<String> {
        let line = line.trim();
        if line.is_empty() {
            return Vec::new();
        }
        let msg = match parse(line) {
            Ok(v) => v,
            Err(e) => return vec![error_response(&Value::Null, -32700, &format!("parse error: {e}"))],
        };
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let is_notification = msg.get("id").is_none();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        let mut out: Vec<String> = Vec::new();
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => Ok(Value::obj(vec![
                ("protocolVersion", Value::Num(ACP_PROTOCOL_VERSION as f64)),
                (
                    "agentCapabilities",
                    Value::obj(vec![
                        ("loadSession", Value::Bool(false)),
                        (
                            "promptCapabilities",
                            Value::obj(vec![
                                ("image", Value::Bool(false)),
                                ("audio", Value::Bool(false)),
                                ("embeddedContext", Value::Bool(true)),
                            ]),
                        ),
                    ]),
                ),
                (
                    "agentInfo",
                    Value::obj(vec![
                        ("name", Value::s(self.config.agent_name.clone())),
                        ("version", Value::s(self.config.agent_version.clone())),
                    ]),
                ),
                ("authMethods", Value::Arr(vec![])),
            ])),
            "ping" => Ok(Value::obj(vec![("ok", Value::Bool(true))])),
            "session/new" => {
                let id_str = format!("ulg-session-{}", self.next_session);
                self.next_session += 1;
                self.sessions.insert(id_str.clone(), Session::default());
                Ok(Value::obj(vec![("sessionId", Value::s(id_str))]))
            }
            "session/cancel" => {
                if let Some(sid) = params.get("sessionId").and_then(Value::as_str) {
                    if let Some(s) = self.sessions.get_mut(sid) {
                        s.cancelled = true;
                    }
                }
                Ok(Value::obj(vec![]))
            }
            "session/prompt" => self.prompt(&params, &mut out),
            "" => Err((-32600, "invalid request: missing method".into())),
            other => Err((-32601, format!("method not found: {other}"))),
        };

        if is_notification {
            return out;
        }
        match result {
            Ok(v) => out.push(
                Value::obj(vec![
                    ("jsonrpc", Value::s("2.0")),
                    ("id", id),
                    ("result", v),
                ])
                .to_string_compact(),
            ),
            Err((code, message)) => out.push(error_response(&id, code, &message)),
        }
        out
    }

    fn prompt(&mut self, params: &Value, out: &mut Vec<String>) -> Result<Value, (i64, String)> {
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or((-32602, "session/prompt requires sessionId".to_string()))?
            .to_string();
        let text = extract_prompt_text(params)
            .ok_or((-32602, "session/prompt requires prompt text".to_string()))?;
        let model = params
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or(&self.config.model)
            .to_string();

        let session = self
            .sessions
            .entry(session_id.clone())
            .or_default();
        if session.cancelled {
            session.cancelled = false;
            return Ok(Value::obj(vec![("stopReason", Value::s("cancelled"))]));
        }
        session.history.push(("user".into(), text));
        let history = session.history.clone();

        let reply = (self.complete)(&model, &history)
            .map_err(|e| (-32000, format!("gateway completion failed: {e}")))?;

        if let Some(s) = self.sessions.get_mut(&session_id) {
            s.history.push(("assistant".into(), reply.clone()));
        }
        // Stream the reply as a session/update notification before the result.
        out.push(
            Value::obj(vec![
                ("jsonrpc", Value::s("2.0")),
                ("method", Value::s("session/update")),
                (
                    "params",
                    Value::obj(vec![
                        ("sessionId", Value::s(session_id)),
                        (
                            "update",
                            Value::obj(vec![
                                ("sessionUpdate", Value::s("agent_message_chunk")),
                                (
                                    "content",
                                    Value::obj(vec![
                                        ("type", Value::s("text")),
                                        ("text", Value::s(reply)),
                                    ]),
                                ),
                            ]),
                        ),
                    ]),
                ),
            ])
            .to_string_compact(),
        );
        Ok(Value::obj(vec![("stopReason", Value::s("end_turn"))]))
    }
}

/// ACP prompt params carry `prompt: [{type:"text", text:"…"}, …]`;
/// also accept a plain `text`/`prompt` string for simple clients.
fn extract_prompt_text(params: &Value) -> Option<String> {
    if let Some(t) = params.get("text").and_then(Value::as_str) {
        return Some(t.to_string());
    }
    match params.get("prompt") {
        Some(Value::Str(s)) => Some(s.clone()),
        Some(Value::Arr(blocks)) => {
            let mut parts = Vec::new();
            for b in blocks {
                if let Some(t) = b.get("text").and_then(Value::as_str) {
                    parts.push(t.to_string());
                }
            }
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n"))
            }
        }
        _ => None,
    }
}

fn error_response(id: &Value, code: i64, message: &str) -> String {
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

/// Production completion closure: POST to the gateway's
/// `/v1/chat/completions` on loopback.
pub fn gateway_completer(
    base: crate::http::Url,
    api_key: Option<String>,
) -> impl FnMut(&str, &[(String, String)]) -> Result<String, String> {
    move |model, messages| {
        let msgs: Vec<Value> = messages
            .iter()
            .map(|(role, text)| {
                Value::obj(vec![
                    ("role", Value::s(role.clone())),
                    ("content", Value::s(text.clone())),
                ])
            })
            .collect();
        let body = Value::obj(vec![
            ("model", Value::s(model)),
            ("messages", Value::Arr(msgs)),
            ("stream", Value::Bool(false)),
        ])
        .to_string_compact();
        let mut headers = Vec::new();
        if let Some(key) = &api_key {
            headers.push(("Authorization".to_string(), format!("Bearer {key}")));
        }
        let resp = crate::http::request(
            "POST",
            &base.join("/v1/chat/completions"),
            &headers,
            Some(&body),
            std::time::Duration::from_secs(300),
        )?;
        if resp.status != 200 {
            return Err(format!("gateway returned HTTP {}: {}", resp.status, resp.body));
        }
        let v = parse(&resp.body).map_err(|e| format!("bad gateway JSON: {e}"))?;
        v.get("choices")
            .and_then(Value::as_arr)
            .and_then(|c| c.first())
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .ok_or_else(|| "gateway response had no choices[0].message.content".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> AcpHost<impl FnMut(&str, &[(String, String)]) -> Result<String, String>> {
        AcpHost::new(AcpConfig::default(), |_model, msgs| {
            Ok(format!("echo: {}", msgs.last().map(|(_, t)| t.as_str()).unwrap_or("")))
        })
    }

    #[test]
    fn initialize_and_session_flow() {
        let mut h = host();
        let out = h.handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}"#);
        let v = parse(&out[0]).unwrap();
        assert_eq!(
            v.get("result").unwrap().get("protocolVersion").unwrap().as_i64(),
            Some(1)
        );
        let out = h.handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"session/new","params":{}}"#);
        let v = parse(&out[0]).unwrap();
        let sid = v.get("result").unwrap().get("sessionId").unwrap().as_str().unwrap().to_string();

        let req = format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{{"sessionId":"{sid}","prompt":[{{"type":"text","text":"hello"}}]}}}}"#
        );
        let out = h.handle_line(&req);
        assert_eq!(out.len(), 2, "update notification + result: {out:?}");
        let note = parse(&out[0]).unwrap();
        assert_eq!(note.get("method").unwrap().as_str(), Some("session/update"));
        let res = parse(&out[1]).unwrap();
        assert_eq!(
            res.get("result").unwrap().get("stopReason").unwrap().as_str(),
            Some("end_turn")
        );
    }

    #[test]
    fn unknown_method_and_bad_json() {
        let mut h = host();
        let out = h.handle_line(r#"{"jsonrpc":"2.0","id":9,"method":"nope"}"#);
        let v = parse(&out[0]).unwrap();
        assert_eq!(v.get("error").unwrap().get("code").unwrap().as_i64(), Some(-32601));
        let out = h.handle_line("not json");
        let v = parse(&out[0]).unwrap();
        assert_eq!(v.get("error").unwrap().get("code").unwrap().as_i64(), Some(-32700));
    }

    #[test]
    fn cancel_then_prompt_reports_cancelled() {
        let mut h = host();
        let _ = h.handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"session/new"}"#);
        let _ = h.handle_line(
            r#"{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"ulg-session-1"}}"#,
        );
        let out = h.handle_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId":"ulg-session-1","text":"hi"}}"#,
        );
        let v = parse(out.last().unwrap()).unwrap();
        assert_eq!(
            v.get("result").unwrap().get("stopReason").unwrap().as_str(),
            Some("cancelled")
        );
    }
}
