<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, mutate, copyText } from '../lib/api.js';
  import { demoRemote } from '../lib/demo-extra.js';
  import { fmtNum, fmtRelative, fmtDate } from '../lib/i18n.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast, go } = $props();
  let remote = $state(null), demo = $state(true), loading = $state(true), busy = $state('');
  let expiry = $state('24h');
  onMount(async () => {
    const r = await loadEndpoint('/api/remote-link', demoRemote);
    remote = r.data; demo = r.demo || data.demo; loading = false;
  });
  // Decorative QR-style preview derived from the URL (not a scannable code).
  const cells = $derived.by(() => {
    const s = remote?.url || 'urmate-local-gateway';
    let h = 2166136261;
    return Array.from({ length: 21 * 21 }, (_, i) => {
      h = ((h ^ s.charCodeAt(i % s.length)) * 16777619) >>> 0;
      const x = i % 21, y = Math.floor(i / 21);
      const corner = (x < 7 && y < 7) || (x > 13 && y < 7) || (x < 7 && y > 13);
      return corner ? (x % 6 === 0 || y % 6 === 0 || (x > 1 && x < 5 && y > 1 && y < 5)) : (h >> 8) % 2 === 0;
    });
  });
  async function toggle() {
    busy = 'toggle';
    const enabling = !remote.enabled;
    if (enabling && !data.authEnabled) {
      toast('Create a gateway key first — a remote link without auth is an open relay', true);
      busy = ''; return;
    }
    const r = await mutate('/api/remote-link', 'PUT', { enabled: enabling, expiry });
    if (r.data?.url) remote = { ...remote, ...r.data };
    else remote = { ...remote, enabled: enabling,
      url: enabling ? 'https://demo-link.urmate.tech' : '',
      status: enabling ? 'online' : 'off',
      expiresAt: enabling ? new Date(Date.now() + 86400000).toISOString() : null };
    toast(`Remote link ${enabling ? 'enabled' : 'disabled'}${r.demo ? ' (demo)' : ''}`);
    busy = '';
  }
  async function rotate() {
    const r = await mutate('/api/remote-link/rotate', 'POST', {});
    remote.accessCode = r.data?.accessCode || '••••-••••';
    toast(`Access code rotated${r.demo ? ' (demo)' : ''} — old links stop working`);
  }
  async function saveOpt(patch, label) {
    Object.assign(remote, patch);
    const r = await mutate('/api/remote-link', 'PUT', remote);
    toast(`${label}${r.demo ? ' (demo)' : ''}`);
  }
</script>

<div class="row" style="margin-bottom:16px">
  <DemoPill {demo} endpoint="/api/remote-link"/>
  {#if remote}<span class="pill {remote.enabled ? '' : 'grey'}">{remote.enabled ? '● Link online' : '○ Link off'}</span>{/if}
</div>

{#if loading || !remote}<div class="card empty">Loading…</div>
{:else}
  {#if !data.authEnabled}
    <div class="banner">⚠ <span><b>No gateway key.</b> Remote Link stays locked until auth is on.
      <button class="btn sm primary" style="margin-left:8px" onclick={() => go('keys')}>Create a key</button></span></div>
  {/if}
  <div class="grid" style="grid-template-columns:2fr 1fr" id="remote-grid">
    <div class="card">
      <div class="row"><div><h3>Reach your gateway from anywhere</h3>
        <p class="sub">A private tunnel to this machine — your providers and keys never move.</p></div>
        <button class="toggle {remote.enabled ? 'on' : ''} right" role="switch" aria-checked={remote.enabled}
          aria-label="Enable remote link" disabled={busy === 'toggle'} onclick={toggle}></button></div>

      {#if remote.enabled && remote.url}
        <div class="urlbox" style="margin-top:18px"><span>🔗</span><code>{remote.url}/v1</code>
          <button class="btn sm primary right" onclick={async () => toast(await copyText(`${remote.url}/v1`) ? 'Remote URL copied' : 'Copy failed')}>⧉ Copy</button></div>
        <p class="muted small" style="margin-top:10px">
          Use it as the base URL in any client, with your gateway key.
          {#if remote.expiresAt}Expires {fmtDate(remote.expiresAt)} ({fmtRelative(remote.expiresAt)}).{/if}</p>
      {:else}
        <p class="muted" style="margin-top:16px">Turn the link on to get a shareable HTTPS endpoint for your phone, laptop or a teammate.</p>
      {/if}

      <div class="grid g2" style="margin-top:16px">
        <div class="field"><label for="rl-expiry">Link expiry</label>
          <select id="rl-expiry" bind:value={expiry}>
            <option value="1h">1 hour</option><option value="24h">24 hours</option>
            <option value="7d">7 days</option><option value="never">Never (not recommended)</option>
          </select></div>
        <div class="field"><label for="rl-code">Access code</label>
          <div class="row" style="flex-wrap:nowrap"><input id="rl-code" readonly value={remote.accessCode}/>
            <button class="btn sm" style="flex:none" onclick={rotate}>Rotate</button></div></div>
      </div>

      <div class="switch-row"><div><b>Require gateway key</b>
          <div class="muted small">Requests without a valid key get 401</div></div>
        <button class="toggle {remote.requireKey ? 'on' : ''} right" role="switch" aria-checked={remote.requireKey}
          aria-label="Require gateway key" onclick={() => saveOpt({ requireKey: !remote.requireKey }, 'Key requirement updated')}></button></div>
      <div class="switch-row"><div><b>Expose dashboard</b>
          <div class="muted small">Also serve this dashboard over the link (off = API only)</div></div>
        <button class="toggle {remote.allowDashboard ? 'on' : ''} right" role="switch" aria-checked={remote.allowDashboard}
          aria-label="Expose dashboard" onclick={() => saveOpt({ allowDashboard: !remote.allowDashboard }, 'Dashboard exposure updated')}></button></div>

      {#if remote.visitors?.length}
        <h4 style="margin:20px 0 6px">Recent remote visitors</h4>
        {#each remote.visitors as v}
          <div class="row" style="padding:10px 0;border-bottom:1px solid rgba(255,255,255,.05)">
            <span class="avatar" style="width:32px;height:32px;font-size:13px;border-radius:10px">{(v.name || '?')[0]}</span>
            <b class="small">{v.name}</b>
            <span class="muted small right">{fmtNum(v.requests)} requests · {fmtRelative(v.lastSeen)}</span>
          </div>
        {/each}
      {/if}
    </div>

    <div class="card" style="text-align:center;align-self:start">
      <h3>Scan to connect</h3>
      <p class="sub">{remote.enabled ? 'Point a phone camera at the code' : 'Enable the link to get a code'}</p>
      <svg viewBox="0 0 21 21" style="width:190px;height:190px;margin:18px auto 6px;display:block;border-radius:16px;
          background:#fff;padding:0;opacity:{remote.enabled ? 1 : .25}" role="img"
        aria-label={remote.enabled ? `QR preview for ${remote.url}` : 'QR code unavailable while link is off'}>
        {#each cells as on, i}
          {#if on}<rect x={i % 21} y={Math.floor(i / 21)} width="1" height="1" fill="#14060d"/>{/if}
        {/each}
      </svg>
      <p class="muted small">{remote.enabled ? remote.url : 'Link is off'}</p>
      <p class="muted small">Preview pattern — the live gateway serves the scannable code.</p>
    </div>
  </div>
{/if}
<style>@media(max-width:1000px){#remote-grid{grid-template-columns:1fr !important}}</style>
