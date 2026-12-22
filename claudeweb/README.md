# Claude Web (built-in)

Your own claude.ai session as an OpenAI-compatible provider — no API key.
Sidecar `claude_web_api.py` (port 8769) exposes `/v1/chat/completions`
(streaming + tool calls), `/v1/responses`, `/v1/messages` and `/v1/models`.
The gateway registers it as `claudeweb/<model>` after MuseAI, Gemini Web
and ChatGPT Web. Each request creates a temporary claude.ai chat and
deletes it afterwards, so your account history stays clean.

## Models

Default: **`claude-sonnet-5.6`**. Full picker (plan badges are display
metadata for pickers; gating is enforced by claude.ai upstream):

| Model id | Display name | Plan badge |
| --- | --- | --- |
| `claude-sonnet-5.6` (default) | Sonnet 5.6 | Pro |
| `claude-haiku-5.5` | Haiku 5.5 | Free |
| `claude-fable-5.2` | Fable 5.2 | Max |
| `claude-fable-5.1` | Fable 5.1 | Max |
| `claude-fable-5` | Fable 5 | Max |
| `claude-opus-5.6` | Opus 5.6 | Max |
| `claude-opus-5.5` | Opus 5.5 | Max |
| `claude-opus-5` | Opus 5 | Max |
| `claude-opus-4.8` | Opus 4.8 | Max |
| `claude-opus-4.7` | Opus 4.7 | Max |
| `claude-opus-4.6` | Opus 4.6 | Pro |
| `claude-opus-3` | Opus 3 | Pro |

`GET /v1/models` returns this metadata (`display_name`, `family`,
`version`, `plan_badge`, `effort_levels`, `aliases`). The model string
sent upstream uses the hyphenated version (e.g. `claude-sonnet-5-6`),
best-effort, as the web picker does not publish API ids.

Effort levels are `low`, `medium`, `high`, `extra` and `max`. Set one
per request with a suffix (`claude-opus-5.6@effort=max`) or with
`reasoning_effort` / `reasoning: {effort}` (OpenAI style) or `effort` /
`output_config: {effort}` / `thinking: {budget_tokens}` (Anthropic
style). Effort is forwarded upstream only when explicitly requested, so
the default request shape is unchanged.

Previously published ids keep working as aliases and resolve to the
current models (responses report the current id): `claude-sonnet-4`,
`claude-3-7-sonnet` and `claude-3-5-sonnet` → `claude-sonnet-5.6`,
`claude-opus-4` → `claude-opus-5.6`, `claude-3-5-haiku` →
`claude-haiku-5.5`. Unknown model ids pass through unchanged.

## Setup and cookie sync

Start the gateway, open the **Claude Web** dashboard page, install the
Urmate extension (v3.3.0+), sign in at claude.ai, enable auto-sync, press
**Start Claude Web**. Cookies are stored only in
`~/.urmate-gateway/claudeweb/` (0600), never in the repo.

One shared sync password covers MuseAI, Gemini Web, ChatGPT Web and
Claude Web; it is set on the **MuseAI** page and propagated to all four.
If extension sync fails with **HTTP 403** ("Cookie sync is not set up
yet"), no sync password hash is stored for Claude Web — this happens
when the password was set before Claude Web existed, or was wiped by
saving a sidecar port before any password was set. Fix: set (or re-set)
the sync password on the MuseAI page, make sure the extension has the
same password + gateway URL, then sync again. HTTP 401 from sync means
the extension password does not match.

Cloudflare note: claude.ai bot-checks plain HTTP clients (HTTP 403 with
the standard library transport), so the sidecar uses `curl_cffi` Chrome
TLS impersonation. You do **not** need to install it: on first start the
sidecar auto-installs it into a private local vendor directory
(`~/.urmate-gateway/claudeweb/vendor/` when gateway-managed, `vendor/`
beside the script standalone; nothing system-wide) — offline from
wheels bundled in the desktop installer (`claudeweb/wheels/`, staged by
`desktop/scripts/stage-claudeweb-wheels.sh`) when present, otherwise
from PyPI via `pip install --target <vendor dir> curl_cffi`. The install
runs in the background (the sidecar binds its port immediately); the
first chat request waits for it. If it fails (e.g. no network), the
sidecar falls back to urllib with a clear error — check the connection
and restart the sidecar to retry, or install manually with
`pip install curl_cffi`. Opt out with `CLAUDEWEB_NO_AUTO_INSTALL=1`;
override locations with `CLAUDEWEB_VENDOR_DIR` / `CLAUDEWEB_WHEELS_DIR`.

If your network still gets challenged, set a proxy via the `proxy` config
key or the `CLAUDEWEB_PROXY` / `HTTPS_PROXY` environment variable. The
sidecar `/health` endpoint reports `curl_cffi_available`,
`curl_cffi_status` (`available`/`installing`/`failed`/`disabled`),
`curl_cffi_source` (`system`/`vendor`/`bundled-wheels`/`pypi`) and
`proxy_configured` (never the values).

## Tests

```bash
python3 -m unittest test_claude_web_api -v
```
