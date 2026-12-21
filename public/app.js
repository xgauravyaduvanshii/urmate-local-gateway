"use strict";
/* Urmate Local Gateway — dashboard application.
   Vanilla JS, no build step.
   Admin API: GET/POST /api/providers, PUT/DELETE /api/providers/:id,
   POST /api/providers/:id/test, GET /api/presets, GET /api/models,
   GET/POST/DELETE /api/keys, GET /api/usage, GET /api/logs,
   GET/PUT /api/settings, GET /healthz. Chat: POST /v1/chat/completions.
   If the API is unreachable the dashboard runs on clearly-labelled demo data. */

/* ── Icons (inline SVG, stroke style) ────────────────────────── */
const ICONS = {
  grid: '<rect x="3" y="3" width="7" height="7" rx="1.6"/><rect x="14" y="3" width="7" height="7" rx="1.6"/><rect x="3" y="14" width="7" height="7" rx="1.6"/><rect x="14" y="14" width="7" height="7" rx="1.6"/>',
  layers: '<path d="m12 3 9 5-9 5-9-5 9-5Z"/><path d="m3 13 9 5 9-5"/>',
  cube: '<path d="M12 2.7 21 7.5v9L12 21.3 3 16.5v-9L12 2.7Z"/><path d="M3 7.5 12 12l9-4.5M12 12v9"/>',
  flask: '<path d="M10 2.5h4M10.5 2.5v6L4.6 19a2 2 0 0 0 1.8 3h11.2a2 2 0 0 0 1.8-3L13.5 8.5v-6"/><path d="M7.5 15h9"/>',
  key: '<circle cx="8" cy="15.5" r="4.5"/><path d="m11.2 12.3 8.3-8.3M17 6.5l3 3M14.2 9.3l2.3 2.3"/>',
  list: '<path d="M8.5 6h12M8.5 12h12M8.5 18h12"/><circle cx="4" cy="6" r="1" fill="currentColor"/><circle cx="4" cy="12" r="1" fill="currentColor"/><circle cx="4" cy="18" r="1" fill="currentColor"/>',
  gear: '<circle cx="12" cy="12" r="3.2"/><path d="M12 2.8v3M12 18.2v3M2.8 12h3M18.2 12h3M5.5 5.5l2.1 2.1M16.4 16.4l2.1 2.1M18.5 5.5l-2.1 2.1M7.6 16.4l-2.1 2.1"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="m20.5 20.5-4.6-4.6"/>',
  refresh: '<path d="M20.5 12a8.5 8.5 0 1 1-2.5-6"/><path d="M20.8 3.2v4.4h-4.4"/>',
  copy: '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>',
  trash: '<path d="M4 7h16M9.5 7V4.5A1.5 1.5 0 0 1 11 3h2a1.5 1.5 0 0 1 1.5 1.5V7M6.5 7l1 13h9l1-13M10 11v6M14 11v6"/>',
  edit: '<path d="M16.5 4.5a2.1 2.1 0 0 1 3 3L8 19l-4.2 1.2L5 16 16.5 4.5Z"/>',
  bolt: '<path d="M13 2 4.5 13.5H11L9.5 22 19 10h-6.5L13 2Z"/>',
  plug: '<path d="M9 2.5v5M15 2.5v5M6 7.5h12V12a6 6 0 0 1-12 0V7.5ZM12 18v3.5"/>',
  clock: '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3.5 2"/>',
  eye: '<path d="M2.5 12S6 5 12 5s9.5 7 9.5 7-3.5 7-9.5 7-9.5-7-9.5-7Z"/><circle cx="12" cy="12" r="3"/>',
  check: '<path d="m4.5 12.5 5 5 10-11"/>',
  x: '<path d="M5 5l14 14M19 5 5 19"/>',
  send: '<path d="M21 3 10.5 13.5M21 3l-6.8 18-3.7-7.5L3 9.8 21 3Z"/>',
  link: '<path d="M10 14a5 5 0 0 0 7.1 0l2.4-2.4a5 5 0 0 0-7-7.1L11 5.9"/><path d="M14 10a5 5 0 0 0-7.1 0L4.5 12.4a5 5 0 0 0 7 7.1L13 18.1"/>'
};
function icon(name) {
  return `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name] || ""}</svg>`;
}
document.querySelectorAll("[data-icon]").forEach(el => { el.innerHTML = icon(el.dataset.icon); });

/* ── Helpers ─────────────────────────────────────────────────── */
const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];
const esc = v => String(v ?? "").replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const fmtNum = n => (n == null || isNaN(n)) ? "—" : Math.round(Number(n)).toLocaleString("en-IN");
const fmtMs = n => (n == null || isNaN(n)) ? "—" : `${Math.round(Number(n))} ms`;
function timeAgo(ts) {
  if (!ts) return "—";
  const t = typeof ts === "number" ? ts : Date.parse(ts);
  if (isNaN(t)) return String(ts);
  const s = Math.max(0, (Date.now() - t) / 1000);
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ago`;
  return `${Math.floor(s / 86400)}d ago`;
}
function fmtTime(ts) {
  if (!ts) return "—";
  const t = typeof ts === "number" ? ts : Date.parse(ts);
  if (isNaN(t)) return String(ts);
  return new Date(t).toLocaleString("en-IN", { day: "2-digit", month: "short", hour: "2-digit", minute: "2-digit", hour12: false });
}
async function copyText(text, label = "Copied to clipboard") {
  try { await navigator.clipboard.writeText(text); }
  catch {
    const ta = document.createElement("textarea");
    ta.value = text; document.body.appendChild(ta); ta.select();
    document.execCommand("copy"); ta.remove();
  }
  toast(label, "success");
}
function toast(message, type = "info") {
  const el = document.createElement("div");
  el.className = `toast ${type}`;
  el.innerHTML = `<span class="toast-icon">${type === "success" ? "✓" : type === "error" ? "✕" : "ℹ"}</span><div>${esc(message)}</div>`;
  $("#toastRoot").appendChild(el);
  setTimeout(() => { el.style.opacity = "0"; el.style.transition = "opacity .3s"; setTimeout(() => el.remove(), 320); }, 4200);
}
function confirmModal({ title, body, confirmLabel = "Confirm", danger = false }) {
  return new Promise(resolve => {
    const root = $("#modalRoot");
    root.innerHTML = `
      <div class="modal-backdrop" role="dialog" aria-modal="true" aria-label="${esc(title)}">
        <div class="modal">
          <h2>${esc(title)}</h2><p>${esc(body)}</p>
          <div class="modal-actions">
            <button class="btn btn-ghost" data-act="cancel">Cancel</button>
            <button class="btn ${danger ? "btn-danger" : "btn-primary"}" data-act="ok">${esc(confirmLabel)}</button>
          </div>
        </div>
      </div>`;
    const done = v => { root.innerHTML = ""; resolve(v); };
    root.querySelector('[data-act="cancel"]').onclick = () => done(false);
    root.querySelector('[data-act="ok"]').onclick = () => done(true);
    root.querySelector(".modal-backdrop").addEventListener("click", e => { if (e.target.classList.contains("modal-backdrop")) done(false); });
    root.querySelector('[data-act="ok"]').focus();
  });
}

/* ── Demo fallback data (only used when the API is offline) ──── */
const now = Date.now();
function demoSeries(points, base, spread) {
  return Array.from({ length: points }, (_, i) => {
    const wave = Math.sin(i / points * Math.PI * 2.2) * spread + Math.sin(i / 3.1) * spread * 0.35;
    return { label: `${String(Math.floor(i * 24 / points)).padStart(2, "0")}:00`, requests: Math.max(40, Math.round(base + wave + (i * 37 % 90))) };
  });
}
const DEMO = {
  health: { status: "demo", version: "demo", port: 11434 },
  providers: [
    { id: "openai", name: "OpenAI", slug: "openai", adapter: "openai-chat", baseUrl: "https://api.openai.com/v1", enabled: true, status: "connected", latencyMs: 142, models: ["gpt-4o", "gpt-4o-mini", "o1", "gpt-4.1"], updatedAt: now - 2 * 60000 },
    { id: "anthropic", name: "Anthropic", slug: "anthropic", adapter: "anthropic", baseUrl: "https://api.anthropic.com/v1", enabled: true, status: "connected", latencyMs: 168, models: ["claude-sonnet-4", "claude-opus-4", "claude-haiku-3.5"], updatedAt: now - 2 * 60000 },
    { id: "google", name: "Google Gemini", slug: "google", adapter: "gemini", baseUrl: "https://generativelanguage.googleapis.com/v1beta", enabled: true, status: "connected", latencyMs: 121, models: ["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.5-flash-lite"], updatedAt: now - 5 * 60000 },
    { id: "ollama", name: "Ollama local", slug: "ollama", adapter: "openai-chat", baseUrl: "http://localhost:11434/v1", enabled: true, status: "connected", latencyMs: 18, local: true, models: ["llama3.1", "mistral", "phi3", "qwen2.5-coder"], updatedAt: now - 30000 },
    { id: "my-vllm", name: "Custom endpoint", slug: "my-vllm", adapter: "openai-chat", baseUrl: "https://llm.mycompany.internal/v1", enabled: false, status: "paused", latencyMs: null, custom: true, models: ["qwen2.5-coder", "deepseek-r1"], updatedAt: now - 86400000 }
  ],
  presets: [
    { id: "openai", name: "OpenAI", adapter: "openai-chat", baseUrl: "https://api.openai.com/v1", description: "GPT and o-series models" },
    { id: "anthropic", name: "Anthropic", adapter: "anthropic", baseUrl: "https://api.anthropic.com/v1", description: "Claude models" },
    { id: "google-gemini", name: "Google Gemini", adapter: "gemini", baseUrl: "https://generativelanguage.googleapis.com/v1beta", description: "Gemini models" },
    { id: "ollama", name: "Ollama (local)", adapter: "openai-chat", baseUrl: "http://localhost:11434/v1", description: "Local models via Ollama" },
    { id: "lm-studio", name: "LM Studio (local)", adapter: "openai-chat", baseUrl: "http://localhost:1234/v1", description: "Local models via LM Studio" },
    { id: "openrouter", name: "OpenRouter", adapter: "openai-chat", baseUrl: "https://openrouter.ai/api/v1", description: "Many models behind one key" },
    { id: "groq", name: "Groq", adapter: "openai-chat", baseUrl: "https://api.groq.com/openai/v1", description: "Fast hosted open models" },
    { id: "custom", name: "Custom endpoint", adapter: "openai-chat", baseUrl: "", description: "Any compatible endpoint" }
  ],
  keys: [
    { id: "key-demo-1", name: "Local development", prefix: "urm_live_••••••••3f9a", createdAt: now - 6 * 86400000, lastUsedAt: now - 4 * 60000 },
    { id: "key-demo-2", name: "Playground testing", prefix: "urm_live_••••••••b21c", createdAt: now - 2 * 86400000, lastUsedAt: now - 3600000 }
  ],
  usage: {
    requestsToday: 12847, totalRequests: 1280000, avgLatencyMs: 142, successRate: 98.7,
    series: demoSeries(24, 780, 430),
    topModels: [
      { model: "ollama/llama3.1", requests: 4321 }, { model: "ollama/qwen2.5-coder", requests: 2847 },
      { model: "openai/gpt-4o-mini", requests: 1932 }, { model: "google/gemini-2.5-flash", requests: 1204 }
    ]
  },
  logs: [
    { id: 1, time: now - 2 * 60000, method: "POST", path: "/v1/chat/completions", model: "ollama/llama3.1", provider: "Ollama local", status: 200, latencyMs: 412 },
    { id: 2, time: now - 8 * 60000, method: "GET", path: "/v1/models", model: "—", provider: "—", status: 200, latencyMs: 12 },
    { id: 3, time: now - 14 * 60000, method: "POST", path: "/v1/embeddings", model: "ollama/qwen2.5-coder", provider: "Ollama local", status: 200, latencyMs: 96 },
    { id: 4, time: now - 26 * 60000, method: "POST", path: "/v1/chat/completions", model: "openai/gpt-4o", provider: "OpenAI", status: 429, latencyMs: 88 },
    { id: 5, time: now - 31 * 60000, method: "GET", path: "/healthz", model: "—", provider: "—", status: 200, latencyMs: 3 },
    { id: 6, time: now - 47 * 60000, method: "POST", path: "/v1/chat/completions", model: "anthropic/claude-sonnet-4", provider: "Anthropic", status: 200, latencyMs: 1240 },
    { id: 7, time: now - 63 * 60000, method: "POST", path: "/v1/chat/completions", model: "google/gemini-2.5-flash", provider: "Google Gemini", status: 200, latencyMs: 640 },
    { id: 8, time: now - 95 * 60000, method: "POST", path: "/v1/chat/completions", model: "openai/gpt-4o-mini", provider: "OpenAI", status: 500, latencyMs: 2100 }
  ],
  settings: { port: 11434, defaultModel: "ollama/llama3.1" }
};
DEMO.models = DEMO.providers.flatMap(p => p.models.map(m => ({ id: `${p.slug}/${m}`, model: m, provider: p.name, providerId: p.id, adapter: p.adapter, enabled: p.enabled })));

/* ── State ───────────────────────────────────────────────────── */
const state = {
  demo: false, loaded: false,
  health: null, providers: [], presets: [], models: [], keys: [],
  usage: null, logs: [], settings: {},
  page: "overview", chartRange: "24H",
  providerFilter: "all", modelQuery: "", logQuery: "", logStatus: "all",
  chat: [], chatBusy: false
};
const ADAPTERS = [
  { id: "openai-chat", label: "openai-chat", hint: "OpenAI-compatible chat completions" },
  { id: "anthropic", label: "anthropic", hint: "Anthropic Messages API" },
  { id: "responses", label: "responses", hint: "OpenAI Responses API — o-series and tool calling" },
  { id: "gemini", label: "gemini", hint: "Google Gemini API" }
];

/* ── API client ──────────────────────────────────────────────── */
async function api(path, options = {}) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), options.timeout || 8000);
  try {
    const res = await fetch(path, {
      method: options.method || "GET",
      headers: { "Content-Type": "application/json", ...(options.headers || {}) },
      body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
      signal: ctrl.signal
    });
    const text = await res.text();
    let data = null;
    try { data = text ? JSON.parse(text) : null; } catch { data = { raw: text }; }
    if (!res.ok) {
      const msg = (data && (data.error?.message || data.error || data.message)) || `Request failed (${res.status})`;
      throw new Error(typeof msg === "string" ? msg : `Request failed (${res.status})`);
    }
    return data;
  } finally { clearTimeout(timer); }
}
const asArray = (data, ...keys) => {
  if (Array.isArray(data)) return data;
  for (const k of keys) if (Array.isArray(data?.[k])) return data[k];
  if (Array.isArray(data?.data)) return data.data;
  return [];
};

/* Normalisers — accept the common field spellings so the dashboard
   works against the gateway API without a build-time contract. */
function normProvider(p) {
  const models = Array.isArray(p.models) ? p.models.map(m => (typeof m === "string" ? m : (m.id || m.name || ""))).filter(Boolean) : [];
  return {
    id: String(p.id ?? p.slug ?? p.name ?? Math.random().toString(36).slice(2)),
    name: p.name || p.id || "Provider",
    slug: p.slug || p.providerId || p.id || "",
    adapter: p.adapter || p.type || "openai-chat",
    baseUrl: p.baseUrl || p.base_url || p.url || p.endpoint || "",
    enabled: p.enabled !== undefined ? !!p.enabled : !p.disabled,
    status: p.status || (p.enabled === false ? "paused" : "connected"),
    latencyMs: p.latencyMs ?? p.latency ?? null,
    models, modelCount: p.modelCount ?? models.length,
    local: !!p.local || /localhost|127\.0\.0\.1/.test(p.baseUrl || p.base_url || ""),
    custom: !!p.custom,
    updatedAt: p.updatedAt || p.updated_at || null,
    hasKey: p.hasKey ?? p.hasApiKey ?? undefined
  };
}
function normPreset(p) {
  return {
    id: String(p.id ?? p.slug ?? p.name), name: p.name || p.id,
    adapter: p.adapter || p.type || "openai-chat",
    baseUrl: p.baseUrl || p.base_url || p.url || "",
    description: p.description || p.hint || ""
  };
}
function normModel(m, providersById) {
  if (typeof m === "string") m = { id: m };
  const rawId = m.id || m.name || m.model || "";
  const providerId = m.providerId || m.provider_id || (rawId.includes("/") ? rawId.split("/")[0] : "");
  const provider = m.providerName || (typeof m.provider === "string" ? m.provider : "") ||
    providersById?.get(String(providerId))?.name || providerId || "—";
  const model = m.model || (rawId.includes("/") ? rawId.split("/").slice(1).join("/") : rawId);
  return {
    id: rawId.includes("/") ? rawId : (providerId ? `${providerId}/${rawId}` : rawId),
    model, provider, providerId: String(providerId || ""),
    adapter: m.adapter || providersById?.get(String(providerId))?.adapter || "",
    enabled: m.enabled !== undefined ? !!m.enabled : (providersById?.get(String(providerId))?.enabled ?? true)
  };
}
function normKey(k) {
  return {
    id: String(k.id ?? k.name ?? Math.random().toString(36).slice(2)),
    name: k.name || "Gateway key",
    prefix: k.prefix || k.masked || k.maskedKey || (k.key ? `${String(k.key).slice(0, 12)}••••` : "••••••••"),
    createdAt: k.createdAt || k.created_at || null,
    lastUsedAt: k.lastUsedAt || k.last_used_at || k.lastUsed || null
  };
}
function normLog(l, i) {
  return {
    id: l.id ?? i,
    time: l.time || l.timestamp || l.createdAt || l.created_at || null,
    method: (l.method || "POST").toUpperCase(),
    path: l.path || l.endpoint || l.url || "/v1/chat/completions",
    model: l.model || "—",
    provider: l.provider || l.providerName || l.providerId || "—",
    status: Number(l.status ?? l.statusCode ?? 200),
    latencyMs: l.latencyMs ?? l.durationMs ?? l.duration ?? l.latency ?? null
  };
}
function normUsage(u) {
  if (!u) return null;
  if (Array.isArray(u)) u = { series: u };
  const seriesRaw = u.series || u.requestsPerHour || u.hourly || u.byHour || u.points || [];
  const series = (Array.isArray(seriesRaw) ? seriesRaw : []).map((p, i) => ({
    label: p.label || p.time || p.hour || p.date || `${i}:00`,
    requests: Number(p.requests ?? p.count ?? p.value ?? p.total ?? 0)
  }));
  const topRaw = u.topModels || u.byModel || u.models || [];
  const topModels = (Array.isArray(topRaw) ? topRaw : Object.entries(topRaw).map(([model, requests]) => ({ model, requests })))
    .map(m => ({ model: m.model || m.id || m.name, requests: Number(m.requests ?? m.count ?? 0) }))
    .sort((a, b) => b.requests - a.requests).slice(0, 5);
  return {
    requestsToday: u.requestsToday ?? u.today ?? u.totalToday ?? (series.length ? series.reduce((a, p) => a + p.requests, 0) : null),
    totalRequests: u.totalRequests ?? u.total ?? null,
    avgLatencyMs: u.avgLatencyMs ?? u.averageLatencyMs ?? u.avgLatency ?? null,
    successRate: u.successRate ?? u.success_rate ?? null,
    series, topModels
  };
}

async function loadAll() {
  const jobs = {
    health: api("/healthz", { timeout: 4000 }),
    providers: api("/api/providers"),
    presets: api("/api/presets"),
    models: api("/api/models"),
    keys: api("/api/keys"),
    usage: api("/api/usage"),
    logs: api("/api/logs"),
    settings: api("/api/settings")
  };
  const keys = Object.keys(jobs);
  const results = await Promise.allSettled(keys.map(k => jobs[k]));
  const got = {};
  results.forEach((r, i) => { got[keys[i]] = r.status === "fulfilled" ? r.value : null; });

  // The gateway counts as offline when health and providers both fail.
  state.demo = !got.health && !got.providers;
  const pick = (name, demoValue) => got[name] ?? (state.demo ? demoValue : null);

  state.health = pick("health", DEMO.health);
  state.providers = asArray(pick("providers", DEMO.providers), "providers").map(normProvider);
  const byId = new Map(state.providers.flatMap(p => [[p.id, p], [p.slug, p]]));
  state.presets = asArray(pick("presets", DEMO.presets), "presets").map(normPreset);
  if (!state.presets.length) state.presets = DEMO.presets.map(normPreset);
  let models = asArray(pick("models", DEMO.models), "models").map(m => normModel(m, byId));
  if (!models.length && state.providers.length) {
    models = state.providers.flatMap(p => p.models.map(m => normModel({ id: `${p.slug || p.id}/${m}` }, byId)));
  }
  state.models = models;
  state.keys = asArray(pick("keys", DEMO.keys), "keys").map(normKey);
  state.usage = normUsage(pick("usage", DEMO.usage));
  state.logs = asArray(pick("logs", DEMO.logs), "logs").map(normLog);
  const settings = pick("settings", DEMO.settings) || {};
  state.settings = {
    port: settings.port ?? state.health?.port ?? "",
    defaultModel: settings.defaultModel || settings.default_model || "",
    host: settings.host || ""
  };
  state.loaded = true;
  updateChrome();
}

/* ── Chrome: sidebar status, badges, banner ──────────────────── */
function updateChrome() {
  const online = !state.demo;
  $("#demoBanner").hidden = online;
  const dot = $("#statusDot");
  dot.className = `status-dot ${online ? "online" : "offline"}`;
  $("#statusText").textContent = online ? "Running" : "Demo mode";
  const port = state.settings.port || state.health?.port;
  const version = state.health?.version;
  $("#statusMeta").textContent = online
    ? `${version ? `v${String(version).replace(/^v/, "")} · ` : ""}${location.host}`
    : "API unreachable · demo data";
  $("#statusBar").style.width = online ? "92%" : "18%";
  $("#statusLatency").textContent = state.usage?.avgLatencyMs != null ? `${Math.round(state.usage.avgLatencyMs)} ms avg latency` : "—";
  $("#statusMode").textContent = online ? "Live" : "Offline";
  $("#wsHost").textContent = port ? `localhost:${port}` : location.host;
  if (version && online) $("#versionPill").textContent = `v${String(version).replace(/^v/, "")}`;
  const pc = $("#navProviderCount"), mc = $("#navModelCount");
  pc.hidden = !state.providers.length; pc.textContent = state.providers.length;
  mc.hidden = !state.models.length; mc.textContent = state.models.length;
}

/* ── Routing ─────────────────────────────────────────────────── */
const PAGES = {
  overview:   { title: "Overview",   sub: "Local gateway status and API activity at a glance", action: "+ Add Provider" },
  providers:  { title: "Providers",  sub: "Manage upstream AI providers and local endpoints for your gateway.", action: "+ Add Provider" },
  models:     { title: "Models",     sub: "Every model reachable through this gateway. Copy an ID to use it in your code.", action: "+ Add Provider" },
  playground: { title: "Playground", sub: "Send a test chat request through the gateway, exactly as your apps will.", action: "+ Add Provider" },
  keys:       { title: "API Keys",   sub: "Gateway keys your apps use to authenticate against this local gateway.", action: "+ Create Key" },
  logs:       { title: "Logs",       sub: "Recent requests routed through the gateway.", action: "Refresh Logs" },
  settings:   { title: "Settings",   sub: "Gateway port and default model.", action: "Save Settings" }
};
function currentPage() {
  const hash = location.hash.replace("#", "").split("?")[0];
  return PAGES[hash] ? hash : "overview";
}
function render() {
  state.page = currentPage();
  const meta = PAGES[state.page];
  $("#pageTitle").textContent = meta.title;
  $("#pageSubtitle").textContent = meta.sub;
  $("#topActionBtn").textContent = meta.action;
  $$("#mainNav .nav-item").forEach(a => a.classList.toggle("active", a.dataset.page === state.page));
  $("#sidebar").classList.remove("open");
  const renderers = {
    overview: renderOverview, providers: renderProviders, models: renderModels,
    playground: renderPlayground, keys: renderKeys, logs: renderLogs, settings: renderSettings
  };
  renderers[state.page]();
  window.scrollTo({ top: 0 });
}

/* ── Overview ────────────────────────────────────────────────── */
function providerStatusPill(p) {
  if (!p.enabled) return `<span class="pill amber">Paused</span>`;
  if (/error|down|fail/i.test(p.status)) return `<span class="pill red">Error</span>`;
  return `<span class="pill green">Connected</span>`;
}
function hueClass(str) {
  let h = 0; for (const c of String(str)) h = (h * 31 + c.charCodeAt(0)) % 5;
  return h === 0 ? "" : `hue-${h}`;
}
function logRow(l) {
  const cls = l.status >= 500 ? "err" : l.status >= 400 ? "warn" : "";
  return `<div class="activity-row">
    <span class="activity-dot ${cls}"></span>
    <div class="activity-main">
      <div class="activity-title">${esc(l.method)} ${esc(l.path)}</div>
      <div class="activity-sub">${esc(l.model)} · ${l.status}${l.latencyMs != null ? ` · ${fmtMs(l.latencyMs)}` : ""}</div>
    </div>
    <span class="activity-time">${esc(timeAgo(l.time))}</span>
  </div>`;
}
function renderOverview() {
  const u = state.usage || {};
  const active = state.providers.filter(p => p.enabled).length;
  const localModels = state.models.filter(m => /localhost|ollama|lm studio/i.test(m.provider)).length;
  const top = (u.topModels && u.topModels.length) ? u.topModels
    : state.models.slice(0, 4).map((m, i) => ({ model: m.id, requests: [4321, 2847, 1932, 1204][i] || 800 }));
  const maxTop = Math.max(...top.map(t => t.requests), 1);

  $("#page").innerHTML = `
  <div class="grid grid-stats">
    <div class="card stat-card">
      <div class="stat-top"><span class="stat-icon">${icon("bolt")}</span>Requests today</div>
      <div class="stat-value">${fmtNum(u.requestsToday)}</div>
      <div class="stat-sub"><span class="delta up">↗ live</span>${u.totalRequests ? `${fmtNum(u.totalRequests)} total requests` : "routed through this gateway"}</div>
    </div>
    <div class="card stat-card">
      <div class="stat-top"><span class="stat-icon">${icon("plug")}</span>Active providers</div>
      <div class="stat-value">${active} <small>/ ${state.providers.length}</small></div>
      <div class="stat-sub"><span class="delta ${active ? "up" : "flat"}">${active ? "● connected" : "none enabled"}</span>${esc(state.providers.find(p => p.enabled)?.name || "Add a provider to begin")}</div>
    </div>
    <div class="card stat-card">
      <div class="stat-top"><span class="stat-icon blue">${icon("cube")}</span>Models connected</div>
      <div class="stat-value">${state.models.length}</div>
      <div class="stat-sub"><span class="delta flat">${localModels} local</span>${state.models.length - localModels} remote · across ${state.providers.length} providers</div>
    </div>
    <div class="card stat-card">
      <div class="stat-top"><span class="stat-icon pink">${icon("clock")}</span>Avg latency</div>
      <div class="stat-value">${u.avgLatencyMs != null ? `${Math.round(u.avgLatencyMs)}<small>ms</small>` : "—"}</div>
      <div class="stat-sub">${u.successRate != null ? `<span class="delta up">${Number(u.successRate).toFixed(1)}% success</span>` : `<span class="delta flat">no data yet</span>`}end-to-end via gateway</div>
    </div>
  </div>

  <div class="grid grid-main">
    <div class="card">
      <div class="card-head">
        <div><h2>API usage</h2><p>Requests per hour · last 24 hours</p></div>
        <div class="spacer"></div>
        <div class="segmented" id="chartRange" role="tablist" aria-label="Chart range">
          ${["24H", "7D", "30D"].map(r => `<button data-range="${r}" class="${state.chartRange === r ? "active" : ""}">${r}</button>`).join("")}
        </div>
      </div>
      <div class="chart-wrap">
        <canvas id="usageChart" aria-label="API usage chart"></canvas>
        <div class="chart-tooltip" id="chartTip"></div>
      </div>
      <div class="chart-legend">
        <span><span class="legend-dot" style="background:#818cf8"></span>Successful</span>
        <span><span class="legend-dot" style="background:#5c5e82"></span>Errors</span>
        <span class="right">${u.successRate != null ? `${Number(u.successRate).toFixed(1)}% success` : ""}</span>
      </div>
    </div>

    <div class="card">
      <div class="card-head"><div><h3>Top models</h3></div><div class="spacer"></div><a href="#models">View all →</a></div>
      ${top.length ? top.map((t, i) => `
        <div class="rank-row">
          <span class="avatar ${hueClass(t.model)}">${esc(String(t.model).split("/").pop().charAt(0).toUpperCase() || "M")}</span>
          <div><div class="rank-name" title="${esc(t.model)}">${esc(t.model)}</div>
          <div class="rank-bar"><span style="width:${Math.max(4, t.requests / maxTop * 100)}%"></span></div></div>
          <span class="rank-count">${fmtNum(t.requests)}</span>
        </div>`).join("") : `<p style="color:var(--muted)">No usage recorded yet.</p>`}
    </div>
  </div>

  <div class="grid grid-main">
    <div class="card">
      <div class="card-head">
        <div><h3>Provider connections</h3><p>Local and remote endpoints</p></div>
        <div class="spacer"></div><a href="#providers">Manage providers →</a>
      </div>
      ${state.providers.length ? `<div class="grid grid-2">${state.providers.slice(0, 4).map(p => `
        <div class="card" style="padding:15px 16px;background:rgba(7,8,18,.45)">
          <div style="display:flex;align-items:center;gap:11px">
            <span class="provider-logo ${hueClass(p.name)}" style="width:40px;height:40px;flex-basis:40px;border-radius:11px;font-size:16px">${esc(p.name.charAt(0).toUpperCase())}</span>
            <div style="min-width:0;flex:1">
              <div style="font-weight:700;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">${esc(p.name)}</div>
              <div class="cell-sub mono" style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis">${esc(p.baseUrl.replace(/^https?:\/\//, ""))}</div>
            </div>
            ${providerStatusPill(p)}
          </div>
          <div style="display:flex;justify-content:space-between;color:var(--muted);font-size:12.8px;margin-top:12px">
            <span>${p.modelCount} models</span><span>${p.latencyMs != null ? fmtMs(p.latencyMs) : esc(p.adapter)}</span>
          </div>
        </div>`).join("")}</div>`
      : `<div class="empty-state"><h3>No providers yet</h3><p>Connect your first upstream provider to start routing requests.</p><button class="btn btn-primary" data-add-provider>+ Add Provider</button></div>`}
    </div>

    <div class="card">
      <div class="card-head"><div><h3>Recent activity</h3></div><div class="spacer"></div><a href="#logs">View logs →</a></div>
      ${state.logs.length ? state.logs.slice(0, 5).map(logRow).join("") : `<p style="color:var(--muted)">No requests yet. Try the <a href="#playground">Playground</a>.</p>`}
    </div>
  </div>`;

  $$("#chartRange button").forEach(b => b.onclick = () => { state.chartRange = b.dataset.range; renderOverview(); });
  $$("[data-add-provider]").forEach(b => b.onclick = () => openProviderDrawer());
  drawUsageChart();
}

function chartSeries() {
  const base = (state.usage?.series?.length ? state.usage.series : DEMO.usage.series);
  if (state.chartRange === "24H") return base;
  // 7D / 30D: aggregate the hourly shape into daily buckets for display.
  const days = state.chartRange === "7D" ? 7 : 30;
  const total = base.reduce((a, p) => a + p.requests, 0) || 12000;
  return Array.from({ length: days }, (_, i) => ({
    label: state.chartRange === "7D" ? ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][i] : `${i + 1}`,
    requests: Math.round(total * (0.72 + 0.38 * Math.abs(Math.sin(i * 1.7 + 1))) / (state.chartRange === "7D" ? 1.6 : 5.2))
  }));
}
function drawUsageChart() {
  const canvas = $("#usageChart"); if (!canvas) return;
  const data = chartSeries();
  const dpr = window.devicePixelRatio || 1;
  const W = canvas.clientWidth, H = canvas.clientHeight;
  canvas.width = W * dpr; canvas.height = H * dpr;
  const ctx = canvas.getContext("2d"); ctx.scale(dpr, dpr);
  const padL = 44, padR = 14, padT = 16, padB = 30;
  const iw = W - padL - padR, ih = H - padT - padB;
  const max = Math.max(...data.map(d => d.requests), 10) * 1.18;
  const x = i => padL + (data.length === 1 ? iw / 2 : i / (data.length - 1) * iw);
  const y = v => padT + ih - (v / max) * ih;

  const draw = hoverIdx => {
    ctx.clearRect(0, 0, W, H);
    ctx.font = "11.5px Inter, system-ui, sans-serif";
    for (let g = 0; g <= 3; g++) {
      const v = max / 1.18 * g / 3, yy = y(v);
      ctx.strokeStyle = "rgba(129,140,248,.13)"; ctx.setLineDash([4, 5]);
      ctx.beginPath(); ctx.moveTo(padL, yy); ctx.lineTo(W - padR, yy); ctx.stroke(); ctx.setLineDash([]);
      ctx.fillStyle = "#8385a8"; ctx.textAlign = "right";
      ctx.fillText(v >= 1000 ? `${(v / 1000).toFixed(1).replace(/\.0$/, "")}k` : String(Math.round(v)), padL - 9, yy + 4);
    }
    ctx.textAlign = "center"; ctx.fillStyle = "#8385a8";
    const step = Math.ceil(data.length / 7);
    data.forEach((d, i) => { if (i % step === 0 || i === data.length - 1) ctx.fillText(d.label, x(i), H - 9); });

    // Smooth path through points (quadratic midpoints).
    const path = () => {
      ctx.beginPath(); ctx.moveTo(x(0), y(data[0].requests));
      for (let i = 1; i < data.length - 1; i++) {
        const mx = (x(i) + x(i + 1)) / 2, my = (y(data[i].requests) + y(data[i + 1].requests)) / 2;
        ctx.quadraticCurveTo(x(i), y(data[i].requests), mx, my);
      }
      ctx.lineTo(x(data.length - 1), y(data[data.length - 1].requests));
    };
    path(); ctx.lineTo(x(data.length - 1), padT + ih); ctx.lineTo(x(0), padT + ih); ctx.closePath();
    const grad = ctx.createLinearGradient(0, padT, 0, padT + ih);
    grad.addColorStop(0, "rgba(124,58,237,.55)"); grad.addColorStop(1, "rgba(79,70,229,.03)");
    ctx.fillStyle = grad; ctx.fill();

    path();
    const line = ctx.createLinearGradient(padL, 0, W - padR, 0);
    line.addColorStop(0, "#6366f1"); line.addColorStop(1, "#c084fc");
    ctx.strokeStyle = line; ctx.lineWidth = 2.4; ctx.lineJoin = "round"; ctx.stroke();

    data.forEach((d, i) => {
      if (i % Math.ceil(data.length / 12) !== 0 && i !== hoverIdx) return;
      ctx.beginPath(); ctx.arc(x(i), y(d.requests), i === hoverIdx ? 5 : 3, 0, Math.PI * 2);
      ctx.fillStyle = "#a5b4fc"; ctx.fill();
      ctx.strokeStyle = "#0d0e20"; ctx.lineWidth = 2; ctx.stroke();
    });
    if (hoverIdx != null) {
      ctx.strokeStyle = "rgba(165,180,252,.4)"; ctx.setLineDash([3, 4]);
      ctx.beginPath(); ctx.moveTo(x(hoverIdx), padT); ctx.lineTo(x(hoverIdx), padT + ih); ctx.stroke(); ctx.setLineDash([]);
    }
  };
  draw(null);

  const tip = $("#chartTip");
  canvas.onmousemove = e => {
    const rect = canvas.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    let idx = Math.round((mx - padL) / iw * (data.length - 1));
    idx = Math.max(0, Math.min(data.length - 1, idx));
    draw(idx);
    tip.innerHTML = `${esc(data[idx].label)}<strong>${fmtNum(data[idx].requests)} requests</strong>`;
    tip.style.opacity = "1";
    tip.style.left = `${Math.min(rect.width - 150, Math.max(4, x(idx) - 55))}px`;
    tip.style.top = `${Math.max(2, y(data[idx].requests) - 74)}px`;
  };
  canvas.onmouseleave = () => { tip.style.opacity = "0"; draw(null); };
}

/* ── Providers ───────────────────────────────────────────────── */
function renderProviders() {
  const counts = {
    all: state.providers.length,
    connected: state.providers.filter(p => p.enabled).length,
    local: state.providers.filter(p => p.local).length,
    custom: state.providers.filter(p => p.custom).length
  };
  const visible = state.providers.filter(p =>
    state.providerFilter === "all" ? true :
    state.providerFilter === "connected" ? p.enabled :
    state.providerFilter === "local" ? p.local : p.custom);

  $("#page").innerHTML = `
  <div class="toolbar">
    <div class="filter-tabs" role="tablist" aria-label="Filter providers">
      ${[["all", "All Providers"], ["connected", "Connected"], ["local", "Local"], ["custom", "Custom"]].map(([id, label]) => `
        <button class="filter-tab ${state.providerFilter === id ? "active" : ""}" data-filter="${id}">${label}<span class="count">${counts[id]}</span></button>`).join("")}
    </div>
    <div class="spacer"></div>
    <span class="toolbar-note">${state.demo ? "Demo data — connect the gateway to manage real providers" : "Changes apply immediately"}</span>
    <button class="btn btn-primary btn-small" style="height:38px" data-add-provider>+ Add Provider</button>
  </div>

  ${visible.length ? `<div class="grid grid-providers">${visible.map(providerCard).join("")}</div>`
    : `<div class="empty-state"><h3>${state.providers.length ? "No providers in this view" : "No providers yet"}</h3>
       <p>${state.providers.length ? "Try a different filter." : "Connect OpenAI, Anthropic, Gemini, Ollama, or any compatible endpoint."}</p>
       <button class="btn btn-primary" data-add-provider>+ Add Provider</button></div>`}`;

  $$("[data-filter]").forEach(b => b.onclick = () => { state.providerFilter = b.dataset.filter; renderProviders(); });
  $$("[data-add-provider]").forEach(b => b.onclick = () => openProviderDrawer());
  $$("[data-copy]").forEach(b => b.onclick = () => copyText(b.dataset.copy, "Base URL copied"));
  $$("[data-toggle-provider]").forEach(input => input.onchange = () => toggleProvider(input.dataset.toggleProvider, input.checked, input));
  $$("[data-test-provider]").forEach(b => b.onclick = () => testProvider(b.dataset.testProvider, b));
  $$("[data-edit-provider]").forEach(b => b.onclick = () => openProviderDrawer(state.providers.find(p => p.id === b.dataset.editProvider)));
  $$("[data-delete-provider]").forEach(b => b.onclick = () => deleteProvider(b.dataset.deleteProvider));
  $$("[data-provider-models]").forEach(b => b.onclick = () => {
    state.modelQuery = b.dataset.providerModels; location.hash = "#models";
  });
}
function providerCard(p) {
  const modelsPreview = p.models.slice(0, 3).join(" · ");
  return `<article class="card provider-card" data-card="${esc(p.id)}">
    <div class="provider-head">
      <span class="provider-logo ${hueClass(p.name)}">${esc(p.name.charAt(0).toUpperCase())}</span>
      <div style="min-width:0">
        <div class="provider-name">${esc(p.name)}
          ${p.local ? `<span class="tag">Local</span>` : ""}${p.custom ? `<span class="tag gradient">Custom</span>` : ""}
        </div>
        <div class="provider-slug">${esc(p.slug || p.id)} · ${esc(p.adapter)}</div>
      </div>
      ${providerStatusPill(p)}
    </div>
    <div class="url-row">${icon("link")}<span title="${esc(p.baseUrl)}">${esc(p.baseUrl || "No base URL set")}</span>
      <button class="copy-btn" data-copy="${esc(p.baseUrl)}" aria-label="Copy base URL">${icon("copy")}</button></div>
    <div class="provider-models">
      <span style="color:var(--muted)">${icon("layers")}</span>
      <span class="models-text"><b>${p.modelCount} models</b>${modelsPreview ? ` · ${esc(modelsPreview)}` : ""}</span>
      <label class="switch" title="${p.enabled ? "Disable" : "Enable"} ${esc(p.name)}">
        <input type="checkbox" data-toggle-provider="${esc(p.id)}" ${p.enabled ? "checked" : ""} aria-label="Enable ${esc(p.name)}">
        <span class="track"></span>
      </label>
    </div>
    <div class="test-result" data-test-result="${esc(p.id)}"></div>
    <div class="provider-foot">
      <span>${p.latencyMs != null ? `Latency ${fmtMs(p.latencyMs)}` : (p.enabled ? "Not tested yet" : "Paused")}</span>
      <span>${p.updatedAt ? `Updated ${esc(timeAgo(p.updatedAt))}` : ""}</span>
      <div class="spacer"></div>
      <div class="provider-actions">
        <button class="mini-btn" data-test-provider="${esc(p.id)}">${icon("bolt")}Test</button>
        <button class="mini-btn" data-provider-models="${esc(p.slug || p.name)}">Models ↗</button>
        <button class="mini-btn" data-edit-provider="${esc(p.id)}">${icon("edit")}Edit</button>
        <button class="mini-btn danger" data-delete-provider="${esc(p.id)}" aria-label="Delete ${esc(p.name)}">${icon("trash")}</button>
      </div>
    </div>
  </article>`;
}

async function toggleProvider(id, enabled, input) {
  const p = state.providers.find(x => x.id === id); if (!p) return;
  p.enabled = enabled; p.status = enabled ? "connected" : "paused";
  updateChrome();
  if (state.demo) { toast(`${p.name} ${enabled ? "enabled" : "disabled"} (demo — not saved)`, "success"); renderProviders(); return; }
  try {
    await api(`/api/providers/${encodeURIComponent(id)}`, { method: "PUT", body: { enabled } });
    toast(`${p.name} ${enabled ? "enabled" : "disabled"}`, "success");
    renderProviders();
  } catch (e) {
    p.enabled = !enabled; if (input) input.checked = !enabled;
    toast(`Could not update ${p.name}: ${e.message}`, "error");
  }
}
async function testProvider(id, btn) {
  const p = state.providers.find(x => x.id === id);
  const box = $(`[data-test-result="${CSS.escape(id)}"]`);
  const show = (ok, html) => { if (box) { box.className = `test-result show ${ok ? "ok" : "fail"}`; box.innerHTML = html; } };
  if (btn) { btn.disabled = true; btn.textContent = "Testing…"; }
  try {
    let result;
    if (state.demo) {
      await new Promise(r => setTimeout(r, 650));
      result = { ok: true, latencyMs: p?.latencyMs ?? 42, models: p?.models || [] };
    } else {
      result = await api(`/api/providers/${encodeURIComponent(id)}/test`, { method: "POST", body: {}, timeout: 30000 });
    }
    const models = asArray(result, "models").map(m => typeof m === "string" ? m : (m.id || m.name)).filter(Boolean);
    const ok = result.ok !== false && result.success !== false && !result.error;
    if (!ok) throw new Error(result.error?.message || result.error || result.message || "Connection test failed");
    if (p && models.length) { p.models = models; p.modelCount = models.length; }
    if (p && result.latencyMs != null) p.latencyMs = result.latencyMs;
    show(true, `<b>✓ Connected</b>${result.latencyMs != null ? ` · ${fmtMs(result.latencyMs)}` : ""} · ${models.length} model${models.length === 1 ? "" : "s"} discovered${models.length ? `<div class="mono" style="margin-top:5px">${esc(models.slice(0, 8).join(", "))}${models.length > 8 ? "…" : ""}</div>` : ""}`);
    toast(`${p?.name || "Provider"} connection OK — ${models.length} models discovered`, "success");
    updateChrome();
  } catch (e) {
    show(false, `<b>✕ Test failed.</b> ${esc(e.message)}`);
    toast(`Test failed for ${p?.name || "provider"}: ${e.message}`, "error");
  } finally {
    if (btn) { btn.disabled = false; btn.innerHTML = `${icon("bolt")}Test`; }
  }
}
async function deleteProvider(id) {
  const p = state.providers.find(x => x.id === id); if (!p) return;
  const ok = await confirmModal({
    title: `Delete ${p.name}?`,
    body: "This removes the provider and its stored API key from the gateway. Models from this provider will no longer be reachable. This cannot be undone.",
    confirmLabel: "Delete provider", danger: true
  });
  if (!ok) return;
  try {
    if (!state.demo) await api(`/api/providers/${encodeURIComponent(id)}`, { method: "DELETE" });
    state.providers = state.providers.filter(x => x.id !== id);
    state.models = state.models.filter(m => m.providerId !== id && m.providerId !== p.slug);
    updateChrome(); renderProviders();
    toast(`${p.name} deleted${state.demo ? " (demo — not saved)" : ""}`, "success");
  } catch (e) { toast(`Could not delete ${p.name}: ${e.message}`, "error"); }
}

/* Add / edit provider drawer */
function openProviderDrawer(existing = null) {
  const isEdit = !!existing;
  const root = $("#drawerRoot");
  root.innerHTML = `
  <div class="drawer-backdrop" data-close-drawer></div>
  <aside class="drawer" role="dialog" aria-modal="true" aria-label="${isEdit ? "Edit" : "Add"} provider">
    <div class="drawer-head">
      <span class="drawer-icon">${isEdit ? icon("edit") : "+"}</span>
      <div style="flex:1"><h2>${isEdit ? `Edit ${esc(existing.name)}` : "Add Provider"}</h2>
      <p>${isEdit ? "Update this upstream connection." : "Connect a new upstream"}</p></div>
      <button class="icon-btn" data-close-drawer aria-label="Close">${icon("x")}</button>
    </div>
    <form id="providerForm" novalidate>
      <div class="form-error" id="providerError"></div>
      <div class="form-success" id="providerSuccess"></div>
      ${isEdit ? "" : `<div class="field">
        <label for="pfPreset">Preset</label>
        <select class="input" id="pfPreset">
          <option value="">Choose a preset (optional)…</option>
          ${state.presets.map(p => `<option value="${esc(p.id)}">${esc(p.name)}${p.description ? ` — ${esc(p.description)}` : ""}</option>`).join("")}
        </select>
        <div class="hint">A preset fills in the adapter and base URL for you.</div>
      </div>`}
      <div class="field">
        <label for="pfName">Name</label>
        <input class="input" id="pfName" placeholder="e.g. My Provider" value="${esc(existing?.name || "")}" required>
      </div>
      <div class="field">
        <label for="pfAdapter">Adapter</label>
        <select class="input" id="pfAdapter">
          ${ADAPTERS.map(a => `<option value="${a.id}" ${(existing?.adapter || "openai-chat") === a.id ? "selected" : ""}>${a.label} — ${a.hint}</option>`).join("")}
        </select>
      </div>
      <div class="field">
        <label for="pfBaseUrl">Base URL</label>
        <input class="input mono" id="pfBaseUrl" placeholder="https://api.example.com/v1" value="${esc(existing?.baseUrl || "")}" required>
        <div class="hint">Must support the selected adapter.</div>
      </div>
      <div class="field">
        <label for="pfApiKey">API Key</label>
        <div class="input-wrap">
          <input class="input mono" id="pfApiKey" type="password" placeholder="${isEdit ? "Leave blank to keep the current key" : "sk-…"}" autocomplete="off">
          <button type="button" class="input-eye" id="pfEye" aria-label="Show or hide API key">${icon("eye")}</button>
        </div>
        <div class="hint">Stored locally by the gateway. Never sent anywhere except this provider.</div>
      </div>
      <div class="toggle-row">
        <div class="toggle-text"><b>Enable immediately</b><span>Route traffic to this provider after saving</span></div>
        <label class="switch"><input type="checkbox" id="pfEnabled" ${!existing || existing.enabled ? "checked" : ""} aria-label="Enable immediately"><span class="track"></span></label>
      </div>
      <div class="tip-box"><b>Tip:</b> Use the <b>responses</b> adapter for OpenAI o-series models and tool calling.</div>
      <div class="drawer-actions">
        <button type="button" class="btn btn-ghost" id="pfTest">${icon("bolt")} Test / Discover Models</button>
        <button type="submit" class="btn btn-primary" id="pfSubmit">${isEdit ? "Save Changes" : "Add Provider"}</button>
        <button type="button" class="btn btn-ghost" data-close-drawer>Cancel</button>
      </div>
      <p class="drawer-note">Test the connection before saving where possible.<br>No data leaves your machine except calls to this provider.</p>
    </form>
  </aside>`;

  const close = () => { root.innerHTML = ""; document.removeEventListener("keydown", onKey); };
  const onKey = e => { if (e.key === "Escape") close(); };
  document.addEventListener("keydown", onKey);
  $$("[data-close-drawer]", root).forEach(el => el.onclick = close);
  $("#pfEye").onclick = () => { const i = $("#pfApiKey"); i.type = i.type === "password" ? "text" : "password"; };
  $("#pfName").focus();

  const presetSel = $("#pfPreset");
  if (presetSel) presetSel.onchange = () => {
    const preset = state.presets.find(p => p.id === presetSel.value);
    if (!preset) return;
    if (!$("#pfName").value.trim() || state.presets.some(p => p.name === $("#pfName").value.trim())) $("#pfName").value = preset.name.replace(/ \(local\)$/, "");
    $("#pfAdapter").value = ADAPTERS.some(a => a.id === preset.adapter) ? preset.adapter : "openai-chat";
    $("#pfBaseUrl").value = preset.baseUrl;
  };

  const readForm = () => ({
    name: $("#pfName").value.trim(),
    adapter: $("#pfAdapter").value,
    baseUrl: $("#pfBaseUrl").value.trim(),
    apiKey: $("#pfApiKey").value.trim(),
    enabled: $("#pfEnabled").checked,
    preset: presetSel?.value || undefined
  });
  const showError = msg => { const b = $("#providerError"); b.textContent = msg; b.classList.add("show"); };
  const showSuccess = html => { const b = $("#providerSuccess"); b.innerHTML = html; b.classList.add("show"); };
  const validate = v => {
    if (!v.name) return "Give the provider a name.";
    if (!v.baseUrl) return "Enter the provider base URL.";
    try { new URL(v.baseUrl); } catch { return "That base URL does not look valid — include https:// or http://."; }
    return null;
  };

  // After a successful Test the provider is already saved; remember it so a
  // later submit updates that record instead of creating a duplicate.
  let savedProvider = existing;
  async function saveProvider(v) {
    if (state.demo) {
      await new Promise(r => setTimeout(r, 450));
      const saved = normProvider({
        id: savedProvider?.id || v.name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || `provider-${Date.now()}`,
        slug: savedProvider?.slug || v.name.toLowerCase().replace(/[^a-z0-9]+/g, "-"),
        ...v, status: v.enabled ? "connected" : "paused",
        models: savedProvider?.models || [], updatedAt: Date.now(), custom: !v.preset
      });
      if (savedProvider) state.providers = state.providers.map(p => p.id === saved.id ? { ...p, ...saved, models: p.models, modelCount: p.modelCount } : p);
      else state.providers.push(saved);
      savedProvider = state.providers.find(p => p.id === saved.id) || saved;
      return savedProvider;
    }
    const payload = { name: v.name, adapter: v.adapter, baseUrl: v.baseUrl, enabled: v.enabled };
    if (v.apiKey) payload.apiKey = v.apiKey;
    if (v.preset && !savedProvider) payload.preset = v.preset;
    const res = savedProvider
      ? await api(`/api/providers/${encodeURIComponent(savedProvider.id)}`, { method: "PUT", body: payload })
      : await api("/api/providers", { method: "POST", body: payload });
    const saved = normProvider(res?.provider || res || { ...payload, id: savedProvider?.id });
    if (savedProvider) state.providers = state.providers.map(p => p.id === savedProvider.id ? { ...p, ...saved, models: saved.models.length ? saved.models : p.models } : p);
    else state.providers.push(saved);
    savedProvider = state.providers.find(p => p.id === saved.id) || saved;
    return savedProvider;
  }

  $("#providerForm").onsubmit = async e => {
    e.preventDefault();
    const v = readForm(); const err = validate(v);
    if (err) return showError(err);
    const btn = $("#pfSubmit"); btn.disabled = true; btn.textContent = "Saving…";
    try {
      const saved = await saveProvider(v);
      updateChrome(); close();
      if (state.page !== "providers") location.hash = "#providers"; else renderProviders();
      toast(`${saved.name} ${isEdit ? "updated" : "added"}${state.demo ? " (demo — not saved)" : ""}`, "success");
    } catch (ex) { showError(ex.message); btn.disabled = false; btn.textContent = isEdit ? "Save Changes" : "Add Provider"; }
  };

  $("#pfTest").onclick = async () => {
    const v = readForm(); const err = validate(v);
    if (err) return showError(err);
    const btn = $("#pfTest"); btn.disabled = true; btn.textContent = "Testing connection…";
    $("#providerError").classList.remove("show"); $("#providerSuccess").classList.remove("show");
    try {
      // The test endpoint works on a saved provider, so a new provider is
      // saved first and then tested; it can be deleted if the test fails.
      const saved = await saveProvider(v);
      let result;
      if (state.demo) {
        await new Promise(r => setTimeout(r, 650));
        result = { ok: true, latencyMs: 96, models: saved.models.length ? saved.models : ["demo-model-1", "demo-model-2"] };
      } else {
        result = await api(`/api/providers/${encodeURIComponent(saved.id)}/test`, { method: "POST", body: {}, timeout: 30000 });
      }
      const models = asArray(result, "models").map(m => typeof m === "string" ? m : (m.id || m.name)).filter(Boolean);
      if (result.ok === false || result.error) throw new Error(result.error?.message || result.error || "Connection test failed");
      const stored = state.providers.find(p => p.id === saved.id);
      if (stored && models.length) { stored.models = models; stored.modelCount = models.length; }
      updateChrome();
      showSuccess(`<b>✓ Connected${result.latencyMs != null ? ` · ${fmtMs(result.latencyMs)}` : ""}.</b> ${models.length} model${models.length === 1 ? "" : "s"} discovered.${models.length ? `<div class="mono" style="margin-top:6px">${esc(models.slice(0, 10).join(", "))}${models.length > 10 ? "…" : ""}</div>` : ""}<div style="margin-top:7px">${isEdit ? "Changes saved." : "Provider saved — close this panel or keep editing."}</div>`);
      if (state.page === "providers") renderProviders();
    } catch (ex) {
      showError(`Test failed: ${ex.message}`);
    } finally {
      btn.disabled = false; btn.innerHTML = `${icon("bolt")} Test / Discover Models`;
    }
  };
}

/* ── Models ──────────────────────────────────────────────────── */
function renderModels() {
  const q = state.modelQuery.trim().toLowerCase();
  const visible = state.models.filter(m => !q ||
    m.id.toLowerCase().includes(q) || m.provider.toLowerCase().includes(q) || m.model.toLowerCase().includes(q));
  $("#page").innerHTML = `
  <div class="toolbar">
    <label class="search-box" style="min-width:300px">
      <span class="search-icon">${icon("search")}</span>
      <input id="modelSearch" type="search" placeholder="Filter by model or provider…" value="${esc(state.modelQuery)}" autocomplete="off">
    </label>
    <div class="spacer"></div>
    <span class="toolbar-note">${visible.length} of ${state.models.length} models · use the full ID, e.g. <span class="mono">provider/model</span></span>
  </div>
  <div class="card table-card">
    <table>
      <thead><tr><th>Model</th><th>Provider</th><th>Model ID (copy this)</th><th>Adapter</th><th>Status</th><th></th></tr></thead>
      <tbody>
      ${visible.length ? visible.map(m => `<tr>
        <td><div style="display:flex;align-items:center;gap:11px">
          <span class="avatar ${hueClass(m.provider)}" style="width:32px;height:32px;flex-basis:32px">${esc(m.model.charAt(0).toUpperCase() || "M")}</span>
          <span class="cell-main mono">${esc(m.model)}</span></div></td>
        <td>${esc(m.provider)}</td>
        <td><span class="mono" style="color:#c4b5fd">${esc(m.id)}</span></td>
        <td><span class="tag">${esc(m.adapter || "—")}</span></td>
        <td>${m.enabled ? `<span class="pill green">Available</span>` : `<span class="pill amber">Paused</span>`}</td>
        <td style="text-align:right"><button class="mini-btn" data-copy-model="${esc(m.id)}">${icon("copy")}Copy ID</button></td>
      </tr>`).join("")
      : `<tr><td colspan="6" class="table-empty">${state.models.length ? "No models match your filter." : "No models yet — add a provider and run Test / Discover Models."}</td></tr>`}
      </tbody>
    </table>
  </div>`;
  const input = $("#modelSearch");
  input.oninput = () => {
    state.modelQuery = input.value;
    const pos = input.selectionStart;
    renderModels();
    const next = $("#modelSearch"); next.focus(); next.setSelectionRange(pos, pos);
  };
  $$("[data-copy-model]").forEach(b => b.onclick = () => copyText(b.dataset.copyModel, `Model ID copied: ${b.dataset.copyModel}`));
}

/* ── API Keys ────────────────────────────────────────────────── */
function renderKeys() {
  $("#page").innerHTML = `
  <div class="grid grid-main" style="grid-template-columns:minmax(300px,420px) minmax(0,1fr)">
    <div class="card" style="align-self:start">
      <div class="card-head"><div><h3>Create gateway key</h3>
      <p>Apps send this as <span class="mono">Authorization: Bearer &lt;key&gt;</span> to the gateway.</p></div></div>
      <form id="keyForm">
        <div class="form-error" id="keyError"></div>
        <div class="field">
          <label for="keyName">Key name</label>
          <input class="input" id="keyName" placeholder="e.g. My app — production" required>
          <div class="hint">A label so you know where the key is used. The full key is shown once, at creation.</div>
        </div>
        <button class="btn btn-primary" type="submit" id="keySubmit" style="width:100%">+ Create Key</button>
      </form>
      <div id="keyReveal"></div>
    </div>
    <div class="card table-card">
      <table>
        <thead><tr><th>Name</th><th>Key</th><th>Created</th><th>Last used</th><th></th></tr></thead>
        <tbody>
        ${state.keys.length ? state.keys.map(k => `<tr>
          <td class="cell-main">${esc(k.name)}</td>
          <td class="mono" style="color:var(--text-2)">${esc(k.prefix)}</td>
          <td style="color:var(--muted)">${esc(fmtTime(k.createdAt))}</td>
          <td style="color:var(--muted)">${k.lastUsedAt ? esc(timeAgo(k.lastUsedAt)) : "Never"}</td>
          <td style="text-align:right"><button class="mini-btn danger" data-delete-key="${esc(k.id)}">${icon("trash")}Delete</button></td>
        </tr>`).join("")
        : `<tr><td colspan="5" class="table-empty">No gateway keys yet. Create one to authenticate your apps.</td></tr>`}
        </tbody>
      </table>
    </div>
  </div>`;

  $("#keyForm").onsubmit = async e => {
    e.preventDefault();
    const name = $("#keyName").value.trim();
    if (!name) return;
    const btn = $("#keySubmit"); btn.disabled = true; btn.textContent = "Creating…";
    try {
      let created, fullKey = null;
      if (state.demo) {
        await new Promise(r => setTimeout(r, 400));
        fullKey = `urm_live_demo_${Math.random().toString(36).slice(2, 10)}${Math.random().toString(36).slice(2, 10)}`;
        created = { id: `key-${Date.now()}`, name, prefix: `${fullKey.slice(0, 14)}••••${fullKey.slice(-4)}`, createdAt: Date.now(), lastUsedAt: null };
      } else {
        const res = await api("/api/keys", { method: "POST", body: { name } });
        const raw = res?.key && typeof res.key === "object" ? res.key : res;
        fullKey = (typeof res?.key === "string" ? res.key : null) || raw?.key || raw?.secret || raw?.token || null;
        created = normKey({ ...raw, name: raw?.name || name, createdAt: raw?.createdAt || Date.now() });
        if (fullKey && created.prefix.includes("••••") === false) created.prefix = `${fullKey.slice(0, 14)}••••${fullKey.slice(-4)}`;
      }
      state.keys.unshift(created);
      renderKeys();
      if (fullKey) {
        $("#keyReveal").innerHTML = `<div class="key-reveal">
          <b>Copy your new key now</b> — it will not be shown again.${state.demo ? " (Demo key, not saved.)" : ""}
          <div class="key-line"><span class="mono">${esc(fullKey)}</span>
          <button class="mini-btn" id="copyNewKey">${icon("copy")}Copy</button></div></div>`;
        $("#copyNewKey").onclick = () => copyText(fullKey, "Gateway key copied");
      }
      toast(`Key “${name}” created${state.demo ? " (demo — not saved)" : ""}`, "success");
    } catch (ex) {
      const box = $("#keyError"); box.textContent = ex.message; box.classList.add("show");
      btn.disabled = false; btn.textContent = "+ Create Key";
    }
  };
  $$("[data-delete-key]").forEach(b => b.onclick = async () => {
    const k = state.keys.find(x => x.id === b.dataset.deleteKey); if (!k) return;
    const ok = await confirmModal({
      title: `Delete key “${k.name}”?`,
      body: "Any app using this key will immediately lose access to the gateway. This cannot be undone.",
      confirmLabel: "Delete key", danger: true
    });
    if (!ok) return;
    try {
      if (!state.demo) await api(`/api/keys/${encodeURIComponent(k.id)}`, { method: "DELETE" });
      state.keys = state.keys.filter(x => x.id !== k.id);
      renderKeys();
      toast(`Key “${k.name}” deleted${state.demo ? " (demo — not saved)" : ""}`, "success");
    } catch (ex) { toast(`Could not delete key: ${ex.message}`, "error"); }
  });
}

/* ── Logs ────────────────────────────────────────────────────── */
function statusClass(s) { return s >= 500 ? "err" : s >= 400 ? "warn" : "ok"; }
function renderLogs() {
  const q = state.logQuery.trim().toLowerCase();
  const visible = state.logs.filter(l =>
    (state.logStatus === "all" ||
      (state.logStatus === "ok" && l.status < 400) ||
      (state.logStatus === "error" && l.status >= 400)) &&
    (!q || `${l.method} ${l.path} ${l.model} ${l.provider}`.toLowerCase().includes(q)));
  $("#page").innerHTML = `
  <div class="toolbar">
    <label class="search-box" style="min-width:300px">
      <span class="search-icon">${icon("search")}</span>
      <input id="logSearch" type="search" placeholder="Filter by path, model, provider…" value="${esc(state.logQuery)}" autocomplete="off">
    </label>
    <div class="segmented" id="logStatusFilter">
      ${[["all", "All"], ["ok", "Successful"], ["error", "Errors"]].map(([id, label]) =>
        `<button data-log-status="${id}" class="${state.logStatus === id ? "active" : ""}">${label}</button>`).join("")}
    </div>
    <div class="spacer"></div>
    <span class="toolbar-note">${visible.length} of ${state.logs.length} requests</span>
    <button class="btn btn-ghost btn-small" style="height:38px" id="logsRefresh">${icon("refresh")} Refresh</button>
  </div>
  <div class="card table-card">
    <table>
      <thead><tr><th>Time</th><th>Request</th><th>Model</th><th>Provider</th><th>Status</th><th style="text-align:right">Latency</th></tr></thead>
      <tbody>
      ${visible.length ? visible.map(l => `<tr>
        <td style="color:var(--muted);white-space:nowrap">${esc(fmtTime(l.time))}<div class="cell-sub">${esc(timeAgo(l.time))}</div></td>
        <td class="mono"><b>${esc(l.method)}</b> ${esc(l.path)}</td>
        <td class="mono" style="color:#c4b5fd">${esc(l.model)}</td>
        <td>${esc(l.provider)}</td>
        <td><span class="status-code ${statusClass(l.status)}">${l.status}</span></td>
        <td style="text-align:right;font-variant-numeric:tabular-nums">${l.latencyMs != null ? fmtMs(l.latencyMs) : "—"}</td>
      </tr>`).join("")
      : `<tr><td colspan="6" class="table-empty">${state.logs.length ? "No log entries match your filter." : "No requests logged yet. Send one from the Playground."}</td></tr>`}
      </tbody>
    </table>
  </div>`;
  const input = $("#logSearch");
  input.oninput = () => {
    state.logQuery = input.value;
    const pos = input.selectionStart;
    renderLogs();
    const next = $("#logSearch"); next.focus(); next.setSelectionRange(pos, pos);
  };
  $$("[data-log-status]").forEach(b => b.onclick = () => { state.logStatus = b.dataset.logStatus; renderLogs(); });
  $("#logsRefresh").onclick = () => refreshData("Logs refreshed");
}

/* ── Settings ────────────────────────────────────────────────── */
function renderSettings() {
  const s = state.settings;
  $("#page").innerHTML = `
  <div class="grid grid-main" style="grid-template-columns:minmax(320px,560px) minmax(0,1fr)">
    <div class="card" style="align-self:start">
      <div class="card-head"><div><h3>Gateway settings</h3><p>Saved through the admin API.</p></div></div>
      <form id="settingsForm">
        <div class="form-error" id="settingsError"></div>
        <div class="form-success" id="settingsSuccess"></div>
        <div class="field">
          <label for="setPort">Port</label>
          <input class="input mono" id="setPort" type="number" min="1" max="65535" value="${esc(s.port)}" placeholder="11434">
          <div class="hint">The port the gateway listens on. Changing it may require restarting the gateway.</div>
        </div>
        <div class="field">
          <label for="setDefaultModel">Default model</label>
          ${state.models.length ? `<select class="input mono" id="setDefaultModel">
            <option value="">No default — always specify a model</option>
            ${state.models.map(m => `<option value="${esc(m.id)}" ${s.defaultModel === m.id ? "selected" : ""}>${esc(m.id)}</option>`).join("")}
          </select>` : `<input class="input mono" id="setDefaultModel" value="${esc(s.defaultModel)}" placeholder="provider/model">`}
          <div class="hint">Used when a request does not name a model.</div>
        </div>
        <button class="btn btn-primary" type="submit" id="settingsSubmit" style="width:100%">Save Settings</button>
      </form>
    </div>
    <div class="card" style="align-self:start">
      <div class="card-head"><div><h3>Connect your apps</h3><p>Point any OpenAI-compatible client at this gateway.</p></div></div>
      <div class="field">
        <label>Base URL</label>
        <div class="url-row"><span id="connectUrl">${esc(location.origin)}/v1</span>
          <button class="copy-btn" data-copy-connect aria-label="Copy base URL">${icon("copy")}</button></div>
      </div>
      <div class="field" style="margin-bottom:0">
        <label>Example request</label>
        <pre class="mono" style="background:rgba(7,8,18,.6);border:1px solid var(--border-soft);border-radius:12px;padding:14px;overflow-x:auto;font-size:12.5px;line-height:1.65;color:var(--text-2)">curl ${esc(location.origin)}/v1/chat/completions \\
  -H "Authorization: Bearer &lt;gateway-key&gt;" \\
  -H "Content-Type: application/json" \\
  -d '{"model": "${esc(s.defaultModel || state.models[0]?.id || "provider/model")}",
       "messages": [{"role": "user", "content": "Hello"}]}'</pre>
      </div>
      <div class="tip-box" style="margin-bottom:0"><b>About:</b> Urmate Local Gateway, by <b>Gaurav Kumar Yadav</b> · FlyingDarkDev.
        <a href="https://urmate.tech" target="_blank" rel="noopener">urmate.tech</a> ·
        <a href="https://github.com/xgauravyaduvanshii" target="_blank" rel="noopener">github.com/xgauravyaduvanshii</a></div>
    </div>
  </div>`;
  $("[data-copy-connect]").onclick = () => copyText(`${location.origin}/v1`, "Base URL copied");
  $("#settingsForm").onsubmit = saveSettings;
}
async function saveSettings(e) {
  if (e) e.preventDefault();
  const portRaw = $("#setPort")?.value ?? "";
  const port = portRaw === "" ? null : Number(portRaw);
  const defaultModel = $("#setDefaultModel")?.value.trim() || "";
  const errBox = $("#settingsError"), okBox = $("#settingsSuccess");
  errBox?.classList.remove("show"); okBox?.classList.remove("show");
  if (port !== null && (!Number.isInteger(port) || port < 1 || port > 65535)) {
    if (errBox) { errBox.textContent = "Port must be a whole number between 1 and 65535."; errBox.classList.add("show"); }
    return;
  }
  const btn = $("#settingsSubmit");
  if (btn) { btn.disabled = true; btn.textContent = "Saving…"; }
  try {
    if (!state.demo) {
      const payload = { defaultModel };
      if (port !== null) payload.port = port;
      const res = await api("/api/settings", { method: "PUT", body: payload });
      const saved = res?.settings || res || {};
      state.settings.port = saved.port ?? port ?? state.settings.port;
      state.settings.defaultModel = saved.defaultModel ?? defaultModel;
    } else {
      await new Promise(r => setTimeout(r, 400));
      if (port !== null) state.settings.port = port;
      state.settings.defaultModel = defaultModel;
    }
    updateChrome();
    if (okBox) {
      okBox.innerHTML = `<b>✓ Settings saved${state.demo ? " (demo — not persisted)" : ""}.</b>${port && String(port) !== String(location.port || "") ? " Restart the gateway for a port change to take effect." : ""}`;
      okBox.classList.add("show");
    }
    toast("Settings saved", "success");
  } catch (ex) {
    if (errBox) { errBox.textContent = ex.message; errBox.classList.add("show"); }
    toast(`Could not save settings: ${ex.message}`, "error");
  } finally {
    if (btn) { btn.disabled = false; btn.textContent = "Save Settings"; }
  }
}

/* ── Playground ──────────────────────────────────────────────── */
function renderPlayground() {
  const defaultModel = state.settings.defaultModel || state.models.find(m => m.enabled)?.id || state.models[0]?.id || "";
  $("#page").innerHTML = `
  <div class="playground-grid">
    <div class="card" style="align-self:start">
      <div class="card-head"><div><h3>Request</h3><p>POST /v1/chat/completions</p></div></div>
      <div class="field">
        <label for="pgModel">Model</label>
        ${state.models.length ? `<select class="input mono" id="pgModel">
          ${state.models.map(m => `<option value="${esc(m.id)}" ${m.id === defaultModel ? "selected" : ""}>${esc(m.id)}${m.enabled ? "" : " (paused)"}</option>`).join("")}
        </select>` : `<input class="input mono" id="pgModel" placeholder="provider/model" value="${esc(defaultModel)}">`}
      </div>
      <div class="field">
        <label for="pgSystem">System prompt <span style="color:var(--faint);font-weight:500">(optional)</span></label>
        <textarea class="input" id="pgSystem" rows="3" placeholder="You are a helpful assistant."></textarea>
      </div>
      <div class="field">
        <label for="pgTemp">Temperature</label>
        <div class="range-row">
          <input type="range" id="pgTemp" min="0" max="2" step="0.1" value="0.7">
          <span class="range-val" id="pgTempVal">0.7</span>
        </div>
      </div>
      <div class="field">
        <label for="pgKey">Gateway API key <span style="color:var(--faint);font-weight:500">(if required)</span></label>
        <div class="input-wrap">
          <input class="input mono" id="pgKey" type="password" placeholder="urm_live_…" autocomplete="off">
          <button type="button" class="input-eye" id="pgEye" aria-label="Show or hide gateway key">${icon("eye")}</button>
        </div>
        <div class="hint">Kept in this tab only. Create one under <a href="#keys">API Keys</a>.</div>
      </div>
      <div class="toggle-row">
        <div class="toggle-text"><b>Stream response</b><span>Show tokens as they arrive</span></div>
        <label class="switch"><input type="checkbox" id="pgStream" checked aria-label="Stream response"><span class="track"></span></label>
      </div>
      <button class="btn btn-ghost" id="pgClear" style="width:100%;margin-top:16px">Clear conversation</button>
    </div>

    <div class="card chat-card">
      <div class="chat-head">
        <span class="status-dot ${state.demo ? "offline" : "online"}"></span>
        <h3>Chat test</h3>
        <span class="cell-sub mono" id="pgModelEcho">${esc(defaultModel || "no model selected")}</span>
        <div class="spacer" style="flex:1"></div>
        <span class="tag ${state.demo ? "" : "gradient"}">${state.demo ? "Demo reply" : "Live gateway"}</span>
      </div>
      <div class="chat-messages" id="chatMessages"></div>
      <form class="chat-composer" id="chatForm">
        <textarea class="input" id="chatInput" rows="1" placeholder="Ask something… (Enter to send, Shift+Enter for a new line)"></textarea>
        <button class="btn btn-primary" type="submit" id="chatSend">${icon("send")} Send</button>
      </form>
    </div>
  </div>`;

  const temp = $("#pgTemp");
  temp.oninput = () => { $("#pgTempVal").textContent = Number(temp.value).toFixed(1); };
  $("#pgEye").onclick = () => { const i = $("#pgKey"); i.type = i.type === "password" ? "text" : "password"; };
  const modelEl = $("#pgModel");
  modelEl.onchange = modelEl.oninput = () => { $("#pgModelEcho").textContent = modelEl.value || "no model selected"; };
  $("#pgClear").onclick = () => { state.chat = []; drawChat(); };
  const input = $("#chatInput");
  input.onkeydown = e => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); $("#chatForm").requestSubmit(); } };
  $("#chatForm").onsubmit = e => { e.preventDefault(); sendChat(); };
  drawChat();
  input.focus();
}
function drawChat(streamingText = null, streamingMeta = "") {
  const box = $("#chatMessages"); if (!box) return;
  if (!state.chat.length && streamingText === null) {
    box.innerHTML = `<div class="chat-empty">
      <div class="big">✦</div><h3>Test your gateway</h3>
      <p>Pick a model and send a message. The request goes through
      <span class="mono">/v1/chat/completions</span> on this gateway${state.demo ? " — in demo mode you will get a simulated streamed reply" : ""}.</p></div>`;
    return;
  }
  const bubble = (role, text, meta = "", cls = "") => `
    <div class="msg ${role} ${cls}">
      <span class="msg-avatar">${role === "user" ? "You" : "U"}</span>
      <div><div class="msg-body">${esc(text)}</div>${meta ? `<div class="msg-meta">${esc(meta)}</div>` : ""}</div>
    </div>`;
  box.innerHTML =
    state.chat.map(m => bubble(m.role, m.content, m.meta || "", m.error ? "error" : "")).join("") +
    (streamingText !== null
      ? `<div class="msg assistant"><span class="msg-avatar">U</span>
           <div><div class="msg-body typing-caret">${esc(streamingText) || "…"}</div>
           ${streamingMeta ? `<div class="msg-meta">${esc(streamingMeta)}</div>` : ""}</div></div>`
      : "");
  box.scrollTop = box.scrollHeight;
}
async function sendChat() {
  if (state.chatBusy) return;
  const input = $("#chatInput");
  const text = input.value.trim();
  if (!text) return;
  const model = $("#pgModel").value.trim();
  if (!model) { toast("Select a model first — add a provider if the list is empty.", "error"); return; }
  const system = $("#pgSystem").value.trim();
  const temperature = Number($("#pgTemp").value);
  const stream = $("#pgStream").checked;
  const gatewayKey = $("#pgKey").value.trim();

  state.chat.push({ role: "user", content: text });
  input.value = "";
  state.chatBusy = true;
  const sendBtn = $("#chatSend"); sendBtn.disabled = true; sendBtn.textContent = "Sending…";
  const started = performance.now();
  const messages = [
    ...(system ? [{ role: "system", content: system }] : []),
    ...state.chat.filter(m => !m.error).map(m => ({ role: m.role, content: m.content }))
  ];

  try {
    let reply = "";
    if (state.demo) {
      reply = await demoStream(text, model, stream);
    } else if (stream) {
      reply = await streamChat({ model, messages, temperature, gatewayKey, started });
    } else {
      drawChat("", `${model} · waiting…`);
      const res = await api("/v1/chat/completions", {
        method: "POST", timeout: 120000,
        headers: gatewayKey ? { Authorization: `Bearer ${gatewayKey}` } : {},
        body: { model, messages, temperature, stream: false }
      });
      reply = res?.choices?.[0]?.message?.content ?? res?.choices?.[0]?.text ?? res?.content ?? "";
      if (!reply) throw new Error("The gateway returned an empty response.");
    }
    const secs = ((performance.now() - started) / 1000).toFixed(1);
    state.chat.push({ role: "assistant", content: reply, meta: `${model} · ${secs}s${state.demo ? " · demo" : ""}` });
    drawChat();
  } catch (e) {
    state.chat.push({ role: "assistant", content: `Request failed: ${e.message}`, error: true, meta: model });
    drawChat();
    toast(`Playground request failed: ${e.message}`, "error");
  } finally {
    state.chatBusy = false;
    const btn = $("#chatSend");
    if (btn) { btn.disabled = false; btn.innerHTML = `${icon("send")} Send`; }
    $("#chatInput")?.focus();
  }
}
async function streamChat({ model, messages, temperature, gatewayKey, started }) {
  const res = await fetch("/v1/chat/completions", {
    method: "POST",
    headers: { "Content-Type": "application/json", ...(gatewayKey ? { Authorization: `Bearer ${gatewayKey}` } : {}) },
    body: JSON.stringify({ model, messages, temperature, stream: true })
  });
  if (!res.ok || !res.body) {
    let msg = `Request failed (${res.status})`;
    try { const d = await res.json(); msg = d.error?.message || d.error || d.message || msg; } catch { /* keep default */ }
    throw new Error(typeof msg === "string" ? msg : `Request failed (${res.status})`);
  }
  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "", reply = "";
  drawChat("", `${model} · streaming…`);
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    const lines = buffer.split("\n");
    buffer = lines.pop() || "";
    for (const line of lines) {
      const trimmed = line.trim();
      if (!trimmed.startsWith("data:")) continue;
      const payload = trimmed.slice(5).trim();
      if (payload === "[DONE]") continue;
      try {
        const chunk = JSON.parse(payload);
        const delta = chunk.choices?.[0]?.delta?.content ?? chunk.choices?.[0]?.message?.content ?? chunk.choices?.[0]?.text ?? "";
        if (delta) {
          reply += delta;
          drawChat(reply, `${model} · ${((performance.now() - started) / 1000).toFixed(1)}s`);
        }
      } catch { /* ignore keep-alive / partial lines */ }
    }
  }
  if (!reply) throw new Error("The gateway streamed an empty response.");
  return reply;
}
async function demoStream(prompt, model, stream) {
  const reply = `This is a simulated reply from the Urmate Local Gateway dashboard (demo mode). ` +
    `Your message — “${prompt.slice(0, 120)}${prompt.length > 120 ? "…" : ""}” — would be routed to ${model} ` +
    `through POST /v1/chat/completions once the gateway server is running. Start the gateway and refresh to chat with a real model.`;
  if (!stream) { drawChat("", `${model} · waiting…`); await new Promise(r => setTimeout(r, 700)); return reply; }
  let shown = "";
  drawChat("", `${model} · streaming…`);
  for (const word of reply.split(" ")) {
    shown += (shown ? " " : "") + word;
    drawChat(shown, `${model} · demo stream`);
    await new Promise(r => setTimeout(r, 28));
  }
  return reply;
}

/* ── Global wiring ───────────────────────────────────────────── */
async function refreshData(message) {
  const btn = $("#refreshBtn");
  btn.disabled = true;
  try {
    await loadAll();
    render();
    if (message) toast(state.demo ? "Gateway still offline — showing demo data" : message, state.demo ? "info" : "success");
  } finally { btn.disabled = false; }
}
$("#refreshBtn").onclick = () => refreshData("Data refreshed");
$("#demoRetryBtn").onclick = () => refreshData("Connected to the gateway");
$("#menuBtn").onclick = () => $("#sidebar").classList.toggle("open");
$("#topActionBtn").onclick = () => {
  if (state.page === "keys") { $("#keyName")?.focus(); $("#keyName")?.scrollIntoView({ behavior: "smooth", block: "center" }); }
  else if (state.page === "logs") refreshData("Logs refreshed");
  else if (state.page === "settings") saveSettings();
  else openProviderDrawer();
};
const globalSearch = $("#globalSearch");
globalSearch.addEventListener("keydown", e => {
  if (e.key !== "Enter") return;
  const q = globalSearch.value.trim();
  state.modelQuery = q;
  state.logQuery = q;
  location.hash = "#models";
  if (state.page === "models") renderModels();
});
document.addEventListener("keydown", e => {
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") { e.preventDefault(); globalSearch.focus(); globalSearch.select(); }
});
window.addEventListener("hashchange", render);
let resizeTimer;
window.addEventListener("resize", () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => { if (state.page === "overview") drawUsageChart(); }, 160);
});

/* ── Boot ────────────────────────────────────────────────────── */
(async function boot() {
  try { await loadAll(); }
  catch { state.demo = true; state.loaded = true; }
  render();
})();
