'use strict';
const http = require('http');
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');

const { loadConfig, saveConfig, normalizeProvider, configPath, gatewayHome, ADAPTERS } = require('./config');
const { PRESETS, getPreset } = require('./presets');
const { UsageStore } = require('./usage');
const { callUpstream, streamUpstream, discoverModels, UpstreamError } = require('./upstream');
const {
  parseClientRequest, parseUpstreamResponse, buildClientResponse,
  buildClientError, ClientStreamWriter,
} = require('./translate');
const { maskKey, isMaskedKey, estimateTokens, uid, timingSafeEqualStr, nowIso } = require('./util');

const pkg = require('../package.json');
const PUBLIC_DIR = path.join(__dirname, '..', 'public');
const MAX_BODY = 25 * 1024 * 1024;
const MIME = {
  '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8', '.json': 'application/json', '.svg': 'image/svg+xml',
  '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.webp': 'image/webp',
  '.ico': 'image/x-icon', '.woff': 'font/woff', '.woff2': 'font/woff2', '.txt': 'text/plain; charset=utf-8',
  '.map': 'application/json',
};

class HttpError extends Error {
  constructor(status, message) { super(message); this.status = status; }
}

function keyId(key) {
  return crypto.createHash('sha256').update(String(key)).digest('hex').slice(0, 12);
}
function publicProvider(p) {
  const masked = maskKey(p.apiKey);
  return { ...p, apiKey: masked, apiKeyMasked: masked, hasApiKey: !!p.apiKey, hasKey: !!p.apiKey };
}
function aggregateModels(cfg, enabledOnly) {
  const out = [];
  for (const p of cfg.providers) {
    if (enabledOnly && !p.enabled) continue;
    for (const m of p.models) {
      out.push({
        id: `${p.id}/${m}`, model: m,
        providerId: p.id, provider: p.id, providerName: p.name,
        adapter: p.adapter, enabled: p.enabled,
      });
    }
  }
  return out;
}

/** Resolve "provider/model" (or bare model) to { provider, model, displayModel }. */
function resolveRoute(cfg, requested) {
  const enabled = cfg.providers.filter((p) => p.enabled);
  if (!enabled.length) {
    throw new HttpError(503, 'No enabled provider is configured. Open the Urmate Local Gateway dashboard and add a provider first.');
  }
  const want = String(requested || cfg.defaultModel || '').trim();
  const byPrefix = (name) => {
    const slash = name.indexOf('/');
    if (slash <= 0) return null;
    const provider = enabled.find((p) => p.id === name.slice(0, slash));
    return provider ? { provider, model: name.slice(slash + 1) } : null;
  };
  let route = want ? byPrefix(want) : null;
  if (!route && want) {
    const owner = enabled.find((p) => p.models.includes(want));
    if (owner) route = { provider: owner, model: want };
  }
  if (!route && want) {
    const slash = want.indexOf('/');
    const disabled = slash > 0 && cfg.providers.find((p) => p.id === want.slice(0, slash) && !p.enabled);
    if (disabled) throw new HttpError(400, `Provider "${disabled.id}" is disabled. Enable it in the dashboard or pick another model.`);
  }
  if (!route) {
    // Fallback: default model's provider (or first enabled), requested model name as-is.
    const fallback = (cfg.defaultModel && byPrefix(cfg.defaultModel)) || null;
    const provider = fallback ? fallback.provider : enabled[0];
    const model = want || (fallback && fallback.model) || provider.models[0] || '';
    if (!model) throw new HttpError(400, `No model specified and provider "${provider.id}" has no models configured.`);
    route = { provider, model };
  }
  return { ...route, displayModel: `${route.provider.id}/${route.model}` };
}

function createGatewayServer() {
  let cfg = loadConfig();
  let cfgMtime = 0;
  try { cfgMtime = fs.statSync(configPath()).mtimeMs; } catch { /* fresh */ }
  const usage = new UsageStore();
  const startedAt = Date.now();
  usage.log('info', `Urmate Local Gateway v${pkg.version} started (config: ${configPath()})`);

  function reloadIfChanged() {
    try {
      const m = fs.statSync(configPath()).mtimeMs;
      if (m !== cfgMtime) { cfg = loadConfig(); cfgMtime = m; }
    } catch { /* keep in-memory config */ }
  }
  function persist() {
    cfg = saveConfig(cfg);
    try { cfgMtime = fs.statSync(configPath()).mtimeMs; } catch { /* noop */ }
  }

  function sendJson(res, status, obj) {
    const body = JSON.stringify(obj);
    res.writeHead(status, {
      'content-type': 'application/json; charset=utf-8',
      'content-length': Buffer.byteLength(body),
      'access-control-allow-origin': '*',
    });
    res.end(body);
  }
  function readBody(req) {
    return new Promise((resolve, reject) => {
      const chunks = []; let size = 0;
      req.on('data', (c) => {
        size += c.length;
        if (size > MAX_BODY) { reject(new HttpError(413, 'Request body too large')); req.destroy(); return; }
        chunks.push(c);
      });
      req.on('end', () => {
        const text = Buffer.concat(chunks).toString('utf8');
        if (!text.trim()) return resolve({});
        try { resolve(JSON.parse(text)); }
        catch { reject(new HttpError(400, 'Request body is not valid JSON')); }
      });
      req.on('error', reject);
    });
  }
  function checkAuth(req) {
    if (!cfg.apiKeys.length) return true;
    const auth = req.headers.authorization || '';
    const bearer = auth.startsWith('Bearer ') ? auth.slice(7).trim() : '';
    const presented = bearer || req.headers['x-api-key'] || '';
    return !!presented && cfg.apiKeys.some((k) => timingSafeEqualStr(k, presented));
  }

  async function handleCompletion(format, req, res, body) {
    const started = Date.now();
    let route = null;
    const canonical = parseClientRequest(format, body || {});
    const promptEstimate = estimateTokens(JSON.stringify(canonical.messages) + (canonical.system || ''));
    try {
      route = resolveRoute(cfg, canonical.model);
    } catch (e) {
      usage.record({
        clientFormat: format, provider: null, model: canonical.model || null,
        status: e.status || 500, latencyMs: Date.now() - started,
        promptTokens: promptEstimate, completionTokens: 0, totalTokens: promptEstimate,
        error: e.message, stream: canonical.stream,
      });
      return sendJson(res, e.status || 500, buildClientError(format, e.status || 500, e.message));
    }
    const { provider, model, displayModel } = route;
    const record = (status, usageObj, completionText, error) => {
      const promptTokens = (usageObj && usageObj.promptTokens) || promptEstimate;
      const completionTokens = (usageObj && usageObj.completionTokens) || estimateTokens(completionText || '');
      usage.record({
        clientFormat: format, provider: provider.id, model, displayModel,
        status, latencyMs: Date.now() - started,
        promptTokens, completionTokens,
        totalTokens: (usageObj && usageObj.totalTokens) || promptTokens + completionTokens,
        estimated: !usageObj, stream: canonical.stream,
        ...(error ? { error } : {}),
      });
    };

    if (!canonical.stream) {
      try {
        const data = await callUpstream(provider, canonical, model);
        const parsed = parseUpstreamResponse(provider.adapter, data, model);
        if (!parsed.usage) {
          parsed.usage = {
            promptTokens: promptEstimate,
            completionTokens: estimateTokens(parsed.text + JSON.stringify(parsed.toolCalls)),
            totalTokens: 0,
          };
          parsed.usage.totalTokens = parsed.usage.promptTokens + parsed.usage.completionTokens;
        }
        record(200, parsed.usage, parsed.text);
        return sendJson(res, 200, buildClientResponse(format, parsed, displayModel));
      } catch (e) {
        const status = e instanceof UpstreamError ? e.status : 502;
        record(status, null, '', e.message);
        return sendJson(res, status, buildClientError(format, status, e.message));
      }
    }

    // Streaming: peek the first delta so upstream errors still return JSON.
    const abort = new AbortController();
    req.on('close', () => abort.abort());
    const iterator = streamUpstream(provider, canonical, model, { signal: abort.signal })[Symbol.asyncIterator]();
    let first;
    try {
      first = await iterator.next();
    } catch (e) {
      const status = e instanceof UpstreamError ? e.status : 502;
      record(status, null, '', e.message);
      if (!res.headersSent) return sendJson(res, status, buildClientError(format, status, e.message));
      return res.end();
    }
    res.writeHead(200, {
      'content-type': 'text/event-stream; charset=utf-8',
      'cache-control': 'no-cache, no-transform',
      connection: 'keep-alive',
      'access-control-allow-origin': '*',
      'x-accel-buffering': 'no',
    });
    const writer = new ClientStreamWriter(format, res, displayModel);
    writer.start();
    let finishReason = null; let usageObj = null; let streamError = null;
    const handleDelta = (d) => {
      if (!d) return;
      if (d.type === 'usage' && d.usage) {
        usageObj = { ...(usageObj || {}), ...Object.fromEntries(Object.entries(d.usage).filter(([, v]) => v)) };
      } else if (d.type === 'finish') {
        finishReason = d.finishReason;
        if (d.usage) usageObj = { ...(usageObj || {}), ...d.usage };
      } else if (d.type === 'error') {
        streamError = d.message;
      } else {
        writer.delta(d);
      }
    };
    try {
      if (!first.done) handleDelta(first.value);
      for (;;) {
        const { done, value } = await iterator.next();
        if (done) break;
        handleDelta(value);
        if (streamError) break;
      }
    } catch (e) {
      if (!abort.signal.aborted) streamError = e.message;
    }
    if (streamError) {
      writer.error(streamError);
      record(502, usageObj, writer.text, streamError);
    } else {
      if (usageObj && !usageObj.totalTokens) {
        usageObj.totalTokens = (usageObj.promptTokens || 0) + (usageObj.completionTokens || 0);
      }
      writer.finish(finishReason, usageObj);
      record(200, usageObj, writer.text);
    }
    return res.end();
  }

  function providerFromBody(body, existing) {
    let input = { ...(body || {}) };
    if (input.presetId && getPreset(input.presetId)) {
      const preset = getPreset(input.presetId);
      input = {
        name: preset.name, adapter: preset.adapter, baseUrl: preset.baseUrl,
        models: preset.models, ...input,
      };
      if (!input.id) input.id = preset.id;
    }
    if (existing) {
      const merged = { ...existing, ...input, id: existing.id };
      if (!input.apiKey || isMaskedKey(input.apiKey)) merged.apiKey = existing.apiKey;
      if (input.clearApiKey) merged.apiKey = '';
      delete merged.clearApiKey; delete merged.apiKeyMasked; delete merged.hasApiKey;
      return normalizeProvider(merged, null);
    }
    return input;
  }

  async function handleAdmin(req, res, url, parts) {
    const method = req.method;
    const body = ['POST', 'PUT', 'PATCH', 'DELETE'].includes(method) ? await readBody(req) : {};
    const resource = parts[1]; // after 'api'

    if (resource === 'presets' && method === 'GET') return sendJson(res, 200, { presets: PRESETS });
    if (resource === 'status' && method === 'GET') return sendJson(res, 200, statusPayload());

    if (resource === 'providers') {
      if (method === 'GET' && parts.length === 2) {
        return sendJson(res, 200, { providers: cfg.providers.map(publicProvider), presets: PRESETS });
      }
      if (method === 'POST' && parts.length === 2) {
        const input = providerFromBody(body);
        if (input.id && cfg.providers.some((p) => p.id === input.id)) {
          throw new HttpError(409, `Provider id "${input.id}" already exists`);
        }
        const provider = normalizeProvider(input, new Set(cfg.providers.map((p) => p.id)));
        cfg.providers.push(provider);
        persist();
        usage.log('info', `Provider added: ${provider.id} (${provider.adapter} ${provider.baseUrl})`);
        return sendJson(res, 201, { provider: publicProvider(provider) });
      }
      // POST /api/providers/test — test an unsaved provider config
      if (method === 'POST' && parts[2] === 'test' && parts.length === 3) {
        const input = providerFromBody(body);
        const provider = normalizeProvider({ ...input, id: input.id || 'test' }, null);
        const result = await discoverModels(provider);
        return sendJson(res, 200, { ...result, providerId: provider.id });
      }
      const id = decodeURIComponent(parts[2] || '');
      const existing = cfg.providers.find((p) => p.id === id);
      if (method === 'GET' && parts.length === 3) {
        if (!existing) throw new HttpError(404, `Provider "${id}" not found`);
        return sendJson(res, 200, { provider: publicProvider(existing) });
      }
      if ((method === 'PUT' || method === 'PATCH') && (parts.length === 3 || (parts.length === 2 && body.id))) {
        const target = existing || cfg.providers.find((p) => p.id === body.id);
        if (!target) throw new HttpError(404, `Provider "${id || body.id}" not found`);
        const updated = providerFromBody(body, target);
        cfg.providers[cfg.providers.indexOf(target)] = updated;
        persist();
        return sendJson(res, 200, { provider: publicProvider(updated) });
      }
      if (method === 'DELETE' && parts.length === 3) {
        if (!existing) throw new HttpError(404, `Provider "${id}" not found`);
        cfg.providers = cfg.providers.filter((p) => p.id !== id);
        if (cfg.defaultModel.startsWith(`${id}/`)) cfg.defaultModel = '';
        persist();
        usage.log('info', `Provider removed: ${id}`);
        return sendJson(res, 200, { ok: true, deleted: id });
      }
      if (method === 'POST' && parts[3] === 'test') {
        if (!existing) throw new HttpError(404, `Provider "${id}" not found`);
        // Allow testing with an edited-but-unsaved key/baseUrl from the form.
        const probe = { ...existing };
        if (body.baseUrl) probe.baseUrl = body.baseUrl;
        if (body.adapter && ADAPTERS.includes(body.adapter)) probe.adapter = body.adapter;
        if (body.apiKey && !isMaskedKey(body.apiKey)) probe.apiKey = body.apiKey;
        const result = await discoverModels(probe);
        if (result.ok && (body.updateModels || body.saveModels) && result.models.length) {
          existing.models = result.models;
          persist();
        }
        usage.log(result.ok ? 'info' : 'error',
          `Provider test ${id}: ${result.ok ? `ok, ${result.models.length} models` : `failed (${result.error})`}`);
        return sendJson(res, 200, { ...result, providerId: id, provider: publicProvider(existing) });
      }
    }

    if (resource === 'models' && method === 'GET') {
      const models = aggregateModels(cfg, false);
      return sendJson(res, 200, { models, data: models });
    }

    if (resource === 'keys') {
      if (method === 'GET') {
        return sendJson(res, 200, {
          keys: cfg.apiKeys.map((k) => ({ id: keyId(k), masked: maskKey(k), preview: maskKey(k), prefix: maskKey(k) })),
          count: cfg.apiKeys.length, authEnabled: cfg.apiKeys.length > 0,
        });
      }
      if (method === 'POST') {
        const key = String(body.key || '').trim() || `ulg-${crypto.randomBytes(24).toString('hex')}`;
        if (cfg.apiKeys.includes(key)) throw new HttpError(409, 'That gateway key already exists');
        cfg.apiKeys.push(key);
        persist();
        usage.log('info', 'Gateway API key created');
        // Full key is returned exactly once, at creation time.
        return sendJson(res, 201, { key, id: keyId(key), masked: maskKey(key) });
      }
      if (method === 'DELETE') {
        const target = decodeURIComponent(parts[2] || '') || body.id || body.key || '';
        const before = cfg.apiKeys.length;
        cfg.apiKeys = cfg.apiKeys.filter((k) => k !== target && keyId(k) !== target && maskKey(k) !== target);
        if (cfg.apiKeys.length === before) throw new HttpError(404, 'Gateway key not found');
        persist();
        usage.log('info', 'Gateway API key deleted');
        return sendJson(res, 200, { ok: true, count: cfg.apiKeys.length });
      }
    }

    if (resource === 'usage' && method === 'GET') return sendJson(res, 200, usage.summary());
    if (resource === 'logs' && method === 'GET') {
      const limit = Math.min(parseInt(url.searchParams.get('limit') || '200', 10) || 200, 500);
      return sendJson(res, 200, { logs: [...usage.logs].reverse().slice(0, limit) });
    }
    if (resource === 'settings') {
      if (method === 'GET') return sendJson(res, 200, settingsPayload());
      if (method === 'PUT' || method === 'PATCH' || method === 'POST') {
        const incoming = body.settings && typeof body.settings === 'object' ? body.settings : body;
        const { defaultModel, ...rest } = incoming;
        cfg.settings = { ...cfg.settings, ...rest };
        if (defaultModel !== undefined) cfg.defaultModel = String(defaultModel || '');
        if (body.defaultModel !== undefined && incoming !== body) cfg.defaultModel = String(body.defaultModel || '');
        persist();
        return sendJson(res, 200, settingsPayload());
      }
    }
    throw new HttpError(404, `Unknown admin endpoint: ${method} /${parts.join('/')}`);
  }

  function settingsPayload() {
    return {
      settings: {
        ...cfg.settings, defaultModel: cfg.defaultModel,
        host: process.env.HOST || cfg.settings.host || '127.0.0.1',
        port: Number(process.env.PORT || cfg.settings.port || 10100),
      },
      defaultModel: cfg.defaultModel,
      host: process.env.HOST || cfg.settings.host || '127.0.0.1',
      port: Number(process.env.PORT || cfg.settings.port || 10100),
      configPath: configPath(), gatewayHome: gatewayHome(),
      authEnabled: cfg.apiKeys.length > 0,
      providerCount: cfg.providers.length,
    };
  }
  function statusPayload() {
    return {
      ok: true, name: 'Urmate Local Gateway', version: pkg.version,
      owner: 'Gaurav Kumar Yadav', website: 'https://urmate.tech',
      uptimeSeconds: Math.floor((Date.now() - startedAt) / 1000),
      providers: cfg.providers.length,
      enabledProviders: cfg.providers.filter((p) => p.enabled).length,
      models: aggregateModels(cfg, true).length,
      defaultModel: cfg.defaultModel,
      authEnabled: cfg.apiKeys.length > 0,
      time: nowIso(),
    };
  }

  function serveStatic(req, res, url) {
    let pathname = decodeURIComponent(url.pathname);
    if (pathname === '/') pathname = '/index.html';
    const filePath = path.normalize(path.join(PUBLIC_DIR, pathname));
    if (!filePath.startsWith(PUBLIC_DIR)) return sendJson(res, 403, { error: { message: 'Forbidden' } });
    fs.readFile(filePath, (err, data) => {
      if (err) {
        // SPA fallback for extension-less paths when a dashboard exists.
        if (!path.extname(pathname)) {
          return fs.readFile(path.join(PUBLIC_DIR, 'index.html'), (err2, index) => {
            if (err2) return sendPlaceholder(res);
            res.writeHead(200, { 'content-type': MIME['.html'], 'cache-control': 'no-cache' });
            res.end(index);
          });
        }
        return sendJson(res, 404, { error: { message: 'Not found' } });
      }
      res.writeHead(200, {
        'content-type': MIME[path.extname(filePath).toLowerCase()] || 'application/octet-stream',
        'cache-control': path.extname(filePath) === '.html' ? 'no-cache' : 'public, max-age=3600',
      });
      res.end(req.method === 'HEAD' ? undefined : data);
    });
  }
  function sendPlaceholder(res) {
    const html = `<!doctype html><html><head><meta charset="utf-8"><title>Urmate Local Gateway</title></head>
<body style="font-family:system-ui;margin:3rem auto;max-width:640px;padding:0 1rem">
<h1>Urmate Local Gateway</h1>
<p>The gateway API is running. The dashboard assets (<code>public/</code>) are not present yet.</p>
<ul><li><a href="/healthz">/healthz</a></li><li><a href="/v1/models">/v1/models</a></li>
<li><a href="/api/providers">/api/providers</a></li><li><a href="/api/presets">/api/presets</a></li></ul>
<p>By Gaurav Kumar Yadav &middot; urmate.tech</p></body></html>`;
    res.writeHead(200, { 'content-type': MIME['.html'] });
    res.end(html);
  }

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const parts = url.pathname.split('/').filter(Boolean);
    try {
      if (req.method === 'OPTIONS') {
        res.writeHead(204, {
          'access-control-allow-origin': '*',
          'access-control-allow-methods': 'GET,POST,PUT,PATCH,DELETE,OPTIONS',
          'access-control-allow-headers': 'authorization,content-type,x-api-key,anthropic-version,anthropic-beta',
          'access-control-max-age': '86400',
        });
        return res.end();
      }
      reloadIfChanged();

      if (url.pathname === '/healthz' || url.pathname === '/health') {
        return sendJson(res, 200, statusPayload());
      }

      if (parts[0] === 'v1') {
        if (!checkAuth(req)) {
          const format = parts[1] === 'messages' ? 'anthropic' : parts[1] === 'responses' ? 'responses' : 'chat';
          return sendJson(res, 401, buildClientError(format, 401,
            'Invalid or missing gateway API key. Send it as "Authorization: Bearer <key>" or "x-api-key: <key>".'));
        }
        if (req.method === 'GET' && parts[1] === 'models' && parts.length === 2) {
          const data = aggregateModels(cfg, true).map((m) => ({
            id: m.id, object: 'model', created: Math.floor(startedAt / 1000),
            owned_by: m.providerId, provider: m.providerId, model: m.model, adapter: m.adapter,
          }));
          return sendJson(res, 200, { object: 'list', data });
        }
        if (req.method === 'GET' && parts[1] === 'models' && parts.length > 2) {
          const id = decodeURIComponent(parts.slice(2).join('/'));
          const found = aggregateModels(cfg, true).find((m) => m.id === id);
          if (!found) return sendJson(res, 404, buildClientError('chat', 404, `Model "${id}" not found`));
          return sendJson(res, 200, { id: found.id, object: 'model', created: Math.floor(startedAt / 1000), owned_by: found.providerId });
        }
        if (req.method === 'POST' && parts[1] === 'chat' && parts[2] === 'completions') {
          return await handleCompletion('chat', req, res, await readBody(req));
        }
        if (req.method === 'POST' && parts[1] === 'responses') {
          return await handleCompletion('responses', req, res, await readBody(req));
        }
        if (req.method === 'POST' && parts[1] === 'messages') {
          return await handleCompletion('anthropic', req, res, await readBody(req));
        }
        return sendJson(res, 404, buildClientError('chat', 404, `Unknown endpoint: ${req.method} ${url.pathname}`));
      }

      if (parts[0] === 'api') return await handleAdmin(req, res, url, parts);

      if (req.method === 'GET' || req.method === 'HEAD') return serveStatic(req, res, url);
      return sendJson(res, 404, { error: { message: `Unknown endpoint: ${req.method} ${url.pathname}` } });
    } catch (e) {
      const status = e instanceof HttpError ? e.status : 500;
      if (status >= 500) usage.log('error', `${req.method} ${url.pathname} -> ${e.stack || e.message}`);
      if (!res.headersSent) return sendJson(res, status, { error: { message: e.message, type: 'api_error', code: status } });
      return res.end();
    }
  });

  server.gateway = { usage, getConfig: () => cfg };
  return server;
}

function startServer(options = {}) {
  const cfg = loadConfig();
  const host = options.host || process.env.HOST || cfg.settings.host || '127.0.0.1';
  const port = Number(options.port || process.env.PORT || cfg.settings.port || 10100);
  const server = createGatewayServer();
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, host, () => {
      const displayHost = host === '0.0.0.0' || host === '::' ? '127.0.0.1' : host;
      console.log(`Urmate Local Gateway v${pkg.version} — by Gaurav Kumar Yadav (urmate.tech)`);
      console.log(`  Dashboard : http://${displayHost}:${port}/`);
      console.log(`  API base  : http://${displayHost}:${port}/v1`);
      console.log(`  Config    : ${configPath()}`);
      console.log(`  Providers : ${cfg.providers.filter((p) => p.enabled).length} enabled / ${cfg.providers.length} total`);
      if (!cfg.apiKeys.length) console.log('  Auth      : off (no gateway keys set — local use only)');
      resolve({ server, host, port, url: `http://${displayHost}:${port}/` });
    });
  });
}

module.exports = { createGatewayServer, startServer, resolveRoute, aggregateModels };
