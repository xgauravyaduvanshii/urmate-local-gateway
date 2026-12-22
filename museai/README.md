# MuseAI — built into Urmate Local Gateway

MuseAI is the top feature of [Urmate Local Gateway](../README.md): a
single-file, OpenAI-compatible API for [muse.ai](https://muse.ai)
(chat with tool calling, image generation, video generation and
text-to-speech with 1,298 voices), managed by the gateway as a local
sidecar process. No separate server to babysit — start it from the
dashboard **MuseAI** page and its models lead `GET /v1/models`.

By Gaurav Kumar Yadav · [urmate.tech](https://urmate.tech) ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT

## Quick start (gateway-managed)

1. Install the one dependency: `pip install -r museai/requirements.txt`
   (Python 3 + `cryptography`).
2. Start the gateway (`ulg start`) and open the dashboard **MuseAI** page.
3. Set a **cookie-sync password**, install the companion extension from
   [`../extension/`](../extension/README.md), log in at muse.ai and let it
   sync your cookie — or paste a cookie into
   `~/.urmate-gateway/museai/config.json` (see `config.example.json`).
4. Press **Start MuseAI**. The gateway launches the sidecar on
   `127.0.0.1:8766`, registers it as the first provider, and these models
   appear at the top of `/v1/models`:

   | Model | Use |
   |---|---|
   | `museai/museai-chat` | Chat completions, Responses, Anthropic Messages, tool calls |
   | `museai/museai-image` | Image generation |
   | `museai/museai-video` | Video generation (async job + poll) |
   | `museai/museai-tts` | Text-to-speech, 1,298 voices (`voices.json`) |

Any OpenAI-compatible client can then use the gateway as usual:

```python
from openai import OpenAI
c = OpenAI(base_url="http://127.0.0.1:20200/v1", api_key="your-gateway-key")
c.chat.completions.create(model="museai/museai-chat",
    messages=[{"role": "user", "content": "Hello"}])
```

## Gateway endpoints

| Endpoint | Purpose |
|---|---|
| `GET /api/museai/status` | Running state, port, cookie/sync status, voice count |
| `POST /api/museai/start` · `/stop` | Sidecar lifecycle (also enables/disables the provider) |
| `POST /api/museai/config` | `{ port?, voiceId? }` |
| `POST /api/museai/sync-password` | Set the cookie-sync password (stored hashed) |
| `POST /api/museai/cookie-sync` | Extension endpoint: `{ password, cookie }` |
| `GET /api/museai/voices?q=&gender=&language=&limit=&offset=` | Search the 1,298-voice catalog |
| `POST /api/museai/chat` · `/image` · `/video` · `/tts` | Dashboard proxies to the sidecar |

## Standalone use

The sidecar also runs on its own, exactly as before:

```bash
pip install cryptography
MUSE_COOKIE='...' python3 museai/museai_api.py          # 127.0.0.1:8766
# or: cp museai/config.example.json museai/config.json  # then fill in the cookie
python3 museai/museai_api.py --port 8766
```

Endpoints: `GET /health`, `GET /v1/models`, `POST /v1/chat/completions`
(streaming + tool calling; generated images embedded as markdown data
URIs), `POST /v1/responses`, `POST /v1/messages`,
`POST /v1/images/generations`, `POST /v1/videos/generations` +
`GET /v1/videos/{id}`, `POST /v1/audio/speech`, `GET /v1/media?url=...`.

Configuration (environment): `MUSE_COOKIE`, `MUSEAI_API_KEY`,
`MUSEAI_HOST`/`MUSEAI_PORT` (or `--host`/`--port`),
`MUSEAI_CONFIG_DIR` (cookie config, session cache and `generated/` media;
the gateway sets this to `~/.urmate-gateway/museai/` so secrets never live
in the install tree), `MUSEAI_MEDIA_DIR`.

Chat completions run in a dedicated muse.ai thread (created once, cached
in `.api_session.json` in the config dir), never your main chat, unless the
client passes `session_id`/`thread_id`. Prompts over 2,000 characters are
sent as a `prompt.txt` attachment. Generated media is saved under
`generated/` and the reply includes the absolute path.

## Security

- The cookie is a credential: it is read from the environment or the
  private config file, never printed, logged or returned by any endpoint,
  and the config file is written owner-only (`0600`) by the gateway.
- The sync password is stored only as a salted, iterated SHA-256 hash.
- The sidecar binds `127.0.0.1` by default; do not expose it publicly
  without setting `MUSEAI_API_KEY`.
- Never commit `config.json` — `museai/.gitignore` already excludes it.
