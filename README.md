![Urmate Local Gateway](design/hero-banner-final.webp)

# Urmate Local Gateway

**Local AI gateway & universal LLM proxy in Rust + Svelte** — with **MuseAI built in** (chat, image, video and 1,298 voices from muse.ai), plus Claude, Gemini, DeepSeek, Kimi, Qwen, GLM, Groq, Ollama and 60+ providers with Codex, Claude Code, Cursor, Cline and any OpenAI-compatible tool. Fast native Rust backend, dark glass dashboard, desktop app scaffold, SDKs and client bridges.

![Dashboard](design/media-generation-ui-design-mockup-desktop-dashb-0-4db1a18e-cf0a-413b-af30-f18898031021.webp)

## ✦ NEW — MuseAI, built in (top feature)

MuseAI is now part of the gateway: a single-file OpenAI-compatible API for
[muse.ai](https://muse.ai) (`museai/museai_api.py`) that the gateway runs
and manages as a local sidecar — no separate server to babysit.

- **Chat** with streaming + tool calling (`museai/museai-chat`), **image**
  generation (`museai-image`), **video** generation (`museai-video`) and
  **text-to-speech in 1,298 voices** (`museai-tts`, catalog in `museai/voices.json`)
- **Dashboard MuseAI page** (first in the nav): start/stop, status, voice
  picker with search, and chat / image / video / voice-call tools
- **Auto-registered provider**: starting MuseAI inserts it as the first
  provider, so its four models lead `GET /v1/models` for Codex, Claude Code,
  Cursor and every OpenAI-compatible client
- **Cookie auto-sync**: set a sync password on the MuseAI page and install the
  **Urmate MuseAI Cookie Sync** Chrome extension (`extension/`) — your
  muse.ai cookie stays fresh automatically (password-protected, stored only
  in `~/.urmate-gateway/museai/`, never in the repo)
- Management API: `/api/museai/status|start|stop|config|sync-password|cookie-sync|voices|chat|image|video|tts`

Setup: `pip install cryptography`, start the gateway, open the **MuseAI**
page, sync your cookie, press **Start MuseAI**. Full guide:
[museai/README.md](museai/README.md) · Extension: [extension/README.md](extension/README.md)

## Features
- **MuseAI (built-in, top feature)**: managed muse.ai sidecar — chat/tools, image, video, TTS with 1,298 voices, cookie-sync extension, models first in `/v1/models` (see above)
- **Rust gateway** (axum/tokio) on `127.0.0.1:20200`: OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, Gemini (`/v1beta`) and Ollama (`/api/*`) inbound — streaming + tool calls, embeddings, images, combos with failover/weighted routing, key pools, quota/pricing, OAuth PKCE/device, MCP stdio mode
- **Codex bridge**: ready-to-paste provider config (openai-chat + responses adapters), model routing, exec tool-call passthrough verified by tests
- **61 provider presets** incl. OpenAI, Anthropic, Gemini, xAI, DeepSeek, OpenRouter, Ollama, LM Studio, MuseAI Local; model discovery
- **Svelte dashboard**: dark black + pink/red glass design — 32 pages: MuseAI, Overview, Providers, Models, Combos, Usage, Clients, Playground, Connections, Bridges, Remote Link/Workspace, Sessions, Subagents, Logs, Debug, Advisor, Storage, Startup, Profiles, Compatibility, Catalog, Accounts, Importers, Protocols, Messaging, Delegation, Lab, Tray, Advanced, Settings — i18n en/hi/es, classic theme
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


## Design gallery
![Hero banner 2](design/hero-banner-2.webp)
![Hero banner 3](design/hero-banner-3.webp)
![Hero banner 4](design/hero-banner-4.webp)
![Chat design](design/chat-design-gateway.webp)
![Testing design](design/testing-design.webp)

## Author
Gaurav Kumar Yadav · [urmate.tech](https://urmate.tech) · [flyingdarkdev.com](https://flyingdarkdev.com) · gaurav@urmate.tech · [GitHub](https://github.com/xgauravyaduvanshii)

MIT License © 2026 Gaurav Kumar Yadav
