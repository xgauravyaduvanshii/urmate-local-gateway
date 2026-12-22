# Built-in tunl sidecar

Managed by the gateway (`crates/gateway/src/tunl.rs`) — users never run
this by hand. The gateway embeds `tunl-sidecar.mjs` + `package.json`,
materializes them into `~/.urmate-gateway/tunl/sidecar/`, runs
`npm install` there on first tunnel start, and supervises the process
(auto-restart with the same subdomain after a crash, auto-start on
gateway boot when enabled).

- Dependency: `@urmatetech/tunl-sdk` 0.1.0 (Node.js >= 20).
- Verified SDK API: `startTunnel({ port, subdomain, name, cwd, localHost, log })`
  resolves to `{ publicUrl, tunnelId, stop() }`. There is no `token`
  option; the SDK reads `TUNNEL_TOKEN` from the environment (then
  `<cwd>/.env.local`, then the tunl CLI config, else interactive
  device-code login — the gateway always supplies the env token so the
  sidecar stays non-interactive).
- Gateway API: `GET /api/tunl/status`, `POST /api/tunl/start`,
  `POST /api/tunl/stop`, `POST /api/tunl/config` (admin routes).
- Token storage: `~/.urmate-gateway/tunl/config.json`, mode 0600;
  never returned by the API or logged.

MIT (c) Gaurav Kumar Yadav, urmate.tech.
