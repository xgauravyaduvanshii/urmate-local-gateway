// Same-origin API client for Urmate Local Gateway.
// Every read falls back to labelled demo data when the API is unreachable,
// so the UI always renders. Mutations throw in live mode; in demo mode the
// caller applies them locally.
import { demoProviders, demoPresets, demoOverview, demoKeys, demoLogs, demoSettings } from './demo.js';

export const state = { demo: false };

async function req(path, opts = {}) {
  const res = await fetch(path, {
    headers: { 'content-type': 'application/json', ...(opts.headers || {}) },
    ...opts
  });
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch { /* non-JSON */ }
  if (!res.ok) {
    const msg = data?.error?.message || data?.message || `HTTP ${res.status}`;
    const e = new Error(msg); e.status = res.status; throw e;
  }
  return data;
}
const get = (p) => req(p);
const send = (method, p, body) => req(p, { method, body: body === undefined ? undefined : JSON.stringify(body) });

// ---- Dashboard auto-key ----------------------------------------------------
// Chat/Playground, Testing and the model list call the data plane (/v1/*).
// When gateway API keys are configured those calls used to 401 because the
// dashboard had no key to send. The gateway now auto-provisions a
// loopback-only dashboard key: GET /api/dashboard-key hands it out only to
// provably-local requests, and it is accepted only on loopback, so the user
// never pastes a key into their own dashboard and external clients still
// need a real gateway key. Cached in memory only (never localStorage);
// refetched once on a 401 in case the gateway rotated it.
let dashboardKeyPromise = null;
export function dashboardKey() {
  if (!dashboardKeyPromise) {
    dashboardKeyPromise = (async () => {
      try {
        const res = await fetch('/api/dashboard-key', { headers: { accept: 'application/json' } });
        if (!res.ok) return null;
        const d = await res.json().catch(() => null);
        return d?.key || null;
      } catch { return null; }
    })();
    // Don't cache a failure for the whole session (gateway may start later).
    dashboardKeyPromise.then((k) => { if (!k) dashboardKeyPromise = null; });
  }
  return dashboardKeyPromise;
}
const dashboardHeaders = (key) => (key
  ? { authorization: `Bearer ${key}`, 'x-ulg-dashboard-key': key }
  : {});
/**
 * fetch() for data-plane (/v1/*) calls with the dashboard auto-key attached.
 * `explicitKey` (a user-supplied gateway key) wins over the auto-key.
 * Retries exactly once on 401 with a freshly fetched auto-key.
 */
export async function gatewayFetch(path, opts = {}, explicitKey = '') {
  const attempt = async (key) => fetch(path, {
    ...opts,
    headers: {
      'content-type': 'application/json',
      ...(explicitKey ? { authorization: `Bearer ${explicitKey}` } : dashboardHeaders(key)),
      ...(opts.headers || {})
    }
  });
  let res = await attempt(explicitKey ? null : await dashboardKey());
  if (res.status === 401 && !explicitKey) {
    dashboardKeyPromise = null;
    const fresh = await dashboardKey();
    if (fresh) { await res.text().catch(() => ''); res = await attempt(fresh); }
  }
  return res;
}

export const fmt = (n) => (n == null || isNaN(n) ? '—' : Number(n).toLocaleString('en-US'));
export const compact = (n) => {
  if (n == null || isNaN(n)) return '—';
  if (Math.abs(n) >= 1e6) return (n / 1e6).toFixed(2).replace(/\.?0+$/, '') + 'M';
  if (Math.abs(n) >= 1e3) return (n / 1e3).toFixed(1).replace(/\.0$/, '') + 'k';
  return String(n);
};
export const ago = (ts) => {
  if (!ts) return '';
  const s = Math.max(0, (Date.now() - new Date(ts).getTime()) / 1000);
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ago`;
  return `${Math.floor(s / 86400)}d ago`;
};
export async function copyText(t) {
  try { await navigator.clipboard.writeText(t); return true; }
  catch {
    const ta = document.createElement('textarea');
    ta.value = t; document.body.appendChild(ta); ta.select();
    let ok = false; try { ok = document.execCommand('copy'); } catch { /* noop */ }
    ta.remove(); return ok;
  }
}

function normalizeOverview(raw, status, usage) {
  const u = usage || raw || {};
  const totals = u.totals || u;
  const byModel = u.byModel || {};
  const topModels = (u.topModels || Object.entries(byModel)
    .map(([id, v]) => ({ id, requests: v.requests || 0, totalTokens: v.totalTokens || 0 }))
    .sort((a, b) => b.requests - a.requests).slice(0, 6));
  const requests = totals.requests ?? u.requests ?? 0;
  const errors = totals.errors ?? u.errors ?? 0;
  return {
    requests, errors,
    totalTokens: totals.totalTokens ?? u.totalTokens ?? 0,
    promptTokens: totals.promptTokens ?? u.promptTokens ?? 0,
    completionTokens: totals.completionTokens ?? u.completionTokens ?? 0,
    avgLatencyMs: totals.avgLatencyMs ?? u.avgLatencyMs ?? 0,
    successRate: requests ? Math.round(((requests - errors) / requests) * 1000) / 10 : 100,
    uptimeSeconds: status?.uptimeSeconds ?? u.uptimeSeconds ?? null,
    version: status?.version || u.version || '',
    series: (u.series || []).map((d) => ({
      label: d.label || (d.date ? d.date.slice(5) : ''),
      requests: d.requests || 0, totalTokens: d.totalTokens || 0
    })),
    topModels,
    recent: (u.recent || u.entries || []).slice(0, 8).map((e) => ({
      ts: e.ts, method: e.method || 'POST',
      path: e.path || (e.clientFormat === 'anthropic' ? '/v1/messages' : e.clientFormat === 'responses' ? '/v1/responses' : '/v1/chat/completions'),
      model: e.displayModel || e.model || null, status: e.status ?? 200, latencyMs: e.latencyMs
    }))
  };
}

export async function loadAll() {
  try {
    const [providersRes, modelsRes, keysRes, logsRes, settingsRes, presetsRes] = await Promise.all([
      get('/api/providers'), get('/api/models'), get('/api/keys'),
      get('/api/logs?limit=200'), get('/api/settings'), get('/api/presets').catch(() => null)
    ]);
    // Overview: prefer /api/overview, else compose /api/status + /api/usage.
    let overview;
    try { overview = normalizeOverview(await get('/api/overview')); }
    catch {
      const [status, usage] = await Promise.all([
        get('/api/status').catch(() => null), get('/api/usage').catch(() => null)
      ]);
      overview = normalizeOverview(null, status, usage);
    }
    let bridges = null;
    try { bridges = await get('/api/bridges'); } catch { bridges = null; }
    state.demo = false;
    return {
      demo: false, overview, bridges,
      providers: providersRes.providers || [],
      presets: presetsRes?.presets || providersRes.presets || [],
      models: modelsRes.models || modelsRes.data || [],
      keys: keysRes.keys || [], authEnabled: !!keysRes.authEnabled,
      logs: logsRes.logs || [],
      settings: settingsRes
    };
  } catch {
    state.demo = true;
    return {
      demo: true, overview: demoOverview, bridges: null,
      providers: structuredClone(demoProviders),
      presets: structuredClone(demoPresets),
      models: demoProviders.flatMap((p) => p.models.map((m) => ({
        id: `${p.id}/${m}`, model: m, providerId: p.id, providerName: p.name, adapter: p.adapter, enabled: p.enabled
      }))),
      keys: structuredClone(demoKeys), authEnabled: true,
      logs: structuredClone(demoLogs), settings: structuredClone(demoSettings)
    };
  }
}

export const api = {
  createProvider: (body) => send('POST', '/api/providers', body),
  updateProvider: (id, body) => send('PUT', `/api/providers/${encodeURIComponent(id)}`, body),
  deleteProvider: (id) => send('DELETE', `/api/providers/${encodeURIComponent(id)}`),
  testProvider: (id, body = {}) => send('POST', `/api/providers/${encodeURIComponent(id)}/test`, body),
  testUnsaved: (body) => send('POST', '/api/providers/test', body),
  createKey: (body = {}) => send('POST', '/api/keys', body),
  deleteKey: (id) => send('DELETE', `/api/keys/${encodeURIComponent(id)}`),
  saveSettings: (body) => send('PUT', '/api/settings', body),
  logs: () => get('/api/logs?limit=200')
};

// ---- Management endpoints (newer pages) -----------------------------------
// Each read tries the real endpoint and falls back to labelled demo data, so
// pages render before/without the backend route. Mutations try the API and
// report `demo: true` when the caller should apply the change locally.
export async function loadEndpoint(path, fallback) {
  try {
    const data = await get(path);
    if (data == null) throw new Error('empty response');
    return { data, demo: false };
  } catch {
    return { data: structuredClone(fallback), demo: true };
  }
}
/** Unwrap list payloads: array | {items|combos|sessions|...: []} -> [] */
export const asList = (data, ...keys) => {
  if (Array.isArray(data)) return data;
  for (const k of [...keys, 'items', 'data', 'results']) if (Array.isArray(data?.[k])) return data[k];
  return [];
};
export async function mutate(path, method = 'POST', body) {
  try { return { data: await send(method, path, body), demo: false }; }
  catch (e) { return { data: null, demo: true, error: e }; }
}
export function download(name, text, type = 'application/json') {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const a = document.createElement('a');
  a.href = url; a.download = name; a.click();
  setTimeout(() => URL.revokeObjectURL(url), 4000);
}
Object.assign(api, {
  combos: () => get('/api/combos'),
  usage: (range) => get(`/api/usage${range ? `?range=${range}` : ''}`),
  quota: () => get('/api/quota'),
  pricing: () => get('/api/pricing'),
  connections: () => get('/api/connections'),
  integrations: () => get('/api/integrations'),
  sessions: () => get('/api/sessions'),
  storage: () => get('/api/storage'),
  startup: () => get('/api/startup'),
  profiles: () => get('/api/profiles'),
  compatibility: () => get('/api/compatibility'),
  advanced: () => get('/api/advanced'),
  advisor: () => get('/api/advisor'),
  telemetry: () => get('/api/telemetry'),
  plugins: () => get('/api/plugins'),
  lab: () => get('/api/lab'),
  memory: () => get('/api/system/memory'),
  raw: (method, path, body) => send(method, path, body)
});

/** Model ids from the OpenAI-compatible /v1/models endpoint. Throws on HTTP error. */
export async function listGatewayModels() {
  const res = await gatewayFetch('/v1/models', { method: 'GET' });
  const d = await res.json().catch(() => null);
  if (!res.ok) throw new Error(d?.error?.message || `HTTP ${res.status}`);
  return (d?.data || d?.models || []).map((m) => (typeof m === 'string' ? m : m.id)).filter(Boolean);
}

/**
 * Ping one model with a tiny non-streaming completion (max_tokens: 1).
 * Resolves { ok, latencyMs, error? } — never throws, so test tables can
 * record failures as rows. Aborts after `timeoutMs` (default 30s).
 */
export async function pingModel(model, timeoutMs = 30000) {
  const started = performance.now();
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), timeoutMs);
  try {
    const res = await gatewayFetch('/v1/chat/completions', {
      method: 'POST', signal: ctl.signal,
      body: JSON.stringify({ model, messages: [{ role: 'user', content: 'ping' }], max_tokens: 1, stream: false })
    });
    const latencyMs = Math.round(performance.now() - started);
    if (!res.ok) {
      let msg = `HTTP ${res.status}`;
      try { const d = await res.json(); msg = d?.error?.message || msg; } catch { /* noop */ }
      return { ok: false, latencyMs, error: msg };
    }
    await res.text().catch(() => '');
    return { ok: true, latencyMs };
  } catch (e) {
    return {
      ok: false, latencyMs: Math.round(performance.now() - started),
      error: e.name === 'AbortError' ? `Timeout after ${Math.round(timeoutMs / 1000)}s` : e.message,
      timeout: e.name === 'AbortError'
    };
  } finally { clearTimeout(timer); }
}

/**
 * Stream a chat completion (SSE). Callbacks, all optional:
 * onToken(text) per content delta, onReasoning(text) per reasoning delta,
 * onToolCall({index,id,name,argsDelta}) per tool-call fragment (argsDelta is
 * the raw JSON fragment to append), onUsage(usage) if the gateway sends it.
 * Throws on HTTP error.
 */
export async function streamChat({ model, messages, temperature, topP, maxTokens, apiKey, signal, onToken, onReasoning, onToolCall, onUsage }) {
  const res = await gatewayFetch('/v1/chat/completions', {
    method: 'POST', signal,
    body: JSON.stringify({
      model, messages, temperature, stream: true,
      ...(topP != null ? { top_p: topP } : {}),
      ...(maxTokens ? { max_tokens: maxTokens } : {})
    })
  }, apiKey || '');
  if (!res.ok) {
    let msg = `HTTP ${res.status}`;
    try { const d = await res.json(); msg = d?.error?.message || msg; } catch { /* noop */ }
    throw new Error(msg);
  }
  const reader = res.body.getReader();
  const dec = new TextDecoder();
  let buf = '';
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    buf += dec.decode(value, { stream: true });
    const lines = buf.split('\n'); buf = lines.pop();
    for (const line of lines) {
      const t = line.trim();
      if (!t.startsWith('data:')) continue;
      const payload = t.slice(5).trim();
      if (payload === '[DONE]') return;
      try {
        const j = JSON.parse(payload);
        if (j.error?.message) throw new Error(j.error.message);
        const delta = j.choices?.[0]?.delta || {};
        const rawContent = delta.content ?? j.choices?.[0]?.text ?? '';
        // Content may be a plain string (usual) or OpenAI-style parts
        // ([{type:'text',text},{type:'image_url',image_url:{url}}]) when a
        // model returns media. Flatten parts to text + markdown images so
        // existing onToken(string) callers keep working unchanged.
        let text = '';
        if (typeof rawContent === 'string') text = rawContent;
        else if (Array.isArray(rawContent)) {
          text = rawContent.map((p) => {
            if (typeof p === 'string') return p;
            if (p?.type === 'text') return p.text || '';
            const url = p?.image_url?.url || (p?.type === 'image_url' ? p.url : '');
            if (url) return `\n\n![generated image](${url})\n\n`;
            return '';
          }).join('');
        }
        if (text) onToken?.(text);
        const reasoning = delta.reasoning_content || delta.reasoning || '';
        if (reasoning) onReasoning?.(reasoning);
        for (const tc of delta.tool_calls || []) {
          onToolCall?.({
            index: tc.index ?? 0, id: tc.id || '',
            name: tc.function?.name || '', argsDelta: tc.function?.arguments || ''
          });
        }
        if (j.usage) onUsage?.(j.usage);
      } catch (e) { if (e instanceof SyntaxError) continue; throw e; }
    }
  }
}

// ---- MuseAI media (built-in sidecar) --------------------------------------
// Payload/response shapes mirror dashboard/src/pages/MuseAI.svelte exactly:
//   POST /api/museai/image  { prompt }            -> { data: [{ url | b64_json }] }
//   POST /api/museai/video  { prompt }            -> { data: [...] } | { id }
//   GET  /api/museai/video/:id                    -> { status, data: [{ url | b64_json }], error? }
//   POST /api/museai/tts    { input, voice? }     -> audio bytes (blob)
//   GET  /api/museai/status                       -> { running, cookieConfigured, voiceId, ... }
// Chat attachments need no helper: streamChat passes `messages` through, so
// OpenAI content parts work as-is, e.g.
//   { role: 'user', content: [{ type: 'text', text },
//                             { type: 'image_url', image_url: { url: 'data:image/png;base64,…' } }] }

/** MuseAI sidecar status. Throws on HTTP/network error. */
export async function museaiStatus() {
  return get('/api/museai/status');
}

/** { url | b64_json } media item -> playable src (URL or data URI), else null. */
export function museaiMediaSrc(item, kind) {
  if (!item) return null;
  if (item.url) return item.url;
  if (item.b64_json) {
    const mime = kind === 'video' ? 'video/mp4' : kind === 'audio' ? 'audio/mpeg' : 'image/png';
    return `data:${mime};base64,${item.b64_json}`;
  }
  return null;
}

/** Generate an image. Resolves a playable src string. Throws on failure. */
export async function museaiImage(prompt, { signal } = {}) {
  const r = await req('/api/museai/image', { method: 'POST', signal, body: JSON.stringify({ prompt }) });
  const src = museaiMediaSrc(r?.data?.[0], 'image');
  if (!src) throw new Error('Image finished but no image data was returned');
  return src;
}

/**
 * Generate a video: submit, then poll every `pollMs` (default 4s, up to
 * `maxPolls` = 90, same as MuseAI.svelte). onStatus(text) reports progress.
 * Resolves a playable src string. Throws on failure/timeout/abort.
 */
export async function museaiVideo(prompt, { signal, onStatus, pollMs = 4000, maxPolls = 90 } = {}) {
  const job = await req('/api/museai/video', { method: 'POST', signal, body: JSON.stringify({ prompt }) });
  const immediate = museaiMediaSrc(job?.data?.[0], 'video');
  if (immediate) return immediate;
  const id = job?.id;
  if (!id) throw new Error('Video job returned no id');
  for (let i = 0; i < maxPolls; i++) {
    onStatus?.(`Generating video… (${Math.round(((i + 1) * pollMs) / 1000)}s)`);
    await new Promise((resolve, reject) => {
      const t = setTimeout(resolve, pollMs);
      signal?.addEventListener('abort', () => {
        clearTimeout(t);
        reject(Object.assign(new Error('Aborted'), { name: 'AbortError' }));
      }, { once: true });
    });
    const poll = await req(`/api/museai/video/${encodeURIComponent(id)}`, { signal });
    const src = museaiMediaSrc(poll?.data?.[0], 'video');
    if (poll?.status === 'completed' || src) {
      if (!src) throw new Error('Video finished but no video data was returned');
      return src;
    }
    if (poll?.status === 'failed') throw new Error(poll.error?.message || 'Video generation failed');
  }
  throw new Error('Video is still generating — try again in a minute');
}

/**
 * Text-to-speech. `voice` is a MuseAI voiceId (optional; the sidecar default
 * is used when omitted). Resolves an audio Blob. Throws on failure.
 */
export async function museaiTts(text, { voice, signal } = {}) {
  const res = await fetch('/api/museai/tts', {
    method: 'POST', signal,
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ input: text, ...(voice ? { voice } : {}) })
  });
  if (!res.ok) {
    let msg = `TTS failed (HTTP ${res.status})`;
    try { const b = await res.json(); msg = b?.error?.message || b?.error || msg; } catch { /* non-JSON */ }
    const e = new Error(msg); e.status = res.status; throw e;
  }
  const blob = await res.blob();
  if (!blob.size) throw new Error('TTS finished but no audio data was returned');
  return blob;
}
