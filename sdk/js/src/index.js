// Urmate Local Gateway JS/TS SDK — MIT (c) Gaurav Kumar Yadav
// https://urmate.tech · gaurav@urmate.tech · github.com/xgauravyaduvanshii
// Zero dependencies. Works in Node 18+, browsers, Deno and Bun (global fetch).

export const DEFAULT_BASE_URL = "http://127.0.0.1:20200";
export const SDK_VERSION = "0.3.0";

export class GatewayError extends Error {
  constructor(message, { status = 0, code = null, body = null, requestId = null } = {}) {
    super(message);
    this.name = "GatewayError";
    this.status = status; this.code = code; this.body = body; this.requestId = requestId;
  }
  get isAuth() { return this.status === 401 || this.status === 403; }
  get isRateLimit() { return this.status === 429; }
  get isRetryable() { return this.status === 0 || this.status === 429 || this.status >= 500; }
}

function parseSseChunk(buffer) {
  // Returns [events, remainder]; each event is the parsed JSON of a data: line,
  // or the string "[DONE]" for the terminal sentinel.
  const events = [];
  let idx;
  while ((idx = buffer.indexOf("\n\n")) !== -1) {
    const block = buffer.slice(0, idx); buffer = buffer.slice(idx + 2);
    for (const line of block.split("\n")) {
      const t = line.trim();
      if (!t.startsWith("data:")) continue;
      const data = t.slice(5).trim();
      if (data === "[DONE]") { events.push("[DONE]"); continue; }
      try { events.push(JSON.parse(data)); } catch { events.push(data); }
    }
  }
  return [events, buffer];
}
export { parseSseChunk as _parseSseChunk };

export class GatewayClient {
  /**
   * @param {object} [opts]
   * @param {string} [opts.baseUrl]   default http://127.0.0.1:20200
   * @param {string} [opts.apiKey]    gateway API key (data plane)
   * @param {string} [opts.adminKey]  management credential (defaults to apiKey)
   * @param {Function} [opts.fetch]   injectable fetch (tests / custom agents)
   * @param {number} [opts.timeoutMs] per-request timeout, default 120000; 0 = none
   * @param {object} [opts.headers]   extra headers sent on every request
   */
  constructor({ baseUrl = DEFAULT_BASE_URL, apiKey = "", adminKey = "", fetch: fetchImpl, timeoutMs = 120000, headers = {} } = {}) {
    this.baseUrl = String(baseUrl).replace(/\/+$/, "");
    this.apiKey = apiKey;
    this.adminKey = adminKey || apiKey;
    this._fetch = fetchImpl || globalThis.fetch;
    if (typeof this._fetch !== "function") throw new GatewayError("no fetch implementation available; pass { fetch }");
    this.timeoutMs = timeoutMs;
    this.extraHeaders = headers;

    const self = this;
    // Callable namespaces keep the 0.2 flat API (gw.chat({...}), gw.models())
    // while adding gw.chat.create / gw.chat.stream / gw.models.list etc.
    this.chat = Object.assign((body, o) => self._post("/v1/chat/completions", body, o), {
      create: (body, o) => self._post("/v1/chat/completions", body, o),
      stream: (body, o) => self._stream("/v1/chat/completions", { ...body, stream: true }, o),
    });
    this.responses = Object.assign((body, o) => self._post("/v1/responses", body, o), {
      create: (body, o) => self._post("/v1/responses", body, o),
      stream: (body, o) => self._stream("/v1/responses", { ...body, stream: true }, o),
    });
    this.messages = Object.assign((body, o) => self._post("/v1/messages", body, { ...o, anthropic: true }), {
      create: (body, o) => self._post("/v1/messages", body, { ...o, anthropic: true }),
      stream: (body, o) => self._stream("/v1/messages", { ...body, stream: true }, { ...o, anthropic: true }),
    });
    this.embeddings = Object.assign((body, o) => self._post("/v1/embeddings", body, o), {
      create: (body, o) => self._post("/v1/embeddings", body, o),
    });
    this.images = {
      generate: (body, o) => self._post("/v1/images/generations", body, o),
      edit: (body, o) => self._post("/v1/images/edits", body, o),
    };
    this.models = Object.assign((o) => self._get("/v1/models", o), {
      list: (o) => self._get("/v1/models", o),
      retrieve: (id, o) => self._get(`/v1/models/${encodeURIComponent(id)}`, o),
    });
    this.management = {
      providers: crud(self, "/api/providers", { test: (id, body = {}, o) => self._post(`/api/providers/${enc(id)}/test`, body, { ...o, admin: true }) }),
      combos: crud(self, "/api/combos"),
      keys: crud(self, "/api/keys"),
      bridges: {
        list: (o) => self._get("/api/bridges", { ...o, admin: true }),
        get: (id, o) => self._get(`/api/bridges/${enc(id)}`, { ...o, admin: true }),
        apply: (id, body = {}, o) => self._post(`/api/bridges/${enc(id)}/apply`, body, { ...o, admin: true }),
        restore: (id, body = {}, o) => self._post(`/api/bridges/${enc(id)}/restore`, body, { ...o, admin: true }),
      },
      usage: (params, o) => self._get(`/api/usage${qs(params)}`, { ...o, admin: true }),
      logs: (params, o) => self._get(`/api/logs${qs(params)}`, { ...o, admin: true }),
      system: (o) => self._get("/api/system", { ...o, admin: true }),
    };
  }

  _headers({ admin = false, anthropic = false } = {}) {
    const key = admin ? this.adminKey : this.apiKey;
    const h = { "Content-Type": "application/json", Accept: "application/json", "User-Agent": `urmate-local-gateway-sdk/${SDK_VERSION}`, ...this.extraHeaders };
    if (key) h.Authorization = `Bearer ${key}`;
    if (anthropic && key) { h["x-api-key"] = key; h["anthropic-version"] = "2023-06-01"; }
    return h;
  }

  async _request(method, path, body, opts = {}) {
    const controller = new AbortController();
    const timer = this.timeoutMs > 0 && !opts.signal
      ? setTimeout(() => controller.abort(new Error(`request timed out after ${this.timeoutMs}ms`)), this.timeoutMs) : null;
    let res;
    try {
      res = await this._fetch(this.baseUrl + path, {
        method,
        headers: this._headers(opts),
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: opts.signal || controller.signal,
      });
    } catch (e) {
      throw new GatewayError(`gateway unreachable at ${this.baseUrl}: ${e.message}`, { status: 0, code: "unreachable" });
    } finally { if (timer) clearTimeout(timer); }
    return res;
  }

  async _json(method, path, body, opts) {
    const res = await this._request(method, path, body, opts);
    const text = await res.text();
    let data = null;
    if (text) { try { data = JSON.parse(text); } catch { data = text; } }
    if (!res.ok) {
      const err = (data && data.error) || {};
      throw new GatewayError(err.message || `gateway returned HTTP ${res.status}`, {
        status: res.status, code: err.code || err.type || null, body: data,
        requestId: res.headers?.get?.("x-request-id") || null,
      });
    }
    return data;
  }
  _get(path, opts) { return this._json("GET", path, undefined, opts); }
  _post(path, body, opts) { return this._json("POST", path, body ?? {}, opts); }

  /** Async generator of parsed SSE events; stops at [DONE]. */
  async *_stream(path, body, opts = {}) {
    const res = await this._request("POST", path, body, opts);
    if (!res.ok) {
      const text = await res.text().catch(() => "");
      let data = null; try { data = JSON.parse(text); } catch { /* keep null */ }
      throw new GatewayError(data?.error?.message || `gateway returned HTTP ${res.status}`,
        { status: res.status, code: data?.error?.code || null, body: data });
    }
    if (!res.body) throw new GatewayError("streaming response had no body", { code: "no_stream_body" });
    const reader = res.body.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true }).replace(/\r\n/g, "\n");
        const [events, rest] = parseSseChunk(buffer); buffer = rest;
        for (const ev of events) { if (ev === "[DONE]") return; yield ev; }
      }
      const [events] = parseSseChunk(buffer + "\n\n");
      for (const ev of events) if (ev !== "[DONE]") yield ev;
    } finally { try { reader.releaseLock(); } catch { /* already released */ } }
  }

  health(opts) { return this._get("/healthz", opts); }
  ready(opts) { return this._get("/readyz", opts); }
  /** Generic escape hatch for endpoints newer than this SDK. */
  request(method, path, body, opts) { return this._json(method, path, body, opts); }
}

const enc = (v) => encodeURIComponent(String(v));
function qs(params) {
  if (!params || !Object.keys(params).length) return "";
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null) p.set(k, String(v));
  const s = p.toString(); return s ? `?${s}` : "";
}
function crud(self, base, extra = {}) {
  return {
    list: (params, o) => self._get(`${base}${qs(params)}`, { ...o, admin: true }),
    get: (id, o) => self._get(`${base}/${enc(id)}`, { ...o, admin: true }),
    create: (body, o) => self._post(base, body, { ...o, admin: true }),
    update: (id, body, o) => self._json("PUT", `${base}/${enc(id)}`, body, { ...o, admin: true }),
    patch: (id, body, o) => self._json("PATCH", `${base}/${enc(id)}`, body, { ...o, admin: true }),
    delete: (id, o) => self._json("DELETE", `${base}/${enc(id)}`, undefined, { ...o, admin: true }),
    ...extra,
  };
}
export default GatewayClient;
