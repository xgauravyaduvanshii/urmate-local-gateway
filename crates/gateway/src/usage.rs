//! Usage + log persistence as JSONL in the gateway home
//! (`usage.jsonl`, `logs.jsonl`), capped in memory at the last 500 each.
//! Owner: Gaurav Kumar Yadav — urmate.tech, MIT.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

use crate::util::now_iso;

pub const MAX_ENTRIES: usize = 500;
pub const MAX_LOGS: usize = 500;

pub struct UsageStore {
    home: PathBuf,
    pub entries: Vec<Value>,
    pub logs: Vec<Value>,
}

fn read_jsonl(path: &std::path::Path, cap: usize) -> Vec<Value> {
    let Ok(raw) = std::fs::read_to_string(path) else { return Vec::new() };
    let mut out: Vec<Value> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    if out.len() > cap {
        out = out.split_off(out.len() - cap);
    }
    out
}

fn append_jsonl(path: &std::path::Path, value: &Value) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{value}");
    }
}

impl UsageStore {
    pub fn new(home: PathBuf) -> Self {
        let mut entries = read_jsonl(&home.join("usage.jsonl"), MAX_ENTRIES);
        if entries.is_empty() {
            // Migrate view of the Node build's usage.json if present.
            if let Ok(raw) = std::fs::read_to_string(home.join("usage.json")) {
                if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                    if let Some(Value::Array(items)) = v.get("entries") {
                        entries = items.clone();
                        if entries.len() > MAX_ENTRIES {
                            entries = entries.split_off(entries.len() - MAX_ENTRIES);
                        }
                    }
                }
            }
        }
        let logs = read_jsonl(&home.join("logs.jsonl"), MAX_LOGS);
        UsageStore { home, entries, logs }
    }

    pub fn record(&mut self, mut entry: Value) {
        if let Value::Object(ref mut m) = entry {
            m.entry("ts".to_string()).or_insert_with(|| json!(now_iso()));
        }
        append_jsonl(&self.home.join("usage.jsonl"), &entry);
        self.entries.push(entry.clone());
        if self.entries.len() > MAX_ENTRIES {
            self.entries = self.entries.split_off(self.entries.len() - MAX_ENTRIES);
        }
        let status = entry.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
        let fmt = entry.get("clientFormat").and_then(|v| v.as_str()).unwrap_or("-");
        let provider = entry.get("provider").and_then(|v| v.as_str()).unwrap_or("-");
        let model = entry.get("model").and_then(|v| v.as_str()).unwrap_or("-");
        let latency = entry.get("latencyMs").and_then(|v| v.as_i64()).unwrap_or(0);
        let error = entry.get("error").and_then(|v| v.as_str()).unwrap_or("");
        let message = format!(
            "{fmt} {provider}/{model} -> {status} in {latency}ms{}",
            if error.is_empty() { String::new() } else { format!(" ({error})") }
        );
        self.log(
            if status >= 400 { "error" } else { "info" },
            &message,
            json!({
                "model": entry.get("displayModel").cloned().unwrap_or_else(|| json!(model)),
                "provider": provider,
                "status": status,
                "latencyMs": latency,
                "method": "POST",
                "path": match fmt {
                    "anthropic" => "/v1/messages",
                    "responses" => "/v1/responses",
                    _ => "/v1/chat/completions",
                },
                "promptTokens": entry.get("promptTokens").cloned().unwrap_or(json!(0)),
                "completionTokens": entry.get("completionTokens").cloned().unwrap_or(json!(0)),
                "totalTokens": entry.get("totalTokens").cloned().unwrap_or(json!(0)),
                "costUsd": entry.get("costUsd").cloned().unwrap_or(json!(0)),
            }),
        );
    }

    pub fn log(&mut self, level: &str, message: &str, meta: Value) {
        let ts = now_iso();
        let mut entry = json!({"ts": ts, "time": ts, "level": level, "message": message, "status": 200});
        if let (Value::Object(m), Value::Object(extra)) = (&mut entry, meta) {
            for (k, v) in extra {
                m.insert(k, v);
            }
        }
        append_jsonl(&self.home.join("logs.jsonl"), &entry);
        self.logs.push(entry);
        if self.logs.len() > MAX_LOGS {
            self.logs = self.logs.split_off(self.logs.len() - MAX_LOGS);
        }
    }

    pub fn summary(&self) -> Value {
        let (mut errors, mut prompt, mut completion, mut total, mut latency) = (0i64, 0i64, 0i64, 0i64, 0i64);
        let mut cost = 0f64;
        let mut by_provider: BTreeMap<String, Value> = BTreeMap::new();
        let mut by_model: BTreeMap<String, Value> = BTreeMap::new();
        let mut by_day: BTreeMap<String, Value> = BTreeMap::new();
        let bump = |map: &mut BTreeMap<String, Value>, key: &str, tokens: i64, is_error: bool, entry_cost: f64| {
            let e = map
                .entry(key.to_string())
                .or_insert_with(|| json!({"requests":0,"errors":0,"totalTokens":0,"costUsd":0.0}));
            e["requests"] = json!(e["requests"].as_i64().unwrap_or(0) + 1);
            e["totalTokens"] = json!(e["totalTokens"].as_i64().unwrap_or(0) + tokens);
            e["costUsd"] = json!(e["costUsd"].as_f64().unwrap_or(0.0) + entry_cost);
            if is_error {
                e["errors"] = json!(e["errors"].as_i64().unwrap_or(0) + 1);
            }
        };
        for e in &self.entries {
            let status = e.get("status").and_then(|v| v.as_i64()).unwrap_or(0);
            let is_error = status >= 400;
            if is_error {
                errors += 1;
            }
            prompt += e.get("promptTokens").and_then(|v| v.as_i64()).unwrap_or(0);
            completion += e.get("completionTokens").and_then(|v| v.as_i64()).unwrap_or(0);
            let tokens = e.get("totalTokens").and_then(|v| v.as_i64()).unwrap_or(0);
            total += tokens;
            latency += e.get("latencyMs").and_then(|v| v.as_i64()).unwrap_or(0);
            cost += e.get("costUsd").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let provider = e.get("provider").and_then(|v| v.as_str()).unwrap_or("unknown");
            bump(&mut by_provider, provider, tokens, is_error, e.get("costUsd").and_then(|v| v.as_f64()).unwrap_or(0.0));
            let model_key = e
                .get("displayModel")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    format!("{provider}/{}", e.get("model").and_then(|v| v.as_str()).unwrap_or(""))
                });
            bump(&mut by_model, &model_key, tokens, is_error, e.get("costUsd").and_then(|v| v.as_f64()).unwrap_or(0.0));
            let day = e.get("ts").and_then(|v| v.as_str()).unwrap_or("");
            if day.len() >= 10 {
                let day = &day[..10];
                let entry = by_day
                    .entry(day.to_string())
                    .or_insert_with(|| json!({"date":day,"requests":0,"totalTokens":0}));
                entry["requests"] = json!(entry["requests"].as_i64().unwrap_or(0) + 1);
                entry["totalTokens"] = json!(entry["totalTokens"].as_i64().unwrap_or(0) + tokens);
            }
        }
        let requests = self.entries.len() as i64;
        let avg_latency = if requests > 0 { latency / requests } else { 0 };
        let recent: Vec<Value> = self.entries.iter().rev().take(100).cloned().collect();
        let entries: Vec<Value> = self.entries.iter().rev().cloned().collect();
        json!({
            "totals": {"requests": requests, "errors": errors, "promptTokens": prompt,
                       "completionTokens": completion, "totalTokens": total,
                       "avgLatencyMs": avg_latency, "costUsd": cost},
            "byProvider": by_provider,
            "byModel": by_model,
            "requests": requests, "errors": errors, "promptTokens": prompt,
            "completionTokens": completion, "totalTokens": total,
            "avgLatencyMs": avg_latency, "costUsd": cost,
            "series": by_day.into_values().collect::<Vec<_>>(),
            "recent": recent,
            "entries": entries,
        })
    }
}
