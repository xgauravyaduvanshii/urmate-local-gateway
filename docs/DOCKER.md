# Docker

```bash
docker build -t urmate-local-gateway .
ULG_BOOTSTRAP_TOKEN=$(openssl rand -hex 24) docker compose up -d
open http://127.0.0.1:20200
```

- Multi-stage image: Node builds the dashboard, Rust builds `ulg`, runtime
  is slim Debian running as a non-root user with a `/healthz` healthcheck.
- Compose maps the port to **loopback only** (`127.0.0.1:20200`). Inside the
  container the gateway binds `0.0.0.0`; widening the host mapping exposes
  the management API to your network — only do that with a bootstrap token
  claimed and gateway keys set.
- Config persists in the `ulg-config` volume
  (`/home/ulg/.urmate-gateway`). Back it up like any credential store.
- `ULG_BOOTSTRAP_TOKEN` is required by compose and used once to claim admin
  on first boot; rotate/remove it afterwards per the dashboard prompt.
