# Urmate Local Gateway (中文)

**本地 AI 网关与通用 LLM 代理** — 运行在 `127.0.0.1:20200` 的 Rust 网关:转换 OpenAI Chat、Responses、Anthropic Messages 与 Gemini 格式,在 60+ 服务商之间按 `provider/model` 路由,支持流式输出与工具调用。

```bash
./scripts/install.sh   # 安装
ulg start              # 运行: http://127.0.0.1:20200
```

- API: `POST /v1/chat/completions` · `POST /v1/responses` ·
  `POST /v1/messages` · `POST /v1/embeddings` · `GET /v1/models`
- 打开仪表盘: http://127.0.0.1:20200
- SDK: `sdk/js` (JavaScript/TypeScript), `sdk/python` (Python)
- Bridges: `bridges/` · Docs: `docs-site/`

Author: Gaurav Kumar Yadav · https://urmate.tech · gaurav@urmate.tech ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT License
