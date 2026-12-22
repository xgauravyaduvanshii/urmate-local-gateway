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
| `GET /health` | `{"ok": true, "cookie_configured": bool, "xsrf_configured": bool}` |
| `GET /v1/models` | OpenAI-style model list |
| `POST /v1/chat/completions` | OpenAI chat completions, including `stream: true` (SSE deltas) and tool calling |
| `POST /v1/responses` | OpenAI Responses API (basic), including streaming events and function calls |
| `POST /v1/messages` | Anthropic Messages API (basic), including streaming events and `tool_use` blocks |

If no cookie is configured, generation endpoints return HTTP `401` with a
JSON error explaining how to configure one. `/health` and `/v1/models`
work without a cookie so the gateway can probe the sidecar before setup.

### Models

| Model id | Upstream mode | Default thinking level |
| --- | --- | --- |
| `gemini-3.6-flash` | 1 | 4 |
| `gemini-3.5-flash-thinking` | 2 | 0 |
| `gemini-3.1-pro` | 3 | 0 |
| `gemini-auto` | 4 | 0 |
| `gemini-flash-lite` | 6 | 0 |

Append `@think=N` to any model id to override the thinking level, for
example `gemini-3.1-pro@think=2`. When `model` is omitted,
`gemini-3.6-flash` is used.

### Examples

```sh
curl http://127.0.0.1:8767/health

curl http://127.0.0.1:8767/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model": "gemini-3.6-flash",
       "messages": [{"role": "user", "content": "Hello"}]}'

curl http://127.0.0.1:8767/v1/responses \
  -H 'Content-Type: application/json' \
  -d '{"model": "gemini-3.1-pro", "input": "Hello"}'

curl http://127.0.0.1:8767/v1/messages \
  -H 'Content-Type: application/json' \
  -d '{"model": "gemini-3.6-flash", "max_tokens": 1024,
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
