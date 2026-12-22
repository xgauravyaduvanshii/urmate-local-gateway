# Sidecar binaries

Tauri `externalBin` expects these files in this folder at bundle time,
named with the Rust target triple (plus `.exe` on Windows):

- `ulg-<target-triple>` — the gateway (from `crates/gateway`)
- `ulg-helper-<target-triple>` — the native helper (from `native/`)
- `node-<target-triple>` — a bundled Node.js runtime (official
  nodejs.org binary, staged by `desktop/scripts/stage-node.sh`) so the
  built-in tunl tunnel works on machines with no Node.js installed.
  The gateway also self-discovers `node`/`node.exe` next to its own
  executable; the desktop shell passes it explicitly as `ULG_NODE`.

e.g. `ulg-x86_64-unknown-linux-gnu`, `ulg-aarch64-apple-darwin`,
`ulg-x86_64-pc-windows-msvc.exe`, `node-x86_64-pc-windows-msvc.exe`.
The desktop-release workflow builds and stages them per matrix target
(and vendors the tunl SDK into `services/tunl/node_modules`, shipped
as a bundle resource); see `../../README.md` for local builds.
Binaries are build artifacts — do not commit them.
