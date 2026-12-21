# ChatGPT Desktop bridge

> **Experimental** — see the notes below before using.

Point ChatGPT Desktop at Urmate Local Gateway (`http://127.0.0.1:20200`).
Protocol: OpenAI Chat (experimental shim). Config location: `app profile (experimental)`.
Template: [`profile.json`](profile.json) — replace `<gateway-key>` with a
gateway API key created in the dashboard (API Keys page) or via
`POST /api/keys`. Model ids come from `GET /v1/models`.

EXPERIMENTAL: the desktop app does not officially support custom endpoints in all builds. This template documents the intended shape for builds/profiles that do; if yours does not, do not patch the app — use Codex, Cursor, or another supported client instead.

## Snapshot / restore (do this every time)

1. **Snapshot** before applying: copy the current config file aside with a
   timestamp, e.g. `cp <config> <config>.bak-$(date +%Y%m%d%H%M%S)`, or use
   the dashboard Bridges page / `POST /api/bridges/chatgpt-desktop/apply`, which
   snapshots automatically and records an ownership marker.
2. **Apply** by merging the template — never blindly overwrite a config that
   contains your other settings.
3. **Verify**: start the client, send a one-line prompt, and check
   `GET /api/logs?limit=5` (admin) shows the request.
4. **Restore**: put the snapshot back byte-for-byte, or
   `POST /api/bridges/chatgpt-desktop/restore`. If the file changed since apply
   (drift), preview the diff first and ask before overwriting.
5. Revoke the gateway key (`DELETE /api/keys/{id}`) if the client is
   being retired.

MIT © Gaurav Kumar Yadav · https://urmate.tech
