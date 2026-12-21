#!/usr/bin/env python3
"""Opt-in telemetry collector for Urmate Local Gateway.

MIT (c) Gaurav Kumar Yadav, urmate.tech. Stdlib only.

Design constraints (see README.md):
- Opt-in only: the gateway sends nothing unless the user enabled telemetry.
- Aggregates only: event name + coarse dimensions. Prompts, completions,
  API keys, file paths and free-text fields are rejected, not stored.
- Append-only JSONL on local disk; no third-party analytics.
Run:  python3 server.py [--port 20210] [--data ./telemetry.jsonl]
"""
import argparse
import json
import re
import threading
from collections import Counter
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ALLOWED_EVENTS = {"app_start", "app_stop", "provider_added", "combo_created",
                  "bridge_applied", "request_summary", "update_checked"}
ALLOWED_FIELDS = {"event", "version", "os", "arch", "provider_count_bucket",
                  "requests_bucket", "install_id"}
_FORBIDDEN = re.compile(r"(key|token|secret|password|prompt|content|path|email)", re.I)
_lock = threading.Lock()
_counts = Counter()
DATA_PATH = "telemetry.jsonl"


def validate(payload):
    """Return (clean_dict, error). Pure function — unit-tested offline."""
    if not isinstance(payload, dict):
        return None, "payload must be an object"
    event = payload.get("event")
    if event not in ALLOWED_EVENTS:
        return None, f"unknown event: {event!r}"
    clean = {}
    for k, v in payload.items():
        if _FORBIDDEN.search(k):
            return None, f"forbidden field: {k}"
        if k not in ALLOWED_FIELDS:
            return None, f"unknown field: {k}"
        if not isinstance(v, (str, int)):
            return None, f"field {k} must be a string or integer"
        if isinstance(v, str) and len(v) > 64:
            return None, f"field {k} too long"
        clean[k] = v
    clean["received_at"] = datetime.now(timezone.utc).isoformat()
    return clean, None


class Handler(BaseHTTPRequestHandler):
    def _send(self, status, obj):
        body = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/healthz":
            self._send(200, {"ok": True, "service": "ulg-telemetry-collector"})
        elif self.path == "/stats":
            with _lock:
                self._send(200, {"events": dict(_counts)})
        else:
            self._send(404, {"error": {"message": "not found"}})

    def do_POST(self):
        if self.path != "/v1/events":
            return self._send(404, {"error": {"message": "not found"}})
        try:
            length = min(int(self.headers.get("Content-Length", 0)), 16384)
            payload = json.loads(self.rfile.read(length) or b"{}")
        except (ValueError, TypeError):
            return self._send(400, {"error": {"message": "invalid JSON"}})
        clean, err = validate(payload)
        if err:
            return self._send(422, {"error": {"message": err}})
        with _lock:
            _counts[clean["event"]] += 1
            with open(DATA_PATH, "a", encoding="utf-8") as f:
                f.write(json.dumps(clean) + "\n")
        self._send(202, {"accepted": True})

    def log_message(self, *args):  # keep stdout clean; no IPs in logs
        pass


def main():
    global DATA_PATH
    ap = argparse.ArgumentParser(description="Urmate Local Gateway telemetry collector (opt-in)")
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=20210)
    ap.add_argument("--data", default=DATA_PATH)
    args = ap.parse_args()
    DATA_PATH = args.data
    print(f"telemetry collector on http://{args.host}:{args.port} -> {DATA_PATH}")
    ThreadingHTTPServer((args.host, args.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
