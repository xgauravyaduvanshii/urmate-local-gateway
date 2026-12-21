# GitHub Copilot (CLI / VS Code BYOK) bridge

Point GitHub Copilot (CLI / VS Code BYOK) at Urmate Local Gateway (`http://127.0.0.1:20200`).
Protocol: OpenAI Chat. Config location: `VS Code language-model provider settings`.
Template: [`copilot-byok.txt`](copilot-byok.txt) — replace `<gateway-key>` with a
gateway API key created in the dashboard (API Keys page) or via
`POST /api/keys`. Model ids come from `GET /v1/models`.

Applies to Copilot surfaces that allow bring-your-own-key/custom endpoints. Snapshot your VS Code `settings.json` first; restore by removing the custom provider entry.

## Snapshot / restore (do this every time)

1. **Snapshot** before applying: copy the current config file aside with a
   timestamp, e.g. `cp <config> <config>.bak-$(date +%Y%m%d%H%M%S)`, or use
   the dashboard Bridges page / `POST /api/bridges/copilot/apply`, which
   snapshots automatically and records an ownership marker.
2. **Apply** by merging the template — never blindly overwrite a config that
   contains your other settings.
3. **Verify**: start the client, send a one-line prompt, and check
   `GET /api/logs?limit=5` (admin) shows the request.
4. **Restore**: put the snapshot back byte-for-byte, or
   `POST /api/bridges/copilot/restore`. If the file changed since apply
   (drift), preview the diff first and ask before overwriting.
5. Revoke the gateway key (`DELETE /api/keys/{id}`) if the client is
   being retired.

MIT © Gaurav Kumar Yadav · https://urmate.tech
