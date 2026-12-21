# API reference

Base URL `http://127.0.0.1:20200`. Full reference: `docs-site/api.html`
(published docs) and `skills/ulg/references/management-api.md` (agent-facing).
Summary:

- Inference: `POST /v1/chat/completions`, `POST /v1/responses`,
  `POST /v1/messages`, `POST /v1/embeddings`,
  `POST /v1/images/generations`, `POST /v1/images/edits`,
  `GET /v1/models`, `GET /v1/models/{id}`
- Health: `GET /healthz`, `GET /readyz`
- Management (admin credential): `/api/providers`, `/api/combos`,
  `/api/keys` CRUD (+ `POST /api/providers/{id}/test`),
  `GET /api/usage`, `GET /api/logs`, `/api/bridges` (+ apply/restore),
  `GET /api/system`

Model ids are `provider/model`. Streaming is SSE (`data:` lines, terminal
`data: [DONE]`). Errors are `{error:{message,code}}` with an
`x-request-id` header. SDKs: `sdk/js`, `sdk/python`.
