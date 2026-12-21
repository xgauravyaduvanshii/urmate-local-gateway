# Failure semantics

## Error shape

Non-2xx responses: `{ "error": { "message": "...", "code": "...", "type": "..." } }`
plus an `x-request-id` header. SDKs surface this as `GatewayError`
(`status`, `code`, `body`, `requestId`/`request_id`).

| Status | Meaning | Retry? |
|---|---|---|
| 0 (SDK) | gateway unreachable / connection refused / timeout | After checking `ulg status` / starting the gateway; do not loop |
| 400 | malformed request, unknown model, unsupported parameter | No — fix the request; re-check `GET /v1/models` for the exact id |
| 401/403 | missing/wrong gateway key or admin credential | No — fix credentials; never guess or brute-force keys |
| 404 | unknown provider/combo/key/bridge id | No — list first, then act on a real id |
| 409 | conflict (duplicate id, bridge drift) | Re-read state, preview, then decide with the user |
| 429 | upstream or gateway rate limit | Yes, after `Retry-After` if present; prefer a combo/fallback model over hammering |
| 502/503 | upstream provider error / gateway warming (`/readyz`) | Bounded retry with backoff; 503 readiness usually clears in seconds |
| 504 | upstream timeout | One bounded retry is reasonable for idempotent reads; for generations, a retry may double-bill — ask or use a combo |

## Rules for agents

- **Never silently resend** a generation request that may have reached the
  provider (timeout after send, dropped stream mid-way). Report what is
  known: request id, model, status, and whether any tokens streamed.
- A stream that ends without `[DONE]` is truncated, not complete. Say so.
- Tool-call arguments that fail JSON parsing are surfaced, not repaired
  silently.
- If `/healthz` fails, the gateway is down — that is the finding. Suggest
  `ulg start` or `./scripts/diagnostics.sh`; do not fabricate model output.
- Mask secrets in every report (last 4 chars max). Logs and usage are safe
  to quote; config files and key-creation responses are not.
- Bridge drift (client config changed since apply) means a human or another
  tool edited it. Preview the diff; never force-apply over drift without
  the user's explicit go-ahead.
