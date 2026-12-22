<script>
  import { onMount, onDestroy } from 'svelte';
  import { api, copyText } from '../lib/api.js';
  let { data, toast, refresh } = $props();

  const ADAPTERS = ['openai-chat', 'anthropic', 'responses', 'gemini'];
  let tab = $state('all'), query = $state(''), presetQuery = $state('');
  let drawer = $state(null); // provider add/edit: {mode, form}
  let busy = $state(''), testResult = $state(null);

  // ---- OAuth (real backend: /api/oauth*) ----------------------------------
  // No local/demo stand-ins: every state shown here comes from
  // GET /api/oauth, and every action calls the gateway. If the gateway is
  // unreachable the panel says so instead of pretending.
  let oauthProviders = $state([]);
  let oauthLive = $state(false);
  let oauthLoading = $state(true);
  let oauthError = $state('');
  let oauthDrawer = $state(null); // {mode:'add'|'edit', form, error}
  let waitingFor = $state(''); // provider id whose PKCE sign-in we poll for
  let authLink = $state(null); // {id, url} fallback when the popup is blocked
  let deviceFlow = $state(null); // {providerId, name, userCode, verificationUrl, expiresAt, status, error}
  let waitTimer = null, deviceTimer = null, deviceCode = '';
  let manualPaste = $state({}); // provider id -> pasted token/code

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
  onMount(loadOAuth);
  onDestroy(() => { stopWaiting(); stopDevicePoll(); });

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
  // window.open, and the panel sign-in link always remains.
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
      if (r?.deviceCode) { // Cursor poll flow
        deviceCode = r.deviceCode;
        deviceFlow = { providerId: p.id, name: p.name, userCode: 'Approve in the Cursor tab',
          verificationUrl: url, expiresAt: Date.now() + 900000,
          status: 'Waiting for Cursor approval…', error: '' };
        stopDevicePoll();
        deviceTimer = setInterval(() => pollDevice(p, true), 3000);
      }
      const opened = await openExternal(url);
      toast(opened ? `Opening ${p.name} sign-in in your browser…` : 'Could not open a browser — use the sign-in link in the OAuth panel');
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
    if (!value) { toast('Paste the token/code first', true); return; }
    busy = `oauth:${p.id}:manual`;
    try {
      await api.raw('POST', '/api/oauth/manual', { provider: p.id, value });
      manualPaste = { ...manualPaste, [p.id]: '' };
      stopWaiting();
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
      toast(mode === 'edit' ? 'OAuth provider updated' : 'OAuth provider added — now connect it');
    } catch (e) { oauthDrawer = { ...oauthDrawer, error: e.message }; }
    finally { busy = ''; }
  }

  // ---- Providers ------------------------------------------------------------
  const isLocal = (p) => /localhost|127\.0\.0\.1|\[::1\]/.test(p.baseUrl || '');
  const filtered = $derived(data.providers.filter((p) =>
    (tab === 'all' || (tab === 'enabled' && p.enabled) || (tab === 'local' && isLocal(p)) || (tab === 'custom' && !p.presetId)) &&
    (!query || `${p.name} ${p.id} ${(p.models || []).join(' ')}`.toLowerCase().includes(query.toLowerCase()))));
  const presets = $derived(data.presets.filter((p) =>
    !presetQuery || `${p.name} ${p.id} ${p.category || ''}`.toLowerCase().includes(presetQuery.toLowerCase())));
  const oauthConnectedCount = $derived(oauthProviders.filter((p) => p.connected).length);

  function openAdd(preset) {
    testResult = null;
    drawer = { mode: 'add', form: preset
      ? { name: preset.name, id: preset.id, adapter: preset.adapter, baseUrl: preset.baseUrl, apiKey: '', models: (preset.models || []).join('\n'), enabled: true, presetId: preset.id }
      : { name: '', id: '', adapter: 'openai-chat', baseUrl: '', apiKey: '', models: '', enabled: true } };
  }
  function openEdit(p) {
    testResult = null;
    drawer = { mode: 'edit', form: { name: p.name, id: p.id, adapter: p.adapter, baseUrl: p.baseUrl, apiKey: '', models: (p.models || []).join('\n'), enabled: p.enabled, presetId: p.presetId } };
  }
  const payload = (f) => ({
    name: f.name.trim(), ...(f.id.trim() ? { id: f.id.trim() } : {}), adapter: f.adapter,
    baseUrl: f.baseUrl.trim(), enabled: f.enabled, ...(f.presetId ? { presetId: f.presetId } : {}),
    models: f.models.split(/[\n,]/).map((s) => s.trim()).filter(Boolean),
    ...(f.apiKey.trim() ? { apiKey: f.apiKey.trim() } : {})
  });

  async function save() {
    const f = drawer.form;
    if (!f.name.trim() || !f.baseUrl.trim()) return toast('Name and Base URL are required', true);
    busy = 'save';
    try {
      if (data.demo) {
        const body = payload(f);
        if (drawer.mode === 'edit') {
          const i = data.providers.findIndex((p) => p.id === f.id);
          data.providers[i] = { ...data.providers[i], ...body, hasApiKey: !!f.apiKey || data.providers[i].hasApiKey, apiKeyMasked: f.apiKey ? '•••' + f.apiKey.slice(-4) : data.providers[i].apiKeyMasked };
        } else {
          body.id = body.id || f.name.toLowerCase().replace(/[^a-z0-9]+/g, '-');
          if (data.providers.some((p) => p.id === body.id)) body.id += '-2';
          data.providers = [...data.providers, { ...body, hasApiKey: !!f.apiKey, apiKeyMasked: f.apiKey ? '•••' + f.apiKey.slice(-4) : '' }];
        }
        syncModels(); toast(`Provider ${drawer.mode === 'edit' ? 'updated' : 'added'} (demo)`);
      } else if (drawer.mode === 'edit') {
        await api.updateProvider(f.id, payload(f)); await refresh(); toast('Provider updated');
      } else {
        await api.createProvider(payload(f)); await refresh(); toast('Provider added');
      }
      drawer = null;
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }
  function syncModels() {
    data.models = data.providers.flatMap((p) => (p.models || []).map((m) => ({
      id: `${p.id}/${m}`, model: m, providerId: p.id, providerName: p.name, adapter: p.adapter, enabled: p.enabled })));
  }
  async function toggle(p) {
    try {
      if (data.demo) { p.enabled = !p.enabled; syncModels(); }
      else { await api.updateProvider(p.id, { enabled: !p.enabled }); await refresh(); }
      toast(`${p.name} ${p.enabled ? 'enabled' : 'paused'}`);
    } catch (e) { toast(e.message, true); }
  }
  async function remove(p) {
    if (!confirm(`Delete provider "${p.name}"?`)) return;
    try {
      if (data.demo) { data.providers = data.providers.filter((x) => x.id !== p.id); syncModels(); }
      else { await api.deleteProvider(p.id); await refresh(); }
      toast('Provider deleted');
    } catch (e) { toast(e.message, true); }
  }
  async function test(p, discover = false) {
    busy = p.id;
    try {
      let r;
      if (data.demo) {
        await new Promise((res) => setTimeout(res, 600));
        r = { ok: true, models: p.models || [], latencyMs: 18 + Math.floor(Math.random() * 120) };
      } else r = await api.testProvider(p.id, discover ? { updateModels: true } : {});
      if (r.ok) {
        toast(`${p.name}: OK${r.latencyMs != null ? ` · ${r.latencyMs}ms` : ''} · ${(r.models || []).length} models${discover ? ' saved' : ''}`);
        if (!data.demo && discover) await refresh();
      } else toast(`${p.name}: ${r.error || 'test failed'}`, true);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }
  async function testForm() {
    const f = drawer.form;
    if (!f.baseUrl.trim()) return toast('Enter a Base URL first', true);
    busy = 'testform'; testResult = null;
    try {
      if (data.demo) {
        await new Promise((res) => setTimeout(res, 600));
        testResult = { ok: true, latencyMs: 42, models: f.models.split(/[\n,]/).map((s) => s.trim()).filter(Boolean) };
      } else {
        testResult = drawer.mode === 'edit'
          ? await api.testProvider(f.id, { baseUrl: f.baseUrl, adapter: f.adapter, ...(f.apiKey ? { apiKey: f.apiKey } : {}) })
          : await api.testUnsaved(payload(f));
      }
      if (testResult.ok && testResult.models?.length) f.models = testResult.models.join('\n');
    } catch (e) { testResult = { ok: false, error: e.message }; } finally { busy = ''; }
  }
</script>

<div class="prov-head">
  <div class="tabs" role="tablist" aria-label="Provider filter">
    {#each [['all', `All providers ${data.providers.length}`], ['enabled', `Enabled ${data.providers.filter(p => p.enabled).length}`], ['local', 'Local'], ['custom', 'Custom']] as [id, label]}
      <button class={tab === id ? "active" : ""} onclick={() => (tab = id)}>{label}</button>
    {/each}
  </div>
  <div class="search prov-search"><input placeholder="Search providers or models…" bind:value={query}/></div>
  <button class="btn primary" onclick={() => openAdd(null)}>+ Add Provider</button>
</div>

<div class="prov-stats" aria-label="Provider summary">
  <span><b>{data.providers.length}</b> providers</span>
  <span><b>{data.providers.filter(p => p.enabled).length}</b> enabled</span>
  <span><b>{data.providers.filter(isLocal).length}</b> local</span>
  <span><b>{oauthConnectedCount}/{oauthProviders.length}</b> OAuth connected</span>
</div>

{#if filtered.length}
  <div class="prov-grid">
    {#each filtered as p (p.id)}
      <article class="card prov-card">
        <div class="prov-card-head">
          <span class="avatar prov-avatar">{(p.name || '?')[0]}</span>
          <div class="prov-title">
            <div class="prov-name-row">
              <b>{p.name}</b>
              {#if isLocal(p)}<span class="pill grey">LOCAL</span>{/if}
              {#if !p.presetId}<span class="pill pink">CUSTOM</span>{/if}
            </div>
            <div class="muted small mono prov-ellipsis">{p.id} · {p.adapter}</div>
          </div>
          <span class="pill {p.enabled ? '' : 'amber'}">{p.enabled ? '● Enabled' : '● Paused'}</span>
        </div>
        <div class="urlbox prov-url"><span aria-hidden="true">🔗</span><code title={p.baseUrl}>{p.baseUrl}</code>
          <button class="iconbtn" title="Copy base URL" aria-label="Copy base URL of {p.name}"
            onclick={async () => toast(await copyText(p.baseUrl) ? 'Copied' : 'Copy failed')}>⧉</button></div>
        <div class="prov-models">
          <span class="muted small">⬡ {p.models?.length || 0} models</span>
          {#each (p.models || []).slice(0, 3) as m}<span class="prov-chip mono">{m}</span>{/each}
          {#if (p.models || []).length > 3}<span class="muted small">+{p.models.length - 3} more</span>{/if}
          {#if !(p.models || []).length}<span class="muted small">none yet — discover them below</span>{/if}
        </div>
        <div class="prov-card-foot">
          <span class="muted small">{p.hasApiKey ? `Key ${p.apiKeyMasked || 'set'}` : 'No API key'}</span>
          <button class="toggle {p.enabled ? 'on' : ''}" aria-label="Toggle {p.name}" onclick={() => toggle(p)}></button>
        </div>
        <div class="prov-actions">
          <button class="btn sm" disabled={busy === p.id} onclick={() => test(p)}>{busy === p.id ? 'Testing…' : 'Test'}</button>
          <button class="btn sm" disabled={busy === p.id} onclick={() => test(p, true)}>Discover models</button>
          <button class="btn sm" onclick={() => openEdit(p)}>Edit</button>
          <button class="btn sm danger" onclick={() => remove(p)}>Delete</button>
        </div>
      </article>
    {/each}
  </div>
{:else}
  <div class="card empty"><div class="big">⬡</div>No providers match. Add one from a preset below.</div>
{/if}

<section class="card prov-section" aria-labelledby="oauth-heading">
  <div class="prov-section-head">
    <div class="prov-title">
      <h3 id="oauth-heading">OAuth providers</h3>
      <p class="sub">All OAuth providers in one place. One-click presets sign you in with a
        public-client PKCE or device-code flow — no client ID or secret to paste. Each browser
        flow completes on that provider's <b>own callback port</b> (shown on its card).
        Presets marked <b>OWN APP</b> need your own registered app's client ID (Edit to add it).
        Tokens are stored only on this gateway and never shown here.</p>
    </div>
    <div class="prov-actions">
      <button class="btn sm" disabled={oauthLoading} onclick={loadOAuth}>{oauthLoading ? 'Loading…' : 'Reload'}</button>
      <button class="btn sm primary" disabled={!oauthLive} onclick={openOAuthAdd}>+ Add custom OAuth provider</button>
    </div>
  </div>

  {#if oauthError}
    <div class="banner prov-banner" role="alert">{oauthError}</div>
  {:else if oauthLoading}
    <p class="muted small">Loading OAuth providers from the gateway…</p>
  {:else if !oauthProviders.length}
    <div class="empty prov-empty">
      <div class="big">🔐</div>
      No OAuth providers configured yet.<br/>
      <span class="small">Add one with its authorization, token and (optional) device URLs — or
        configure <code class="mono">oauthProviders</code> in config.json.</span>
    </div>
  {:else}
    <div class="prov-grid">
      {#each oauthProviders as p (p.id)}
        <article class="prov-oauth-card">
          <div class="prov-card-head">
            <span class="avatar prov-avatar">{(p.name || '?')[0]}</span>
            <div class="prov-title">
              <div class="prov-name-row"><b>{p.name}</b>
                {#if p.oneClick}<span class="pill">ONE-CLICK</span>{/if}
                {#if p.requiresOwnApp}<span class="pill amber">OWN APP</span>{/if}
                {#if p.builtIn && !p.oneClick && !p.requiresOwnApp}<span class="pill grey">BUILT-IN</span>{/if}
                {#if p.overridden}<span class="pill grey">YOUR OVERRIDE</span>{/if}
                {#if p.sharedLogin}<span class="pill grey">SHARED LOGIN</span>{/if}
                {#if p.refreshOwner}<span class="pill grey">REFRESH OWNER</span>{/if}
              </div>
              <div class="muted small mono prov-ellipsis">{p.id}</div>
            </div>
            <span class="pill {p.connected ? '' : 'grey'}">{p.connected ? '● Connected' : '○ Not connected'}</span>
          </div>

          {#if p.description}<p class="muted small" style="margin:0">{p.description}
            {#if p.requiresOwnApp && p.setupUrl}<a href={p.setupUrl} target="_blank" rel="noopener">Register your app ↗</a>{/if}
          </p>{/if}
          <dl class="prov-meta">
            {#if p.authUrl}<div><dt>Authorize</dt><dd class="mono" title={p.authUrl}>{p.authUrl}</dd></div>{/if}
            <div><dt>Token</dt><dd class="mono" title={p.tokenUrl}>{p.tokenUrl}</dd></div>
            {#if p.deviceUrl}<div><dt>Device</dt><dd class="mono" title={p.deviceUrl}>{p.deviceUrl}</dd></div>{/if}
            {#if p.callbackPort}<div><dt>Callback</dt><dd class="mono" title={p.redirectUri}>{p.redirectUri} · own port {p.callbackPort}</dd></div>{/if}
            <div><dt>Flow</dt><dd class="mono">{p.flow}</dd></div>
            <div><dt>Client ID</dt><dd class="mono" title={p.clientId}>
              {p.clientId || (p.flow === 'openrouter-pkce' ? 'none — no client registration' : 'not set — Edit to add yours')}</dd></div>
            <div><dt>Secret</dt><dd>
              {#if p.clientSecretEnv}
                <span class="mono">{p.clientSecretEnv}</span>
                <span class="pill {p.hasClientSecretEnv ? '' : 'amber'}">{p.hasClientSecretEnv ? 'env set' : 'env not set'}</span>
              {:else}<span class="muted">none — public client (PKCE)</span>{/if}
            </dd></div>
            {#if p.scopes?.length}
              <div><dt>Scopes</dt><dd class="prov-scopes">
                {#each p.scopes as s}<span class="prov-chip mono">{s}</span>{/each}
              </dd></div>
            {/if}
          </dl>

          {#if waitingFor === p.id}
            <div class="prov-waiting" role="status">
              <span>Waiting for sign-in in the other tab — checking the gateway automatically.</span>
              {#if authLink?.id === p.id}
                <a href={authLink.url} target="_blank" rel="noopener">Open sign-in page</a>
              {/if}
              <span class="prov-actions">
                <button class="btn sm" onclick={loadOAuth}>Check now</button>
                <button class="btn sm" onclick={stopWaiting}>Stop waiting</button>
              </span>
            </div>
          {/if}

          {#if deviceFlow?.providerId === p.id}
            <div class="prov-device" role="status">
              <div class="muted small">Enter this code{p.name ? ` for ${p.name}` : ''}:</div>
              <div class="prov-device-code mono">{deviceFlow.userCode}</div>
              <div class="prov-actions">
                <button class="btn sm" onclick={async () => toast(await copyText(deviceFlow.userCode) ? 'Code copied' : 'Copy failed')}>Copy code</button>
                {#if deviceFlow.verificationUrl}
                  <a class="btn sm" href={deviceFlow.verificationUrl} target="_blank" rel="noopener">Open verification page</a>
                {/if}
                <button class="btn sm" disabled={busy === `oauth:${p.id}:poll`} onclick={() => pollDevice(p)}>
                  {busy === `oauth:${p.id}:poll` ? 'Checking…' : 'I entered it — check'}</button>
                <button class="btn sm" onclick={cancelDeviceFlow}>Cancel</button>
              </div>
              {#if deviceFlow.status}<div class="muted small">{deviceFlow.status} Code expires {new Date(deviceFlow.expiresAt).toLocaleTimeString()}.</div>{/if}
              {#if deviceFlow.error}<div class="prov-error" role="alert">{deviceFlow.error}</div>{/if}
            </div>
          {/if}

          {#if p.flow === 'manual-token' || p.flow === 'manual-pkce'}
            <div class="prov-actions" style="gap:8px">
              <input class="mono" style="flex:1;min-width:180px" type="password"
                placeholder={p.flow === 'manual-pkce' ? 'Paste final redirect URL or code…' : 'Paste token…'}
                bind:value={manualPaste[p.id]} aria-label="Paste token for {p.name}"/>
              <button class="btn sm" disabled={busy === `oauth:${p.id}:manual`}
                onclick={() => oauthManual(p)}>{busy === `oauth:${p.id}:manual` ? 'Saving…' : 'Finish sign-in'}</button>
            </div>
          {/if}
          <div class="prov-actions prov-oauth-actions">
            {#if !p.connectable}
              <button class="btn sm primary" onclick={() => openOAuthEdit(p)}>Add your client ID</button>
            {:else if p.preferredFlow === 'device'}
              <button class="btn sm primary" disabled={busy.startsWith(`oauth:${p.id}:`)} onclick={() => oauthDevice(p)}>
                {busy === `oauth:${p.id}:device` ? 'Starting…' : p.connected ? 'Reconnect' : 'Connect'}</button>
            {:else}
              <button class="btn sm primary" disabled={busy.startsWith(`oauth:${p.id}:`)} onclick={() => oauthConnect(p)}>
                {busy === `oauth:${p.id}:connect` ? 'Starting…' : p.connected ? 'Reconnect' : 'Connect'}</button>
            {/if}
            {#if p.connectable && p.deviceFlow && p.preferredFlow !== 'device'}
              <button class="btn sm" disabled={busy.startsWith(`oauth:${p.id}:`)}
                title="Sign in with a device code" onclick={() => oauthDevice(p)}>
                {busy === `oauth:${p.id}:device` ? 'Starting…' : 'Device code'}</button>
            {/if}
            {#if p.connectable && p.browserFlow && p.preferredFlow === 'device'}
              <button class="btn sm" disabled={busy.startsWith(`oauth:${p.id}:`)}
                title="Sign in in the browser (PKCE)" onclick={() => oauthConnect(p)}>
                {busy === `oauth:${p.id}:connect` ? 'Starting…' : 'Browser sign-in'}</button>
            {/if}
            {#if p.connected}
              {#if p.refreshable}
                <button class="btn sm" disabled={busy.startsWith(`oauth:${p.id}:`)} onclick={() => oauthRefresh(p)}>
                  {busy === `oauth:${p.id}:refresh` ? 'Refreshing…' : 'Refresh token'}</button>
              {/if}
              <button class="btn sm danger" disabled={busy.startsWith(`oauth:${p.id}:`)} onclick={() => oauthDisconnect(p)}>
                {busy === `oauth:${p.id}:disconnect` ? 'Disconnecting…' : 'Disconnect'}</button>
            {/if}
            <button class="btn sm" onclick={() => openOAuthEdit(p)}>Edit</button>
            {#if !p.builtIn || p.overridden}
              <button class="btn sm danger" disabled={busy.startsWith(`oauth:${p.id}:`)} onclick={() => oauthRemove(p)}>
                {p.overridden ? 'Reset to preset' : 'Remove'}</button>
            {/if}
          </div>
        </article>
      {/each}
    </div>
  {/if}
</section>

<section class="card prov-section" aria-labelledby="presets-heading">
  <div class="prov-section-head">
    <div class="prov-title">
      <h3 id="presets-heading">Provider presets</h3>
      <p class="sub">{data.presets.length} built-in presets — pick one, paste your key, done.</p>
    </div>
    <div class="search prov-search"><input placeholder="Search presets…" bind:value={presetQuery}/></div>
  </div>
  <div class="prov-preset-grid">
    {#each presets as p (p.id)}
      <button onclick={() => openAdd(p)} class="prov-preset">
        <span class="prov-card-head">
          <span class="avatar prov-preset-avatar">{(p.name || '?')[0]}</span>
          <span class="prov-title">
            <b class="prov-ellipsis">{p.name}</b>
            <span class="muted small prov-ellipsis">{p.adapter} · {p.category || 'cloud'}{p.requiresApiKey === false ? ' · no key' : ''}</span>
          </span>
          <span class="prov-plus" aria-hidden="true">+</span>
        </span>
        <span class="muted small mono prov-ellipsis" title={p.baseUrl}>{p.baseUrl}</span>
        {#if p.description}<span class="muted small prov-preset-desc">{p.description}</span>{/if}
      </button>
    {/each}
  </div>
  {#if !presets.length}<div class="empty">No presets match “{presetQuery}”.</div>{/if}
</section>

{#if drawer}
  <div class="drawer-wrap" role="presentation" onclick={(e) => e.target === e.currentTarget && (drawer = null)}>
    <div class="drawer">
      <div class="row"><span class="avatar" style="border-radius:13px">{drawer.mode === 'edit' ? '✎' : '+'}</span>
        <div><h3 style="margin:0;font-size:20px">{drawer.mode === 'edit' ? 'Edit Provider' : 'Add Provider'}</h3>
        <div class="muted small">Connect an upstream to your gateway</div></div>
        <button class="iconbtn right" onclick={() => (drawer = null)}>✕</button></div>
      <div style="margin-top:22px">
        <div class="field"><label for="pn">Name</label><input id="pn" placeholder="e.g. My Provider" bind:value={drawer.form.name}/></div>
        <div class="field"><label for="pid">Provider ID {drawer.mode === 'edit' ? '(fixed)' : '(optional, used as model prefix)'}</label>
          <input id="pid" placeholder="my-provider" bind:value={drawer.form.id} disabled={drawer.mode === 'edit'}/></div>
        <div class="field"><label for="pa">Adapter</label>
          <select id="pa" bind:value={drawer.form.adapter}>{#each ADAPTERS as a}<option value={a}>{a}</option>{/each}</select></div>
        <div class="field"><label for="pu">Base URL</label><input id="pu" placeholder="https://api.example.com/v1" bind:value={drawer.form.baseUrl}/>
          <div class="muted small" style="margin-top:5px">Must support the selected adapter.</div></div>
        <div class="field"><label for="pk">API Key {drawer.mode === 'edit' ? '(leave blank to keep current)' : ''}</label>
          <input id="pk" type="password" placeholder="••••••••••••••••" bind:value={drawer.form.apiKey} autocomplete="off"/>
          <div class="muted small" style="margin-top:5px">Stored locally in your gateway config. Never sent anywhere else.</div></div>
        <div class="field"><label for="pm">Models (one per line)</label>
          <textarea id="pm" rows="5" placeholder="model-a&#10;model-b" bind:value={drawer.form.models}></textarea></div>
        <div class="row" style="margin:6px 0 18px"><div><b>Enable immediately</b><div class="muted small">Route traffic to this provider after saving</div></div>
          <button class="toggle {drawer.form.enabled ? 'on' : ''} right" aria-label="Enable immediately" onclick={() => (drawer.form.enabled = !drawer.form.enabled)}></button></div>
        {#if testResult}
          <div class="banner" style={testResult.ok ? 'border-color:rgba(52,211,153,.45);background:rgba(52,211,153,.08);color:#a7f3d0' : ''}>
            {testResult.ok ? `✓ Connected${testResult.latencyMs != null ? ` · ${testResult.latencyMs}ms` : ''} · ${(testResult.models || []).length} models discovered` : `✕ ${testResult.error || 'Connection failed'}`}
          </div>
        {/if}
        <button class="btn" style="width:100%;margin-bottom:10px" disabled={busy === 'testform'} onclick={testForm}>
          {busy === 'testform' ? 'Testing connection…' : 'Test connection / discover models'}</button>
        <button class="btn primary" style="width:100%;padding:14px" disabled={busy === 'save'} onclick={save}>
          {busy === 'save' ? 'Saving…' : drawer.mode === 'edit' ? 'Save changes' : 'Add Provider'}</button>
        <button class="btn" style="width:100%;margin-top:10px" onclick={() => (drawer = null)}>Cancel</button>
        <p class="muted small" style="text-align:center;margin-top:14px">🛡 Test before saving · No data leaves your machine</p>
      </div>
    </div>
  </div>
{/if}

{#if oauthDrawer}
  <div class="drawer-wrap" role="presentation" onclick={(e) => e.target === e.currentTarget && (oauthDrawer = null)}>
    <div class="drawer" role="dialog" aria-label="{oauthDrawer.mode === 'edit' ? 'Edit' : 'Add'} OAuth provider">
      <div class="row"><span class="avatar" style="border-radius:13px">🔐</span>
        <div><h3 style="margin:0;font-size:20px">{oauthDrawer.mode === 'edit' ? 'Edit OAuth Provider' : 'Add OAuth Provider'}</h3>
        <div class="muted small">Saved to this gateway's config.json</div></div>
        <button class="iconbtn right" aria-label="Close" onclick={() => (oauthDrawer = null)}>✕</button></div>
      <div style="margin-top:22px">
        {#if oauthDrawer.preset}
          <div class="banner" style="margin-bottom:16px">
            {#if oauthDrawer.preset.requiresOwnApp}
              This preset needs your own registered app — no shared client ID is seeded for it.
              {#if oauthDrawer.preset.setupUrl}<a href={oauthDrawer.preset.setupUrl} target="_blank" rel="noopener">Register your app ↗</a>{/if}
              Paste its client ID below; saving stores your override.
            {:else}
              Built-in one-click preset. Saving stores your override; Reset to preset removes it.
            {/if}
          </div>
        {/if}
        <div class="field"><label for="on">Name</label>
          <input id="on" placeholder="e.g. My OAuth Provider" bind:value={oauthDrawer.form.name}/></div>
        <div class="field"><label for="oid">Provider ID {oauthDrawer.mode === 'edit' ? '(fixed)' : '(optional, derived from name)'}</label>
          <input id="oid" placeholder="my-oauth-provider" bind:value={oauthDrawer.form.id}
            disabled={oauthDrawer.mode === 'edit'} autocomplete="off" spellcheck="false"/></div>
        <div class="field"><label for="oau">Authorization URL</label>
          <input id="oau" placeholder="https://provider.example/oauth/authorize" bind:value={oauthDrawer.form.authUrl}
            autocomplete="off" spellcheck="false"/>
          <div class="muted small" style="margin-top:5px">PKCE (S256) sign-in starts here. Register the redirect URI
            <code class="mono prov-wrap">{redirectHint}</code> with the provider.</div></div>
        <div class="field"><label for="otu">Token URL</label>
          <input id="otu" placeholder="https://provider.example/oauth/token" bind:value={oauthDrawer.form.tokenUrl}
            autocomplete="off" spellcheck="false"/></div>
        <div class="field"><label for="odu">Device URL (optional)</label>
          <input id="odu" placeholder="https://provider.example/oauth/device" bind:value={oauthDrawer.form.deviceUrl}
            autocomplete="off" spellcheck="false"/>
          <div class="muted small" style="margin-top:5px">Enables the device-code flow for headless sign-in.</div></div>
        <div class="field"><label for="oci">Client ID</label>
          <input id="oci" placeholder="client id from the provider" bind:value={oauthDrawer.form.clientId}
            autocomplete="off" spellcheck="false"/></div>
        <div class="field"><label for="osc">Scopes (space or comma separated)</label>
          <input id="osc" placeholder="openid profile models.read" bind:value={oauthDrawer.form.scopes}
            autocomplete="off" spellcheck="false"/></div>
        <div class="field"><label for="ose">Client secret env var (optional)</label>
          <input id="ose" placeholder="MY_PROVIDER_CLIENT_SECRET" bind:value={oauthDrawer.form.clientSecretEnv}
            autocomplete="off" spellcheck="false"/>
          <div class="muted small" style="margin-top:5px">Name of the environment variable holding the secret —
            never paste the secret itself. Leave blank for a public PKCE client.</div></div>
        {#if oauthDrawer.error}
          <div class="banner" role="alert">{oauthDrawer.error}</div>
        {/if}
        <button class="btn primary" style="width:100%;padding:14px" disabled={busy === 'oauth:save'} onclick={saveOAuth}>
          {busy === 'oauth:save' ? 'Saving…' : oauthDrawer.mode === 'edit' ? 'Save changes' : 'Add OAuth Provider'}</button>
        <button class="btn" style="width:100%;margin-top:10px" onclick={() => (oauthDrawer = null)}>Cancel</button>
        <p class="muted small" style="text-align:center;margin-top:14px">🛡 URLs must be https (localhost excepted) · secrets stay in your environment</p>
      </div>
    </div>
  </div>
{/if}

<style>
  /* Providers page — black / deep-red, scoped. Every grid collapses to one
     column before it can overflow: minmax(min(100%, …), 1fr). */
  .prov-head{display:flex;align-items:center;gap:12px;flex-wrap:wrap;margin-bottom:14px;min-width:0}
  .prov-search{width:min(280px,100%);margin-left:auto}
  .prov-stats{display:flex;gap:10px 22px;flex-wrap:wrap;color:var(--muted);font-size:13.5px;margin:0 2px 16px}
  .prov-stats b{color:var(--text);font-size:16px}
  .prov-grid{display:grid;gap:16px;grid-template-columns:repeat(auto-fill,minmax(min(100%,340px),1fr))}
  .prov-card,.prov-oauth-card{min-width:0;display:flex;flex-direction:column;gap:14px}
  .prov-oauth-card{background:#0c0c0c;border:1px solid var(--border);border-radius:var(--radius);padding:18px}
  .prov-card-head{display:flex;align-items:center;gap:12px;min-width:0}
  .prov-avatar{width:48px;height:48px;border-radius:14px;font-size:20px}
  .prov-title{min-width:0;flex:1}
  .prov-name-row{display:flex;align-items:center;gap:8px;flex-wrap:wrap;min-width:0}
  .prov-name-row b{font-size:17px;overflow-wrap:anywhere}
  .prov-ellipsis{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:100%}
  .prov-wrap{overflow-wrap:anywhere}
  .prov-url{margin:0}
  .prov-url code{flex:1;min-width:0}
  .prov-models{display:flex;align-items:center;gap:6px;flex-wrap:wrap;min-width:0}
  .prov-chip{background:var(--panel2);border:1px solid var(--border-soft);border-radius:999px;
    padding:2px 9px;font-size:12px;color:var(--muted);max-width:100%;overflow:hidden;
    text-overflow:ellipsis;white-space:nowrap}
  .prov-card-foot{display:flex;align-items:center;justify-content:space-between;gap:12px;
    border-top:1px solid var(--border-soft);padding-top:13px;min-width:0}
  .prov-actions{display:flex;gap:6px;flex-wrap:wrap;align-items:center;min-width:0}
  .prov-actions .btn{white-space:nowrap}
  .prov-section{margin-top:20px;min-width:0}
  .prov-section-head{display:flex;align-items:flex-start;gap:14px;flex-wrap:wrap;margin-bottom:18px;min-width:0}
  .prov-section-head .sub{max-width:72ch}
  .prov-banner{margin:0}
  .prov-empty{padding:34px 16px}
  .prov-meta{display:grid;gap:8px;margin:0;min-width:0}
  .prov-meta>div{display:grid;grid-template-columns:82px minmax(0,1fr);gap:10px;align-items:baseline}
  .prov-meta dt{color:var(--faint);font-size:11.5px;font-weight:600;text-transform:uppercase;letter-spacing:.6px}
  .prov-meta dd{margin:0;font-size:13px;color:#e5e5e5;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;min-width:0}
  .prov-meta dd.prov-scopes{display:flex;gap:5px;flex-wrap:wrap;white-space:normal;overflow:visible}
  .prov-waiting,.prov-device{border:1px solid rgba(229,9,20,.4);background:var(--accent-dim);
    border-radius:12px;padding:13px 15px;display:grid;gap:10px;font-size:13.5px;min-width:0}
  .prov-device-code{font-size:30px;font-weight:700;letter-spacing:4px;color:#fff;overflow-wrap:anywhere}
  .prov-error{color:#ff8a8f;font-size:13.5px;overflow-wrap:anywhere}
  .prov-oauth-actions{border-top:1px solid var(--border-soft);padding-top:13px;margin-top:auto}
  .prov-preset-grid{display:grid;gap:12px;grid-template-columns:repeat(auto-fill,minmax(min(100%,260px),1fr))}
  .prov-preset{display:flex;flex-direction:column;gap:8px;text-align:left;min-width:0;
    background:#0c0c0c;border:1px solid var(--border);border-radius:16px;padding:15px;transition:.18s}
  .prov-preset:hover{border-color:rgba(229,9,20,.55);transform:translateY(-2px)}
  .prov-preset-avatar{width:38px;height:38px;border-radius:11px}
  .prov-plus{color:var(--rose);font-weight:800;font-size:18px;flex:none}
  .prov-preset-desc{display:-webkit-box;-webkit-line-clamp:2;line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
  @media (max-width:560px){
    .prov-search{margin-left:0;width:100%}
    .prov-meta>div{grid-template-columns:minmax(0,1fr);gap:2px}
    .prov-device-code{font-size:24px;letter-spacing:2px}
  }
</style>
