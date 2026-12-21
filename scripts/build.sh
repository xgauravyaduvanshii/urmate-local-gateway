#!/usr/bin/env bash
# Release build: dashboard dist + optimized Rust binary. MIT (c) Gaurav Kumar Yadav
set -euo pipefail
cd "$(dirname "$0")/.."
if command -v npm >/dev/null 2>&1; then
  (cd dashboard && { npm ci --no-audit --no-fund 2>/dev/null || npm install --no-audit --no-fund; } && npm run build)
else
  echo "npm not found; building gateway without a fresh dashboard dist" >&2
fi
cargo build --release --manifest-path crates/gateway/Cargo.toml
BIN="crates/gateway/target/release/ulg"
[ -f "$BIN.exe" ] && BIN="$BIN.exe"
echo "Built: $BIN"
"$BIN" --version 2>/dev/null || true
