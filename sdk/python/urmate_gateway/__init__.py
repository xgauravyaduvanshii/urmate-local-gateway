"""Urmate Local Gateway Python SDK — MIT (c) Gaurav Kumar Yadav.

https://urmate.tech - gaurav@urmate.tech - github.com/xgauravyaduvanshii
Zero dependencies (stdlib only), Python >= 3.9. Default base URL is
http://127.0.0.1:20200. A custom ``transport`` callable can be injected for
tests: ``transport(method, url, headers, body_bytes) -> (status, headers, bytes)``.
For streaming it may instead return an iterable of byte chunks as the body.
"""
import json
import urllib.error
import urllib.parse
import urllib.request

__version__ = "0.3.0"
DEFAULT_BASE_URL = "http://127.0.0.1:20200"
__all__ = ["GatewayClient", "GatewayError", "DEFAULT_BASE_URL", "__version__"]


class GatewayError(Exception):
    def __init__(self, message, status=0, code=None, body=None, request_id=None):
        super().__init__(message)
        self.status, self.code, self.body, self.request_id = status, code, body, request_id

    @property
    def is_auth(self):
        return self.status in (401, 403)

    @property
    def is_rate_limit(self):
        return self.status == 429

    @property
    def is_retryable(self):
        return self.status == 0 or self.status == 429 or self.status >= 500


def _enc(value):
    return urllib.parse.quote(str(value), safe="")


def _qs(params):
    if not params:
        return ""
    items = [(k, v) for k, v in params.items() if v is not None]
    return "?" + urllib.parse.urlencode(items) if items else ""


class _Crud:
    def __init__(self, client, base):
        self._c, self._base = client, base

    def list(self, **params):
        return self._c._request("GET", self._base + _qs(params), admin=True)

    def get(self, id):
        return self._c._request("GET", f"{self._base}/{_enc(id)}", admin=True)

    def create(self, **body):
        return self._c._request("POST", self._base, body, admin=True)

    def update(self, id, **body):
        return self._c._request("PUT", f"{self._base}/{_enc(id)}", body, admin=True)

    def patch(self, id, **body):
        return self._c._request("PATCH", f"{self._base}/{_enc(id)}", body, admin=True)

    def delete(self, id):
        return self._c._request("DELETE", f"{self._base}/{_enc(id)}", admin=True)


class _Providers(_Crud):
    def test(self, id, **body):
        return self._c._request("POST", f"{self._base}/{_enc(id)}/test", body, admin=True)


class _Bridges:
    def __init__(self, client):
        self._c = client

    def list(self):
        return self._c._request("GET", "/api/bridges", admin=True)

    def get(self, id):
        return self._c._request("GET", f"/api/bridges/{_enc(id)}", admin=True)

    def apply(self, id, **body):
        return self._c._request("POST", f"/api/bridges/{_enc(id)}/apply", body, admin=True)

    def restore(self, id, **body):
        return self._c._request("POST", f"/api/bridges/{_enc(id)}/restore", body, admin=True)


class _Management:
    def __init__(self, client):
        self.providers = _Providers(client, "/api/providers")
        self.combos = _Crud(client, "/api/combos")
        self.keys = _Crud(client, "/api/keys")
        self.bridges = _Bridges(client)
        self._c = client

    def usage(self, **params):
        return self._c._request("GET", "/api/usage" + _qs(params), admin=True)

    def logs(self, **params):
        return self._c._request("GET", "/api/logs" + _qs(params), admin=True)

    def system(self):
        return self._c._request("GET", "/api/system", admin=True)


class _Chat:
    def __init__(self, client):
        self._c = client

    def create(self, model, messages, **kw):
        return self._c._request("POST", "/v1/chat/completions",
                                {"model": model, "messages": messages, **kw})

    def stream(self, model, messages, **kw):
        yield from self._c._stream("/v1/chat/completions",
                                   {"model": model, "messages": messages, "stream": True, **kw})


class _Responses:
    def __init__(self, client):
        self._c = client

    def create(self, **body):
        return self._c._request("POST", "/v1/responses", body)

    def stream(self, **body):
        yield from self._c._stream("/v1/responses", {**body, "stream": True})


class _Messages:
    def __init__(self, client):
        self._c = client

    def create(self, **body):
        return self._c._request("POST", "/v1/messages", body, anthropic=True)

    def stream(self, **body):
        yield from self._c._stream("/v1/messages", {**body, "stream": True}, anthropic=True)


class _Embeddings:
    def __init__(self, client):
        self._c = client

    def create(self, model, input, **kw):
        return self._c._request("POST", "/v1/embeddings", {"model": model, "input": input, **kw})


class _Images:
    def __init__(self, client):
        self._c = client

    def generate(self, model, prompt, **kw):
        return self._c._request("POST", "/v1/images/generations",
                                {"model": model, "prompt": prompt, **kw})

    def edit(self, **body):
        return self._c._request("POST", "/v1/images/edits", body)


class _Models:
    def __init__(self, client):
        self._c = client

    def list(self):
        return self._c._request("GET", "/v1/models")

    def retrieve(self, id):
        return self._c._request("GET", f"/v1/models/{_enc(id)}")


class GatewayClient:
    def __init__(self, base_url=DEFAULT_BASE_URL, api_key="", admin_key="",
                 timeout=120.0, transport=None, headers=None):
        self.base_url = str(base_url).rstrip("/")
        self.api_key = api_key
        self.admin_key = admin_key or api_key
        self.timeout = timeout
        self._transport = transport
        self.extra_headers = dict(headers or {})
        self.chat = _Chat(self)
        self.responses = _Responses(self)
        self.messages = _Messages(self)
        self.embeddings = _Embeddings(self)
        self.images = _Images(self)
        self.models_ns = _Models(self)
        self.management = _Management(self)

    # -- transport ---------------------------------------------------------
    def _headers(self, admin=False, anthropic=False):
        key = self.admin_key if admin else self.api_key
        h = {"Content-Type": "application/json", "Accept": "application/json",
             "User-Agent": f"urmate-local-gateway-sdk/{__version__}", **self.extra_headers}
        if key:
            h["Authorization"] = f"Bearer {key}"
        if anthropic and key:
            h["x-api-key"] = key
            h["anthropic-version"] = "2023-06-01"
        return h

    def _send(self, method, path, body, admin=False, anthropic=False):
        url = self.base_url + path
        data = json.dumps(body).encode() if body is not None else None
        headers = self._headers(admin, anthropic)
        if self._transport is not None:
            try:
                return self._transport(method, url, headers, data)
            except GatewayError:
                raise
            except Exception as e:  # injected transport failure == unreachable
                raise GatewayError(f"gateway unreachable at {self.base_url}: {e}",
                                   status=0, code="unreachable") from e
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as r:
                return r.status, dict(r.headers), r.read()
        except urllib.error.HTTPError as e:
            return e.code, dict(e.headers or {}), e.read()
        except (urllib.error.URLError, OSError) as e:
            raise GatewayError(f"gateway unreachable at {self.base_url}: {e}",
                               status=0, code="unreachable") from e

    @staticmethod
    def _raise_for(status, headers, raw):
        if 200 <= status < 300:
            return
        data = None
        if isinstance(raw, (bytes, bytearray)) and raw:
            try:
                data = json.loads(raw)
            except ValueError:
                data = raw.decode("utf-8", "replace")
        err = data.get("error", {}) if isinstance(data, dict) else {}
        raise GatewayError(err.get("message") or f"gateway returned HTTP {status}",
                           status=status, code=err.get("code") or err.get("type"),
                           body=data,
                           request_id=(headers or {}).get("x-request-id"))

    def _request(self, method, path, body=None, admin=False, anthropic=False):
        status, headers, raw = self._send(method, path, body, admin, anthropic)
        if not isinstance(raw, (bytes, bytearray)):
            raw = b"".join(raw)  # tolerate chunk iterables from custom transports
        self._raise_for(status, headers, raw)
        if not raw:
            return None
        try:
            return json.loads(raw)
        except ValueError:
            return raw.decode("utf-8", "replace")

    def _stream(self, path, body, anthropic=False):
        """Yield parsed SSE events; stops at the [DONE] sentinel."""
        status, headers, raw = self._send("POST", path, body, anthropic=anthropic)
        chunks = [raw] if isinstance(raw, (bytes, bytearray)) else list(raw)
        if not (200 <= status < 300):
            self._raise_for(status, headers, b"".join(chunks))
        buffer = ""
        for chunk in chunks:
            buffer += chunk.decode("utf-8", "replace").replace("\r\n", "\n")
            while "\n\n" in buffer:
                block, buffer = buffer.split("\n\n", 1)
                for line in block.split("\n"):
                    line = line.strip()
                    if not line.startswith("data:"):
                        continue
                    data = line[5:].strip()
                    if data == "[DONE]":
                        return
                    try:
                        yield json.loads(data)
                    except ValueError:
                        yield data

    # -- flat convenience API (0.2 compatible) -----------------------------
    def health(self):
        return self._request("GET", "/healthz")

    def ready(self):
        return self._request("GET", "/readyz")

    def models(self):
        return self.models_ns.list()

    def request(self, method, path, body=None, admin=False):
        """Generic escape hatch for endpoints newer than this SDK."""
        return self._request(method, path, body, admin=admin)
