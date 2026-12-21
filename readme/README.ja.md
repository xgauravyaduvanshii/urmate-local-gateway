# Urmate Local Gateway (日本語)

**ローカル AI ゲートウェイ / ユニバーサル LLM プロキシ** — `127.0.0.1:20200` で動く Rust ゲートウェイ。OpenAI Chat、Responses、Anthropic Messages、Gemini 形式を相互変換し、60 以上のプロバイダーへ `provider/model` でルーティング。ストリーミングとツール呼び出しに対応。

```bash
./scripts/install.sh   # インストール
ulg start              # 起動: http://127.0.0.1:20200
```

- API: `POST /v1/chat/completions` · `POST /v1/responses` ·
  `POST /v1/messages` · `POST /v1/embeddings` · `GET /v1/models`
- ダッシュボードを開く: http://127.0.0.1:20200
- SDK: `sdk/js` (JavaScript/TypeScript), `sdk/python` (Python)
- Bridges: `bridges/` · Docs: `docs-site/`

Author: Gaurav Kumar Yadav · https://urmate.tech · gaurav@urmate.tech ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT License
