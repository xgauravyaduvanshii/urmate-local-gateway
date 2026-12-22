#!/usr/bin/env bash
# Stage a bundled Node.js runtime as a Tauri externalBin sidecar.
# MIT (c) Gaurav Kumar Yadav, urmate.tech
#
# Usage: stage-node.sh <rust-target-triple> [dest-dir]
#   e.g. stage-node.sh x86_64-pc-windows-msvc desktop/src-tauri/binaries
#
# Downloads the official Node.js binary for the target from nodejs.org,
# verifies it against the release SHASUMS256.txt, and writes
# <dest-dir>/node-<target-triple>[.exe]. The gateway uses this runtime
# for the built-in tunl tunnel sidecar, so Remote Link works on a
# clean machine (notably Windows) with no Node.js installed.
# Override the version with NODE_VERSION (default: pinned LTS).
set -euo pipefail

TARGET="${1:?usage: stage-node.sh <rust-target-triple> [dest-dir]}"
DEST_DIR="${2:-desktop/src-tauri/binaries}"
NODE_VERSION="${NODE_VERSION:-22.14.0}"
BASE="https://nodejs.org/dist/v${NODE_VERSION}"

case "$TARGET" in
  x86_64-pc-windows-msvc)   PKG="win-x64/node.exe";              KIND="exe" ;;
  aarch64-apple-darwin)     PKG="node-v${NODE_VERSION}-darwin-arm64.tar.gz"; KIND="tar" ;;
  x86_64-apple-darwin)      PKG="node-v${NODE_VERSION}-darwin-x64.tar.gz";   KIND="tar" ;;
  x86_64-unknown-linux-gnu) PKG="node-v${NODE_VERSION}-linux-x64.tar.xz";    KIND="tar" ;;
  aarch64-unknown-linux-gnu) PKG="node-v${NODE_VERSION}-linux-arm64.tar.xz"; KIND="tar" ;;
  *) echo "stage-node: unsupported target $TARGET" >&2; exit 1 ;;
esac

EXT=""
[ "$TARGET" = "x86_64-pc-windows-msvc" ] && EXT=".exe"
mkdir -p "$DEST_DIR"
OUT="$DEST_DIR/node-${TARGET}${EXT}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

echo "stage-node: downloading $BASE/$PKG"
curl -fsSL "$BASE/$PKG" -o "$WORK/pkg"
curl -fsSL "$BASE/SHASUMS256.txt" -o "$WORK/SHASUMS256.txt"

# Verify against the official checksum manifest (entry names are the
# dist-relative paths, e.g. "win-x64/node.exe").
EXPECTED="$(awk -v p="$PKG" '$2 == p {print $1}' "$WORK/SHASUMS256.txt")"
if [ -z "$EXPECTED" ]; then
  echo "stage-node: $PKG not found in SHASUMS256.txt" >&2; exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL="$(sha256sum "$WORK/pkg" | awk '{print $1}')"
else
  ACTUAL="$(shasum -a 256 "$WORK/pkg" | awk '{print $1}')"
fi
if [ "$ACTUAL" != "$EXPECTED" ]; then
  echo "stage-node: checksum mismatch for $PKG" >&2
  echo "  expected $EXPECTED" >&2
  echo "  actual   $ACTUAL" >&2
  exit 1
fi
echo "stage-node: checksum OK ($ACTUAL)"

if [ "$KIND" = "exe" ]; then
  cp "$WORK/pkg" "$OUT"
else
  tar -xf "$WORK/pkg" -C "$WORK"
  NODE_BIN="$(find "$WORK" -path '*/bin/node' -type f | head -1)"
  [ -n "$NODE_BIN" ] || { echo "stage-node: bin/node not in tarball" >&2; exit 1; }
  cp "$NODE_BIN" "$OUT"
fi
chmod +x "$OUT" 2>/dev/null || true
ls -la "$OUT"
echo "stage-node: staged $OUT (Node v${NODE_VERSION})"
