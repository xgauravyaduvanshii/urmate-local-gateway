# Urmate Local Gateway — Rust backend + `ulg` CLI

By **Gaurav Kumar Yadav** — [urmate.tech](https://urmate.tech) · gaurav@urmate.tech · MIT

A local AI provider gateway. One endpoint on `127.0.0.1:10100` speaks
OpenAI Chat, OpenAI Responses and Anthropic Messages, and routes
`provider/model` to any of 61 built-in provider presets (OpenAI, Anthropic,
Gemini, xAI, DeepSeek, Kimi, Qwen, GLM, Groq, OpenRouter, Ollama, LM Studio,
Azure OpenAI, NVIDIA NIM, vLLM, MuseAI Local on `127.0.0.1:8766`, …),
translating between dialects — streaming and tool calls included.

## Run

```sh
cd crates
cargo run --release -- start          # gateway + dashboard on http://127.0.0.1:10100/
# or build once:
cargo build --release                 # binary: target/release/ulg
./target/release/ulg start --open
```

CLI: `ulg start | gui | init | status | providers [--presets] | models | bridges [client]`
(`ulg bridges codex` prints a ready-to-paste Codex `config.toml`.)

Config lives in `~/.urmate-gateway/config.json` (override with
`$URMATE_GATEWAY_HOME`); usage/logs append to `usage.jsonl` / `logs.jsonl`
there. Provider keys may also come from each preset's env var
(e.g. `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`). If gateway keys are created
(dashboard / `POST /api/keys`), `/v1/*` requires
`Authorization: Bearer <key>` or `x-api-key: <key>`.

The dashboard is served from `../dashboard/dist` when present
(`$URMATE_DASHBOARD_DIR` overrides); otherwise a placeholder page is served
and the API is fully available.

## API

Client APIs (model = `provider/model`, bare model, or the configured default):

- `GET  /healthz`
- `GET  /v1/models`
- `POST /v1/chat/completions` — OpenAI Chat
- `POST /v1/responses` — OpenAI Responses (Codex `wire_api = "responses"`)
- `POST /v1/messages` — Anthropic Messages (Claude Code)

Management API (dashboard):

- `GET /api/overview` · `GET /api/status` · `GET /api/usage` · `GET /api/logs`
- `GET|POST /api/providers`, `GET|PUT|PATCH|DELETE /api/providers/:id`
  (keys always masked), `POST /api/providers/test` (unsaved),
  `POST /api/providers/:id/test`, `POST /api/providers/:id/discover`
  (GET provider `/models`, saves discovered models)
- `GET /api/models` · `GET /api/presets`
- `GET|POST /api/keys`, `DELETE /api/keys/:id`
- `GET|PUT|PATCH|POST /api/settings`
- `GET|POST /api/bridges` — ready-to-paste client configs: Codex
  (Responses + Chat wire APIs, with install snippet), Claude Code, Cursor,
  Cline, Roo Code, OpenCode, Continue, Aider, Zed, OpenAI/Anthropic SDKs, env

## Codex

```sh
ulg bridges codex --model anthropic/claude-sonnet-4-20250514
```

prints (and `/api/bridges` returns) a `~/.codex/config.toml` snippet:

```toml
model = "anthropic/claude-sonnet-4-20250514"
model_provider = "urmate"

[model_providers.urmate]
name = "Urmate Local Gateway"
base_url = "http://127.0.0.1:10100/v1"
env_key = "ULG_API_KEY"
wire_api = "responses"
```

Codex tool calls (`exec_command`, …) pass through with translation to the
provider's dialect (Chat / Responses / Anthropic / Gemini), including
`function_call_output` roundtrips and streaming
`response.function_call_arguments.delta` events. Older Codex builds can use
the `variants.chat` config (`wire_api = "chat"`).

## Layout

```
crates/
  Cargo.toml            workspace
  gateway/
    Cargo.toml          lib `urmate_gateway` + bin `ulg`
    src/presets.rs      61 provider presets (base URL, dialect, env key)
    src/config.rs       ~/.urmate-gateway/config.json, masked keys
    src/translate.rs    Chat/Responses/Anthropic/Gemini translation + SSE writers
    src/upstream.rs     provider calls, SSE streaming, model discovery
    src/server.rs       axum server: /v1/*, /api/*, dashboard static hosting
    src/bridges.rs      client config snippets (Codex first)
    src/usage.rs        usage/logs JSONL
    src/main.rs         ulg CLI (clap)
    tests/codex_bridge.rs  mock-upstream e2e: Codex exec tool, roundtrip, streaming
```

## Test

```sh
cd crates && cargo test
```

Dependencies are pinned to Rust-1.75-compatible versions
(`rust-version = "1.75"`, `.cargo/config.toml` MSRV-fallback resolver,
committed `Cargo.lock`): axum 0.7, tokio 1.37, reqwest 0.11 (rustls),
serde/serde_json, clap 4.4, futures-util, bytes.
