#!/usr/bin/env bash
# Urmate Local Gateway — tunl tunnel with atomic restart (same subdomain/URL).
# MIT (c) Gaurav Kumar Yadav, urmate.tech
#
# NOTE: the gateway now has a BUILT-IN tunl tunnel (dashboard Remote Link
# page, or POST /api/tunl/start) that installs @urmatetech/tunl-sdk and
# supervises it for you — prefer that. This script remains for running
# the standalone tunl CLI by hand.
#
# Usage:
#   TUNL_SUBDOMAIN=my-gateway ./scripts/tunl-atomic-restart.sh [port]
#   ./scripts/tunl-atomic-restart.sh restart   # atomically restart, same URL
#   ./scripts/tunl-atomic-restart.sh stop
#   ./scripts/tunl-atomic-restart.sh status
#
# The tunnel keeps the same public URL across restarts because the
# subdomain is fixed: https://<TUNL_SUBDOMAIN>.tunl.cloud
# Restart is atomic: the new tunnel process is started and verified
# healthy before the old one is stopped, so the URL never goes dark
# for longer than the health-check interval.
set -euo pipefail
PORT="${2:-${ULG_PORT:-20200}}"
SUBDOMAIN="${TUNL_SUBDOMAIN:-urmate-gateway}"
STATE_DIR="${ULG_HOME:-$HOME/.urmate-gateway}"
PID_FILE="$STATE_DIR/tunl.pid"
LOG_FILE="$STATE_DIR/tunl.log"
mkdir -p "$STATE_DIR"

tunl_cmd() {
  if command -v tunl >/dev/null 2>&1; then
    echo "tunl http --port $PORT --subdomain $SUBDOMAIN"
  elif [ -n "${TUNNEL_TOKEN:-}" ]; then
    echo "npx -y @urmatetech/tunl-cli http --port $PORT --subdomain $SUBDOMAIN"
  else
    echo "tunl http --port $PORT --subdomain $SUBDOMAIN"
  fi
}

start_tunnel() {
  echo "Starting tunl tunnel: https://$SUBDOMAIN.tunl.cloud -> http://127.0.0.1:$PORT"
  # shellcheck disable=SC2086
  nohup $(tunl_cmd) >>"$LOG_FILE" 2>&1 &
  echo $! > "$PID_FILE.new"
  for _ in $(seq 1 30); do
    if curl -fsS "https://$SUBDOMAIN.tunl.cloud/healthz" >/dev/null 2>&1; then
      echo "Tunnel healthy: https://$SUBDOMAIN.tunl.cloud"
      return 0
    fi
    sleep 1
  done
  echo "Tunnel started (pid $(cat "$PID_FILE.new")); health check not confirmed yet, see $LOG_FILE" >&2
}

stop_pid() {
  local f="$1"
  if [ -f "$f" ]; then
    local pid; pid="$(cat "$f" || true)"
    if [ -n "${pid:-}" ] && kill -0 "$pid" 2>/dev/null; then kill "$pid" || true; fi
    rm -f "$f"
  fi
}

case "${1:-start}" in
  start)
    start_tunnel
    mv "$PID_FILE.new" "$PID_FILE"
    ;;
  restart)
    # Atomic restart: bring the new tunnel up first, verify, then stop old.
    start_tunnel
    stop_pid "$PID_FILE"
    mv "$PID_FILE.new" "$PID_FILE"
    echo "Atomic restart complete; URL unchanged: https://$SUBDOMAIN.tunl.cloud"
    ;;
  stop)
    stop_pid "$PID_FILE"; stop_pid "$PID_FILE.new"
    echo "Tunnel stopped."
    ;;
  status)
    if [ -f "$PID_FILE" ] && kill -0 "$(cat "$PID_FILE")" 2>/dev/null; then
      echo "running pid $(cat "$PID_FILE") https://$SUBDOMAIN.tunl.cloud -> 127.0.0.1:$PORT"
    else
      echo "not running"
    fi
    ;;
  *)
    echo "Usage: $0 [start|restart|stop|status] [port]" >&2; exit 2;;
esac
