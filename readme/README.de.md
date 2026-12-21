# Urmate Local Gateway (Deutsch)

**Lokales KI-Gateway und universeller LLM-Proxy** — Rust-Gateway auf `127.0.0.1:20200`: übersetzt OpenAI Chat, Responses, Anthropic Messages und Gemini, `provider/model`-Routing über 60+ Anbieter, Streaming und Tool-Calls.

```bash
./scripts/install.sh   # Installieren
ulg start              # Starten: http://127.0.0.1:20200
```

- API: `POST /v1/chat/completions` · `POST /v1/responses` ·
  `POST /v1/messages` · `POST /v1/embeddings` · `GET /v1/models`
- Dashboard öffnen: http://127.0.0.1:20200
- SDK: `sdk/js` (JavaScript/TypeScript), `sdk/python` (Python)
- Bridges: `bridges/` · Docs: `docs-site/`

Author: Gaurav Kumar Yadav · https://urmate.tech · gaurav@urmate.tech ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT License
