# Urmate Local Gateway (हिन्दी)

**लोकल AI गेटवे और यूनिवर्सल LLM प्रॉक्सी** — Rust गेटवे `127.0.0.1:20200` पर OpenAI Chat, Responses, Anthropic Messages और Gemini प्रारूपों का अनुवाद करता है, 60+ प्रोवाइडरों में `provider/model` रूटिंग, स्ट्रीमिंग और टूल-कॉल के साथ।

```bash
./scripts/install.sh   # इंस्टॉल करें
ulg start              # चलाएँ: http://127.0.0.1:20200
```

- API: `POST /v1/chat/completions` · `POST /v1/responses` ·
  `POST /v1/messages` · `POST /v1/embeddings` · `GET /v1/models`
- डैशबोर्ड खोलें: http://127.0.0.1:20200
- SDK: `sdk/js` (JavaScript/TypeScript), `sdk/python` (Python)
- Bridges: `bridges/` · Docs: `docs-site/`

Author: Gaurav Kumar Yadav · https://urmate.tech · gaurav@urmate.tech ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT License
