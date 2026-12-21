# Urmate Local Gateway — Agent Skill
Use the local gateway at http://127.0.0.1:20200 for any AI model.
- Models: GET /v1/models (ids are provider/model)
- Chat: POST /v1/chat/completions (OpenAI format, streaming + tools)
- Responses: POST /v1/responses · Anthropic: POST /v1/messages
- Start: `ulg start` · Dashboard: http://127.0.0.1:20200
- Add providers in dashboard Providers page; keys stay local in ~/.urmate-gateway/config.json
