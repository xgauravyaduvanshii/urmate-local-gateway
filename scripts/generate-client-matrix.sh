#!/usr/bin/env bash
# Regenerate docs/CLIENT_MATRIX.md + docs-site/clients.html from bridges/clients.json
set -euo pipefail
cd "$(dirname "$0")/.."
exec python3 scripts/generate-client-matrix.py
