# Client bridges

Ready-to-paste configs that point coding tools at Urmate Local Gateway
(`http://127.0.0.1:20200`, OpenAI base `http://127.0.0.1:20200/v1`,
Anthropic base `http://127.0.0.1:20200`).

| Client | Template |
|---|---|
| Codex | `codex/config.toml` |
| Claude Code | `claude-code/settings.env.json` |
| Claude Desktop | `claude-desktop/profile.json` |
| Cursor | `cursor/cursor-settings.txt` |
| Cline | `cline/cline-settings.txt` |
| Continue | `continue/config.yaml` |
| Aider | `aider/aider.env.sh` |
| OpenCode | `opencode/opencode.json` |
| GitHub Copilot (BYOK) | `copilot/copilot-byok.txt` |
| Grok Build | `grok/config.toml` |
| Antigravity | `antigravity/antigravity.txt` |
| ChatGPT Desktop (**experimental**) | `chatgpt-desktop/profile.json` |

Each folder's README covers snapshot → apply → verify → restore. The
machine-readable registry is `clients.json`; `scripts/generate-client-matrix.sh`
regenerates `docs/CLIENT_MATRIX.md` and `docs-site/clients.html` from it.
The dashboard Bridges page and `GET /api/bridges` expose the same set with
automatic snapshots.

Generic rule for any other tool: if it accepts an OpenAI-compatible base
URL, use `http://127.0.0.1:20200/v1` + a gateway key + a model id from
`GET /v1/models`. If it is Anthropic-shaped, use `http://127.0.0.1:20200`.

MIT © Gaurav Kumar Yadav · https://urmate.tech
