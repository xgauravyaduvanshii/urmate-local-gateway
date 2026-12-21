# Urmate Local Gateway (한국어)

**로컬 AI 게이트웨이 및 범용 LLM 프록시** — `127.0.0.1:20200`에서 실행되는 Rust 게이트웨이. OpenAI Chat, Responses, Anthropic Messages, Gemini 형식을 변환하고 60개 이상의 제공업체로 `provider/model` 라우팅, 스트리밍과 도구 호출을 지원합니다.

```bash
./scripts/install.sh   # 설치
ulg start              # 실행: http://127.0.0.1:20200
```

- API: `POST /v1/chat/completions` · `POST /v1/responses` ·
  `POST /v1/messages` · `POST /v1/embeddings` · `GET /v1/models`
- 대시보드 열기: http://127.0.0.1:20200
- SDK: `sdk/js` (JavaScript/TypeScript), `sdk/python` (Python)
- Bridges: `bridges/` · Docs: `docs-site/`

Author: Gaurav Kumar Yadav · https://urmate.tech · gaurav@urmate.tech ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT License
