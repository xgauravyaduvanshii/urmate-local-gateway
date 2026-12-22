#!/usr/bin/env python3
"""Claude Web sidecar for Urmate Local Gateway.

Clean-room service exposing the user's own claude.ai session through
OpenAI Chat/Responses and Anthropic Messages endpoints. Binds
127.0.0.1:8769 (CLAUDEWEB_PORT). Config from CLAUDEWEB_CONFIG or
config.json beside this script: {"cookie": "...", "timezone":
"Asia/Kolkata", "proxy": "", "org_id": ""}. The cookie may also come
from CLAUDEWEB_COOKIE; the proxy from CLAUDEWEB_PROXY / HTTPS_PROXY.
Secrets are never logged.

Protocol (cookie auth): GET /api/organizations -> organization id,
POST /api/organizations/{org}/chat_conversations {name, uuid} creates a
chat, POST .../chat_conversations/{chat}/completion
{prompt, timezone, model, attachments: [], files: []} streams SSE
events of type "completion" carrying text deltas, and the chat is
DELETEd afterwards so the account history stays clean.

claude.ai sits behind Cloudflare bot checks: plain urllib requests are
often challenged (HTTP 403). When the optional `curl_cffi` package is
installed it is used with Chrome TLS impersonation, which passes those
checks far more reliably (`pip install curl_cffi`). Without it the
sidecar still works via urllib and reports a clear, actionable error
when Cloudflare blocks a request. An optional proxy (config "proxy" or
CLAUDEWEB_PROXY / HTTPS_PROXY) is honoured by both transports.

Owner: Gaurav Kumar Yadav — urmate.tech, MIT.
"""
from __future__ import annotations
import argparse, json, os, re, time, urllib.error, urllib.request, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

try:  # Optional: Chrome TLS impersonation for Cloudflare checks.
    from curl_cffi import requests as _curl_requests
except Exception:  # pragma: no cover - depends on environment
    _curl_requests = None

PORT = int(os.environ.get("CLAUDEWEB_PORT", "8769"))
MODELS = ["claude-sonnet-4", "claude-opus-4", "claude-3-7-sonnet",
          "claude-3-5-sonnet", "claude-3-5-haiku"]
DEFAULT_MODEL = MODELS[0]
BASE = "https://claude.ai"
UA = ("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 "
      "(KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
CLOUDFLARE_HINT = ("claude.ai blocked the request (Cloudflare check or expired "
                   "session). Install the optional impersonation transport "
                   "with `pip install curl_cffi`, re-sync claude.ai cookies "
                   "via the extension, and/or set a proxy (CLAUDEWEB_PROXY).")

class ApiError(Exception):
    def __init__(self, status, message, code="claude_web_error"):
        self.status, self.message, self.code = status, message, code

def load_config():
    p = Path(os.environ.get("CLAUDEWEB_CONFIG",
                            Path(__file__).with_name("config.json")))
    cfg = {}
    if p.is_file():
        try: cfg = json.loads(p.read_text())
        except Exception: cfg = {}
    proxy = (os.environ.get("CLAUDEWEB_PROXY") or cfg.get("proxy", "")
             or os.environ.get("HTTPS_PROXY")
             or os.environ.get("https_proxy", ""))
    return {
        "cookie": os.environ.get("CLAUDEWEB_COOKIE", cfg.get("cookie", "")),
        "timezone": os.environ.get("CLAUDEWEB_TIMEZONE",
                                   cfg.get("timezone", "Asia/Kolkata")),
        "proxy": proxy,
        "org_id": os.environ.get("CLAUDEWEB_ORG_ID", cfg.get("org_id", "")),
    }

def extract_delta(obj):
    """Text delta from one completion SSE event ('' when not text)."""
    if not isinstance(obj, dict):
        return ""
    if obj.get("type") == "completion" and isinstance(obj.get("completion"), str):
        return obj["completion"]
    delta = obj.get("delta")
    if isinstance(delta, dict) and isinstance(delta.get("text"), str):
        return delta["text"]
    if isinstance(obj.get("text"), str) and obj.get("type") in ("text", "delta"):
        return obj["text"]
    return ""

def pick_org_id(data):
    """First organization uuid/id from a GET /api/organizations payload."""
    orgs = data if isinstance(data, list) else (data or {}).get("organizations") or []
    for org in orgs:
        if isinstance(org, dict) and (org.get("uuid") or org.get("id")):
            return str(org.get("uuid") or org.get("id"))
    return ""

def prompt_from_messages(messages):
    parts = []
    for m in messages or []:
        if not isinstance(m, dict): continue
        c = m.get("content", "")
        if isinstance(c, list):
            c = "".join(x.get("text", "") for x in c
                        if isinstance(x, dict)
                        and x.get("type") in ("text", "input_text"))
        if c: parts.append((m.get("role", "user"), str(c)))
    if len(parts) == 1: return parts[0][1]
    return "\n".join(f"[{r}] {t}" for r, t in parts)

def tool_instruction(tools):
    if not tools: return ""
    names = []
    for t in tools:
        f = t.get("function") or t
        if f.get("name"):
            names.append(f"{f['name']}: {str(f.get('description',''))[:200]} "
                         f"schema={json.dumps(f.get('parameters') or f.get('input_schema') or {})[:400]}")
    return ("\n\nYou may call tools. To call, reply with ONLY JSON: "
            '{"tool_calls":[{"name":"<name>","arguments":{...}}]}\nTools:\n'
            + "\n".join(names))

def parse_tool_calls(text):
    m = re.search(r"\{.*\}", text or "", re.S)
    if not m: return None
    try: obj = json.loads(m.group(0))
    except Exception: return None
    calls = obj.get("tool_calls")
    if not isinstance(calls, list) or not calls: return None
    out = []
    for c in calls:
        if isinstance(c, dict) and c.get("name"):
            args = c.get("arguments") or {}
            out.append({"id": "call_" + uuid.uuid4().hex[:12], "type": "function",
                        "function": {"name": c["name"],
                                     "arguments": args if isinstance(args, str)
                                     else json.dumps(args)}})
    return out or None

class _Response:
    """Uniform read/iterate wrapper over curl_cffi and urllib responses."""
    def __init__(self, raw, is_curl):
        self.raw, self.is_curl = raw, is_curl
    def __enter__(self): return self
    def __exit__(self, *a): self.close()
    def close(self):
        try: self.raw.close()
        except Exception: pass
    def read_all(self):
        if self.is_curl:
            return self.raw.content or b""
        return self.raw.read() or b""
    def iter_lines(self):
        if self.is_curl:
            for line in self.raw.iter_lines():
                yield line.decode("utf-8", "ignore") if isinstance(line, bytes) else str(line)
        else:
            for raw in self.raw:
                yield raw.decode("utf-8", "ignore")

class Client:
    def __init__(self):
        self.cfg = load_config()
        self._org_id = self.cfg["org_id"]
    def _headers(self, extra=None):
        h = {"User-Agent": UA, "Cookie": self.cfg["cookie"],
             "Content-Type": "application/json", "Accept": "application/json",
             "Accept-Language": "en-US,en;q=0.9",
             "Origin": BASE, "Referer": BASE + "/"}
        h.update(extra or {})
        return h
    def _http_error(self, code):
        if code in (401, 403):
            raise ApiError(code, f"claude.ai returned HTTP {code}. {CLOUDFLARE_HINT}",
                           "claude_session_blocked")
        raise ApiError(502 if code >= 500 else code,
                       f"claude.ai returned HTTP {code}. Session may be "
                       "expired; re-sync cookies via the extension.")
    def _req(self, method, path, body=None, headers=None, stream=False):
        url = BASE + path
        h = self._headers(headers)
        if _curl_requests is not None:
            try:
                raw = _curl_requests.request(
                    method, url, headers=h,
                    data=json.dumps(body) if body is not None else None,
                    impersonate="chrome", timeout=180, stream=stream,
                    proxies=({"http": self.cfg["proxy"],
                              "https": self.cfg["proxy"]}
                             if self.cfg["proxy"] else None))
            except Exception as e:
                raise ApiError(502, f"Could not reach claude.ai: {e}")
            if raw.status_code >= 400:
                code = raw.status_code
                try: raw.close()
                except Exception: pass
                self._http_error(code)
            return _Response(raw, True)
        req = urllib.request.Request(
            url, method=method,
            data=json.dumps(body).encode() if body is not None else None,
            headers=h)
        opener = urllib.request.build_opener(
            urllib.request.ProxyHandler(
                {"http": self.cfg["proxy"], "https": self.cfg["proxy"]}
                if self.cfg["proxy"] else {}))
        try:
            return _Response(opener.open(req, timeout=180), False)
        except urllib.error.HTTPError as e:
            self._http_error(e.code)
        except Exception as e:
            raise ApiError(502, f"Could not reach claude.ai: {e}. "
                                f"{CLOUDFLARE_HINT}")
    def org_id(self):
        if not self.cfg["cookie"]:
            raise ApiError(401, "Claude cookie is not configured. Sync "
                                "claude.ai cookies with the Urmate extension, "
                                "then retry.", "cookie_not_configured")
        if self._org_id: return self._org_id
        with self._req("GET", "/api/organizations") as r:
            data = json.loads(r.read_all() or b"[]")
        self._org_id = pick_org_id(data)
        if not self._org_id:
            raise ApiError(401, "No claude.ai organization found for this "
                                "session. Sign in at claude.ai and re-sync "
                                "cookies.", "no_organization")
        return self._org_id
    def chat(self, model, prompt, on_delta=None):
        org = self.org_id()
        chat_uuid = str(uuid.uuid4())
        with self._req("POST", f"/api/organizations/{org}/chat_conversations",
                       {"name": "", "uuid": chat_uuid}) as r:
            created = json.loads(r.read_all() or b"{}")
        chat_id = str(created.get("uuid") or created.get("id") or chat_uuid)
        body = {"prompt": prompt, "timezone": self.cfg["timezone"],
                "model": model or DEFAULT_MODEL, "attachments": [],
                "files": []}
        text = ""
        try:
            with self._req("POST",
                           f"/api/organizations/{org}/chat_conversations/"
                           f"{chat_id}/completion",
                           body, {"Accept": "text/event-stream"},
                           stream=True) as r:
                for raw in r.iter_lines():
                    line = raw.strip()
                    if not line.startswith("data:"): continue
                    data = line[5:].strip()
                    if not data or data == "[DONE]": continue
                    try: obj = json.loads(data)
                    except Exception: continue
                    if isinstance(obj, dict) and obj.get("error"):
                        err = obj["error"]
                        msg = err.get("message") if isinstance(err, dict) else str(err)
                        raise ApiError(502, f"claude.ai completion error: {msg}")
                    delta = extract_delta(obj)
                    if delta:
                        text += delta
                        if on_delta: on_delta(delta)
        finally:
            try:  # Best effort: keep the account history clean.
                with self._req("DELETE",
                               f"/api/organizations/{org}/chat_conversations/"
                               f"{chat_id}") as r:
                    r.read_all()
            except Exception:
                pass
        return text

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def send_json(self, status, obj):
        b = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers(); self.wfile.write(b)
    def error_json(self, e):
        self.send_json(e.status, {"error": {"message": e.message,
                                            "type": "api_error",
                                            "code": e.code}})
    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return json.loads(self.rfile.read(n) or b"{}") if n else {}
    def do_GET(self):
        if self.path in ("/health", "/healthz"):
            cfg = load_config()
            return self.send_json(200, {
                "ok": True, "feature": "claudeweb",
                "cookie_configured": bool(cfg["cookie"]),
                "proxy_configured": bool(cfg["proxy"]),
                "curl_cffi_available": _curl_requests is not None,
                "models": MODELS})
        if self.path.rstrip("/") in ("/v1/models", "/models"):
            return self.send_json(200, {"object": "list", "data": [
                {"id": m, "object": "model", "owned_by": "claudeweb"}
                for m in MODELS]})
        return self.error_json(ApiError(404, "Not found."))
    def do_POST(self):
        try:
            body = self.body(); client = Client()
            model = body.get("model") or DEFAULT_MODEL
            if self.path.rstrip("/") in ("/v1/chat/completions", "/chat/completions"):
                prompt = (prompt_from_messages(body.get("messages"))
                          + tool_instruction(body.get("tools")))
                if body.get("stream"):
                    return self.stream_chat(client, model, prompt)
                text = client.chat(model, prompt)
                calls = parse_tool_calls(text) if body.get("tools") else None
                msg = {"role": "assistant", "content": None if calls else text}
                if calls: msg["tool_calls"] = calls
                return self.send_json(200, {
                    "id": "chatcmpl-" + uuid.uuid4().hex[:12],
                    "object": "chat.completion", "created": int(time.time()),
                    "model": model,
                    "choices": [{"index": 0, "message": msg,
                                 "finish_reason": "tool_calls" if calls else "stop"}],
                    "usage": {"prompt_tokens": 0, "completion_tokens": 0,
                              "total_tokens": 0}})
            if self.path.rstrip("/") == "/v1/responses":
                inp = body.get("input")
                prompt = inp if isinstance(inp, str) else prompt_from_messages(
                    inp if isinstance(inp, list) else [])
                if body.get("instructions"):
                    prompt = body["instructions"] + "\n" + prompt
                text = client.chat(model, prompt + tool_instruction(body.get("tools")))
                calls = parse_tool_calls(text) if body.get("tools") else None
                output = ([{"type": "function_call", "call_id": c["id"],
                            "name": c["function"]["name"],
                            "arguments": c["function"]["arguments"]}
                           for c in calls] if calls else
                          [{"type": "message", "role": "assistant",
                            "content": [{"type": "output_text", "text": text}]}])
                return self.send_json(200, {
                    "id": "resp_" + uuid.uuid4().hex[:12], "object": "response",
                    "model": model, "output": output,
                    "output_text": "" if calls else text, "status": "completed"})
            if self.path.rstrip("/") == "/v1/messages":
                prompt = prompt_from_messages(body.get("messages"))
                if body.get("system"):
                    system = body["system"]
                    if isinstance(system, list):
                        system = "".join(x.get("text", "") for x in system
                                         if isinstance(x, dict))
                    prompt = str(system) + "\n" + prompt
                text = client.chat(model, prompt + tool_instruction(body.get("tools")))
                calls = parse_tool_calls(text) if body.get("tools") else None
                content = ([{"type": "tool_use", "id": c["id"],
                             "name": c["function"]["name"],
                             "input": json.loads(c["function"]["arguments"] or "{}")}
                            for c in calls] if calls else
                           [{"type": "text", "text": text}])
                return self.send_json(200, {
                    "id": "msg_" + uuid.uuid4().hex[:12], "type": "message",
                    "role": "assistant", "model": model, "content": content,
                    "stop_reason": "tool_use" if calls else "end_turn",
                    "usage": {"input_tokens": 0, "output_tokens": 0}})
            return self.error_json(ApiError(404, "Not found."))
        except ApiError as e: return self.error_json(e)
        except Exception as e: return self.error_json(ApiError(500, str(e)))
    def stream_chat(self, client, model, prompt):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()
        cid = "chatcmpl-" + uuid.uuid4().hex[:12]
        def emit(delta, finish=None):
            chunk = {"id": cid, "object": "chat.completion.chunk",
                     "created": int(time.time()), "model": model,
                     "choices": [{"index": 0, "delta": delta,
                                  "finish_reason": finish}]}
            self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode())
            self.wfile.flush()
        try:
            emit({"role": "assistant"})
            client.chat(model, prompt, on_delta=lambda d: emit({"content": d}))
            emit({}, "stop")
        except ApiError as e:
            emit({"content": f"[Error: {e.message}]"}, "stop")
        self.wfile.write(b"data: [DONE]\n\n"); self.wfile.flush()

if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=PORT)
    ap.add_argument("--host", default="127.0.0.1")
    a = ap.parse_args()
    print(f"Claude Web sidecar on http://{a.host}:{a.port}", flush=True)
    ThreadingHTTPServer((a.host, a.port), Handler).serve_forever()
