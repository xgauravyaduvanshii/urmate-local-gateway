//! Client "bridge" config snippets: ready-to-paste setup for Codex,
//! Claude Code, Cursor, Cline, OpenCode, Continue, Aider, Roo Code, Zed
//! and the OpenAI/Anthropic SDKs, all pointing at this gateway.
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

use serde_json::{json, Value};

pub struct BridgeContext {
    /// e.g. http://127.0.0.1:20200
    pub origin: String,
    /// provider/model the client should request, e.g. "openai/gpt-4o"
    pub model: String,
    /// Whether gateway API keys are configured (auth on).
    pub auth_enabled: bool,
}

impl BridgeContext {
    pub fn v1(&self) -> String {
        format!("{}/v1", self.origin.trim_end_matches('/'))
    }
    fn key_placeholder(&self) -> &'static str {
        if self.auth_enabled {
            "<your-ulg-gateway-key>"
        } else {
            "ulg-local"
        }
    }
}

fn bridge(
    id: &str,
    name: &str,
    description: &str,
    format: &str,
    filename: &str,
    path: &str,
    language: &str,
    content: String,
    install: &str,
    notes: &[&str],
) -> Value {
    json!({
        "id": id,
        "name": name,
        "description": description,
        "format": format,
        "filename": filename,
        "path": path,
        "language": language,
        "content": content.clone(),
        "snippet": content,
        "install": install,
        "notes": notes,
    })
}

/// Codex `config.toml` for one wire API. `wire_api = "responses"` is what
/// current Codex uses (POST /v1/responses); `"chat"` is for older builds
/// (POST /v1/chat/completions). Both are served by this gateway, and the
/// model is routed as `provider/model` to any configured provider —
/// including providers whose own dialect is Anthropic or Gemini, with
/// tool calls translated in both directions.
pub fn codex_config(ctx: &BridgeContext, wire_api: &str) -> String {
    // Responses wire API also speaks WebSocket mode: Codex upgrades
    // GET {base_url}/responses. The gateway serves that upgrade, so
    // advertise it (chat wire API has no WebSocket transport).
    let ws_lines = if wire_api == "responses" {
        "requires_openai_auth = false\nsupports_websockets = true\n"
    } else {
        ""
    };
    format!(
        r#"# Urmate Local Gateway — Codex provider (wire_api = "{wire_api}")
# Paste into ~/.codex/config.toml, then: export ULG_API_KEY="{key}"
model = "{model}"
model_provider = "urmate"

[model_providers.urmate]
name = "Urmate Local Gateway"
base_url = "{v1}"
env_key = "ULG_API_KEY"
wire_api = "{wire_api}"
{ws_lines}"#,
        key = ctx.key_placeholder(),
        model = ctx.model,
        v1 = ctx.v1(),
        ws_lines = ws_lines,
    )
}

pub fn bridges(ctx: &BridgeContext) -> Vec<Value> {
    let v1 = ctx.v1();
    let origin = ctx.origin.trim_end_matches('/');
    let model = &ctx.model;
    let key = ctx.key_placeholder();
    let auth_note = if ctx.auth_enabled {
        "Replace <your-ulg-gateway-key> with a gateway key from the dashboard (Keys page)."
    } else {
        "No gateway keys are configured, so any key value works; create one in the dashboard to turn auth on."
    };

    let codex_responses = codex_config(ctx, "responses");
    let codex_chat = codex_config(ctx, "chat");
    let mut codex = bridge(
        "codex",
        "Codex",
        "Muse CLI via a custom model provider. Responses wire API (recommended) and Chat wire API (older Codex) are both served; tool calls (exec/shell) pass through with translation to any provider dialect.",
        "toml",
        "config.toml",
        "~/.codex/config.toml",
        "toml",
        codex_responses.clone(),
        &format!(
            "mkdir -p ~/.codex\ncat >> ~/.codex/config.toml <<'EOF'\n{codex_responses}EOF\nexport ULG_API_KEY=\"{key}\"\ncodex --model \"{model}\""
        ),
        &[
            "Preferred: dashboard Overview/Clients -> Codex -> Connect Codex (or `ulg codex connect`) writes ~/.codex/config.toml + the urmate profile + a generated model catalog of every enabled model, with backup/restore; `ulg codex reload-models` refreshes the picker and `ulg codex shim install` installs a launcher wrapper. This snippet is the manual fallback (single model, no catalog).",
            "Model routing: use \"provider/model\" (e.g. anthropic/claude-sonnet-4-20250514) — the gateway routes to that provider and translates Responses <-> its dialect, tool calls included.",
            "wire_api = \"responses\" needs POST /v1/responses (current Codex). Older Codex builds use wire_api = \"chat\" (POST /v1/chat/completions); that config is in variants.chat.",
            auth_note,
        ],
    );
    codex["variants"] = json!({
        "responses": {
            "wireApi": "responses",
            "endpoint": format!("{v1}/responses"),
            "content": codex_responses,
            "snippet": codex_responses,
        },
        "chat": {
            "wireApi": "chat",
            "endpoint": format!("{v1}/chat/completions"),
            "content": codex_chat,
            "snippet": codex_chat,
        },
    });
    codex["env"] = json!({"ULG_API_KEY": key});
    codex["model"] = json!(model);
    codex["baseUrl"] = json!(v1);

    vec![
        codex,
        bridge(
            "claude-code",
            "Claude Code",
            "Anthropic Messages API (POST /v1/messages) served by the gateway; route to any provider with provider/model.",
            "json",
            "settings.json",
            "~/.claude/settings.json",
            "json",
            format!(
                r#"{{
  "env": {{
    "ANTHROPIC_BASE_URL": "{origin}",
    "ANTHROPIC_AUTH_TOKEN": "{key}",
    "ANTHROPIC_MODEL": "{model}",
    "ANTHROPIC_SMALL_FAST_MODEL": "{model}"
  }}
}}"#
            ),
            &format!(
                "export ANTHROPIC_BASE_URL=\"{origin}\"\nexport ANTHROPIC_AUTH_TOKEN=\"{key}\"\nexport ANTHROPIC_MODEL=\"{model}\"\nclaude"
            ),
            &[
                "ANTHROPIC_BASE_URL is the gateway origin (no /v1 suffix); Claude Code appends /v1/messages itself.",
                auth_note,
            ],
        ),
        bridge(
            "cursor",
            "Cursor",
            "OpenAI-compatible base URL override in Cursor Settings > Models.",
            "text",
            "Cursor Settings > Models",
            "",
            "text",
            format!(
                "Override OpenAI Base URL: {v1}\nOpenAI API Key: {key}\nModel: {model}\n(Enable the custom model name above in the model list.)"
            ),
            "",
            &[auth_note],
        ),
        bridge(
            "cline",
            "Cline",
            "VS Code Cline extension, OpenAI Compatible provider.",
            "json",
            "cline settings",
            "",
            "json",
            format!(
                r#"{{
  "apiProvider": "openai",
  "openAiBaseUrl": "{v1}",
  "openAiApiKey": "{key}",
  "openAiModelId": "{model}"
}}"#
            ),
            "",
            &["In Cline: API Provider = OpenAI Compatible, then paste base URL, key and model id.", auth_note],
        ),
        bridge(
            "roo-code",
            "Roo Code",
            "VS Code Roo Code extension, OpenAI Compatible provider.",
            "json",
            "roo code settings",
            "",
            "json",
            format!(
                r#"{{
  "apiProvider": "openai",
  "openAiBaseUrl": "{v1}",
  "openAiApiKey": "{key}",
  "openAiModelId": "{model}"
}}"#
            ),
            "",
            &[auth_note],
        ),
        bridge(
            "opencode",
            "OpenCode",
            "opencode.json custom provider via @ai-sdk/openai-compatible.",
            "json",
            "opencode.json",
            "~/.config/opencode/opencode.json",
            "json",
            format!(
                r#"{{
  "$schema": "https://opencode.ai/config.json",
  "provider": {{
    "urmate": {{
      "npm": "@ai-sdk/openai-compatible",
      "name": "Urmate Local Gateway",
      "options": {{
        "baseURL": "{v1}",
        "apiKey": "{key}"
      }},
      "models": {{
        "{model}": {{ "name": "{model}" }}
      }}
    }}
  }},
  "model": "urmate/{model}"
}}"#
            ),
            &format!("opencode --model \"urmate/{model}\""),
            &[auth_note],
        ),
        bridge(
            "continue",
            "Continue",
            "Continue (VS Code / JetBrains) config.yaml model entry.",
            "yaml",
            "config.yaml",
            "~/.continue/config.yaml",
            "yaml",
            format!(
                "name: Urmate Local Gateway\nversion: 0.0.1\nschema: v1\nmodels:\n  - name: {model}\n    provider: openai\n    model: {model}\n    apiBase: {v1}\n    apiKey: {key}\n    roles:\n      - chat\n      - edit\n      - apply\n"
            ),
            "",
            &[auth_note],
        ),
        bridge(
            "aider",
            "Aider",
            "Aider CLI against the OpenAI-compatible endpoint.",
            "shell",
            ".aider.conf.yml / shell",
            "",
            "bash",
            format!(
                "export OPENAI_API_BASE=\"{v1}\"\nexport OPENAI_API_KEY=\"{key}\"\naider --model \"openai/{model}\""
            ),
            &format!("aider --openai-api-base \"{v1}\" --openai-api-key \"{key}\" --model \"openai/{model}\""),
            &[auth_note],
        ),
        bridge(
            "zed",
            "Zed",
            "Zed editor assistant with an OpenAI-compatible provider.",
            "json",
            "settings.json",
            "~/.config/zed/settings.json",
            "json",
            format!(
                r#"{{
  "language_models": {{
    "openai_compatible": {{
      "Urmate Local Gateway": {{
        "api_url": "{v1}",
        "available_models": [
          {{ "name": "{model}", "max_tokens": 200000 }}
        ]
      }}
    }}
  }},
  "assistant": {{
    "default_model": {{
      "provider": "Urmate Local Gateway",
      "model": "{model}"
    }}
  }}
}}"#
            ),
            &format!("export URMATE_LOCAL_GATEWAY_API_KEY=\"{key}\""),
            &[auth_note],
        ),
        bridge(
            "openai-sdk",
            "OpenAI SDK (Python / JS)",
            "Official OpenAI SDKs pointed at the gateway (Chat + Responses).",
            "python",
            "example.py",
            "",
            "python",
            format!(
                "from openai import OpenAI\n\nclient = OpenAI(base_url=\"{v1}\", api_key=\"{key}\")\nresp = client.chat.completions.create(\n    model=\"{model}\",\n    messages=[{{\"role\": \"user\", \"content\": \"Hello\"}}],\n)\nprint(resp.choices[0].message.content)\n\n# Responses API (same gateway):\n# resp = client.responses.create(model=\"{model}\", input=\"Hello\")\n"
            ),
            "",
            &[auth_note],
        ),
        bridge(
            "anthropic-sdk",
            "Anthropic SDK (Python / JS)",
            "Official Anthropic SDK pointed at the gateway (Messages API).",
            "python",
            "example.py",
            "",
            "python",
            format!(
                "from anthropic import Anthropic\n\nclient = Anthropic(base_url=\"{origin}\", api_key=\"{key}\")\nmsg = client.messages.create(\n    model=\"{model}\",\n    max_tokens=1024,\n    messages=[{{\"role\": \"user\", \"content\": \"Hello\"}}],\n)\nprint(msg.content[0].text)\n"
            ),
            "",
            &["base_url is the gateway origin (no /v1 suffix).", auth_note],
        ),

        bridge(
            "claude-desktop",
            "Claude Desktop",
            "Claude Desktop app profile pointing at the gateway (Anthropic Messages).",
            "json",
            "claude_desktop_config.json",
            "~/.config/Claude/claude_desktop_config.json",
            "json",
            format!(
                r#"{{
  "urmateGateway": {{
    "baseUrl": "{origin}",
    "apiKey": "{key}",
    "model": "{model}"
  }}
}}"#
            ),
            "",
            &["Written by ulg connect claude-desktop with snapshot/restore.", auth_note],
        ),
        bridge(
            "copilot",
            "Copilot (VS Code BYOK)",
            "VS Code Copilot bring-your-own-key style settings pointing at the gateway.",
            "json",
            "settings.json",
            "~/.config/Code/User/settings.json",
            "json",
            format!(
                r#"{{
  "github.copilot.chat.byok.baseUrl": "{v1}",
  "github.copilot.chat.byok.apiKey": "{key}",
  "github.copilot.chat.byok.model": "{model}"
}}"#
            ),
            "",
            &["BYOK availability depends on the Copilot build/plan; settings are merged, never replacing your file.", auth_note],
        ),
        bridge(
            "grok",
            "Grok CLI",
            "Grok CLI config.toml with a custom provider pointing at the gateway.",
            "toml",
            "config.toml",
            "~/.grok/config.toml",
            "toml",
            format!(
                "# Urmate Local Gateway — Grok provider\nmodel = \"{model}\"\nbase_url = \"{v1}\"\napi_key_env = \"ULG_API_KEY\"\n"
            ),
            &format!("export ULG_API_KEY={key}"),
            &[auth_note],
        ),
        bridge(
            "antigravity",
            "Antigravity",
            "Antigravity editor settings with an OpenAI-compatible provider.",
            "json",
            "settings.json",
            "~/.config/antigravity/settings.json",
            "json",
            format!(
                r#"{{
  "urmateGateway": {{
    "baseUrl": "{v1}",
    "apiKey": "{key}",
    "model": "{model}"
  }}
}}"#
            ),
            "",
            &[auth_note],
        ),
        bridge(
            "chatgpt-desktop",
            "ChatGPT Desktop (experimental)",
            "Experimental profile for ChatGPT Desktop; no official custom-endpoint support is assumed.",
            "json",
            "urmate-gateway.json",
            "~/.config/chatgpt-desktop/urmate-gateway.json",
            "json",
            format!(
                r#"{{
  "experimental": true,
  "baseUrl": "{v1}",
  "apiKey": "{key}",
  "model": "{model}"
}}"#
            ),
            "",
            &["Experimental: writes a profile file only; the desktop app may ignore it.", auth_note],
        ),
        bridge(
            "env",
            "Generic environment variables",
            "For any OpenAI/Anthropic-compatible tool.",
            "shell",
            ".env",
            "",
            "bash",
            format!(
                "OPENAI_BASE_URL={v1}\nOPENAI_API_BASE={v1}\nOPENAI_API_KEY={key}\nANTHROPIC_BASE_URL={origin}\nANTHROPIC_AUTH_TOKEN={key}\nULG_API_KEY={key}\nULG_MODEL={model}\n"
            ),
            "",
            &[auth_note],
        ),
    ]
}

pub const CONNECTABLE: [&str; 13] = [
    "codex", "claude-code", "claude-desktop", "cursor", "cline", "continue",
    "aider", "opencode", "copilot", "grok", "antigravity", "chatgpt-desktop", "zed",
];

pub fn bridges_payload(ctx: &BridgeContext) -> Value {
    json!({
        "baseUrl": ctx.v1(),
        "origin": ctx.origin.trim_end_matches('/'),
        "model": ctx.model,
        "authEnabled": ctx.auth_enabled,
        "connectable": CONNECTABLE,
        "bridges": bridges(ctx).into_iter().map(|mut b| {
            let id = b["id"].as_str().unwrap_or("").to_string();
            b["connectable"] = json!(CONNECTABLE.contains(&id.as_str()));
            b["experimental"] = json!(id == "chatgpt-desktop");
            b
        }).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> BridgeContext {
        BridgeContext {
            origin: "http://127.0.0.1:20200".into(),
            model: "anthropic/claude-sonnet-4-20250514".into(),
            auth_enabled: false,
        }
    }

    #[test]
    fn codex_bridge_ready_to_paste() {
        let all = bridges(&ctx());
        let codex = all.iter().find(|b| b["id"] == "codex").unwrap();
        let content = codex["content"].as_str().unwrap();
        assert!(content.contains("[model_providers.urmate]"));
        assert!(content.contains("base_url = \"http://127.0.0.1:20200/v1\""));
        assert!(content.contains("wire_api = \"responses\""));
        assert!(content.contains("env_key = \"ULG_API_KEY\""));
        assert!(content.contains("model = \"anthropic/claude-sonnet-4-20250514\""));
        assert!(content.contains("model_provider = \"urmate\""));
        let chat = codex["variants"]["chat"]["content"].as_str().unwrap();
        assert!(chat.contains("wire_api = \"chat\""));
        assert!(codex["install"].as_str().unwrap().contains("~/.codex/config.toml"));
    }

    #[test]
    fn all_expected_clients_present() {
        let all = bridges(&ctx());
        for id in ["codex", "claude-code", "cursor", "cline", "opencode", "continue",
                   "aider", "roo-code", "zed", "openai-sdk", "anthropic-sdk", "env"] {
            assert!(all.iter().any(|b| b["id"] == id), "missing bridge {id}");
        }
        let claude = all.iter().find(|b| b["id"] == "claude-code").unwrap();
        assert!(claude["content"].as_str().unwrap().contains("\"ANTHROPIC_BASE_URL\": \"http://127.0.0.1:20200\""));
    }
}
