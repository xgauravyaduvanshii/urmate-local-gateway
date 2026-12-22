![Urmate Local Gateway](design/hero-banner-final.webp)

# Urmate Local Gateway

**Local AI gateway & universal LLM proxy in Rust + Svelte** — with **MuseAI built in** (chat, image, video and 1,298 voices from muse.ai) **Gemini Web built in** (your gemini.google.com session as an OpenAI provider, no API key) **ChatGPT Web built in** (your chatgpt.com session, no API key) **Claude Web built in** (your claude.ai session, no API key) and **Grok Web built in** (your grok.com session, no API key), with multi-account rotation across all five web providers and a free no-key FreeModels preset, plus Claude, Gemini, DeepSeek, Kimi, Qwen, GLM, Groq, Ollama and 60+ providers with Codex, Claude Code, Cursor, Cline and any OpenAI-compatible tool. Fast native Rust backend, dark glass dashboard, desktop app scaffold, SDKs and client bridges.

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

## ✦ NEW — Gemini Web, built in (top feature)

Your own [gemini.google.com](https://gemini.google.com) session as an
OpenAI-compatible provider — no Gemini API key needed. The gateway runs the
bundled sidecar (`geminiweb/gemini_web_api.py`, pure Python stdlib) and
registers it right after MuseAI.

- **Models**: `geminiweb/gemini-3.6-flash`, `gemini-3.5-flash-thinking`,
  `gemini-3.1-pro`, `gemini-auto`, `gemini-flash-lite` (`@think=N` suffix
  adjusts thinking depth) — Chat Completions with streaming + tool calling,
  Responses and Anthropic Messages shapes on the sidecar
- **Dashboard Gemini Web page**: start/stop, status, sync-password setup and
  a test chat
- **Cookie auto-sync**: the same companion extension now also syncs your
  Gemini cookies + XSRF/build metadata to your gateway (same password flow,
  stored only in `~/.urmate-gateway/geminiweb/`, never in the repo)
- Management API: `/api/geminiweb/status|start|stop|config|sync-password|cookie-sync|chat`

Setup: start the gateway, open the **Gemini Web** page, set a sync password,
install the extension, sign in at gemini.google.com, enable auto-sync, press
**Start Gemini Web**. Full guide: [geminiweb/README.md](geminiweb/README.md)

## ✦ NEW — ChatGPT Web, built in (top feature)

Your own [chatgpt.com](https://chatgpt.com) session as an
OpenAI-compatible provider — no API key needed. The gateway runs the
bundled sidecar (`chatgptweb/chatgpt_web_api.py`, pure Python stdlib) and
registers it right after MuseAI and Gemini Web.

- **Models**: `chatgptweb/latest` (default), `gpt-6.2-astra`,
  `gpt-6.2-sol`, `gpt-6.1-terra`, `gpt-6-luna` + older GPT-6/5.6
  Sol/Terra/Luna, effort up to `extra-high`; old ids (`auto`,
  `gpt-4o`, `o4-mini`, ...) keep working as aliases — Chat Completions with streaming + tool calling, Responses
  and Anthropic Messages shapes on the sidecar
- **Dashboard ChatGPT Web page**: start/stop, status, sync-password setup
  and a test chat
- **Cookie auto-sync**: the same companion extension now also syncs your
  chatgpt.com cookies + device id to your gateway (same password flow,
  stored only in `~/.urmate-gateway/chatgptweb/`, never in the repo)
- Management API: `/api/chatgptweb/status|start|stop|config|sync-password|cookie-sync|chat`

Setup: start the gateway, open the **ChatGPT Web** page, set a sync password,
install the extension, sign in at chatgpt.com, enable auto-sync, press
**Start ChatGPT Web**. Full guide: [chatgptweb/README.md](chatgptweb/README.md)

## ✦ NEW — Claude Web, built in (top feature)

Your own [claude.ai](https://claude.ai) session as an
OpenAI-compatible provider — no API key needed. The gateway runs the
bundled sidecar (`claudeweb/claude_web_api.py`) and registers it right
after MuseAI, Gemini Web and ChatGPT Web. Each request uses a temporary
claude.ai chat that is deleted afterwards.

- **Models**: `claudeweb/claude-sonnet-4`, `claude-opus-4`,
  `claude-3-7-sonnet`, `claude-3-5-sonnet`, `claude-3-5-haiku` — Chat
  Completions with streaming + tool calling, Responses and Anthropic
  Messages shapes on the sidecar
- **Dashboard Claude Web page**: start/stop, status, sync-password setup
  and a test chat
- **Cookie auto-sync**: the same companion extension (v3.3.0) now also
  syncs your claude.ai cookies to your gateway (same password flow,
  stored only in `~/.urmate-gateway/claudeweb/`, never in the repo)
- Management API: `/api/claudeweb/status|start|stop|config|sync-password|cookie-sync|chat`
- **Cloudflare note**: claude.ai bot-checks plain HTTP clients, so install
  the optional Chrome-impersonation transport where the gateway runs —
  `pip install curl_cffi` — and/or set a proxy (`CLAUDEWEB_PROXY`)

Setup: start the gateway, open the **Claude Web** page, set a sync password,
install/reload the extension, sign in at claude.ai, enable auto-sync, press
**Start Claude Web**. Full guide: [claudeweb/README.md](claudeweb/README.md)

## ✦ NEW — Grok Web, built in (top feature)

Your own [grok.com](https://grok.com) session as an OpenAI-compatible
provider — no API key needed. The gateway runs the bundled sidecar
(`grokweb/grok_web_api.py`, pure Python standard library with a
hand-rolled WebSocket client) and registers it right after MuseAI,
Gemini Web, ChatGPT Web and Claude Web.

- **Models**: `grokweb/grok-fast` (default), `grok-auto`,
  `grok-expert`, `grok-heavy` — Chat Completions with streaming,
  reasoning and prompt-emulated tool calling, Responses and Anthropic
  Messages shapes on the sidecar. `grok-imagine` is a phase-2 stub
  (image generation not implemented yet; calls return a clear 501).
- **Dashboard Grok Web page**: status, start/stop, refresh, a test
  chat and multi-account management.
- **Cookie auto-sync**: the companion extension (v3.6.1) syncs your
  grok.com cookies — whitelisted names only (`sso`, `sso-rw`,
  `x-userid`, `cf_clearance`, `__cf_bm`, `grok_device_id`,
  `_cfuvid`) — stored only in `~/.urmate-gateway/grokweb/`, never in
  the repo and never shown back.
- Management API: `/api/grokweb/status|start|stop|config|sync-password|cookie-sync|chat`

Setup: start the gateway, open the **Grok Web** page, set a sync
password, install/reload the extension, sign in at grok.com, enable
auto-sync, press **Start Grok Web**. Full guide:
[grokweb/README.md](grokweb/README.md)

## ✦ NEW — Multi-account web providers

MuseAI, Gemini Web, ChatGPT Web, Claude Web and Grok Web each support
**multiple accounts**. The original shared sync password keeps working
as the **default account**. Add extra accounts on any web-provider
page: each gets its own label and sync password (generated and shown
once if you leave it blank; only its hash is stored), an isolated
config directory and its own sidecar instance on its own port.
Install the extension in a second Chrome profile, enter that
account's label and password there, and it joins as a second account.
Requests rotate **round-robin** across usable accounts, skipping
paused, exhausted or cooling-down accounts; pause/resume/remove/test
each account from the dashboard. Cookie, token and password values
are never shown. Management API: `/api/web-accounts/<provider>` and
`/api/web-accounts/<provider>/<id>/pause|resume|test`.

## ✦ NEW — FreeModels (free, no API key)

Add the **FreeModels** preset (`fmodels`) from the Providers page:
free chat with `gpt-6-astra`, no API key and no account. Tool calling
works through gateway prompt emulation, so coding clients can still
call their tools (including file access); vision is not supported.
The provider Test button runs a real chat probe; model discovery is
the static model list.

## Features
- **MuseAI (built-in, top feature)**: managed muse.ai sidecar — chat/tools, image, video, TTS with 1,298 voices, cookie-sync extension, models first in `/v1/models` (see above)
- **Rust gateway** (axum/tokio) on `127.0.0.1:20200`: OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, Gemini (`/v1beta`) and Ollama (`/api/*`) inbound — streaming + tool calls, embeddings, images, combos with failover/weighted routing, key pools, quota/pricing, OAuth PKCE/device, MCP stdio mode
- **Codex integration**: dashboard Overview/Clients → Codex (or `ulg codex connect`) writes `~/.codex/config.toml` + `urmate` profile + a generated model catalog of every enabled `provider/model`, with backup/restore on disconnect; **Reload models** refreshes the Codex picker, **Shim Codex** installs a launcher wrapper that starts the gateway when needed. Exec tool-call passthrough verified by tests
- **64 provider presets** incl. OpenAI, Anthropic, Gemini, xAI, DeepSeek, OpenRouter, Ollama, LM Studio, MuseAI Local, Gemini Web Local, ChatGPT Web Local, Claude Web Local, Grok Web Local and FreeModels; model discovery
- **Svelte dashboard**: dark black + pink/red glass design — 32 pages: MuseAI, Overview, Providers, Models, Combos, Usage, Clients, Playground, Connections, Bridges, Remote Link/Workspace, Sessions, Subagents, Logs, Debug, Advisor, Storage, Startup, Profiles, Compatibility, Catalog, Accounts, Importers, Protocols, Messaging, Delegation, Lab, Tray, Advanced, Settings — i18n en/hi/es, classic theme
- **CLI `ulg`**: start/stop, gui, init, status/health/ready, provider, combo, account, connect, service, shim, update, uninstall, capabilities, doctor, telemetry, alias, catalog, profile, lab, mcp
- **Bridges**: Codex, Claude Code, Cursor, Cline, OpenCode, Continue, Aider config snippets
- **SDKs**: JavaScript/TypeScript + Python (`sdk/`)
- **Desktop**: Tauri scaffold (`desktop/`)
- **Skills**: agent skill pack (`skills/`)
- Config `~/.urmate-gateway/config.json`, keys masked, usage/logs, gateway API-key auth


## Download

[![Download Chrome Extension](https://img.shields.io/badge/Download-Chrome%20Extension-ff2e88?style=for-the-badge&logo=googlechrome&logoColor=white)](https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases/latest)
[![Download Desktop App](https://img.shields.io/badge/Download-Desktop%20App%20%28Windows%20%2F%20macOS%20%2F%20Linux%29-ff1e1e?style=for-the-badge)](https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases/latest)
[![GitHub Release](https://img.shields.io/github/v/release/xgauravyaduvanshii/urmate-local-gateway?style=for-the-badge&color=ff2e88)](https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases)

### Install the Chrome extension (MuseAI + Gemini + ChatGPT + Claude + Grok cookie sync)
1. Download `urmate-museai-cookie-sync-v3.6.1.zip` from the release above and unzip it.
2. Open `chrome://extensions` in Chrome.
3. Turn on **Developer mode** (top right).
4. Click **Load unpacked** and select the unzipped folder.
5. Open the extension, set your gateway URL (`http://127.0.0.1:20200`) and the same sync password you set in the dashboard MuseAI / Gemini Web pages, then enable auto-sync. The extension syncs muse.ai, gemini.google.com, chatgpt.com, claude.ai and grok.com cookies to your gateway only. For a second account, add it on a web-provider page and enter its label + password in the extension on a second Chrome profile.


#### Built-in tunl tunnel (one-click public URL)

The gateway ships with a built-in [tunl](https://urmate.tech) tunnel, so
you can reach it from anywhere — phone, another laptop, the Chrome
extension on a different machine — without exposing the port and without
installing or configuring anything by hand. Your cookie is still only
sent to your own gateway URL, protected by your sync password.

1. Open the dashboard **Remote Link** page.
2. Paste a tunl API token once (create one at
   [urmate.tech → Dashboard → Tunnel → Settings → API Tokens](https://urmate.tech/dashboard/tunnel/settings/api-tokens);
   skip this if `TUNNEL_TOKEN` is already set in the gateway environment).
3. Click **Start tunnel**. Desktop builds bundle a Node.js runtime and
   the `@urmatetech/tunl-sdk` package, so this works offline on a
   machine with no Node.js installed (the SDK is copied into
   `~/.urmate-gateway/tunl/sidecar/` on first start; the plain CLI
   build instead uses Node.js 20+ from PATH and installs the SDK there
   once). It brings up a stable public URL such as
   `https://urmate-gateway-a1b2c3.tunl.cloud`. The subdomain is generated
   once, remembered, and reused on every restart — including automatic
   restarts after a crash — so the URL never changes. You can also pick
   your own subdomain on the same card.
4. Copy the URL and paste it as the gateway URL in the Chrome extension
   (it auto-fills the same field the local `http://127.0.0.1:20200` URL
   uses), or use `<tunnel-url>/v1` as the base URL in any client with
   your gateway key.
5. Optionally enable **Auto-start with the gateway** so the tunnel comes
   up (same URL) on every gateway boot. The desktop app's tray menu has
   the same Start/Stop toggle and shows the live URL.

The token is stored only in `~/.urmate-gateway/tunl/config.json`
(owner-only, mode 0600), is passed to the tunnel sidecar through its
environment, and is never returned by the API or written to logs.
Management API (admin routes): `GET /api/tunl/status`,
`POST /api/tunl/start`, `POST /api/tunl/stop`, `POST /api/tunl/config`.

<details>
<summary>Manual alternative: run the tunl CLI yourself</summary>

Developers can also embed tunnels in their own apps with the
`@urmatetech/tunl-sdk` package (`startTunnel({ port, subdomain })`
resolves to `{ publicUrl, tunnelId, stop() }`; the token is read from
`TUNNEL_TOKEN` — there is no token option), or run the CLI directly:

```bash
npm i -g @urmatetech/tunl-cli
tunl login
# or: export TUNNEL_TOKEN=<your-token>
tunl http --port 20200 --subdomain my-gateway
# Public URL: https://my-gateway.tunl.cloud
```

Atomic restart helper for the manual CLI tunnel (same subdomain/URL):

```bash
TUNL_SUBDOMAIN=my-gateway ./scripts/tunl-atomic-restart.sh start
TUNL_SUBDOMAIN=my-gateway ./scripts/tunl-atomic-restart.sh restart
TUNL_SUBDOMAIN=my-gateway ./scripts/tunl-atomic-restart.sh status
```

</details>

Desktop installers (unsigned) for Windows (.msi/.exe), macOS (.dmg + menu-bar companion) and Linux (.AppImage/.deb/.rpm) are on the [releases page](https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases/latest).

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
