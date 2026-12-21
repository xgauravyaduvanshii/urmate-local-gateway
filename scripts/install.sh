#!/usr/bin/env bash
# Urmate Local Gateway installer (Linux/macOS) — MIT (c) Gaurav Kumar Yadav, urmate.tech
# Builds the Rust gateway (+ dashboard if npm is present) and installs `ulg`
# into ${ULG_INSTALL_DIR:-$HOME/.local/bin}. No sudo, no network beyond cargo/npm.
set -euo pipefail
cd "$(dirname "$0")/.."
INSTALL_DIR="${ULG_INSTALL_DIR:-$HOME/.local/bin}"

command -v cargo >/dev/null 2>&1 || { echo "Rust not found. Install it: https://rustup.rs" >&2; exit 1; }

if command -v npm >/dev/null 2>&1; then
  echo "==> Building dashboard"
  (cd dashboard && { npm ci --no-audit --no-fund 2>/dev/null || npm install --no-audit --no-fund; } && npm run build)
else
  echo "==> npm not found; skipping dashboard build (API/CLI still work)" >&2
fi

echo "==> Building gateway (release)"
cargo build --release --manifest-path crates/gateway/Cargo.toml

mkdir -p "$INSTALL_DIR"
cp "crates/gateway/target/release/ulg" "$INSTALL_DIR/ulg"
chmod +x "$INSTALL_DIR/ulg"
echo "Installed: $INSTALL_DIR/ulg"
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) echo "Note: $INSTALL_DIR is not on your PATH. Add: export PATH=\"$INSTALL_DIR:\$PATH\"" ;;
esac
echo "Run:  ulg start     # gateway + dashboard at http://127.0.0.1:20200"
