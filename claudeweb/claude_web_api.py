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

# Current claude.ai picker. ``id`` is the gateway-facing model id;
# ``upstream_id`` is the model string sent to claude.ai (hyphenated
# version, best-effort — the web picker does not publish API ids, and
# plan gating is enforced upstream). ``plan_badge`` is display metadata
# for pickers, not an entitlement check.
EFFORT_LEVELS = ["low", "medium", "high", "extra", "max"]
MODEL_CATALOG = [
    {"id": "claude-sonnet-5.6", "display_name": "Sonnet 5.6",
     "family": "sonnet", "version": "5.6", "plan_badge": "Pro",
     "default": True, "aliases": ["claude-sonnet-4", "claude-3-7-sonnet",
     "claude-3.7-sonnet", "claude-3-5-sonnet", "claude-3.5-sonnet",
     "claude-sonnet-5-6"]},
    {"id": "claude-haiku-5.5", "display_name": "Haiku 5.5",
     "family": "haiku", "version": "5.5", "plan_badge": "Free",
     "aliases": ["claude-3-5-haiku", "claude-3.5-haiku",
     "claude-haiku-5-5"]},
    {"id": "claude-fable-5.2", "display_name": "Fable 5.2",
     "family": "fable", "version": "5.2", "plan_badge": "Max",
     "aliases": ["claude-fable-5-2"]},
    {"id": "claude-fable-5.1", "display_name": "Fable 5.1",
     "family": "fable", "version": "5.1", "plan_badge": "Max",
     "aliases": ["claude-fable-5-1"]},
    {"id": "claude-fable-5", "display_name": "Fable 5",
     "family": "fable", "version": "5", "plan_badge": "Max",
     "aliases": []},
    {"id": "claude-opus-5.6", "display_name": "Opus 5.6",
     "family": "opus", "version": "5.6", "plan_badge": "Max",
     "aliases": ["claude-opus-4", "claude-opus-5-6"]},
    {"id": "claude-opus-5.5", "display_name": "Opus 5.5",
     "family": "opus", "version": "5.5", "plan_badge": "Max",
     "aliases": ["claude-opus-5-5"]},
    {"id": "claude-opus-5", "display_name": "Opus 5",
     "family": "opus", "version": "5", "plan_badge": "Max",
     "aliases": []},
    {"id": "claude-opus-4.8", "display_name": "Opus 4.8",
     "family": "opus", "version": "4.8", "plan_badge": "Max",
     "aliases": ["claude-opus-4-8"]},
    {"id": "claude-opus-4.7", "display_name": "Opus 4.7",
     "family": "opus", "version": "4.7", "plan_badge": "Max",
     "aliases": ["claude-opus-4-7"]},
    {"id": "claude-opus-4.6", "display_name": "Opus 4.6",
     "family": "opus", "version": "4.6", "plan_badge": "Pro",
     "aliases": ["claude-opus-4-6"]},
    {"id": "claude-opus-3", "display_name": "Opus 3",
     "family": "opus", "version": "3", "plan_badge": "Pro",
     "aliases": ["claude-3-opus"]},
]
for _spec in MODEL_CATALOG:
    _spec.setdefault("default", False)
    _spec["upstream_id"] = _spec["id"].replace(".", "-")
    _spec["effort_levels"] = list(EFFORT_LEVELS)
MODELS = [spec["id"] for spec in MODEL_CATALOG]
DEFAULT_MODEL = MODELS[0]  # claude-sonnet-5.6
MODEL_ALIASES = {alias: spec["id"] for spec in MODEL_CATALOG
                 for alias in spec["aliases"]}
_SPECS = {spec["id"]: spec for spec in MODEL_CATALOG}

def normalize_effort(value):
    """Canonical effort level name, or '' when unset/unknown."""
    text = str(value or "").strip().lower()
    if text in EFFORT_LEVELS:
        return text
    return {"minimal": "low", "none": "low", "xhigh": "extra",
            "extra-high": "extra", "maximum": "max"}.get(text, "")

def extract_effort(payload):
    """Effort from reasoning_effort / reasoning.effort / effort /
    output_config.effort / thinking budget, in that order."""
    if not isinstance(payload, dict):
        return ""
    for key in ("reasoning_effort", "effort"):
        effort = normalize_effort(payload.get(key))
        if effort:
            return effort
    for key in ("reasoning", "output_config"):
        nested = payload.get(key)
        if isinstance(nested, dict):
            effort = normalize_effort(nested.get("effort"))
            if effort:
                return effort
    thinking = payload.get("thinking")
    if isinstance(thinking, dict):
        if thinking.get("type") == "disabled":
            return "low"
        budget = thinking.get("budget_tokens")
        if isinstance(budget, (int, float)):
            return ("low" if budget <= 2048 else "medium" if budget <= 8192
                    else "high" if budget <= 32768 else "extra")
    return ""

def resolve_model(model_id=None, effort=""):
    """Resolve a model id/legacy alias plus optional effort.

    Accepts an ``@effort=low|medium|high|extra|max`` suffix (``@think=``
    too). Returns ``{id, upstream_id, effort, spec}``; unknown ids pass
    through unchanged (as before) so newer upstream models still work.
    """
    raw = str(model_id or "").strip() or DEFAULT_MODEL
    suffix_effort = ""
    match = re.match(r"^(.+?)@(?:effort|think)=([a-z-]+)$", raw, re.I)
    if match:
        raw, suffix_effort = match.group(1), normalize_effort(match.group(2))
    canonical = raw if raw in _SPECS else MODEL_ALIASES.get(raw, raw)
    spec = _SPECS.get(canonical)
    return {"id": canonical,
            "upstream_id": spec["upstream_id"] if spec else canonical,
            "effort": suffix_effort or normalize_effort(effort),
            "spec": spec}

def model_metadata(spec):
    return {"id": spec["id"], "object": "model", "owned_by": "claudeweb",
            "display_name": spec["display_name"], "family": spec["family"],
            "version": spec["version"], "plan_badge": spec["plan_badge"],
            "default": spec["default"],
            "effort_levels": spec["effort_levels"],
            "aliases": list(spec["aliases"])}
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
    def chat(self, model, prompt, on_delta=None, effort=""):
        resolved = resolve_model(model, effort)
        org = self.org_id()
        chat_uuid = str(uuid.uuid4())
        with self._req("POST", f"/api/organizations/{org}/chat_conversations",
                       {"name": "", "uuid": chat_uuid}) as r:
            created = json.loads(r.read_all() or b"{}")
        chat_id = str(created.get("uuid") or created.get("id") or chat_uuid)
        body = {"prompt": prompt, "timezone": self.cfg["timezone"],
                "model": resolved["upstream_id"], "attachments": [],
                "files": []}
        if resolved["effort"]:
            # Best-effort: only sent when explicitly requested, so the
            # default request shape is unchanged.
            body["effort"] = resolved["effort"]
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
                "default_model": DEFAULT_MODEL,
                "models": MODELS})
        if self.path.rstrip("/") in ("/v1/models", "/models"):
            return self.send_json(200, {"object": "list", "data": [
                model_metadata(spec) for spec in MODEL_CATALOG]})
        return self.error_json(ApiError(404, "Not found."))
    def do_POST(self):
        try:
            body = self.body(); client = Client()
            resolved = resolve_model(body.get("model"),
                                     extract_effort(body))
            model, effort = resolved["id"], resolved["effort"]
            if self.path.rstrip("/") in ("/v1/chat/completions", "/chat/completions"):
                prompt = (prompt_from_messages(body.get("messages"))
                          + tool_instruction(body.get("tools")))
                if body.get("stream"):
                    return self.stream_chat(client, model, prompt, effort)
                text = client.chat(model, prompt, effort=effort)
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
                text = client.chat(model, prompt + tool_instruction(body.get("tools")), effort=effort)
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
                text = client.chat(model, prompt + tool_instruction(body.get("tools")), effort=effort)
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
    def stream_chat(self, client, model, prompt, effort=""):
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
            client.chat(model, prompt, on_delta=lambda d: emit({"content": d}), effort=effort)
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
