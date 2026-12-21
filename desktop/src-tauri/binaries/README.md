# Sidecar binaries

Tauri `externalBin` expects `ulg-<target-triple>` (plus `.exe` on Windows)
in this folder at bundle time, e.g. `ulg-x86_64-unknown-linux-gnu`,
`ulg-aarch64-apple-darwin`, `ulg-x86_64-pc-windows-msvc.exe`.
Copy from `crates/gateway/target/release/ulg` after `./scripts/build.sh`
(see ../README.md). Binaries are build artifacts — do not commit them.
