<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, mutate } from '../lib/api.js';
  import { demoTray } from '../lib/demo-extra.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast, go } = $props();
  let cfg = $state(null), demo = $state(true), loading = $state(true);
  onMount(async () => {
    const r = await loadEndpoint('/api/tray', demoTray);
    if (r.demo) {
      const a = await loadEndpoint('/api/advanced', { tray: demoTray });
      cfg = a.data.tray || demoTray; demo = true;
    } else { cfg = r.data.tray || r.data; demo = data.demo; }
    loading = false;
  });
  async function save(label) {
    const r = await mutate('/api/tray', 'PUT', cfg);
    toast(`${label}${r.demo ? ' (demo)' : ''}`);
  }
  const MENU = [
    ['status', 'Gateway status', '● Online · 4 providers'],
    ['openDashboard', 'Open dashboard', ''],
    ['playground', 'Open playground', ''],
    ['copyUrl', 'Copy gateway URL', ''],
    ['pauseGateway', 'Pause gateway', ''],
    ['quit', 'Quit', '']
  ];
  const NOTIFS = [
    ['errors', 'Provider errors', 'When a provider starts failing'],
    ['quota', 'Quota warnings', 'At 80% and 100% of a budget'],
    ['updates', 'Update available', 'New gateway version'],
    ['requests', 'Every request', 'Noisy — debugging only']
  ];
</script>

<div class="row" style="margin-bottom:16px"><DemoPill {demo} endpoint="/api/tray"/></div>

{#if loading || !cfg}<div class="card empty">Loading…</div>
{:else}
  <div class="grid" style="grid-template-columns:2fr 1fr" id="tray-grid">
    <div style="display:flex;flex-direction:column;gap:18px">
      <div class="card">
        <h3>Menu bar / system tray</h3><p class="sub">The little icon that keeps the gateway one click away</p>
        <div class="switch-row" style="margin-top:8px">
          <div><b>Show tray icon</b><div class="muted small">Hide it and the gateway still runs in the background</div></div>
          <button class="toggle {cfg.showIcon ? 'on' : ''} right" role="switch" aria-checked={cfg.showIcon}
            aria-label="Show tray icon" onclick={() => { cfg.showIcon = !cfg.showIcon; save(`Tray icon ${cfg.showIcon ? 'shown' : 'hidden'}`); }}></button></div>
        <div class="grid g2" style="margin-top:16px">
          <div class="field"><label for="tray-style">Icon style</label>
            <select id="tray-style" bind:value={cfg.iconStyle} onchange={() => save('Icon style saved')}>
              <option value="gradient">Gradient U</option><option value="mono">Monochrome</option>
              <option value="status">Status dot</option></select></div>
          <div class="field"><label for="tray-click">Click action</label>
            <select id="tray-click" bind:value={cfg.clickAction} onchange={() => save('Click action saved')}>
              <option value="open-dashboard">Open dashboard</option><option value="menu">Show menu</option>
              <option value="playground">Open playground</option><option value="copy-url">Copy gateway URL</option></select></div>
        </div>
      </div>

      <div class="card">
        <h3>Menu items</h3><p class="sub">What appears when you click the icon</p>
        <div style="margin-top:8px">
          {#each MENU as [key, label]}
            <div class="switch-row"><b>{label}</b>
              <button class="toggle {cfg.menu[key] ? 'on' : ''} right" role="switch" aria-checked={cfg.menu[key]}
                aria-label="Menu item {label}"
                onclick={() => { cfg.menu[key] = !cfg.menu[key]; cfg = cfg; save(`Menu: ${label} ${cfg.menu[key] ? 'shown' : 'hidden'}`); }}></button></div>
          {/each}
        </div>
      </div>

      <div class="card">
        <h3>Notifications</h3><p class="sub">Desktop notifications from the tray app</p>
        <div style="margin-top:8px">
          {#each NOTIFS as [key, label, sub]}
            <div class="switch-row"><div><b>{label}</b><div class="muted small">{sub}</div></div>
              <button class="toggle {cfg.notifications[key] ? 'on' : ''} right" role="switch" aria-checked={cfg.notifications[key]}
                aria-label={label}
                onclick={() => { cfg.notifications[key] = !cfg.notifications[key]; cfg = cfg; save(`${label}: ${cfg.notifications[key] ? 'on' : 'off'}`); }}></button></div>
          {/each}
        </div>
      </div>
    </div>

    <div class="card" style="align-self:start">
      <h3>Preview</h3><p class="sub">Live mock of your tray menu</p>
      <div style="margin-top:18px;border:1px solid var(--border);border-radius:18px;padding:10px;background:rgba(0,0,0,.4);opacity:{cfg.showIcon ? 1 : .35}">
        <div class="row" style="padding:8px 10px">
          <span class="logo" style="width:26px;height:26px;border-radius:8px;font-size:14px">U</span>
          <b class="small">Urmate Local Gateway</b>
          <span class="dot right"></span>
        </div>
        {#each MENU as [key, label, hint]}
          {#if cfg.menu[key]}
            <button class="row" style="width:100%;text-align:left;background:none;border:none;border-radius:10px;padding:9px 10px"
              onclick={() => key === 'openDashboard' ? go('overview') : key === 'playground' ? go('playground') : toast(`${label} (preview)`)}>
              <span class="small">{label}</span>
              {#if hint}<span class="muted small right">{hint}</span>{/if}
            </button>
          {/if}
        {/each}
      </div>
      <p class="muted small" style="margin-top:12px">
        {cfg.showIcon ? 'Icon visible in your menu bar / tray.' : 'Icon hidden — reopen the dashboard from your browser bookmark.'}</p>
    </div>
  </div>
{/if}
<style>@media(max-width:1000px){#tray-grid{grid-template-columns:1fr !important}}</style>
