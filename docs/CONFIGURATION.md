# Configuration

Config file: `~/.urmate-gateway/config.json` (created on first run,
owner-only permissions; override with `ULG_CONFIG`). Provider keys live
there or in environment references (`${VAR}`) — never commit the file.

| Env var | Default | Meaning |
|---|---|---|
| `ULG_HOST` | `127.0.0.1` | bind address; non-loopback requires auth |
| `ULG_PORT` | `20200` | gateway + dashboard port |
| `ULG_CONFIG` | `~/.urmate-gateway/config.json` | config path |
| `ULG_BOOTSTRAP_TOKEN` | — | first-boot admin claim token (Docker/headless) |
| `ULG_DASHBOARD_DIR` | bundled dist | dashboard static files (Docker) |
| `ULG_API_KEY` / `ULG_ADMIN_KEY` | — | client-side conventions used by SDKs/bridges |

Two credentials: gateway API keys (data plane `/v1/*`, created in the
dashboard or `POST /api/keys`, secret shown once) and the admin credential
(management `/api/*`). Rotate keys by creating a new one, switching
clients, verifying, then deleting the old one.

## OAuth sign-in presets

The Providers page seeds built-in OAuth presets so sign-in is one click —
no client ID or secret to paste. Only public-client flows are seeded
(PKCE S256 or RFC 8628 device code; client secrets are never shipped,
accepted, or stored inline):

| Preset | Flow | Notes |
|---|---|---|
| ChatGPT | PKCE, OpenAI dynamic registration | `dynamic_agent_client` entrypoint; OpenAI issues this app a client ID for your account at first sign-in, stored with the token. Loopback callback `http://127.0.0.1:<port>/auth/callback`, so browser and gateway must share a machine. |
| OpenRouter | PKCE, no client registration | Returns an API key, saved into the OpenRouter provider automatically. |
| xAI Grok | Device code | Shared public Grok CLI client; `referrer=urmate-local-gateway` attribution sent to xAI. |
| Kimi Code | Device code | Public Kimi Code client; `X-Msh-*` device headers with a stable per-install device ID. |
| Qwen Code | Device code + PKCE | Public `qwen-code-cli` client at `auth.qwen.ai`; Plus/Pro subscription. |
| GitHub, Muse | Device code | Public VS Code GitHub OAuth app client, scope `read:user`, verify at `github.com/login/device`; Copilot then exchanges at `api.github.com/copilot_internal/v2/token`. Consent may name VS Code. |
| Anthropic Claude (+ second account) | PKCE | Public Claude Code client, callback `127.0.0.1:54545/callback`, JSON token exchange. Uses your Claude subscription, not an API key; consent may name Claude Code. |
| Hugging Face, Google/Gemini, Google Antigravity | Own app | No secret-free public client exists (Google exchange/refresh requires a client secret, which is never shipped), so endpoints and scopes are prefilled and you paste your own registered app's client ID via Edit (plus the env-var name holding its secret for Google). Connect stays disabled until then. |

A user `oauthProviders` entry in `config.json` with a preset's `id`
overrides that preset; deleting the override (Reset to preset) reverts
to the built-in. Tokens live in `oauth_tokens.json` (0600) next to the
config and are never returned by the API.
