# Codex bridge

Point Codex at Urmate Local Gateway (`http://127.0.0.1:20200`).
Protocol: OpenAI Responses + Chat. Config location: `~/.codex/config.toml`.
Template: [`config.toml`](config.toml) — replace `<gateway-key>` with a
gateway API key created in the dashboard (API Keys page) or via
`POST /api/keys`. Model ids come from `GET /v1/models`.

Set `ULG_API_KEY` to a gateway key. Use `wire_api = "chat"` if your Codex build prefers Chat Completions. Model ids come from `GET /v1/models`.

## Snapshot / restore (do this every time)

1. **Snapshot** before applying: copy the current config file aside with a
   timestamp, e.g. `cp <config> <config>.bak-$(date +%Y%m%d%H%M%S)`, or use
   the dashboard Bridges page / `POST /api/bridges/codex/apply`, which
   snapshots automatically and records an ownership marker.
2. **Apply** by merging the template — never blindly overwrite a config that
   contains your other settings.
3. **Verify**: start the client, send a one-line prompt, and check
   `GET /api/logs?limit=5` (admin) shows the request.
4. **Restore**: put the snapshot back byte-for-byte, or
   `POST /api/bridges/codex/restore`. If the file changed since apply
   (drift), preview the diff first and ask before overwriting.
5. Revoke the gateway key (`DELETE /api/keys/{id}`) if the client is
   being retired.

## Hooks (`UserPromptSubmit` / `Stop` "hook failed", exit 1)

Urmate Local Gateway **generates no Codex hooks**. Connect / reload /
disconnect preserve your own `[[hooks.<Event>]]` tables in
`~/.codex/config.toml` verbatim and never touch `~/.codex/hooks.json`
(`ulg codex status` lists detected hook events). So if Codex reports
`UserPromptSubmit hook failed` or `Stop hook failed` with exit code 1,
the hook command itself is failing — usually a wrong interpreter or an
unquoted Windows path. Make hooks fail-open so a broken hook can never
block a prompt:

- POSIX shell: end the command with `|| exit 0`
  (e.g. `command = "bash ~/.codex/hooks/stop.sh || exit 0"`).
- Windows CMD: quote paths with spaces and end with `exit /b 0`.
- PowerShell: wrap in `try { ... } catch {}` and `exit 0`; quote paths
  like `'C:\Users\O''Brien\.codex\hooks\stop.ps1'` (double the
  apostrophe inside single quotes).
- A hook that talks to the gateway must tolerate it being down
  (short timeout, ignore connection errors, still exit 0).

The launcher shim (`ulg codex shim install`) is fail-open the same way:
if the gateway does not come up, it launches the real Codex anyway and
propagates Codex's own exit code. Re-run `ulg codex shim install`
(or dashboard → Clients → Codex → Repair shim) to refresh an older shim.

MIT © Gaurav Kumar Yadav · https://urmate.tech
