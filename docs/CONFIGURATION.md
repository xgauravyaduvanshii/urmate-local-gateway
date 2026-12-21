# Configuration

Config file: `~/.urmate-gateway/config.json` (created on first run,
owner-only permissions; override with `ULG_CONFIG`). Provider keys live
there or in environment references (`${VAR}`) — never commit the file.

| Env var | Default | Meaning |
|---|---|---|
| `ULG_HOST` | `127.0.0.1` | bind address; non-loopback requires auth |
| `ULG_PORT` | `20200` | gateway + dashboard port |
| `ULG_CONFIG` | `~/.urmate-gateway/config.json` | config path |
| `ULG_BOOTSTRAP_TOKEN` | — | first-boot admin claim token (Docker/headless) |
| `ULG_DASHBOARD_DIR` | bundled dist | dashboard static files (Docker) |
| `ULG_API_KEY` / `ULG_ADMIN_KEY` | — | client-side conventions used by SDKs/bridges |

Two credentials: gateway API keys (data plane `/v1/*`, created in the
dashboard or `POST /api/keys`, secret shown once) and the admin credential
(management `/api/*`). Rotate keys by creating a new one, switching
clients, verifying, then deleting the old one.
