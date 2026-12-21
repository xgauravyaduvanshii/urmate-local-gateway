# Cursor bridge

Point Cursor at Urmate Local Gateway (`http://127.0.0.1:20200`).
Protocol: OpenAI Chat. Config location: `Settings > Models > OpenAI API Key + Base URL override`.
Template: [`cursor-settings.txt`](cursor-settings.txt) — replace `<gateway-key>` with a
gateway API key created in the dashboard (API Keys page) or via
`POST /api/keys`. Model ids come from `GET /v1/models`.

Cursor stores this in its own settings store; snapshot = screenshot/export of the Models settings page before changing, restore = re-enter the previous values (or clear the override).

## Snapshot / restore (do this every time)

1. **Snapshot** before applying: copy the current config file aside with a
   timestamp, e.g. `cp <config> <config>.bak-$(date +%Y%m%d%H%M%S)`, or use
   the dashboard Bridges page / `POST /api/bridges/cursor/apply`, which
   snapshots automatically and records an ownership marker.
2. **Apply** by merging the template — never blindly overwrite a config that
   contains your other settings.
3. **Verify**: start the client, send a one-line prompt, and check
   `GET /api/logs?limit=5` (admin) shows the request.
4. **Restore**: put the snapshot back byte-for-byte, or
   `POST /api/bridges/cursor/restore`. If the file changed since apply
   (drift), preview the diff first and ask before overwriting.
5. Revoke the gateway key (`DELETE /api/keys/{id}`) if the client is
   being retired.

MIT © Gaurav Kumar Yadav · https://urmate.tech
