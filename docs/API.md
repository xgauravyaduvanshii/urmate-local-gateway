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
- Codex integration (admin credential): `GET /api/codex/status`,
  `POST /api/codex/connect`, `POST /api/codex/disconnect`
  (`{restoreBackup?, removeShim?}`), `POST /api/codex/reload-models`,
  `POST /api/codex/shim` (`{action: "install"|"uninstall"}`).
  Connect writes `~/.codex/config.toml` (root `model`/`model_provider`/
  `model_catalog_json` + `[model_providers.urmate]`, `wire_api =
  "responses"`), `~/.codex/urmate.config.toml` profile and
  `~/.codex/urmate-catalog.json` generated from enabled provider models +
  combos; existing files are backed up under
  `~/.urmate-gateway/codex-backups/` and disconnect restores the previous
  root settings. CLI equivalents: `ulg codex status|connect|disconnect|
  reload-models|shim install|shim uninstall`.

Model ids are `provider/model`. Streaming is SSE (`data:` lines, terminal
`data: [DONE]`). Errors are `{error:{message,code}}` with an
`x-request-id` header. SDKs: `sdk/js`, `sdk/python`.
