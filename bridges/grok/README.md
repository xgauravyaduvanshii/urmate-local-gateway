# Grok Build bridge

Point Grok Build at Urmate Local Gateway (`http://127.0.0.1:20200`).
Protocol: OpenAI Chat. Config location: `~/.grok/config.toml (model registration)`.
Template: [`config.toml`](config.toml) — replace `<gateway-key>` with a
gateway API key created in the dashboard (API Keys page) or via
`POST /api/keys`. Model ids come from `GET /v1/models`.

Only relevant when the Grok client home exists. Registration is additive; restore removes the `[models.urmate]` table.

## Snapshot / restore (do this every time)

1. **Snapshot** before applying: copy the current config file aside with a
   timestamp, e.g. `cp <config> <config>.bak-$(date +%Y%m%d%H%M%S)`, or use
   the dashboard Bridges page / `POST /api/bridges/grok/apply`, which
   snapshots automatically and records an ownership marker.
2. **Apply** by merging the template — never blindly overwrite a config that
   contains your other settings.
3. **Verify**: start the client, send a one-line prompt, and check
   `GET /api/logs?limit=5` (admin) shows the request.
4. **Restore**: put the snapshot back byte-for-byte, or
   `POST /api/bridges/grok/restore`. If the file changed since apply
   (drift), preview the diff first and ask before overwriting.
5. Revoke the gateway key (`DELETE /api/keys/{id}`) if the client is
   being retired.

MIT © Gaurav Kumar Yadav · https://urmate.tech
