#!/usr/bin/env bash
# Dev loop: build dashboard once, run gateway in foreground on 127.0.0.1:20200.
# MIT (c) Gaurav Kumar Yadav, urmate.tech
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "${ULG_SKIP_DASHBOARD:-0}" != "1" ] && command -v npm >/dev/null 2>&1; then
  (cd dashboard && { [ -d node_modules ] || npm install --no-audit --no-fund; } && npm run build)
fi
echo "Gateway + dashboard: http://127.0.0.1:${ULG_PORT:-20200}  (Ctrl-C to stop)"
exec cargo run --manifest-path crates/gateway/Cargo.toml -- start
