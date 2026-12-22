#!/usr/bin/env python3
"""ChatGPT web sidecar for Urmate Local Gateway.

Clean-room, standard-library-only service exposing the user's own
chatgpt.com session through OpenAI Chat/Responses and Anthropic Messages
endpoints. Binds 127.0.0.1:8768 (CHATGPTWEB_PORT). Config from
CHATGPTWEB_CONFIG or config.json beside this script: {"cookie": "...",
"device_id": "...", "language": "en-US"}. Secrets are never logged.
Protocol: GET /api/auth/session (access token) -> POST
/backend-api/sentinel/chat-requirements (proof-of-work) -> POST
/backend-api/conversation (SSE).
Owner: Gaurav Kumar Yadav — urmate.tech, MIT.
"""
from __future__ import annotations
import argparse, base64, hashlib, json, os, random, re, time, urllib.error, urllib.request, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

PORT = int(os.environ.get("CHATGPTWEB_PORT", "8768"))

# Current picker (verified from the chatgpt.com model menu, Dec 2026):
# Latest (default) plus GPT-6.2 Astra/Sol, GPT-6.1 Terra, GPT-6 Luna,
# and older GPT-6 Sol, GPT-6.1 Sol, GPT-6 Astra, GPT-5.6 Sol/Terra/Luna.
# Effort levels include Extra High. Every previously published id keeps
# working as an alias; plan gating is enforced upstream.
EFFORT_LEVELS = ["low", "medium", "high", "extra-high"]
MODEL_CATALOG = [
    {"id": "latest", "display_name": "Latest", "plan_badge": "Default",
     "default": True, "aliases": ["auto", "chatgpt-auto", "default"]},
    {"id": "gpt-6.2-astra", "display_name": "GPT-6.2 Astra",
     "plan_badge": "Plus", "thinking": True,
     "aliases": ["gpt-5.2-thinking", "o4-mini", "gpt-6-2-astra"]},
    {"id": "gpt-6.2-sol", "display_name": "GPT-6.2 Sol",
     "plan_badge": "Plus", "aliases": ["gpt-5.2", "gpt-4o", "gpt-6-2-sol"]},
    {"id": "gpt-6.1-terra", "display_name": "GPT-6.1 Terra",
     "plan_badge": "Plus", "aliases": ["gpt-5.1", "gpt-4.1", "gpt-6-1-terra"]},
    {"id": "gpt-6-luna", "display_name": "GPT-6 Luna",
     "plan_badge": "Free",
     "aliases": ["gpt-5.2-mini", "gpt-4o-mini", "gpt-6-0-luna"]},
    {"id": "gpt-6-sol", "display_name": "GPT-6 Sol",
     "plan_badge": "Older", "aliases": ["gpt-5", "gpt-6-0-sol"]},
    {"id": "gpt-6.1-sol", "display_name": "GPT-6.1 Sol",
     "plan_badge": "Older", "aliases": ["gpt-6-1-sol"]},
    {"id": "gpt-6-astra", "display_name": "GPT-6 Astra",
     "plan_badge": "Older", "thinking": True, "aliases": ["gpt-6-0-astra"]},
    {"id": "gpt-5.6-sol", "display_name": "GPT-5.6 Sol",
     "plan_badge": "Older", "aliases": ["gpt-5-6-sol"]},
    {"id": "gpt-5.6-terra", "display_name": "GPT-5.6 Terra",
     "plan_badge": "Older", "aliases": ["gpt-5-6-terra"]},
    {"id": "gpt-5.6-luna", "display_name": "GPT-5.6 Luna",
     "plan_badge": "Older", "aliases": ["gpt-5-mini", "gpt-5-6-luna"]},
]
for _spec in MODEL_CATALOG:
    _spec.setdefault("default", False)
    _spec.setdefault("thinking", False)
    _spec["verified"] = True
    _spec["effort_levels"] = list(EFFORT_LEVELS)
MODELS = [spec["id"] for spec in MODEL_CATALOG]
DEFAULT_MODEL = MODELS[0]  # latest
MODEL_ALIASES = {alias: spec["id"] for spec in MODEL_CATALOG
                 for alias in spec["aliases"]}
_SPECS = {spec["id"]: spec for spec in MODEL_CATALOG}

def normalize_effort(value):
    """Canonical reasoning-effort level, or '' when unset/unknown."""
    text = str(value or "").strip().lower()
    if text in EFFORT_LEVELS:
        return text
    return {"minimal": "low", "none": "low", "extra": "extra-high",
            "extra_high": "extra-high", "extrahigh": "extra-high",
            "max": "extra-high", "xhigh": "extra-high"}.get(text, "")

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
            return "low" if budget <= 2048 else "medium" if budget <= 8192 else "extra-high"
    return ""

def resolve_model(model_id=None, effort=""):
    """Resolve a model id/legacy alias plus optional effort.

    Accepts an ``@effort=low|medium|high|extra-high`` suffix (``@think=`` too).
    Returns ``{id, upstream_id, effort, spec}``; unknown ids pass
    through unchanged (as before) so newer upstream models still work.
    """
    raw = str(model_id or "").strip() or DEFAULT_MODEL
    suffix_effort = ""
    match = re.match(r"^(.+?)@(?:effort|think)=([a-z-]+)$", raw, re.I)
    if match:
        raw, suffix_effort = match.group(1), normalize_effort(match.group(2))
    canonical = raw if raw in _SPECS else MODEL_ALIASES.get(raw, raw)
    spec = _SPECS.get(canonical)
    return {"id": canonical, "upstream_id": canonical,
            "effort": suffix_effort or normalize_effort(effort),
            "spec": spec}

def model_metadata(spec):
    return {"id": spec["id"], "object": "model", "owned_by": "chatgptweb",
            "display_name": spec["display_name"],
            "plan_badge": spec["plan_badge"], "default": spec["default"],
            "thinking": spec["thinking"], "verified": spec["verified"],
            "effort_levels": spec["effort_levels"],
            "aliases": list(spec["aliases"])}
UA = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"

class ApiError(Exception):
    def __init__(self, status, message, code="chatgpt_web_error"):
        self.status, self.message, self.code = status, message, code

def load_config():
    p = Path(os.environ.get("CHATGPTWEB_CONFIG", Path(__file__).with_name("config.json")))
    cfg = {}
    if p.is_file():
        try: cfg = json.loads(p.read_text())
        except Exception: cfg = {}
    return {
        "cookie": os.environ.get("CHATGPTWEB_COOKIE", cfg.get("cookie", "")),
        "device_id": os.environ.get("CHATGPTWEB_DEVICE_ID", cfg.get("device_id", "")),
        "language": cfg.get("language", "en-US"),
    }

def proof_token(seed, difficulty):
    """Sentinel proof-of-work: sha3-512(seed+base64(config)) prefix <= difficulty."""
    config = [random.choice([3008, 4010, 6000]), time.strftime("%a %b %d %Y %H:%M:%S GMT%z"),
              4294705152, 0, UA, "https://chatgpt.com/", "en", "en-US", 4294705152,
              "plugins−[object PluginArray]", "_reactListeningcfilawjnerp", "alert"]
    for i in range(500000):
        config[3] = i
        base = base64.b64encode(json.dumps(config, separators=(",", ":")).encode()).decode()
        if hashlib.sha3_512((seed + base).encode()).hexdigest()[:len(difficulty)] <= difficulty:
            return "gAAAAAB" + base
    raise ApiError(502, "Could not solve ChatGPT proof-of-work challenge.")

class Client:
    def __init__(self):
        self.cfg = load_config(); self._token = ""; self._token_at = 0
    def _req(self, method, path, body=None, headers=None, stream=False):
        h = {"User-Agent": UA, "Cookie": self.cfg["cookie"], "Content-Type": "application/json",
             "Oai-Language": self.cfg["language"]}
        if self.cfg["device_id"]: h["Oai-Device-Id"] = self.cfg["device_id"]
        h.update(headers or {})
        req = urllib.request.Request("https://chatgpt.com" + path, method=method,
            data=json.dumps(body).encode() if body is not None else None, headers=h)
        try:
            return urllib.request.urlopen(req, timeout=180)
        except urllib.error.HTTPError as e:
            raise ApiError(502 if e.code >= 500 else e.code,
                           f"chatgpt.com returned HTTP {e.code}. Session may be expired; re-sync cookies via the extension.")
        except Exception as e:
            raise ApiError(502, f"Could not reach chatgpt.com: {e}")
    def token(self):
        if not self.cfg["cookie"]:
            raise ApiError(401, "ChatGPT cookie is not configured. Sync chatgpt.com cookies with the Urmate extension, then retry.", "cookie_not_configured")
        if self._token and time.time() - self._token_at < 600: return self._token
        with self._req("GET", "/api/auth/session") as r:
            data = json.loads(r.read() or b"{}")
        if not data.get("accessToken"):
            raise ApiError(401, "No ChatGPT access token in session. Sign in at chatgpt.com and re-sync cookies.", "no_access_token")
        self._token, self._token_at = data["accessToken"], time.time()
        return self._token
    def headers(self):
        return {"Authorization": "Bearer " + self.token()}
    def chat(self, model, prompt, on_delta=None, effort=""):
        resolved = resolve_model(model, effort)
        model = resolved["upstream_id"]
        h = self.headers()
        with self._req("POST", "/backend-api/sentinel/chat-requirements", {}, h) as r:
            reqs = json.loads(r.read() or b"{}")
        pow_ = reqs.get("proofofwork") or {}
        if pow_.get("required"):
            h["Openai-Sentinel-Proof-Token"] = proof_token(pow_["seed"], pow_["difficulty"])
        if reqs.get("token"):
            h["Openai-Sentinel-Chat-Requirements-Token"] = reqs["token"]
        body = {"action": "next", "model": model or DEFAULT_MODEL,
                "messages": [{"id": str(uuid.uuid4()), "author": {"role": "user"},
                              "content": {"content_type": "text", "parts": [prompt]},
                              "create_time": time.time()}],
                "conversation_mode": {"kind": "primary_assistant"},
                "parent_message_id": "client-created-root",
                "enable_message_followups": False, "supports_buffering": True,
                "supported_encodings": ["v1"],
                "suggestions": ["reason"] if (re.match(r"^o\d", model or "")
                    or (resolved["spec"] or {}).get("thinking")) else []}
        if resolved["effort"]:
            # Best-effort: only sent when explicitly requested.
            body["reasoning_effort"] = resolved["effort"]
        text = ""
        with self._req("POST", "/backend-api/conversation", body, {**h, "Accept": "text/event-stream"}) as r:
            for raw in r:
                line = raw.decode("utf-8", "ignore").strip()
                if not line.startswith("data:"): continue
                data = line[5:].strip()
                if not data or data == "[DONE]": continue
                try: obj = json.loads(data)
                except Exception: continue
                delta = extract_delta(obj, text)
                if delta:
                    text += delta
                    if on_delta: on_delta(delta)
        return text

def extract_delta(obj, current=""):
    """Delta text from a conversation SSE event (patch or full message)."""
    if isinstance(obj, dict):
        msg = obj.get("message") or {}
        content = msg.get("content") or {}
        if content.get("content_type") == "text" and (msg.get("author") or {}).get("role") == "assistant":
            parts = content.get("parts") or []
            full = parts[0] if parts and isinstance(parts[0], str) else ""
            return full[len(current):] if full.startswith(current) else ""
        v = obj.get("v")
        if isinstance(v, str): return v
        if obj.get("o") == "patch" and isinstance(v, list):
            return "".join(extract_delta(x, current) for x in v)
    return ""

def prompt_from_messages(messages):
    parts = []
    for m in messages or []:
        c = m.get("content", "")
        if isinstance(c, list):
            c = "".join(x.get("text", "") for x in c if isinstance(x, dict) and x.get("type") in ("text", "input_text"))
        if c: parts.append((m.get("role", "user"), str(c)))
    if len(parts) == 1: return parts[0][1]
    return "\n".join(f"[{r}] {t}" for r, t in parts)

def tool_instruction(tools):
    if not tools: return ""
    names = []
    for t in tools:
        f = t.get("function") or t
        if f.get("name"): names.append(f"{f['name']}: {str(f.get('description',''))[:200]} schema={json.dumps(f.get('parameters') or f.get('input_schema') or {})[:400]}")
    return ("\n\nYou may call tools. To call, reply with ONLY JSON: "
            '{"tool_calls":[{"name":"<name>","arguments":{...}}]}\nTools:\n' + "\n".join(names))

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
                        "function": {"name": c["name"], "arguments": args if isinstance(args, str) else json.dumps(args)}})
    return out or None

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def send_json(self, status, obj):
        b = json.dumps(obj).encode()
        self.send_response(status); self.send_header("Content-Type", "application/json")
        self.send_header("Access-Control-Allow-Origin", "*"); self.send_header("Content-Length", str(len(b)))
        self.end_headers(); self.wfile.write(b)
    def error_json(self, e):
        self.send_json(e.status, {"error": {"message": e.message, "type": "api_error", "code": e.code}})
    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return json.loads(self.rfile.read(n) or b"{}") if n else {}
    def do_GET(self):
        if self.path in ("/health", "/healthz"):
            cfg = load_config()
            return self.send_json(200, {"ok": True, "feature": "chatgptweb", "cookie_configured": bool(cfg["cookie"]), "default_model": DEFAULT_MODEL, "models": MODELS})
        if self.path.rstrip("/") in ("/v1/models", "/models"):
            return self.send_json(200, {"object": "list", "data": [model_metadata(spec) for spec in MODEL_CATALOG]})
        return self.error_json(ApiError(404, "Not found."))
    def do_POST(self):
        try:
            body = self.body(); client = Client()
            resolved = resolve_model(body.get("model"), extract_effort(body))
            model, effort = resolved["id"], resolved["effort"]
            if self.path.rstrip("/") in ("/v1/chat/completions", "/chat/completions"):
                prompt = prompt_from_messages(body.get("messages")) + tool_instruction(body.get("tools"))
                if body.get("stream"):
                    return self.stream_chat(client, model, prompt, effort)
                text = client.chat(model, prompt, effort=effort)
                calls = parse_tool_calls(text) if body.get("tools") else None
                msg = {"role": "assistant", "content": None if calls else text}
                if calls: msg["tool_calls"] = calls
                return self.send_json(200, {"id": "chatcmpl-" + uuid.uuid4().hex[:12], "object": "chat.completion",
                    "created": int(time.time()), "model": model,
                    "choices": [{"index": 0, "message": msg, "finish_reason": "tool_calls" if calls else "stop"}],
                    "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}})
            if self.path.rstrip("/") == "/v1/responses":
                inp = body.get("input")
                prompt = inp if isinstance(inp, str) else prompt_from_messages(inp if isinstance(inp, list) else [])
                if body.get("instructions"): prompt = body["instructions"] + "\n" + prompt
                text = client.chat(model, prompt + tool_instruction(body.get("tools")), effort=effort)
                calls = parse_tool_calls(text) if body.get("tools") else None
                output = ([{"type": "function_call", "call_id": c["id"], "name": c["function"]["name"],
                            "arguments": c["function"]["arguments"]} for c in calls] if calls else
                          [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]}])
                return self.send_json(200, {"id": "resp_" + uuid.uuid4().hex[:12], "object": "response",
                    "model": model, "output": output, "output_text": "" if calls else text, "status": "completed"})
            if self.path.rstrip("/") == "/v1/messages":
                prompt = prompt_from_messages(body.get("messages"))
                if body.get("system"): prompt = str(body["system"]) + "\n" + prompt
                text = client.chat(model, prompt + tool_instruction(body.get("tools")), effort=effort)
                calls = parse_tool_calls(text) if body.get("tools") else None
                content = ([{"type": "tool_use", "id": c["id"], "name": c["function"]["name"],
                             "input": json.loads(c["function"]["arguments"] or "{}")} for c in calls] if calls else
                           [{"type": "text", "text": text}])
                return self.send_json(200, {"id": "msg_" + uuid.uuid4().hex[:12], "type": "message", "role": "assistant",
                    "model": model, "content": content, "stop_reason": "tool_use" if calls else "end_turn",
                    "usage": {"input_tokens": 0, "output_tokens": 0}})
            return self.error_json(ApiError(404, "Not found."))
        except ApiError as e: return self.error_json(e)
        except Exception as e: return self.error_json(ApiError(500, str(e)))
    def stream_chat(self, client, model, prompt, effort=""):
        self.send_response(200); self.send_header("Content-Type", "text/event-stream")
        self.send_header("Access-Control-Allow-Origin", "*"); self.end_headers()
        cid = "chatcmpl-" + uuid.uuid4().hex[:12]
        def emit(delta, finish=None):
            chunk = {"id": cid, "object": "chat.completion.chunk", "created": int(time.time()), "model": model,
                     "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
            self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode()); self.wfile.flush()
        try:
            emit({"role": "assistant"})
            client.chat(model, prompt, on_delta=lambda d: emit({"content": d}), effort=effort)
            emit({}, "stop")
        except ApiError as e:
            emit({"content": f"[Error: {e.message}]"}, "stop")
        self.wfile.write(b"data: [DONE]\n\n"); self.wfile.flush()

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("--port", type=int, default=PORT)
    ap.add_argument("--host", default="127.0.0.1"); a = ap.parse_args()
    print(f"ChatGPT Web sidecar on http://{a.host}:{a.port}", flush=True)
    ThreadingHTTPServer((a.host, a.port), Handler).serve_forever()
