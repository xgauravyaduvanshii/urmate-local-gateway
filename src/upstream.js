'use strict';
const { trimSlash, safeJsonParse } = require('./util');
const { buildUpstreamPayload, parseStreamEvent } = require('./translate');

function upstreamUrl(provider, model, stream) {
  const base = trimSlash(provider.baseUrl);
  switch (provider.adapter) {
    case 'anthropic': return `${base}/messages`;
    case 'responses': return `${base}/responses`;
    case 'gemini': {
      const m = encodeURIComponent(String(model).replace(/^models\//, ''));
      return stream
        ? `${base}/models/${m}:streamGenerateContent?alt=sse`
        : `${base}/models/${m}:generateContent`;
    }
    default: return `${base}/chat/completions`;
  }
}

function upstreamHeaders(provider) {
  const headers = { 'content-type': 'application/json', accept: 'application/json, text/event-stream' };
  const key = provider.apiKey || '';
  if (provider.adapter === 'anthropic') {
    if (key) headers['x-api-key'] = key;
    headers['anthropic-version'] = '2023-06-01';
  } else if (provider.adapter === 'gemini') {
    if (key) headers['x-goog-api-key'] = key;
  } else if (key) {
    headers.authorization = `Bearer ${key}`;
  }
  if (provider.headers && typeof provider.headers === 'object') {
    for (const [k, v] of Object.entries(provider.headers)) headers[k.toLowerCase()] = String(v);
  }
  return headers;
}

class UpstreamError extends Error {
  constructor(status, message, body) {
    super(message);
    this.status = status;
    this.body = body;
  }
}

function extractErrorMessage(data, fallback) {
  if (!data) return fallback;
  if (typeof data === 'string') return data.slice(0, 500) || fallback;
  return (data.error && (data.error.message || data.error.type)) ||
    data.message || fallback;
}

/** Non-streaming upstream call. Returns parsed JSON. */
async function callUpstream(provider, canonicalReq, model, { signal } = {}) {
  const payload = buildUpstreamPayload(provider.adapter, canonicalReq, model);
  let resp;
  try {
    resp = await fetch(upstreamUrl(provider, model, false), {
      method: 'POST', headers: upstreamHeaders(provider),
      body: JSON.stringify(payload), signal,
    });
  } catch (e) {
    throw new UpstreamError(502, `Cannot reach provider "${provider.id}" at ${provider.baseUrl}: ${e.message}`);
  }
  const text = await resp.text();
  const data = safeJsonParse(text, null);
  if (!resp.ok) {
    throw new UpstreamError(resp.status >= 400 && resp.status < 600 ? resp.status : 502,
      extractErrorMessage(data, text || `Upstream returned ${resp.status}`), data);
  }
  if (!data) throw new UpstreamError(502, `Provider "${provider.id}" returned a non-JSON response`);
  return data;
}

/**
 * Streaming upstream call. Yields canonical deltas.
 * Throws UpstreamError before first yield if the upstream rejects.
 */
async function* streamUpstream(provider, canonicalReq, model, { signal } = {}) {
  const payload = buildUpstreamPayload(provider.adapter, canonicalReq, model);
  let resp;
  try {
    resp = await fetch(upstreamUrl(provider, model, true), {
      method: 'POST', headers: upstreamHeaders(provider),
      body: JSON.stringify(payload), signal,
    });
  } catch (e) {
    throw new UpstreamError(502, `Cannot reach provider "${provider.id}" at ${provider.baseUrl}: ${e.message}`);
  }
  if (!resp.ok || !resp.body) {
    const text = resp.body ? await resp.text().catch(() => '') : '';
    const data = safeJsonParse(text, null);
    throw new UpstreamError(resp.status >= 400 && resp.status < 600 ? resp.status : 502,
      extractErrorMessage(data, text || `Upstream returned ${resp.status}`), data);
  }
  const contentType = resp.headers.get('content-type') || '';
  if (!contentType.includes('text/event-stream')) {
    // Upstream ignored stream:true and sent plain JSON — replay it as deltas.
    const data = safeJsonParse(await resp.text(), null);
    if (!data) throw new UpstreamError(502, `Provider "${provider.id}" returned a non-JSON response`);
    const { parseUpstreamResponse } = require('./translate');
    const parsed = parseUpstreamResponse(provider.adapter, data, model);
    if (parsed.text) yield { type: 'text', text: parsed.text };
    let i = 0;
    for (const tc of parsed.toolCalls) {
      yield { type: 'tool', index: i++, id: tc.id, name: tc.name, argsDelta: tc.arguments };
    }
    yield { type: 'finish', finishReason: parsed.finishReason, usage: parsed.usage };
    return;
  }
  for await (const evt of parseSse(resp.body)) {
    if (evt.data === '[DONE]') break;
    const data = safeJsonParse(evt.data, null);
    if (!data) continue;
    for (const delta of parseStreamEvent(provider.adapter, evt.event, data)) {
      yield delta;
    }
  }
}

/** Minimal SSE parser over a web ReadableStream. Yields {event, data}. */
async function* parseSse(body) {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let buffer = '';
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      let idx;
      while ((idx = buffer.search(/\r?\n\r?\n/)) !== -1) {
        const raw = buffer.slice(0, idx);
        const sep = buffer.slice(idx).match(/^\r?\n\r?\n/)[0];
        buffer = buffer.slice(idx + sep.length);
        const evt = parseSseBlock(raw);
        if (evt) yield evt;
      }
    }
    buffer += decoder.decode();
    if (buffer.trim()) {
      const evt = parseSseBlock(buffer);
      if (evt) yield evt;
    }
  } finally {
    try { reader.releaseLock(); } catch { /* noop */ }
  }
}

function parseSseBlock(raw) {
  let event = null;
  const dataLines = [];
  for (const line of raw.split(/\r?\n/)) {
    if (!line || line.startsWith(':')) continue;
    if (line.startsWith('event:')) event = line.slice(6).trim();
    else if (line.startsWith('data:')) dataLines.push(line.slice(5).replace(/^ /, ''));
  }
  if (!dataLines.length) return null;
  return { event, data: dataLines.join('\n') };
}

/** GET {baseUrl}/models discovery (Gemini: GET {baseUrl}/models too). */
async function discoverModels(provider, timeoutMs = 15000) {
  const started = Date.now();
  const url = `${trimSlash(provider.baseUrl)}/models`;
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const resp = await fetch(url, { headers: upstreamHeaders(provider), signal: controller.signal });
    const text = await resp.text();
    const data = safeJsonParse(text, null);
    const latencyMs = Date.now() - started;
    if (!resp.ok) {
      return { ok: false, status: resp.status, latencyMs, models: [], error: extractErrorMessage(data, text || `HTTP ${resp.status}`) };
    }
    let models = [];
    if (data && Array.isArray(data.data)) models = data.data.map((m) => m.id || m.name).filter(Boolean);
    else if (data && Array.isArray(data.models)) {
      models = data.models.map((m) => String(m.name || m.id || '').replace(/^models\//, '')).filter(Boolean);
    } else if (Array.isArray(data)) models = data.map((m) => (typeof m === 'string' ? m : m.id || m.name)).filter(Boolean);
    return { ok: true, status: resp.status, latencyMs, models: [...new Set(models.map(String))] };
  } catch (e) {
    return {
      ok: false, status: 0, latencyMs: Date.now() - started, models: [],
      error: e.name === 'AbortError' ? `Timed out after ${timeoutMs}ms` : `Cannot reach ${url}: ${e.message}`,
    };
  } finally {
    clearTimeout(timer);
  }
}

module.exports = { upstreamUrl, upstreamHeaders, callUpstream, streamUpstream, discoverModels, UpstreamError };
