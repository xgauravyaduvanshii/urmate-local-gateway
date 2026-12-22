# Built-in tunl sidecar

Managed by the gateway (`crates/gateway/src/tunl.rs`) — users never run
this by hand. The gateway embeds `tunl-sidecar.mjs` + `package.json`
and materializes them into the writable runtime directory
`~/.urmate-gateway/tunl/sidecar/` (always an absolute path). Desktop
builds bundle a Node.js runtime (Tauri `externalBin`) and vendor this
folder's `node_modules` as a bundle resource; the gateway copies the
SDK into the runtime directory, so first start needs no Node.js, npm,
or network, and nothing is ever installed into the (possibly
read-only) install directory. Plain CLI builds fall back to Node.js
20+ on PATH plus a one-time `npm install` in the runtime directory.
The gateway supervises the process: transient failures auto-retry with
backoff (same subdomain/URL), a rejected token or missing Node stops
immediately with the real error (stdout protocol + stderr tail are
captured into `~/.urmate-gateway/tunl/tunl.log` and the status API's
`logTail`), and auto-start on gateway boot works when enabled.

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
