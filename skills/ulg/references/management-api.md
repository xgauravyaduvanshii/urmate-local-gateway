# Management API reference

Base: `http://127.0.0.1:20200`. Management endpoints require the admin
credential (`Authorization: Bearer <admin>`); data-plane endpoints require a
gateway API key. On loopback with no keys configured both may be open —
still send credentials when you have them.

## Inference (data plane)

| Method | Path | Body / notes |
|---|---|---|
| GET | `/healthz` | liveness, no auth |
| GET | `/readyz` | readiness after catalog sync; 503 + Retry-After while warming |
| GET | `/v1/models` | `{data:[{id:"provider/model", ...}]}` |
| GET | `/v1/models/{id}` | single model (URL-encode the slash) |
| POST | `/v1/chat/completions` | OpenAI Chat; `stream`, `tools` supported |
| POST | `/v1/responses` | OpenAI Responses; `stream` supported |
| POST | `/v1/messages` | Anthropic Messages; also send `x-api-key` + `anthropic-version` |
| POST | `/v1/embeddings` | `{model, input}` |
| POST | `/v1/images/generations` | `{model, prompt, n?, size?}` |
| POST | `/v1/images/edits` | `{model, prompt, image, ...}` |

## Management (admin)

| Method | Path | Notes |
|---|---|---|
| GET/POST | `/api/providers` | list / create `{id, apiKey?, baseUrl?, models?}` |
| GET/PUT/PATCH/DELETE | `/api/providers/{id}` | read / replace / merge / remove |
| POST | `/api/providers/{id}/test` | bounded single-model probe |
| GET/POST | `/api/combos` | virtual model: `{id, targets:["provider/model",...], strategy?}` |
| GET/PUT/PATCH/DELETE | `/api/combos/{id}` | |
| GET/POST | `/api/keys` | gateway keys; secret shown once at creation |
| GET/PUT/PATCH/DELETE | `/api/keys/{id}` | metadata only after creation |
| GET | `/api/usage?days=7` | tokens/cost/latency aggregates |
| GET | `/api/logs?limit=50` | recent requests (no prompt bodies by default) |
| GET | `/api/bridges` | known clients + applied state |
| GET | `/api/bridges/{id}` | config preview + drift state |
| POST | `/api/bridges/{id}/apply` | snapshot, then write client config |
| POST | `/api/bridges/{id}/restore` | restore the pre-apply snapshot |
| GET | `/api/system` | version, uptime, memory, config path |

Keys in responses are masked. A combo id can be used anywhere a model id
can. Errors use `{error:{message, code, type?}}` with a matching HTTP
status and an `x-request-id` header — quote the request id in bug reports,
never the key.
