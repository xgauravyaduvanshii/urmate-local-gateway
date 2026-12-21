'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { slugify, trimSlash } = require('./util');

const ADAPTERS = ['openai-chat', 'anthropic', 'responses', 'gemini'];

function gatewayHome() {
  return process.env.URMATE_GATEWAY_HOME
    ? path.resolve(process.env.URMATE_GATEWAY_HOME)
    : path.join(os.homedir(), '.urmate-gateway');
}
function configPath() { return path.join(gatewayHome(), 'config.json'); }
function usagePath() { return path.join(gatewayHome(), 'usage.json'); }

function defaultConfig() {
  return {
    providers: [],
    apiKeys: [],
    defaultModel: '',
    settings: { host: '127.0.0.1', port: 10100, logLevel: 'info' },
  };
}

function normalizeModels(models) {
  if (!Array.isArray(models)) return [];
  const out = [];
  for (const m of models) {
    const id = typeof m === 'string' ? m : (m && (m.id || m.name));
    if (id && !out.includes(String(id))) out.push(String(id));
  }
  return out;
}

function normalizeProvider(p, existingIds) {
  if (!p || typeof p !== 'object') throw new Error('provider must be an object');
  const name = String(p.name || p.id || 'Provider').trim();
  let id = slugify(p.id || name);
  if (existingIds) {
    let base = id, n = 2;
    while (existingIds.has(id)) id = `${base}-${n++}`;
  }
  const adapter = ADAPTERS.includes(p.adapter) ? p.adapter : 'openai-chat';
  const baseUrl = trimSlash(String(p.baseUrl || p.base_url || '').trim());
  if (!baseUrl) throw new Error(`provider "${name}" needs a baseUrl`);
  try { new URL(baseUrl); } catch { throw new Error(`provider "${name}" has an invalid baseUrl: ${baseUrl}`); }
  return {
    id,
    name,
    adapter,
    baseUrl,
    apiKey: p.apiKey ? String(p.apiKey) : '',
    models: normalizeModels(p.models),
    enabled: p.enabled !== false,
    ...(p.presetId ? { presetId: String(p.presetId) } : {}),
    ...(p.headers && typeof p.headers === 'object' ? { headers: p.headers } : {}),
  };
}

function normalizeConfig(raw) {
  const cfg = defaultConfig();
  if (!raw || typeof raw !== 'object') return cfg;
  const ids = new Set();
  cfg.providers = [];
  for (const p of Array.isArray(raw.providers) ? raw.providers : []) {
    try {
      const np = normalizeProvider(p, ids);
      ids.add(np.id);
      cfg.providers.push(np);
    } catch { /* skip malformed provider entries on load */ }
  }
  // apiKeys: array of strings (also tolerate {key} objects)
  cfg.apiKeys = (Array.isArray(raw.apiKeys) ? raw.apiKeys : [])
    .map((k) => (typeof k === 'string' ? k : k && k.key))
    .filter(Boolean).map(String);
  cfg.defaultModel = raw.defaultModel ? String(raw.defaultModel) : '';
  if (raw.settings && typeof raw.settings === 'object') {
    cfg.settings = { ...cfg.settings, ...raw.settings };
  }
  return cfg;
}

function ensureHome() { fs.mkdirSync(gatewayHome(), { recursive: true }); }

function loadConfig() {
  ensureHome();
  const file = configPath();
  if (!fs.existsSync(file)) {
    const cfg = defaultConfig();
    saveConfig(cfg);
    return cfg;
  }
  const raw = fs.readFileSync(file, 'utf8');
  try {
    return normalizeConfig(JSON.parse(raw));
  } catch (e) {
    throw new Error(`Failed to parse ${file}: ${e.message}`);
  }
}

function saveConfig(cfg) {
  ensureHome();
  const file = configPath();
  const tmp = `${file}.tmp-${process.pid}`;
  fs.writeFileSync(tmp, JSON.stringify(normalizeConfig(cfg), null, 2) + '\n', { mode: 0o600 });
  fs.renameSync(tmp, file);
  try { fs.chmodSync(file, 0o600); } catch { /* best effort */ }
  return normalizeConfig(cfg);
}

function initConfig(force = false) {
  ensureHome();
  const file = configPath();
  if (fs.existsSync(file) && !force) return { path: file, created: false, config: loadConfig() };
  const cfg = saveConfig(defaultConfig());
  return { path: file, created: true, config: cfg };
}

module.exports = {
  ADAPTERS, gatewayHome, configPath, usagePath,
  defaultConfig, normalizeConfig, normalizeProvider, normalizeModels,
  loadConfig, saveConfig, initConfig,
};
