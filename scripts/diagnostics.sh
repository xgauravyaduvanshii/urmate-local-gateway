#!/usr/bin/env bash
# Diagnostics bundle for bug reports: versions, health, config shape (secrets
# masked), port state. Prints to stdout; review before sharing anywhere.
# MIT (c) Gaurav Kumar Yadav, urmate.tech
set -uo pipefail
PORT="${ULG_PORT:-20200}"
echo "== Urmate Local Gateway diagnostics =="
echo "date: $(date -u +%FT%TZ)  os: $(uname -srm)"
command -v ulg >/dev/null && echo "ulg: $(ulg --version 2>/dev/null || echo present)"
command -v cargo >/dev/null && echo "cargo: $(cargo --version)"
command -v node >/dev/null && echo "node: $(node --version)"
command -v python3 >/dev/null && echo "python3: $(python3 --version 2>&1)"
echo "-- health (127.0.0.1:$PORT) --"
curl -s -m 3 "http://127.0.0.1:$PORT/healthz" || echo "UNREACHABLE (is 'ulg start' running?)"
echo; echo "-- readiness --"
curl -s -m 3 "http://127.0.0.1:$PORT/readyz" || echo "UNREACHABLE"
echo; echo "-- port listener --"
( ss -ltnp 2>/dev/null || netstat -an 2>/dev/null || true ) | grep ":$PORT" || echo "nothing listening on $PORT"
CONFIG="${ULG_CONFIG:-$HOME/.urmate-gateway/config.json}"
echo "-- config: $CONFIG --"
if [ -f "$CONFIG" ]; then
  ls -l "$CONFIG"
  # Shape only: keys and provider ids, every value that looks secret masked.
  python3 - "$CONFIG" <<'PY' 2>/dev/null || echo "(could not parse config)"
import json, sys
cfg = json.load(open(sys.argv[1]))
def mask(v):
    if isinstance(v, dict): return {k: mask(x) for k, x in v.items()}
    if isinstance(v, list): return [mask(x) for x in v]
    if isinstance(v, str) and len(v) > 12: return v[:2] + "***" + v[-2:]
    return v
print(json.dumps(mask(cfg), indent=2)[:4000])
PY
else
  echo "no config file yet (first run creates it)"
fi
echo "== end (secrets masked; still review before sharing) =="
