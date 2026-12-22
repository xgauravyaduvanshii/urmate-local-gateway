<script>
  import { onMount } from 'svelte';
  let { data, toast, refresh } = $props();

  // Built-in Claude Web — top feature alongside MuseAI. State from
  // /api/claudeweb/* (sidecar lifecycle + extension cookie sync).
  let status = $state(null);
  let unreachable = $state(false);
  let busy = $state('');
  let syncPassword = $state('');
  let port = $state(8769);
  let model = $state('claude-sonnet-4');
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
    } catch { unreachable = true; }
  }
  onMount(loadStatus);

  async function act(name, fn, okMsg) {
    busy = name;
    try { await fn(); await loadStatus(); refresh?.(); if (okMsg) toast?.(okMsg); }
    catch (e) { toast?.(e.message || String(e)); }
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
        model, messages: chatMessages.map(m => ({ role: m.role, content: m.content }))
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
  <h2>Claude Web <span class="badge new">NEW</span></h2>
  <p>Your own claude.ai session as an OpenAI-compatible provider — no API key needed. Sync cookies with the companion extension, start the sidecar, and route <code>claudeweb/claude-sonnet-4</code> from any client.</p>
</div>

{#if unreachable}
  <div class="card empty">Gateway API unreachable — start the gateway and refresh.</div>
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
    <p>Models: {#each status.gatewayModels as m}<code>{m}</code> {/each}</p>
    <p>Cloudflare note: claude.ai bot-checks plain HTTP clients — for reliable
      requests install the optional transport where the gateway runs:
      <code>pip install curl_cffi</code>. If your network is still challenged,
      set a proxy in the sidecar config (<code>proxy</code> key or
      <code>CLAUDEWEB_PROXY</code>).</p>
  </div>

  <div class="card">
    <h3>Extension cookie sync</h3>
    <p>Set a sync password here, enter the same password + this gateway URL in the Urmate extension, open claude.ai while signed in, and enable auto-sync. Cookies go only to your gateway and are stored privately on this machine.</p>
    <div class="row">
      <input type="password" placeholder={status.syncPasswordSet ? 'New sync password' : 'Sync password (min 6 chars)'} bind:value={syncPassword} style="flex:1;min-width:0">
      <button class="btn primary" disabled={busy || syncPassword.length < 6}
        onclick={() => act('pw', async () => { await api('/api/claudeweb/sync-password', { method: 'POST', body: { password: syncPassword } }); syncPassword = ''; }, 'Sync password saved')}>
        {status.syncPasswordSet ? 'Change password' : 'Set password'}
      </button>
    </div>
  </div>

  <div class="card">
    <h3>Test chat</h3>
    <div class="row">
      <select bind:value={model}>
        {#each status.models as m}<option value={m}>{m}</option>{/each}
      </select>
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
{/if}

<style>
  .row { display: flex; gap: 10px; align-items: center; flex-wrap: wrap; margin: 10px 0; }
  .chat-log { display: flex; flex-direction: column; gap: 8px; margin: 12px 0; max-height: 420px; overflow-y: auto; overflow-x: hidden; }
  .bubble { padding: 10px 14px; border-radius: 16px; white-space: pre-wrap; max-width: 100%; overflow-wrap: anywhere; word-break: break-word; }
  .bubble.user { align-self: flex-end; background: rgba(255,45,85,.18); }
  .bubble.assistant { align-self: flex-start; background: rgba(255,255,255,.06); }
</style>
