---
name: ulg
description: Operate Urmate Local Gateway (local AI gateway / universal LLM proxy on 127.0.0.1:20200) — check health, list models, send chat/responses/messages requests, manage providers/combos/keys, read usage/logs, and apply or restore client bridges. Use when a task needs a local LLM endpoint or gateway administration.
---

# Urmate Local Gateway (ulg)

Local-first gateway by Gaurav Kumar Yadav (urmate.tech). Everything runs on
the user's machine; provider keys never leave it except to the provider the
user configured.

## Ground rules

- Base URL: `http://127.0.0.1:20200` (data plane under `/v1`, management
  under `/api`). Dashboard is served at the same origin.
- Model ids are `provider/model` (e.g. `openai/gpt-4o-mini`,
  `anthropic/claude-sonnet-4-5`, `ollama/llama3.1`). Bare names may
  auto-match, but prefer the full id from `GET /v1/models`.
- Two credentials: a **gateway API key** for `/v1/*` and an **admin
  credential** for `/api/*`. Never print either in full; mask all but the
  last 4 characters. Never copy provider keys out of the config.
- Before mutating anything (providers, combos, keys, bridges), read the
  current state first and say what will change. Bridge apply/restore touches
  another tool's config files — snapshot first (see references/recipes.md).
- If the gateway is unreachable, do not invent results: report status 0 /
  connection refused and suggest `ulg start` (see failure semantics).

## Quick checks

```bash
curl -s http://127.0.0.1:20200/healthz
curl -s http://127.0.0.1:20200/v1/models -H "Authorization: Bearer $ULG_API_KEY"
ulg status        # CLI equivalent, add --json for machine output
```

## Inference

```bash
# OpenAI Chat Completions
curl -s http://127.0.0.1:20200/v1/chat/completions \
  -H "Authorization: Bearer $ULG_API_KEY" -H 'Content-Type: application/json' \
  -d '{"model":"openai/gpt-4o-mini","messages":[{"role":"user","content":"Hello"}]}'

# OpenAI Responses / Anthropic Messages / embeddings / images
POST /v1/responses            {"model": "...", "input": "..."}
POST /v1/messages             {"model": "...", "max_tokens": 256, "messages": [...]}
POST /v1/embeddings           {"model": "...", "input": "text"}
POST /v1/images/generations   {"model": "...", "prompt": "..."}
```

Streaming: send `"stream": true`, parse SSE `data:` lines, stop at
`data: [DONE]`. Tool calls are preserved across formats.

## Management (admin credential)

`GET/POST /api/providers`, `GET/PUT/PATCH/DELETE /api/providers/{id}`,
`POST /api/providers/{id}/test`, same CRUD shape for `/api/combos` and
`/api/keys`, `GET /api/usage?days=7`, `GET /api/logs?limit=50`,
`GET /api/bridges`, `POST /api/bridges/{id}/apply|restore`,
`GET /api/system`. Full shapes: references/management-api.md.

## References

- `references/management-api.md` — endpoints, payloads, auth split
- `references/recipes.md` — add a provider, make a combo, wire a client,
  snapshot/restore a bridge, rotate a gateway key
- `references/failure-semantics.md` — error taxonomy, retry rules, what
  never to retry, unreachable-gateway handling
