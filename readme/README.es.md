# Urmate Local Gateway (Español)

**Gateway local de IA y proxy LLM universal** — Gateway en Rust en `127.0.0.1:20200`: traduce OpenAI Chat, Responses, Anthropic Messages y Gemini, con enrutado `provider/model` entre más de 60 proveedores, streaming y llamadas a herramientas.

```bash
./scripts/install.sh   # Instalar
ulg start              # Ejecutar: http://127.0.0.1:20200
```

- API: `POST /v1/chat/completions` · `POST /v1/responses` ·
  `POST /v1/messages` · `POST /v1/embeddings` · `GET /v1/models`
- Abrir el panel: http://127.0.0.1:20200
- SDK: `sdk/js` (JavaScript/TypeScript), `sdk/python` (Python)
- Bridges: `bridges/` · Docs: `docs-site/`

Author: Gaurav Kumar Yadav · https://urmate.tech · gaurav@urmate.tech ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT License
