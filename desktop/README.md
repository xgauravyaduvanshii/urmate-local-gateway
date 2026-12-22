# Urmate Local Gateway — Desktop (Tauri)

Tauri 2 shell around the same Svelte dashboard + Rust gateway.
MIT © Gaurav Kumar Yadav · https://urmate.tech

Features:
- **Sidecar lifecycle + bootstrap**: attaches to a gateway already
  answering on `127.0.0.1:20200` (ownership proof via `/healthz`
  name/owner fields — a foreign process on the port is never killed or
  fought), otherwise starts the bundled `ulg` sidecar; splash screen
  navigates to the dashboard once the gateway answers.
- **Tray**: live status, providers/accounts, quota/usage summary,
  start/stop/restart, start-at-login, dashboard zoom (persisted),
  CLI install, update check + badge, quit. Close = hide to tray.
- **Recovery**: persisted state file (clean-shutdown flag, crash
  history, zoom), cold-start decisions (attach / foreign / start /
  recover-after-crash), supervision latch (5 restarts/10 min,
  exponential backoff, then pause until manual start).
- **CLI on PATH**: installs a marked `ulg` shim — `~/.local/bin/ulg`
  on POSIX; `%LOCALAPPDATA%\UrmateGateway\bin\ulg.cmd` + user Path +
  user-only ACL on Windows. Never overwrites a foreign `ulg`.
- **Updater**: signed Tauri updater with tray badge and supervised
  restart after install. Config is injected by CI from secrets (see
  below); unsigned dev builds report "updater not configured".
- **Installers**: macOS `.dmg`, Windows `.msi`/NSIS, Linux
  `.AppImage`/`.deb`/`.rpm` via `.github/workflows/desktop-release.yml`.

## Layout

```
desktop/
  scripts/generate-icons.py     logo -> PNG/ICO/ICNS icon set (Pillow)
  scripts/stage-node.sh         bundled Node runtime -> src-tauri/binaries
  scripts/stage-claudeweb-wheels.sh
                                curl_cffi wheels -> claudeweb/wheels
                                (offline auto-install in the sidecar)
  scripts/inject-updater-config.py  CI: updater config from secrets
  scripts/make-latest-json.py   CI: updater manifest from artifacts
  src-tauri/
    tauri.conf.json             window, bundle, sidecars (no updater
                                placeholder — injected at release time)
    capabilities/default.json   least-privilege, loopback origin only
    src/lib.rs                  setup, bootstrap navigation, loops
    src/gateway.rs              loopback probe + accounts/quota summary
    src/sidecar.rs              sidecar spawn + supervision
    src/recovery.rs             cold-start decisions + latch + state
    src/tray.rs                 tray menu, badge, refresh
    src/cli_install.rs          `ulg` CLI-on-PATH installer
    src/commands.rs             dashboard-callable commands
    icons/                      generated icon set (committed)
    binaries/                   sidecars ulg[-helper]-<triple>[.exe] +
                                bundled Node runtime node-<triple>[.exe]
                                (build artifacts, not committed)
```

## Build locally (needs platform SDKs)

Prerequisites: Rust, Node 22, Tauri CLI v2, plus per-OS webview deps —
Linux: `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev
librsvg2-dev patchelf`; macOS: Xcode; Windows: MSVC + WebView2.

```bash
cd dashboard && npm ci && npm run build && cd ..
cargo build --release --manifest-path crates/gateway/Cargo.toml
cargo build --release --manifest-path native/Cargo.toml
TRIPLE=$(rustc -vV | sed -n 's/host: //p')
cp crates/gateway/target/release/ulg desktop/src-tauri/binaries/ulg-$TRIPLE
cp native/target/release/ulg-helper  desktop/src-tauri/binaries/ulg-helper-$TRIPLE
# Bundled Node runtime (tunl tunnel sidecar) + vendored tunl SDK
# resource, so Remote Link works with no Node.js/npm on the machine:
bash desktop/scripts/stage-node.sh "$TRIPLE" desktop/src-tauri/binaries
(cd services/tunl && npm install --omit=dev --no-audit --no-fund)
# curl_cffi wheels for the Claude Web sidecar (Cloudflare impersonation
# transport). tauri.conf.json ships the whole claudeweb/ dir as a bundle
# resource, so staged wheels land in the installer and the sidecar
# auto-installs from them offline on first start (PyPI fallback).
bash desktop/scripts/stage-claudeweb-wheels.sh "$TRIPLE" claudeweb/wheels
cd desktop && npx -y @tauri-apps/cli@^2 build
```

Regenerate icons after a logo change:
`python3 desktop/scripts/generate-icons.py`

## Cloud builds, signing & updater

`.github/workflows/desktop-release.yml` (tag `v*` or manual dispatch)
builds every platform, runs native + desktop tests, builds the macOS
companion, and on tags publishes a release with `latest.json`.

Signing is secret-driven and optional — without secrets, artifacts are
unsigned developer builds and the release notes say so:

- **Updater**: `cargo tauri signer generate`; set repo variable
  `TAURI_UPDATER_PUBKEY` and secret `TAURI_SIGNING_PRIVATE_KEY`
  (+ optional password). CI then injects the updater config, produces
  signed updater artifacts, and populates `latest.json`.
- **macOS**: Developer ID + notarization via `APPLE_CERTIFICATE`,
  `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`,
  `APPLE_PASSWORD`, `APPLE_TEAM_ID` secrets.
- **Windows**: Authenticode via `bundle.windows.certificateThumbprint`
  on a runner with the cert, or sign the `.msi`/`.exe` after download.
- **Linux**: `.AppImage`/`.deb`/`.rpm` build unsigned by default.
