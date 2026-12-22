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


## Download

[![Download Chrome Extension](https://img.shields.io/badge/Download-Chrome%20Extension-ff2e88?style=for-the-badge&logo=googlechrome&logoColor=white)](https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases/download/v0.3.0/urmate-museai-cookie-sync-v3.0.0.zip)
[![Download Desktop App](https://img.shields.io/badge/Download-Desktop%20App%20%28Windows%20%2F%20macOS%20%2F%20Linux%29-ff1e1e?style=for-the-badge)](https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases/tag/v0.3.0)
[![GitHub Release](https://img.shields.io/github/v/release/xgauravyaduvanshii/urmate-local-gateway?style=for-the-badge&color=ff2e88)](https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases)

### Install the Chrome extension (MuseAI cookie sync)
1. Download `urmate-museai-cookie-sync-v3.0.0.zip` from the release above and unzip it.
2. Open `chrome://extensions` in Chrome.
3. Turn on **Developer mode** (top right).
4. Click **Load unpacked** and select the unzipped folder.
5. Open the extension, set your gateway URL (`http://127.0.0.1:20200`) and the same sync password you set in the dashboard MuseAI page, then enable auto-sync.


#### Optional: use your own tunl tunnel (safest remote option)

If the gateway runs on another machine (for example a VPS) and the
extension runs in your browser, you can reach the gateway through your
own [tunl](https://urmate.tech) tunnel instead of exposing the port.
Your cookie is still only sent to your own gateway URL, protected by
your sync password.

1. Install the tunl CLI:

   ```bash
   npm i -g @urmatetech/tunl-cli
   ```

   Developers can also embed tunnels in their own apps with the
   `@urmatetech/tunl-sdk` package (`startTunnel({ port, subdomain })`,
   token via `TUNNEL_TOKEN`).

2. Log in once (device-code flow, or set a token):

   ```bash
   tunl login
   # or: export TUNNEL_TOKEN=<your-token>
   ```

3. Start a tunnel to the gateway port with a fixed subdomain so the
   URL never changes:

   ```bash
   tunl http --port 20200 --subdomain my-gateway
   # Public URL: https://my-gateway.tunl.cloud
   ```

4. In the extension, set the gateway URL to
   `https://my-gateway.tunl.cloud` (instead of `http://127.0.0.1:20200`)
   and keep the same sync password.

Atomic restart helper (keeps the same subdomain/URL, new tunnel is
verified healthy before the old one stops):

```bash
TUNL_SUBDOMAIN=my-gateway ./scripts/tunl-atomic-restart.sh start
TUNL_SUBDOMAIN=my-gateway ./scripts/tunl-atomic-restart.sh restart
TUNL_SUBDOMAIN=my-gateway ./scripts/tunl-atomic-restart.sh status
```

Desktop installers (unsigned) for Windows (.msi/.exe), macOS (.dmg + menu-bar companion) and Linux (.AppImage/.deb/.rpm) are on the [releases page](https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases/tag/v0.3.0).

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
