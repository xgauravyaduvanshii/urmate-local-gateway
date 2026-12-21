# Urmate Local Gateway (Português)

**Gateway local de IA e proxy LLM universal** — Gateway em Rust em `127.0.0.1:20200`: traduz OpenAI Chat, Responses, Anthropic Messages e Gemini, com roteamento `provider/model` entre mais de 60 provedores, streaming e chamadas de ferramentas.

```bash
./scripts/install.sh   # Instalar
ulg start              # Executar: http://127.0.0.1:20200
```

- API: `POST /v1/chat/completions` · `POST /v1/responses` ·
  `POST /v1/messages` · `POST /v1/embeddings` · `GET /v1/models`
- Abrir o painel: http://127.0.0.1:20200
- SDK: `sdk/js` (JavaScript/TypeScript), `sdk/python` (Python)
- Bridges: `bridges/` · Docs: `docs-site/`

Author: Gaurav Kumar Yadav · https://urmate.tech · gaurav@urmate.tech ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT License
