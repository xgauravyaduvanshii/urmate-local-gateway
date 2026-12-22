#!/usr/bin/env python3
"""Urmate MuseAI API (museai_api.py) - single-file OpenAI-compatible API for muse.ai.

Part of Urmate Local Gateway by Gaurav Kumar Yadav (urmate.tech), MIT.
The gateway runs this file as a managed sidecar (see museai/README.md);
it also runs standalone exactly as documented below.

No HTML, no UI. One Python file, stdlib + cryptography only.
Run:  pip install cryptography
      MUSE_COOKIE='...' python3 museai_api.py        # or config.json {"cookie":"..."}
      # config dir: $MUSEAI_CONFIG_DIR (gateway: ~/.urmate-gateway/museai/) or beside this file
      # optional: MUSEAI_API_KEY=secret  (Bearer auth), PORT=8766
Then use any OpenAI client:
      from openai import OpenAI
      c = OpenAI(base_url="http://127.0.0.1:8766/v1", api_key="x")
      c.chat.completions.create(model="museai-chat",
          messages=[{"role":"user","content":"Hello"}])
Endpoints: GET /health, GET /v1/models, POST /v1/messages
(Anthropic Messages API), POST /v1/responses (OpenAI Responses API),
POST /v1/chat/completions
(stream + OpenAI tool calling supported; generated images are embedded
as markdown data URIs in the reply), POST /v1/audio/speech,
POST /v1/images/generations, POST /v1/videos/generations +
GET /v1/videos/{id} (async job poll), GET /v1/media?url=... (proxy).
Chat completions run in a DEDICATED muse.ai thread (created once via
POST /api/chats/start, cached in .api_session.json beside this file),
never the main chat, unless the client passes session_id/thread_id.
Generated images/videos (and TTS audio) are saved to MUSEAI_MEDIA_DIR
or ./generated/ beside this file; replies include the absolute saved
path. Streaming replies emit periodic progress status (reasoning /
thinking channel) while media generation or tool turns are running.
Prompts longer than 2000 characters are sent as a prompt.txt file
attachment with a short instruction, so the visible message stays small.
Cookie is read from env/config.json at runtime, never printed or returned.
Binds 127.0.0.1 by default; do not expose publicly without API key.
"""
from __future__ import annotations
import argparse, base64, hashlib, hmac, json, os, re, socket, ssl, struct
import threading, time, urllib.error, urllib.parse, urllib.request, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse
try:
    from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
    from cryptography.hazmat.primitives.ciphers.aead import AESGCM
    from cryptography.hazmat.primitives import serialization
    HAVE_CRYPTO=True
except ImportError:
    HAVE_CRYPTO=False
BASE="https://muse.ai"
ROOT=Path(__file__).resolve().parent
# Runtime state (cookie config, session cache, generated media) lives in the
# config dir so a read-only install tree never holds secrets. The gateway
# sets MUSEAI_CONFIG_DIR to ~/.urmate-gateway/museai/; standalone runs keep
# the historical behaviour of using the folder beside this file.
CONFIG_DIR=Path(os.environ.get("MUSEAI_CONFIG_DIR") or os.environ.get("URMATE_MUSEAI_HOME") or ROOT).expanduser()
VERSION="urmate-museai-api-v7"
JOBS={}
VOICE_ALIASES={"alloy":"avocado_v2:MAI_01","aria":"avocado_v2:MAI_01","echo":"avocado_v2:MAI_03","helio":"avocado_v2:MAI_03","fable":"avocado_v2:bud","onyx":"avocado_v2:vdc_12430","nova":"avocado_v2:paloma","shimmer":"avocado_v2:MAI_01"}

def load_cookie():
    c=os.environ.get("MUSE_COOKIE","").strip()
    if c: return c
    f=CONFIG_DIR/"config.json"
    if f.exists():
        try: return str(json.loads(f.read_text(errors="replace")).get("cookie",""))
        except ValueError: return ""
    return ""


# ---- embedded Noise XX gateway client ----
PROTOCOL_NAME = b"Noise_XX_25519_AESGCM_SHA256"
MAX_CHUNK = 65489
SERVICE_DAEMON = 0


class ChatError(Exception):
    pass


# ---------------------------------------------------------------- protobuf
def _varint(n: int) -> bytes:
    if n < 0:
        n &= (1 << 64) - 1
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def pb_varint(field: int, value: int) -> bytes:
    return _varint(field << 3) + _varint(value)


def pb_bytes(field: int, data: bytes) -> bytes:
    return _varint((field << 3) | 2) + _varint(len(data)) + data


def pb_str(field: int, s: str) -> bytes:
    return pb_bytes(field, s.encode())


def pb_parse(data: bytes) -> dict:
    """Return {field: [(wire_type, value), ...]}; value int or bytes."""
    fields: dict[int, list] = {}
    pos = 0
    while pos < len(data):
        tag, pos = _read_varint(data, pos)
        field, wire = tag >> 3, tag & 7
        if field == 0:
            raise ChatError("protobuf: field 0")
        if wire == 0:
            value, pos = _read_varint(data, pos)
        elif wire == 2:
            length, pos = _read_varint(data, pos)
            value = data[pos:pos + length]
            if len(value) != length:
                raise ChatError("protobuf: truncated bytes")
            pos += length
        elif wire == 5:
            value, pos = data[pos:pos + 4], pos + 4
        elif wire == 1:
            value, pos = data[pos:pos + 8], pos + 8
        else:
            raise ChatError(f"protobuf: wire type {wire}")
        fields.setdefault(field, []).append((wire, value))
    return fields


def _read_varint(data: bytes, pos: int):
    result = shift = 0
    while True:
        if pos >= len(data):
            raise ChatError("protobuf: truncated varint")
        b = data[pos]
        pos += 1
        result |= (b & 0x7F) << shift
        if not b & 0x80:
            return result, pos
        shift += 7
        if shift > 70:
            raise ChatError("protobuf: varint too long")


def _first(fields: dict, num: int, default=None):
    items = fields.get(num)
    return items[0][1] if items else default


# ------------------------------------------------------------------- Noise
def _hkdf(chaining_key: bytes, ikm: bytes, outputs: int):
    temp = hmac.new(chaining_key, ikm, hashlib.sha256).digest()
    out, prev = [], b""
    for i in range(1, outputs + 1):
        prev = hmac.new(temp, prev + bytes([i]), hashlib.sha256).digest()
        out.append(prev)
    return out


class CipherState:
    def __init__(self):
        self.key = None
        self.nonce = 0

    def initialize_key(self, key: bytes):
        self.key = AESGCM(key)
        self.nonce = 0

    def _iv(self) -> bytes:
        # 4 zero bytes + 64-bit big-endian counter (chunk-verified)
        return b"\x00" * 4 + struct.pack(">Q", self.nonce)

    def encrypt_with_ad(self, ad: bytes, plaintext: bytes) -> bytes:
        if self.key is None:
            return plaintext
        ct = self.key.encrypt(self._iv(), plaintext, ad)
        self.nonce += 1
        return ct

    def decrypt_with_ad(self, ad: bytes, ciphertext: bytes) -> bytes:
        if self.key is None:
            return ciphertext
        pt = self.key.decrypt(self._iv(), ciphertext, ad)
        self.nonce += 1
        return pt


class SymmetricState:
    def __init__(self):
        name = PROTOCOL_NAME
        self.h = name + b"\x00" * (32 - len(name)) if len(name) <= 32 \
            else hashlib.sha256(name).digest()
        self.ck = self.h
        self.cipher = CipherState()
        self.mix_hash(b"")  # empty prologue

    def mix_hash(self, data: bytes):
        self.h = hashlib.sha256(self.h + data).digest()

    def mix_key(self, ikm: bytes):
        self.ck, temp_k = _hkdf(self.ck, ikm, 2)
        self.cipher = CipherState()
        self.cipher.initialize_key(temp_k)

    def encrypt_and_hash(self, plaintext: bytes) -> bytes:
        ct = self.cipher.encrypt_with_ad(self.h, plaintext)
        self.mix_hash(ct)
        return ct

    def decrypt_and_hash(self, ciphertext: bytes) -> bytes:
        pt = self.cipher.decrypt_with_ad(self.h, ciphertext)
        self.mix_hash(ciphertext)
        return pt

    def split(self):
        k1, k2 = _hkdf(self.ck, b"", 2)
        c1, c2 = CipherState(), CipherState()
        c1.initialize_key(k1)
        c2.initialize_key(k2)
        return c1, c2


def _keypair():
    priv = X25519PrivateKey.generate()
    pub = priv.public_key().public_bytes(
        serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    return priv, pub


def _dh(priv, pub_bytes: bytes) -> bytes:
    if len(pub_bytes) != 32:
        raise ChatError("x25519: bad public key length")
    shared = priv.exchange(X25519PublicKey.from_public_bytes(pub_bytes))
    if shared == b"\x00" * 32:
        raise ChatError("x25519: all-zero shared secret")
    return shared


class NoiseXXInitiator:
    def __init__(self):
        if not HAVE_CRYPTO:
            raise ChatError("cryptography package missing: "
                            "pip install cryptography")
        self.ss = SymmetricState()
        self.e_priv = self.s_priv = None
        self.re = self.rs = None

    def write_message1(self, payload: bytes) -> bytes:
        self.e_priv, e_pub = _keypair()
        self.ss.mix_hash(e_pub)
        return e_pub + self.ss.encrypt_and_hash(payload)

    def read_message2(self, msg: bytes) -> bytes:
        if len(msg) < 96:
            raise ChatError(f"message2 too short ({len(msg)} < 96)")
        self.re = msg[:32]
        self.ss.mix_hash(self.re)
        self.ss.mix_key(_dh(self.e_priv, self.re))
        self.rs = self.ss.decrypt_and_hash(msg[32:80])
        self.ss.mix_key(_dh(self.e_priv, self.rs))
        return self.ss.decrypt_and_hash(msg[80:])

    def write_message3(self, payload: bytes = b"") -> bytes:
        self.s_priv, s_pub = _keypair()  # ephemeral static, per chunk
        enc_s = self.ss.encrypt_and_hash(s_pub)
        self.ss.mix_key(_dh(self.s_priv, self.re))
        return enc_s + self.ss.encrypt_and_hash(payload)

    def split(self):
        return self.ss.split()  # (send, recv) for initiator


class NoiseXXResponder:
    """Standard-VM responder, for offline self-tests only."""

    def __init__(self, attestation: bytes = b""):
        self.ss = SymmetricState()
        self.attestation = attestation
        self.e_priv = self.s_priv = None
        self.re = self.rs = None

    def read_message1(self, msg: bytes) -> bytes:
        self.re = msg[:32]
        self.ss.mix_hash(self.re)
        return self.ss.decrypt_and_hash(msg[32:])

    def write_message2(self) -> bytes:
        self.e_priv, e_pub = _keypair()
        self.ss.mix_hash(e_pub)
        self.ss.mix_key(_dh(self.e_priv, self.re))
        self.s_priv, s_pub = _keypair()
        enc_s = self.ss.encrypt_and_hash(s_pub)
        self.ss.mix_key(_dh(self.s_priv, self.re))
        return e_pub + enc_s + self.ss.encrypt_and_hash(self.attestation)

    def read_message3(self, msg: bytes) -> bytes:
        self.rs = self.ss.decrypt_and_hash(msg[:48])
        # XX msg3 token "se": DH(initiator static, responder ephemeral)
        self.ss.mix_key(_dh(self.e_priv, self.rs))
        return self.ss.decrypt_and_hash(msg[48:])

    def split(self):
        c1, c2 = self.ss.split()
        return c2, c1  # (send, recv) for responder


def parse_rv_challenge(payload: bytes):
    """Return dict if payload is an RV challenge proto, else None."""
    try:
        f = pb_parse(payload)
    except ChatError:
        return None
    att = _first(f, 1)
    state = _first(f, 2)
    vm_nonce = _first(f, 3)
    if not isinstance(att, bytes) or state not in (1, 2) \
            or not isinstance(vm_nonce, bytes) or len(vm_nonce) != 32:
        return None
    return {"state": "unprovisioned" if state == 1 else "provisioned",
            "attestation_len": len(att)}


# ------------------------------------------------------------- WS transport
class WebSocketClient:
    """Minimal RFC6455 client over TLS (binary frames, masking)."""

    def __init__(self, url: str, timeout: float = 20.0):
        u = urlparse(url)
        if u.scheme not in ("wss", "ws"):
            raise ChatError(f"bad ws scheme {u.scheme}")
        self.host = u.hostname
        self.port = u.port or (443 if u.scheme == "wss" else 80)
        path = u.path or "/"
        if u.query:
            path += "?" + u.query
        raw = socket.create_connection((self.host, self.port), timeout)
        if u.scheme == "wss":
            raw = ssl.create_default_context().wrap_socket(
                raw, server_hostname=self.host)
        self.sock = raw
        self.sock.settimeout(timeout)
        self.buf = b""
        key = base64.b64encode(os.urandom(16)).decode()
        req = (f"GET {path} HTTP/1.1\r\nHost: {self.host}\r\n"
               "Upgrade: websocket\r\nConnection: Upgrade\r\n"
               f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
               "Origin: https://muse.ai\r\n"
               "User-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
               "AppleWebKit/537.36 (KHTML, like Gecko) "
               "Chrome/159.0.0.0 Safari/537.36\r\n\r\n")
        self.sock.sendall(req.encode())
        resp = self._read_until(b"\r\n\r\n").decode("latin1")
        status = resp.splitlines()[0] if resp else ""
        if " 101" not in status:
            raise ChatError(f"websocket upgrade failed: {status[:120]}")

    def _read_until(self, marker: bytes) -> bytes:
        while marker not in self.buf:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise ChatError("socket closed during upgrade")
            self.buf += chunk
        idx = self.buf.index(marker) + len(marker)
        out, self.buf = self.buf[:idx], self.buf[idx:]
        return out

    def _read_exact(self, n: int) -> bytes:
        while len(self.buf) < n:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise ChatError("socket closed")
            self.buf += chunk
        out, self.buf = self.buf[:n], self.buf[n:]
        return out

    def send_binary(self, data: bytes):
        mask = os.urandom(4)
        header = bytearray([0x82])
        ln = len(data)
        if ln < 126:
            header.append(0x80 | ln)
        elif ln < 65536:
            header.append(0x80 | 126)
            header += struct.pack(">H", ln)
        else:
            header.append(0x80 | 127)
            header += struct.pack(">Q", ln)
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(data))
        self.sock.sendall(bytes(header) + mask + masked)

    def _send_control(self, opcode: int, data: bytes = b""):
        mask = os.urandom(4)
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(data))
        self.sock.sendall(bytes([0x80 | opcode, 0x80 | len(data)])
                          + mask + masked)

    def recv_binary(self, timeout: float = 30.0) -> bytes:
        self.sock.settimeout(timeout)
        payload = b""
        while True:
            b0, b1 = self._read_exact(2)
            fin, opcode = b0 & 0x80, b0 & 0x0F
            masked, ln = b1 & 0x80, b1 & 0x7F
            if ln == 126:
                ln = struct.unpack(">H", self._read_exact(2))[0]
            elif ln == 127:
                ln = struct.unpack(">Q", self._read_exact(8))[0]
            mask = self._read_exact(4) if masked else None
            data = self._read_exact(ln)
            if mask:
                data = bytes(b ^ mask[i % 4] for i, b in enumerate(data))
            if opcode == 9:      # ping -> pong
                self._send_control(10, data)
                continue
            if opcode == 8:
                raise ChatError("websocket closed by server")
            if opcode in (1, 2, 0):
                payload += data
                if fin:
                    return payload
            # pong and others: ignore

    def close(self):
        try:
            self._send_control(8)
        except Exception:
            pass
        try:
            self.sock.close()
        except Exception:
            pass


# ---------------------------------------------------------- gateway client
def encode_transport_frames(service: int, service_frame: bytes):
    """ServiceRequest -> chunked NoiseTransportFrame plaintexts."""
    req = pb_varint(1, service) + pb_bytes(2, service_frame)
    chunk_id = struct.unpack(">q", os.urandom(8))[0]
    chunks = [req[i:i + MAX_CHUNK]
              for i in range(0, len(req), MAX_CHUNK)] or [b""]
    frames = []
    for idx, part in enumerate(chunks):
        frames.append(pb_varint(1, chunk_id) + pb_varint(2, idx)
                      + pb_varint(3, len(chunks)) + pb_bytes(4, part))
    return frames


class FrameAssembler:
    def __init__(self):
        self.pending = {}

    def feed(self, plaintext: bytes):
        f = pb_parse(plaintext)
        chunk_id = _first(f, 1, 0)
        if chunk_id >= 1 << 63:
            chunk_id -= 1 << 64
        idx, total = _first(f, 2, 0), _first(f, 3, 1)
        payload = _first(f, 4, b"")
        entry = self.pending.setdefault(chunk_id, {"total": total,
                                                   "parts": {}})
        entry["parts"][idx] = payload
        if len(entry["parts"]) < total:
            return None
        del self.pending[chunk_id]
        return b"".join(entry["parts"][i] for i in range(total))


def encode_request_frame(stream_id: int, verb: str, path: str,
                         headers: list, body: bytes) -> bytes:
    app = pb_str(1, verb) + pb_str(2, path)
    for k, v in headers:
        app += pb_bytes(3, pb_str(1, k) + pb_str(2, v))
    if body:
        app += pb_bytes(4, body)
    app += pb_varint(5, 1)  # end_body
    return pb_varint(1, stream_id) + pb_bytes(2, app)


def decode_service_frame(data: bytes) -> dict:
    f = pb_parse(data)
    out = {"stream_id": _first(f, 1, 0)}
    if 3 in f:  # response
        r = pb_parse(_first(f, 3))
        out["case"] = "response"
        out["status"] = _first(r, 1, 0)
        out["headers"] = [(_first(pb_parse(h), 1, b"").decode("utf-8", "replace"),
                           _first(pb_parse(h), 2, b"").decode("utf-8", "replace"))
                          for _, h in r.get(2, [])]
        out["body"] = _first(r, 3, b"")
        out["end_body"] = bool(_first(r, 4, 0))
    elif 4 in f:  # body_chunk
        c = pb_parse(_first(f, 4))
        out.update(case="body_chunk", data=_first(c, 1, b""),
                   end_body=bool(_first(c, 2, 0)))
    elif 5 in f:  # reset
        r = pb_parse(_first(f, 5))
        out.update(case="reset", code=_first(r, 1, 0),
                   reason=_first(r, 2, b"").decode("utf-8", "replace"))
    elif 2 in f:
        out["case"] = "request"
    else:
        out["case"] = "unknown"
    return out


class GatewayClient:
    def __init__(self, ws_url: str):
        self.ws = WebSocketClient(ws_url)
        self.noise = NoiseXXInitiator()
        self.send_cipher = self.recv_cipher = None
        self.assembler = FrameAssembler()
        self.next_stream = 1
        self.steps = []

    def handshake(self):
        nonce = os.urandom(32)
        msg1 = self.noise.write_message1(pb_bytes(1, nonce))
        self.ws.send_binary(msg1)
        self.steps.append(f"handshake msg1 sent ({len(msg1)} bytes)")
        msg2 = self.ws.recv_binary(timeout=20)
        self.steps.append(f"handshake msg2 received ({len(msg2)} bytes)")
        payload = self.noise.read_message2(msg2)
        rv = parse_rv_challenge(payload)
        if rv:
            raise ChatError(
                "Confidential VM (RV challenge, state="
                f"{rv['state']}): msg3 needs RV credentials from the "
                "browser enrollment flow; not supported in this client yet")
        self.steps.append(
            f"standard VM, attestation payload {len(payload)} bytes "
            "(not verified)")
        msg3 = self.noise.write_message3(b"")
        self.ws.send_binary(msg3)
        self.steps.append(f"handshake msg3 sent ({len(msg3)} bytes)")
        self.send_cipher, self.recv_cipher = self.noise.split()
        self.steps.append("Noise transport keys ready")

    def send_request(self, verb: str, path: str, params: dict,
                     service: int = SERVICE_DAEMON) -> int:
        stream_id = self.next_stream
        self.next_stream += 1
        headers = [("Content-Type", "application/json"),
                   ("x-request-id", str(uuid.uuid4())),
                   ("x-app-id", "hatch-web"),
                   ("Accept-Language", "en-US")]
        body = json.dumps(params).encode() if verb != "GET" else b""
        frame = encode_request_frame(stream_id, verb, path, headers, body)
        for plain in encode_transport_frames(service, frame):
            self.ws.send_binary(
                self.send_cipher.encrypt_with_ad(b"", plain))
        return stream_id

    def recv_frame(self, timeout: float = 30.0):
        """Return one decoded ServiceFrame dict, or None on chunk part."""
        raw = self.ws.recv_binary(timeout=timeout)
        plain = self.recv_cipher.decrypt_with_ad(b"", raw)
        assembled = self.assembler.feed(plain)
        if assembled is None:
            return None
        resp = pb_parse(assembled)
        payload = _first(resp, 1, b"")
        if not payload:
            # Tolerate a bare ServiceFrame without ServiceResponse wrap.
            return decode_service_frame(assembled)
        return decode_service_frame(payload)

    def close(self):
        self.ws.close()


def extract_reply_text(records: list) -> str:
    """Assemble assistant reply text from stream records.

    Live run (21 Dec 2026) showed subscribe replays history/approval
    records; only message-like events count, approval prompts excluded.
    """
    parts = []

    def walk(obj, key=""):
        if isinstance(obj, dict):
            for k, v in obj.items():
                walk(v, k.lower())
        elif isinstance(obj, list):
            for v in obj:
                walk(v, key)
        elif isinstance(obj, str) and obj.strip():
            if key in ("text", "delta", "content", "message", "body",
                       "token", "chunk", "display_text"):
                if obj.startswith("Allow {assistant}"):
                    return
                parts.append(obj)

    has_delta = any(isinstance(r, dict) and
                    "text_append" in str(r.get("event") or "")
                    for r in records)
    for rec in records:
        if not isinstance(rec, dict) or rec.get("type") == "res":
            continue
        if has_delta and "message_done" in str(rec.get("event") or ""):
            continue
        ev = str(rec.get("event") or rec.get("type") or "").lower()
        if "user" in ev or "approval" in ev:
            continue
        if ev and not any(s in ev for s in
                          ("message", "chat", "agent", "response",
                           "text", "delta", "assistant", "turn")):
            continue
        walk(rec.get("payload", rec))
    if len(parts) > 1 and all(parts[-1].startswith(p) for p in parts[:-1]):
        return parts[-1]
    return "".join(parts)


def record_types(records: list) -> list:
    types = []
    for rec in records:
        if isinstance(rec, dict):
            t = rec.get("type") or rec.get("event") or rec.get("kind")
            if isinstance(t, str) and t not in types:
                types.append(t)
    return types[:30]


import re as _re

_MEDIA_EXT = {
    ".png": "image", ".jpg": "image", ".jpeg": "image",
    ".webp": "image", ".gif": "image", ".avif": "image",
    ".mp4": "video", ".webm": "video", ".mov": "video", ".m4v": "video",
}
_URL_RE = _re.compile(r"https?://[^\s\"'<>\)\]]+")


def extract_media(records: list) -> list:
    """Collect generated image/video URLs from stream records.

    Schema unverified until first live media run: walk recursively,
    classify by file extension, falling back to nearby key names
    (image/video/file_ref/attachment). Returns [{kind, url}].
    """
    found, seen = [], set()

    def add(kind, url):
        url = url.rstrip(".,;")
        if url in seen or not url.startswith(("http://", "https://")):
            return
        seen.add(url)
        found.append({"kind": kind, "url": url})

    def classify(url, key):
        path = url.split("?")[0].lower()
        for ext, kind in _MEDIA_EXT.items():
            if path.endswith(ext):
                return kind
        k = key.lower()
        if "video" in k:
            return "video"
        if any(s in k for s in ("image", "photo", "picture", "thumbnail")):
            return "image"
        return None

    def walk(obj, key=""):
        if isinstance(obj, dict):
            for k, v in obj.items():
                walk(v, str(k))
        elif isinstance(obj, list):
            for v in obj:
                walk(v, key)
        elif isinstance(obj, str):
            for url in _URL_RE.findall(obj):
                url = url.rstrip(".,;")
                kind = classify(url, key)
                if kind:
                    add(kind, url)

    for rec in records:
        if isinstance(rec, dict):
            ev = str(rec.get("event") or "").lower()
            if "approval" in ev or "user" in ev:
                continue
        walk(rec)
    return found

# ---- session/token/gateway + chat turn ----
BROWSER_HEADERS = {
    "Accept": "application/json", "Origin": "https://muse.ai",
    "Referer": "https://muse.ai/", "Sec-Fetch-Dest": "empty",
    "Sec-Fetch-Mode": "cors", "Sec-Fetch-Site": "same-origin",
    "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
                  "AppleWebKit/537.36 (KHTML, like Gecko) "
                  "Chrome/159.0.0.0 Safari/537.36"}


def _api(cookie: str, method: str, path: str, payload=None):
    headers = dict(BROWSER_HEADERS, Cookie=cookie)
    body = None
    if payload is not None:
        body = json.dumps(payload).encode()
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(BASE + path, data=body, headers=headers,
                                 method=method)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            return resp.status, json.loads(resp.read(2_000_000) or b"{}")
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.loads(e.read(65536) or b"{}")
        except ValueError:
            return e.code, {}


def _find_values(obj, key_parts, out=None):
    if out is None:
        out = []
    if isinstance(obj, dict):
        for k, v in obj.items():
            if any(p in str(k).lower() for p in key_parts) \
                    and isinstance(v, str) and v:
                out.append((str(k), v))
            _find_values(v, key_parts, out)
    elif isinstance(obj, list):
        for v in obj:
            _find_values(v, key_parts, out)
    return out


def _gateway_connect(cookie: str, steps: list):
    """Session -> tokens -> WS -> Noise handshake. Tokens never leave
    this process; steps contain sizes/statuses only."""
    status, session = _api(cookie, "GET", "/api/session")
    steps.append(f"session: HTTP {status}")
    if status != 200 or not isinstance(session, dict):
        raise RuntimeError(f"session failed (HTTP {status}); "
                           "is the config.json cookie fresh?")
    vm_name = session.get("vm_name") or session.get("vm_id")
    endpoint = session.get("endpoint_url") or "wss://hatch.metaaivm.com/"
    if endpoint.startswith("https://"):
        endpoint = "wss://" + endpoint[len("https://"):]
    # Browser sends vmAddress = gatewayUrl (wss://host/), path added later.
    vm_address = endpoint if endpoint.endswith("/") else endpoint + "/"
    # Per-VM host has no public DNS; browser connects to the shared
    # hatch host and passes vm_id as a query param (HAR-verified).
    gateway = "wss://hatch.metaaivm.com/v1/noise"
    steps.append(f"session keys: {sorted(session.keys())[:12]}")
    steps.append(f"gateway host: {urllib.parse.urlparse(gateway).hostname}, "
                 f"vm name found: {bool(vm_name)}")
    payload = {"vmAddress": vm_address}
    if vm_name:
        payload["vmName"] = vm_name
    status, tok = _api(cookie, "POST", "/api/hatch/token", payload)
    steps.append(f"hatch token: HTTP {status}, "
                 f"keys={sorted(tok.keys()) if isinstance(tok, dict) else type(tok).__name__}")
    if status != 200 and isinstance(tok, dict):
        steps.append(f"token error code={tok.get('code')!r} "
                     f"error={str(tok.get('error'))[:160]!r}")
    auth_token = tok.get("token") if isinstance(tok, dict) else None
    if not auth_token:
        raise RuntimeError(f"hatch token not received (HTTP {status})")
    notary = None
    if vm_name:
        status, nt = _api(cookie, "POST", "/api/hatch/noise-notary-token",
                          {"vmName": vm_name})
        steps.append(f"notary token: HTTP {status}")
        if isinstance(nt, dict):
            notary = nt.get("notaryToken")
    params = {}
    if vm_name:
        params["vm_id"] = vm_name
    params["auth_token"] = auth_token
    if notary:
        params["notary_token"] = notary
    params["app_id"] = "hatch-web"
    params["app_version"] = "2"
    params["request_id"] = str(uuid.uuid4())
    ws_url = gateway + "?" + urllib.parse.urlencode(params)
    client = GatewayClient(ws_url)
    steps.append("websocket connected")
    client.handshake()
    steps.extend(client.steps)
    return client



def _gateway_req(cookie, method, path, params=None, wait=30):
    """One gateway HTTP-like request, returns (status, records)."""
    steps = []
    client = _gateway_connect(cookie, steps)
    try:
        sid = client.send_request(method, path, params or {})
        buffers, status, last = {}, None, time.time()
        deadline = time.time() + wait
        while time.time() < deadline:
            try:
                frame = client.recv_frame(timeout=4)
            except Exception:
                if time.time() - last > 7:
                    break
                continue
            if frame is None or frame["stream_id"] != sid:
                continue
            last = time.time()
            if frame["case"] == "response":
                status = frame["status"]
                buffers[sid] = buffers.get(sid, b"") + frame["body"]
                if frame["end_body"]:
                    break
            elif frame["case"] == "body_chunk":
                buffers[sid] = buffers.get(sid, b"") + frame["data"]
                if frame["end_body"]:
                    break
            elif frame["case"] == "reset":
                break
        return status, _parse_records(buffers)
    finally:
        client.close()


# ---- dedicated API thread (never pollute the main chat) ----
_API_SESSION = {"id": ""}
_API_SESSION_LOCK = threading.Lock()
_API_SESSION_FILE = CONFIG_DIR / ".api_session.json"


def _valid_uuid(v):
    try:
        return str(uuid.UUID(str(v).strip()))
    except (ValueError, AttributeError):
        return ""


def _create_api_thread(cookie):
    """POST /api/chats/start on the gateway (live-verified in server.py)."""
    status, recs = _gateway_req(cookie, "POST", "/api/chats/start", {})
    found = []
    def hunt(obj):
        if isinstance(obj, dict):
            for k, v in obj.items():
                if str(k).lower() in ("chat_id", "session_id") and _valid_uuid(v):
                    found.append(_valid_uuid(v))
                hunt(v)
        elif isinstance(obj, list):
            for v in obj:
                hunt(v)
    hunt(recs)
    if not found:
        raise RuntimeError(f"dedicated thread create failed (HTTP {status})")
    return found[0]


def _dedicated_session(cookie, force_new=False):
    """Cached dedicated thread id: memory -> .api_session.json -> create."""
    with _API_SESSION_LOCK:
        if not force_new:
            if _API_SESSION["id"]:
                return _API_SESSION["id"]
            env_id = _valid_uuid(os.environ.get("MUSEAI_SESSION_ID", ""))
            if env_id:
                _API_SESSION["id"] = env_id
                return env_id
            try:
                saved = json.loads(_API_SESSION_FILE.read_text())
                sid = _valid_uuid(saved.get("session_id", ""))
                if sid:
                    _API_SESSION["id"] = sid
                    return sid
            except (OSError, ValueError, AttributeError):
                pass
        sid = _create_api_thread(cookie)
        _API_SESSION["id"] = sid
        try:
            _API_SESSION_FILE.write_text(json.dumps(
                {"session_id": sid, "created_at": int(time.time())}))
        except OSError:
            pass
        return sid


def _resolve_session(cookie, provided):
    """Client session_id/thread_id (UUID or thread URL) wins; else the
    dedicated API thread. Returns (session_id, is_dedicated)."""
    provided = str(provided or "").strip()
    if provided:
        m = re.search(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-"
                      r"[0-9a-fA-F]{4}-[0-9a-fA-F]{12}", provided)
        sid = _valid_uuid(m.group(0)) if m else ""
        if not sid:
            raise ValueError("session_id/thread_id is not a valid UUID or thread URL")
        return sid, False
    return _dedicated_session(cookie), True


def _turn_failed(r):
    if not isinstance(r, dict) or not r.get("ok") or r.get("error"):
        return True
    if any(isinstance(v, int) and v >= 400
           for v in (r.get("statuses") or {}).values()):
        return True
    return not r.get("reply") and not r.get("media")


_DATA_URI_RE = re.compile(r"data:([\w.+-]+/[\w.+-]+);base64,[A-Za-z0-9+/=\s]+")
_B64_BLOB_RE = re.compile(r"[A-Za-z0-9+/]{500,}={0,2}")


def _strip_base64(text):
    """Remove embedded base64 (e.g. previous generated-image data URIs
    echoed back in client history) so prompts/prompt.txt stay small."""
    if not isinstance(text, str) or len(text) < 500:
        return text
    def _uri(m):
        return "[image]" if m.group(1).startswith("image/") else "[data omitted]"
    text = _DATA_URI_RE.sub(_uri, text)
    return _B64_BLOB_RE.sub("[data omitted]", text)


_MEDIA_REQ_RE = re.compile(
    r"(generate|create|make|draw|render|produce|bana\w*).{0,60}"
    r"(image|photo|picture|video|tasveer|clip)|"
    r"(image|photo|picture|video|clip)\s+(of|for)\b", re.I)


def _wants_media_text(text):
    return bool(_MEDIA_REQ_RE.search(text or ""))


def _last_user_text(messages):
    for m in reversed(messages or []):
        if not isinstance(m, dict) or m.get("role") not in ("user", None):
            continue
        c = m.get("content", "")
        if isinstance(c, str) and c.strip():
            return c
        if isinstance(c, list):
            t = " ".join(str(x.get("text", "")) for x in c
                         if isinstance(x, dict))
            if t.strip():
                return t
    return ""


_INTERIM_RE = re.compile(
    r"[^.!?\n]*(creating|generating|making|rendering|working on)"
    r"[^.!?\n]*(now|ready|soon|moment|share|send)[^.!?\n]*[.!?]\s*",
    re.I)


def _clean_media_reply(reply, media):
    """Drop interim 'Creating your video now...' text once media exists."""
    reply = reply or ""
    if media:
        cleaned = _INTERIM_RE.sub("", reply).strip()
        if cleaned:
            return cleaned
        kind = media[0].get("kind", "media")
        return f"Your {kind} is ready."
    return reply


def _chat_turn(cookie: str, message: str, session_id: str = "",
               timeout: int = 90, action: str = "chat_send",
               items: list | None = None, on_partial=None,
               quiet: float = 8, wants_media=None) -> dict:
    """Subscribe + chat.stream, collect records. Shared by chat/image/video.

    Image/video generation happens as agent tool calls inside the turn,
    so those actions send a crafted prompt and extract media URLs.
    """
    steps, records, statuses = [], [], {}
    message = _strip_base64(message or "")
    if items:
        items = [{**i, "text": _strip_base64(i["text"])}
                 if isinstance(i, dict) and isinstance(i.get("text"), str)
                 else i for i in items]
    session_id = (session_id or "").strip()
    if session_id:
        try:
            session_id = str(uuid.UUID(session_id))
        except ValueError:
            return {"ok": False, "action": action, "steps": steps,
                    "error": "Invalid thread ID. Provide a full thread URL or thread ID, or leave it empty to use the dedicated API thread."}
    # Large prompts go as a prompt.txt attachment so the visible
    # message in the thread stays tiny (verified file-item encoding).
    if items and len(message or "") > 2000:
        # The model may refuse to follow instructions that exist only
        # inside an attachment, so the visible message carries the
        # operative instruction plus the end of the prompt (recent
        # conversation + reply rule); prompt.txt is full reference.
        instruction = (
            "The attached prompt.txt contains the full context for "
            "this API request (system prompt, tool definitions, and "
            "conversation). Use it as reference. Act on the request "
            "below: if a tool call is needed, reply with exactly one "
            "JSON object {\"tool_calls\":[{\"name\":\"<tool name>\","
            "\"arguments\":{...}}]} and nothing else; otherwise reply "
            "with a plain-text answer. If the request asks you to "
            "generate an image or video, generate it.\n\n"
            "--- End of prompt (most recent part) ---\n"
            + message[-1500:])
        rest = [i for i in items if i.get("type") != "text"]
        items = [{"type": "text", "text": instruction},
                 {"type": "file", "name": "prompt.txt",
                  "mime_type": "text/plain",
                  "data_base64": base64.b64encode(
                      message.encode()).decode()}] + rest
    client = None
    t_start = time.time()
    # Image/video generation finishes inside the turn; the text reply can
    # arrive before the media record, so media requests must keep
    # collecting instead of breaking on the first quiet gap.
    if wants_media is None:
        wants_media = action in ("image_generate", "video_generate") or \
            _wants_media_text(message)
    if wants_media:
        # Video generation can run silently for minutes after an interim
        # "creating..." message; never give up on a quiet gap.
        timeout = max(timeout, 300)
    try:
        client = _gateway_connect(cookie, steps)
        sub_params = {"session_id": session_id} if session_id else {}
        sub_id = client.send_request("POST", "/chat/subscribe", sub_params)
        steps.append(f"chat.subscribe sent (stream {sub_id})")
        params = {"items": items or [{"type": "text", "text": message}],
                  "node_id": str(uuid.uuid4()), "capabilities": [],
                  "requestId": str(uuid.uuid4())}
        if session_id:
            params["session_id"] = session_id
        stream_id = client.send_request("POST", "/chat/stream", params)
        steps.append(f"chat.stream sent (stream {stream_id}), "
                     f"timeout {timeout}s")
        deadline = time.time() + timeout
        buffers, done_streams = {}, set()
        last_record_at = time.time()
        while time.time() < deadline:
            try:
                frame = client.recv_frame(timeout=5)
            except (TimeoutError, OSError) as e:
                if "timed out" in str(e).lower() or isinstance(e, TimeoutError):
                    if action == "chat_send" and not (
                            wants_media and not extract_media(
                                _parse_records(buffers))) and \
                            extract_reply_text(_parse_records(buffers)) and \
                            time.time() - last_record_at > quiet:
                        steps.append("full reply received (quiet), stopping collection")
                        break
                    continue
                steps.append(f"recv stop: {type(e).__name__}: {e}")
                break
            except Exception as e:
                steps.append(f"recv stop: {type(e).__name__}: {e}")
                break
            if frame is None:
                continue
            last_record_at = time.time()
            sid = frame["stream_id"]
            if frame["case"] == "response":
                statuses[sid] = frame["status"]
                steps.append(f"stream {sid} response HTTP {frame['status']}")
                data = frame["body"]
                enc = dict((k.lower(), v.lower())
                           for k, v in frame["headers"])
                if enc.get("content-encoding") == "zstd" and data:
                    try:
                        import zstandard
                        data = zstandard.ZstdDecompressor().decompress(
                            data, max_output_size=16_000_000)
                    except ImportError:
                        steps.append("zstd body received; install zstandard "
                                     "to decode it")
                        data = b""
                buffers[sid] = buffers.get(sid, b"") + data
                if frame["end_body"]:
                    done_streams.add(sid)
            elif frame["case"] == "body_chunk":
                buffers[sid] = buffers.get(sid, b"") + frame["data"]
                if frame["end_body"]:
                    done_streams.add(sid)
            elif frame["case"] == "reset":
                steps.append(f"stream {sid} reset code={frame['code']} "
                             f"reason={frame['reason'][:120]}")
                done_streams.add(sid)
            if on_partial:
                try:
                    on_partial(extract_reply_text(_parse_records(buffers)))
                except Exception:
                    pass
            # Media turns: reply stream may end before tool finishes on
            # subscribe stream, so only break early for plain chat.
            if action == "chat_send":
                recs = _parse_records(buffers)
                evs = [str(r.get("event") or "") for r in recs
                       if isinstance(r, dict)]
                done_ev = any("message_end" in e or "message_done" in e
                              or e.endswith(".complete") for e in evs)
                if wants_media and not extract_media(recs):
                    # Interim text (e.g. "Creating your video now") is
                    # not the final reply: keep collecting until the
                    # media record arrives or the deadline hits.
                    pass
                elif wants_media and extract_media(recs):
                    # Media arrived; allow a short grace for final text.
                    if time.time() - last_record_at > 5:
                        steps.append("media + reply received, stopping collection")
                        break
                elif extract_reply_text(recs) and (
                        done_ev or time.time() - last_record_at > quiet):
                    steps.append("full reply received, stopping collection")
                    break
            if action != "chat_send" and extract_media(
                    _parse_records(buffers)):
                steps.append("media received, stopping collection")
                break
        records = _parse_records(buffers)
        steps.append(f"records received: {len(records)}, "
                     f"types: {record_types(records)}")
        media = extract_media(records)
        if media:
            steps.append(f"media received: {[(m['kind'], m['url'][:80]) for m in media]}")
        thread_id = session_id or next(
            (r["payload"]["session_id"] for r in records
             if isinstance(r, dict) and isinstance(r.get("payload"), dict)
             and r["payload"].get("session_id")), "")
        approvals = []
        for r in records:
            if r.get("event") == "approvals.snapshot":
                p = r.get("payload") or {}
                approvals = p.get("pending_approvals") or []
        return {"ok": bool(records), "action": action, "steps": steps,
                "elapsed_ms": int((time.time() - t_start) * 1000),
                "approvals": approvals,
                "session_id": thread_id,
                "thread_url": (f"https://muse.ai/thread/{thread_id}"
                               if thread_id else ""),
                "reply": extract_reply_text(records),
                "media": media,
                "record_count": len(records),
                "record_types": record_types(records),
                "event_names": [r.get("event") for r in records
                                if isinstance(r, dict) and r.get("event")][:40],
                "statuses": statuses,
                "records_preview": records[-5:]}
    except Exception as e:
        steps.append(f"FAILED: {type(e).__name__}: {e}")
        return {"ok": False, "action": action, "steps": steps,
                "error": str(e)}
    finally:
        if client:
            client.close()


def _parse_records(buffers: dict) -> list:
    records = []
    for data in buffers.values():
        for line in data.decode("utf-8", "replace").splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                rec = json.loads(line)
            except ValueError:
                continue
            if isinstance(rec, dict):
                records.append(rec)
    return records


def chat_send(cookie: str, message: str, session_id: str = "",
              attachment: dict | None = None, on_partial=None,
              fast: bool = False) -> dict:
    items = [{"type": "text", "text": message}]
    if attachment and attachment.get("data_base64"):
        mime = attachment.get("mime_type") or "application/octet-stream"
        if mime.startswith("image/"):
            items.append({"type": "image", "mime_type": mime,
                          "data_base64": attachment["data_base64"]})
        else:
            items.append({"type": "file",
                          "name": attachment.get("name") or "file",
                          "mime_type": mime,
                          "data_base64": attachment["data_base64"]})
    return _chat_turn(cookie, message, session_id, timeout=120,
                      action="chat_send", items=items,
                      on_partial=on_partial, quiet=3 if fast else 8)



def image_generate(cookie: str, prompt: str, session_id: str = "") -> dict:
    return _chat_turn(cookie, f"Generate an image: {prompt}",
                      session_id, timeout=180, action="image_generate")


def video_generate(cookie: str, prompt: str, session_id: str = "") -> dict:
    return _chat_turn(cookie, f"Generate a video: {prompt}",
                      session_id, timeout=300, action="video_generate")



# ---------------- media fetch + TTS ----------------
def fetch_media_bytes(cookie, url):
    host=urlparse(url).hostname or ""
    if host.endswith(".metaaivm.com"):
        p=urlparse(url); path=p.path+(("?"+p.query) if p.query else "")
        steps=[]; client=_gateway_connect(cookie, steps)
        try:
            sid=client.send_request("GET", path, {})
            data=b""; ctype="application/octet-stream"; deadline=time.time()+90
            while time.time()<deadline:
                try: frame=client.recv_frame(timeout=10)
                except Exception: break
                if frame is None or frame["stream_id"]!=sid: continue
                if frame["case"]=="response":
                    ctype=dict((k.lower(),v) for k,v in frame["headers"]).get("content-type",ctype)
                    data+=frame["body"]
                    if frame["end_body"]: break
                elif frame["case"]=="body_chunk":
                    data+=frame["data"]
                    if frame["end_body"]: break
                elif frame["case"]=="reset": break
            if not data: raise RuntimeError("media fetch returned no data")
            return data, ctype
        finally: client.close()
    req=urllib.request.Request(url, headers=dict(BROWSER_HEADERS, Cookie=cookie))
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read(50_000_000), r.headers.get_content_type()

def tts_bytes(cookie, voice, text):
    voice=VOICE_ALIASES.get(str(voice).lower(), voice or "avocado_v2:MAI_01")
    headers=dict(BROWSER_HEADERS, Cookie=cookie, Accept="text/event-stream",
                 **{"Content-Type":"application/json"})
    body=json.dumps({"voiceId":voice,"text":text,"audioFormat":"mp3"}).encode()
    req=urllib.request.Request(BASE+"/api/hatch/voice/tts/stream", data=body,
                               headers=headers, method="POST")
    with urllib.request.urlopen(req, timeout=90) as resp:
        data=resp.read(20_000_000)
    chunks=[]
    for line in data.decode("utf-8","replace").splitlines():
        if line.startswith("data:"):
            try: ev=json.loads(line[5:].strip())
            except ValueError: continue
            if ev.get("type")=="tts.delta" and ev.get("audio"): chunks.append(ev["audio"])
    if not chunks: raise RuntimeError("TTS audio was not returned")
    return b"".join(base64.b64decode(c) for c in chunks)

def _trunc(s, limit):
    s = _strip_base64(str(s or ""))
    if len(s) <= limit:
        return s
    marker = "\n...[truncated]...\n"
    head = max(0, (limit - len(marker)) * 2 // 3)
    tail = max(0, limit - len(marker) - head)
    return s[:head] + marker + (s[-tail:] if tail else "")


def _compact_messages(messages, keep=12):
    """Last ~12 messages; system prompts deduped + capped so a giant
    client system prompt does not flood the thread every turn."""
    msgs = [m for m in (messages or []) if isinstance(m, dict)]
    systems, seen = [], set()
    for m in msgs:
        if m.get("role") == "system" and isinstance(m.get("content"), str):
            key = hashlib.sha256(m["content"].encode()).hexdigest()
            if key not in seen:
                seen.add(key)
                systems.append({"role": "system",
                                "content": _trunc(m["content"], 4000)})
    rest = [m for m in msgs if m.get("role") != "system"][-keep:]
    return systems[:2] + rest


def messages_to_items(messages):
    items=[]; texts=[]
    for m in _compact_messages(messages):
        role=m.get("role","user"); content=m.get("content","")
        if isinstance(content,str):
            if content.strip():
                cap = 4000 if role in ("system","assistant") else 8000
                texts.append(f"{role}: {_trunc(content, cap)}"
                             if role in ("system","assistant")
                             else _trunc(content, cap))
        elif isinstance(content,list):
            for part in content:
                if not isinstance(part,dict): continue
                if part.get("type")=="text" and part.get("text"): texts.append(_trunc(part["text"],8000))
                elif part.get("type") in ("image_url","input_image"):
                    u=(part.get("image_url") or {}).get("url") or part.get("image_url") or ""
                    mm=re.match(r"data:([^;]+);base64,(.+)", u, re.S)
                    if mm: items.append({"type":"image","mime_type":mm.group(1),"data_base64":mm.group(2)})
    text=_trunc("\n".join(texts).strip(), 40000)
    return ([{"type":"text","text":text}]+items) if text else items, text


# ---------- OpenAI tool-calling emulation ----------
def _compact_schema(obj, depth=0):
    """Keep schema structure; shrink verbose descriptions."""
    if depth > 6:
        return {}
    if isinstance(obj, dict):
        out = {}
        for k, v in obj.items():
            if k == "description" and isinstance(v, str):
                out[k] = v[:120]
            elif k in ("examples", "example", "default"):
                continue
            else:
                out[k] = _compact_schema(v, depth + 1)
        return out
    if isinstance(obj, list):
        return [_compact_schema(v, depth + 1) for v in obj[:20]]
    return obj


def parse_tools(req):
    tools=[]
    for tl in req.get("tools") or []:
        if not isinstance(tl,dict): continue
        fn=tl.get("function") if isinstance(tl.get("function"),dict) else tl
        if isinstance(fn,dict) and fn.get("name"):
            tools.append({"name":str(fn["name"]),
                          "description":str(fn.get("description",""))[:300],
                          "parameters":_compact_schema(
                              fn.get("parameters")
                              or fn.get("input_schema") or {})})
    return tools

def tool_prompt(messages, tools, tool_choice):
    lines=["You are the model behind an OpenAI-compatible API. The client "
           "(e.g. Codex in VS Code) executes tools on the USER'S machine "
           "in the user's local project folder. You cannot run anything "
           "yourself here; to act on the user's files/code you MUST emit "
           "a tool call and wait for the tool result.",
           "",
           "AVAILABLE TOOLS:"]
    for tl in tools:
        lines.append(f"- {tl['name']}: {tl['description']}")
        lines.append("  parameters JSON schema: "+
                     json.dumps(tl["parameters"])[:1500])
    forced=""
    if isinstance(tool_choice,dict):
        forced=(tool_choice.get("function") or {}).get("name","")
    lines += ["",
      "RULES:",
      "1. If a tool is needed, reply with EXACTLY one JSON object and "
      "NOTHING else (no markdown, no explanation):",
      '{"tool_calls":[{"name":"<tool name>","arguments":{...}}]}',
      "2. Arguments must match the tool schema exactly. For exec-style "
      "tools put the shell/code in the argument the schema asks for "
      "(e.g. cmd). Use relative paths for the user's project folder.",
      "3. One tool call per reply unless independent calls are clearly safe.",
      "4. If no tool is needed, or after tool results answer the user, "
      "reply with plain text only (no JSON).",
      "5. Never claim you listed/read/edited files unless a tool result "
      "in the conversation shows it."]
    if forced: lines.append(f"6. You MUST call the tool named {forced}.")
    elif tool_choice=="required": lines.append("6. You MUST call a tool.")
    lines += ["", "CONVERSATION:"]
    for m in _compact_messages(messages):
        role=m.get("role","user"); content=m.get("content","")
        if isinstance(content,list):
            content=" ".join(str(x.get("text","")) for x in content
                             if isinstance(x,dict))
        if role=="tool":
            lines.append(f"[tool result id={m.get('tool_call_id','')} "
                         f"name={m.get('name','')}]: {_trunc(content,6000)}")
        elif role=="assistant" and m.get("tool_calls"):
            lines.append("[assistant tool_calls]: "+
                         json.dumps(m["tool_calls"])[:2000])
            if content: lines.append(f"[assistant]: {_trunc(content,2000)}")
        elif role=="system":
            lines.append(f"[system]: {_trunc(content,4000)}")
        else:
            lines.append(f"[{role}]: {_trunc(content,8000)}")
    lines.append("")
    lines.append("Now reply: either the exact JSON tool_calls object, "
                 "or a plain-text answer.")
    return _trunc("\n".join(lines), 40000)

def extract_tool_calls(reply, tools):
    names={tl["name"] for tl in tools}
    s=(reply or "").strip()
    s=re.sub(r"^```(?:json)?\s*|\s*```$","",s).strip()
    candidates=[s]
    m=re.search(r"\{.*\}",s,re.S)
    if m: candidates.append(m.group(0))
    for c in candidates:
        try: obj=json.loads(c)
        except ValueError: continue
        calls=obj.get("tool_calls") if isinstance(obj,dict) else None
        if not calls and isinstance(obj,dict) and obj.get("name"):
            calls=[obj]
        if not isinstance(calls,list): continue
        out=[]
        for call in calls:
            if not isinstance(call,dict): continue
            fn=call.get("function") or call
            name=fn.get("name") or call.get("name")
            if name not in names: continue
            args=fn.get("arguments", call.get("arguments", {}))
            if isinstance(args,str):
                try: args=json.loads(args)
                except ValueError: args={"input":args}
            out.append({"id":"call_"+uuid.uuid4().hex[:24],"type":"function",
                        "function":{"name":name,
                                    "arguments":json.dumps(args)}})
        if out: return out
    return []

_MEDIA_PROXY_HOSTS = (".metaaivm.com", ".muse.ai", ".meta.ai",
                      ".fbcdn.net", ".cdninstagram.com")


_EXT_BY_CT = {"image/jpeg": "jpg", "image/png": "png",
              "image/webp": "webp", "image/gif": "gif",
              "video/mp4": "mp4", "video/webm": "webm",
              "video/quicktime": "mov", "audio/mpeg": "mp3",
              "audio/wav": "wav", "audio/ogg": "ogg"}
_CT_BY_EXT = {v: k for k, v in _EXT_BY_CT.items()}
_CT_BY_EXT.update({"jpeg": "image/jpeg"})


def _media_dir():
    """Folder generated media is saved to: $MUSEAI_MEDIA_DIR or
    ./generated/ beside this file (local run = local project folder,
    VPS run = the project folder on the VPS)."""
    return Path(os.environ.get("MUSEAI_MEDIA_DIR")
                or (CONFIG_DIR / "generated")).expanduser()


def _slug(text, fallback):
    words = re.findall(r"[a-z0-9]+", (text or "").lower())
    words = [w for w in words if w not in (
        "generate", "create", "make", "draw", "render", "produce",
        "image", "photo", "picture", "video", "clip", "a", "an",
        "the", "of", "for", "please")][:6]
    return "-".join(words) or fallback


def _save_media(data, kind, content_type="", url="", prompt_hint=""):
    """Save generated bytes to the media folder; return absolute path
    string, or '' when saving is disabled/failed. Filename:
    YYYYMMDD-HHMMSS-<slug>-<rand>.<ext>"""
    if not data or os.environ.get("MUSEAI_SAVE_MEDIA", "1") == "0":
        return ""
    ct = str(content_type or "").split(";")[0].strip().lower()
    ext = _EXT_BY_CT.get(ct)
    if not ext and url:
        cand = urlparse(url).path.rsplit(".", 1)[-1].lower()
        if cand in _CT_BY_EXT:
            ext = cand
    if not ext:
        ext = {"image": "png", "video": "mp4", "audio": "mp3"}.get(
            kind, "bin")
    try:
        folder = _media_dir()
        folder.mkdir(parents=True, exist_ok=True)
        name = "%s-%s-%s.%s" % (
            time.strftime("%Y%m%d-%H%M%S"),
            _slug(prompt_hint, kind or "media"),
            uuid.uuid4().hex[:6], ext)
        path = (folder / name).resolve()
        path.write_bytes(data)
        return str(path)
    except Exception:
        return ""


def _append_media_markdown(cookie, reply, media, base_url="",
                           prompt_hint=""):
    """Embed generated media in chat content so clients (Codex etc.)
    actually show it: images as markdown data URIs (<~2MB), larger
    images/videos as a link through this API's /v1/media proxy.
    Media bytes are also saved to the media folder and the absolute
    saved path is linked in the reply. Returns (content, saved_paths).
    """
    if not media:
        return reply or "", []
    reply = _clean_media_reply(reply, media)
    parts = [reply] if reply.strip() else []
    saved = []
    for x in media:
        url = x.get("url", "")
        if not url or url in reply:
            continue
        kind = x.get("kind") or "media"
        proxy = (f"{base_url}/v1/media?url="
                 f"{urllib.parse.quote(url, safe='')}") if base_url else url
        data, ct = b"", ""
        try:
            data, ct = fetch_media_bytes(cookie, url)
        except Exception:
            data, ct = b"", ""
        path = _save_media(data, kind, ct, url, prompt_hint) if data else ""
        if path:
            saved.append(path)
        if kind == "image":
            if data and len(data) <= 2_000_000:
                if not str(ct).startswith("image/"):
                    ext = urlparse(url).path.rsplit(".", 1)[-1].lower()
                    ct = _CT_BY_EXT.get(ext, "image/png")
                parts.append("![generated image](data:%s;base64,%s)"
                             % (ct, base64.b64encode(data).decode()))
            else:
                parts.append(f"![generated image]({proxy})")
        elif kind == "video":
            parts.append(f"[generated video]({proxy})")
        elif data:
            parts.append(f"[generated {kind}]({proxy})")
        if path:
            parts.append(f"Saved to: [{path}]({path})")
    return "\n\n".join(parts), saved


class _Progress:
    """Periodic status heartbeat while a turn runs (media generation
    can be silent for minutes). emit(text) writes one status update
    on the protocol's reasoning/thinking channel, so the final answer
    text stays clean. Interval: $MUSEAI_PROGRESS_INTERVAL seconds
    (default 10; 0 disables)."""

    def __init__(self, emit, label):
        self.emit, self.label = emit, label
        try:
            self.interval = float(
                os.environ.get("MUSEAI_PROGRESS_INTERVAL", "10"))
        except ValueError:
            self.interval = 10.0
        self._stop = threading.Event()
        self._thread = None
        self._t0 = time.time()

    def _run(self):
        self._safe(f"{self.label}…")
        while not self._stop.wait(self.interval):
            elapsed = int(time.time() - self._t0)
            low = self.label[0].lower() + self.label[1:]
            self._safe(f"Still {low}… {elapsed}s elapsed")

    def _safe(self, text):
        try:
            self.emit(text)
        except Exception:
            self._stop.set()

    def __enter__(self):
        if self.emit and self.label and self.interval > 0:
            self._t0 = time.time()
            self._thread = threading.Thread(target=self._run, daemon=True)
            self._thread.start()
        return self

    def __exit__(self, *exc):
        self._stop.set()
        if self._thread:
            self._thread.join(timeout=2)
        return False


def _progress_label(messages, tools):
    """Status label for a turn, or '' when no progress is needed
    (plain fast chat streams its text directly)."""
    last = _last_user_text(messages)
    if _wants_media_text(last):
        return ("Generating video" if "video" in last.lower()
                or "clip" in last.lower() else "Generating image")
    if tools:
        return "Working"
    return ""


def _execute_chat(cookie, messages, tools, tool_choice, provided_sid,
                  base_url="", on_partial=None):
    """Shared core for Chat Completions / Anthropic / Responses."""
    items, text = messages_to_items(messages)
    if tools:
        text = tool_prompt(messages, tools, tool_choice)
        img = [i for i in items if i.get("type") == "image"]
        items = [{"type": "text", "text": text}] + img
    if not items:
        raise ValueError("messages must not be empty")
    sid, dedicated = _resolve_session(cookie, provided_sid)
    wants_media = _wants_media_text(_last_user_text(messages))
    sent = {"v": False}
    def _partial(partial):
        # Do not stream interim "creating..." text for media requests;
        # the final content (with media link) is emitted at the end.
        if on_partial and not tools and partial and not wants_media:
            sent["v"] = True
            on_partial(partial)
    r = _chat_turn(cookie, text, sid, timeout=180, action="chat_send",
                   items=items, on_partial=_partial, quiet=3,
                   wants_media=wants_media)
    if dedicated and _turn_failed(r) and not sent["v"]:
        sid = _dedicated_session(cookie, force_new=True)
        r = _chat_turn(cookie, text, sid, timeout=180, action="chat_send",
                       items=items, on_partial=_partial, quiet=3,
                       wants_media=wants_media)
    reply = r.get("reply", "")
    calls = extract_tool_calls(reply, tools) if tools else []
    if calls:
        content, saved = "", []
    else:
        content, saved = _append_media_markdown(
            cookie, reply, r.get("media"), base_url,
            prompt_hint=_last_user_text(messages))
    return {"reply": reply, "content": content, "calls": calls,
            "saved_files": saved,
            "session_id": r.get("session_id") or sid,
            "thread_url": r.get("thread_url", ""),
            "error": r.get("error")}


def _anthropic_to_messages(req):
    messages = []
    system = req.get("system")
    if isinstance(system, str) and system.strip():
        messages.append({"role": "system", "content": system})
    elif isinstance(system, list):
        txt = "\n".join(str(b.get("text", "")) for b in system
                        if isinstance(b, dict))
        if txt.strip():
            messages.append({"role": "system", "content": txt})
    for m in req.get("messages") or []:
        if not isinstance(m, dict):
            continue
        role = m.get("role", "user")
        content = m.get("content", "")
        if isinstance(content, str):
            messages.append({"role": role, "content": content})
            continue
        texts, parts, calls = [], [], []
        for b in content or []:
            if not isinstance(b, dict):
                continue
            bt = b.get("type")
            if bt == "text":
                texts.append(str(b.get("text", "")))
                parts.append({"type": "text", "text": str(b.get("text", ""))})
            elif bt == "image":
                src = b.get("source") or {}
                if src.get("type") == "base64" and src.get("data"):
                    parts.append({"type": "image_url", "image_url": {
                        "url": "data:%s;base64,%s" % (
                            src.get("media_type", "image/png"),
                            src["data"])}})
                elif src.get("url"):
                    texts.append("[image: %s]" % src["url"])
            elif bt == "tool_use":
                calls.append({"id": b.get("id") or "call_" + uuid.uuid4().hex[:24],
                              "type": "function",
                              "function": {"name": b.get("name", ""),
                                           "arguments": json.dumps(
                                               b.get("input") or {})}})
            elif bt == "tool_result":
                inner = b.get("content", "")
                if isinstance(inner, list):
                    inner = "\n".join(
                        str(x.get("text", "")) for x in inner
                        if isinstance(x, dict))
                messages.append({"role": "tool",
                                 "tool_call_id": b.get("tool_use_id", ""),
                                 "content": str(inner)})
        if calls:
            messages.append({"role": "assistant",
                             "content": "\n".join(texts),
                             "tool_calls": calls})
        elif parts:
            messages.append({"role": role, "content": parts})
        elif texts:
            messages.append({"role": role, "content": "\n".join(texts)})
    tc = req.get("tool_choice") or {}
    if isinstance(tc, dict) and tc.get("type") == "tool" and tc.get("name"):
        tool_choice = {"function": {"name": tc["name"]}}
    elif isinstance(tc, dict) and tc.get("type") == "any":
        tool_choice = "required"
    else:
        tool_choice = None
    return messages, tool_choice


def _responses_to_messages(req):
    messages = []
    if req.get("instructions"):
        messages.append({"role": "system",
                         "content": str(req["instructions"])})
    inp = req.get("input", "")
    if isinstance(inp, str):
        if inp.strip():
            messages.append({"role": "user", "content": inp})
    elif isinstance(inp, list):
        for item in inp:
            if not isinstance(item, dict):
                continue
            it = item.get("type")
            if it == "function_call":
                messages.append({"role": "assistant", "content": "",
                    "tool_calls": [{
                        "id": item.get("call_id") or item.get("id")
                              or "call_" + uuid.uuid4().hex[:24],
                        "type": "function",
                        "function": {"name": item.get("name", ""),
                                     "arguments": item.get(
                                         "arguments", "{}")}}]})
            elif it == "function_call_output":
                messages.append({"role": "tool",
                                 "tool_call_id": item.get("call_id", ""),
                                 "content": str(item.get("output", ""))})
            else:
                role = item.get("role", "user")
                content = item.get("content", "")
                if isinstance(content, str):
                    messages.append({"role": role, "content": content})
                elif isinstance(content, list):
                    parts = []
                    for part in content:
                        if not isinstance(part, dict):
                            continue
                        if part.get("type") in ("input_text", "output_text",
                                                "text"):
                            parts.append({"type": "text",
                                          "text": str(part.get("text", ""))})
                        elif part.get("type") in ("input_image",
                                                  "image_url"):
                            u = part.get("image_url") or part.get("url") or ""
                            if isinstance(u, dict):
                                u = u.get("url", "")
                            if u:
                                parts.append({"type": "image_url",
                                              "image_url": {"url": u}})
                    if parts:
                        messages.append({"role": role, "content": parts})
    tc = req.get("tool_choice")
    if isinstance(tc, dict) and tc.get("name"):
        tool_choice = {"function": {"name": tc["name"]}}
    elif tc == "required":
        tool_choice = "required"
    else:
        tool_choice = None
    return messages, tool_choice


def err_obj(msg, typ="invalid_request_error", code=None):
    return {"error":{"message":str(msg),"type":typ,"code":code}}

class Handler(BaseHTTPRequestHandler):
    protocol_version="HTTP/1.1"
    def __init__(self, *args, **kwargs):
        self._write_lock=threading.Lock()
        super().__init__(*args, **kwargs)
    def log_message(self, fmt, *args): print(f"{self.command} {self.path.split('?')[0]}")
    def _cors(self):
        self.send_header("Access-Control-Allow-Origin","*")
        self.send_header("Access-Control-Allow-Headers","Authorization, Content-Type, x-api-key, anthropic-version, anthropic-beta")
        self.send_header("Access-Control-Allow-Methods","GET, POST, OPTIONS")
    def _send(self, code, body, ctype="application/json", headers=None):
        if isinstance(body,(dict,list)): body=json.dumps(body).encode()
        self.send_response(code); self.send_header("Content-Type",ctype)
        self.send_header("Content-Length",str(len(body))); self._cors()
        for k,v in (headers or {}).items(): self.send_header(k,v)
        self.end_headers()
        self.wfile.write(body)
    def do_OPTIONS(self): self._send(204,b"")
    def _auth_ok(self):
        key=os.environ.get("MUSEAI_API_KEY","")
        if not key: return True
        return (hmac.compare_digest(self.headers.get("Authorization",""), "Bearer "+key)
                or hmac.compare_digest(self.headers.get("x-api-key",""), key))
    def _body(self):
        n=min(int(self.headers.get("Content-Length",0)), 20_000_000)
        return json.loads(self.rfile.read(n) or b"{}")
    def do_GET(self):
        path=urlparse(self.path).path
        if path in ("/","/health"):
            return self._send(200,{"ok":True,"service":"museai-api","version":VERSION,
                                   "cookie_configured":bool(load_cookie())})
        if not self._auth_ok(): return self._send(401,err_obj("Invalid API key","authentication_error"))
        if path=="/v1/models":
            now=int(time.time())
            data=[{"id":m,"object":"model","created":now,"owned_by":"museai"} for m in
                  ("museai-chat","museai-image","museai-video","museai-tts")]
            return self._send(200,{"object":"list","data":data})
        if path=="/v1/media":
            qs=urllib.parse.parse_qs(urlparse(self.path).query)
            url=(qs.get("url") or [""])[0]
            host=urlparse(url).hostname or ""
            if not url.startswith("https://") or not (
                    host=="muse.ai" or host.endswith(_MEDIA_PROXY_HOSTS)):
                return self._send(400,err_obj("bad media url"))
            cookie=load_cookie()
            if not cookie:
                return self._send(500,err_obj("cookie is not configured","server_error"))
            try:
                b,ct=fetch_media_bytes(cookie,url)
            except Exception as e:
                return self._send(502,err_obj(e,"server_error"))
            return self._send(200,b,ct)
        m=re.match(r"^/v1/videos/([\w-]+)$",path)
        if m:
            job=JOBS.get(m.group(1))
            if not job: return self._send(404,err_obj("job not found"))
            return self._send(200,job)
        return self._send(404,err_obj("not found"))
    def do_POST(self):
        path=urlparse(self.path).path
        if not self._auth_ok(): return self._send(401,err_obj("Invalid API key","authentication_error"))
        cookie=load_cookie()
        if not cookie: return self._send(500,err_obj("Set the MUSE_COOKIE environment variable or the config.json cookie","server_error"))
        try: req=self._body()
        except Exception: return self._send(400,err_obj("bad JSON"))
        try:
            if path=="/v1/chat/completions": return self._chat(cookie,req)
            if path=="/v1/messages": return self._anthropic(cookie,req)
            if path=="/v1/messages/count_tokens":
                return self._send(200,{"input_tokens":max(1,len(json.dumps(req))//4)})
            if path=="/v1/responses": return self._responses(cookie,req)
            if path=="/v1/audio/speech":
                audio=tts_bytes(cookie, req.get("voice","alloy"), str(req.get("input",""))[:5000])
                saved=_save_media(audio,"audio","audio/mpeg","",
                                  str(req.get("input","")))
                return self._send(200,audio,"audio/mpeg",
                    {"X-MuseAI-Saved-Path":saved} if saved else None)
            if path=="/v1/images/generations":
                prompt=str(req.get("prompt","")); size=req.get("size","")
                sid,_ded=_resolve_session(
                    cookie, req.get("session_id") or req.get("thread_id"))
                r=image_generate(cookie, prompt+(f" (size {size})" if size else ""), sid)
                if _ded and _turn_failed(r):
                    r=image_generate(cookie, prompt+(f" (size {size})" if size else ""),
                                     _dedicated_session(cookie, force_new=True))
                return self._media_result(cookie,r,"image",prompt)
            if path=="/v1/videos/generations":
                job_id=uuid.uuid4().hex
                JOBS[job_id]={"id":job_id,"object":"video","status":"processing","data":[]}
                def run():
                    try:
                        sid,_ded=_resolve_session(
                            cookie, req.get("session_id") or req.get("thread_id"))
                        r=video_generate(cookie,str(req.get("prompt","")),sid)
                        if _ded and _turn_failed(r):
                            r=video_generate(
                                cookie,str(req.get("prompt","")),
                                _dedicated_session(cookie, force_new=True))
                        media=[x for x in r.get("media",[]) if x.get("kind")=="video"]
                        data=[]
                        for x in media:
                            b,ct=fetch_media_bytes(cookie,x["url"])
                            saved=_save_media(b,"video",ct,x["url"],
                                              str(req.get("prompt","")))
                            data.append({"b64_json":base64.b64encode(b).decode(),
                                         "content_type":ct,"path":saved})
                        JOBS[job_id]={"id":job_id,"object":"video",
                                      "status":"completed" if data else "failed","data":data,
                                      "saved_files":[d["path"] for d in data if d["path"]],
                                      "reply":r.get("reply","")}
                    except Exception as e:
                        JOBS[job_id]={"id":job_id,"object":"video","status":"failed",
                                      "error":err_obj(e)["error"],"data":[]}
                threading.Thread(target=run,daemon=True).start()
                return self._send(202,JOBS[job_id])
            return self._send(404,err_obj("not found"))
        except Exception as e:
            return self._send(502,err_obj(e,"server_error"))
    def _media_result(self,cookie,r,kind,prompt=""):
        media=[x for x in r.get("media",[]) if x.get("kind")==kind]
        if not media:
            return self._send(502,err_obj(r.get("error") or "media not found: "+str(r.get("reply",""))[:300],"server_error"))
        data=[]
        for x in media:
            b,ct=fetch_media_bytes(cookie,x["url"])
            saved=_save_media(b,kind,ct,x["url"],prompt)
            data.append({"b64_json":base64.b64encode(b).decode(),
                         "content_type":ct,"path":saved})
        return self._send(200,{"created":int(time.time()),"data":data,
            "saved_files":[d["path"] for d in data if d["path"]]})
    def _base_url(self):
        proto=self.headers.get("X-Forwarded-Proto","http")
        host=self.headers.get("Host","127.0.0.1")
        return f"{proto}://{host}"
    def _sse(self,event,data):
        with self._write_lock:
            self.wfile.write(f"event: {event}\ndata: {json.dumps(data)}\n\n".encode())
            self.wfile.flush()
    def _anthropic(self,cookie,req):
        model=req.get("model","museai-chat")
        messages,tool_choice=_anthropic_to_messages(req)
        tools=parse_tools(req)
        if not messages:
            return self._send(400,{"type":"error","error":{"type":"invalid_request_error","message":"messages must not be empty"}})
        mid="msg_"+uuid.uuid4().hex[:24]
        base_url=self._base_url()
        sid_req=req.get("session_id") or req.get("thread_id")
        if req.get("stream"):
            self.send_response(200); self.send_header("Content-Type","text/event-stream")
            self.send_header("Cache-Control","no-cache"); self._cors(); self.end_headers()
            self._sse("message_start",{"type":"message_start","message":{
                "id":mid,"type":"message","role":"assistant","model":model,
                "content":[],"stop_reason":None,"stop_sequence":None,
                "usage":{"input_tokens":0,"output_tokens":0}}})
            label=_progress_label(messages,tools)
            base=1 if label else 0  # index 0 reserved for thinking
            state={"sent":"","block":False,"think":False}
            def on_status(text):
                if not state["think"]:
                    self._sse("content_block_start",{"type":"content_block_start","index":0,
                        "content_block":{"type":"thinking","thinking":""}})
                    state["think"]=True
                self._sse("content_block_delta",{"type":"content_block_delta","index":0,
                    "delta":{"type":"thinking_delta","thinking":text+"\n"}})
            def on_partial(partial):
                if partial.startswith(state["sent"]) and len(partial)>len(state["sent"]):
                    if not state["block"]:
                        self._sse("content_block_start",{"type":"content_block_start","index":base,
                            "content_block":{"type":"text","text":""}})
                        state["block"]=True
                    self._sse("content_block_delta",{"type":"content_block_delta","index":base,
                        "delta":{"type":"text_delta","text":partial[len(state["sent"]):]}})
                    state["sent"]=partial
            try:
                with _Progress(on_status if label else None,label):
                    out=_execute_chat(cookie,messages,tools,tool_choice,sid_req,base_url,on_partial)
            except Exception as e:
                self._sse("error",{"type":"error","error":{"type":"api_error","message":str(e)}})
                return
            if state["think"]:
                on_status("Done")
                self._sse("content_block_stop",{"type":"content_block_stop","index":0})
            idx=base
            if out["calls"]:
                if state["block"]:
                    self._sse("content_block_stop",{"type":"content_block_stop","index":base}); idx=base+1
                for c in out["calls"]:
                    args=c["function"]["arguments"]
                    self._sse("content_block_start",{"type":"content_block_start","index":idx,
                        "content_block":{"type":"tool_use","id":c["id"],
                                         "name":c["function"]["name"],"input":{}}})
                    self._sse("content_block_delta",{"type":"content_block_delta","index":idx,
                        "delta":{"type":"input_json_delta","partial_json":args}})
                    self._sse("content_block_stop",{"type":"content_block_stop","index":idx})
                    idx+=1
                stop="tool_use"
            else:
                full=out["content"]
                if not state["block"]:
                    self._sse("content_block_start",{"type":"content_block_start","index":base,
                        "content_block":{"type":"text","text":""}})
                    state["block"]=True
                if full.startswith(state["sent"]) and len(full)>len(state["sent"]):
                    self._sse("content_block_delta",{"type":"content_block_delta","index":base,
                        "delta":{"type":"text_delta","text":full[len(state["sent"]):]}})
                elif not state["sent"] and full:
                    self._sse("content_block_delta",{"type":"content_block_delta","index":base,
                        "delta":{"type":"text_delta","text":full}})
                self._sse("content_block_stop",{"type":"content_block_stop","index":base})
                stop="end_turn"
            self._sse("message_delta",{"type":"message_delta",
                "delta":{"stop_reason":stop,"stop_sequence":None},
                "usage":{"output_tokens":0}})
            self._sse("message_stop",{"type":"message_stop"})
            return
        out=_execute_chat(cookie,messages,tools,tool_choice,sid_req,base_url)
        if out["calls"]:
            content=[{"type":"tool_use","id":c["id"],"name":c["function"]["name"],
                      "input":json.loads(c["function"]["arguments"] or "{}")}
                     for c in out["calls"]]
            stop="tool_use"
        elif out["content"]:
            content=[{"type":"text","text":out["content"]}]; stop="end_turn"
        else:
            return self._send(502,{"type":"error","error":{"type":"api_error",
                "message":out["error"] or "no reply was returned"}})
        return self._send(200,{"id":mid,"type":"message","role":"assistant",
            "model":model,"content":content,"stop_reason":stop,
            "stop_sequence":None,
            "usage":{"input_tokens":0,"output_tokens":0},
            "saved_files":out.get("saved_files",[]),
            "session_id":out["session_id"],"thread_url":out["thread_url"]})
    def _responses(self,cookie,req):
        model=req.get("model","museai-chat")
        messages,tool_choice=_responses_to_messages(req)
        tools=parse_tools(req)
        if not messages:
            return self._send(400,err_obj("input must not be empty"))
        rid="resp_"+uuid.uuid4().hex[:24]; created=int(time.time())
        base_url=self._base_url()
        sid_req=req.get("session_id") or req.get("thread_id")
        def resp_obj(output,status="completed"):
            return {"id":rid,"object":"response","created_at":created,
                    "status":status,"model":model,"output":output,
                    "usage":{"input_tokens":0,"output_tokens":0,"total_tokens":0}}
        if req.get("stream"):
            self.send_response(200); self.send_header("Content-Type","text/event-stream")
            self.send_header("Cache-Control","no-cache"); self._cors(); self.end_headers()
            self._sse("response.created",{"type":"response.created",
                "response":resp_obj([],"in_progress")})
            label=_progress_label(messages,tools)
            base=1 if label else 0  # output_index 0 = reasoning status
            state={"sent":"","item":False,"think":False,"think_text":""}
            msg_id="msg_"+uuid.uuid4().hex[:24]
            rs_id="rs_"+uuid.uuid4().hex[:24]
            def on_status(text):
                if not state["think"]:
                    self._sse("response.output_item.added",
                        {"type":"response.output_item.added","output_index":0,
                         "item":{"id":rs_id,"type":"reasoning","summary":[]}})
                    self._sse("response.reasoning_summary_part.added",
                        {"type":"response.reasoning_summary_part.added",
                         "item_id":rs_id,"output_index":0,"summary_index":0,
                         "part":{"type":"summary_text","text":""}})
                    state["think"]=True
                state["think_text"]+=text+"\n"
                self._sse("response.reasoning_summary_text.delta",
                    {"type":"response.reasoning_summary_text.delta",
                     "item_id":rs_id,"output_index":0,"summary_index":0,
                     "delta":text+"\n"})
            def on_partial(partial):
                if partial.startswith(state["sent"]) and len(partial)>len(state["sent"]):
                    if not state["item"]:
                        self._sse("response.output_item.added",
                            {"type":"response.output_item.added","output_index":base,
                             "item":{"id":msg_id,"type":"message","status":"in_progress",
                                     "role":"assistant","content":[]}})
                        self._sse("response.content_part.added",
                            {"type":"response.content_part.added","item_id":msg_id,
                             "output_index":base,"content_index":0,
                             "part":{"type":"output_text","text":"","annotations":[]}})
                        state["item"]=True
                    self._sse("response.output_text.delta",
                        {"type":"response.output_text.delta","item_id":msg_id,
                         "output_index":base,"content_index":0,
                         "delta":partial[len(state["sent"]):]})
                    state["sent"]=partial
            try:
                with _Progress(on_status if label else None,label):
                    out=_execute_chat(cookie,messages,tools,tool_choice,sid_req,base_url,on_partial)
            except Exception as e:
                self._sse("error",{"type":"error","message":str(e)})
                return
            output=[]
            if state["think"]:
                on_status("Done")
                self._sse("response.reasoning_summary_text.done",
                    {"type":"response.reasoning_summary_text.done",
                     "item_id":rs_id,"output_index":0,"summary_index":0,
                     "text":state["think_text"]})
                self._sse("response.reasoning_summary_part.done",
                    {"type":"response.reasoning_summary_part.done",
                     "item_id":rs_id,"output_index":0,"summary_index":0,
                     "part":{"type":"summary_text","text":state["think_text"]}})
                rs_item={"id":rs_id,"type":"reasoning",
                         "summary":[{"type":"summary_text",
                                     "text":state["think_text"]}]}
                self._sse("response.output_item.done",
                    {"type":"response.output_item.done","output_index":0,
                     "item":rs_item})
                output.append(rs_item)
            if out["calls"]:
                for i,c in enumerate(out["calls"]):
                    item={"id":"fc_"+uuid.uuid4().hex[:24],"type":"function_call",
                          "status":"completed","call_id":c["id"],
                          "name":c["function"]["name"],
                          "arguments":c["function"]["arguments"]}
                    output.append(item)
                    self._sse("response.output_item.added",
                        {"type":"response.output_item.added","output_index":base+i,
                         "item":{**item,"arguments":"","status":"in_progress"}})
                    self._sse("response.function_call_arguments.delta",
                        {"type":"response.function_call_arguments.delta",
                         "item_id":item["id"],"output_index":base+i,
                         "delta":item["arguments"]})
                    self._sse("response.function_call_arguments.done",
                        {"type":"response.function_call_arguments.done",
                         "item_id":item["id"],"output_index":base+i,
                         "arguments":item["arguments"]})
                    self._sse("response.output_item.done",
                        {"type":"response.output_item.done","output_index":base+i,"item":item})
            else:
                full=out["content"]
                if not state["item"]:
                    on_partial(full)
                elif full.startswith(state["sent"]) and len(full)>len(state["sent"]):
                    on_partial(full)
                item={"id":msg_id,"type":"message","status":"completed",
                      "role":"assistant",
                      "content":[{"type":"output_text","text":full,"annotations":[]}]}
                output.append(item)
                self._sse("response.output_text.done",
                    {"type":"response.output_text.done","item_id":msg_id,
                     "output_index":base,"content_index":0,"text":full})
                self._sse("response.content_part.done",
                    {"type":"response.content_part.done","item_id":msg_id,
                     "output_index":base,"content_index":0,
                     "part":{"type":"output_text","text":full,"annotations":[]}})
                self._sse("response.output_item.done",
                    {"type":"response.output_item.done","output_index":base,"item":item})
            final=resp_obj(output)
            final["session_id"]=out["session_id"]
            final["saved_files"]=out.get("saved_files",[])
            self._sse("response.completed",{"type":"response.completed","response":final})
            return
        out=_execute_chat(cookie,messages,tools,tool_choice,sid_req,base_url)
        if out["calls"]:
            output=[{"id":"fc_"+uuid.uuid4().hex[:24],"type":"function_call",
                     "status":"completed","call_id":c["id"],
                     "name":c["function"]["name"],
                     "arguments":c["function"]["arguments"]}
                    for c in out["calls"]]
        elif out["content"]:
            output=[{"id":"msg_"+uuid.uuid4().hex[:24],"type":"message",
                     "status":"completed","role":"assistant",
                     "content":[{"type":"output_text","text":out["content"],
                                 "annotations":[]}]}]
        else:
            return self._send(502,err_obj(out["error"] or "no reply was returned","server_error"))
        final=resp_obj(output)
        final["session_id"]=out["session_id"]
        final["thread_url"]=out["thread_url"]
        final["saved_files"]=out.get("saved_files",[])
        # convenience for simple clients
        final["output_text"]=out["content"] if not out["calls"] else ""
        return self._send(200,final)
    def _chat(self,cookie,req):
        model=req.get("model","museai-chat")
        tools=parse_tools(req)
        items,text=messages_to_items(req.get("messages"))
        if tools:
            text=tool_prompt(req.get("messages"),tools,req.get("tool_choice"))
            img=[i for i in items if i.get("type")=="image"]
            items=[{"type":"text","text":text}]+img
        if not items: return self._send(400,err_obj("messages must not be empty"))
        try:
            sid,dedicated=_resolve_session(
                cookie, req.get("session_id") or req.get("thread_id"))
        except ValueError as e:
            return self._send(400,err_obj(e))
        cid="chatcmpl-"+uuid.uuid4().hex[:24]; created=int(time.time())
        base_url=self._base_url()
        if req.get("stream"):
            self.send_response(200); self.send_header("Content-Type","text/event-stream")
            self.send_header("Cache-Control","no-cache"); self._cors(); self.end_headers()
            state={"sent":"","emitted":False}
            def emit(delta,finish=None,extra=None):
                chunk={"id":cid,"object":"chat.completion.chunk","created":created,"model":model,
                       "session_id":sid,
                       "choices":[{"index":0,"delta":delta,"finish_reason":finish}]}
                if extra: chunk.update(extra)
                with self._write_lock:
                    self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode()); self.wfile.flush()
                state["emitted"]=True
            wants_media=_wants_media_text(_last_user_text(req.get("messages")))
            label=_progress_label(req.get("messages"),tools)
            def on_status(status):
                # Progress on reasoning channel: visible as thinking in
                # clients that support it, never pollutes final content.
                emit({"reasoning_content":status+"\n"})
            def on_partial(partial):
                if tools or wants_media: return  # no tool JSON / interim text leak
                if partial and partial.startswith(state["sent"]) and len(partial)>len(state["sent"]):
                    emit({"content":partial[len(state["sent"]):]}); state["sent"]=partial
            with _Progress(on_status if label else None,label):
                r=_chat_turn(cookie,text,sid,timeout=180,action="chat_send",items=items,on_partial=on_partial,quiet=3,wants_media=wants_media)
                if dedicated and _turn_failed(r) and not state["sent"]:
                    sid=_dedicated_session(cookie,force_new=True)
                    r=_chat_turn(cookie,text,sid,timeout=180,action="chat_send",items=items,on_partial=on_partial,quiet=3,wants_media=wants_media)
            if label: on_status("Done")
            reply=r.get("reply","")
            calls=extract_tool_calls(reply,tools) if tools else []
            if calls:
                for i,c in enumerate(calls):
                    emit({"tool_calls":[{"index":i,"id":c["id"],"type":"function",
                          "function":{"name":c["function"]["name"],"arguments":""}}]})
                    emit({"tool_calls":[{"index":i,
                          "function":{"arguments":c["function"]["arguments"]}}]})
                emit({},finish="tool_calls")
            else:
                full,saved=_append_media_markdown(
                    cookie,reply,r.get("media"),base_url,
                    prompt_hint=_last_user_text(req.get("messages")))
                if full.startswith(state["sent"]) and len(full)>len(state["sent"]):
                    emit({"content":full[len(state["sent"]):]})
                elif not state["sent"] and full: emit({"content":full})
                elif full and full!=state["sent"]: emit({"content":"\n\n"+full})
                emit({},finish="stop",extra={"saved_files":saved})
            with self._write_lock:
                self.wfile.write(b"data: [DONE]\n\n"); self.wfile.flush()
            return
        wants_media=_wants_media_text(_last_user_text(req.get("messages")))
        r=_chat_turn(cookie,text,sid,timeout=180,action="chat_send",items=items,quiet=3,wants_media=wants_media)
        if dedicated and _turn_failed(r):
            sid=_dedicated_session(cookie,force_new=True)
            r=_chat_turn(cookie,text,sid,timeout=180,action="chat_send",items=items,quiet=3,wants_media=wants_media)
        reply=r.get("reply","")
        calls=extract_tool_calls(reply,tools) if tools else []
        meta={"session_id":r.get("session_id") or sid,
              "thread_url":r.get("thread_url","")}
        if calls:
            return self._send(200,{"id":cid,"object":"chat.completion","created":created,"model":model,
                "choices":[{"index":0,"message":{"role":"assistant","content":None,
                            "tool_calls":calls},"finish_reason":"tool_calls"}],
                "usage":{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0},
                **meta})
        content,saved=_append_media_markdown(
            cookie,reply,r.get("media"),base_url,
            prompt_hint=_last_user_text(req.get("messages")))
        if not content:
            return self._send(502,err_obj(r.get("error") or "no reply was returned","server_error"))
        return self._send(200,{"id":cid,"object":"chat.completion","created":created,"model":model,
            "choices":[{"index":0,"message":{"role":"assistant","content":content},
                        "finish_reason":"stop"}],
            "usage":{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0},
            "saved_files":saved,**meta})

def main():
    CONFIG_DIR.mkdir(parents=True,exist_ok=True)
    ap=argparse.ArgumentParser(description="Urmate MuseAI OpenAI-compatible API (single file)")
    ap.add_argument("--host",default=os.environ.get("MUSEAI_HOST") or os.environ.get("HOST","127.0.0.1"))
    ap.add_argument("--port",type=int,default=int(os.environ.get("MUSEAI_PORT") or os.environ.get("PORT","8766")))
    a=ap.parse_args()
    if not HAVE_CRYPTO: raise SystemExit("Install cryptography first: pip install cryptography")
    print(f"Urmate MuseAI API {VERSION}: http://{a.host}:{a.port}/v1  (cookie configured: {bool(load_cookie())})")
    ThreadingHTTPServer((a.host,a.port),Handler).serve_forever()

if __name__=="__main__": main()
