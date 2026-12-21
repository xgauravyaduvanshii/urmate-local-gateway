# Claude Desktop bridge

Point Claude Desktop at Urmate Local Gateway (`http://127.0.0.1:20200`).
Protocol: Anthropic Messages (gateway profile). Config location: `app config library (profile)`.
Template: [`profile.json`](profile.json) — replace `<gateway-key>` with a
gateway API key created in the dashboard (API Keys page) or via
`POST /api/keys`. Model ids come from `GET /v1/models`.

Add as a gateway/custom profile in the app's config library if your build exposes one; otherwise use the dashboard Bridges page, which writes the profile with an ownership marker. Experimental surfaces vary by app version — preview before applying.

## Snapshot / restore (do this every time)

1. **Snapshot** before applying: copy the current config file aside with a
   timestamp, e.g. `cp <config> <config>.bak-$(date +%Y%m%d%H%M%S)`, or use
   the dashboard Bridges page / `POST /api/bridges/claude-desktop/apply`, which
   snapshots automatically and records an ownership marker.
2. **Apply** by merging the template — never blindly overwrite a config that
   contains your other settings.
3. **Verify**: start the client, send a one-line prompt, and check
   `GET /api/logs?limit=5` (admin) shows the request.
4. **Restore**: put the snapshot back byte-for-byte, or
   `POST /api/bridges/claude-desktop/restore`. If the file changed since apply
   (drift), preview the diff first and ask before overwriting.
5. Revoke the gateway key (`DELETE /api/keys/{id}`) if the client is
   being retired.

MIT © Gaurav Kumar Yadav · https://urmate.tech
