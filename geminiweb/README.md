# Gemini Web Sidecar

A clean-room, Python standard-library-only sidecar that exposes a locally
configured Gemini web session through OpenAI- and Anthropic-compatible
HTTP endpoints, for use by Urmate Local Gateway. No third-party packages
are required.

The service binds to `127.0.0.1` on port **8767** by default. Set
`GEMINIWEB_PORT` to use a different port.

## Setup

1. Copy the example configuration:

   ```sh
   cp config.example.json config.json
   ```

2. Fill in `config.json`:

   | Key | Meaning |
   | --- | --- |
   | `cookie` | The full `Cookie` header value from a signed-in `gemini.google.com` browser session. Required. |
   | `xsrf_token` | The `at` token sent with StreamGenerate requests. Optional but recommended; copy it from a StreamGenerate request in your browser's network inspector. |
   | `gemini_bl` | The `bl` build-label query value from a StreamGenerate request. Optional but recommended, as it changes over time. |
   | `auth_user` | Google account index (`"0"`, `"1"`, ...) when the session belongs to a non-default account (`/u/N/`). Leave empty for the default account. |

3. Start the sidecar:

   ```sh
   python3 gemini_web_api.py
   ```

   Configuration is re-read on every request, so updating `config.json`
   does not require a restart.

### Environment overrides

Environment variables take precedence over `config.json`:

| Variable | Overrides |
| --- | --- |
| `GEMINIWEB_CONFIG` | Path to the config file (default: `config.json` beside the script) |
| `GEMINIWEB_COOKIE` | `cookie` |
| `GEMINIWEB_XSRF_TOKEN` | `xsrf_token` |
| `GEMINIWEB_GEMINI_BL` (or `GEMINIWEB_BL`) | `gemini_bl` |
| `GEMINIWEB_AUTH_USER` | `auth_user` |
| `GEMINIWEB_PORT` | Listen port (default `8767`) |
| `GEMINIWEB_TIMEOUT` | Upstream timeout in seconds (default `120`) |

### Security notes

- `config.json` contains a live session cookie. Treat it as a password:
  never commit it (it is covered by this folder's `.gitignore`), never
  share it, and refresh it when the session expires.
- The cookie and XSRF token are never written to logs, and they are
  redacted from error messages.
- The service listens on `127.0.0.1` only. Do not expose it to a network
  you do not control; anyone who can reach it can spend your session.

## Endpoints

| Endpoint | Description |
| --- | --- |
| `GET /health` | `{"ok": true, "cookie_configured": bool, "xsrf_configured": bool, "default_model": str, "models": [...]}` |
| `GET /v1/models` | OpenAI-style model list |
| `POST /v1/chat/completions` | OpenAI chat completions, including `stream: true` (SSE deltas) and tool calling |
| `POST /v1/responses` | OpenAI Responses API (basic), including streaming events and function calls |
| `POST /v1/messages` | Anthropic Messages API (basic), including streaming events and `tool_use` blocks |

If no cookie is configured, generation endpoints return HTTP `401` with a
JSON error explaining how to configure one. `/health` and `/v1/models`
work without a cookie so the gateway can probe the sidecar before setup.

### Models

The current Gemini web picker:

| Model id | Display name | Locked | Default thinking |
| --- | --- | --- | --- |
| `gemini-auto` (default) | Auto | no | medium |
| `gemini-helium` | Helium — everyday help | no | medium |
| `gemini-neon` | Neon — deeper analysis | yes | high |
| `gemini-carbon` | Carbon — code & complex tasks | yes | high |

Locked models are plan-gated in the web UI; accounts without the
required plan may get an upstream error for Neon/Carbon. `GET
/v1/models` returns this metadata (`display_name`, `locked`,
`plan_badge`, `thinking_levels`, `aliases`) for pickers.

Thinking levels are `low`, `medium` and `high`. Set one per request
with a suffix (`gemini-carbon@think=low`), or with `reasoning_effort` /
`reasoning: {effort}` (OpenAI style) or `effort` / `thinking:
{budget_tokens}` (Anthropic style). The legacy numeric `@think=N`
suffix still works.

Previously published ids keep working as aliases and resolve to the
current models (responses report the current id):
`gemini-3.6-flash` and `gemini-flash-lite` → `gemini-helium`,
`gemini-3.5-flash-thinking` → `gemini-neon`, `gemini-3.1-pro` →
`gemini-carbon`, `gemini-auto` stays `gemini-auto`. When `model` is
omitted, `gemini-auto` is used.

### Session expiry (HTTP 401) and token refresh

The XSRF token (`at`) and build label (`bl`) rotate independently of
the cookie, so a synced pair goes stale while the cookie is still
valid — that is the usual cause of an upstream HTTP 401/403. The
sidecar handles it automatically: if the XSRF token or build label is
missing it fetches fresh ones from the signed-in app page before the
first request, and on an upstream 401/403 it refreshes both once and
retries the request exactly once. Refreshed tokens are kept in memory
only; the synced config file is not rewritten.

If the request is still rejected after the refresh, the sidecar
returns HTTP 401 `session_expired` with a re-sync hint (never a raw
upstream body): re-sync with the Urmate extension while
`gemini.google.com` is open and signed in — so cookie, XSRF token and
build label are captured together — or refresh `cookie`, `xsrf_token`
and `gemini_bl` in `config.json`, then retry. Also check `auth_user`
matches the Google account the cookie belongs to.

### Examples

```sh
curl http://127.0.0.1:8767/health

curl http://127.0.0.1:8767/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model": "gemini-helium",
       "messages": [{"role": "user", "content": "Hello"}]}'

curl http://127.0.0.1:8767/v1/responses \
  -H 'Content-Type: application/json' \
  -d '{"model": "gemini-carbon@think=high", "input": "Hello"}'

curl http://127.0.0.1:8767/v1/messages \
  -H 'Content-Type: application/json' \
  -d '{"model": "gemini-auto", "max_tokens": 1024,
       "messages": [{"role": "user", "content": "Hello"}]}'
```

## Behaviour notes

- **Message flattening.** The web endpoint takes a single prompt. A lone
  user message is sent verbatim; system instructions, multi-turn
  history, and tool results are flattened into a labelled transcript.
  Image parts are replaced with a text placeholder.
- **Tool calling.** When `tools` are supplied, the model is instructed
  to reply with only `{"tool_calls": [{"name": ..., "arguments": {...}}]}`.
  That reply is parsed back into native `tool_calls` (OpenAI),
  `function_call` output items (Responses), or `tool_use` blocks
  (Anthropic). Calls naming tools that were not offered are dropped.
  `tool_choice` values `none`, `required`/`any`, and a forced tool name
  are honoured.
- **Streaming.** StreamGenerate frames arrive cumulatively and the
  longest candidate text is the final answer, so the sidecar collects
  the upstream response first and then emits it as SSE deltas. This
  guarantees the streamed text matches the non-streamed answer, at the
  cost of first-token latency.
- **Usage.** Token usage is reported as zero; the web endpoint does not
  return usage figures.
- **Sessions.** Each request is a fresh web conversation; conversation
  continuity comes from the flattened message history, not from
  server-side state.

## Tests

Offline unit tests (no network, no cookie) cover payload construction,
response parsing, SAPISIDHASH signing, model resolution, tool-call
parsing, configuration loading, and the HTTP endpoints with the upstream
call stubbed out:

```sh
python3 -m unittest test_gemini_web_api -v
```
