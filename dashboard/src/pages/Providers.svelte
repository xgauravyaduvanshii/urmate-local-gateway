<script>
  import { onMount, onDestroy } from 'svelte';
  import { api, pingModel, copyText, fmt, compact, ago, mutate } from '../lib/api.js';
  let { data, toast, refresh } = $props();

  const ADAPTERS = ['openai-chat', 'anthropic', 'responses', 'gemini', 'acp', 'freemodels'];
  const AUTH_STYLES = [
    ['', 'Auto (adapter default)'], ['bearer', 'Bearer token'], ['x-api-key', 'x-api-key header'],
    ['api-key', 'api-key header'], ['azure-api-key', 'Azure api-key'], ['goog-api-key', 'x-goog-api-key'],
    ['bedrock-bearer', 'Bedrock bearer'], ['vertex-bearer', 'Vertex bearer'], ['none', 'No auth']
  ];
  // Presets with a genuine free tier (no card / free quota). A preset's own
  // category/tier field wins over this list when the backend provides one.
  const FREE_IDS = new Set(['fmodels', 'groq', 'cerebras', 'sambanova', 'gemini', 'gemini-openai',
    'cloudflare-workers-ai', 'github-models', 'huggingface', 'openrouter', 'mistral',
    'siliconflow', 'nvidia-nim', 'chutes', 'deepinfra', 'novita', 'hyperbolic', 'ollama-cloud']);
  // OAuth sign-in ids that satisfy a differently-named API provider.
  const OAUTH_ALIAS = {
    chatgpt: ['openai', 'openai-responses'], 'chatgpt-codex': ['openai', 'openai-responses'],
    'google-gemini': ['gemini', 'gemini-openai'], 'google-antigravity': ['gemini', 'gemini-openai'],
    'xai-grok': ['xai'], 'kimi-code': ['kimi'], 'qwen-code': ['qwen'], anthropic2: ['anthropic']
  };

  let query = $state(''), listFilter = $state('all'); // all|ready|needs|disabled
  let selectedId = $state(''), detailTab = $state('overview');
  let busy = $state('');
  let testResults = $state({});   // providerId -> {ok, latencyMs, models, error, ts}
  let modelTests = $state({});    // provider/model -> {ok, latencyMs, error, ts}
  let testModelSel = $state('');

  // ---- OAuth (real backend: /api/oauth*) ----------------------------------
  // No local/demo stand-ins: every state shown here comes from
  // GET /api/oauth, and every action calls the gateway. If the gateway is
  // unreachable the panel says so instead of pretending.
  let oauthProviders = $state([]);
  let oauthLive = $state(false);
  let oauthLoading = $state(true);
  let oauthError = $state('');
  let oauthDrawer = $state(null); // {mode:'add'|'edit', form, error, preset}
  let waitingFor = $state(''); // provider id whose PKCE sign-in we poll for
  let authLink = $state(null); // {id, url} fallback when the popup is blocked
  let deviceFlow = $state(null); // {providerId, name, userCode, verificationUrl, expiresAt, status, error}
  let waitTimer = null, deviceTimer = null, deviceCode = '';
  let manualPaste = $state({}); // provider id -> pasted redirect URL / code / token
  let manageOauthId = $state('');
  let oauthQuery = $state('');
  let claudeWarn = $state(null); // {provider, action:'connect'|'device'} pending confirmation

  const redirectHint = `http://127.0.0.1:${location.port || '20200'}/api/oauth/callback`;

  async function loadOAuth() {
    oauthLoading = true;
    try {
      const r = await api.raw('GET', '/api/oauth');
      oauthProviders = r?.providers || [];
      oauthLive = true; oauthError = '';
    } catch (e) {
      oauthProviders = []; oauthLive = false;
      oauthError = `Could not load OAuth providers from the gateway (${e.message}). ` +
        'OAuth needs the live gateway — nothing is shown or faked while it is unreachable.';
    } finally { oauthLoading = false; }
  }

  function stopWaiting() {
    if (waitTimer) clearInterval(waitTimer);
    waitTimer = null; waitingFor = '';
  }
  // After opening the provider sign-in tab, poll the gateway until the
  // callback has stored a token (or ~3 minutes pass).
  function pollUntilConnected(id) {
    stopWaiting(); waitingFor = id;
    let tries = 0;
    waitTimer = setInterval(async () => {
      if (++tries > 60) { stopWaiting(); return; }
      try {
        const r = await api.raw('GET', '/api/oauth');
        oauthProviders = r?.providers || oauthProviders;
        if (oauthProviders.find((p) => p.id === id)?.connected) {
          stopWaiting(); authLink = null;
          toast(`${id} OAuth connected`);
          refresh?.();
        }
      } catch { /* keep polling; the manual Check button reports errors */ }
    }, 3000);
  }

  // Open sign-in in the system default browser via the gateway
  // (the desktop webview blocks window.open popups). Falls back to
  // window.open, and the sign-in link always remains copyable.
  async function openExternal(url) {
    try {
      await api.raw('POST', '/api/open-external', { url });
      return true;
    } catch {
      return !!window.open(url, '_blank', 'noopener');
    }
  }

  async function oauthConnect(p) {
    busy = `oauth:${p.id}:connect`;
    try {
      // Loopback dashboard: normalize to the 127.0.0.1 redirect URI shown
      // in the panel (with the dashboard's real port, which may differ
      // from config). Remote/tunnel dashboard: the callback must come
      // back to the origin the browser can actually reach.
      const loopback = ['localhost', '127.0.0.1', '::1'].includes(location.hostname);
      const r = await api.raw('POST', '/api/oauth/start', {
        provider: p.id,
        redirectUri: loopback ? redirectHint : `${location.origin}/api/oauth/callback`
      });
      const url = r?.authUrl || '';
      if (!/^https?:\/\//.test(url)) throw new Error('Gateway returned no sign-in URL');
      authLink = { id: p.id, url };
      manageOauthId = p.id;
      if (r?.deviceCode) { // Cursor poll flow
        deviceCode = r.deviceCode;
        deviceFlow = { providerId: p.id, name: p.name, userCode: 'Approve in the Cursor tab',
          verificationUrl: url, expiresAt: Date.now() + 900000,
          status: 'Waiting for Cursor approval…', error: '' };
        stopDevicePoll();
        deviceTimer = setInterval(() => pollDevice(p, true), 3000);
      }
      const opened = await openExternal(url);
      toast(opened ? `Opening ${p.name} sign-in in your browser…` : 'Could not open a browser — copy the sign-in link below');
      pollUntilConnected(p.id);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }

  function stopDevicePoll() {
    if (deviceTimer) clearInterval(deviceTimer);
    deviceTimer = null;
  }
  function cancelDeviceFlow() { stopDevicePoll(); deviceFlow = null; deviceCode = ''; }

  async function oauthDevice(p) {
    busy = `oauth:${p.id}:device`;
    try {
      const r = await api.raw('POST', '/api/oauth/device', { provider: p.id });
      deviceCode = r?.device_code || '';
      const userCode = r?.user_code || '';
      if (!deviceCode || !userCode) throw new Error(r?.error_description || r?.error || 'Provider returned no device code');
      const verificationUrl = r.verification_uri_complete || r.verification_uri || r.verification_url || '';
      const intervalSec = Math.max(5, Number(r.interval) || 5);
      deviceFlow = {
        providerId: p.id, name: p.name, userCode,
        verificationUrl: /^https?:\/\//.test(verificationUrl) ? verificationUrl : '',
        expiresAt: Date.now() + (Number(r.expires_in) || 900) * 1000,
        status: 'Waiting for you to enter the code…', error: ''
      };
      manageOauthId = p.id;
      stopDevicePoll();
      if (deviceFlow.verificationUrl) await openExternal(deviceFlow.verificationUrl);
      deviceTimer = setInterval(() => pollDevice(p, true), intervalSec * 1000);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }

  async function pollDevice(p, auto = false) {
    if (!deviceFlow || deviceFlow.providerId !== p.id || !deviceCode) return;
    if (Date.now() > deviceFlow.expiresAt) {
      stopDevicePoll();
      deviceFlow = { ...deviceFlow, status: '', error: 'Device code expired — start the device flow again.' };
      return;
    }
    if (!auto) busy = `oauth:${p.id}:poll`;
    try {
      const r = await api.raw('POST', '/api/oauth/device/poll', { provider: p.id, deviceCode });
      if (r?.ok && r?.connected) {
        cancelDeviceFlow();
        await loadOAuth();
        refresh?.();
        toast(`${p.name} OAuth connected`);
      } else if (r?.pending) {
        deviceFlow = { ...deviceFlow, status: 'Waiting for you to enter the code…' };
      } else {
        stopDevicePoll();
        deviceFlow = { ...deviceFlow, status: '', error: r?.error || 'Device sign-in was rejected.' };
      }
    } catch (e) {
      stopDevicePoll();
      deviceFlow = { ...deviceFlow, status: '', error: e.message };
    } finally { if (!auto) busy = ''; }
  }

  async function oauthManual(p) {
    const value = (manualPaste[p.id] || '').trim();
    if (!value) { toast('Paste the redirect URL, code or token first', true); return; }
    busy = `oauth:${p.id}:manual`;
    try {
      await api.raw('POST', '/api/oauth/manual', { provider: p.id, value });
      manualPaste = { ...manualPaste, [p.id]: '' };
      stopWaiting();
      if (authLink?.id === p.id) authLink = null;
      await loadOAuth(); refresh?.();
      toast(`${p.name} OAuth connected`);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }
  async function oauthRefresh(p) {
    busy = `oauth:${p.id}:refresh`;
    try {
      const r = await api.raw('POST', '/api/oauth/refresh', { provider: p.id });
      await loadOAuth();
      toast(`${p.name} token refreshed${r?.expiresIn ? ` · expires in ${r.expiresIn}s` : ''}`);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }

  async function oauthDisconnect(p) {
    const shared = p.sharedLogin && p.siblingGroup
      ? ` This login is shared with sibling group "${p.siblingGroup}", so those providers disconnect too.` : '';
    if (!confirm(`Disconnect ${p.name}? The stored OAuth token is deleted from this gateway.${shared}`)) return;
    busy = `oauth:${p.id}:disconnect`;
    try {
      await api.raw('POST', '/api/oauth/disconnect', { provider: p.id });
      if (deviceFlow?.providerId === p.id) cancelDeviceFlow();
      if (waitingFor === p.id) stopWaiting();
      await loadOAuth();
      toast(`${p.name} OAuth disconnected`);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }

  async function oauthRemove(p) {
    const question = p.overridden
      ? `Remove your override for "${p.name}" and revert to the built-in preset? Your stored token is kept.`
      : `Remove the OAuth configuration for "${p.name}"? Its stored token is deleted too (unless a sibling still shares it).`;
    if (!confirm(question)) return;
    busy = `oauth:${p.id}:remove`;
    try {
      await api.raw('DELETE', `/api/oauth/providers/${encodeURIComponent(p.id)}`);
      if (deviceFlow?.providerId === p.id) cancelDeviceFlow();
      await loadOAuth();
      toast(p.overridden ? `${p.name} reverted to the built-in preset` : `${p.name} OAuth configuration removed`);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }

  const blankOAuthForm = () => ({
    id: '', name: '', authUrl: '', tokenUrl: '', deviceUrl: '',
    clientId: '', scopes: '', clientSecretEnv: ''
  });
  function openOAuthAdd() { oauthDrawer = { mode: 'add', form: blankOAuthForm(), error: '' }; }
  function openOAuthEdit(p) {
    oauthDrawer = { mode: 'edit', error: '', preset: p.builtIn ? p : null, form: {
      id: p.id, name: p.name, authUrl: p.authUrl || '', tokenUrl: p.tokenUrl || '',
      deviceUrl: p.deviceUrl || '', clientId: p.clientId || '',
      scopes: (p.scopes || []).join(' '), clientSecretEnv: p.clientSecretEnv || ''
    } };
  }
  function oauthFormError(f, mode) {
    if (!f.name.trim()) return 'Name is required.';
    if (mode === 'add' && f.id.trim() && !/^[a-z0-9][a-z0-9_-]{0,63}$/.test(f.id.trim()))
      return 'ID must be lowercase letters, digits, "-" or "_".';
    for (const [label, value, required] of [
      ['Authorization URL', f.authUrl, !f.deviceUrl.trim()], ['Token URL', f.tokenUrl, true],
      ['Device URL', f.deviceUrl, false]]) {
      const v = value.trim();
      if (!v) { if (required) return `${label} is required.`; continue; }
      let u; try { u = new URL(v); } catch { return `${label} is not a valid URL.`; }
      const loopback = ['localhost', '127.0.0.1', '::1'].includes(u.hostname);
      if (u.protocol !== 'https:' && !(u.protocol === 'http:' && loopback))
        return `${label} must use https:// (http:// only for localhost).`;
      if (u.username || u.password) return `${label} must not embed credentials.`;
    }
    if (f.id !== 'openrouter' && (!f.clientId.trim() || /\s/.test(f.clientId.trim())))
      return 'Client ID is required and must not contain spaces.';
    const env = f.clientSecretEnv.trim();
    if (env && !/^[A-Za-z_][A-Za-z0-9_]*$/.test(env))
      return 'Client secret env must be a variable name like MY_PROVIDER_SECRET — never paste the secret itself.';
    return '';
  }
  async function saveOAuth() {
    const { mode, form: f } = oauthDrawer;
    const error = oauthFormError(f, mode);
    if (error) { oauthDrawer = { ...oauthDrawer, error }; return; }
    busy = 'oauth:save';
    try {
      const body = {
        ...(mode === 'add' && f.id.trim() ? { id: f.id.trim() } : {}),
        name: f.name.trim(), authUrl: f.authUrl.trim(), tokenUrl: f.tokenUrl.trim(),
        deviceUrl: f.deviceUrl.trim(), clientId: f.clientId.trim(),
        scopes: f.scopes.split(/[\s,]+/).map((s) => s.trim()).filter(Boolean),
        clientSecretEnv: f.clientSecretEnv.trim()
      };
      if (mode === 'edit') await api.raw('PUT', `/api/oauth/providers/${encodeURIComponent(f.id)}`, body);
      else await api.raw('POST', '/api/oauth/providers', body);
      oauthDrawer = null;
      await loadOAuth();
      toast(mode === 'edit' ? 'OAuth provider updated' : 'OAuth provider added — now log in');
    } catch (e) { oauthDrawer = { ...oauthDrawer, error: e.message }; }
    finally { busy = ''; }
  }

  // Claude subscription gate: every Anthropic/Claude connect path (Log in,
  // Add account, reconnect, device/browser) passes through here first.
  const isClaudeOAuth = (p) =>
    /^anthropic/.test(p.id || '') || /claude|anthropic/i.test(p.name || '');
  function startOAuth(p, action = 'connect') {
    if (!p.connectable) { openOAuthEdit(p); return; }
    if (isClaudeOAuth(p)) { claudeWarn = { provider: p, action }; return; }
    if (action === 'device') oauthDevice(p); else oauthConnect(p);
  }
  function confirmClaude() {
    const { provider: p, action } = claudeWarn;
    claudeWarn = null;
    if (action === 'device') oauthDevice(p); else oauthConnect(p);
  }
  // Preferred entry point for a row's Log in / Add account button.
  const oauthPrimary = (p) =>
    startOAuth(p, p.preferredFlow === 'device' ? 'device' : 'connect');

  // ---- Quota / usage / accounts (live endpoints, honest fallbacks) --------
  let quotaRaw = $state(null), usageRaw = $state(null);
  let accountsRaw = $state(null), accountsError = $state('');
  let extrasLoading = $state(true);

  async function loadExtras() {
    extrasLoading = true;
    const [q, u, a] = await Promise.allSettled([
      api.raw('GET', '/api/quota'), api.raw('GET', '/api/usage'), api.raw('GET', '/api/accounts')
    ]);
    quotaRaw = q.status === 'fulfilled' ? q.value : null;
    usageRaw = u.status === 'fulfilled' ? u.value : null;
    if (a.status === 'fulfilled') { accountsRaw = a.value; accountsError = ''; }
    else { accountsRaw = null; accountsError = a.reason?.message || 'unreachable'; }
    extrasLoading = false;
  }
  onMount(() => { loadOAuth(); loadExtras(); });
  onDestroy(() => { stopWaiting(); stopDevicePoll(); });

  const asArr = (v) => (Array.isArray(v) ? v : []);
  const num = (v) => (v == null || isNaN(Number(v)) ? null : Number(v));
  const isLocalUrl = (url) => /localhost|127\.0\.0\.1|\[::1\]/.test(url || '');
  const presetOf = (p) => data.presets.find((x) => x.id === (p.presetId || p.id)) || null;
  const isLocal = (p) => isLocalUrl(p.baseUrl) || presetOf(p)?.category === 'local';
  const defaultModel = $derived(data.settings?.defaultModel || data.settings?.settings?.defaultModel || '');

  function oauthFor(p) {
    return oauthProviders.filter((o) =>
      o.id === p.id || o.id === p.presetId ||
      (OAUTH_ALIAS[o.id] || []).includes(p.id) || (OAUTH_ALIAS[o.id] || []).includes(p.presetId) ||
      (p.siblingGroup && o.siblingGroup && o.siblingGroup === p.siblingGroup));
  }
  const hasAuth = (p) =>
    !!(p.hasApiKey || p.hasKey || p.apiKeyCount > 0 || p.envKeySet ||
       p.authStyle === 'none' || oauthFor(p).some((o) => o.connected));
  const needsKey = (p) => {
    const preset = presetOf(p);
    if (preset) return preset.requiresApiKey !== false;
    return !isLocal(p);
  };
  const isPaused = (p) =>
    !!p.paused || (p.pausedUntilUnix && p.pausedUntilUnix * 1000 > Date.now());
  // ready | needs (setup) | disabled — one status drives dots, chips, counts.
  function statusOf(p) {
    if (!p.enabled) return { key: 'disabled', label: 'Disabled' };
    if (isPaused(p)) return { key: 'needs', label: 'Paused' };
    if (needsKey(p) && !hasAuth(p)) return { key: 'needs', label: 'Needs API key' };
    if (!(p.models || []).length) return { key: 'needs', label: 'No models' };
    return { key: 'ready', label: 'Ready' };
  }
  const counts = $derived.by(() => {
    const c = { ready: 0, needs: 0, disabled: 0, total: data.providers.length };
    for (const p of data.providers) c[statusOf(p).key]++;
    return c;
  });
  const filteredProviders = $derived(data.providers.filter((p) =>
    (listFilter === 'all' || statusOf(p).key === listFilter) &&
    (!query || `${p.name} ${p.id} ${p.adapter} ${(p.models || []).join(' ')}`
      .toLowerCase().includes(query.toLowerCase()))));
  const selected = $derived(data.providers.find((p) => p.id === selectedId) || null);

  // Usage normalised to a provider-id map from /api/usage (map or array),
  // falling back to per-provider usage / overview data when unavailable.
  const usageByProvider = $derived.by(() => {
    const out = {};
    const src = usageRaw?.byProvider;
    if (Array.isArray(src)) for (const r of src) if (r?.id) out[r.id] = r;
    else if (src && typeof src === 'object')
      for (const [id, r] of Object.entries(src)) out[id] = { id, ...r };
    if (!Object.keys(out).length) {
      for (const p of data.providers) if (p.usage) out[p.id] = { id: p.id, ...p.usage };
    }
    return out;
  });
  const usageOf = (p) => usageByProvider[p.id] || usageByProvider[p.presetId] || null;

  const recentEntries = $derived.by(() => {
    const raw = asArr(usageRaw?.recent).length ? usageRaw.recent
      : asArr(usageRaw?.entries).length ? usageRaw.entries
      : asArr(data.overview?.recent).length ? data.overview.recent
      : asArr(data.logs);
    return raw.map((e) => {
      const model = e.displayModel || e.model || '';
      const providerId = e.provider || e.providerId ||
        (model.includes('/') ? model.split('/')[0] : '');
      return { providerId, model, ts: e.ts || e.time || e.at || '',
        status: e.status ?? 200, latencyMs: e.latencyMs, totalTokens: e.totalTokens };
    }).filter((e) => e.model || e.providerId);
  });
  const recentlyUsed = $derived.by(() => {
    const seen = new Set(), out = [];
    for (const e of recentEntries) {
      const k = `${e.providerId}/${e.model}`;
      if (seen.has(k)) continue;
      seen.add(k); out.push(e);
      if (out.length >= 8) break;
    }
    return out;
  });

  // Rate-limit bars from whatever shape /api/quota returns:
  //  - rolling windows {windows:{fiveHour,weekly,monthly30d:{…,*Limit,*PercentUsed}}}
  //  - entry lists [{provider,label,used,limit,unit,resetsAt}] (also under
  //    quotas/items/providers/accounts, each optionally with windows/limits)
  // Falls back to usage share bars when no limits are configured.
  const WINDOW_LABELS = { fiveHour: '5-hour', weekly: 'Weekly', monthly30d: 'Monthly (30d)',
    daily: 'Daily', monthly: 'Monthly', hourly: 'Hourly' };
  function barFrom(label, used, limit, pct, unit, resetsAt, providerId) {
    const u = num(used), l = num(limit);
    let percent = num(pct);
    if (percent == null && u != null && l) percent = (u / l) * 100;
    if (percent != null && percent <= 1 && l == null && u == null) percent *= 100;
    return { label, used: u, limit: l, unit: unit || '',
      resetsAt: resetsAt && !isNaN(Date.parse(resetsAt)) ? resetsAt : '',
      providerId: providerId || '', percent: percent == null ? null : Math.min(100, Math.max(0, percent)) };
  }
  function quotaBarsFor(providerId = '') {
    const bars = [];
    const pushEntry = (e, labelPrefix = '') => {
      if (!e || typeof e !== 'object') return;
      const pid = e.provider || e.providerId || e.id || '';
      const name = e.label || e.name || pid;
      const subs = [...asArr(e.windows), ...asArr(e.limits), ...asArr(e.rateLimits), ...asArr(e.quotas)];
      const windowKeys = Object.keys(WINDOW_LABELS).filter((k) => e[k] && typeof e[k] === 'object');
      if (subs.length || windowKeys.length) {
        for (const s of subs) pushEntry({ provider: pid, ...s }, name ? `${name} · ` : labelPrefix);
        for (const k of windowKeys)
          pushEntry({ provider: pid, label: WINDOW_LABELS[k], ...e[k] }, name ? `${name} · ` : labelPrefix);
        return;
      }
      const pct = e.percentUsed ?? e.usedPercent ?? e.utilization ??
        (e.remainingPercent != null ? 100 - e.remainingPercent : null);
      if (e.used == null && pct == null && e.totalTokens == null && e.requests == null) return;
      bars.push(barFrom(`${labelPrefix}${name || 'Quota'}`,
        e.used ?? e.totalTokens ?? e.requests, e.limit ?? e.totalTokensLimit ?? e.requestsLimit,
        pct, e.unit || (e.totalTokens != null ? 'tokens' : ''), e.resetsAt || e.resetAt, pid));
    };
    if (Array.isArray(quotaRaw)) quotaRaw.forEach((e) => pushEntry(e));
    else if (quotaRaw && typeof quotaRaw === 'object') {
      for (const k of ['quotas', 'items', 'providers', 'accounts', 'rateLimits'])
        asArr(quotaRaw[k]).forEach((e) => pushEntry(e));
      if (quotaRaw.windows && typeof quotaRaw.windows === 'object') {
        const monthlyTokens = num(quotaRaw.windows.monthly30d?.totalTokens) || 0;
        for (const [k, w] of Object.entries(quotaRaw.windows)) {
          if (!w || typeof w !== 'object') continue;
          const metric = ['totalTokens', 'requests', 'costUsd']
            .find((m) => w[`${m}Limit`] != null) || 'totalTokens';
          const bp = w.byProvider;
          const rows = Array.isArray(bp) ? bp
            : bp && typeof bp === 'object' ? Object.entries(bp).map(([id, r]) => ({ id, ...r })) : [];
          const mine = providerId ? rows.filter((r) => r.id === providerId) : [];
          if (!mine.length) {
            const pct = w[`${metric}PercentUsed`] ??
              (metric === 'totalTokens' && monthlyTokens > 0
                ? ((w.totalTokens || 0) / monthlyTokens) * 100 : null);
            bars.push(barFrom(`${WINDOW_LABELS[k] || k} · ${metric === 'costUsd' ? 'cost' : metric === 'requests' ? 'requests' : 'tokens'}${providerId ? ' (all providers)' : ''}`,
              w[metric], w[`${metric}Limit`], pct,
              metric === 'costUsd' ? 'USD' : metric, '', ''));
          }
          for (const r of mine)
            bars.push(barFrom(`${WINDOW_LABELS[k] || k} · ${providerName(r.id)}`,
              r.totalTokens ?? r.requests, null,
              monthlyTokens > 0 && r.totalTokens != null ? (r.totalTokens / monthlyTokens) * 100 : null,
              'tokens', '', r.id));
        }
      }
    }
    let out = bars.filter((b) => b.used != null || b.percent != null);
    if (providerId) out = out.filter((b) => !b.providerId || b.providerId === providerId);
    // No limits anywhere -> show usage share instead of inventing a limit.
    if (!out.length) {
      const rows = Object.values(usageByProvider)
        .filter((r) => !providerId || r.id === providerId)
        .sort((a, b) => (b.totalTokens || b.requests || 0) - (a.totalTokens || a.requests || 0));
      const max = Math.max(1, ...rows.map((r) => r.totalTokens || r.requests || 0));
      const share = rows.slice(0, 6).map((r) => barFrom(
        data.providers.find((p) => p.id === r.id)?.name || r.id,
        r.totalTokens ?? r.requests, null,
        ((r.totalTokens || r.requests || 0) / max) * 100,
        r.totalTokens != null ? 'tokens' : 'requests', '', r.id));
      if (share.length) return { bars: share, source: 'usage' };
    }
    return { bars: out.slice(0, 8), source: out.length ? 'quota' : 'none' };
  }
  const overviewBars = $derived(quotaBarsFor(''));
  const barText = (b) => {
    const f = (v) => b.unit === 'USD' ? `$${Number(v).toFixed(2)}` : compact(v);
    if (b.used != null && b.limit) return `${f(b.used)} / ${f(b.limit)}${b.unit && b.unit !== 'USD' ? ` ${b.unit}` : ''}`;
    if (b.used != null) return `${f(b.used)}${b.unit && b.unit !== 'USD' ? ` ${b.unit}` : ''}${b.percent != null ? ` · ${Math.round(b.percent)}%` : ''}`;
    return b.percent != null ? `${Math.round(b.percent)}% used` : '';
  };

  // Accounts from /api/accounts (list under accounts/items/data, or a bare
  // array). Each account: {id, provider|providerId, alias|name|email,
  // status, paused, quota(s), …} — parsed defensively, never invented.
  const allAccounts = $derived.by(() => {
    const list = Array.isArray(accountsRaw) ? accountsRaw
      : asArr(accountsRaw?.accounts).length ? accountsRaw.accounts
      : asArr(accountsRaw?.items).length ? accountsRaw.items
      : asArr(accountsRaw?.data);
    return list.filter((a) => a && typeof a === 'object');
  });
  const accountProviderId = (a) => a.provider || a.providerId || a.provider_id || '';
  const accountLabel = (a) => a.alias || a.name || a.email || a.label || a.id || 'Account';
  const accountsFor = (p) => allAccounts.filter((a) =>
    accountProviderId(a) === p.id || accountProviderId(a) === p.presetId || a.id === p.id);
  const accountQuotaBars = (a) => {
    const bars = [];
    const q = a.quota;
    if (q && typeof q === 'object' && !Array.isArray(q)) {
      if (q.windows && typeof q.windows === 'object') {
        for (const [k, w] of Object.entries(q.windows)) {
          if (!w || typeof w !== 'object') continue;
          if (w.totalTokens == null && w.percentUsed == null) continue;
          bars.push(barFrom(WINDOW_LABELS[k] || k, w.totalTokens ?? w.requests, null,
            w.percentUsed, 'tokens', '', accountProviderId(a)));
        }
      }
      if (!bars.length && q.percentUsed != null)
        bars.push(barFrom('Quota used', null, null, q.percentUsed, '', '', accountProviderId(a)));
      if (bars.length) return bars;
    }
    const src = Array.isArray(q) ? q : a.quotas || a.rateLimits || a.limits;
    for (const r of asArr(src)) {
      const pct = r.percentUsed ?? r.usedPercent ?? r.utilization ??
        (r.remainingPercent != null ? 100 - r.remainingPercent : null);
      if (r.used == null && pct == null) continue;
      bars.push(barFrom(r.label || r.name || 'Quota', r.used, r.limit, pct,
        r.unit || '', r.resetsAt || r.resetAt, accountProviderId(a)));
    }
    if (!bars.length && a.quotaPercent != null)
      bars.push(barFrom('Quota used', null, null, a.quotaPercent, '', '', accountProviderId(a)));
    return bars;
  };
  // ---- Selection / detail ---------------------------------------------------
  let settingsForm = $state(null);
  let customModel = $state(''), modelQuery = $state(''), showHiddenModels = $state(true);
  function selectProvider(p, tab = 'overview') {
    selectedId = p ? p.id : '';
    detailTab = tab;
    testModelSel = p?.models?.[0] || '';
    customModel = ''; modelQuery = '';
    settingsForm = p ? {
      name: p.name, adapter: p.adapter, baseUrl: p.baseUrl, apiKey: '',
      authStyle: p.authStyle || '', authHeader: p.authHeader || '',
      envKey: p.envKey || '', enabled: p.enabled,
      defaultModel: defaultModel.startsWith(`${p.id}/`)
        ? defaultModel.slice(p.id.length + 1) : (p.models?.[0] || '')
    } : null;
    resetAccountForms();
  }
  const recentFor = (p) => recentEntries.filter((e) => e.providerId === p.id).slice(0, 10);
  const providerName = (id) => data.providers.find((p) => p.id === id)?.name || id;

  function syncModels() {
    data.models = data.providers.flatMap((p) => (p.models || []).map((m) => ({
      id: `${p.id}/${m}`, model: m, providerId: p.id, providerName: p.name,
      adapter: p.adapter, enabled: p.enabled })));
  }
  async function updateProvider(p, patch, label) {
    if (data.demo) {
      const i = data.providers.findIndex((x) => x.id === p.id);
      if (i >= 0) data.providers[i] = { ...data.providers[i], ...patch,
        ...(patch.apiKey ? { hasApiKey: true, apiKeyMasked: '•••' + patch.apiKey.slice(-4) } : {}) };
      delete data.providers[i]?.apiKey;
      syncModels();
    } else {
      await api.updateProvider(p.id, patch);
      await refresh();
    }
    if (label) toast(label);
  }
  async function toggleProvider(p) {
    try {
      await updateProvider(p, { enabled: !p.enabled },
        `${p.name} ${!p.enabled ? 'enabled' : 'disabled'}`);
      if (settingsForm && selectedId === p.id) settingsForm.enabled = !p.enabled;
    } catch (e) { toast(e.message, true); }
  }
  async function removeProvider(p) {
    if (!confirm(`Delete provider "${p.name}"? Its stored API key is removed too.`)) return;
    try {
      if (data.demo) { data.providers = data.providers.filter((x) => x.id !== p.id); syncModels(); }
      else { await api.deleteProvider(p.id); await refresh(); }
      selectProvider(null);
      toast('Provider deleted');
    } catch (e) { toast(e.message, true); }
  }
  async function setDefaultModel(p, model) {
    if (!model) return toast('Pick a model first', true);
    const full = `${p.id}/${model}`;
    busy = `default:${p.id}`;
    try {
      if (data.demo) {
        data.settings.defaultModel = full;
        if (data.settings.settings) data.settings.settings.defaultModel = full;
      } else { await api.saveSettings({ defaultModel: full }); await refresh(); }
      toast(`Default model: ${full}`);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }

  // ---- Connection / model tests ---------------------------------------------
  async function testConnection(p, discover = false) {
    busy = `test:${p.id}`;
    try {
      let r;
      if (data.demo) {
        await new Promise((res) => setTimeout(res, 500));
        r = { ok: p.enabled, models: p.models || [],
          latencyMs: 18 + Math.floor(Math.random() * 120),
          error: p.enabled ? '' : 'Provider is disabled (demo)' };
      } else {
        r = await api.testProvider(p.id, discover ? { updateModels: true } : {});
      }
      testResults = { ...testResults, [p.id]: {
        ok: !!r.ok, latencyMs: r.latencyMs, models: (r.models || []).length,
        error: r.error || '', ts: Date.now() } };
      if (r.ok) {
        toast(`${p.name}: connected${r.latencyMs != null ? ` · ${r.latencyMs}ms` : ''} · ${(r.models || []).length} models${discover ? ' saved' : ''}`);
        if (!data.demo && discover) await refresh();
      } else toast(`${p.name}: ${r.error || 'connection test failed'}`, true);
      return r;
    } catch (e) {
      testResults = { ...testResults, [p.id]: { ok: false, error: e.message, ts: Date.now() } };
      toast(`${p.name}: ${e.message}`, true);
    } finally { busy = ''; }
  }
  async function testModel(p, model) {
    const full = `${p.id}/${model}`;
    busy = `ping:${full}`;
    try {
      let r;
      if (data.demo) {
        await new Promise((res) => setTimeout(res, 400));
        r = { ok: p.enabled, latencyMs: 40 + Math.floor(Math.random() * 300),
          error: p.enabled ? '' : 'Provider is disabled (demo)' };
      } else r = await pingModel(full);
      modelTests = { ...modelTests, [full]: { ...r, ts: Date.now() } };
      toast(r.ok ? `${full}: OK · ${r.latencyMs}ms` : `${full}: ${r.error || 'failed'}`, !r.ok);
      return r;
    } finally { busy = ''; }
  }
  async function testAllModels(p) {
    const models = visibleModels(p);
    if (!models.length) return toast('No visible models to test', true);
    busy = `pingall:${p.id}`;
    let ok = 0;
    try {
      for (const m of models) {
        const full = `${p.id}/${m}`;
        let r;
        if (data.demo) {
          await new Promise((res) => setTimeout(res, 250));
          r = { ok: p.enabled, latencyMs: 40 + Math.floor(Math.random() * 300) };
        } else r = await pingModel(full);
        modelTests = { ...modelTests, [full]: { ...r, ts: Date.now() } };
        if (r.ok) ok++;
      }
      toast(`${p.name}: ${ok}/${models.length} models OK`, ok !== models.length);
    } finally { busy = ''; }
  }

  // ---- Models tab: picker visibility (shared prefs with Models page) -------
  const PREF_KEY = 'ulg-model-prefs';
  let modelPrefs = $state((() => {
    try { return JSON.parse(localStorage.getItem(PREF_KEY) || '{}'); } catch { return {}; }
  })());
  const modelVisible = (p, m) => modelPrefs[`${p.id}/${m}`]?.visible ?? true;
  const visibleModels = (p) => (p.models || []).filter((m) => modelVisible(p, m));
  async function toggleModelVisible(p, m) {
    const full = `${p.id}/${m}`, visible = !modelVisible(p, m);
    modelPrefs = { ...modelPrefs, [full]: { ...(modelPrefs[full] || {}), visible } };
    try { localStorage.setItem(PREF_KEY, JSON.stringify(modelPrefs)); } catch { /* noop */ }
    if (!data.demo) await mutate(`/api/models/${encodeURIComponent(full)}`, 'PUT', { visible });
    toast(`${full} ${visible ? 'shown in' : 'hidden from'} model picker`);
  }
  async function addCustomModel(p) {
    const m = customModel.trim();
    if (!m) return toast('Enter a model id first', true);
    if ((p.models || []).includes(m)) return toast(`${m} is already on ${p.name}`, true);
    busy = `addmodel:${p.id}`;
    try {
      await updateProvider(p, { models: [...(p.models || []), m] }, `Model added: ${p.id}/${m}`);
      customModel = '';
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }
  async function removeModel(p, m) {
    if (!confirm(`Remove model "${m}" from ${p.name}?`)) return;
    try {
      await updateProvider(p, { models: (p.models || []).filter((x) => x !== m) },
        `Model removed: ${p.id}/${m}`);
    } catch (e) { toast(e.message, true); }
  }

  // ---- Settings tab ----------------------------------------------------------
  async function saveSettings(p) {
    const f = settingsForm;
    if (!f.name.trim() || !f.baseUrl.trim()) return toast('Name and Base URL are required', true);
    busy = `settings:${p.id}`;
    try {
      await updateProvider(p, {
        name: f.name.trim(), adapter: f.adapter, baseUrl: f.baseUrl.trim(),
        authStyle: f.authStyle, authHeader: f.authHeader.trim(),
        envKey: f.envKey.trim(), enabled: f.enabled,
        ...(f.apiKey.trim() ? { apiKey: f.apiKey.trim() } : {})
      }, `${p.name} settings saved`);
      f.apiKey = '';
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }

  // ---- Accounts tab (/api/accounts*) -----------------------------------------
  // Endpoints are landing alongside this page; calls try the canonical REST
  // shape first and fall back only on 404/405 (route absent), never faking
  // success. Pause/resume already exist; list is GET /api/accounts.
  let accountPanel = $state(''); // '' | 'add' | 'import'
  let accountForm = $state({ alias: '', plan: '' });
  let importText = $state(''), importError = $state('');
  let aliasDraft = $state({});
  function resetAccountForms() {
    accountPanel = ''; accountForm = { alias: '', plan: '' };
    importText = ''; importError = ''; aliasDraft = {};
  }
  async function accountsCall(calls) {
    let lastError;
    for (const [method, path, body] of calls) {
      try { return await api.raw(method, path, body); }
      catch (e) {
        lastError = e;
        if (e.status !== 404 && e.status !== 405) throw e;
      }
    }
    throw lastError;
  }
  async function afterAccountChange(label) {
    await loadExtras();
    refresh?.();
    if (label) toast(label);
  }
  async function addAccount(p) {
    const alias = accountForm.alias.trim(), plan = accountForm.plan.trim();
    if (!alias) return toast('Give the account an alias first', true);
    busy = `account:add:${p.id}`;
    try {
      await accountsCall([
        ['POST', '/api/accounts', { providerId: p.id, alias, label: alias, plan }],
        ['POST', `/api/accounts/${encodeURIComponent(p.id)}`, { alias, label: alias, plan }]
      ]);
      resetAccountForms();
      await afterAccountChange(`Account added to ${p.name}`);
    } catch (e) { toast(`Add account failed: ${e.message}`, true); } finally { busy = ''; }
  }
  function parseImport(text) {
    const parsed = JSON.parse(text);
    const list = Array.isArray(parsed) ? parsed
      : asArr(parsed.accounts).length ? parsed.accounts
      : asArr(parsed.items).length ? parsed.items
      : [parsed];
    if (!list.length || list.some((x) => !x || typeof x !== 'object'))
      throw new Error('Expected a JSON array of account objects, or {"accounts": [...]}');
    return list;
  }
  async function importAccounts(p) {
    let list;
    try { list = parseImport(importText); importError = ''; }
    catch (e) { importError = `Invalid JSON: ${e.message}`; return; }
    busy = `account:import:${p.id}`;
    try {
      const linked = list.map((x) => ({ providerId: p.id, ...x }));
      const r = await accountsCall([
        ['POST', '/api/accounts/import', { accounts: linked }],
        ['POST', '/api/accounts', { accounts: linked, import: true }]
      ]);
      resetAccountForms();
      await afterAccountChange(
        `Imported ${r?.imported ?? r?.count ?? list.length} account(s) into ${p.name}` +
        (r?.strippedSecretFields ? ` · ${r.strippedSecretFields} secret field(s) stripped, not stored` : ''));
    } catch (e) { importError = e.message; } finally { busy = ''; }
  }
  async function onImportFile(p, ev) {
    const file = ev.target.files?.[0];
    if (!file) return;
    importText = await file.text();
    importError = '';
    ev.target.value = '';
  }
  async function refreshQuotas(p, account = null) {
    busy = account ? `account:quota:${account.id}` : `account:quotas:${p.id}`;
    try {
      if (account) {
        await accountsCall([
          ['POST', '/api/accounts/refresh-quotas', { id: account.id }],
          ['POST', `/api/accounts/${encodeURIComponent(account.id)}/refresh-quota`, {}]
        ]);
      } else {
        await accountsCall([
          ['POST', '/api/accounts/refresh-quotas', {}],
          ['POST', '/api/accounts/quotas/refresh', {}],
          ['POST', '/api/quota/refresh', {}]
        ]);
      }
      await afterAccountChange('Quotas refreshed');
    } catch (e) { toast(`Refresh quotas failed: ${e.message}`, true); } finally { busy = ''; }
  }
  const accountPaused = (a) =>
    !!a.paused || (a.pausedUntilUnix && a.pausedUntilUnix * 1000 > Date.now()) ||
    /paused|disabled/i.test(a.status || '');
  async function toggleAccountPause(p, a) {
    const paused = accountPaused(a);
    busy = `account:pause:${a.id}`;
    try {
      if (paused) {
        await accountsCall([
          ['POST', `/api/accounts/${encodeURIComponent(a.id)}/resume`, {}],
          ['POST', `/api/accounts/${encodeURIComponent(a.id)}/pause`, { paused: false }]
        ]);
      } else {
        await accountsCall([
          ['POST', `/api/accounts/${encodeURIComponent(a.id)}/pause`,
            { paused: true, reason: 'manual pause' }]
        ]);
      }
      await afterAccountChange(`${accountLabel(a)} ${paused ? 'resumed' : 'paused'}`);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }
  async function testAccount(p, a) {
    busy = `account:test:${a.id}`;
    try {
      const r = await accountsCall([
        ['POST', `/api/accounts/${encodeURIComponent(a.id)}/test`, {}]
      ]);
      const ok = r?.ok !== false;
      toast(`${accountLabel(a)}: ${ok ? 'OK' : r?.error || 'test failed'}${r?.latencyMs != null ? ` · ${r.latencyMs}ms` : ''}`, !ok);
      await loadExtras();
    } catch (e) {
      if (e.status === 404 || e.status === 405) {
        toast('Account test endpoint unavailable — running provider connection test instead');
        await testConnection(p);
      } else toast(e.message, true);
    } finally { busy = ''; }
  }
  async function saveAlias(p, a) {
    const alias = (aliasDraft[a.id] ?? '').trim();
    if (!alias || alias === accountLabel(a)) { aliasDraft = { ...aliasDraft, [a.id]: undefined }; return; }
    busy = `account:alias:${a.id}`;
    try {
      await accountsCall([
        ['PUT', `/api/accounts/${encodeURIComponent(a.id)}`, { alias }],
        ['PATCH', `/api/accounts/${encodeURIComponent(a.id)}`, { alias }],
        ['POST', `/api/accounts/${encodeURIComponent(a.id)}/alias`, { alias }]
      ]);
      aliasDraft = { ...aliasDraft, [a.id]: undefined };
      await afterAccountChange(`Account renamed to ${alias}`);
    } catch (e) { toast(`Alias failed: ${e.message}`, true); } finally { busy = ''; }
  }

  // ---- Add Provider modal: Accounts / Free / Local / Paid -------------------
  let addModal = $state(null); // {tab, preset, form, error, test}
  let presetQuery = $state('');
  function openAdd(tab = 'accounts') {
    presetQuery = ''; oauthQuery = '';
    addModal = { tab, preset: null, form: null, error: '', test: null };
    loadOAuth();
  }
  const presetTier = (preset) => {
    const cat = (preset.category || preset.tier || '').toLowerCase();
    if (cat === 'local' || isLocalUrl(preset.baseUrl)) return 'local';
    if (cat === 'free' || FREE_IDS.has(preset.id)) return 'free';
    return 'paid';
  };
  const tierPresets = (tier) => data.presets.filter((preset) =>
    presetTier(preset) === tier &&
    (!presetQuery || `${preset.name} ${preset.id} ${preset.adapter} ${(preset.models || []).join(' ')}`
      .toLowerCase().includes(presetQuery.toLowerCase())));
  const shownOauth = $derived(oauthProviders.filter((p) =>
    !oauthQuery || `${p.name} ${p.id} ${p.flow}`.toLowerCase().includes(oauthQuery.toLowerCase())));
  const alreadyAdded = (preset) =>
    data.providers.some((p) => p.presetId === preset.id || p.id === preset.id);

  function openPresetForm(preset) {
    addModal = { ...addModal, preset, error: '', test: null, form: preset ? {
      name: preset.name, id: preset.id, adapter: preset.adapter, baseUrl: preset.baseUrl,
      apiKey: '', models: (preset.models || []).join('\n'), enabled: true, presetId: preset.id
    } : {
      name: '', id: '', adapter: 'openai-chat', baseUrl: '', apiKey: '',
      models: '', enabled: true, presetId: ''
    } };
  }
  const formPayload = (f) => ({
    name: f.name.trim(), ...(f.id.trim() ? { id: f.id.trim() } : {}), adapter: f.adapter,
    baseUrl: f.baseUrl.trim(), enabled: f.enabled, ...(f.presetId ? { presetId: f.presetId } : {}),
    models: f.models.split(/[\n,]/).map((s) => s.trim()).filter(Boolean),
    ...(f.apiKey.trim() ? { apiKey: f.apiKey.trim() } : {})
  });
  async function testAddForm() {
    const f = addModal.form;
    if (!f.baseUrl.trim()) { addModal = { ...addModal, error: 'Enter a Base URL first.' }; return; }
    busy = 'add:test';
    try {
      let r;
      if (data.demo) {
        await new Promise((res) => setTimeout(res, 500));
        r = { ok: true, latencyMs: 42,
          models: f.models.split(/[\n,]/).map((s) => s.trim()).filter(Boolean) };
      } else r = await api.testUnsaved(formPayload(f));
      addModal = { ...addModal, test: r, error: '' };
      if (r.ok && r.models?.length) f.models = r.models.join('\n');
    } catch (e) {
      addModal = { ...addModal, test: { ok: false, error: e.message } };
    } finally { busy = ''; }
  }
  async function saveAddForm() {
    const f = addModal.form;
    if (!f.name.trim() || !f.baseUrl.trim()) {
      addModal = { ...addModal, error: 'Name and Base URL are required.' }; return;
    }
    if (/YOUR[-_]/.test(f.baseUrl)) {
      addModal = { ...addModal, error: 'Replace the YOUR-… placeholder in the Base URL with your own value first.' };
      return;
    }
    busy = 'add:save';
    try {
      let createdId = f.id.trim();
      if (data.demo) {
        const body = formPayload(f);
        body.id = body.id || f.name.toLowerCase().replace(/[^a-z0-9]+/g, '-');
        if (data.providers.some((p) => p.id === body.id)) body.id += '-2';
        createdId = body.id;
        data.providers = [...data.providers, { ...body, hasApiKey: !!f.apiKey,
          apiKeyMasked: f.apiKey ? '•••' + f.apiKey.slice(-4) : '' }];
        delete data.providers[data.providers.length - 1].apiKey;
        syncModels();
      } else {
        const r = await api.createProvider(formPayload(f));
        createdId = r?.provider?.id || createdId;
        await refresh();
      }
      addModal = null;
      const created = data.providers.find((p) => p.id === createdId);
      if (created) selectProvider(created);
      toast(`Provider added: ${f.name.trim()}`);
    } catch (e) { addModal = { ...addModal, error: e.message }; } finally { busy = ''; }
  }
  const guideSteps = (preset) => {
    if (!preset) return [
      'Enter any OpenAI-/Anthropic-/Gemini-compatible endpoint.',
      'Paste its API key (leave blank for a keyless local server).',
      'Test the connection — models are discovered automatically.',
      'Save. Call models as "provider/model" through the gateway.'
    ];
    const steps = [];
    if (presetTier(preset) === 'local')
      steps.push(`Start ${preset.name.replace(/\s*\(.*\)$/, '')} locally and load a model.`);
    else if (preset.apiKeyUrl)
      steps.push(`Create an API key at ${preset.name} (link below) — free tier included where offered.`);
    else steps.push(`Create an API key in your ${preset.name} account.`);
    steps.push(preset.requiresApiKey === false
      ? 'No API key needed — leave the key field blank.'
      : 'Paste the key below. It is stored only in this gateway\u2019s local config.');
    if (preset.envKey)
      steps.push(`Alternative: set ${preset.envKey} in the gateway environment and leave the key blank.`);
    steps.push('Test the connection to discover models, then save.');
    return steps;
  };

  function onKeydown(e) {
    if (e.key !== 'Escape') return;
    if (claudeWarn) claudeWarn = null;
    else if (oauthDrawer) oauthDrawer = null;
    else if (addModal) addModal = null;
  }
  const copy = async (text, label = 'Copied') =>
    toast(await copyText(text) ? label : 'Copy failed');
  const initial = (name) => (name || '?').trim()[0]?.toUpperCase() || '?';
  const hostOf = (url) => { try { return new URL(url).host; } catch { return url || '—'; } };
</script>

<svelte:window onkeydown={onKeydown}/>

{#snippet bars(list)}
  <div class="pv-bars">
    {#each list as b}
      <div class="pv-bar-row">
        <div class="pv-bar-head">
          <span class="pv-ellipsis" title={b.label}>{b.label}</span>
          <span class="pv-muted pv-nowrap">{barText(b)}{#if b.resetsAt} · resets {ago(b.resetsAt) ? new Date(b.resetsAt).toLocaleString() : b.resetsAt}{/if}</span>
        </div>
        <div class="pv-bar" role="progressbar" aria-label={b.label}
          aria-valuenow={b.percent == null ? undefined : Math.round(b.percent)}
          aria-valuemin="0" aria-valuemax="100">
          <i class:hot={b.percent != null && b.percent >= 85}
             style="width:{b.percent == null ? 0 : b.percent}%"></i>
        </div>
      </div>
    {/each}
  </div>
{/snippet}

{#snippet oauthManage(p)}
  <div class="pv-oauth-manage">
    <div class="pv-meta">
      <span><b>Status</b>{p.connected ? 'Connected' : 'Not connected'}</span>
      <span><b>Flow</b><span class="mono">{p.flow}</span></span>
      {#if p.callbackPort}<span><b>Callback</b><span class="mono">{p.redirectUri}</span></span>{/if}
      <span><b>Client ID</b><span class="mono">{p.clientId || (p.flow === 'openrouter-pkce' ? 'none — no registration' : 'not set — Edit to add yours')}</span></span>
      {#if p.scopes?.length}<span><b>Scopes</b><span class="mono">{p.scopes.join(' ')}</span></span>{/if}
      {#if p.description}<span class="pv-wide">{p.description}
        {#if p.requiresOwnApp && p.setupUrl}<a href={p.setupUrl} target="_blank" rel="noopener">Register your app ↗</a>{/if}</span>{/if}
    </div>

    {#if waitingFor === p.id}
      <div class="pv-wait" role="status">
        <span>Waiting for sign-in in the other tab — checking automatically.</span>
        <span class="pv-actions">
          <button class="pv-btn sm" onclick={loadOAuth}>Check now</button>
          <button class="pv-btn sm" onclick={stopWaiting}>Stop waiting</button>
        </span>
      </div>
    {/if}

    {#if authLink?.id === p.id}
      <div class="pv-fallback">
        <label for="oauth-link-{p.id}">Sign-in link — copy it if the browser did not open</label>
        <div class="pv-inline">
          <input id="oauth-link-{p.id}" class="mono" readonly value={authLink.url}
            onclick={(e) => e.target.select()}/>
          <button class="pv-btn sm" onclick={() => copy(authLink.url, 'Sign-in link copied')}>Copy link</button>
          <a class="pv-btn sm" href={authLink.url} target="_blank" rel="noopener">Open</a>
        </div>
        <label for="oauth-paste-{p.id}">…then paste the final redirect URL or code here</label>
        <div class="pv-inline">
          <input id="oauth-paste-{p.id}" class="mono" type="password"
            placeholder="Paste redirect URL or code…" bind:value={manualPaste[p.id]}/>
          <button class="pv-btn sm primary" disabled={busy === `oauth:${p.id}:manual`}
            onclick={() => oauthManual(p)}>{busy === `oauth:${p.id}:manual` ? 'Finishing…' : 'Finish sign-in'}</button>
        </div>
      </div>
    {:else if p.flow === 'manual-token' || p.flow === 'manual-pkce'}
      <div class="pv-fallback">
        <label for="oauth-paste-{p.id}">{p.flow === 'manual-pkce'
          ? 'Paste the final redirect URL or code' : 'Paste the token shown by the provider'}</label>
        <div class="pv-inline">
          <input id="oauth-paste-{p.id}" class="mono" type="password"
            placeholder={p.flow === 'manual-pkce' ? 'Paste final redirect URL or code…' : 'Paste token…'}
            bind:value={manualPaste[p.id]}/>
          <button class="pv-btn sm primary" disabled={busy === `oauth:${p.id}:manual`}
            onclick={() => oauthManual(p)}>{busy === `oauth:${p.id}:manual` ? 'Saving…' : 'Finish sign-in'}</button>
        </div>
      </div>
    {/if}

    {#if deviceFlow?.providerId === p.id}
      <div class="pv-wait" role="status">
        <span class="pv-muted">Enter this code for {p.name}:</span>
        <span class="pv-device-code mono">{deviceFlow.userCode}</span>
        <span class="pv-actions">
          <button class="pv-btn sm" onclick={() => copy(deviceFlow.userCode, 'Code copied')}>Copy code</button>
          {#if deviceFlow.verificationUrl}
            <a class="pv-btn sm" href={deviceFlow.verificationUrl} target="_blank" rel="noopener">Open verification page</a>
          {/if}
          <button class="pv-btn sm" disabled={busy === `oauth:${p.id}:poll`} onclick={() => pollDevice(p)}>
            {busy === `oauth:${p.id}:poll` ? 'Checking…' : 'I entered it — check'}</button>
          <button class="pv-btn sm" onclick={cancelDeviceFlow}>Cancel</button>
        </span>
        {#if deviceFlow.status}<span class="pv-muted">{deviceFlow.status} Code expires {new Date(deviceFlow.expiresAt).toLocaleTimeString()}.</span>{/if}
        {#if deviceFlow.error}<span class="pv-error" role="alert">{deviceFlow.error}</span>{/if}
      </div>
    {/if}

    <div class="pv-actions">
      {#if !p.connectable}
        <button class="pv-btn sm primary" onclick={() => openOAuthEdit(p)}>Add your client ID</button>
      {:else}
        <button class="pv-btn sm primary" disabled={busy.startsWith(`oauth:${p.id}:`)}
          onclick={() => oauthPrimary(p)}>
          {busy.startsWith(`oauth:${p.id}:`) ? 'Starting…' : p.connected ? 'Add account' : 'Log in'}</button>
        {#if p.deviceFlow && p.preferredFlow !== 'device'}
          <button class="pv-btn sm" disabled={busy.startsWith(`oauth:${p.id}:`)}
            onclick={() => startOAuth(p, 'device')}>Device code</button>
        {/if}
        {#if p.browserFlow && p.preferredFlow === 'device'}
          <button class="pv-btn sm" disabled={busy.startsWith(`oauth:${p.id}:`)}
            onclick={() => startOAuth(p, 'connect')}>Browser sign-in</button>
        {/if}
      {/if}
      {#if p.connected && p.refreshable}
        <button class="pv-btn sm" disabled={busy.startsWith(`oauth:${p.id}:`)} onclick={() => oauthRefresh(p)}>
          {busy === `oauth:${p.id}:refresh` ? 'Refreshing…' : 'Refresh token'}</button>
      {/if}
      {#if p.connected}
        <button class="pv-btn sm danger" disabled={busy.startsWith(`oauth:${p.id}:`)} onclick={() => oauthDisconnect(p)}>
          {busy === `oauth:${p.id}:disconnect` ? 'Disconnecting…' : 'Disconnect'}</button>
      {/if}
      <button class="pv-btn sm" onclick={() => openOAuthEdit(p)}>Edit</button>
      {#if !p.builtIn || p.overridden}
        <button class="pv-btn sm danger" disabled={busy.startsWith(`oauth:${p.id}:`)} onclick={() => oauthRemove(p)}>
          {p.overridden ? 'Reset to preset' : 'Remove'}</button>
      {/if}
    </div>
  </div>
{/snippet}

<div class="pv">
  <!-- Left pane: provider list -->
  <aside class="pv-left" aria-label="Providers">
    <div class="pv-left-head">
      <div class="pv-search">
        <input placeholder="Search providers or models…" bind:value={query} aria-label="Search providers"/>
      </div>
      <button class="pv-btn primary" onclick={() => openAdd('accounts')}>+ Add Provider</button>
    </div>
    <div class="pv-chips" role="tablist" aria-label="Provider status filter">
      {#each [['all', `All ${counts.total}`], ['ready', `Ready ${counts.ready}`],
              ['needs', `Needs setup ${counts.needs}`], ['disabled', `Disabled ${counts.disabled}`]] as [id, label]}
        <button role="tab" aria-selected={listFilter === id}
          class:active={listFilter === id} onclick={() => (listFilter = id)}>{label}</button>
      {/each}
    </div>
    <button class="pv-row pv-overview-row" class:active={!selected} onclick={() => selectProvider(null)}>
      <span class="pv-avatar">◎</span>
      <span class="pv-row-main"><b>Overview</b><small>All providers · quotas · recent</small></span>
      <span class="pv-muted">{counts.ready}/{counts.total} ready</span>
    </button>
    <div class="pv-list">
      {#each filteredProviders as p (p.id)}
        {@const st = statusOf(p)}
        <button class="pv-row" class:active={selectedId === p.id} onclick={() => selectProvider(p)}>
          <span class="pv-avatar">{initial(p.name)}</span>
          <span class="pv-row-main">
            <b class="pv-ellipsis">{p.name}</b>
            <small class="pv-ellipsis">{p.id} · {p.adapter}{isLocal(p) ? ' · local' : ''}</small>
          </span>
          <span class="pv-row-side">
            <span class="pv-dot {st.key}" title={st.label} aria-label={st.label}></span>
            <small>{(p.models || []).length} models</small>
          </span>
        </button>
      {/each}
      {#if !filteredProviders.length}
        <div class="pv-empty">No providers match.<br/>
          <button class="pv-btn sm primary" onclick={() => openAdd('accounts')}>+ Add Provider</button></div>
      {/if}
    </div>
    <div class="pv-left-foot pv-muted">
      {oauthProviders.filter((p) => p.connected).length}/{oauthProviders.length} OAuth accounts connected
    </div>
  </aside>

  <!-- Right pane: overview or provider detail -->
  <section class="pv-right">
    {#if !selected}
      <div class="pv-head">
        <div><h2>Providers</h2>
          <p class="pv-muted">Pick a provider on the left, or add an account, free, local or paid provider.</p></div>
        <span class="pv-actions pv-push">
          <button class="pv-btn sm" disabled={extrasLoading} onclick={() => { loadExtras(); loadOAuth(); }}>
            {extrasLoading ? 'Refreshing…' : '↻ Refresh'}</button>
          <button class="pv-btn sm primary" onclick={() => openAdd('accounts')}>+ Add Provider</button>
        </span>
      </div>

      <div class="pv-tiles">
        <button class="pv-tile" onclick={() => (listFilter = 'ready')}>
          <span class="pv-dot ready"></span><b>{counts.ready}</b><small>Ready</small></button>
        <button class="pv-tile" onclick={() => (listFilter = 'needs')}>
          <span class="pv-dot needs"></span><b>{counts.needs}</b><small>Needs setup</small></button>
        <button class="pv-tile" onclick={() => (listFilter = 'disabled')}>
          <span class="pv-dot disabled"></span><b>{counts.disabled}</b><small>Disabled</small></button>
        <div class="pv-tile"><b>{data.providers.reduce((n, p) => n + (p.models || []).length, 0)}</b><small>Models</small></div>
      </div>

      <div class="pv-grid2">
        <div class="pv-card">
          <div class="pv-card-head"><h3>Rate limits</h3>
            <span class="pv-muted">{overviewBars.source === 'quota' ? 'from /api/quota'
              : overviewBars.source === 'usage' ? 'usage share — no limits configured' : ''}</span></div>
          {#if overviewBars.bars.length}
            {@render bars(overviewBars.bars)}
          {:else}
            <p class="pv-muted">No quota or usage recorded yet. Route a request through the
              gateway and limits/usage will appear here.</p>
          {/if}
        </div>
        <div class="pv-card">
          <div class="pv-card-head"><h3>Recently used</h3><span class="pv-muted">latest first</span></div>
          {#if recentlyUsed.length}
            <div class="pv-recent">
              {#each recentlyUsed as e}
                <button class="pv-recent-row"
                  onclick={() => { const p = data.providers.find((x) => x.id === e.providerId); if (p) selectProvider(p, 'usage'); }}>
                  <span class="pv-dot {e.status >= 400 ? 'needs' : 'ready'}"></span>
                  <span class="pv-row-main">
                    <b class="pv-ellipsis mono">{e.model || e.providerId}</b>
                    <small>{providerName(e.providerId)}{e.latencyMs != null ? ` · ${fmt(e.latencyMs)}ms` : ''}{e.totalTokens ? ` · ${compact(e.totalTokens)} tok` : ''}</small>
                  </span>
                  <span class="pv-muted pv-nowrap">{e.ts ? ago(e.ts) : ''}</span>
                </button>
              {/each}
            </div>
          {:else}
            <p class="pv-muted">Nothing routed yet.</p>
          {/if}
        </div>
      </div>

      {#if counts.needs}
        <div class="pv-card">
          <div class="pv-card-head"><h3>Needs setup</h3></div>
          {#each data.providers.filter((p) => statusOf(p).key === 'needs') as p (p.id)}
            <div class="pv-setup-row">
              <span class="pv-dot needs"></span>
              <span class="pv-row-main"><b>{p.name}</b><small>{statusOf(p).label}</small></span>
              <button class="pv-btn sm" onclick={() => selectProvider(p, 'settings')}>Fix in Settings</button>
              <button class="pv-btn sm" onclick={() => openAdd('accounts')}>Log in</button>
            </div>
          {/each}
        </div>
      {/if}
    {:else}
      {@const p = selected}
      {@const st = statusOf(p)}
      {@const usage = usageOf(p)}
      {@const lastTest = testResults[p.id]}
      <div class="pv-head">
        <span class="pv-avatar lg">{initial(p.name)}</span>
        <div class="pv-row-main">
          <h2 class="pv-ellipsis">{p.name}
            <span class="pv-pill {st.key}">{st.label}</span>
            {#if isLocal(p)}<span class="pv-pill grey">LOCAL</span>{/if}
            {#if !p.presetId}<span class="pv-pill red">CUSTOM</span>{/if}
          </h2>
          <p class="pv-muted pv-ellipsis mono">{p.id} · {p.adapter} · {hostOf(p.baseUrl)}</p>
        </div>
        <span class="pv-actions pv-push">
          <button class="pv-btn sm" onclick={() => selectProvider(null)}>← Overview</button>
          <button class="pv-btn sm" disabled={busy === `test:${p.id}`} onclick={() => testConnection(p)}>
            {busy === `test:${p.id}` ? 'Testing…' : 'Test connection'}</button>
          <label class="pv-switch" title={p.enabled ? 'Disable provider' : 'Enable provider'}>
            <button class="pv-toggle" class:on={p.enabled} role="switch" aria-checked={p.enabled}
              aria-label="Enable {p.name}" onclick={() => toggleProvider(p)}></button>
            {p.enabled ? 'Enabled' : 'Disabled'}
          </label>
        </span>
      </div>

      <div class="pv-tabs" role="tablist" aria-label="Provider detail">
        {#each [['overview', 'Overview'], ['models', `Models ${(p.models || []).length}`],
                ['usage', 'Usage'], ['accounts', `Accounts ${accountsFor(p).length + oauthFor(p).filter((o) => o.connected).length}`],
                ['settings', 'Settings']] as [id, label]}
          <button role="tab" aria-selected={detailTab === id}
            class:active={detailTab === id} onclick={() => (detailTab = id)}>{label}</button>
        {/each}
      </div>

      {#if detailTab === 'overview'}
        <div class="pv-tiles">
          <div class="pv-tile"><span class="pv-dot {st.key}"></span><b>{st.label}</b><small>Status</small></div>
          <div class="pv-tile"><b>{lastTest?.latencyMs != null ? `${fmt(lastTest.latencyMs)}ms` : usage?.avgLatencyMs ? `${fmt(usage.avgLatencyMs)}ms` : '—'}</b><small>{lastTest ? 'Last test latency' : 'Avg latency'}</small></div>
          <div class="pv-tile"><b>{fmt(usage?.requests ?? 0)}</b><small>Requests</small></div>
          <div class="pv-tile"><b>{fmt(usage?.errors ?? 0)}</b><small>Errors</small></div>
          <div class="pv-tile"><b>{compact(usage?.totalTokens ?? 0)}</b><small>Tokens</small></div>
          <div class="pv-tile"><b>{(p.models || []).length}</b><small>Models</small></div>
        </div>

        <div class="pv-card">
          <div class="pv-card-head"><h3>Connection</h3>
            {#if lastTest}<span class="pv-muted">last test {ago(new Date(lastTest.ts).toISOString())} ·
              {lastTest.ok ? `OK · ${lastTest.models} models discovered` : lastTest.error || 'failed'}</span>{/if}
          </div>
          <div class="pv-meta">
            <span><b>Base URL</b><span class="mono pv-ellipsis" title={p.baseUrl}>{p.baseUrl}</span>
              <button class="pv-btn sm" onclick={() => copy(p.baseUrl, 'Base URL copied')}>Copy</button></span>
            <span><b>Upstream wire</b><span class="mono">{p.adapter}</span></span>
            <span><b>Auth</b>{p.hasApiKey ? `API key ${p.apiKeyMasked || 'set'}`
              : p.envKeySet ? `env ${p.envKey}` : oauthFor(p).some((o) => o.connected) ? 'OAuth account'
              : needsKey(p) ? 'missing — add a key or log in' : 'none needed (local)'}</span>
            <span><b>Default model</b><span class="mono">{defaultModel.startsWith(`${p.id}/`) ? defaultModel : '—'}</span></span>
          </div>
          <div class="pv-actions pv-test-row">
            <button class="pv-btn sm primary" disabled={busy === `test:${p.id}`} onclick={() => testConnection(p)}>
              {busy === `test:${p.id}` ? 'Testing…' : 'Test connection'}</button>
            <button class="pv-btn sm" disabled={busy === `test:${p.id}`} onclick={() => testConnection(p, true)}>
              Discover models</button>
            <span class="pv-inline pv-grow">
              <select bind:value={testModelSel} aria-label="Model to test">
                {#each p.models || [] as m}<option value={m}>{m}</option>{/each}
              </select>
              <button class="pv-btn sm" disabled={!testModelSel || busy === `ping:${p.id}/${testModelSel}`}
                onclick={() => testModel(p, testModelSel)}>
                {busy === `ping:${p.id}/${testModelSel}` ? 'Testing…' : 'Test model'}</button>
            </span>
            <button class="pv-btn sm" disabled={busy === `pingall:${p.id}`} onclick={() => testAllModels(p)}>
              {busy === `pingall:${p.id}` ? 'Testing all…' : `Test all (${visibleModels(p).length})`}</button>
          </div>
          {#if Object.keys(modelTests).some((k) => k.startsWith(`${p.id}/`))}
            <div class="pv-model-tests">
              {#each p.models || [] as m}
                {@const r = modelTests[`${p.id}/${m}`]}
                {#if r}
                  <div class="pv-setup-row">
                    <span class="pv-dot {r.ok ? 'ready' : 'needs'}"></span>
                    <span class="pv-row-main"><b class="mono pv-ellipsis">{m}</b>
                      <small>{r.ok ? 'OK' : r.error || 'failed'}</small></span>
                    <span class="pv-muted">{r.latencyMs != null ? `${fmt(r.latencyMs)}ms` : ''}</span>
                  </div>
                {/if}
              {/each}
            </div>
          {/if}
        </div>

        {@const pb = quotaBarsFor(p.id)}
        {#if pb.bars.length}
          <div class="pv-card">
            <div class="pv-card-head"><h3>Rate limits</h3>
              <span class="pv-muted">{pb.source === 'quota' ? 'from /api/quota' : 'usage share'}</span></div>
            {@render bars(pb.bars)}
          </div>
        {/if}

      {:else if detailTab === 'models'}
        <div class="pv-card">
          <div class="pv-card-head"><h3>Models</h3>
            <span class="pv-muted">{visibleModels(p).length}/{(p.models || []).length} visible in picker</span>
            <span class="pv-actions pv-push">
              <input class="pv-mini-search" placeholder="Search models…" bind:value={modelQuery} aria-label="Search models"/>
              <label class="pv-check"><input type="checkbox" bind:checked={showHiddenModels}/> Show hidden</label>
              <button class="pv-btn sm" disabled={busy === `test:${p.id}`} onclick={() => testConnection(p, true)}>
                Discover</button>
            </span>
          </div>
          <div class="pv-model-list">
            {#each (p.models || []).filter((m) =>
              (showHiddenModels || modelVisible(p, m)) &&
              (!modelQuery || m.toLowerCase().includes(modelQuery.toLowerCase()))) as m (m)}
              {@const vis = modelVisible(p, m)}
              {@const r = modelTests[`${p.id}/${m}`]}
              <div class="pv-model-row" class:dim={!vis}>
                <span class="pv-row-main">
                  <b class="mono pv-ellipsis">{m}
                    {#if defaultModel === `${p.id}/${m}`}<span class="pv-pill red">DEFAULT</span>{/if}
                    {#if !vis}<span class="pv-pill grey">HIDDEN</span>{/if}</b>
                  <small class="mono pv-ellipsis">{p.id}/{m}{r ? ` · ${r.ok ? `OK ${fmt(r.latencyMs)}ms` : r.error || 'failed'}` : ''}</small>
                </span>
                <button class="pv-btn sm" onclick={() => copy(`${p.id}/${m}`, 'Model ID copied')}>Copy ID</button>
                <button class="pv-btn sm" disabled={busy === `ping:${p.id}/${m}`} onclick={() => testModel(p, m)}>
                  {busy === `ping:${p.id}/${m}` ? 'Testing…' : 'Test'}</button>
                {#if defaultModel !== `${p.id}/${m}`}
                  <button class="pv-btn sm" onclick={() => setDefaultModel(p, m)}>Set default</button>
                {/if}
                <label class="pv-switch" title="Visible in model picker">
                  <button class="pv-toggle" class:on={vis} role="switch" aria-checked={vis}
                    aria-label="Show {m} in model picker" onclick={() => toggleModelVisible(p, m)}></button>
                  Visible
                </label>
                <button class="pv-btn sm danger" title="Remove model" onclick={() => removeModel(p, m)}>✕</button>
              </div>
            {/each}
            {#if !(p.models || []).length}
              <p class="pv-muted">No models yet — discover them from the upstream or add one below.</p>
            {/if}
          </div>
          <div class="pv-inline pv-add-model">
            <input class="mono" placeholder="Custom model id, e.g. my-fine-tune-v2"
              bind:value={customModel} aria-label="Custom model id"
              onkeydown={(e) => e.key === 'Enter' && addCustomModel(p)}/>
            <button class="pv-btn sm primary" disabled={busy === `addmodel:${p.id}`} onclick={() => addCustomModel(p)}>
              {busy === `addmodel:${p.id}` ? 'Adding…' : '+ Add custom model'}</button>
          </div>
        </div>

      {:else if detailTab === 'usage'}
        <div class="pv-tiles">
          <div class="pv-tile"><b>{fmt(usage?.requests ?? 0)}</b><small>Requests</small></div>
          <div class="pv-tile"><b>{fmt(usage?.errors ?? 0)}</b><small>Errors</small></div>
          <div class="pv-tile"><b>{compact(usage?.totalTokens ?? 0)}</b><small>Tokens</small></div>
          <div class="pv-tile"><b>{usage?.costUsd != null ? `$${Number(usage.costUsd).toFixed(2)}` : '—'}</b><small>Est. cost</small></div>
          <div class="pv-tile"><b>{usage?.requests ? `${Math.round((1 - (usage.errors || 0) / usage.requests) * 1000) / 10}%` : '—'}</b><small>Success rate</small></div>
        </div>
        {@const pb = quotaBarsFor(p.id)}
        <div class="pv-grid2">
          <div class="pv-card">
            <div class="pv-card-head"><h3>Rate limits</h3>
              <span class="pv-muted">{pb.source === 'quota' ? 'from /api/quota' : pb.source === 'usage' ? 'usage share' : ''}</span></div>
            {#if pb.bars.length}{@render bars(pb.bars)}
            {:else}<p class="pv-muted">No quota data for this provider yet.</p>{/if}
          </div>
          <div class="pv-card">
            <div class="pv-card-head"><h3>Recent requests</h3></div>
            {#if recentFor(p).length}
              {#each recentFor(p) as e}
                <div class="pv-setup-row">
                  <span class="pv-dot {e.status >= 400 ? 'needs' : 'ready'}"></span>
                  <span class="pv-row-main"><b class="mono pv-ellipsis">{e.model}</b>
                    <small>HTTP {e.status}{e.latencyMs != null ? ` · ${fmt(e.latencyMs)}ms` : ''}{e.totalTokens ? ` · ${compact(e.totalTokens)} tok` : ''}</small></span>
                  <span class="pv-muted pv-nowrap">{e.ts ? ago(e.ts) : ''}</span>
                </div>
              {/each}
            {:else}<p class="pv-muted">No requests recorded for this provider yet.</p>{/if}
          </div>
        </div>

      {:else if detailTab === 'accounts'}
        <div class="pv-card">
          <div class="pv-card-head"><h3>Accounts</h3>
            <span class="pv-muted">API-key accounts + OAuth logins for {p.name}</span>
            <span class="pv-actions pv-push">
              <button class="pv-btn sm" onclick={() => (accountPanel = accountPanel === 'import' ? '' : 'import')}>Import JSON</button>
              <button class="pv-btn sm" onclick={() => (accountPanel = accountPanel === 'add' ? '' : 'add')}>+ Add account</button>
              <button class="pv-btn sm" disabled={busy === `account:quotas:${p.id}`} onclick={() => refreshQuotas(p)}>
                {busy === `account:quotas:${p.id}` ? 'Refreshing…' : '↻ Refresh quotas'}</button>
            </span>
          </div>

          {#if accountPanel === 'add'}
            <div class="pv-panel">
              <div class="pv-form-grid">
                <label>Alias<input placeholder="e.g. work account" bind:value={accountForm.alias}/></label>
                <label>Plan <span class="pv-muted">(optional)</span>
                  <input placeholder="e.g. Pro / Team / Free" bind:value={accountForm.plan}/></label>
              </div>
              <div class="pv-actions">
                <button class="pv-btn sm primary" disabled={busy === `account:add:${p.id}`} onclick={() => addAccount(p)}>
                  {busy === `account:add:${p.id}` ? 'Adding…' : 'Add account'}</button>
                <button class="pv-btn sm" onclick={() => (accountPanel = '')}>Cancel</button>
                <span class="pv-muted">Accounts track quota/usage per login; credentials stay in the provider key or OAuth login below — secrets are never stored on an account.</span>
              </div>
            </div>
          {:else if accountPanel === 'import'}
            <div class="pv-panel">
              <label>Accounts JSON — an array, or {"{"}"accounts": […]{"}"} with alias/label, plan,
                quotaPercent, credits. Secret-shaped fields (keys/tokens) are stripped and
                never stored; items without providerId are linked to {p.name}.
                <textarea class="mono" rows="6" spellcheck="false"
                  placeholder={'[{"alias":"work","plan":"Pro"},{"alias":"personal","plan":"Free","quotaPercent":12}]'}
                  bind:value={importText}></textarea></label>
              {#if importError}<p class="pv-error" role="alert">{importError}</p>{/if}
              <div class="pv-actions">
                <label class="pv-btn sm pv-file">Choose .json file
                  <input type="file" accept=".json,application/json" onchange={(e) => onImportFile(p, e)}/></label>
                <button class="pv-btn sm primary" disabled={!importText.trim() || busy === `account:import:${p.id}`}
                  onclick={() => importAccounts(p)}>
                  {busy === `account:import:${p.id}` ? 'Importing…' : 'Import accounts'}</button>
                <button class="pv-btn sm" onclick={() => (accountPanel = '')}>Cancel</button>
              </div>
            </div>
          {/if}

          {#if accountsError}
            <p class="pv-muted">Account list unavailable ({accountsError}) — showing this
              provider's own key / OAuth state below.</p>
          {/if}

          <div class="pv-account-list">
            {#each accountsFor(p) as a (a.id)}
              {@const paused = accountPaused(a)}
              {@const qbars = accountQuotaBars(a)}
              <div class="pv-account">
                <span class="pv-avatar">{initial(accountLabel(a))}</span>
                <div class="pv-row-main">
                  {#if aliasDraft[a.id] !== undefined}
                    <span class="pv-inline">
                      <input bind:value={aliasDraft[a.id]} aria-label="Account alias"
                        onkeydown={(e) => e.key === 'Enter' && saveAlias(p, a)}/>
                      <button class="pv-btn sm primary" disabled={busy === `account:alias:${a.id}`}
                        onclick={() => saveAlias(p, a)}>Save alias</button>
                      <button class="pv-btn sm" onclick={() => (aliasDraft = { ...aliasDraft, [a.id]: undefined })}>Cancel</button>
                    </span>
                  {:else}
                    <b class="pv-ellipsis">{accountLabel(a)}
                      <span class="pv-pill {paused || a.status === 'exhausted' ? 'needs' : a.status === 'disabled' || a.status === 'unlinked' ? 'grey' : 'ready'}">{paused ? 'Paused' : a.status || 'Ready'}</span></b>
                    <small class="pv-ellipsis mono">{a.id}{a.plan ? ` · ${a.plan}` : ''}{a.maskedLabel ? ` · ${a.maskedLabel}` : ''}{a.keyCount ? ` · ${a.keyCount} keys` : ''}{a.credits != null ? ` · ${a.credits} credits` : ''}{a.usage?.requests ? ` · ${fmt(a.usage.requests)} req` : ''}{a.consecutiveFailures ? ` · ${a.consecutiveFailures} failures` : ''}{a.selected ? ' · selected' : ''}</small>
                  {/if}
                  {#if qbars.length}{@render bars(qbars)}{/if}
                </div>
                <span class="pv-actions">
                  <button class="pv-btn sm" title="Refresh quota" disabled={busy === `account:quota:${a.id}`}
                    onclick={() => refreshQuotas(p, a)}>{busy === `account:quota:${a.id}` ? '…' : '↻ Quota'}</button>
                  <button class="pv-btn sm" disabled={busy === `account:test:${a.id}`} onclick={() => testAccount(p, a)}>
                    {busy === `account:test:${a.id}` ? 'Testing…' : 'Test'}</button>
                  <button class="pv-btn sm" onclick={() => (aliasDraft = { ...aliasDraft, [a.id]: accountLabel(a) })}>Alias</button>
                  <button class="pv-btn sm" disabled={busy === `account:pause:${a.id}`} onclick={() => toggleAccountPause(p, a)}>
                    {paused ? 'Resume' : 'Pause'}</button>
                </span>
              </div>
            {/each}

            {#each oauthFor(p) as o (o.id)}
              <div class="pv-account">
                <span class="pv-avatar">{initial(o.name)}</span>
                <div class="pv-row-main">
                  <b class="pv-ellipsis">{o.name}
                    <span class="pv-pill {o.connected ? 'ready' : 'grey'}">{o.connected ? 'OAuth connected' : 'OAuth not connected'}</span></b>
                  <small class="pv-ellipsis mono">{o.id} · {o.flow}</small>
                  {#if manageOauthId === o.id}{@render oauthManage(o)}{/if}
                </div>
                <span class="pv-actions">
                  {#if o.connectable}
                    <button class="pv-btn sm primary" disabled={busy.startsWith(`oauth:${o.id}:`)}
                      onclick={() => oauthPrimary(o)}>{o.connected ? 'Add account' : 'Log in'}</button>
                  {/if}
                  <button class="pv-btn sm" onclick={() => (manageOauthId = manageOauthId === o.id ? '' : o.id)}>
                    {manageOauthId === o.id ? 'Close' : 'Manage'}</button>
                </span>
              </div>
            {/each}

            {#if !accountsFor(p).length && !oauthFor(p).length}
              <div class="pv-account">
                <span class="pv-avatar">{initial(p.name)}</span>
                <div class="pv-row-main">
                  <b>{p.name} key</b>
                  <small>{p.hasApiKey ? `API key ${p.apiKeyMasked || 'set'}`
                    : p.envKeySet ? `env ${p.envKey}` : 'No key stored yet'}</small>
                </div>
                <span class="pv-actions">
                  <button class="pv-btn sm" onclick={() => (detailTab = 'settings')}>Set API key</button>
                  <button class="pv-btn sm" onclick={() => openAdd('accounts')}>Log in with OAuth</button>
                </span>
              </div>
            {/if}
          </div>
        </div>

      {:else if detailTab === 'settings' && settingsForm}
        <div class="pv-card">
          <div class="pv-card-head"><h3>Settings</h3><span class="pv-muted mono">{p.id} (id is fixed)</span></div>
          <div class="pv-form-grid">
            <label>Name<input bind:value={settingsForm.name}/></label>
            <label>Upstream wire (adapter)
              <select bind:value={settingsForm.adapter}>
                {#each ADAPTERS as a}<option value={a}>{a}</option>{/each}
              </select></label>
            <label class="pv-span2">Base URL<input class="mono" bind:value={settingsForm.baseUrl}
              placeholder="https://api.example.com/v1"/></label>
            <label>Auth style
              <select bind:value={settingsForm.authStyle}>
                {#each AUTH_STYLES as [v, label]}<option value={v}>{label}</option>{/each}
              </select></label>
            <label>Custom auth header<input class="mono" bind:value={settingsForm.authHeader}
              placeholder="optional, e.g. x-custom-key"/></label>
            <label>API key <span class="pv-muted">(blank keeps current{p.apiKeyMasked ? ` ${p.apiKeyMasked}` : ''})</span>
              <input type="password" bind:value={settingsForm.apiKey} placeholder="••••••••" autocomplete="off"/></label>
            <label>Env key variable<input class="mono" bind:value={settingsForm.envKey}
              placeholder="e.g. OPENAI_API_KEY"/></label>
            <label>Default model
              <span class="pv-inline">
                <select bind:value={settingsForm.defaultModel}>
                  {#each p.models || [] as m}<option value={m}>{m}</option>{/each}
                </select>
                <button class="pv-btn sm" disabled={!settingsForm.defaultModel || busy === `default:${p.id}`}
                  onclick={() => setDefaultModel(p, settingsForm.defaultModel)}>Set default</button>
              </span>
              <small class="pv-muted">Gateway default: <span class="mono">{defaultModel || 'none'}</span></small>
            </label>
            <label>Enabled
              <span class="pv-switch">
                <button class="pv-toggle" class:on={settingsForm.enabled} role="switch"
                  aria-checked={settingsForm.enabled} aria-label="Enable provider"
                  onclick={() => (settingsForm.enabled = !settingsForm.enabled)}></button>
                {settingsForm.enabled ? 'Routing traffic' : 'Paused — no traffic'}
              </span></label>
          </div>
          <div class="pv-actions pv-test-row">
            <button class="pv-btn sm primary" disabled={busy === `settings:${p.id}`} onclick={() => saveSettings(p)}>
              {busy === `settings:${p.id}` ? 'Saving…' : 'Save settings'}</button>
            <button class="pv-btn sm" disabled={busy === `test:${p.id}`} onclick={() => testConnection(p)}>
              Test connection</button>
            <button class="pv-btn sm danger pv-push" onclick={() => removeProvider(p)}>Delete provider</button>
          </div>
        </div>
      {/if}
    {/if}
  </section>
</div>

{#if addModal}
  <div class="pv-overlay" role="presentation"
    onclick={(e) => e.target === e.currentTarget && (addModal = null)}>
    <div class="pv-modal" role="dialog" aria-modal="true" aria-label="Add Provider">
      <div class="pv-modal-head">
        <div><h3>Add Provider</h3>
          <p class="pv-muted">Log in with an account, or paste an API key — free, local or paid.</p></div>
        <button class="pv-btn sm pv-push" aria-label="Close" onclick={() => (addModal = null)}>✕</button>
      </div>
      <div class="pv-tabs" role="tablist" aria-label="Add provider type">
        {#each [['accounts', 'Accounts'], ['free', 'Free'], ['local', 'Local'], ['paid', 'Paid']] as [id, label]}
          <button role="tab" aria-selected={addModal.tab === id} class:active={addModal.tab === id}
            onclick={() => (addModal = { ...addModal, tab: id, preset: null, form: null, error: '', test: null })}>{label}</button>
        {/each}
        <span class="pv-actions pv-push">
          {#if addModal.tab === 'accounts'}
            <button class="pv-btn sm" disabled={oauthLoading} onclick={loadOAuth}>
              {oauthLoading ? 'Loading…' : '↻ Reload'}</button>
            <button class="pv-btn sm primary" disabled={!oauthLive} onclick={openOAuthAdd}>+ Add account</button>
          {:else if !addModal.form}
            <button class="pv-btn sm" onclick={() => openPresetForm(null)}>Custom endpoint</button>
          {/if}
        </span>
      </div>

      <div class="pv-modal-body">
        {#if addModal.form}
          {@const f = addModal.form}
          {@const preset = addModal.preset}
          <button class="pv-btn sm" onclick={() => (addModal = { ...addModal, preset: null, form: null, error: '', test: null })}>
            ← Back to {addModal.tab} providers</button>
          <div class="pv-guide-grid">
            <div>
              <h4>{preset ? preset.name : 'Custom endpoint'}
                {#if preset}<span class="pv-pill {presetTier(preset) === 'free' ? 'ready' : 'grey'}">
                  {presetTier(preset).toUpperCase()}{preset.requiresApiKey === false ? ' · NO KEY' : ''}</span>{/if}
              </h4>
              {#if preset?.description}<p class="pv-muted">{preset.description}</p>{/if}
              <div class="pv-form-grid one">
                <label>Name<input bind:value={f.name} placeholder="e.g. My Provider"/></label>
                <label>Provider ID <span class="pv-muted">(model prefix; change it to add a second account)</span>
                  <input class="mono" bind:value={f.id} placeholder="my-provider"/></label>
                <label>Upstream wire (adapter)
                  <select bind:value={f.adapter}>{#each ADAPTERS as a}<option value={a}>{a}</option>{/each}</select></label>
                <label>Base URL<input class="mono" bind:value={f.baseUrl} placeholder="https://api.example.com/v1"/></label>
                <label>API key{preset?.requiresApiKey === false ? ' (not needed)' : ''}
                  <input type="password" bind:value={f.apiKey} placeholder="Paste your API key" autocomplete="off"/></label>
                <label>Models <span class="pv-muted">(one per line — Test discovers them)</span>
                  <textarea class="mono" rows="4" bind:value={f.models}></textarea></label>
                <label class="pv-switch">
                  <button class="pv-toggle" class:on={f.enabled} role="switch" aria-checked={f.enabled}
                    aria-label="Enable immediately" onclick={() => (f.enabled = !f.enabled)}></button>
                  Enable immediately
                </label>
              </div>
              {#if addModal.error}<p class="pv-error" role="alert">{addModal.error}</p>{/if}
              {#if addModal.test}
                <p class={addModal.test.ok ? 'pv-ok' : 'pv-error'} role="status">
                  {addModal.test.ok
                    ? `✓ Connected${addModal.test.latencyMs != null ? ` · ${addModal.test.latencyMs}ms` : ''} · ${(addModal.test.models || []).length} models discovered`
                    : `✕ ${addModal.test.error || 'Connection failed'}`}</p>
              {/if}
              <div class="pv-actions">
                <button class="pv-btn sm" disabled={busy === 'add:test'} onclick={testAddForm}>
                  {busy === 'add:test' ? 'Testing…' : 'Test connection'}</button>
                <button class="pv-btn sm primary" disabled={busy === 'add:save'} onclick={saveAddForm}>
                  {busy === 'add:save' ? 'Adding…' : 'Add Provider'}</button>
                <button class="pv-btn sm" onclick={() => (addModal = null)}>Cancel</button>
              </div>
            </div>
            <aside class="pv-guide">
              <h4>Setup guide</h4>
              <ol>
                {#each guideSteps(preset) as step}<li>{step}</li>{/each}
              </ol>
              {#if preset?.apiKeyUrl}
                <a class="pv-btn sm primary" href={preset.apiKeyUrl} target="_blank" rel="noopener">
                  Get {preset.name} API key ↗</a>
              {/if}
              <p class="pv-muted">Keys are stored only in this gateway's local config and
                never sent anywhere except the provider itself.</p>
            </aside>
          </div>

        {:else if addModal.tab === 'accounts'}
          <div class="pv-search pv-modal-search">
            <input placeholder="Search accounts…" bind:value={oauthQuery} aria-label="Search OAuth accounts"/>
          </div>
          {#if oauthError}
            <p class="pv-error" role="alert">{oauthError}</p>
          {:else if oauthLoading}
            <p class="pv-muted">Loading OAuth providers from the gateway…</p>
          {:else if !shownOauth.length}
            <p class="pv-muted">No OAuth providers match. Use “+ Add account” to configure a custom one.</p>
          {:else}
            <div class="pv-account-list">
              {#each shownOauth as p (p.id)}
                <div class="pv-account">
                  <span class="pv-avatar">{initial(p.name)}</span>
                  <div class="pv-row-main">
                    <b class="pv-ellipsis">{p.name}
                      {#if p.connected}<span class="pv-pill ready">CONNECTED</span>{/if}
                      {#if p.oneClick}<span class="pv-pill red">ONE-CLICK</span>{/if}
                      {#if p.requiresOwnApp}<span class="pv-pill needs">OWN APP</span>{/if}
                      {#if p.sharedLogin}<span class="pv-pill grey">SHARED LOGIN</span>{/if}
                    </b>
                    <small class="pv-ellipsis mono">{p.id} · {p.flow}{p.callbackPort ? ` · callback :${p.callbackPort}` : ''}</small>
                    {#if manageOauthId === p.id}{@render oauthManage(p)}{/if}
                  </div>
                  <span class="pv-actions">
                    {#if !p.connectable}
                      <button class="pv-btn sm primary" onclick={() => openOAuthEdit(p)}>Add client ID</button>
                    {:else}
                      <button class="pv-btn sm primary" disabled={busy.startsWith(`oauth:${p.id}:`)}
                        onclick={() => oauthPrimary(p)}>
                        {busy.startsWith(`oauth:${p.id}:`) ? 'Starting…' : p.connected ? 'Add account' : 'Log in'}</button>
                    {/if}
                    <button class="pv-btn sm" onclick={() => (manageOauthId = manageOauthId === p.id ? '' : p.id)}>
                      {manageOauthId === p.id ? 'Close' : 'Manage'}</button>
                  </span>
                </div>
              {/each}
            </div>
            <p class="pv-muted">Tokens are stored only on this gateway and never shown here.
              If a browser tab cannot open, use Manage → copy the sign-in link, then paste
              the final redirect URL or code back.</p>
          {/if}

        {:else}
          <div class="pv-search pv-modal-search">
            <input placeholder="Search {addModal.tab} providers…" bind:value={presetQuery}
              aria-label="Search presets"/>
          </div>
          <div class="pv-preset-grid">
            {#each tierPresets(addModal.tab) as preset (preset.id)}
              <button class="pv-preset" onclick={() => openPresetForm(preset)}>
                <span class="pv-preset-head">
                  <span class="pv-avatar">{initial(preset.name)}</span>
                  <span class="pv-row-main"><b class="pv-ellipsis">{preset.name}</b>
                    <small class="pv-ellipsis">{preset.adapter}{preset.requiresApiKey === false ? ' · no key' : ''}{alreadyAdded(preset) ? ' · added' : ''}</small></span>
                  <span class="pv-plus">+</span>
                </span>
                <small class="pv-muted mono pv-ellipsis" title={preset.baseUrl}>{preset.baseUrl}</small>
                {#if preset.description}<small class="pv-muted pv-clamp">{preset.description}</small>{/if}
              </button>
            {/each}
          </div>
          {#if !tierPresets(addModal.tab).length}
            <p class="pv-muted">No {addModal.tab} presets match “{presetQuery}”.</p>
          {/if}
        {/if}
      </div>
    </div>
  </div>
{/if}

{#if claudeWarn}
  <div class="pv-overlay top" role="presentation"
    onclick={(e) => e.target === e.currentTarget && (claudeWarn = null)}>
    <div class="pv-modal small" role="alertdialog" aria-modal="true" aria-labelledby="claude-warn-title">
      <div class="pv-modal-head">
        <div><h3 id="claude-warn-title">⚠ Claude subscription sign-in</h3></div>
        <button class="pv-btn sm pv-push" aria-label="Close" onclick={() => (claudeWarn = null)}>✕</button>
      </div>
      <div class="pv-modal-body">
        <p>You are about to connect <b>{claudeWarn.provider.name}</b> with a Claude
          subscription (Claude.ai / Claude Code) account instead of an Anthropic API key.</p>
        <ul class="pv-warn-list">
          <li>Anthropic's terms restrict using subscription OAuth tokens in third-party
            tools — routing them through this gateway may violate those terms and can
            put your Claude account at risk of restriction or termination.</li>
          <li>Subscription rate limits (5-hour / weekly windows) will apply to everything
            routed through this gateway, and may be exhausted quickly by agents.</li>
          <li>The supported, safer route is an <b>Anthropic API key</b>
            (Add Provider → Paid → Anthropic) billed via the Claude Platform.</li>
        </ul>
        <p class="pv-muted">Continue only with your own registered app / account, and only
          if you accept that risk.</p>
        <div class="pv-actions">
          <button class="pv-btn sm" onclick={() => (claudeWarn = null)}>Cancel</button>
          <button class="pv-btn sm" onclick={() => { claudeWarn = null; openAdd('paid'); presetQuery = 'anthropic'; }}>
            Use an API key instead</button>
          <button class="pv-btn sm primary pv-push" onclick={confirmClaude}>
            I understand — continue</button>
        </div>
      </div>
    </div>
  </div>
{/if}

{#if oauthDrawer}
  <div class="pv-overlay top" role="presentation"
    onclick={(e) => e.target === e.currentTarget && (oauthDrawer = null)}>
    <div class="pv-modal small" role="dialog" aria-modal="true"
      aria-label="{oauthDrawer.mode === 'edit' ? 'Edit' : 'Add'} OAuth account">
      <div class="pv-modal-head">
        <div><h3>{oauthDrawer.mode === 'edit' ? 'Edit OAuth Provider' : 'Add OAuth Account'}</h3>
          <p class="pv-muted">Saved to this gateway's config.json</p></div>
        <button class="pv-btn sm pv-push" aria-label="Close" onclick={() => (oauthDrawer = null)}>✕</button>
      </div>
      <div class="pv-modal-body">
        {#if oauthDrawer.preset}
          <p class="pv-panel">
            {#if oauthDrawer.preset.requiresOwnApp}
              This preset needs your own registered app — no shared client ID is seeded.
              {#if oauthDrawer.preset.setupUrl}<a href={oauthDrawer.preset.setupUrl} target="_blank" rel="noopener">Register your app ↗</a>{/if}
              Paste its client ID below; saving stores your override.
            {:else}
              Built-in one-click preset. Saving stores your override; Reset to preset removes it.
            {/if}
          </p>
        {/if}
        <div class="pv-form-grid one">
          <label>Name<input bind:value={oauthDrawer.form.name} placeholder="e.g. My OAuth Provider"/></label>
          <label>Provider ID {oauthDrawer.mode === 'edit' ? '(fixed)' : '(optional, derived from name)'}
            <input class="mono" bind:value={oauthDrawer.form.id} disabled={oauthDrawer.mode === 'edit'}
              placeholder="my-oauth-provider" autocomplete="off" spellcheck="false"/></label>
          <label>Authorization URL
            <input class="mono" bind:value={oauthDrawer.form.authUrl}
              placeholder="https://provider.example/oauth/authorize" autocomplete="off" spellcheck="false"/>
            <small class="pv-muted">PKCE (S256) sign-in starts here. Register the redirect URI
              <span class="mono">{redirectHint}</span> with the provider.</small></label>
          <label>Token URL<input class="mono" bind:value={oauthDrawer.form.tokenUrl}
            placeholder="https://provider.example/oauth/token" autocomplete="off" spellcheck="false"/></label>
          <label>Device URL <span class="pv-muted">(optional — enables device-code sign-in)</span>
            <input class="mono" bind:value={oauthDrawer.form.deviceUrl}
              placeholder="https://provider.example/oauth/device" autocomplete="off" spellcheck="false"/></label>
          <label>Client ID<input class="mono" bind:value={oauthDrawer.form.clientId}
            placeholder="client id from the provider" autocomplete="off" spellcheck="false"/></label>
          <label>Scopes <span class="pv-muted">(space or comma separated)</span>
            <input class="mono" bind:value={oauthDrawer.form.scopes}
              placeholder="openid profile models.read" autocomplete="off" spellcheck="false"/></label>
          <label>Client secret env var <span class="pv-muted">(optional)</span>
            <input class="mono" bind:value={oauthDrawer.form.clientSecretEnv}
              placeholder="MY_PROVIDER_CLIENT_SECRET" autocomplete="off" spellcheck="false"/>
            <small class="pv-muted">Name of the environment variable holding the secret —
              never paste the secret itself. Blank = public PKCE client.</small></label>
        </div>
        {#if oauthDrawer.error}<p class="pv-error" role="alert">{oauthDrawer.error}</p>{/if}
        <div class="pv-actions">
          <button class="pv-btn sm primary" disabled={busy === 'oauth:save'} onclick={saveOAuth}>
            {busy === 'oauth:save' ? 'Saving…' : oauthDrawer.mode === 'edit' ? 'Save changes' : 'Add account'}</button>
          <button class="pv-btn sm" onclick={() => (oauthDrawer = null)}>Cancel</button>
          <span class="pv-muted">URLs must be https (localhost excepted) · secrets stay in your environment</span>
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  /* Providers — compact two-pane console, 13px, black / deep-red Urmate. */
  .pv{display:grid;grid-template-columns:300px minmax(0,1fr);gap:14px;align-items:start;
    font-size:13px;line-height:1.45}
  .pv h2{font-size:17px;margin:0;font-weight:650;letter-spacing:-.2px}
  .pv h3{font-size:13.5px;margin:0;font-weight:650}
  .pv h4,.pv-modal h4{font-size:13.5px;margin:0 0 8px;font-weight:650}
  .pv p{margin:4px 0}
  .pv-muted{color:var(--muted);font-size:12.5px}
  .pv-error{color:#ff8a8f}
  .pv-ok{color:var(--green)}
  .pv-ellipsis{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:100%}
  .pv-nowrap{white-space:nowrap}
  .pv-push{margin-left:auto}
  .pv-grow{flex:1;min-width:180px}
  .pv-actions{display:flex;gap:6px;flex-wrap:wrap;align-items:center;min-width:0}
  .pv-inline{display:flex;gap:6px;align-items:center;min-width:0}
  .pv-inline input,.pv-inline select{flex:1;min-width:0}
  .pv input,.pv select,.pv textarea,.pv-modal input,.pv-modal select,.pv-modal textarea{
    font-size:13px;padding:7px 10px;border-radius:8px}
  .pv label,.pv-modal label{font-size:12.5px}
  .pv-btn{display:inline-flex;align-items:center;gap:6px;background:var(--panel2);color:var(--text);
    border:1px solid var(--border);border-radius:8px;padding:7px 12px;font-size:13px;
    font-weight:550;text-decoration:none;white-space:nowrap}
  .pv-btn:hover{background:var(--panel3);border-color:#333;text-decoration:none}
  .pv-btn.primary{background:var(--accent);border-color:var(--accent);color:#fff}
  .pv-btn.primary:hover{background:var(--accent-hover)}
  .pv-btn.danger:hover{border-color:rgba(229,9,20,.6);color:#ff8a8f}
  .pv-btn.sm{padding:5px 10px;font-size:12.5px}
  .pv-btn:disabled{opacity:.5;cursor:not-allowed}
  .pv-avatar{width:32px;height:32px;flex:none;border-radius:9px;background:#262626;color:#f4f4f4;
    border:1px solid #333;display:grid;place-items:center;font-weight:700;font-size:13px}
  .pv-avatar.lg{width:40px;height:40px;font-size:16px;border-radius:11px}
  .pv-dot{width:8px;height:8px;flex:none;border-radius:50%;background:var(--faint)}
  .pv-dot.ready{background:var(--green)}
  .pv-dot.needs{background:var(--amber)}
  .pv-dot.disabled{background:#525252}
  .pv-pill{display:inline-flex;align-items:center;font-size:10.5px;font-weight:700;letter-spacing:.4px;
    border-radius:999px;padding:1px 7px;background:#232323;color:var(--muted);vertical-align:2px}
  .pv-pill.ready{background:rgba(63,185,127,.14);color:var(--green)}
  .pv-pill.needs{background:rgba(217,161,59,.14);color:var(--amber)}
  .pv-pill.disabled,.pv-pill.grey{background:#232323;color:var(--muted)}
  .pv-pill.red{background:var(--accent-dim);color:#ff6b74}
  .pv-toggle{position:relative;width:38px;height:22px;flex:none;border-radius:999px;padding:0;
    border:1px solid var(--border);background:#262626;transition:background .15s}
  .pv-toggle::after{content:"";position:absolute;top:2px;left:2px;width:16px;height:16px;
    border-radius:50%;background:#d4d4d4;transition:left .15s,background .15s}
  .pv-toggle.on{background:var(--accent);border-color:var(--accent)}
  .pv-toggle.on::after{left:18px;background:#fff}
  .pv-switch{display:inline-flex;align-items:center;gap:7px;margin:0;color:var(--text);font-size:12.5px}
  .pv-check{display:inline-flex;align-items:center;gap:5px;margin:0;color:var(--muted);font-size:12.5px}

  /* Left pane */
  .pv-left{position:sticky;top:12px;background:#0a0a0a;border:1px solid var(--border);
    border-radius:14px;padding:12px;display:flex;flex-direction:column;gap:10px;min-width:0}
  .pv-left-head{display:grid;gap:8px}
  .pv-left-head .pv-btn{justify-content:center}
  .pv-search{position:relative}
  .pv-search input{padding-left:30px;width:100%}
  .pv-search::before{content:"⌕";position:absolute;left:10px;top:4px;color:var(--faint);font-size:16px}
  .pv-chips{display:flex;gap:4px;flex-wrap:wrap}
  .pv-chips button{background:none;border:1px solid var(--border-soft);color:var(--muted);
    border-radius:999px;padding:3px 10px;font-size:12px;font-weight:550}
  .pv-chips button:hover{color:var(--text)}
  .pv-chips button.active{background:var(--accent-dim);border-color:rgba(229,9,20,.55);color:#ffb3b8}
  .pv-list{display:flex;flex-direction:column;gap:2px;overflow-y:auto;
    max-height:calc(100vh - 330px);min-height:120px}
  .pv-row{display:flex;align-items:center;gap:10px;width:100%;text-align:left;background:none;
    border:1px solid transparent;border-radius:10px;padding:7px 8px;color:var(--text);min-width:0}
  .pv-row:hover{background:#161616}
  .pv-row.active{background:#1c1c1c;border-color:rgba(229,9,20,.5)}
  .pv-overview-row{border-color:var(--border-soft)}
  .pv-row-main{flex:1;min-width:0}
  .pv-row-main b{font-size:13px;font-weight:600}
  .pv-row-main small{display:block;color:var(--faint);font-size:11.5px}
  .pv-row-side{display:flex;flex-direction:column;align-items:flex-end;gap:2px;flex:none}
  .pv-row-side small{color:var(--faint);font-size:11.5px;white-space:nowrap}
  .pv-empty{text-align:center;color:var(--muted);padding:22px 10px;display:grid;gap:10px;justify-items:center}
  .pv-left-foot{border-top:1px solid var(--border-soft);padding-top:9px}

  /* Right pane */
  .pv-right{display:flex;flex-direction:column;gap:12px;min-width:0}
  .pv-head{display:flex;align-items:center;gap:12px;flex-wrap:wrap;min-width:0}
  .pv-tiles{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,130px),1fr));gap:10px}
  .pv-tile{background:var(--panel);border:1px solid var(--border);border-radius:12px;
    padding:12px;display:flex;flex-direction:column;gap:2px;align-items:flex-start;
    color:var(--text);text-align:left;min-width:0}
  button.pv-tile:hover{border-color:rgba(229,9,20,.5)}
  .pv-tile b{font-size:19px;font-weight:700;letter-spacing:-.4px}
  .pv-tile small{color:var(--muted);font-size:12px}
  .pv-grid2{display:grid;grid-template-columns:1fr 1fr;gap:12px;align-items:start}
  .pv-card{background:var(--panel);border:1px solid var(--border);border-radius:14px;
    padding:14px;min-width:0}
  .pv-card-head{display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin-bottom:12px;min-width:0}
  .pv-tabs{display:flex;gap:4px;flex-wrap:wrap;border-bottom:1px solid var(--border-soft);padding-bottom:8px}
  .pv-tabs button{background:none;border:1px solid transparent;color:var(--muted);border-radius:8px;
    padding:5px 12px;font-size:13px;font-weight:550}
  .pv-tabs button:hover{color:var(--text);background:#161616}
  .pv-tabs button.active{color:#fff;background:#262626;border-color:rgba(229,9,20,.45)}
  .pv-meta{display:grid;gap:7px;margin-bottom:12px;min-width:0}
  .pv-meta>span{display:flex;gap:10px;align-items:center;flex-wrap:wrap;min-width:0;color:#e5e5e5}
  .pv-meta b{color:var(--faint);font-size:11px;font-weight:650;text-transform:uppercase;
    letter-spacing:.6px;min-width:96px}
  .pv-meta .pv-wide{display:block}
  .pv-test-row{border-top:1px solid var(--border-soft);padding-top:12px}
  .pv-setup-row,.pv-recent-row{display:flex;align-items:center;gap:10px;width:100%;text-align:left;
    background:none;border:none;border-bottom:1px solid var(--border-soft);
    padding:8px 2px;color:var(--text);min-width:0}
  .pv-setup-row:last-child,.pv-recent-row:last-child{border-bottom:none}
  button.pv-recent-row:hover{background:#141414}
  .pv-mini-search{width:170px}

  /* Bars */
  .pv-bars{display:grid;gap:11px}
  .pv-bar-head{display:flex;justify-content:space-between;gap:12px;margin-bottom:4px;min-width:0}
  .pv-bar{height:6px;border-radius:99px;background:#232323;overflow:hidden}
  .pv-bar i{display:block;height:100%;border-radius:99px;background:var(--accent);transition:width .3s}
  .pv-bar i.hot{background:#ff3b47;box-shadow:0 0 8px rgba(229,9,20,.7)}

  /* Models / accounts */
  .pv-model-list,.pv-account-list{display:flex;flex-direction:column}
  .pv-model-row,.pv-account{display:flex;align-items:center;gap:10px;flex-wrap:wrap;
    border-bottom:1px solid var(--border-soft);padding:9px 2px;min-width:0}
  .pv-model-row:last-child,.pv-account:last-child{border-bottom:none}
  .pv-model-row.dim{opacity:.55}
  .pv-add-model{margin-top:12px}
  .pv-panel{border:1px solid rgba(229,9,20,.4);background:var(--accent-dim);
    border-radius:10px;padding:12px;margin-bottom:12px;display:grid;gap:10px}
  .pv-file{cursor:pointer}
  .pv-file input{display:none}
  .pv-form-grid{display:grid;grid-template-columns:1fr 1fr;gap:12px;margin-bottom:12px}
  .pv-form-grid.one{grid-template-columns:minmax(0,1fr)}
  .pv-form-grid label{display:grid;gap:5px;margin:0;min-width:0}
  .pv-span2{grid-column:span 2}

  /* OAuth manage / fallback */
  .pv-oauth-manage{border:1px solid var(--border);background:#0c0c0c;border-radius:10px;
    padding:12px;margin-top:10px;display:grid;gap:10px;font-size:13px}
  .pv-oauth-manage .pv-meta{margin:0}
  .pv-wait{border:1px solid rgba(229,9,20,.4);background:var(--accent-dim);border-radius:10px;
    padding:11px 12px;display:grid;gap:8px;justify-items:start}
  .pv-device-code{font-size:24px;font-weight:700;letter-spacing:3px;color:#fff;overflow-wrap:anywhere}
  .pv-fallback{display:grid;gap:6px}
  .pv-fallback label{margin:0}

  /* Modals */
  .pv-overlay{position:fixed;inset:0;background:rgba(0,0,0,.7);z-index:40;
    display:flex;align-items:center;justify-content:center;padding:16px}
  .pv-overlay.top{z-index:55}
  .pv-modal{width:min(880px,96vw);max-height:min(780px,94vh);display:flex;flex-direction:column;
    background:#0d0d0d;border:1px solid var(--border);border-radius:16px;padding:18px;
    font-size:13px;line-height:1.45;box-shadow:0 24px 64px rgba(0,0,0,.7)}
  .pv-modal.small{width:min(560px,96vw)}
  .pv-modal-head{display:flex;align-items:flex-start;gap:12px;margin-bottom:12px}
  .pv-modal-head h3{margin:0;font-size:16px;font-weight:650}
  .pv-modal .pv-tabs{margin-bottom:12px}
  .pv-modal-body{overflow-y:auto;min-height:0;display:grid;gap:12px;align-content:start}
  .pv-modal-search{max-width:340px}
  .pv-preset-grid{display:grid;gap:10px;
    grid-template-columns:repeat(auto-fill,minmax(min(100%,240px),1fr))}
  .pv-preset{display:flex;flex-direction:column;gap:6px;text-align:left;min-width:0;
    background:#101010;border:1px solid var(--border);border-radius:12px;padding:12px;color:var(--text)}
  .pv-preset:hover{border-color:rgba(229,9,20,.55)}
  .pv-preset-head{display:flex;align-items:center;gap:10px;min-width:0}
  .pv-plus{color:var(--rose);font-weight:800;font-size:16px;flex:none}
  .pv-clamp{display:-webkit-box;-webkit-line-clamp:2;line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
  .pv-guide-grid{display:grid;grid-template-columns:minmax(0,1.5fr) minmax(0,1fr);gap:18px;align-items:start}
  .pv-guide{background:#101010;border:1px solid var(--border-soft);border-radius:12px;padding:14px}
  .pv-guide ol{margin:0 0 12px;padding-left:18px;display:grid;gap:7px;color:#e5e5e5}
  .pv-warn-list{margin:8px 0;padding-left:18px;display:grid;gap:8px;color:#e5e5e5}

  @media (max-width:980px){
    .pv{grid-template-columns:minmax(0,1fr)}
    .pv-left{position:static}
    .pv-list{max-height:300px}
    .pv-grid2,.pv-guide-grid{grid-template-columns:minmax(0,1fr)}
  }
  @media (max-width:560px){
    .pv-form-grid{grid-template-columns:minmax(0,1fr)}
    .pv-span2{grid-column:auto}
    .pv-meta b{min-width:76px}
    .pv-device-code{font-size:19px;letter-spacing:2px}
  }
</style>
