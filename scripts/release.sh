#!/usr/bin/env bash
# Package a release tarball/zip for the current platform into dist-release/.
# Usage: scripts/release.sh [version]   (default: read from sdk/js/package.json)
# Does NOT tag, push, or publish — that stays a human decision.
# MIT (c) Gaurav Kumar Yadav, urmate.tech
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION="${1:-$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' sdk/js/package.json | head -1)}"
[ -n "$VERSION" ] || { echo "could not determine version" >&2; exit 1; }

./scripts/privacy-scan.sh
./scripts/build.sh

OS="$(uname -s | tr '[:upper:]' '[:lower:]')"; ARCH="$(uname -m)"
case "$OS" in mingw*|msys*|cygwin*) OS="windows";; darwin) OS="macos";; esac
NAME="urmate-local-gateway-v${VERSION}-${OS}-${ARCH}"
STAGE="dist-release/$NAME"
rm -rf "$STAGE"; mkdir -p "$STAGE"
BIN="crates/gateway/target/release/ulg"; [ -f "$BIN.exe" ] && BIN="$BIN.exe"
cp "$BIN" "$STAGE/"
[ -d dashboard/dist ] && cp -R dashboard/dist "$STAGE/dashboard"
cp -R bridges docs sdk skills "$STAGE/" 2>/dev/null || true
cp LICENSE SECURITY.md CHANGELOG.md "$STAGE/" 2>/dev/null || true
cat > "$STAGE/QUICKSTART.txt" <<EOF
Urmate Local Gateway v$VERSION — by Gaurav Kumar Yadav (https://urmate.tech)
Run:  ./ulg start        # gateway + dashboard at http://127.0.0.1:20200
Docs: docs/ in this archive, or https://urmate.tech
EOF
( cd dist-release && { tar -czf "$NAME.tar.gz" "$NAME" 2>/dev/null || zip -qr "$NAME.zip" "$NAME"; } )
( cd dist-release && (sha256sum "$NAME".* 2>/dev/null || shasum -a 256 "$NAME".*) > "$NAME.sha256" )
echo "Release artifacts in dist-release/:"
ls -1 dist-release/
