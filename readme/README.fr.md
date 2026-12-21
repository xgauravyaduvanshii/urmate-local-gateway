# Urmate Local Gateway (Français)

**Passerelle IA locale et proxy LLM universel** — Passerelle Rust sur `127.0.0.1:20200` : traduit OpenAI Chat, Responses, Anthropic Messages et Gemini, routage `provider/model` sur plus de 60 fournisseurs, streaming et appels d'outils.

```bash
./scripts/install.sh   # Installer
ulg start              # Lancer: http://127.0.0.1:20200
```

- API: `POST /v1/chat/completions` · `POST /v1/responses` ·
  `POST /v1/messages` · `POST /v1/embeddings` · `GET /v1/models`
- Ouvrir le tableau de bord: http://127.0.0.1:20200
- SDK: `sdk/js` (JavaScript/TypeScript), `sdk/python` (Python)
- Bridges: `bridges/` · Docs: `docs-site/`

Author: Gaurav Kumar Yadav · https://urmate.tech · gaurav@urmate.tech ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT License
