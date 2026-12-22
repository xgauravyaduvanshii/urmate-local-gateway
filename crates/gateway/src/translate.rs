//! Cross-format translation between OpenAI Chat, OpenAI Responses,
//! Anthropic Messages and Google Gemini, via one canonical internal format.
//! Tool calls are preserved in every direction, streaming included.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use serde_json::{json, Value};
use std::collections::BTreeMap;

use crate::util::{now_unix, uid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientFormat {
    Chat,
    Responses,
    Anthropic,
    Gemini,
    OllamaChat,
    OllamaGenerate,
}

impl ClientFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            ClientFormat::Chat => "chat",
            ClientFormat::Responses => "responses",
            ClientFormat::Anthropic => "anthropic",
            ClientFormat::Gemini => "gemini",
            ClientFormat::OllamaChat => "ollama-chat",
            ClientFormat::OllamaGenerate => "ollama-generate",
        }
    }
    pub fn path(&self) -> &'static str {
        match self {
            ClientFormat::Chat => "/v1/chat/completions",
            ClientFormat::Responses => "/v1/responses",
            ClientFormat::Anthropic => "/v1/messages",
            ClientFormat::Gemini => "/v1beta/models/{model}:generateContent",
            ClientFormat::OllamaChat => "/api/chat",
            ClientFormat::OllamaGenerate => "/api/generate",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Image { url: Option<String>, data: Option<String>, media_type: Option<String> },
    ToolUse { id: String, name: String, input: Value },
    ToolResult { tool_use_id: String, content: String, is_error: bool },
    /// Reasoning/thinking carried across turns. `opaque` keeps the verbatim
    /// source item (Responses reasoning item, Anthropic thinking block with
    /// signature) so it can be replayed to a same-dialect upstream.
    Reasoning { text: String, opaque: Option<Value> },
}

#[derive(Debug, Clone)]
pub struct Message {
    pub role: String, // user | assistant | tool
    pub content: Vec<Part>,
}

#[derive(Debug, Clone)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Named(String),
}

#[derive(Debug, Clone, Default)]
pub struct CanonicalRequest {
    pub model: String,
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDef>,
    pub tool_choice: Option<ToolChoice>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub max_tokens: Option<i64>,
    pub stop: Option<Value>,
    pub stream: bool,
    pub frequency_penalty: Option<f64>,
    pub presence_penalty: Option<f64>,
    pub seed: Option<Value>,
    pub response_format: Option<Value>,
    pub reasoning_effort: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
}

#[derive(Debug, Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String, // JSON string
}

#[derive(Debug, Clone)]
pub struct CanonicalResponse {
    pub id: String,
    pub model: String,
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub finish_reason: String, // stop | tool_calls | length | content_filter
    pub usage: Option<Usage>,
    pub reasoning: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    Text(String),
    Reasoning(String),
    Tool { index: Option<i64>, id: Option<String>, name: Option<String>, args_delta: String },
    Finish { finish_reason: String, usage: Option<Usage> },
    Usage(Usage),
    Error(String),
}

// ---------- small JSON helpers ----------

fn s(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").to_string()
}
fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|c| match c {
                Value::String(t) => t.clone(),
                _ => s(c.get("text")),
            })
            .collect(),
        _ => String::new(),
    }
}
fn parse_json_or(text: &str, fallback: Value) -> Value {
    if text.trim().is_empty() {
        return fallback;
    }
    serde_json::from_str(text).unwrap_or(fallback)
}
fn image_part(url: &str) -> Part {
    if url.is_empty() {
        return Part::Text(String::new());
    }
    if let Some(rest) = url.strip_prefix("data:") {
        if let Some((media, data)) = rest.split_once(";base64,") {
            return Part::Image {
                url: Some(url.to_string()),
                data: Some(data.to_string()),
                media_type: Some(media.to_string()),
            };
        }
    }
    Part::Image { url: Some(url.to_string()), data: None, media_type: None }
}
fn image_url_of(url: &Option<String>, data: &Option<String>, media: &Option<String>) -> String {
    if let Some(u) = url {
        return u.clone();
    }
    if let Some(d) = data {
        return format!("data:{};base64,{}", media.as_deref().unwrap_or("image/png"), d);
    }
    String::new()
}

fn normalize_tools(tools: Option<&Value>) -> Vec<ToolDef> {
    let Some(Value::Array(items)) = tools else { return Vec::new() };
    items
        .iter()
        .filter_map(|t| {
            let f = t.get("function").unwrap_or(t);
            let name = s(f.get("name"));
            if name.is_empty() {
                return None;
            }
            Some(ToolDef {
                name,
                description: s(f.get("description")),
                parameters: f
                    .get("parameters")
                    .or_else(|| f.get("input_schema"))
                    .cloned()
                    .unwrap_or_else(|| json!({"type":"object","properties":{}})),
            })
        })
        .collect()
}

fn normalize_tool_choice(tc: Option<&Value>) -> Option<ToolChoice> {
    match tc {
        Some(Value::String(v)) => match v.as_str() {
            "none" => Some(ToolChoice::None),
            "required" | "any" => Some(ToolChoice::Required),
            _ => Some(ToolChoice::Auto),
        },
        Some(Value::Object(o)) => {
            let name = o
                .get("function")
                .and_then(|f| f.get("name"))
                .or_else(|| o.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !name.is_empty() {
                Some(ToolChoice::Named(name.to_string()))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Normalize any dialect's structured-output ask into canonical
/// response_format: {type:"json_object"} |
/// {type:"json_schema",json_schema:{name,schema,strict}}.
pub fn canonical_response_format(body: &Value) -> Option<Value> {
    if let Some(rf) = body.get("response_format") {
        return Some(rf.clone());
    }
    // Responses: text.format
    if let Some(fmt) = body.get("text").and_then(|t| t.get("format")) {
        return Some(match s(fmt.get("type")).as_str() {
            "json_schema" => json!({"type":"json_schema","json_schema":{
                "name": fmt.get("name").cloned().unwrap_or(json!("response")),
                "schema": fmt.get("schema").cloned().unwrap_or(json!({})),
                "strict": fmt.get("strict").cloned().unwrap_or(json!(true))}}),
            "json_object" => json!({"type":"json_object"}),
            _ => return None,
        });
    }
    // Anthropic: output_config.format / output_format
    let anthropic_fmt = body
        .get("output_config")
        .and_then(|o| o.get("format"))
        .or_else(|| body.get("output_format"));
    if let Some(fmt) = anthropic_fmt {
        if s(fmt.get("type")) == "json_schema" {
            return Some(json!({"type":"json_schema","json_schema":{
                "name":"response",
                "schema": fmt.get("schema").cloned().unwrap_or(json!({})),
                "strict": true}}));
        }
    }
    // Gemini: generationConfig.responseMimeType / responseSchema
    if let Some(gen) = body.get("generationConfig") {
        if let Some(schema) = gen.get("responseSchema").or_else(|| gen.get("responseJsonSchema")) {
            return Some(json!({"type":"json_schema","json_schema":{
                "name":"response","schema":schema,"strict":true}}));
        }
        if s(gen.get("responseMimeType")) == "application/json" {
            return Some(json!({"type":"json_object"}));
        }
    }
    // Ollama: format: "json" | {schema}
    match body.get("format") {
        Some(Value::String(f)) if f == "json" => return Some(json!({"type":"json_object"})),
        Some(schema @ Value::Object(_)) => {
            return Some(json!({"type":"json_schema","json_schema":{
                "name":"response","schema":schema,"strict":true}}));
        }
        _ => {}
    }
    None
}

fn base_request(body: &Value) -> CanonicalRequest {
    CanonicalRequest {
        model: s(body.get("model")),
        temperature: body.get("temperature").and_then(|v| v.as_f64()),
        top_p: body.get("top_p").and_then(|v| v.as_f64()),
        stop: body.get("stop").or_else(|| body.get("stop_sequences")).cloned(),
        stream: body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false),
        frequency_penalty: body.get("frequency_penalty").and_then(|v| v.as_f64()),
        presence_penalty: body.get("presence_penalty").and_then(|v| v.as_f64()),
        seed: body.get("seed").cloned(),
        response_format: canonical_response_format(body),
        reasoning_effort: body
            .get("reasoning_effort")
            .and_then(|v| v.as_str())
            .map(|x| x.to_string()),
        ..Default::default()
    }
}

// ---------- client request -> canonical ----------

pub fn parse_client_request(format: ClientFormat, body: &Value) -> CanonicalRequest {
    match format {
        ClientFormat::Chat => parse_chat_request(body),
        ClientFormat::Responses => parse_responses_request(body),
        ClientFormat::Anthropic => parse_anthropic_request(body),
        ClientFormat::Gemini => parse_gemini_request(body),
        ClientFormat::OllamaChat => parse_ollama_request(body, false),
        ClientFormat::OllamaGenerate => parse_ollama_request(body, true),
    }
}

fn parse_chat_request(body: &Value) -> CanonicalRequest {
    let mut req = base_request(body);
    let mut systems = Vec::new();
    if let Some(Value::Array(messages)) = body.get("messages") {
        for m in messages {
            let role = {
                let r = s(m.get("role"));
                if r.is_empty() { "user".into() } else { r }
            };
            if role == "system" || role == "developer" {
                systems.push(text_of(m.get("content")));
                continue;
            }
            if role == "tool" || role == "function" {
                let id = {
                    let v = s(m.get("tool_call_id"));
                    if v.is_empty() { s(m.get("name")) } else { v }
                };
                req.messages.push(Message {
                    role: "tool".into(),
                    content: vec![Part::ToolResult {
                        tool_use_id: id,
                        content: text_of(m.get("content")),
                        is_error: false,
                    }],
                });
                continue;
            }
            let mut parts = Vec::new();
            match m.get("content") {
                Some(Value::String(t)) if !t.is_empty() => parts.push(Part::Text(t.clone())),
                Some(Value::Array(items)) => {
                    for c in items {
                        match s(c.get("type")).as_str() {
                            "text" | "input_text" | "output_text" => {
                                parts.push(Part::Text(s(c.get("text"))))
                            }
                            "image_url" => {
                                let u = c
                                    .get("image_url")
                                    .map(|v| {
                                        v.as_str().map(|x| x.to_string()).unwrap_or_else(|| s(v.get("url")))
                                    })
                                    .unwrap_or_default();
                                parts.push(image_part(&u));
                            }
                            "input_image" => parts.push(image_part(&s(c.get("image_url")))),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            if role == "assistant" {
                let reasoning = s(m.get("reasoning_content"));
                let reasoning = if reasoning.is_empty() { s(m.get("reasoning")) } else { reasoning };
                if !reasoning.is_empty() {
                    parts.insert(0, Part::Reasoning { text: reasoning, opaque: None });
                }
                if let Some(Value::Array(calls)) = m.get("tool_calls") {
                    for tc in calls {
                        let f = tc.get("function").unwrap_or(tc);
                        let args = match f.get("arguments") {
                            Some(Value::String(a)) => parse_json_or(a, json!({})),
                            Some(v) => v.clone(),
                            None => json!({}),
                        };
                        let id = s(tc.get("id"));
                        parts.push(Part::ToolUse {
                            id: if id.is_empty() { uid("call") } else { id },
                            name: s(f.get("name")),
                            input: args,
                        });
                    }
                }
            }
            req.messages.push(Message {
                role: if role == "assistant" { "assistant".into() } else { "user".into() },
                content: parts,
            });
        }
    }
    req.system = systems.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n\n");
    req.tools = normalize_tools(body.get("tools"));
    req.tool_choice = normalize_tool_choice(body.get("tool_choice"));
    req.max_tokens = body
        .get("max_tokens")
        .or_else(|| body.get("max_completion_tokens"))
        .and_then(|v| v.as_i64());
    req
}

fn parse_responses_request(body: &Value) -> CanonicalRequest {
    let mut req = base_request(body);
    req.system = text_of(body.get("instructions"));
    fn push_msg(req: &mut CanonicalRequest, role: &str, parts: Vec<Part>) {
        if role == "system" || role == "developer" {
            let text: String = parts
                .iter()
                .map(|p| if let Part::Text(t) = p { t.clone() } else { String::new() })
                .collect();
            req.system = [req.system.clone(), text]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
        } else {
            req.messages.push(Message {
                role: if role == "assistant" { "assistant".into() } else { "user".into() },
                content: parts,
            });
        }
    }
    match body.get("input") {
        Some(Value::String(t)) => push_msg(&mut req, "user", vec![Part::Text(t.clone())]),
        Some(Value::Array(items)) => {
            for item in items {
                match item {
                    Value::String(t) => push_msg(&mut req, "user", vec![Part::Text(t.clone())]),
                    Value::Object(_) => {
                        let ty = s(item.get("type"));
                        if ty == "function_call" {
                            let id = {
                                let v = s(item.get("call_id"));
                                let v = if v.is_empty() { s(item.get("id")) } else { v };
                                if v.is_empty() { uid("call") } else { v }
                            };
                            let args = match item.get("arguments") {
                                Some(Value::String(a)) => parse_json_or(a, json!({})),
                                Some(v) => v.clone(),
                                None => json!({}),
                            };
                            req.messages.push(Message {
                                role: "assistant".into(),
                                content: vec![Part::ToolUse { id, name: s(item.get("name")), input: args }],
                            });
                            continue;
                        }
                        if ty == "function_call_output" {
                            let output = match item.get("output") {
                                Some(Value::String(o)) => o.clone(),
                                Some(v) => v.to_string(),
                                None => String::new(),
                            };
                            req.messages.push(Message {
                                role: "tool".into(),
                                content: vec![Part::ToolResult {
                                    tool_use_id: s(item.get("call_id")),
                                    content: output,
                                    is_error: false,
                                }],
                            });
                            continue;
                        }
                        if ty == "reasoning" {
                            // Carry reasoning over: verbatim item for Responses
                            // upstreams, summary text for other dialects.
                            let text = item
                                .get("summary")
                                .and_then(|v| v.as_array())
                                .map(|items| items.iter().map(|i| s(i.get("text"))).collect::<String>())
                                .unwrap_or_default();
                            req.messages.push(Message {
                                role: "assistant".into(),
                                content: vec![Part::Reasoning {
                                    text,
                                    opaque: Some(item.clone()),
                                }],
                            });
                            continue;
                        }
                        let mut parts = Vec::new();
                        match item.get("content") {
                            Some(Value::String(t)) => parts.push(Part::Text(t.clone())),
                            Some(Value::Array(cs)) => {
                                for c in cs {
                                    match c {
                                        Value::String(t) => parts.push(Part::Text(t.clone())),
                                        _ => match s(c.get("type")).as_str() {
                                            "input_text" | "output_text" | "text" => {
                                                parts.push(Part::Text(s(c.get("text"))))
                                            }
                                            "input_image" => {
                                                parts.push(image_part(&s(c.get("image_url"))))
                                            }
                                            "image_url" => {
                                                let u = c
                                                    .get("image_url")
                                                    .map(|v| {
                                                        v.as_str()
                                                            .map(|x| x.to_string())
                                                            .unwrap_or_else(|| s(v.get("url")))
                                                    })
                                                    .unwrap_or_default();
                                                parts.push(image_part(&u));
                                            }
                                            _ => {}
                                        },
                                    }
                                }
                            }
                            _ => {}
                        }
                        let role = {
                            let r = s(item.get("role"));
                            if r.is_empty() { "user".into() } else { r }
                        };
                        push_msg(&mut req, &role, parts);
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    req.tools = normalize_tools(body.get("tools"));
    req.tool_choice = normalize_tool_choice(body.get("tool_choice"));
    req.max_tokens = body
        .get("max_output_tokens")
        .or_else(|| body.get("max_tokens"))
        .and_then(|v| v.as_i64());
    if let Some(effort) = body
        .get("reasoning")
        .and_then(|r| r.get("effort"))
        .and_then(|v| v.as_str())
    {
        req.reasoning_effort = Some(effort.to_string());
    }
    req
}

fn parse_anthropic_request(body: &Value) -> CanonicalRequest {
    let mut req = base_request(body);
    req.system = text_of(body.get("system"));
    if let Some(Value::Array(messages)) = body.get("messages") {
        for m in messages {
            let mut parts = Vec::new();
            match m.get("content") {
                Some(Value::String(t)) => parts.push(Part::Text(t.clone())),
                Some(Value::Array(items)) => {
                    for c in items {
                        match s(c.get("type")).as_str() {
                            "text" => parts.push(Part::Text(s(c.get("text")))),
                            "image" => {
                                if let Some(src) = c.get("source") {
                                    match s(src.get("type")).as_str() {
                                        "base64" => parts.push(Part::Image {
                                            url: None,
                                            data: Some(s(src.get("data"))),
                                            media_type: Some(s(src.get("media_type"))),
                                        }),
                                        "url" => parts.push(Part::Image {
                                            url: Some(s(src.get("url"))),
                                            data: None,
                                            media_type: None,
                                        }),
                                        _ => {}
                                    }
                                }
                            }
                            "tool_use" => {
                                let id = s(c.get("id"));
                                parts.push(Part::ToolUse {
                                    id: if id.is_empty() { uid("toolu") } else { id },
                                    name: s(c.get("name")),
                                    input: c.get("input").cloned().unwrap_or_else(|| json!({})),
                                });
                            }
                            "thinking" => parts.push(Part::Reasoning {
                                text: s(c.get("thinking")),
                                opaque: Some(c.clone()),
                            }),
                            "redacted_thinking" => parts.push(Part::Reasoning {
                                text: String::new(),
                                opaque: Some(c.clone()),
                            }),
                            "tool_result" => parts.push(Part::ToolResult {
                                tool_use_id: s(c.get("tool_use_id")),
                                content: text_of(c.get("content")),
                                is_error: c.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false),
                            }),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            let only_results =
                !parts.is_empty() && parts.iter().all(|p| matches!(p, Part::ToolResult { .. }));
            let role = s(m.get("role"));
            req.messages.push(Message {
                role: if only_results {
                    "tool".into()
                } else if role == "assistant" {
                    "assistant".into()
                } else {
                    "user".into()
                },
                content: parts,
            });
        }
    }
    req.tools = normalize_tools(body.get("tools"));
    if let Some(tc) = body.get("tool_choice") {
        if tc.is_object() {
            req.tool_choice = Some(match s(tc.get("type")).as_str() {
                "tool" => ToolChoice::Named(s(tc.get("name"))),
                "any" => ToolChoice::Required,
                "none" => ToolChoice::None,
                _ => ToolChoice::Auto,
            });
        }
    }
    req.max_tokens = body.get("max_tokens").and_then(|v| v.as_i64());
    if body.get("thinking").and_then(|t| t.get("type")).and_then(|v| v.as_str()) == Some("enabled") {
        let budget = body.get("thinking").and_then(|t| t.get("budget_tokens")).and_then(|v| v.as_i64()).unwrap_or(4096);
        req.reasoning_effort = Some(if budget >= 16000 { "high" } else if budget >= 4096 { "medium" } else { "low" }.into());
    }
    req
}

/// Gemini inbound (POST /v1beta/models/{model}:generateContent).
fn parse_gemini_request(body: &Value) -> CanonicalRequest {
    let mut req = base_request(body);
    req.system = body
        .get("systemInstruction")
        .or_else(|| body.get("system_instruction"))
        .map(|si| text_of(si.get("parts")))
        .unwrap_or_default();
    if let Some(Value::Array(contents)) = body.get("contents") {
        for c in contents {
            let role = if s(c.get("role")) == "model" { "assistant" } else { "user" };
            let mut parts = Vec::new();
            let mut tool_parts = Vec::new();
            if let Some(Value::Array(items)) = c.get("parts") {
                for part in items {
                    if part.get("thought").and_then(|v| v.as_bool()) == Some(true) {
                        parts.push(Part::Reasoning { text: s(part.get("text")), opaque: None });
                    } else if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                        if !t.is_empty() { parts.push(Part::Text(t.to_string())); }
                    } else if let Some(inline) = part.get("inlineData").or_else(|| part.get("inline_data")) {
                        parts.push(Part::Image {
                            url: None,
                            data: Some(s(inline.get("data"))),
                            media_type: Some(s(inline.get("mimeType").or_else(|| inline.get("mime_type")))),
                        });
                    } else if let Some(fc) = part.get("functionCall") {
                        parts.push(Part::ToolUse {
                            id: uid("call"),
                            name: s(fc.get("name")),
                            input: fc.get("args").cloned().unwrap_or_else(|| json!({})),
                        });
                    } else if let Some(fr) = part.get("functionResponse") {
                        let content = fr.get("response").map(|r| {
                            r.get("result").map(|v| if let Some(t) = v.as_str() { t.to_string() } else { v.to_string() })
                                .unwrap_or_else(|| r.to_string())
                        }).unwrap_or_default();
                        tool_parts.push(Part::ToolResult {
                            tool_use_id: s(fr.get("name")),
                            content,
                            is_error: false,
                        });
                    }
                }
            }
            if !tool_parts.is_empty() {
                req.messages.push(Message { role: "tool".into(), content: tool_parts });
            }
            if !parts.is_empty() {
                req.messages.push(Message { role: role.into(), content: parts });
            }
        }
    }
    if let Some(gen) = body.get("generationConfig") {
        req.temperature = gen.get("temperature").and_then(|v| v.as_f64()).or(req.temperature);
        req.top_p = gen.get("topP").and_then(|v| v.as_f64()).or(req.top_p);
        req.max_tokens = gen.get("maxOutputTokens").and_then(|v| v.as_i64());
        req.stop = gen.get("stopSequences").cloned().or(req.stop);
        if let Some(level) = gen.get("thinkingConfig").and_then(|t| t.get("thinkingLevel")).and_then(|v| v.as_str()) {
            req.reasoning_effort = Some(level.to_lowercase());
        }
    }
    // tools: [{functionDeclarations:[...]}]
    if let Some(Value::Array(tools)) = body.get("tools") {
        let mut decls = Vec::new();
        for t in tools {
            if let Some(Value::Array(fd)) = t.get("functionDeclarations") {
                decls.extend(fd.iter().cloned());
            } else {
                decls.push(t.clone());
            }
        }
        req.tools = normalize_tools(Some(&Value::Array(decls)));
    }
    if let Some(mode) = body.get("toolConfig")
        .and_then(|t| t.get("functionCallingConfig"))
        .and_then(|f| f.get("mode"))
        .and_then(|v| v.as_str())
    {
        req.tool_choice = Some(match mode {
            "NONE" => ToolChoice::None,
            "ANY" => ToolChoice::Required,
            _ => ToolChoice::Auto,
        });
    }
    req
}

/// Ollama inbound (POST /api/chat | /api/generate). Stream defaults to
/// true in Ollama; the server sets canonical.stream accordingly.
fn parse_ollama_request(body: &Value, generate: bool) -> CanonicalRequest {
    let mut req = base_request(body);
    if generate {
        if let Some(sys) = body.get("system").and_then(|v| v.as_str()) {
            req.system = sys.to_string();
        }
        let mut parts = Vec::new();
        let prompt = s(body.get("prompt"));
        if !prompt.is_empty() { parts.push(Part::Text(prompt)); }
        if let Some(Value::Array(images)) = body.get("images") {
            for img in images.iter().filter_map(|i| i.as_str()) {
                parts.push(Part::Image { url: None, data: Some(img.to_string()), media_type: Some("image/png".into()) });
            }
        }
        req.messages.push(Message { role: "user".into(), content: parts });
    } else if let Some(Value::Array(messages)) = body.get("messages") {
        let mut systems = Vec::new();
        for m in messages {
            let role = s(m.get("role"));
            if role == "system" {
                systems.push(s(m.get("content")));
                continue;
            }
            if role == "tool" {
                req.messages.push(Message {
                    role: "tool".into(),
                    content: vec![Part::ToolResult {
                        tool_use_id: s(m.get("tool_name")),
                        content: s(m.get("content")),
                        is_error: false,
                    }],
                });
                continue;
            }
            let mut parts = Vec::new();
            let thinking = s(m.get("thinking"));
            if role == "assistant" && !thinking.is_empty() {
                parts.push(Part::Reasoning { text: thinking, opaque: None });
            }
            let content = s(m.get("content"));
            if !content.is_empty() { parts.push(Part::Text(content)); }
            if let Some(Value::Array(images)) = m.get("images") {
                for img in images.iter().filter_map(|i| i.as_str()) {
                    parts.push(Part::Image { url: None, data: Some(img.to_string()), media_type: Some("image/png".into()) });
                }
            }
            if let Some(Value::Array(calls)) = m.get("tool_calls") {
                for tc in calls {
                    let f = tc.get("function").unwrap_or(tc);
                    parts.push(Part::ToolUse {
                        id: uid("call"),
                        name: s(f.get("name")),
                        input: f.get("arguments").cloned().unwrap_or_else(|| json!({})),
                    });
                }
            }
            req.messages.push(Message {
                role: if role == "assistant" { "assistant".into() } else { "user".into() },
                content: parts,
            });
        }
        req.system = systems.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n\n");
    }
    req.tools = normalize_tools(body.get("tools"));
    if let Some(opts) = body.get("options") {
        req.temperature = opts.get("temperature").and_then(|v| v.as_f64()).or(req.temperature);
        req.top_p = opts.get("top_p").and_then(|v| v.as_f64()).or(req.top_p);
        req.max_tokens = opts.get("num_predict").and_then(|v| v.as_i64()).filter(|v| *v > 0);
        req.stop = opts.get("stop").cloned().or(req.stop);
        req.seed = opts.get("seed").cloned().or(req.seed);
    }
    if body.get("think").and_then(|v| v.as_bool()) == Some(true) {
        req.reasoning_effort = Some("medium".into());
    }
    req
}

// ---------- canonical -> upstream payload ----------

pub fn build_upstream_payload(adapter: &str, req: &CanonicalRequest, model: &str) -> Value {
    match adapter {
        "freemodels" => build_freemodels_payload(req, model),
        "anthropic" => build_anthropic_payload(req, model),
        "responses" => build_responses_payload(req, model),
        "gemini" => build_gemini_payload(req, model),
        _ => build_chat_payload(req, model),
    }
}

fn tool_choice_chat(tc: &ToolChoice) -> Value {
    match tc {
        ToolChoice::Auto => json!("auto"),
        ToolChoice::None => json!("none"),
        ToolChoice::Required => json!("required"),
        ToolChoice::Named(n) => json!({"type":"function","function":{"name":n}}),
    }
}

fn build_chat_payload(req: &CanonicalRequest, model: &str) -> Value {
    let mut messages: Vec<Value> = Vec::new();
    if !req.system.is_empty() {
        messages.push(json!({"role":"system","content":req.system}));
    }
    for m in &req.messages {
        if m.role == "tool" {
            for p in &m.content {
                if let Part::ToolResult { tool_use_id, content, .. } = p {
                    messages.push(json!({"role":"tool","tool_call_id":tool_use_id,"content":content}));
                }
            }
            continue;
        }
        let mut texts = Vec::new();
        let mut images = Vec::new();
        let mut tool_uses = Vec::new();
        let mut reasoning = String::new();
        for p in &m.content {
            match p {
                Part::Text(t) => texts.push(t.clone()),
                Part::Image { url, data, media_type } => {
                    images.push(image_url_of(url, data, media_type))
                }
                Part::ToolUse { id, name, input } => tool_uses.push(json!({
                    "id": id, "type": "function",
                    "function": {"name": name, "arguments": input.to_string()}
                })),
                Part::ToolResult { tool_use_id, content, .. } => {
                    messages.push(json!({"role":"tool","tool_call_id":tool_use_id,"content":content}));
                }
                Part::Reasoning { text, .. } => reasoning.push_str(text),
            }
        }
        if texts.is_empty() && images.is_empty() && tool_uses.is_empty() && reasoning.is_empty() {
            continue;
        }
        let mut msg = json!({"role": m.role});
        if !images.is_empty() {
            let mut content: Vec<Value> =
                texts.iter().map(|t| json!({"type":"text","text":t})).collect();
            for u in images {
                content.push(json!({"type":"image_url","image_url":{"url":u}}));
            }
            msg["content"] = Value::Array(content);
        } else if texts.is_empty() {
            msg["content"] = if tool_uses.is_empty() { Value::Null } else { json!("") };
        } else {
            msg["content"] = json!(texts.join(""));
        }
        if !tool_uses.is_empty() {
            msg["tool_calls"] = Value::Array(tool_uses);
        }
        if !reasoning.is_empty() {
            msg["reasoning_content"] = json!(reasoning);
        }
        messages.push(msg);
    }
    let mut out = json!({"model": model, "messages": messages, "stream": req.stream});
    if let Some(v) = req.temperature { out["temperature"] = json!(v); }
    if let Some(v) = req.top_p { out["top_p"] = json!(v); }
    if let Some(v) = req.max_tokens { out["max_tokens"] = json!(v); }
    if let Some(v) = &req.stop { out["stop"] = v.clone(); }
    if let Some(v) = req.frequency_penalty { out["frequency_penalty"] = json!(v); }
    if let Some(v) = req.presence_penalty { out["presence_penalty"] = json!(v); }
    if let Some(v) = &req.seed { out["seed"] = v.clone(); }
    if let Some(v) = &req.response_format { out["response_format"] = v.clone(); }
    if let Some(v) = &req.reasoning_effort { out["reasoning_effort"] = json!(v); }
    if !req.tools.is_empty() {
        out["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| json!({"type":"function","function":{
                    "name":t.name,"description":t.description,"parameters":t.parameters}}))
                .collect(),
        );
        if let Some(tc) = &req.tool_choice {
            out["tool_choice"] = tool_choice_chat(tc);
        }
    }
    out
}


// ---------- FreeModels (free, no key, text-only upstream) ----------

/// Prompt-emulation tool instruction, mirroring the web sidecars
/// (`tool_instruction` in claudeweb/chatgptweb): the upstream has no
/// native tool calling, so the model is asked to reply with only a
/// `{"tool_calls":[...]}` JSON object, which `parse_tool_calls` turns
/// back into real client tool calls (file access included — the
/// client executes them, the gateway only translates).
pub fn tool_instruction(tools: &[ToolDef]) -> String {
    if tools.is_empty() {
        return String::new();
    }
    let names: Vec<String> = tools
        .iter()
        .map(|t| {
            format!(
                "{}: {} schema={}",
                t.name,
                t.description.chars().take(200).collect::<String>(),
                t.parameters.to_string().chars().take(400).collect::<String>()
            )
        })
        .collect();
    format!(
        "\n\nYou may call tools. To call, reply with ONLY JSON: \
         {{\"tool_calls\":[{{\"name\":\"<name>\",\"arguments\":{{...}}}}]}}\nTools:\n{}",
        names.join("\n")
    )
}

/// Parse a prompt-emulated tool-call reply. Returns None for plain
/// text. Only names the client actually offered are accepted, so a
/// hallucinated tool name can never reach the client as a call.
pub fn parse_tool_calls(text: &str, tools: &[ToolDef]) -> Option<Vec<ToolCall>> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end <= start {
        return None;
    }
    let obj: Value = serde_json::from_str(&text[start..=end]).ok()?;
    let calls = obj.get("tool_calls")?.as_array()?;
    if calls.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for c in calls {
        let name = s(c.get("name"));
        if name.is_empty() || !tools.iter().any(|t| t.name == name) {
            return None;
        }
        let args = c.get("arguments").cloned().unwrap_or_else(|| json!({}));
        out.push(ToolCall {
            id: uid("call"),
            name,
            arguments: match args {
                Value::String(a) => a,
                v => v.to_string(),
            },
        });
    }
    if out.is_empty() { None } else { Some(out) }
}

fn freemodels_text(parts: &[Part]) -> String {
    let mut out = String::new();
    for p in parts {
        match p {
            Part::Text(t) => out.push_str(t),
            // Vision is not supported upstream; say so in-band instead
            // of silently dropping the image.
            Part::Image { .. } => {
                out.push_str("[image omitted: FreeModels does not support vision]")
            }
            Part::ToolUse { name, input, .. } => {
                out.push_str(&json!({"tool_calls":[{"name":name,"arguments":input}]}).to_string())
            }
            Part::ToolResult { tool_use_id, content, .. } => {
                out.push_str(&format!("[tool result {tool_use_id}] {content}"))
            }
            Part::Reasoning { .. } => {}
        }
    }
    out
}

/// FreeModels wire shape: POST {base}/ with
/// `{deepSearch:false, messages, modelId, stream:true, thinking:false}`
/// and an SSE reply of OpenAI-shaped `choices[0].delta.content`
/// chunks terminated by `[DONE]`.
fn build_freemodels_payload(req: &CanonicalRequest, model: &str) -> Value {
    let mut messages: Vec<Value> = Vec::new();
    if !req.system.is_empty() {
        messages.push(json!({"role": "system", "content": req.system}));
    }
    for m in &req.messages {
        let text = freemodels_text(&m.content);
        if text.is_empty() {
            continue;
        }
        let role = match m.role.as_str() {
            "assistant" => "assistant",
            "system" | "developer" => "system",
            // Tool results return as user turns the model can read.
            _ => "user",
        };
        messages.push(json!({"role": role, "content": text}));
    }
    if !req.tools.is_empty() && req.tool_choice != Some(ToolChoice::None) {
        let note = tool_instruction(&req.tools);
        if let Some(last) = messages.iter_mut().rev().find(|m| m["role"] == "user") {
            let cur = last["content"].as_str().unwrap_or("").to_string();
            last["content"] = json!(format!("{cur}{note}"));
        } else {
            messages.push(json!({"role": "user", "content": note.trim_start()}));
        }
    }
    json!({
        "deepSearch": false,
        "messages": messages,
        "modelId": model,
        "stream": true,
        "thinking": false,
    })
}

fn build_responses_payload(req: &CanonicalRequest, model: &str) -> Value {
    let mut input: Vec<Value> = Vec::new();
    for m in &req.messages {
        if m.role == "tool" {
            for p in &m.content {
                if let Part::ToolResult { tool_use_id, content, .. } = p {
                    input.push(json!({"type":"function_call_output","call_id":tool_use_id,"output":content}));
                }
            }
            continue;
        }
        let mut parts: Vec<Value> = Vec::new();
        for p in &m.content {
            match p {
                Part::Text(t) => parts.push(json!({
                    "type": if m.role == "assistant" { "output_text" } else { "input_text" },
                    "text": t
                })),
                Part::Image { url, data, media_type } => {
                    parts.push(json!({"type":"input_image","image_url":image_url_of(url, data, media_type)}))
                }
                Part::ToolUse { id, name, input: args } => input.push(json!({
                    "type":"function_call","call_id":id,"name":name,"arguments":args.to_string()
                })),
                Part::ToolResult { tool_use_id, content, .. } => input.push(json!({
                    "type":"function_call_output","call_id":tool_use_id,"output":content
                })),
                Part::Reasoning { text, opaque } => {
                    if let Some(item) = opaque {
                        if s(item.get("type")) == "reasoning" {
                            input.push(item.clone());
                        } else if !text.is_empty() {
                            input.push(json!({"type":"reasoning","summary":[{"type":"summary_text","text":text}]}));
                        }
                    } else if !text.is_empty() {
                        input.push(json!({"type":"reasoning","summary":[{"type":"summary_text","text":text}]}));
                    }
                }
            }
        }
        if !parts.is_empty() {
            input.push(json!({"type":"message","role":m.role,"content":parts}));
        }
    }
    let mut out = json!({"model": model, "input": input, "stream": req.stream});
    if !req.system.is_empty() {
        out["instructions"] = json!(req.system);
    }
    if let Some(v) = req.temperature { out["temperature"] = json!(v); }
    if let Some(v) = req.top_p { out["top_p"] = json!(v); }
    if let Some(v) = req.max_tokens { out["max_output_tokens"] = json!(v); }
    if let Some(v) = &req.reasoning_effort { out["reasoning"] = json!({"effort": v}); }
    if let Some(rf) = &req.response_format {
        out["text"] = json!({"format": match s(rf.get("type")).as_str() {
            "json_schema" => {
                let js = rf.get("json_schema").cloned().unwrap_or(json!({}));
                json!({"type":"json_schema",
                    "name": js.get("name").cloned().unwrap_or(json!("response")),
                    "schema": js.get("schema").cloned().unwrap_or(json!({})),
                    "strict": js.get("strict").cloned().unwrap_or(json!(true))})
            }
            "json_object" => json!({"type":"json_object"}),
            _ => json!({"type":"text"}),
        }});
    }
    if !req.tools.is_empty() {
        out["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| json!({"type":"function","name":t.name,
                    "description":t.description,"parameters":t.parameters}))
                .collect(),
        );
        if let Some(tc) = &req.tool_choice {
            out["tool_choice"] = match tc {
                ToolChoice::Named(n) => json!({"type":"function","name":n}),
                ToolChoice::Auto => json!("auto"),
                ToolChoice::None => json!("none"),
                ToolChoice::Required => json!("required"),
            };
        }
    }
    out
}

fn build_anthropic_payload(req: &CanonicalRequest, model: &str) -> Value {
    let mut messages: Vec<Value> = Vec::new();
    for m in &req.messages {
        let mut blocks: Vec<Value> = Vec::new();
        for p in &m.content {
            match p {
                Part::Text(t) if !t.is_empty() => blocks.push(json!({"type":"text","text":t})),
                Part::Image { url, data, media_type } => {
                    if let Some(d) = data {
                        blocks.push(json!({"type":"image","source":{
                            "type":"base64",
                            "media_type": media_type.as_deref().unwrap_or("image/png"),
                            "data": d}}));
                    } else if let Some(u) = url {
                        blocks.push(json!({"type":"image","source":{"type":"url","url":u}}));
                    }
                }
                Part::ToolUse { id, name, input } => {
                    blocks.push(json!({"type":"tool_use","id":id,"name":name,"input":input}))
                }
                Part::ToolResult { tool_use_id, content, is_error } => {
                    let mut b = json!({"type":"tool_result","tool_use_id":tool_use_id,"content":content});
                    if *is_error {
                        b["is_error"] = json!(true);
                    }
                    blocks.push(b);
                }
                Part::Reasoning { text, opaque } => {
                    // Anthropic requires the original signature to replay
                    // thinking; without it, drop rather than fabricate one.
                    if let Some(block) = opaque {
                        if matches!(s(block.get("type")).as_str(), "thinking" | "redacted_thinking") {
                            blocks.push(block.clone());
                        }
                    }
                    let _ = text;
                }
                _ => {}
            }
        }
        if blocks.is_empty() {
            continue;
        }
        let role = if m.role == "assistant" { "assistant" } else { "user" };
        if let Some(last) = messages.last_mut() {
            if last["role"] == role {
                if let Value::Array(existing) = &mut last["content"] {
                    existing.extend(blocks);
                    continue;
                }
            }
        }
        messages.push(json!({"role": role, "content": blocks}));
    }
    let mut out = json!({
        "model": model, "messages": messages,
        "max_tokens": req.max_tokens.unwrap_or(4096), "stream": req.stream
    });
    if !req.system.is_empty() {
        out["system"] = json!(req.system);
    }
    if let Some(v) = req.temperature { out["temperature"] = json!(v); }
    if let Some(v) = req.top_p { out["top_p"] = json!(v); }
    if let Some(stop) = &req.stop {
        out["stop_sequences"] = if stop.is_array() { stop.clone() } else { json!([stop]) };
    }
    if let Some(effort) = &req.reasoning_effort {
        let budget = match effort.as_str() { "high" => 16000, "low" | "minimal" => 2048, _ => 8192 };
        out["thinking"] = json!({"type":"enabled","budget_tokens":budget});
        if out["max_tokens"].as_i64().unwrap_or(0) <= budget {
            out["max_tokens"] = json!(budget + 4096);
        }
    }
    if let Some(rf) = &req.response_format {
        if s(rf.get("type")) == "json_schema" {
            let schema = rf.get("json_schema").and_then(|j| j.get("schema")).cloned().unwrap_or(json!({}));
            out["output_config"] = json!({"format":{"type":"json_schema","schema":schema}});
        }
    }
    if !req.tools.is_empty() {
        out["tools"] = Value::Array(
            req.tools
                .iter()
                .map(|t| json!({"name":t.name,"description":t.description,"input_schema":t.parameters}))
                .collect(),
        );
        if let Some(tc) = &req.tool_choice {
            out["tool_choice"] = match tc {
                ToolChoice::Named(n) => json!({"type":"tool","name":n}),
                ToolChoice::Required => json!({"type":"any"}),
                ToolChoice::None => json!({"type":"none"}),
                ToolChoice::Auto => json!({"type":"auto"}),
            };
        }
    }
    out
}

fn sanitize_gemini_schema(schema: &Value) -> Value {
    let Some(obj) = schema.as_object() else {
        return json!({"type":"object","properties":{}});
    };
    let drop = ["additionalProperties", "$schema", "examples", "format", "default"];
    let mut out = serde_json::Map::new();
    for (k, v) in obj {
        if drop.contains(&k.as_str()) {
            continue;
        }
        match k.as_str() {
            "properties" => {
                if let Some(props) = v.as_object() {
                    let mut p = serde_json::Map::new();
                    for (pk, pv) in props {
                        p.insert(pk.clone(), sanitize_gemini_schema(pv));
                    }
                    out.insert(k.clone(), Value::Object(p));
                }
            }
            "items" => {
                out.insert(k.clone(), sanitize_gemini_schema(v));
            }
            "anyOf" | "oneOf" | "allOf" => {
                if let Value::Array(items) = v {
                    out.insert(
                        k.clone(),
                        Value::Array(items.iter().map(sanitize_gemini_schema).collect()),
                    );
                }
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(out)
}

fn build_gemini_payload(req: &CanonicalRequest, _model: &str) -> Value {
    let mut contents: Vec<Value> = Vec::new();
    for m in &req.messages {
        let mut parts: Vec<Value> = Vec::new();
        for p in &m.content {
            match p {
                Part::Text(t) if !t.is_empty() => parts.push(json!({"text": t})),
                Part::Image { url, data, media_type } => {
                    if let Some(d) = data {
                        parts.push(json!({"inlineData":{
                            "mimeType": media_type.as_deref().unwrap_or("image/png"), "data": d}}));
                    } else if let Some(u) = url {
                        parts.push(json!({"text": format!("[image: {u}]")}));
                    }
                }
                Part::ToolUse { name, input, .. } => {
                    parts.push(json!({"functionCall":{"name":name,"args":input}}))
                }
                Part::ToolResult { tool_use_id, content, .. } => parts.push(json!({
                    "functionResponse":{
                        "name": if tool_use_id.is_empty() { "tool" } else { tool_use_id },
                        "response": {"result": content}}
                })),
                Part::Reasoning { text, .. } if !text.is_empty() => {
                    parts.push(json!({"text": text, "thought": true}))
                }
                _ => {}
            }
        }
        if parts.is_empty() {
            continue;
        }
        let role = if m.role == "assistant" { "model" } else { "user" };
        if let Some(last) = contents.last_mut() {
            if last["role"] == role {
                if let Value::Array(existing) = &mut last["parts"] {
                    existing.extend(parts);
                    continue;
                }
            }
        }
        contents.push(json!({"role": role, "parts": parts}));
    }
    let mut out = json!({"contents": contents});
    if !req.system.is_empty() {
        out["systemInstruction"] = json!({"parts":[{"text": req.system}]});
    }
    let mut gen = serde_json::Map::new();
    if let Some(v) = req.temperature { gen.insert("temperature".into(), json!(v)); }
    if let Some(v) = req.top_p { gen.insert("topP".into(), json!(v)); }
    if let Some(v) = req.max_tokens { gen.insert("maxOutputTokens".into(), json!(v)); }
    if let Some(stop) = &req.stop {
        gen.insert(
            "stopSequences".into(),
            if stop.is_array() { stop.clone() } else { json!([stop]) },
        );
    }
    if let Some(rf) = &req.response_format {
        match s(rf.get("type")).as_str() {
            "json_schema" => {
                gen.insert("responseMimeType".into(), json!("application/json"));
                let schema = rf.get("json_schema").and_then(|j| j.get("schema")).cloned().unwrap_or(json!({}));
                gen.insert("responseSchema".into(), sanitize_gemini_schema(&schema));
            }
            "json_object" => {
                gen.insert("responseMimeType".into(), json!("application/json"));
            }
            _ => {}
        }
    }
    if let Some(effort) = &req.reasoning_effort {
        gen.insert("thinkingConfig".into(), json!({"thinkingLevel": effort.to_uppercase()}));
    }
    if !gen.is_empty() {
        out["generationConfig"] = Value::Object(gen);
    }
    if !req.tools.is_empty() {
        out["tools"] = json!([{"functionDeclarations": req.tools.iter().map(|t| json!({
            "name": t.name, "description": t.description,
            "parameters": sanitize_gemini_schema(&t.parameters)
        })).collect::<Vec<_>>()}]);
        if let Some(tc) = &req.tool_choice {
            let (mode, allowed) = match tc {
                ToolChoice::None => ("NONE", None),
                ToolChoice::Auto => ("AUTO", None),
                ToolChoice::Required => ("ANY", None),
                ToolChoice::Named(n) => ("ANY", Some(n.clone())),
            };
            let mut cfg = json!({"mode": mode});
            if let Some(n) = allowed {
                cfg["allowedFunctionNames"] = json!([n]);
            }
            out["toolConfig"] = json!({"functionCallingConfig": cfg});
        }
    }
    out
}

// ---------- upstream response -> canonical ----------

pub fn usage_of(u: Option<&Value>) -> Option<Usage> {
    let u = u?;
    let get = |keys: &[&str]| keys.iter().find_map(|k| u.get(*k).and_then(|v| v.as_i64()));
    let prompt = get(&["prompt_tokens", "input_tokens", "promptTokenCount"]);
    let completion = get(&["completion_tokens", "output_tokens", "candidatesTokenCount"]);
    let total = get(&["total_tokens", "totalTokenCount"])
        .or_else(|| match (prompt, completion) {
            (None, None) => None,
            _ => Some(prompt.unwrap_or(0) + completion.unwrap_or(0)),
        });
    if prompt.is_none() && completion.is_none() && total.is_none() {
        return None;
    }
    Some(Usage {
        prompt_tokens: prompt.unwrap_or(0),
        completion_tokens: completion.unwrap_or(0),
        total_tokens: total.unwrap_or(0),
    })
}

pub fn parse_upstream_response(adapter: &str, data: &Value, fallback_model: &str) -> CanonicalResponse {
    let mut res = CanonicalResponse {
        id: {
            let v = s(data.get("id"));
            if v.is_empty() { uid("chatcmpl") } else { v }
        },
        model: {
            let v = s(data.get("model"));
            if v.is_empty() { fallback_model.to_string() } else { v }
        },
        text: String::new(),
        reasoning: String::new(),
        tool_calls: Vec::new(),
        finish_reason: "stop".into(),
        usage: usage_of(data.get("usage").or_else(|| data.get("usageMetadata"))),
    };
    match adapter {
        "freemodels" => {
            // Aggregated by upstream.rs from the SSE stream into an
            // OpenAI-shaped body (tool calls already parsed there).
            let choice = data.get("choices").and_then(|c| c.get(0))
                .cloned().unwrap_or(Value::Null);
            let msg = choice.get("message").cloned().unwrap_or(Value::Null);
            res.text = text_of(msg.get("content"));
            if let Some(Value::Array(calls)) = msg.get("tool_calls") {
                for tc in calls {
                    let f = tc.get("function").unwrap_or(tc);
                    let id = s(tc.get("id"));
                    res.tool_calls.push(ToolCall {
                        id: if id.is_empty() { uid("call") } else { id },
                        name: s(f.get("name")),
                        arguments: match f.get("arguments") {
                            Some(Value::String(a)) => a.clone(),
                            Some(v) => v.to_string(),
                            None => "{}".into(),
                        },
                    });
                }
            }
            res.finish_reason = if res.tool_calls.is_empty() {
                "stop".into()
            } else {
                "tool_calls".into()
            };
        }
        "anthropic" => {
            if let Some(Value::Array(blocks)) = data.get("content") {
                for b in blocks {
                    match s(b.get("type")).as_str() {
                        "text" => res.text.push_str(&s(b.get("text"))),
                        "thinking" => res.reasoning.push_str(&s(b.get("thinking"))),
                        "tool_use" => {
                            let id = s(b.get("id"));
                            res.tool_calls.push(ToolCall {
                                id: if id.is_empty() { uid("toolu") } else { id },
                                name: s(b.get("name")),
                                arguments: b
                                    .get("input")
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "{}".into()),
                            });
                        }
                        _ => {}
                    }
                }
            }
            res.finish_reason = match s(data.get("stop_reason")).as_str() {
                "tool_use" => "tool_calls".into(),
                "max_tokens" => "length".into(),
                _ => "stop".into(),
            };
        }
        "responses" => {
            if let Some(Value::Array(output)) = data.get("output") {
                for item in output {
                    match s(item.get("type")).as_str() {
                        "reasoning" => {
                            if let Some(Value::Array(summary)) = item.get("summary") {
                                for part in summary {
                                    res.reasoning.push_str(&s(part.get("text")));
                                }
                            }
                        }
                        "message" => {
                            if let Some(Value::Array(cs)) = item.get("content") {
                                for c in cs {
                                    if matches!(s(c.get("type")).as_str(), "output_text" | "text") {
                                        res.text.push_str(&s(c.get("text")));
                                    }
                                }
                            }
                        }
                        "function_call" => {
                            let id = {
                                let v = s(item.get("call_id"));
                                let v = if v.is_empty() { s(item.get("id")) } else { v };
                                if v.is_empty() { uid("call") } else { v }
                            };
                            res.tool_calls.push(ToolCall {
                                id,
                                name: s(item.get("name")),
                                arguments: match item.get("arguments") {
                                    Some(Value::String(a)) => a.clone(),
                                    Some(v) => v.to_string(),
                                    None => "{}".into(),
                                },
                            });
                        }
                        _ => {}
                    }
                }
            }
            if res.text.is_empty() {
                if let Some(t) = data.get("output_text").and_then(|v| v.as_str()) {
                    res.text = t.to_string();
                }
            }
            res.finish_reason = if !res.tool_calls.is_empty() {
                "tool_calls".into()
            } else if s(data.get("status")) == "incomplete" {
                "length".into()
            } else {
                "stop".into()
            };
        }
        "gemini" => {
            let cand = data
                .get("candidates")
                .and_then(|c| c.get(0))
                .cloned()
                .unwrap_or(Value::Null);
            if let Some(Value::Array(parts)) =
                cand.get("content").and_then(|c| c.get("parts"))
            {
                for part in parts {
                    if part.get("thought").and_then(|v| v.as_bool()) == Some(true) {
                        res.reasoning.push_str(&s(part.get("text")));
                    } else if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                        res.text.push_str(t);
                    } else if let Some(fc) = part.get("functionCall") {
                        res.tool_calls.push(ToolCall {
                            id: uid("call"),
                            name: s(fc.get("name")),
                            arguments: fc
                                .get("args")
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "{}".into()),
                        });
                    }
                }
            }
            res.finish_reason = if !res.tool_calls.is_empty() {
                "tool_calls".into()
            } else {
                match s(cand.get("finishReason")).as_str() {
                    "MAX_TOKENS" => "length".into(),
                    "SAFETY" | "RECITATION" => "content_filter".into(),
                    _ => "stop".into(),
                }
            };
        }
        _ => {
            // openai-chat
            let choice = data
                .get("choices")
                .and_then(|c| c.get(0))
                .cloned()
                .unwrap_or(Value::Null);
            let msg = choice.get("message").cloned().unwrap_or(Value::Null);
            res.text = text_of(msg.get("content"));
            res.reasoning = s(msg.get("reasoning_content"));
            if res.reasoning.is_empty() {
                res.reasoning = s(msg.get("reasoning"));
            }
            if let Some(Value::Array(calls)) = msg.get("tool_calls") {
                for tc in calls {
                    let f = tc.get("function").unwrap_or(tc);
                    let id = s(tc.get("id"));
                    res.tool_calls.push(ToolCall {
                        id: if id.is_empty() { uid("call") } else { id },
                        name: s(f.get("name")),
                        arguments: match f.get("arguments") {
                            Some(Value::String(a)) => a.clone(),
                            Some(v) => v.to_string(),
                            None => "{}".into(),
                        },
                    });
                }
            }
            let fr = s(choice.get("finish_reason"));
            res.finish_reason = if !fr.is_empty() {
                fr
            } else if !res.tool_calls.is_empty() {
                "tool_calls".into()
            } else {
                "stop".into()
            };
        }
    }
    if !res.tool_calls.is_empty() && res.finish_reason == "stop" {
        res.finish_reason = "tool_calls".into();
    }
    res
}

// ---------- canonical -> client response ----------

pub fn build_client_response(format: ClientFormat, res: &CanonicalResponse, display_model: &str) -> Value {
    let usage = res.usage.clone().unwrap_or_default();
    match format {
        ClientFormat::Anthropic => {
            let mut content: Vec<Value> = Vec::new();
            if !res.reasoning.is_empty() {
                content.push(json!({"type":"thinking","thinking":res.reasoning,"signature":""}));
            }
            if !res.text.is_empty() {
                content.push(json!({"type":"text","text":res.text}));
            }
            for tc in &res.tool_calls {
                content.push(json!({
                    "type":"tool_use","id":tc.id,"name":tc.name,
                    "input": parse_json_or(&tc.arguments, json!({}))
                }));
            }
            if content.is_empty() {
                content.push(json!({"type":"text","text":""}));
            }
            json!({
                "id": if res.id.starts_with("msg_") { res.id.clone() } else { uid("msg") },
                "type": "message", "role": "assistant", "model": display_model,
                "content": content,
                "stop_reason": match res.finish_reason.as_str() {
                    "tool_calls" => "tool_use",
                    "length" => "max_tokens",
                    _ => "end_turn",
                },
                "stop_sequence": null,
                "usage": {"input_tokens": usage.prompt_tokens, "output_tokens": usage.completion_tokens}
            })
        }
        ClientFormat::Responses => {
            let mut output: Vec<Value> = Vec::new();
            if !res.reasoning.is_empty() {
                output.push(json!({"type":"reasoning","id":uid("rs"),
                    "summary":[{"type":"summary_text","text":res.reasoning}]}));
            }
            if !res.text.is_empty() || res.tool_calls.is_empty() {
                output.push(json!({
                    "type":"message","id":uid("msg"),"status":"completed","role":"assistant",
                    "content":[{"type":"output_text","text":res.text,"annotations":[]}]
                }));
            }
            for tc in &res.tool_calls {
                output.push(json!({
                    "type":"function_call","id":uid("fc"),"call_id":tc.id,"name":tc.name,
                    "arguments": if tc.arguments.is_empty() { "{}".into() } else { tc.arguments.clone() },
                    "status":"completed"
                }));
            }
            json!({
                "id": if res.id.starts_with("resp_") { res.id.clone() } else { uid("resp") },
                "object": "response", "created_at": now_unix(),
                "status": if res.finish_reason == "length" { "incomplete" } else { "completed" },
                "model": display_model, "output": output, "output_text": res.text,
                "usage": {"input_tokens": usage.prompt_tokens,
                          "output_tokens": usage.completion_tokens,
                          "total_tokens": usage.total_tokens}
            })
        }
        ClientFormat::Chat => {
            let mut message = json!({
                "role": "assistant",
                "content": if res.text.is_empty() { Value::Null } else { json!(res.text) }
            });
            if !res.reasoning.is_empty() {
                message["reasoning_content"] = json!(res.reasoning);
            }
            if !res.tool_calls.is_empty() {
                message["tool_calls"] = Value::Array(
                    res.tool_calls
                        .iter()
                        .map(|tc| json!({
                            "id": tc.id, "type": "function",
                            "function": {"name": tc.name,
                                "arguments": if tc.arguments.is_empty() { "{}".into() } else { tc.arguments.clone() }}
                        }))
                        .collect(),
                );
            }
            json!({
                "id": if res.id.starts_with("chatcmpl") { res.id.clone() } else { uid("chatcmpl") },
                "object": "chat.completion", "created": now_unix(), "model": display_model,
                "choices": [{"index":0,"message":message,"finish_reason":res.finish_reason}],
                "usage": {"prompt_tokens": usage.prompt_tokens,
                          "completion_tokens": usage.completion_tokens,
                          "total_tokens": usage.total_tokens}
            })
        }
        ClientFormat::Gemini => {
            let mut parts: Vec<Value> = Vec::new();
            if !res.reasoning.is_empty() {
                parts.push(json!({"text": res.reasoning, "thought": true}));
            }
            if !res.text.is_empty() || res.tool_calls.is_empty() {
                parts.push(json!({"text": res.text}));
            }
            for tc in &res.tool_calls {
                parts.push(json!({"functionCall":{"name":tc.name,
                    "args": parse_json_or(&tc.arguments, json!({}))}}));
            }
            json!({
                "candidates": [{
                    "content": {"role":"model","parts":parts},
                    "finishReason": match res.finish_reason.as_str() {
                        "length" => "MAX_TOKENS",
                        "content_filter" => "SAFETY",
                        _ => "STOP",
                    },
                    "index": 0
                }],
                "usageMetadata": {"promptTokenCount": usage.prompt_tokens,
                    "candidatesTokenCount": usage.completion_tokens,
                    "totalTokenCount": usage.total_tokens},
                "modelVersion": display_model,
                "responseId": res.id
            })
        }
        ClientFormat::OllamaChat | ClientFormat::OllamaGenerate => {
            let done_reason = match res.finish_reason.as_str() {
                "length" => "length",
                _ => "stop",
            };
            let mut out = json!({
                "model": display_model,
                "created_at": crate::util::now_iso(),
                "done": true,
                "done_reason": done_reason,
                "prompt_eval_count": usage.prompt_tokens,
                "eval_count": usage.completion_tokens
            });
            if format == ClientFormat::OllamaGenerate {
                out["response"] = json!(res.text);
                if !res.reasoning.is_empty() {
                    out["thinking"] = json!(res.reasoning);
                }
            } else {
                let mut message = json!({"role":"assistant","content":res.text});
                if !res.reasoning.is_empty() {
                    message["thinking"] = json!(res.reasoning);
                }
                if !res.tool_calls.is_empty() {
                    message["tool_calls"] = Value::Array(res.tool_calls.iter().map(|tc| json!({
                        "function":{"name":tc.name,
                            "arguments": parse_json_or(&tc.arguments, json!({}))}
                    })).collect());
                }
                out["message"] = message;
            }
            out
        }
    }
}

pub fn build_client_error(format: ClientFormat, status: u16, message: &str) -> Value {
    let code = crate::features::error_code(status, message);
    let ty = crate::features::error_type(status);
    match format {
        ClientFormat::Anthropic => json!({
            "type": "error",
            "error": {"type": ty, "message": message, "code": code}
        }),
        ClientFormat::Gemini => json!({"error": {
            "code": status, "message": message,
            "status": match status {
                400 => "INVALID_ARGUMENT", 401 => "UNAUTHENTICATED",
                403 => "PERMISSION_DENIED", 404 => "NOT_FOUND",
                429 => "RESOURCE_EXHAUSTED", 503 => "UNAVAILABLE",
                _ => "INTERNAL",
            },
            "errorCode": code
        }}),
        ClientFormat::OllamaChat | ClientFormat::OllamaGenerate => {
            json!({"error": message, "errorCode": code})
        }
        _ => json!({"error": {"message": message, "type": ty, "code": status,
                              "errorCode": code, "param": null}}),
    }
}

// ---------- streaming: upstream event -> canonical deltas ----------

pub fn parse_stream_event(adapter: &str, event_name: Option<&str>, data: &Value) -> Vec<Delta> {
    let mut out = Vec::new();
    if !data.is_object() {
        return out;
    }
    match adapter {
        "anthropic" => match event_name {
            Some("message_start") => {
                if let Some(u) = usage_of(data.get("message").and_then(|m| m.get("usage"))) {
                    out.push(Delta::Usage(u));
                }
            }
            Some("content_block_start") => {
                let block = data.get("content_block").cloned().unwrap_or(Value::Null);
                if s(block.get("type")) == "tool_use" {
                    out.push(Delta::Tool {
                        index: data.get("index").and_then(|v| v.as_i64()),
                        id: Some(s(block.get("id"))),
                        name: Some(s(block.get("name"))),
                        args_delta: String::new(),
                    });
                }
            }
            Some("content_block_delta") => {
                let delta = data.get("delta").cloned().unwrap_or(Value::Null);
                match s(delta.get("type")).as_str() {
                    "text_delta" => out.push(Delta::Text(s(delta.get("text")))),
                    "thinking_delta" => out.push(Delta::Reasoning(s(delta.get("thinking")))),
                    "input_json_delta" => out.push(Delta::Tool {
                        index: data.get("index").and_then(|v| v.as_i64()),
                        id: None,
                        name: None,
                        args_delta: s(delta.get("partial_json")),
                    }),
                    _ => {}
                }
            }
            Some("message_delta") => {
                let sr = s(data.get("delta").and_then(|d| d.get("stop_reason")));
                out.push(Delta::Finish {
                    finish_reason: match sr.as_str() {
                        "tool_use" => "tool_calls".into(),
                        "max_tokens" => "length".into(),
                        _ => "stop".into(),
                    },
                    usage: usage_of(data.get("usage")),
                });
            }
            Some("error") => out.push(Delta::Error(
                data.get("error")
                    .map(|e| s(e.get("message")))
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| "upstream error".into()),
            )),
            _ => {}
        },
        "responses" => match event_name {
            Some("response.output_text.delta") => out.push(Delta::Text(s(data.get("delta")))),
            Some("response.reasoning_summary_text.delta")
            | Some("response.reasoning_text.delta") => {
                out.push(Delta::Reasoning(s(data.get("delta"))))
            }
            Some("response.output_item.added") => {
                let item = data.get("item").cloned().unwrap_or(Value::Null);
                if s(item.get("type")) == "function_call" {
                    let id = {
                        let v = s(item.get("call_id"));
                        if v.is_empty() { s(item.get("id")) } else { v }
                    };
                    out.push(Delta::Tool {
                        index: data.get("output_index").and_then(|v| v.as_i64()),
                        id: Some(id),
                        name: Some(s(item.get("name"))),
                        args_delta: String::new(),
                    });
                }
            }
            Some("response.function_call_arguments.delta") => out.push(Delta::Tool {
                index: data.get("output_index").and_then(|v| v.as_i64()),
                id: None,
                name: None,
                args_delta: s(data.get("delta")),
            }),
            Some("response.completed") | Some("response.incomplete") => {
                let r = data.get("response").cloned().unwrap_or(Value::Null);
                let has_tools = r
                    .get("output")
                    .and_then(|o| o.as_array())
                    .map(|items| items.iter().any(|i| s(i.get("type")) == "function_call"))
                    .unwrap_or(false);
                out.push(Delta::Finish {
                    finish_reason: if has_tools {
                        "tool_calls".into()
                    } else if event_name == Some("response.incomplete") {
                        "length".into()
                    } else {
                        "stop".into()
                    },
                    usage: usage_of(r.get("usage")),
                });
            }
            Some("error") | Some("response.failed") => out.push(Delta::Error(
                data.get("error")
                    .map(|e| s(e.get("message")))
                    .filter(|m| !m.is_empty())
                    .or_else(|| {
                        data.get("response")
                            .and_then(|r| r.get("error"))
                            .map(|e| s(e.get("message")))
                            .filter(|m| !m.is_empty())
                    })
                    .unwrap_or_else(|| "upstream error".into()),
            )),
            _ => {}
        },
        "gemini" => {
            let cand = data
                .get("candidates")
                .and_then(|c| c.get(0))
                .cloned()
                .unwrap_or(Value::Null);
            if let Some(Value::Array(parts)) = cand.get("content").and_then(|c| c.get("parts")) {
                for part in parts {
                    if part.get("thought").and_then(|v| v.as_bool()) == Some(true) {
                        let t = s(part.get("text"));
                        if !t.is_empty() {
                            out.push(Delta::Reasoning(t));
                        }
                    } else if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                        if !t.is_empty() {
                            out.push(Delta::Text(t.to_string()));
                        }
                    } else if let Some(fc) = part.get("functionCall") {
                        out.push(Delta::Tool {
                            index: None,
                            id: Some(uid("call")),
                            name: Some(s(fc.get("name"))),
                            args_delta: fc
                                .get("args")
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "{}".into()),
                        });
                    }
                }
            }
            let u = usage_of(data.get("usageMetadata"));
            let fr = s(cand.get("finishReason"));
            if !fr.is_empty() {
                out.push(Delta::Finish {
                    finish_reason: match fr.as_str() {
                        "MAX_TOKENS" => "length".into(),
                        "SAFETY" | "RECITATION" => "content_filter".into(),
                        _ => "stop".into(),
                    },
                    usage: u,
                });
            } else if let Some(u) = u {
                out.push(Delta::Usage(u));
            }
        }
        _ => {
            // openai-chat chunk
            if let Some(choice) = data.get("choices").and_then(|c| c.get(0)) {
                let delta = choice.get("delta").cloned().unwrap_or(Value::Null);
                let reasoning = s(delta.get("reasoning_content"));
                let reasoning = if reasoning.is_empty() { s(delta.get("reasoning")) } else { reasoning };
                if !reasoning.is_empty() {
                    out.push(Delta::Reasoning(reasoning));
                }
                let content = text_of(delta.get("content"));
                if !content.is_empty() {
                    out.push(Delta::Text(content));
                }
                if let Some(Value::Array(calls)) = delta.get("tool_calls") {
                    for tc in calls {
                        let f = tc.get("function").cloned().unwrap_or(Value::Null);
                        out.push(Delta::Tool {
                            index: Some(tc.get("index").and_then(|v| v.as_i64()).unwrap_or(0)),
                            id: tc.get("id").and_then(|v| v.as_str()).map(|x| x.to_string()),
                            name: f.get("name").and_then(|v| v.as_str()).map(|x| x.to_string()),
                            args_delta: s(f.get("arguments")),
                        });
                    }
                }
                let fr = s(choice.get("finish_reason"));
                if !fr.is_empty() {
                    out.push(Delta::Finish {
                        finish_reason: fr,
                        usage: usage_of(data.get("usage")),
                    });
                }
            } else if let Some(u) = usage_of(data.get("usage")) {
                out.push(Delta::Usage(u));
            }
            if let Some(err) = data.get("error") {
                let msg = s(err.get("message"));
                if !msg.is_empty() {
                    out.push(Delta::Error(msg));
                }
            }
        }
    }
    out
}

// ---------- streaming: canonical deltas -> client SSE frames ----------

struct ToolState {
    index: i64,
    id: String,
    name: String,
    args: String,
    fc_id: String,
    block_index: Option<i64>,
    output_index: Option<i64>,
    started: bool,
}

/// Writes canonical deltas to the client in its own SSE dialect.
/// Each method returns the SSE frames to send.
pub struct ClientStreamWriter {
    format: ClientFormat,
    model: String,
    id: String,
    created: i64,
    pub text: String,
    pub reasoning: String,
    tools: BTreeMap<String, ToolState>,
    next_tool_index: i64,
    seq: i64,
    anthropic_block: i64,
    anthropic_block_kind: Option<&'static str>,
    responses_text_started: bool,
    finished: bool,
}

impl ClientStreamWriter {
    pub fn new(format: ClientFormat, display_model: &str) -> Self {
        ClientStreamWriter {
            format,
            model: display_model.to_string(),
            id: match format {
                ClientFormat::Anthropic => uid("msg"),
                ClientFormat::Responses => uid("resp"),
                _ => uid("chatcmpl"),
            },
            created: now_unix(),
            text: String::new(),
            reasoning: String::new(),
            tools: BTreeMap::new(),
            next_tool_index: 0,
            seq: 0,
            anthropic_block: -1,
            anthropic_block_kind: None,
            responses_text_started: false,
            finished: false,
        }
    }

    fn frame(event: Option<&str>, obj: &Value) -> String {
        match event {
            Some(e) => format!("event: {e}\ndata: {obj}\n\n"),
            None => format!("data: {obj}\n\n"),
        }
    }

    fn chat_chunk(&self, delta: Value, finish_reason: Option<&str>) -> String {
        Self::frame(
            None,
            &json!({
                "id": self.id, "object": "chat.completion.chunk",
                "created": self.created, "model": self.model,
                "choices": [{"index":0,"delta":delta,"finish_reason":finish_reason}]
            }),
        )
    }

    fn gemini_chunk(&self, parts: Vec<Value>, finish: Option<&str>, usage: Option<&Usage>) -> String {
        let mut candidate = json!({"content":{"role":"model","parts":parts},"index":0});
        if let Some(f) = finish {
            candidate["finishReason"] = json!(f);
        }
        let mut obj = json!({"candidates":[candidate],"modelVersion":self.model,"responseId":self.id});
        if let Some(u) = usage {
            obj["usageMetadata"] = json!({"promptTokenCount":u.prompt_tokens,
                "candidatesTokenCount":u.completion_tokens,"totalTokenCount":u.total_tokens});
        }
        Self::frame(None, &obj)
    }

    fn ollama_chunk(&self, text: &str, thinking: &str, done: bool, usage: Option<&Usage>) -> String {
        let mut obj = json!({"model":self.model,"created_at":crate::util::now_iso(),"done":done});
        if self.format == ClientFormat::OllamaGenerate {
            obj["response"] = json!(text);
            if !thinking.is_empty() { obj["thinking"] = json!(thinking); }
        } else {
            let mut message = json!({"role":"assistant","content":text});
            if !thinking.is_empty() { message["thinking"] = json!(thinking); }
            if done && !self.tools.is_empty() {
                message["tool_calls"] = Value::Array(self.tools.values().map(|t| json!({
                    "function":{"name":t.name,"arguments":parse_json_or(&t.args, json!({}))}
                })).collect());
            }
            obj["message"] = message;
        }
        if done {
            obj["done_reason"] = json!("stop");
            if let Some(u) = usage {
                obj["prompt_eval_count"] = json!(u.prompt_tokens);
                obj["eval_count"] = json!(u.completion_tokens);
            }
        }
        format!("{obj}\n")
    }

    fn response_object(&self, status: &str, usage: Option<&Usage>) -> Value {
        let mut output: Vec<Value> = Vec::new();
        if !self.text.is_empty() || self.tools.is_empty() {
            output.push(json!({
                "type":"message","id":format!("{}_msg", self.id),
                "status": if status == "completed" { "completed" } else { "in_progress" },
                "role":"assistant",
                "content":[{"type":"output_text","text":self.text,"annotations":[]}]
            }));
        }
        for t in self.tools.values() {
            output.push(json!({
                "type":"function_call","id":t.fc_id,"call_id":t.id,"name":t.name,
                "arguments":t.args,
                "status": if status == "completed" { "completed" } else { "in_progress" }
            }));
        }
        let mut obj = json!({
            "id": self.id, "object": "response", "created_at": self.created,
            "status": status, "model": self.model, "output": output,
            "output_text": self.text,
            // Standard Responses fields strict clients (Codex) deserialize;
            // omitting them is tolerated by some parsers, not all.
            "parallel_tool_calls": true, "tool_choice": "auto", "tools": [],
            "metadata": {}, "temperature": null, "top_p": null,
            "reasoning": null, "text": {"format": {"type": "text"}},
            "truncation": "disabled", "max_output_tokens": null,
            "previous_response_id": null, "instructions": null,
            "error": null, "incomplete_details": null, "service_tier": "default"
        });
        if let Some(u) = usage {
            obj["usage"] = json!({"input_tokens":u.prompt_tokens,
                "output_tokens":u.completion_tokens,"total_tokens":u.total_tokens,
                "input_tokens_details":{"cached_tokens":0},
                "output_tokens_details":{"reasoning_tokens":0}});
        }
        obj
    }

    pub fn start(&mut self) -> Vec<String> {
        match self.format {
            ClientFormat::Anthropic => vec![
                Self::frame(
                    Some("message_start"),
                    &json!({"type":"message_start","message":{
                        "id":self.id,"type":"message","role":"assistant","model":self.model,
                        "content":[],"stop_reason":null,"stop_sequence":null,
                        "usage":{"input_tokens":0,"output_tokens":0}}}),
                ),
                Self::frame(Some("ping"), &json!({"type":"ping"})),
            ],
            ClientFormat::Responses => {
                let mut frames = Vec::new();
                for event in ["response.created", "response.in_progress"] {
                    let seq = self.seq;
                    self.seq += 1;
                    frames.push(Self::frame(
                        Some(event),
                        &json!({"type":event,"sequence_number":seq,
                            "response":self.response_object("in_progress", None)}),
                    ));
                }
                frames
            }
            ClientFormat::Chat => {
                vec![self.chat_chunk(json!({"role":"assistant","content":""}), None)]
            }
            ClientFormat::Gemini | ClientFormat::OllamaChat | ClientFormat::OllamaGenerate => {
                Vec::new()
            }
        }
    }

    fn close_anthropic_block(&mut self, frames: &mut Vec<String>) {
        if self.anthropic_block_kind.is_some() {
            frames.push(Self::frame(
                Some("content_block_stop"),
                &json!({"type":"content_block_stop","index":self.anthropic_block}),
            ));
            self.anthropic_block_kind = None;
        }
    }

    fn tool_key(&mut self, index: Option<i64>, id: &Option<String>) -> String {
        if let Some(i) = index {
            let key = format!("i{i}");
            if self.tools.contains_key(&key) {
                return key;
            }
        }
        if let Some(id) = id {
            for (k, t) in &self.tools {
                if &t.id == id {
                    return k.clone();
                }
            }
        }
        let idx = self.next_tool_index;
        self.next_tool_index += 1;
        let key = index.map(|i| format!("i{i}")).unwrap_or_else(|| format!("i{idx}"));
        self.tools.insert(
            key.clone(),
            ToolState {
                index: idx,
                id: id.clone().unwrap_or_else(|| uid("call")),
                name: String::new(),
                args: String::new(),
                fc_id: uid("fc"),
                block_index: None,
                output_index: None,
                started: false,
            },
        );
        key
    }

    pub fn delta(&mut self, d: &Delta) -> Vec<String> {
        let mut frames = Vec::new();
        match d {
            Delta::Reasoning(text) if !text.is_empty() => {
                self.reasoning.push_str(text);
                match self.format {
                    ClientFormat::Chat => frames.push(
                        self.chat_chunk(json!({"reasoning_content": text}), None),
                    ),
                    ClientFormat::Gemini => frames.push(
                        self.gemini_chunk(vec![json!({"text":text,"thought":true})], None, None),
                    ),
                    ClientFormat::OllamaChat | ClientFormat::OllamaGenerate => {
                        frames.push(self.ollama_chunk("", text, false, None))
                    }
                    ClientFormat::Anthropic => {
                        if self.anthropic_block_kind != Some("thinking") {
                            self.close_anthropic_block(&mut frames);
                            self.anthropic_block += 1;
                            self.anthropic_block_kind = Some("thinking");
                            frames.push(Self::frame(
                                Some("content_block_start"),
                                &json!({"type":"content_block_start","index":self.anthropic_block,
                                    "content_block":{"type":"thinking","thinking":""}}),
                            ));
                        }
                        frames.push(Self::frame(
                            Some("content_block_delta"),
                            &json!({"type":"content_block_delta","index":self.anthropic_block,
                                "delta":{"type":"thinking_delta","thinking":text}}),
                        ));
                    }
                    ClientFormat::Responses => {
                        let seq = self.seq; self.seq += 1;
                        frames.push(Self::frame(
                            Some("response.reasoning_summary_text.delta"),
                            &json!({"type":"response.reasoning_summary_text.delta",
                                "sequence_number":seq,"item_id":format!("{}_rs", self.id),
                                "output_index":0,"summary_index":0,"delta":text}),
                        ));
                    }
                }
            }
            Delta::Text(text) if !text.is_empty() => {
                self.text.push_str(text);
                match self.format {
                    ClientFormat::Chat => {
                        frames.push(self.chat_chunk(json!({"content": text}), None))
                    }
                    ClientFormat::Anthropic => {
                        if self.anthropic_block_kind != Some("text") {
                            self.close_anthropic_block(&mut frames);
                            self.anthropic_block += 1;
                            self.anthropic_block_kind = Some("text");
                            frames.push(Self::frame(
                                Some("content_block_start"),
                                &json!({"type":"content_block_start","index":self.anthropic_block,
                                    "content_block":{"type":"text","text":""}}),
                            ));
                        }
                        frames.push(Self::frame(
                            Some("content_block_delta"),
                            &json!({"type":"content_block_delta","index":self.anthropic_block,
                                "delta":{"type":"text_delta","text":text}}),
                        ));
                    }
                    ClientFormat::Responses => {
                        if !self.responses_text_started {
                            self.responses_text_started = true;
                            let msg_id = format!("{}_msg", self.id);
                            let seq = self.seq; self.seq += 1;
                            frames.push(Self::frame(Some("response.output_item.added"),
                                &json!({"type":"response.output_item.added","sequence_number":seq,
                                    "output_index":0,"item":{"type":"message","id":msg_id,
                                    "status":"in_progress","role":"assistant","content":[]}})));
                            let seq = self.seq; self.seq += 1;
                            frames.push(Self::frame(Some("response.content_part.added"),
                                &json!({"type":"response.content_part.added","sequence_number":seq,
                                    "item_id":msg_id,"output_index":0,"content_index":0,
                                    "part":{"type":"output_text","text":"","annotations":[]}})));
                        }
                        let seq = self.seq; self.seq += 1;
                        frames.push(Self::frame(Some("response.output_text.delta"),
                            &json!({"type":"response.output_text.delta","sequence_number":seq,
                                "item_id":format!("{}_msg", self.id),"output_index":0,
                                "content_index":0,"delta":text})));
                    }
                    ClientFormat::Gemini => frames.push(
                        self.gemini_chunk(vec![json!({"text":text})], None, None),
                    ),
                    ClientFormat::OllamaChat | ClientFormat::OllamaGenerate => {
                        frames.push(self.ollama_chunk(text, "", false, None))
                    }
                }
            }
            Delta::Tool { index, id, name, args_delta } => {
                let key = self.tool_key(*index, id);
                // Snapshot fields we need, mutating state first.
                let (t_index, t_id, t_name, t_fc, started_now, block_index, output_index) = {
                    let t = self.tools.get_mut(&key).expect("tool state");
                    if let Some(id) = id {
                        if !id.is_empty() {
                            t.id = id.clone();
                        }
                    }
                    if let Some(name) = name {
                        if !name.is_empty() {
                            t.name = name.clone();
                        }
                    }
                    t.args.push_str(args_delta);
                    let started_now = !t.started;
                    if started_now {
                        t.started = true;
                        if self.format == ClientFormat::Responses {
                            t.output_index = Some(
                                (if self.responses_text_started || !self.text.is_empty() {
                                    1
                                } else {
                                    0
                                }) + t.index,
                            );
                        }
                    }
                    (
                        t.index,
                        t.id.clone(),
                        t.name.clone(),
                        t.fc_id.clone(),
                        started_now,
                        t.block_index,
                        t.output_index,
                    )
                };
                match self.format {
                    ClientFormat::Chat => {
                        let mut tc = json!({"index": t_index, "function": {}});
                        if started_now {
                            tc["id"] = json!(t_id);
                            tc["type"] = json!("function");
                            tc["function"]["name"] = json!(t_name);
                        }
                        if !args_delta.is_empty() {
                            tc["function"]["arguments"] = json!(args_delta);
                        }
                        frames.push(self.chat_chunk(json!({"tool_calls":[tc]}), None));
                    }
                    ClientFormat::Anthropic => {
                        let block_index = if started_now {
                            self.close_anthropic_block(&mut frames);
                            self.anthropic_block += 1;
                            self.anthropic_block_kind = Some("tool_use");
                            let bi = self.anthropic_block;
                            if let Some(t) = self.tools.get_mut(&key) {
                                t.block_index = Some(bi);
                            }
                            frames.push(Self::frame(
                                Some("content_block_start"),
                                &json!({"type":"content_block_start","index":bi,
                                    "content_block":{"type":"tool_use","id":t_id,"name":t_name,"input":{}}}),
                            ));
                            bi
                        } else {
                            block_index.unwrap_or(self.anthropic_block)
                        };
                        if !args_delta.is_empty() {
                            frames.push(Self::frame(
                                Some("content_block_delta"),
                                &json!({"type":"content_block_delta","index":block_index,
                                    "delta":{"type":"input_json_delta","partial_json":args_delta}}),
                            ));
                        }
                    }
                    ClientFormat::Responses => {
                        let output_index = output_index.unwrap_or(t_index);
                        if started_now {
                            let seq = self.seq; self.seq += 1;
                            frames.push(Self::frame(Some("response.output_item.added"),
                                &json!({"type":"response.output_item.added","sequence_number":seq,
                                    "output_index":output_index,
                                    "item":{"type":"function_call","id":t_fc,"call_id":t_id,
                                    "name":t_name,"arguments":"","status":"in_progress"}})));
                        }
                        if !args_delta.is_empty() {
                            let seq = self.seq; self.seq += 1;
                            frames.push(Self::frame(
                                Some("response.function_call_arguments.delta"),
                                &json!({"type":"response.function_call_arguments.delta",
                                    "sequence_number":seq,"item_id":t_fc,
                                    "output_index":output_index,"delta":args_delta}),
                            ));
                        }
                    }
                    ClientFormat::Gemini => {
                        // Gemini streams whole functionCall parts; emit on
                        // completion in finish() to avoid partial args.
                    }
                    ClientFormat::OllamaChat | ClientFormat::OllamaGenerate => {
                        // Ollama tool_calls ride the final done chunk.
                    }
                }
            }
            _ => {}
        }
        frames
    }

    pub fn finish(&mut self, finish_reason: Option<&str>, usage: Option<&Usage>) -> Vec<String> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let reason = finish_reason
            .map(|r| r.to_string())
            .unwrap_or_else(|| if self.tools.is_empty() { "stop".into() } else { "tool_calls".into() });
        let mut frames = Vec::new();
        match self.format {
            ClientFormat::Chat => {
                frames.push(self.chat_chunk(json!({}), Some(&reason)));
                frames.push("data: [DONE]\n\n".to_string());
            }
            ClientFormat::Gemini => {
                let mut parts: Vec<Value> = Vec::new();
                for t in self.tools.values() {
                    parts.push(json!({"functionCall":{"name":t.name,
                        "args":parse_json_or(&t.args, json!({}))}}));
                }
                if parts.is_empty() && self.text.is_empty() && self.reasoning.is_empty() {
                    parts.push(json!({"text":""}));
                }
                let finish = match reason.as_str() {
                    "length" => "MAX_TOKENS",
                    "content_filter" => "SAFETY",
                    _ => "STOP",
                };
                frames.push(self.gemini_chunk(parts, Some(finish), usage));
            }
            ClientFormat::OllamaChat | ClientFormat::OllamaGenerate => {
                frames.push(self.ollama_chunk("", "", true, usage));
            }
            ClientFormat::Anthropic => {
                if self.anthropic_block_kind.is_none() && self.text.is_empty() && self.tools.is_empty() {
                    self.anthropic_block = 0;
                    frames.push(Self::frame(
                        Some("content_block_start"),
                        &json!({"type":"content_block_start","index":0,
                            "content_block":{"type":"text","text":""}}),
                    ));
                    self.anthropic_block_kind = Some("text");
                }
                self.close_anthropic_block(&mut frames);
                frames.push(Self::frame(
                    Some("message_delta"),
                    &json!({"type":"message_delta",
                        "delta":{"stop_reason": match reason.as_str() {
                            "tool_calls" => "tool_use",
                            "length" => "max_tokens",
                            _ => "end_turn",
                        },"stop_sequence":null},
                        "usage":{"output_tokens": usage.map(|u| u.completion_tokens).unwrap_or(0)}}),
                ));
                frames.push(Self::frame(Some("message_stop"), &json!({"type":"message_stop"})));
            }
            ClientFormat::Responses => {
                if self.responses_text_started {
                    let msg_id = format!("{}_msg", self.id);
                    let seq = self.seq; self.seq += 1;
                    frames.push(Self::frame(Some("response.output_text.done"),
                        &json!({"type":"response.output_text.done","sequence_number":seq,
                            "item_id":msg_id,"output_index":0,"content_index":0,"text":self.text})));
                    let seq = self.seq; self.seq += 1;
                    frames.push(Self::frame(Some("response.content_part.done"),
                        &json!({"type":"response.content_part.done","sequence_number":seq,
                            "item_id":msg_id,"output_index":0,"content_index":0,
                            "part":{"type":"output_text","text":self.text,"annotations":[]}})));
                    let seq = self.seq; self.seq += 1;
                    frames.push(Self::frame(Some("response.output_item.done"),
                        &json!({"type":"response.output_item.done","sequence_number":seq,
                            "output_index":0,
                            "item":{"type":"message","id":msg_id,"status":"completed",
                            "role":"assistant","content":[{"type":"output_text",
                            "text":self.text,"annotations":[]}]}})));
                }
                let tools: Vec<(String, String, String, String, i64)> = self
                    .tools
                    .values()
                    .map(|t| {
                        (
                            t.fc_id.clone(),
                            t.id.clone(),
                            t.name.clone(),
                            t.args.clone(),
                            t.output_index.unwrap_or(t.index),
                        )
                    })
                    .collect();
                for (fc_id, call_id, name, args, output_index) in tools {
                    let seq = self.seq; self.seq += 1;
                    frames.push(Self::frame(
                        Some("response.function_call_arguments.done"),
                        &json!({"type":"response.function_call_arguments.done",
                            "sequence_number":seq,"item_id":fc_id,
                            "output_index":output_index,"arguments":args}),
                    ));
                    let seq = self.seq; self.seq += 1;
                    frames.push(Self::frame(Some("response.output_item.done"),
                        &json!({"type":"response.output_item.done","sequence_number":seq,
                            "output_index":output_index,
                            "item":{"type":"function_call","id":fc_id,"call_id":call_id,
                            "name":name,"arguments":args,"status":"completed"}})));
                }
                let status = if reason == "length" { "incomplete" } else { "completed" };
                let event = if status == "completed" {
                    "response.completed"
                } else {
                    "response.incomplete"
                };
                let seq = self.seq; self.seq += 1;
                frames.push(Self::frame(
                    Some(event),
                    &json!({"type":event,"sequence_number":seq,
                        "response":self.response_object(status, usage)}),
                ));
            }
        }
        frames
    }

    pub fn error(&mut self, message: &str) -> Vec<String> {
        self.finished = true;
        match self.format {
            ClientFormat::Anthropic => vec![Self::frame(
                Some("error"),
                &json!({"type":"error","error":{"type":"api_error","message":message}}),
            )],
            ClientFormat::Responses => {
                let seq = self.seq;
                self.seq += 1;
                // Responses stream error events carry code/message/param at
                // top level; Codex reads those to decide retry vs fail.
                // Keep the nested error object for other clients.
                vec![Self::frame(
                    Some("error"),
                    &json!({"type":"error","sequence_number":seq,
                        "code":"server_error","message":message,"param":null,
                        "error":{"message":message,"type":"api_error","code":"server_error"}}),
                )]
            }
            ClientFormat::Chat => vec![
                Self::frame(None, &json!({"error":{"message":message,"type":"api_error"}})),
                "data: [DONE]\n\n".to_string(),
            ],
            ClientFormat::Gemini => vec![Self::frame(
                None,
                &json!({"error":{"code":502,"message":message,"status":"INTERNAL"}}),
            )],
            ClientFormat::OllamaChat | ClientFormat::OllamaGenerate => {
                vec![format!("{}\n", json!({"error":message}))]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codex_like_request() -> Value {
        json!({
            "model": "mock/mock-model",
            "instructions": "You are Codex, a coding agent.",
            "input": [
                {"type":"message","role":"user","content":[{"type":"input_text","text":"list files"}]}
            ],
            "tools": [{"type":"function","name":"exec_command","description":"Run a shell command",
                "parameters":{"type":"object","properties":{"cmd":{"type":"string"}},"required":["cmd"]}}],
            "tool_choice": "auto",
            "stream": true
        })
    }

    #[test]
    fn responses_request_to_chat_payload_keeps_tools() {
        let req = parse_client_request(ClientFormat::Responses, &codex_like_request());
        assert_eq!(req.system, "You are Codex, a coding agent.");
        assert_eq!(req.tools.len(), 1);
        let payload = build_upstream_payload("openai-chat", &req, "mock-model");
        assert_eq!(payload["messages"][0]["role"], "system");
        assert_eq!(payload["messages"][1]["content"], "list files");
        assert_eq!(payload["tools"][0]["function"]["name"], "exec_command");
        assert_eq!(
            payload["tools"][0]["function"]["parameters"]["properties"]["cmd"]["type"],
            "string"
        );
    }

    #[test]
    fn function_call_output_roundtrip_to_chat_and_anthropic() {
        let body = json!({
            "model":"m","input":[
                {"type":"function_call","call_id":"call_1","name":"exec_command",
                 "arguments":"{\"cmd\":\"ls\"}"},
                {"type":"function_call_output","call_id":"call_1","output":"file.txt"}
            ]});
        let req = parse_client_request(ClientFormat::Responses, &body);
        let chat = build_upstream_payload("openai-chat", &req, "m");
        assert_eq!(chat["messages"][0]["tool_calls"][0]["id"], "call_1");
        assert_eq!(chat["messages"][1]["role"], "tool");
        assert_eq!(chat["messages"][1]["tool_call_id"], "call_1");
        assert_eq!(chat["messages"][1]["content"], "file.txt");
        let anthropic = build_upstream_payload("anthropic", &req, "m");
        assert_eq!(anthropic["messages"][0]["content"][0]["type"], "tool_use");
        assert_eq!(anthropic["messages"][1]["content"][0]["type"], "tool_result");
        assert_eq!(anthropic["messages"][1]["content"][0]["tool_use_id"], "call_1");
        let gemini = build_upstream_payload("gemini", &req, "m");
        assert_eq!(gemini["contents"][0]["parts"][0]["functionCall"]["name"], "exec_command");
    }

    #[test]
    fn chat_tool_call_response_to_responses_and_anthropic() {
        let upstream = json!({"id":"chatcmpl-1","model":"mock-model","choices":[{
            "message":{"role":"assistant","content":null,"tool_calls":[{
                "id":"call_9","type":"function",
                "function":{"name":"exec_command","arguments":"{\"cmd\":\"ls\"}"}}]},
            "finish_reason":"tool_calls"}],
            "usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}});
        let parsed = parse_upstream_response("openai-chat", &upstream, "mock-model");
        assert_eq!(parsed.finish_reason, "tool_calls");
        let resp = build_client_response(ClientFormat::Responses, &parsed, "mock/mock-model");
        assert_eq!(resp["output"][0]["type"], "function_call");
        assert_eq!(resp["output"][0]["call_id"], "call_9");
        assert_eq!(resp["output"][0]["name"], "exec_command");
        assert_eq!(resp["usage"]["total_tokens"], 15);
        let anthropic = build_client_response(ClientFormat::Anthropic, &parsed, "mock/mock-model");
        assert_eq!(anthropic["content"][0]["type"], "tool_use");
        assert_eq!(anthropic["content"][0]["input"]["cmd"], "ls");
        assert_eq!(anthropic["stop_reason"], "tool_use");
    }

    #[test]
    fn anthropic_and_gemini_responses_parse() {
        let a = parse_upstream_response(
            "anthropic",
            &json!({"id":"msg_1","content":[{"type":"text","text":"hi"}],
                "stop_reason":"end_turn","usage":{"input_tokens":3,"output_tokens":2}}),
            "claude",
        );
        assert_eq!(a.text, "hi");
        assert_eq!(a.usage.unwrap().total_tokens, 5);
        let g = parse_upstream_response(
            "gemini",
            &json!({"candidates":[{"content":{"parts":[{"text":"yo"}]},"finishReason":"STOP"}],
                "usageMetadata":{"promptTokenCount":4,"candidatesTokenCount":1,"totalTokenCount":5}}),
            "gemini-2.5-flash",
        );
        assert_eq!(g.text, "yo");
        let chat = build_client_response(ClientFormat::Chat, &g, "gemini/gemini-2.5-flash");
        assert_eq!(chat["choices"][0]["message"]["content"], "yo");
    }

    #[test]
    fn streaming_chat_tool_deltas_to_responses_frames() {
        let chunk1 = json!({"choices":[{"delta":{"tool_calls":[{
            "index":0,"id":"call_1","type":"function",
            "function":{"name":"exec_command","arguments":""}}]},"finish_reason":null}]});
        let chunk2 = json!({"choices":[{"delta":{"tool_calls":[{
            "index":0,"function":{"arguments":"{\"cmd\":\"ls\"}"}}]},
            "finish_reason":"tool_calls"}]});
        let mut writer = ClientStreamWriter::new(ClientFormat::Responses, "mock/mock-model");
        let mut frames = writer.start();
        for chunk in [&chunk1, &chunk2] {
            for d in parse_stream_event("openai-chat", None, chunk) {
                if let Delta::Finish { finish_reason, usage } = &d {
                    frames.extend(writer.finish(Some(finish_reason), usage.as_ref()));
                } else {
                    frames.extend(writer.delta(&d));
                }
            }
        }
        let all = frames.join("");
        assert!(all.contains("response.created"), "{all}");
        assert!(all.contains("response.function_call_arguments.delta"), "{all}");
        assert!(all.contains("exec_command"), "{all}");
        assert!(all.contains("response.completed"), "{all}");
        assert!(all.contains("call_1"), "{all}");
    }

    #[test]
    fn gemini_inbound_parse_and_response() {
        let req = parse_client_request(
            ClientFormat::Gemini,
            &json!({"systemInstruction":{"parts":[{"text":"be terse"}]},
                    "contents":[
                        {"role":"user","parts":[{"text":"hi"}]},
                        {"role":"model","parts":[{"text":"thinking","thought":true},
                                                 {"functionCall":{"name":"exec","args":{"cmd":"ls"}}}]},
                        {"role":"user","parts":[{"functionResponse":{"name":"exec",
                            "response":{"result":"file.txt"}}}]}
                    ],
                    "generationConfig":{"temperature":0.5,"maxOutputTokens":99,
                        "responseMimeType":"application/json",
                        "responseSchema":{"type":"object","properties":{"a":{"type":"integer"}}}},
                    "tools":[{"functionDeclarations":[{"name":"exec","description":"run",
                        "parameters":{"type":"object","properties":{}}}]}]}),
        );
        assert_eq!(req.system, "be terse");
        assert_eq!(req.max_tokens, Some(99));
        assert_eq!(req.tools.len(), 1);
        assert_eq!(req.response_format.as_ref().unwrap()["type"], "json_schema");
        let chat = build_upstream_payload("openai-chat", &req, "m");
        let messages = chat["messages"].as_array().unwrap();
        assert!(messages.iter().any(|m| m["reasoning_content"] == "thinking"));
        assert!(messages.iter().any(|m| m["role"] == "tool" && m["content"] == "file.txt"));
    }

    #[test]
    fn ollama_inbound_parse_and_response() {
        let req = parse_client_request(
            ClientFormat::OllamaChat,
            &json!({"model":"mock/mock-model","messages":[
                        {"role":"system","content":"sys"},
                        {"role":"assistant","content":"","thinking":"hmm",
                         "tool_calls":[{"function":{"name":"exec","arguments":{"cmd":"ls"}}}]},
                        {"role":"tool","content":"out","tool_name":"exec"},
                        {"role":"user","content":"next"}],
                    "options":{"temperature":0.1,"num_predict":50},
                    "format":{"type":"object","properties":{}}}),
        );
        assert_eq!(req.system, "sys");
        assert_eq!(req.max_tokens, Some(50));
        assert_eq!(req.response_format.as_ref().unwrap()["type"], "json_schema");
        let gen = parse_client_request(
            ClientFormat::OllamaGenerate,
            &json!({"model":"m","system":"s","prompt":"hello","format":"json"}),
        );
        assert_eq!(gen.response_format.as_ref().unwrap()["type"], "json_object");
        let mut writer = ClientStreamWriter::new(ClientFormat::OllamaGenerate, "mock/mock-model");
        let mut frames = writer.delta(&Delta::Text("hi".into()));
        frames.extend(writer.finish(Some("stop"), None));
        let all = frames.join("");
        assert!(all.contains("\"response\":\"hi\""), "{all}");
        assert!(all.contains("\"done\":true"), "{all}");
    }

    #[test]
    fn reasoning_carry_over_all_dialects() {
        // Responses reasoning item survives verbatim to a Responses upstream
        // and as reasoning_content to a Chat upstream.
        let body = json!({"model":"m","input":[
            {"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"plan"}],
             "encrypted_content":"opaque"},
            {"type":"message","role":"user","content":[{"type":"input_text","text":"go"}]}]});
        let req = parse_client_request(ClientFormat::Responses, &body);
        let responses = build_upstream_payload("responses", &req, "m");
        assert_eq!(responses["input"][0]["type"], "reasoning");
        assert_eq!(responses["input"][0]["encrypted_content"], "opaque");
        let chat = build_upstream_payload("openai-chat", &req, "m");
        assert!(chat["messages"].as_array().unwrap()
            .iter().any(|m| m["reasoning_content"] == "plan"));
        // Anthropic thinking needs its signature to replay.
        let req = parse_client_request(
            ClientFormat::Anthropic,
            &json!({"model":"m","max_tokens":10,"messages":[
                {"role":"assistant","content":[
                    {"type":"thinking","thinking":"deep","signature":"sig123"},
                    {"type":"text","text":"answer"}]},
                {"role":"user","content":"next"}]}),
        );
        let anthropic = build_upstream_payload("anthropic", &req, "m");
        assert_eq!(anthropic["messages"][0]["content"][0]["signature"], "sig123");
    }

    #[test]
    fn structured_output_conversions() {
        let rf = json!({"type":"json_schema","json_schema":{"name":"x","strict":true,
            "schema":{"type":"object","properties":{"a":{"type":"integer"}}}}});
        let req = parse_client_request(
            ClientFormat::Chat,
            &json!({"model":"m","messages":[{"role":"user","content":"hi"}],
                    "response_format": rf}),
        );
        let responses = build_upstream_payload("responses", &req, "m");
        assert_eq!(responses["text"]["format"]["type"], "json_schema");
        assert_eq!(responses["text"]["format"]["name"], "x");
        let anthropic = build_upstream_payload("anthropic", &req, "m");
        assert_eq!(anthropic["output_config"]["format"]["type"], "json_schema");
        let gemini = build_upstream_payload("gemini", &req, "m");
        assert_eq!(gemini["generationConfig"]["responseMimeType"], "application/json");
        assert!(gemini["generationConfig"]["responseSchema"].is_object());
        // Responses text.format parses back to canonical.
        let req2 = parse_client_request(
            ClientFormat::Responses,
            &json!({"model":"m","input":"hi","text":{"format":
                {"type":"json_schema","name":"y","schema":{"type":"object"}}}}),
        );
        assert_eq!(req2.response_format.unwrap()["json_schema"]["name"], "y");
    }

    #[test]
    fn streaming_anthropic_text_to_chat_frames() {
        let mut writer = ClientStreamWriter::new(ClientFormat::Chat, "anthropic/claude");
        let mut frames = writer.start();
        for d in parse_stream_event(
            "anthropic",
            Some("content_block_delta"),
            &json!({"type":"content_block_delta","index":0,
                "delta":{"type":"text_delta","text":"hello"}}),
        ) {
            frames.extend(writer.delta(&d));
        }
        frames.extend(writer.finish(Some("stop"), None));
        let all = frames.join("");
        assert!(all.contains("hello"));
        assert!(all.contains("[DONE]"));
    }

    #[test]
    fn freemodels_payload_and_tool_emulation() {
        let req = parse_client_request(
            ClientFormat::Chat,
            &json!({"model":"gpt-6-astra","messages":[
                {"role":"system","content":"Be brief."},
                {"role":"user","content":"Read the file."}],
                "tools":[{"type":"function","function":{"name":"read_file",
                    "description":"Read a file","parameters":{"type":"object",
                    "properties":{"path":{"type":"string"}}}}}]}),
        );
        let payload = build_upstream_payload("freemodels", &req, "gpt-6-astra");
        assert_eq!(payload["modelId"], "gpt-6-astra");
        assert_eq!(payload["stream"], true);
        assert_eq!(payload["deepSearch"], false);
        assert_eq!(payload["thinking"], false);
        let msgs = payload["messages"].as_array().unwrap();
        assert_eq!(msgs[0]["role"], "system");
        assert!(msgs[1]["content"].as_str().unwrap().contains("read_file"));
        assert!(msgs[1]["content"].as_str().unwrap().contains("tool_calls"));
        // Emulated reply parses back; unknown tools are rejected.
        let calls = parse_tool_calls(
            "{\"tool_calls\":[{\"name\":\"read_file\",\"arguments\":{\"path\":\"a.txt\"}}]}",
            &req.tools).unwrap();
        assert_eq!(calls[0].name, "read_file");
        assert!(calls[0].arguments.contains("a.txt"));
        assert!(parse_tool_calls(
            "{\"tool_calls\":[{\"name\":\"rm_rf\",\"arguments\":{}}]}", &req.tools).is_none());
        assert!(parse_tool_calls("plain answer", &req.tools).is_none());
        // Aggregated response shape.
        let res = parse_upstream_response("freemodels", &json!({
            "model":"gpt-6-astra","choices":[{"message":{"role":"assistant",
            "content":"OK"},"finish_reason":"stop"}]}), "gpt-6-astra");
        assert_eq!(res.text, "OK");
        assert_eq!(res.finish_reason, "stop");
    }
}
