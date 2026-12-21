# Scripts

| Script | Purpose |
|---|---|
| `install.sh` / `install.ps1` | Build + install `ulg` to `~/.local/bin` (no sudo/admin) |
| `dev.sh` | Build dashboard, run gateway in foreground on 127.0.0.1:20200 |
| `build.sh` | Release build (dashboard dist + Rust binary) |
| `release.sh [version]` | Privacy scan, build, package `dist-release/` tarball + sha256 (no tag/publish) |
| `privacy-scan.sh [paths]` | Fail on secret-shaped strings, foreign branding, personal paths |
| `diagnostics.sh` | Masked diagnostics bundle for bug reports |
| `generate-client-matrix.sh` | Regenerate client matrix docs from `bridges/clients.json` |

MIT © Gaurav Kumar Yadav · https://urmate.tech
