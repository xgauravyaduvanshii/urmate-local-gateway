# Grok Web sidecar

Your own [grok.com](https://grok.com) session as an OpenAI-compatible
provider — no API key needed. The gateway runs this sidecar
(`grokweb/grok_web_api.py`, pure Python standard library with a
hand-rolled WebSocket client) and registers it right after MuseAI,
Gemini Web, ChatGPT Web and Claude Web.

- **Models**: `grokweb/grok-fast` (default), `grok-auto`,
  `grok-expert`, `grok-heavy` — Chat Completions with streaming and
  prompt-emulated tool calling, plus Responses and Anthropic Messages
  shapes on the sidecar. Reasoning deltas are surfaced as
  `reasoning_content`.
- **`grok-imagine`** is listed for discoverability but is a phase-2
  stub: image generation is not implemented yet and calls return a
  clear `501` instead of pretending to work.
- **Dashboard Grok Web page**: status, start/stop, refresh, a test
  chat, and multi-account management.
- **Cookie auto-sync**: the companion extension syncs your grok.com
  cookies to the gateway (same sync-password flow as the other web
  providers). Only whitelisted cookie names are kept — `sso`,
  `sso-rw`, `x-userid`, `cf_clearance`, `__cf_bm`, `grok_device_id`,
  `_cfuvid` — stored only in `~/.urmate-gateway/grokweb/` (`0600`),
  never in the repo and never shown back.
- **Multi-account**: add extra accounts on the Grok Web page. Each
  account gets its own sync password and isolated config/sidecar
  instance; install the extension in a second Chrome profile with
  that account's label and password to join as a second account. The
  gateway rotates requests round-robin across accounts, skipping
  paused, exhausted or cooling-down accounts. The original shared
  sync password keeps working as the default account.
- Management API: `/api/grokweb/status|start|stop|config|sync-password|cookie-sync|chat`
  and `/api/web-accounts/grokweb` for accounts.

Setup: start the gateway, open the **Grok Web** page, set a sync
password (on the MuseAI page, shared with the other web providers),
install/reload the extension, sign in at grok.com, enable auto-sync,
press **Start Grok Web**.

Standalone run: `python3 grok_web_api.py --port 8770` with
`GROKWEB_CONFIG` pointing at a `{"cookie": "..."}` JSON file (see
`config.example.json`), or `GROKWEB_COOKIE` in the environment.

Owner: Gaurav Kumar Yadav — urmate.tech, MIT.
