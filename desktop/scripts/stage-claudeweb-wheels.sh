#!/usr/bin/env bash
# Stage curl_cffi wheels for the Claude Web sidecar into claudeweb/wheels/.
# MIT (c) Gaurav Kumar Yadav, urmate.tech
#
# Usage: stage-claudeweb-wheels.sh <rust-target-triple> [dest-dir]
#   e.g. stage-claudeweb-wheels.sh x86_64-pc-windows-msvc claudeweb/wheels
#
# Why: claude.ai Cloudflare-checks plain HTTP clients (HTTP 403), so the
# sidecar needs curl_cffi (Chrome TLS impersonation). A clean user
# machine — notably Windows — does not have it installed. The sidecar
# auto-installs it on first start into a private vendor dir; with these
# wheels bundled it does so OFFLINE (`pip install --no-index
# --find-links wheels`), otherwise it falls back to PyPI. Bundling is
# feasible cross-platform because curl_cffi ships a single abi3 wheel
# per platform (cp310-abi3, ~2 MB, covering Python 3.10+); only its
# cffi dependency is per-Python-version, so we stage cffi for each
# supported Python (override with PYTHON_VERSIONS="3.11 3.12").
# certifi/pycparser are pure-Python. Total ~3 MB on Windows
# (the Linux manylinux wheel is larger, ~14 MB).
#
# tauri.conf.json already ships the whole claudeweb/ dir as a bundle
# resource ("../../claudeweb": "claudeweb"), so wheels staged here
# before `tauri build` land in the installer automatically — no
# separate resources entry (one would also break builds where the
# wheels dir does not exist yet). Wheels are build artifacts: they are
# gitignored (claudeweb/.gitignore), never committed.
set -euo pipefail

TARGET="${1:?usage: stage-claudeweb-wheels.sh <rust-target-triple> [dest-dir]}"
DEST_DIR="${2:-claudeweb/wheels}"
PYTHON_VERSIONS="${PYTHON_VERSIONS:-3.10 3.11 3.12 3.13 3.14}"
SPEC="${CURL_CFFI_SPEC:-curl_cffi}"

case "$TARGET" in
  x86_64-pc-windows-msvc)   PLATFORM="win_amd64" ;;
  aarch64-pc-windows-msvc)  PLATFORM="win_arm64" ;;
  aarch64-apple-darwin)     PLATFORM="macosx_11_0_arm64" ;;
  x86_64-apple-darwin)      PLATFORM="macosx_10_9_x86_64" ;;
  x86_64-unknown-linux-gnu) PLATFORM="manylinux2014_x86_64" ;;
  aarch64-unknown-linux-gnu) PLATFORM="manylinux2014_aarch64" ;;
  *) echo "stage-claudeweb-wheels: unsupported target $TARGET" >&2; exit 1 ;;
esac

PYTHON_BIN="${PYTHON:-}"
if [ -z "$PYTHON_BIN" ]; then
  if command -v python3 >/dev/null 2>&1; then PYTHON_BIN=python3;
  elif command -v python >/dev/null 2>&1; then PYTHON_BIN=python;
  else echo "stage-claudeweb-wheels: no python3/python on PATH" >&2; exit 1; fi
fi

mkdir -p "$DEST_DIR"
# Drop stale wheels from a previous target/version staging run.
rm -f "$DEST_DIR"/*.whl

for version in $PYTHON_VERSIONS; do
  abi="cp$(echo "$version" | tr -d '.')"
  echo "stage-claudeweb-wheels: $SPEC for $PLATFORM / Python $version ($abi)"
  # One Python version failing (no wheel yet) must not abort staging
  # for the rest — that silently shipped installers with NO wheels.
  "$PYTHON_BIN" -m pip download \
    --only-binary=:all: \
    --platform "$PLATFORM" \
    --python-version "$version" \
    --implementation cp \
    --abi "$abi" \
    --dest "$DEST_DIR" \
    "$SPEC" || echo "stage-claudeweb-wheels: WARNING no wheels for Python $version/$PLATFORM (continuing)" >&2
done

COUNT="$(ls "$DEST_DIR"/*.whl 2>/dev/null | wc -l | tr -d ' ')"
if [ "$COUNT" -eq 0 ] || ! ls "$DEST_DIR"/curl_cffi-*.whl >/dev/null 2>&1; then
  echo "stage-claudeweb-wheels: no curl_cffi wheel staged for $TARGET" >&2
  exit 1
fi
ls -la "$DEST_DIR"
echo "stage-claudeweb-wheels: staged $COUNT wheels for $TARGET ($PLATFORM) in $DEST_DIR"
