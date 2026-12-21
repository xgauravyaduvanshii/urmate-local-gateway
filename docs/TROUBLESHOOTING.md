# Troubleshooting

1. **Connection refused on 20200** — gateway not running: `ulg start`, or
   check who holds the port (`ss -ltnp | grep 20200`). The gateway refuses
   to silently move ports.
2. **401/403** — wrong credential class: gateway key for `/v1/*`, admin
   credential for `/api/*`. Keys are shown once at creation; create a new
   one if lost.
3. **Unknown model** — copy the exact `provider/model` id from
   `GET /v1/models`; check the provider is enabled and its key tests OK
   (`POST /api/providers/{id}/test`).
4. **Stream ends without [DONE]** — truncated upstream stream; check
   `GET /api/logs?limit=20` for the request id and upstream status. Do not
   auto-resend generations blindly (double-billing risk).
5. **Bridge drift** — the client config changed since apply. Preview the
   diff in the dashboard Bridges page before re-applying or restoring.
6. **Dashboard blank in Docker** — check `docker compose ps` health and
   `ULG_DASHBOARD_DIR`; rebuild the image after dashboard changes.

Collect a masked bundle with `./scripts/diagnostics.sh` before filing an
issue. Never attach a raw config file or unmasked keys.
