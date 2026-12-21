# Urmate Local Gateway

**One local AI gateway for all your models.** Connect OpenAI, Anthropic Claude, Google Gemini, DeepSeek, Groq, Ollama and 60+ AI providers through a single local endpoint — use any LLM with Codex, Claude Code, Cursor, Cline, Continue, Aider and every OpenAI-compatible coding tool.

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Node](https://img.shields.io/badge/Node-%3E%3D18-green.svg)](https://nodejs.org)
[![Website](https://img.shields.io/badge/Website-urmate.tech-violet.svg)](https://urmate.tech)
[![GitHub](https://img.shields.io/badge/GitHub-xgauravyaduvanshii-black.svg)](https://github.com/xgauravyaduvanshii)

![Urmate Local Gateway Dashboard](design/dashboard-overview.webp)

## Why Urmate Local Gateway?

AI coding tools lock you into one provider. Urmate Local Gateway is a lightweight **local LLM proxy / AI gateway** that speaks three APIs at once — **OpenAI Chat Completions**, **OpenAI Responses**, and **Anthropic Messages** — and translates every request into whatever your chosen provider speaks. Streaming, tool calls, system prompts and images are carried across formats.

- 🔌 **60+ built-in providers** — OpenAI, Anthropic, Gemini, xAI Grok, DeepSeek, Kimi, Qwen, GLM, Groq, OpenRouter, Together, Mistral, Ollama, LM Studio, vLLM, Azure OpenAI, NVIDIA NIM and more, plus any custom OpenAI-compatible endpoint
- 🔁 **Universal protocol translation** — Chat ⇄ Responses ⇄ Anthropic ⇄ Gemini, with streaming SSE and tool-call conversion
- 🖥️ **Beautiful web dashboard** — providers, models, API keys, usage charts, logs and a chat playground at `http://127.0.0.1:10100`
- 🔎 **Auto model discovery** — pulls the live model list from each provider's `/models` endpoint
- 🧭 **Smart routing** — target any model with `provider/model` syntax, bare model names, or a default model fallback
- 🔐 **Local-first & private** — binds to `127.0.0.1`, keys stored in `~/.urmate-gateway/config.json` (0600), gateway API keys for your tools
- ⚡ **Zero dependencies** — plain Node.js 18+, nothing to install, starts instantly
- 📊 **Usage & logs** — request counts, latency, per-model and per-provider stats

![Providers page](design/providers-page.webp)

## Quick start

```bash
git clone https://github.com/xgauravyaduvanshii/urmate-local-gateway.git
cd urmate-local-gateway
node server.js
```

Open the dashboard: **http://127.0.0.1:10100**

Or use the CLI:

```bash
npm link          # makes `ulg` available globally
ulg init          # create config
ulg start         # start gateway + dashboard
ulg gui           # print dashboard URL
ulg status        # check health
```

## Connect your tools

Point any OpenAI-compatible tool at the gateway:

```text
Base URL:  http://127.0.0.1:10100/v1
API key:   (create one in the dashboard, or any value if auth is off)
Model:     provider/model   e.g. anthropic/claude-sonnet-4-5
```

```bash
curl http://127.0.0.1:10100/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{"model":"groq/llama-3.3-70b-versatile","messages":[{"role":"user","content":"Hello!"}]}'
```

Anthropic-format clients (Claude Code etc.) use `POST /v1/messages`; Responses-format clients (Codex etc.) use `POST /v1/responses`. All three reach every connected provider.

## Add a provider

1. Open the dashboard → **Providers** → **Add Provider**
2. Pick from 60+ presets (or a custom endpoint), paste your API key
3. Click **Test / Discover Models** — models are auto-discovered
4. Use `provider/model` anywhere

Local models work too: Ollama, LM Studio, llama.cpp, vLLM, Jan, LocalAI and GPT4All presets are included. A **MuseAI Local** preset connects a local MuseAI API server on port 8766.

## Configuration

Config lives at `~/.urmate-gateway/config.json` (override with `URMATE_GATEWAY_HOME`). Environment: `PORT` (default `10100`), `HOST` (default `127.0.0.1`).

## API reference

| Endpoint | Description |
|---|---|
| `GET /healthz` | Health check |
| `GET /v1/models` | All connected models (`provider/model`) |
| `POST /v1/chat/completions` | OpenAI Chat Completions |
| `POST /v1/responses` | OpenAI Responses |
| `POST /v1/messages` | Anthropic Messages |
| `/api/providers`, `/api/keys`, `/api/usage`, `/api/logs`, `/api/settings` | Dashboard admin API |

## Author

Built by **Gaurav Kumar Yadav** — Founder, [FlyingDarkDev](https://flyingdarkdev.com), building [Urmate](https://urmate.tech), an AI-powered self-study platform.

- GitHub: [@xgauravyaduvanshii](https://github.com/xgauravyaduvanshii)
- Website: [urmate.tech](https://urmate.tech)
- Email: gaurav@urmate.tech

## License

[MIT](LICENSE) © 2026 Gaurav Kumar Yadav
