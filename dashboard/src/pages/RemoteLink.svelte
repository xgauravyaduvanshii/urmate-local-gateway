<script>
  import { onMount } from 'svelte';
  import qrcode from 'qrcode-generator';
  import { loadEndpoint, mutate, copyText } from '../lib/api.js';
  let { data, toast, go } = $props();
  let tunl = $state(null), busy = $state(''), token = $state(''), subdomain = $state('');
  const fallback = { running: false, url: null, subdomain: null, installed: false,
    nodeAvailable: true, tokenConfigured: false, tokenSource: 'none', autoStart: false,
    state: 'stopped', installing: false, starting: false, lastError: null, verified: false };

  async function load() {
    const r = await loadEndpoint('/api/tunl/status', fallback);
    tunl = r.data;
    if (!subdomain && tunl?.subdomain) subdomain = tunl.subdomain;
  }
  onMount(() => {
    load();
    const t = setInterval(load, 3000);
    return () => clearInterval(t);
  });

  // Real, scannable QR of the exact public link (qrcode-generator, MIT).
  const qr = $derived.by(() => {
    const url = tunl?.running ? tunl.url : null;
    if (!url) return null;
    try {
      const q = qrcode(0, 'M');
      q.addData(url);
      q.make();
      const n = q.getModuleCount();
      const cells = [];
      for (let y = 0; y < n; y++) for (let x = 0; x < n; x++)
        if (q.isDark(y, x)) cells.push([x, y]);
      return { n, cells, url };
    } catch { return null; }
  });

  async function start() {
    busy = 'start';
    const body = {};
    if (token.trim()) body.token = token.trim();
    if (subdomain.trim()) body.subdomain = subdomain.trim().toLowerCase();
    const r = await mutate('/api/tunl/start', 'POST', body);
    token = '';
    if (r.data?.url) { tunl = r.data; toast(`Tunnel live: ${r.data.url}`); }
    else { await load(); toast(r.error?.message || tunl?.lastError || 'Tunnel failed to start', true); }
    busy = '';
  }
  async function stop() {
    busy = 'stop';
    const r = await mutate('/api/tunl/stop', 'POST', {});
    if (r.data) tunl = r.data; else await load();
    toast('Tunnel stopped');
    busy = '';
  }
  async function restart() {
    busy = 'restart';
    await mutate('/api/tunl/stop', 'POST', {});
    busy = '';
    await start(); // same persisted subdomain -> identical URL
  }
  async function verify() {
    busy = 'verify';
    const r = await mutate('/api/tunl/verify', 'POST', {});
    if (r.data) tunl = r.data;
    toast('Verifying the public link…');
    setTimeout(load, 4000);
    busy = '';
  }
  async function save(patch, label) {
    const r = await mutate('/api/tunl/config', 'POST', patch);
    if (r.data) tunl = r.data; else await load();
    toast(r.error?.message || label, !!r.error);
  }
  const copy = async (text, label) =>
    toast(await copyText(text) ? `${label} copied` : 'Copy failed');
</script>

{#if !tunl}<div class="card empty">Loading…</div>
{:else}
  {#if !data.authEnabled}
    <div class="banner">⚠ <span><b>No gateway key.</b> Anyone with the public link could use your
      gateway. Create a key before sharing it.
      <button class="btn sm primary" style="margin-left:8px" onclick={() => go('keys')}>Create a key</button></span></div>
  {/if}

  <div class="grid" style="grid-template-columns:2fr 1fr" id="remote-grid">
    <div class="card">
      <div class="row"><div><h3>Remote Link — built-in tunl tunnel</h3>
        <p class="sub">One click gives this gateway a stable public HTTPS URL via the tunl SDK.
          Restarts reconnect under the same subdomain, so the link never changes.</p></div>
        <span class="pill {tunl.running ? '' : 'grey'} right">
          {tunl.running ? (tunl.verified ? '● Live · verified' : '● Live · verifying…')
            : tunl.installing ? '◌ Installing SDK…' : tunl.starting ? '◌ Starting…'
            : tunl.state === 'error' ? '● Error' : '○ Off'}</span></div>

      {#if !tunl.nodeAvailable}
        <div class="banner" style="margin-top:10px">⚠ <span><b>Node.js 20+ not found.</b>
          The tunnel runs the tunl SDK on Node.js. Install Node.js, then start the tunnel.</span></div>
      {/if}
      {#if tunl.lastError && !tunl.running}
        <div class="banner" style="margin-top:10px">⚠ <span>{tunl.lastError}</span></div>
      {/if}
      {#if tunl.verifyError && tunl.running && !tunl.verified}
        <div class="banner" style="margin-top:10px">⚠ <span>{tunl.verifyError}</span></div>
      {/if}

      {#if tunl.running && tunl.url}
        <div class="urlbox" style="margin-top:12px"><span>🔗</span><code>{tunl.url}</code>
          <button class="btn sm primary right" onclick={() => copy(tunl.url, 'Link')}>⧉ Copy link</button></div>
        <div class="urlbox" style="margin-top:8px"><span>⚡</span><code>{tunl.url}/v1</code>
          <button class="btn sm right" onclick={() => copy(`${tunl.url}/v1`, 'API base URL')}>⧉ Copy API URL</button></div>
        <p class="muted small" style="margin-top:10px">
          {tunl.verified
            ? `Verified reachable${tunl.verifiedAt ? ` at ${tunl.verifiedAt}` : ''} — the gateway probed the public link itself.`
            : 'Probing the public link to verify it serves this gateway…'}
          Paste the link as the gateway URL in the Chrome extension, or use the
          <code>/v1</code> URL as a client base URL with your gateway key.</p>
        <div class="row" style="margin-top:10px;gap:10px">
          <a class="btn" href={tunl.url} target="_blank" rel="noreferrer">Open link ↗</a>
          <button class="btn" disabled={busy !== ''} onclick={verify}>Verify again</button>
          <button class="btn" disabled={busy !== ''} onclick={restart}>
            {busy === 'restart' || busy === 'start' ? 'Restarting…' : 'Restart (same link)'}</button>
          <button class="btn primary" disabled={busy !== ''} onclick={stop}>
            {busy === 'stop' ? 'Stopping…' : 'Stop tunnel'}</button>
        </div>
      {:else}
        <div class="row" style="margin-top:12px;gap:10px">
          <button class="btn primary" disabled={busy !== '' || tunl.installing || tunl.starting} onclick={start}>
            {tunl.installing ? 'Installing SDK…' : busy === 'start' || tunl.starting ? 'Starting…' : 'Start tunnel'}</button>
          {#if tunl.subdomain}<span class="muted small">Your link will be
            <code>https://{tunl.subdomain}.tunl.cloud</code></span>{/if}
        </div>
      {/if}

      <div class="grid g2" style="margin-top:14px">
        <div class="field"><label for="tunl-token">tunl token
          {tunl.tokenConfigured
            ? `(configured via ${tunl.tokenSource === 'cli-login' ? 'saved tunl CLI login' : tunl.tokenSource === 'env' ? 'TUNNEL_TOKEN' : 'saved token'} — leave blank to keep)`
            : '(required once)'}</label>
          <input id="tunl-token" type="password" autocomplete="off" bind:value={token}
            placeholder={tunl.tokenConfigured ? '•••••••• (already configured)' : 'Paste your tunl API token'}/>
          <p class="muted small" style="margin-top:6px">Create one at
            <a href="https://urmate.tech/dashboard/tunnel/settings/api-tokens" target="_blank" rel="noreferrer">urmate.tech → Tunnel → API Tokens</a>,
            or run <code>tunl login</code> once on this machine. Stored only here
            (owner-only file), never shown again.</p></div>
        <div class="field"><label for="tunl-subdomain">Subdomain (your stable link)</label>
          <input id="tunl-subdomain" bind:value={subdomain} placeholder="auto-generated on first start"/>
          <p class="muted small" style="margin-top:6px">
            {subdomain ? `https://${subdomain}.tunl.cloud` : 'Leave blank and one is generated and remembered.'}</p></div>
      </div>
      <div class="row" style="margin-top:10px">
        <button class="btn" disabled={busy !== ''}
          onclick={() => save({ ...(token.trim() ? { token: token.trim() } : {}),
            ...(subdomain.trim() ? { subdomain: subdomain.trim().toLowerCase() } : {}) },
            'Tunnel settings saved')}>Save settings</button>
      </div>

      <div class="switch-row"><div><b>Auto-start with the gateway</b>
          <div class="muted small">Bring the tunnel up (same link) whenever the gateway starts;
            crashes auto-restart under the same subdomain</div></div>
        <button class="toggle {tunl.autoStart ? 'on' : ''} right" role="switch" aria-checked={!!tunl.autoStart}
          aria-label="Auto-start tunl tunnel with the gateway"
          onclick={() => save({ autoStart: !tunl.autoStart }, 'Auto-start updated')}></button></div>

      {#if tunl.logTail?.length}
        <details style="margin-top:10px">
          <summary class="muted small" style="cursor:pointer">Tunnel log (last {tunl.logTail.length} lines)</summary>
          <pre class="muted small" style="white-space:pre-wrap;word-break:break-word;margin-top:8px">{tunl.logTail.join('\n')}</pre>
        </details>
      {/if}
    </div>

    <div class="card" style="text-align:center;align-self:start">
      <h3>Scan to connect</h3>
      <p class="sub">{qr ? 'Point a phone camera at the code' : 'Start the tunnel to get a code'}</p>
      {#if qr}
        <svg viewBox="-2 -2 {qr.n + 4} {qr.n + 4}" style="width:210px;height:210px;margin:18px auto 6px;display:block;border-radius:16px;background:#fff"
          role="img" aria-label={`QR code for ${qr.url}`}>
          {#each qr.cells as [x, y]}<rect {x} {y} width="1" height="1" fill="#14060d"/>{/each}
        </svg>
        <p class="muted small" style="word-break:break-all">{qr.url}</p>
        <button class="btn sm" onclick={() => copy(qr.url, 'Link')}>⧉ Copy link</button>
      {:else}
        <div style="width:210px;height:210px;margin:18px auto 6px;border-radius:16px;
          border:1px dashed rgba(255,255,255,.2);display:flex;align-items:center;justify-content:center"
          class="muted small">Tunnel is off</div>
      {/if}
    </div>
  </div>
{/if}
<style>@media(max-width:1000px){#remote-grid{grid-template-columns:1fr !important}}</style>
