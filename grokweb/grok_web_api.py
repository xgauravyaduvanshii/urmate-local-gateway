#!/usr/bin/env python3
"""Grok Web sidecar for Urmate Local Gateway.

Clean-room service exposing the user's own grok.com session through
OpenAI Chat/Responses and Anthropic Messages endpoints. Pure Python
standard library: the WebSocket client below is hand-rolled (RFC 6455
framing over a TLS socket), so there is nothing to install.

Binds 127.0.0.1:8770 (GROKWEB_PORT). Config from GROKWEB_CONFIG or
config.json beside this script: {"cookie": "..."}. The cookie may
also come from GROKWEB_COOKIE. Only whitelisted cookie names are kept
(sso, sso-rw, x-userid, cf_clearance, __cf_bm, grok_device_id,
_cfuvid); anything else in a synced header is dropped before use.
Secrets are never logged or returned.

Protocol (cookie auth): connect to wss://grok.com/ws/mgw/?uid=<uid>,
then send session.create, conversation.item.create (the user turn)
and response.create, and read streamed events back: text arrives as
response.output_text.delta / chunk events, reasoning as reasoning
delta events, and response.completed (or a done/final chunk) ends
the turn. Each request uses a fresh connection/session, so no
conversation is added to the account history.

Models: grok-fast (default), grok-auto, grok-expert, grok-heavy.
grok-imagine is listed for discoverability but is a phase-2 stub:
image generation is not implemented yet and calls fail with a clear
501 instead of pretending to work.

Tool calling is prompt-emulated like the other web sidecars: the
upstream has no native tools, so the model is asked to reply with a
{"tool_calls":[...]} JSON object which is parsed back into real
client tool calls.

Owner: Gaurav Kumar Yadav — urmate.tech, MIT.
"""
from __future__ import annotations
import argparse, base64, hashlib, json, os, re, socket, ssl, struct
import threading, time, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import quote, urlparse

PORT = int(os.environ.get("GROKWEB_PORT", "8770"))
WS_URL = os.environ.get("GROKWEB_WS_URL", "wss://grok.com/ws/mgw/")
ORIGIN = "https://grok.com"
UA = ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
      "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
COOKIE_WHITELIST = ("sso", "sso-rw", "x-userid", "cf_clearance",
                    "__cf_bm", "grok_device_id", "_cfuvid")
DEFAULT_MODEL = "grok-fast"
MODEL_CATALOG = [
    {"id": "grok-fast", "label": "Grok Fast", "badge": "Default",
     "mode": "fast"},
    {"id": "grok-auto", "label": "Grok Auto", "badge": "Auto",
     "mode": "auto"},
    {"id": "grok-expert", "label": "Grok Expert", "badge": "Plan",
     "mode": "expert"},
    {"id": "grok-heavy", "label": "Grok Heavy", "badge": "Plan",
     "mode": "heavy"},
    {"id": "grok-imagine", "label": "Grok Imagine", "badge": "Phase 2",
     "mode": "imagine", "stub": True},
]
MODELS = [m["id"] for m in MODEL_CATALOG]
ALIASES = {"grok": "grok-fast", "fast": "grok-fast", "auto": "grok-auto",
           "expert": "grok-expert", "heavy": "grok-heavy",
           "imagine": "grok-imagine", "default": "grok-fast"}


class ApiError(Exception):
    def __init__(self, status, message, code="api_error"):
        super().__init__(message)
        self.status, self.message, self.code = status, message, code


# ---------------------------------------------------------------- config

def config_path():
    env = os.environ.get("GROKWEB_CONFIG", "").strip()
    return Path(env).expanduser() if env else Path(__file__).resolve().parent / "config.json"


def filter_cookie_header(header):
    """Keep only whitelisted cookie names, in whitelist order."""
    found = {}
    for part in str(header or "").split(";"):
        name, sep, value = part.strip().partition("=")
        if sep and name.strip() in COOKIE_WHITELIST and value.strip():
            found[name.strip()] = value.strip()
    return "; ".join(f"{n}={found[n]}" for n in COOKIE_WHITELIST if n in found)


def cookie_names(header):
    return [p.split("=", 1)[0].strip() for p in str(header or "").split(";")
            if "=" in p and p.split("=", 1)[0].strip()]


def load_config():
    cfg = {"cookie": "", "uid": ""}
    try:
        raw = json.loads(config_path().read_text())
        if isinstance(raw, dict):
            for key in cfg:
                if isinstance(raw.get(key), str):
                    cfg[key] = raw[key]
    except Exception:
        pass
    env_cookie = os.environ.get("GROKWEB_COOKIE", "").strip()
    if env_cookie:
        cfg["cookie"] = env_cookie
    cfg["cookie"] = filter_cookie_header(cfg["cookie"])
    return cfg


def save_config(cfg):
    """Write config.json privately (0600). Only whitelisted cookies."""
    path = config_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    data = {"cookie": filter_cookie_header(cfg.get("cookie", "")),
            "uid": str(cfg.get("uid", "") or "")}
    path.write_text(json.dumps(data))
    try:
        os.chmod(path, 0o600)
    except OSError:
        pass
    return data


def uid_for(cfg):
    if cfg.get("uid"):
        return cfg["uid"]
    for part in cfg.get("cookie", "").split(";"):
        name, sep, value = part.strip().partition("=")
        if sep and name.strip() == "x-userid" and value.strip():
            return value.strip()
    return uuid.uuid4().hex


# ---------------------------------------------------------------- models

def resolve_model(model):
    raw = str(model or "").strip() or DEFAULT_MODEL
    model_id = ALIASES.get(raw.lower(), raw)
    spec = next((m for m in MODEL_CATALOG if m["id"] == model_id), None)
    return {"id": model_id,
            "mode": spec["mode"] if spec else "auto",
            "stub": bool(spec and spec.get("stub"))}


def model_metadata(spec):
    return {"id": spec["id"], "object": "model", "owned_by": "grokweb",
            "label": spec["label"], "badge": spec["badge"],
            "plan_badge": spec["badge"],
            "default": spec["id"] == DEFAULT_MODEL,
            "stub": bool(spec.get("stub"))}


# ------------------------------------------------------- prompt / tools

def prompt_from_messages(messages):
    parts = []
    for m in messages or []:
        if not isinstance(m, dict):
            continue
        c = m.get("content", "")
        if isinstance(c, list):
            c = "".join(x.get("text", "") for x in c
                        if isinstance(x, dict)
                        and x.get("type") in ("text", "input_text", "output_text"))
        # Tool results / calls round-trip as readable text turns.
        if m.get("role") in ("tool", "function") and c:
            c = f"[tool result {m.get('tool_call_id') or m.get('name') or ''}] {c}"
        if m.get("tool_calls"):
            c = (str(c) + json.dumps({"tool_calls": [
                {"name": (t.get("function") or t).get("name"),
                 "arguments": (t.get("function") or t).get("arguments")}
                for t in m["tool_calls"] if isinstance(t, dict)]}))
        if c:
            parts.append((m.get("role", "user"), str(c)))
    if len(parts) == 1 and parts[0][0] == "user":
        return parts[0][1]
    return "\n".join(f"[{r}] {t}" for r, t in parts)


def tool_instruction(tools):
    if not tools:
        return ""
    names = []
    for t in tools:
        f = t.get("function") or t
        if f.get("name"):
            names.append(f"{f['name']}: {str(f.get('description', ''))[:200]} "
                         f"schema={json.dumps(f.get('parameters') or f.get('input_schema') or {})[:400]}")
    return ("\n\nYou may call tools. To call, reply with ONLY JSON: "
            '{"tool_calls":[{"name":"<name>","arguments":{...}}]}\nTools:\n'
            + "\n".join(names))


def parse_tool_calls(text, tools=None):
    m = re.search(r"\{.*\}", text or "", re.S)
    if not m:
        return None
    try:
        obj = json.loads(m.group(0))
    except Exception:
        return None
    calls = obj.get("tool_calls") if isinstance(obj, dict) else None
    if not isinstance(calls, list) or not calls:
        return None
    allowed = None
    if tools:
        allowed = {(t.get("function") or t).get("name") for t in tools}
    out = []
    for c in calls:
        if isinstance(c, dict) and c.get("name"):
            if allowed is not None and c["name"] not in allowed:
                return None
            args = c.get("arguments") or {}
            out.append({"id": "call_" + uuid.uuid4().hex[:12],
                        "type": "function",
                        "function": {"name": c["name"],
                                     "arguments": args if isinstance(args, str)
                                     else json.dumps(args)}})
    return out or None


# ------------------------------------------------- hand-rolled WS client

def encode_frame(payload, opcode=0x1, mask_key=None):
    """One client->server frame (always masked, per RFC 6455)."""
    data = payload.encode() if isinstance(payload, str) else bytes(payload)
    mask_key = mask_key or os.urandom(4)
    header = bytearray([0x80 | opcode])
    if len(data) < 126:
        header.append(0x80 | len(data))
    elif len(data) <= 0xFFFF:
        header.append(0x80 | 126)
        header += struct.pack("!H", len(data))
    else:
        header.append(0x80 | 127)
        header += struct.pack("!Q", len(data))
    masked = bytes(b ^ mask_key[i % 4] for i, b in enumerate(data))
    return bytes(header) + mask_key + masked


def decode_frame(buffer):
    """Parse one frame from buffer -> (fin, opcode, payload, rest) or
    None when more bytes are needed."""
    if len(buffer) < 2:
        return None
    b0, b1 = buffer[0], buffer[1]
    fin = bool(b0 & 0x80)
    opcode, masked, length = b0 & 0x0F, bool(b1 & 0x80), b1 & 0x7F
    pos = 2
    if length == 126:
        if len(buffer) < pos + 2:
            return None
        length = struct.unpack("!H", buffer[pos:pos + 2])[0]
        pos += 2
    elif length == 127:
        if len(buffer) < pos + 8:
            return None
        length = struct.unpack("!Q", buffer[pos:pos + 8])[0]
        pos += 8
    mask_key = b""
    if masked:
        if len(buffer) < pos + 4:
            return None
        mask_key = buffer[pos:pos + 4]
        pos += 4
    if len(buffer) < pos + length:
        return None
    payload = bytes(buffer[pos:pos + length])
    if masked:
        payload = bytes(b ^ mask_key[i % 4] for i, b in enumerate(payload))
    return fin, opcode, payload, bytes(buffer[pos + length:])


def handshake_request(url, cookie):
    parsed = urlparse(url)
    path = parsed.path or "/"
    if parsed.query:
        path += "?" + parsed.query
    key = base64.b64encode(os.urandom(16)).decode()
    lines = [
        f"GET {path} HTTP/1.1",
        f"Host: {parsed.hostname}",
        "Upgrade: websocket",
        "Connection: Upgrade",
        f"Sec-WebSocket-Key: {key}",
        "Sec-WebSocket-Version: 13",
        f"Origin: {ORIGIN}",
        f"User-Agent: {UA}",
        "Accept-Language: en-US,en;q=0.9",
    ]
    if cookie:
        lines.append(f"Cookie: {cookie}")
    return ("\r\n".join(lines) + "\r\n\r\n").encode(), key


def accept_key(key):
    digest = hashlib.sha1(
        (key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()
    return base64.b64encode(digest).decode()


class WebSocket:
    """Minimal blocking WebSocket client (text frames, ping/pong,
    fragmentation). One instance per chat request."""

    def __init__(self, sock, leftover=b""):
        self.sock = sock
        self.buffer = leftover
        self._frag = bytearray()
        self._frag_opcode = None

    @classmethod
    def connect(cls, url, cookie, timeout=30):
        parsed = urlparse(url)
        host = parsed.hostname or "grok.com"
        secure = parsed.scheme in ("wss", "https")
        port = parsed.port or (443 if secure else 80)
        raw = socket.create_connection((host, port), timeout=timeout)
        try:
            sock = (ssl.create_default_context().wrap_socket(
                raw, server_hostname=host) if secure else raw)
            sock.settimeout(timeout)
            request, key = handshake_request(url, cookie)
            sock.sendall(request)
            data = b""
            while b"\r\n\r\n" not in data:
                chunk = sock.recv(4096)
                if not chunk:
                    raise ApiError(502, "grok.com closed the WebSocket "
                                        "handshake.")
                data += chunk
                if len(data) > 65536:
                    raise ApiError(502, "grok.com WebSocket handshake "
                                        "response was too large.")
            head, leftover = data.split(b"\r\n\r\n", 1)
            status = head.split(b"\r\n", 1)[0].decode("latin-1", "ignore")
            if " 101" not in status:
                code = 401 if " 401" in status or " 403" in status else 502
                raise ApiError(code, f"grok.com WebSocket handshake failed "
                                     f"({status.strip()}). Sync fresh "
                                     "grok.com cookies with the extension "
                                     "and try again.")
            if accept_key(key).encode() not in head:
                raise ApiError(502, "grok.com WebSocket handshake failed "
                                    "the accept-key check.")
            return cls(sock, leftover)
        except Exception:
            try:
                raw.close()
            except Exception:
                pass
            raise

    def send_json(self, obj):
        self.sock.sendall(encode_frame(json.dumps(obj)))

    def _recv_frame(self):
        while True:
            parsed = decode_frame(self.buffer)
            if parsed is not None:
                fin, opcode, payload, self.buffer = parsed
                return fin, opcode, payload
            chunk = self.sock.recv(65536)
            if not chunk:
                raise ApiError(502, "grok.com closed the WebSocket "
                                    "connection mid-response.")
            self.buffer += chunk

    def recv_json(self):
        """Next complete JSON message; pings are answered inline."""
        while True:
            fin, opcode, payload = self._recv_frame()
            if opcode == 0x9:      # ping -> pong
                self.sock.sendall(encode_frame(payload, opcode=0xA))
                continue
            if opcode == 0x8:      # close
                raise ApiError(502, "grok.com closed the WebSocket "
                                    "connection.")
            if opcode in (0x1, 0x2):
                self._frag = bytearray(payload)
                self._frag_opcode = opcode
            elif opcode == 0x0:    # continuation
                self._frag += payload
            else:
                continue
            if not fin:
                continue  # fragmented message: wait for continuations
            text = bytes(self._frag).decode("utf-8", "ignore")
            self._frag = bytearray()
            try:
                return json.loads(text)
            except Exception:
                if text.strip():
                    return {"type": "chunk", "content": text}
                continue

    def close(self):
        try:
            self.sock.sendall(encode_frame(b"", opcode=0x8))
        except Exception:
            pass
        try:
            self.sock.close()
        except Exception:
            pass


# ---------------------------------------------------------- event parsing

def _text_of(value):
    if isinstance(value, str):
        return value
    if isinstance(value, list):
        return "".join(_text_of(v) for v in value)
    if isinstance(value, dict):
        for key in ("text", "content", "token", "delta", "value"):
            if key in value:
                text = _text_of(value[key])
                if text:
                    return text
    return ""


def extract_event(obj):
    """One upstream event -> (text_delta, reasoning_delta, done, error).
    Tolerant of both realtime-style delta events and chunk events."""
    if not isinstance(obj, dict):
        return "", "", False, ""
    etype = str(obj.get("type") or "")
    if etype in ("error", "response.failed", "response.error") or obj.get("error"):
        err = obj.get("error")
        msg = err.get("message") if isinstance(err, dict) else str(err or "")
        return "", "", True, msg or "grok.com returned an error event."
    if "reasoning" in etype or "thinking" in etype:
        return "", _text_of(obj.get("delta") or obj.get("content")
                            or obj.get("text")), False, ""
    if etype in ("response.output_text.delta", "response.text.delta",
                 "response.delta", "chunk", "message.chunk",
                 "conversation.chunk", "token"):
        delta = obj.get("delta")
        if isinstance(delta, dict) and delta.get("reasoning"):
            return (_text_of(delta.get("content") or delta.get("text")),
                    _text_of(delta.get("reasoning")), False, "")
        return _text_of(delta if delta is not None else
                        obj.get("content") or obj.get("text")
                        or obj.get("token") or obj.get("chunk")), "", False, ""
    if etype in ("response.completed", "response.done", "done",
                 "response.output_text.done", "message.done", "final"):
        final = ""
        response = obj.get("response")
        if isinstance(response, dict):
            final = _text_of(response.get("output_text")
                             or response.get("output"))
        return final, "", True, ""
    if obj.get("done") is True or obj.get("is_final") is True:
        return _text_of(obj.get("content") or obj.get("text")), "", True, ""
    # Bare chunk shapes: {"chunk": "..."} / {"content": "..."}.
    if "chunk" in obj or (etype == "" and "content" in obj):
        return _text_of(obj.get("chunk") or obj.get("content")), "", False, ""
    return "", "", False, ""


# ----------------------------------------------------------------- client

class Client:
    def __init__(self):
        self.cfg = load_config()

    def _connect(self, timeout):
        uid = uid_for(self.cfg)
        sep = "&" if "?" in WS_URL else "?"
        url = f"{WS_URL}{sep}uid={quote(uid, safe='')}"
        return WebSocket.connect(url, self.cfg["cookie"], timeout=timeout)

    def chat(self, model, prompt, on_delta=None, on_reasoning=None):
        """Returns (text, reasoning). on_delta/on_reasoning stream."""
        resolved = resolve_model(model)
        if resolved["stub"]:
            raise ApiError(501, "grok-imagine is a phase-2 stub: image "
                                "generation is not implemented yet. Use "
                                "grok-fast, grok-auto, grok-expert or "
                                "grok-heavy for chat.",
                           code="phase2_stub")
        if not self.cfg["cookie"]:
            raise ApiError(401, "No grok.com cookie synced yet. Set a sync "
                                "password in the gateway, sign in at "
                                "grok.com, and sync with the Urmate "
                                "extension.",
                           code="cookie_not_configured")
        timeout = float(os.environ.get("GROKWEB_TIMEOUT", "180"))
        try:
            ws = self._connect(timeout=min(30.0, timeout))
        except ApiError:
            raise
        except Exception as e:
            raise ApiError(502, "Could not connect to grok.com "
                                f"({type(e).__name__}). Check the network "
                                "and sync fresh grok.com cookies with "
                                "the extension.")
        text, reasoning = "", ""
        try:
            ws.sock.settimeout(timeout)
            ws.send_json({"type": "session.create", "session": {
                "model": resolved["id"], "mode": resolved["mode"],
                "modalities": ["text"]}})
            ws.send_json({"type": "conversation.item.create", "item": {
                "type": "message", "role": "user",
                "content": [{"type": "input_text", "text": prompt}]}})
            ws.send_json({"type": "response.create", "response": {
                "model": resolved["id"], "mode": resolved["mode"],
                "modalities": ["text"]}})
            deadline = time.time() + timeout
            while time.time() < deadline:
                try:
                    event = ws.recv_json()
                except socket.timeout:
                    raise ApiError(504, "grok.com did not finish the "
                                        "response in time.")
                delta, rdelta, done, error = extract_event(event)
                if error:
                    raise ApiError(502, f"grok.com error: {error}")
                if rdelta:
                    reasoning += rdelta
                    if on_reasoning:
                        on_reasoning(rdelta)
                if delta:
                    # A done event may repeat the full text; only take
                    # it when nothing streamed.
                    if done and text and delta.startswith(text):
                        delta = delta[len(text):]
                    if delta:
                        text += delta
                        if on_delta:
                            on_delta(delta)
                if done:
                    break
            else:
                raise ApiError(504, "grok.com did not finish the response "
                                    "in time.")
        finally:
            ws.close()
        return text, reasoning


# ---------------------------------------------------------------- handler

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send_json(self, status, obj):
        body = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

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
                "ok": True, "feature": "grokweb",
                "cookie_configured": bool(cfg["cookie"]),
                "cookie_names": cookie_names(cfg["cookie"]),
                "default_model": DEFAULT_MODEL, "models": MODELS})
        if self.path.rstrip("/") in ("/v1/models", "/models"):
            return self.send_json(200, {"object": "list", "data": [
                model_metadata(spec) for spec in MODEL_CATALOG]})
        return self.error_json(ApiError(404, "Not found."))

    def do_POST(self):
        try:
            body = self.body()
            client = Client()
            model = resolve_model(body.get("model"))["id"]
            path = self.path.rstrip("/")
            if path in ("/v1/chat/completions", "/chat/completions"):
                prompt = (prompt_from_messages(body.get("messages"))
                          + tool_instruction(body.get("tools")))
                if body.get("stream"):
                    return self.stream_chat(client, model, prompt,
                                            body.get("tools"))
                text, reasoning = client.chat(model, prompt)
                calls = (parse_tool_calls(text, body.get("tools"))
                         if body.get("tools") else None)
                msg = {"role": "assistant",
                       "content": None if calls else text}
                if reasoning:
                    msg["reasoning_content"] = reasoning
                if calls:
                    msg["tool_calls"] = calls
                return self.send_json(200, {
                    "id": "chatcmpl-" + uuid.uuid4().hex[:12],
                    "object": "chat.completion", "created": int(time.time()),
                    "model": model,
                    "choices": [{"index": 0, "message": msg,
                                 "finish_reason": "tool_calls" if calls
                                 else "stop"}],
                    "usage": {"prompt_tokens": 0, "completion_tokens": 0,
                              "total_tokens": 0}})
            if path == "/v1/responses":
                inp = body.get("input")
                prompt = inp if isinstance(inp, str) else prompt_from_messages(
                    inp if isinstance(inp, list) else [])
                if body.get("instructions"):
                    prompt = str(body["instructions"]) + "\n" + prompt
                prompt += tool_instruction(body.get("tools"))
                if body.get("stream"):
                    return self.stream_responses(client, model, prompt,
                                                 body.get("tools"))
                text, reasoning = client.chat(model, prompt)
                calls = (parse_tool_calls(text, body.get("tools"))
                         if body.get("tools") else None)
                output = []
                if reasoning:
                    output.append({"type": "reasoning", "summary": [
                        {"type": "summary_text", "text": reasoning}]})
                output += ([{"type": "function_call", "call_id": c["id"],
                             "name": c["function"]["name"],
                             "arguments": c["function"]["arguments"]}
                            for c in calls] if calls else
                           [{"type": "message", "role": "assistant",
                             "content": [{"type": "output_text",
                                          "text": text}]}])
                return self.send_json(200, {
                    "id": "resp_" + uuid.uuid4().hex[:12],
                    "object": "response", "model": model, "output": output,
                    "output_text": "" if calls else text,
                    "status": "completed"})
            if path == "/v1/messages":
                prompt = prompt_from_messages(body.get("messages"))
                if body.get("system"):
                    system = body["system"]
                    if isinstance(system, list):
                        system = "".join(x.get("text", "") for x in system
                                         if isinstance(x, dict))
                    prompt = str(system) + "\n" + prompt
                prompt += tool_instruction(body.get("tools"))
                if body.get("stream"):
                    return self.stream_messages(client, model, prompt,
                                                body.get("tools"))
                text, reasoning = client.chat(model, prompt)
                calls = (parse_tool_calls(text, body.get("tools"))
                         if body.get("tools") else None)
                content = []
                if reasoning:
                    content.append({"type": "thinking",
                                    "thinking": reasoning, "signature": ""})
                content += ([{"type": "tool_use", "id": c["id"],
                              "name": c["function"]["name"],
                              "input": json.loads(
                                  c["function"]["arguments"] or "{}")}
                             for c in calls] if calls else
                            [{"type": "text", "text": text}])
                return self.send_json(200, {
                    "id": "msg_" + uuid.uuid4().hex[:12], "type": "message",
                    "role": "assistant", "model": model, "content": content,
                    "stop_reason": "tool_use" if calls else "end_turn",
                    "usage": {"input_tokens": 0, "output_tokens": 0}})
            return self.error_json(ApiError(404, "Not found."))
        except ApiError as e:
            return self.error_json(e)
        except Exception as e:  # never leak internals beyond the message
            return self.error_json(ApiError(500, str(e)))

    # -- streaming shapes ------------------------------------------------
    def _sse_head(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()

    def _emit(self, obj, event=None):
        if event:
            self.wfile.write(f"event: {event}\n".encode())
        self.wfile.write(f"data: {json.dumps(obj)}\n\n".encode())
        self.wfile.flush()

    def stream_chat(self, client, model, prompt, tools):
        self._sse_head()
        cid = "chatcmpl-" + uuid.uuid4().hex[:12]

        def emit(delta, finish=None):
            self._emit({"id": cid, "object": "chat.completion.chunk",
                        "created": int(time.time()), "model": model,
                        "choices": [{"index": 0, "delta": delta,
                                     "finish_reason": finish}]})
        try:
            emit({"role": "assistant"})
            if tools:
                # Buffer so an emulated tool-call reply becomes real
                # tool_calls deltas instead of raw JSON text.
                text, reasoning = client.chat(model, prompt)
                if reasoning:
                    emit({"reasoning_content": reasoning})
                calls = parse_tool_calls(text, tools)
                if calls:
                    emit({"tool_calls": [
                        {"index": i, "id": c["id"], "type": "function",
                         "function": c["function"]}
                        for i, c in enumerate(calls)]})
                    emit({}, "tool_calls")
                else:
                    emit({"content": text})
                    emit({}, "stop")
            else:
                client.chat(
                    model, prompt,
                    on_delta=lambda d: emit({"content": d}),
                    on_reasoning=lambda d: emit({"reasoning_content": d}))
                emit({}, "stop")
        except ApiError as e:
            emit({"content": f"[Error: {e.message}]"}, "stop")
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()

    def stream_responses(self, client, model, prompt, tools):
        self._sse_head()
        rid = "resp_" + uuid.uuid4().hex[:12]
        try:
            self._emit({"type": "response.created",
                        "response": {"id": rid, "object": "response",
                                     "model": model, "status": "in_progress",
                                     "output": []}}, "response.created")
            text, _ = client.chat(
                model, prompt,
                on_delta=lambda d: self._emit(
                    {"type": "response.output_text.delta", "delta": d},
                    "response.output_text.delta"),
                on_reasoning=lambda d: self._emit(
                    {"type": "response.reasoning_summary_text.delta",
                     "delta": d},
                    "response.reasoning_summary_text.delta"))
            calls = parse_tool_calls(text, tools) if tools else None
            output = ([{"type": "function_call", "call_id": c["id"],
                        "name": c["function"]["name"],
                        "arguments": c["function"]["arguments"]}
                       for c in calls] if calls else
                      [{"type": "message", "role": "assistant",
                        "content": [{"type": "output_text", "text": text}]}])
            self._emit({"type": "response.completed",
                        "response": {"id": rid, "object": "response",
                                     "model": model, "status": "completed",
                                     "output": output,
                                     "output_text": "" if calls else text}},
                       "response.completed")
        except ApiError as e:
            self._emit({"type": "error",
                        "error": {"message": e.message, "code": e.code}},
                       "error")

    def stream_messages(self, client, model, prompt, tools):
        self._sse_head()
        mid = "msg_" + uuid.uuid4().hex[:12]
        try:
            self._emit({"type": "message_start", "message": {
                "id": mid, "type": "message", "role": "assistant",
                "model": model, "content": [],
                "usage": {"input_tokens": 0, "output_tokens": 0}}},
                "message_start")
            self._emit({"type": "content_block_start", "index": 0,
                        "content_block": {"type": "text", "text": ""}},
                       "content_block_start")
            text, _ = client.chat(
                model, prompt,
                on_delta=lambda d: self._emit(
                    {"type": "content_block_delta", "index": 0,
                     "delta": {"type": "text_delta", "text": d}},
                    "content_block_delta"))
            calls = parse_tool_calls(text, tools) if tools else None
            self._emit({"type": "content_block_stop", "index": 0},
                       "content_block_stop")
            self._emit({"type": "message_delta",
                        "delta": {"stop_reason": "tool_use" if calls
                                  else "end_turn"},
                        "usage": {"output_tokens": 0}}, "message_delta")
            self._emit({"type": "message_stop"}, "message_stop")
        except ApiError as e:
            self._emit({"type": "error",
                        "error": {"type": "api_error",
                                  "message": e.message}}, "error")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=PORT)
    ap.add_argument("--host", default="127.0.0.1")
    a = ap.parse_args()
    server = ThreadingHTTPServer((a.host, a.port), Handler)
    print(f"Grok Web sidecar on http://{a.host}:{a.port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
