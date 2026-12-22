<script>
  import { onMount } from 'svelte';
  import WebAccounts from '../components/WebAccounts.svelte';
  let { data, toast, refresh } = $props();

  // Built-in Claude Web — top feature alongside MuseAI. State from
  // /api/claudeweb/* (sidecar lifecycle + extension cookie sync).
  let status = $state(null);
  let unreachable = $state(false);
  let busy = $state('');
  let port = $state(8769);
  let model = $state('claude-sonnet-5.6');
  let refreshing = $state(false);
  let effort = $state('medium');
  let chatInput = $state('');
  let chatMessages = $state([]);
  let chatting = $state(false);

  async function api(path, opts = {}) {
    const res = await fetch(path, {
      headers: { 'content-type': 'application/json' }, ...opts,
      body: opts.body === undefined ? undefined : JSON.stringify(opts.body)
    });
    const text = await res.text();
    let body = null;
    try { body = text ? JSON.parse(text) : null; } catch { /* non-JSON */ }
    if (!res.ok) throw new Error(body?.error?.message || body?.error || `HTTP ${res.status}`);
    return body;
  }

  async function loadStatus() {
    try {
      status = await api('/api/claudeweb/status');
      unreachable = false;
      port = status.port;
      return true;
    } catch { unreachable = true; return false; }
  }
  onMount(loadStatus);

  // Reload status + model list (mirrors the MuseAI page refresh button).
  async function refreshStatus() {
    if (refreshing) return;
    refreshing = true;
    const ok = await loadStatus();
    refreshing = false;
    if (ok) { refresh?.(); toast?.('Claude Web status refreshed'); }
    else toast?.('Could not reach the gateway — is it running?', true);
  }

  const CATALOG = [
    { id: 'claude-sonnet-5.6', label: 'Sonnet 5.6', badge: 'Default' },
    { id: 'claude-haiku-5.5', label: 'Haiku 5.5', badge: 'Fast' },
    { id: 'claude-fable-5.2', label: 'Fable 5.2', badge: 'Plan' },
    { id: 'claude-fable-5.1', label: 'Fable 5.1', badge: 'Plan' },
    { id: 'claude-fable-5', label: 'Fable 5', badge: 'Plan' },
    { id: 'claude-opus-5.6', label: 'Opus 5.6', badge: 'Plan' },
    { id: 'claude-opus-5.5', label: 'Opus 5.5', badge: 'Plan' },
    { id: 'claude-opus-5', label: 'Opus 5', badge: 'Plan' },
    { id: 'claude-opus-4.8', label: 'Opus 4.8', badge: 'Plan' },
    { id: 'claude-opus-4.7', label: 'Opus 4.7', badge: 'Plan' },
    { id: 'claude-opus-4.6', label: 'Opus 4.6', badge: 'Plan' },
    { id: 'claude-opus-3', label: 'Opus 3', badge: 'Plan' }
  ];
  // API models may be plain ids or objects with label/plan/locked metadata;
  // merge them over the catalog so badges and locked state always render.
  function normModel(m) {
    if (typeof m === 'string') return { id: m, label: m };
    const id = m.id || m.name || m.model || '';
    return { id, label: m.label || m.displayName || m.name || id,
      locked: !!(m.locked || m.disabled), badge: m.badge || m.plan || '' };
  }
  const models = $derived.by(() => {
    const byId = new Map(CATALOG.map((m) => [m.id, { ...m }]));
    for (const raw of status?.models || []) {
      const m = normModel(raw);
      if (!m.id) continue;
      const known = byId.get(m.id);
      byId.set(m.id, known
        ? { ...known, ...m, label: m.label !== m.id ? m.label : known.label,
            badge: m.badge || known.badge, locked: m.locked || !!known.locked }
        : m);
    }
    return [...byId.values()];
  });

  async function act(name, fn, okMsg) {
    busy = name;
    try { await fn(); await loadStatus(); refresh?.(); if (okMsg) toast?.(okMsg); }
    catch (e) { toast?.(e.message || String(e), true); }
    busy = '';
  }

  async function sendChat() {
    const text = chatInput.trim();
    if (!text || chatting) return;
    chatInput = '';
    chatMessages = [...chatMessages, { role: 'user', content: text }];
    chatting = true;
    try {
      const r = await api('/api/claudeweb/chat', { method: 'POST', body: {
        model, effort, reasoning_effort: effort, messages: chatMessages.map(m => ({ role: m.role, content: m.content }))
      }});
      const reply = r?.choices?.[0]?.message?.content || '(empty reply)';
      chatMessages = [...chatMessages, { role: 'assistant', content: reply }];
    } catch (e) {
      chatMessages = [...chatMessages, { role: 'assistant', content: `Error: ${e.message}` }];
    }
    chatting = false;
  }
</script>

<div class="page-head">
  <div>
  <h2>Claude Web <span class="badge new">NEW</span></h2>
  <p>Your own claude.ai session as an OpenAI-compatible provider — no API key needed. Sync cookies with the companion extension, start the sidecar, and route <code>claudeweb/claude-sonnet-5.6</code> from any client.</p>
  </div>
  <button class="btn sm refresh-btn" disabled={refreshing} onclick={refreshStatus}
    title="Reload Claude Web status and models" aria-label="Refresh Claude Web status">
    <span class="spin-ico {refreshing ? 'spin' : ''}" aria-hidden="true">↻</span>
    {refreshing ? 'Refreshing…' : 'Refresh status'}</button>
</div>

{#if unreachable}
  <div class="card empty">Gateway API unreachable — start the gateway, then retry.
    <div class="row" style="justify-content:center;margin-top:10px">
      <button class="btn sm refresh-btn" disabled={refreshing} onclick={refreshStatus}>
        <span class="spin-ico {refreshing ? 'spin' : ''}" aria-hidden="true">↻</span>
        {refreshing ? 'Refreshing…' : 'Retry'}</button>
    </div></div>
{:else if status}
  <div class="card">
    <div class="row">
      <b>Status:</b> {status.running ? 'Running' : 'Stopped'} · port {status.port}
      · Cookie: {status.cookieConfigured ? 'synced ✓' : 'not synced'}
      · Proxy: {status.proxyConfigured ? 'configured ✓' : 'none'}
      {#if status.lastSyncAt}· Last sync {status.lastSyncAt}{/if}
    </div>
    <div class="row">
      {#if status.running}
        <button class="btn" disabled={busy} onclick={() => act('stop', () => api('/api/claudeweb/stop', { method: 'POST', body: {} }), 'Claude Web stopped')}>Stop</button>
      {:else}
        <button class="btn primary" disabled={busy} onclick={() => act('start', () => api('/api/claudeweb/start', { method: 'POST', body: {} }), 'Claude Web started')}>Start Claude Web</button>
      {/if}
      <label>Port <input type="number" bind:value={port} min="1024" max="65535" style="width:90px"></label>
      <button class="btn" disabled={busy} onclick={() => act('port', () => api('/api/claudeweb/config', { method: 'POST', body: { port } }), 'Port saved')}>Save port</button>
    </div>
    <div class="model-list" aria-label="Claude Web models">
      {#each models as m (m.id)}
        <button class="model-chip {model === m.id ? 'selected' : ''} {m.locked ? 'locked' : ''}"
          disabled={m.locked} aria-pressed={model === m.id}
          title={m.locked ? `${m.label} is locked on your plan` : `Use ${m.label}`}
          onclick={() => (model = m.id)}>
          {#if m.locked}<span aria-hidden="true">🔒</span>{/if}{m.label}
          <code>claudeweb/{m.id}</code>
          {#if m.badge}<span class="badge {m.locked ? 'locked' : m.badge === 'Default' ? 'new' : 'plan'}">{m.badge}</span>{/if}
        </button>
      {/each}
    </div>
    <p>Cloudflare note: claude.ai bot-checks plain HTTP clients — for reliable
      requests install the optional transport where the gateway runs:
      <code>pip install curl_cffi</code>. If your network is still challenged,
      set a proxy in the sidecar config (<code>proxy</code> key or
      <code>CLAUDEWEB_PROXY</code>).</p>
  </div>

  <div class="card">
    <h3>Extension cookie sync</h3>
    <p>One shared sync password covers MuseAI, Gemini Web, ChatGPT Web and Claude Web. Set or change it on the <b>MuseAI</b> page, enter the same password + this gateway URL in the Urmate extension, open claude.ai while signed in, and enable auto-sync. <b>After updating, reload the extension (v3.6.1+) at chrome://extensions, open claude.ai, then Sync Claude now</b> — this sends cf_clearance + your browser User-Agent, both required to avoid HTTP 403. Cookies go only to your gateway and are stored privately on this machine.</p>
  </div>

  <WebAccounts provider="claudeweb" name="Claude Web" {toast}/>

  <div class="card">
    <h3>Test chat</h3>
    <div class="row">
      <select bind:value={model} aria-label="Model" style="max-width:320px">
        {#each models as m (m.id)}
          <option value={m.id} disabled={m.locked}>{m.locked ? '🔒 ' : ''}{m.label}{m.badge ? ` · ${m.badge}` : ''}</option>
        {/each}
      </select>
      <span class="seg-label" id="claudeweb-seg">Effort</span>
      <span class="segmented" role="group" aria-labelledby="claudeweb-seg">
        {#each [['low', 'Low'], ['medium', 'Medium'], ['high', 'High'], ['max', 'Max']] as [value, label]}
          <button class={effort === value ? 'active' : ''} aria-pressed={effort === value}
            onclick={() => (effort = value)}>{label}</button>
        {/each}
      </span>
    </div>
    <div class="chat-log">
      {#each chatMessages as m}
        <div class="bubble {m.role}"><b>{m.role === 'user' ? 'You' : 'Claude'}:</b> {m.content}</div>
      {/each}
      {#if chatting}<div class="bubble assistant">Thinking…</div>{/if}
    </div>
    <div class="row">
      <input placeholder="Ask Claude…" bind:value={chatInput}
        onkeydown={(e) => { if (e.key === 'Enter') sendChat(); }} style="flex:1;min-width:0">
      <button class="btn primary" disabled={chatting || !status.running} onclick={sendChat}>Send</button>
    </div>
    {#if !status.running}<p>Start Claude Web above to test chat.</p>{/if}
  </div>
{:else}
  <div class="card empty" role="status"><span class="spin" style="display:inline-block" aria-hidden="true">↻</span>
    Loading Claude Web status…</div>
{/if}

<style>
  .row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin: 8px 0; }
  .chat-log { display: flex; flex-direction: column; gap: 7px; margin: 10px 0; max-height: 380px; overflow-y: auto; overflow-x: hidden; }
  .bubble { padding: 8px 12px; border-radius: 13px; white-space: pre-wrap; max-width: 100%; overflow-wrap: anywhere; word-break: break-word; }
  .bubble.user { align-self: flex-end; background: rgba(255,45,85,.18); }
  .bubble.assistant { align-self: flex-start; background: rgba(255,255,255,.06); }
</style>
