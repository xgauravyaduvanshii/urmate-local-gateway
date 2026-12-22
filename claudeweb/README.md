# Claude Web (built-in)

Your own claude.ai session as an OpenAI-compatible provider — no API key.
Sidecar `claude_web_api.py` (port 8769) exposes `/v1/chat/completions`
(streaming + tool calls), `/v1/responses`, `/v1/messages` and `/v1/models`
(`claude-sonnet-4`, `claude-opus-4`, `claude-3-7-sonnet`,
`claude-3-5-sonnet`, `claude-3-5-haiku`). The gateway registers it as
`claudeweb/<model>` after MuseAI, Gemini Web and ChatGPT Web. Each request
creates a temporary claude.ai chat and deletes it afterwards, so your
account history stays clean.

Setup: start the gateway, open the **Claude Web** dashboard page, set a sync
password, install the Urmate extension (v3.3.0+), sign in at claude.ai,
enable auto-sync (same password), press **Start Claude Web**. Cookies are
stored only in `~/.urmate-gateway/claudeweb/` (0600), never in the repo.

Cloudflare note: claude.ai bot-checks plain HTTP clients, so requests may
return HTTP 403 with the standard library transport. Install the optional
Chrome-impersonation transport for reliability:

```bash
pip install curl_cffi
```

If your network still gets challenged, set a proxy via the `proxy` config
key or the `CLAUDEWEB_PROXY` / `HTTPS_PROXY` environment variable. The
sidecar `/health` endpoint reports `curl_cffi_available` and
`proxy_configured` (never the values).
