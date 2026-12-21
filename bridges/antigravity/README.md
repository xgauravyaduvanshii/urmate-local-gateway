# Antigravity bridge

Point Antigravity at Urmate Local Gateway (`http://127.0.0.1:20200`).
Protocol: OpenAI Chat. Config location: `app settings > custom model endpoint`.
Template: [`antigravity.txt`](antigravity.txt) — replace `<gateway-key>` with a
gateway API key created in the dashboard (API Keys page) or via
`POST /api/keys`. Model ids come from `GET /v1/models`.

Connect/disconnect is a settings toggle; snapshot = note the previous endpoint/model before switching, restore = switch back.

## Snapshot / restore (do this every time)

1. **Snapshot** before applying: copy the current config file aside with a
   timestamp, e.g. `cp <config> <config>.bak-$(date +%Y%m%d%H%M%S)`, or use
   the dashboard Bridges page / `POST /api/bridges/antigravity/apply`, which
   snapshots automatically and records an ownership marker.
2. **Apply** by merging the template — never blindly overwrite a config that
   contains your other settings.
3. **Verify**: start the client, send a one-line prompt, and check
   `GET /api/logs?limit=5` (admin) shows the request.
4. **Restore**: put the snapshot back byte-for-byte, or
   `POST /api/bridges/antigravity/restore`. If the file changed since apply
   (drift), preview the diff first and ask before overwriting.
5. Revoke the gateway key (`DELETE /api/keys/{id}`) if the client is
   being retired.

MIT © Gaurav Kumar Yadav · https://urmate.tech
