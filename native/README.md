# Native helpers

Small Rust helper binary (`ulg-helper`, zero dependencies) for jobs that
genuinely need a separate process boundary.
MIT © Gaurav Kumar Yadav · https://urmate.tech

Rules:
- Helpers never read provider keys or `~/.urmate-gateway/config.json`;
  the gateway passes explicit, minimal arguments. Secrets come only
  from environment variables named by the caller (`--api-key-env`,
  `--token-env`), never argv.
- Loopback by default; non-loopback binds need an explicit flag + token.
- Each mode ships with tests: `cargo test --manifest-path native/Cargo.toml`.

## Modes

```bash
ulg-helper ping [--base http://127.0.0.1:20200]
ulg-helper acp [--model provider/model] [--api-key-env VAR]
    # ACP (Agent Client Protocol) host: JSON-RPC 2.0 over stdio —
    # initialize, session/new, session/prompt (forwarded to the
    # gateway /v1/chat/completions, streamed as session/update),
    # session/cancel, ping.
ulg-helper run [--timeout-ms N] [--cwd DIR] [--env K=V]... -- <program> [args...]
    # Sandboxed child runner: scrubbed environment (allowlist + explicit
    # vars only), hard timeout, capped stdout/stderr, JSON result.
ulg-helper remote serve --root DIR [--bind 127.0.0.1:20201]
             [--token-env VAR] [--allow-exec prog]... [--allow-non-loopback]
ulg-helper remote call --addr 127.0.0.1:20201 --method fs.list [--params '{...}']
    # Remote-workspace helper: jailed fs.list/read/write/stat (symlink
    # escapes rejected) + allowlisted exec over TCP JSON-RPC.
ulg-helper verify [--model provider/model] [--api-key-env VAR] [--json]
    # End-to-end verifier: /healthz identity (ownership proof),
    # /api/status, /api/overview, /v1/models, dashboard HTML, and an
    # optional real chat completion. Exit 0 only if all checks pass.
```

Build: `cargo build --release --manifest-path native/Cargo.toml`.
The desktop bundle ships it as the `ulg-helper` sidecar next to `ulg`.
