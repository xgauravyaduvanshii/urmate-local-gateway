# Recipes

All examples assume `ULG_API_KEY` / `ULG_ADMIN_KEY` env vars are set and the
gateway is on `http://127.0.0.1:20200`.

## Add a provider and verify it

```bash
curl -s -X POST http://127.0.0.1:20200/api/providers \
  -H "Authorization: Bearer $ULG_ADMIN_KEY" -H 'Content-Type: application/json' \
  -d '{"id":"groq","apiKey":"<provider-key>"}'
curl -s -X POST http://127.0.0.1:20200/api/providers/groq/test \
  -H "Authorization: Bearer $ULG_ADMIN_KEY" -d '{}'
curl -s http://127.0.0.1:20200/v1/models -H "Authorization: Bearer $ULG_API_KEY" | head
```

## Create a failover combo

```bash
curl -s -X POST http://127.0.0.1:20200/api/combos \
  -H "Authorization: Bearer $ULG_ADMIN_KEY" -H 'Content-Type: application/json' \
  -d '{"id":"fast","strategy":"failover",
       "targets":["groq/llama-3.3-70b-versatile","openai/gpt-4o-mini"]}'
# then use "model":"fast" in any inference call
```

## Wire a generic OpenAI-compatible client

Base URL `http://127.0.0.1:20200/v1`, API key = a gateway key
(`POST /api/keys {"name":"my-tool"}` — copy the secret once, it is not
shown again), model = any id from `GET /v1/models`. Anthropic-shaped tools
use base URL `http://127.0.0.1:20200` (no `/v1` suffix) with the same key.

## Apply / restore a bridge (snapshot discipline)

```bash
curl -s http://127.0.0.1:20200/api/bridges/codex -H "Authorization: Bearer $ULG_ADMIN_KEY"
curl -s -X POST http://127.0.0.1:20200/api/bridges/codex/apply \
  -H "Authorization: Bearer $ULG_ADMIN_KEY" -d '{}'
# undo, byte-for-byte, from the snapshot taken at apply time:
curl -s -X POST http://127.0.0.1:20200/api/bridges/codex/restore \
  -H "Authorization: Bearer $ULG_ADMIN_KEY" -d '{}'
```

Always preview (`GET /api/bridges/{id}`) before apply, and tell the user
which files will change. Manual templates live in `bridges/` in the repo.

## Rotate a gateway key

Create the new key, update clients, verify with `GET /v1/models`, then
`DELETE /api/keys/{old-id}`. Never delete the only working key first.

## Check usage / debug a failure

```bash
curl -s "http://127.0.0.1:20200/api/usage?days=7" -H "Authorization: Bearer $ULG_ADMIN_KEY"
curl -s "http://127.0.0.1:20200/api/logs?limit=20" -H "Authorization: Bearer $ULG_ADMIN_KEY"
```
