# Urmate Local Gateway

**Local AI gateway & universal LLM proxy in Rust + Svelte** — use Claude, Gemini, DeepSeek, Kimi, Qwen, GLM, Groq, Ollama and 60+ providers with Codex, Claude Code, Cursor, Cline and any OpenAI-compatible tool. Fast native Rust backend, dark glass dashboard, desktop app scaffold, SDKs and client bridges.

![Dashboard](design/media-generation-ui-design-mockup-desktop-dashb-0-4db1a18e-cf0a-413b-af30-f18898031021.webp)

## Features
- **Rust gateway** (axum/tokio) on `127.0.0.1:20200`: OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, Gemini (`/v1beta`) and Ollama (`/api/*`) inbound — streaming + tool calls, embeddings, images, combos with failover/weighted routing, key pools, quota/pricing, OAuth PKCE/device, MCP stdio mode
- **Codex bridge**: ready-to-paste provider config (openai-chat + responses adapters), model routing, exec tool-call passthrough verified by tests
- **61 provider presets** incl. OpenAI, Anthropic, Gemini, xAI, DeepSeek, OpenRouter, Ollama, LM Studio, MuseAI Local; model discovery
- **Svelte dashboard**: dark black + pink/red glass design — 31 pages: Overview, Providers, Models, Combos, Usage, Clients, Playground, Connections, Bridges, Remote Link/Workspace, Sessions, Subagents, Logs, Debug, Advisor, Storage, Startup, Profiles, Compatibility, Catalog, Accounts, Importers, Protocols, Messaging, Delegation, Lab, Tray, Advanced, Settings — i18n en/hi/es, classic theme
- **CLI `ulg`**: start/stop, gui, init, status/health/ready, provider, combo, account, connect, service, shim, update, uninstall, capabilities, doctor, telemetry, alias, catalog, profile, lab, mcp
- **Bridges**: Codex, Claude Code, Cursor, Cline, OpenCode, Continue, Aider config snippets
- **SDKs**: JavaScript/TypeScript + Python (`sdk/`)
- **Desktop**: Tauri scaffold (`desktop/`)
- **Skills**: agent skill pack (`skills/`)
- Config `~/.urmate-gateway/config.json`, keys masked, usage/logs, gateway API-key auth

## Quick start
```bash
./scripts/install.sh   # builds Rust gateway, installs ulg
ulg start              # gateway + dashboard http://127.0.0.1:20200
```
Dev: `./scripts/dev.sh` · Build: `./scripts/build.sh`

## API
| Endpoint | Format |
|---|---|
| POST /v1/chat/completions | OpenAI Chat |
| POST /v1/responses | OpenAI Responses |
| POST /v1/messages | Anthropic Messages |
| GET /v1/models | model list (provider/model) |
| GET /healthz, /readyz | health/readiness |
| POST /v1/embeddings, /v1/images/generations | relay |
| /v1beta/models/*:generateContent | Gemini |
| /api/chat, /api/generate, /api/tags | Ollama |
| /api/* | management (providers, combos, usage, quota, pricing, bridges…) |

Full feature map: [FEATURE_INVENTORY.md](FEATURE_INVENTORY.md)

## Author
Gaurav Kumar Yadav · [urmate.tech](https://urmate.tech) · [flyingdarkdev.com](https://flyingdarkdev.com) · gaurav@urmate.tech · [GitHub](https://github.com/xgauravyaduvanshii)

MIT License © 2026 Gaurav Kumar Yadav
