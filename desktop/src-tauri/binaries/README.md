# Sidecar binaries

Tauri `externalBin` expects these files in this folder at bundle time,
named with the Rust target triple (plus `.exe` on Windows):

- `ulg-<target-triple>` — the gateway (from `crates/gateway`)
- `ulg-helper-<target-triple>` — the native helper (from `native/`)

e.g. `ulg-x86_64-unknown-linux-gnu`, `ulg-aarch64-apple-darwin`,
`ulg-x86_64-pc-windows-msvc.exe`. The desktop-release workflow builds
and stages them per matrix target; see `../../README.md` for local
builds. Binaries are build artifacts — do not commit them.
