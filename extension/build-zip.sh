#!/usr/bin/env bash
# Package the Urmate MuseAI Cookie Sync extension as a zip for
# chrome://extensions ("Load unpacked" works on this folder directly too).
set -euo pipefail
cd "$(dirname "$0")"
VERSION="$(python3 -c "import json;print(json.load(open('manifest.json'))['version'])")"
OUT="urmate-museai-cookie-sync-v${VERSION}.zip"
rm -f "$OUT"
zip -r "$OUT" manifest.json background.js popup.html popup.css popup.js \
  icon-16.png icon-32.png icon-48.png icon-128.png icon-512.png README.md
echo "Built $OUT"
