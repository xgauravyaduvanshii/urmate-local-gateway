<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, mutate } from '../lib/api.js';
  import { demoStartup } from '../lib/demo-extra.js';
  import { fmtRelative } from '../lib/i18n.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();
  let cfg = $state(null), demo = $state(true), loading = $state(true), busy = $state('');
  onMount(async () => {
    const r = await loadEndpoint('/api/startup', demoStartup);
    cfg = { launchAtLogin: false, startMinimized: true, openDashboardOnStart: false, restartOnCrash: true, checkUpdates: true, ...r.data,
      bind: r.data.bind || { host: r.data.host || '127.0.0.1', port: r.data.port || 20200 },
      service: r.data.service || { installed: !!r.data.systemdUnitInstalled, running: !!r.data.running, since: null } };
    demo = r.demo || data.demo; loading = false;
  });
  async function save(patch, label) {
    Object.assign(cfg, patch);
    const r = await mutate('/api/startup', 'PUT', cfg);
    toast(`${label}${r.demo ? ' (demo)' : ''}`);
  }
  async function serviceAction(action) {
    if (action === 'restart' && !confirm('Restart the gateway? In-flight requests will drop.')) return;
    if (action === 'uninstall' && !confirm('Uninstall the background service? The gateway will no longer start at login.')) return;
    busy = action;
    const r = await mutate(`/api/startup/${action}`, 'POST', {});
    if (action === 'install') cfg.service = { ...cfg.service, installed: true, running: true };
    if (action === 'uninstall') cfg.service = { ...cfg.service, installed: false, running: false };
    if (action === 'restart') cfg.service = { ...cfg.service, running: true, since: new Date().toISOString() };
    toast(`Service ${action} ${r.demo ? 'simulated (demo)' : 'done'}`);
    busy = '';
  }
  const ROWS = [
    ['launchAtLogin', 'Launch at login', 'Start the gateway when you sign in'],
    ['startMinimized', 'Start minimized', 'No window on boot — tray / background only'],
    ['openDashboardOnStart', 'Open dashboard on start', 'Open this page in your browser at boot'],
    ['restartOnCrash', 'Restart on crash', 'Watchdog relaunches the gateway if it dies'],
    ['checkUpdates', 'Check for updates', 'Notify when a new gateway version is available']
  ];
</script>

<div class="row" style="margin-bottom:16px"><DemoPill {demo} endpoint="/api/startup"/></div>

{#if loading || !cfg}<div class="card empty">Loading…</div>
{:else}
  <div class="grid g2">
    <div class="card">
      <h3>Startup behaviour</h3><p class="sub">How the gateway starts with your machine</p>
      <div style="margin-top:10px">
        {#each ROWS as [key, label, sub]}
          <div class="switch-row"><div><b>{label}</b><div class="muted small">{sub}</div></div>
            <button class="toggle {cfg[key] ? 'on' : ''} right" role="switch" aria-checked={cfg[key]}
              aria-label={label} onclick={() => save({ [key]: !cfg[key] }, `${label}: ${!cfg[key] ? 'on' : 'off'}`)}></button></div>
        {/each}
      </div>
      <div class="grid g2" style="margin-top:16px">
        <div class="field"><label for="su-host">Bind host on boot</label><input id="su-host" bind:value={cfg.bind.host}/></div>
        <div class="field"><label for="su-port">Port on boot</label><input id="su-port" type="number" min="1" max="65535" bind:value={cfg.bind.port}/></div>
      </div>
      <button class="btn primary" onclick={() => save({}, 'Bind settings saved')}>Save bind settings</button>
      <p class="muted small" style="margin-top:12px">Keep the host on <code>127.0.0.1</code> unless you use Remote Link with a gateway key.</p>
    </div>

    <div style="display:flex;flex-direction:column;gap:18px">
      <div class="card">
        <div class="row"><h3>Background service</h3>
          <span class="pill {cfg.service?.running ? '' : 'amber'} right">
            {cfg.service?.running ? '● Running' : cfg.service?.installed ? '○ Installed, stopped' : '○ Not installed'}</span></div>
        <dl class="kv" style="margin-top:16px">
          <dt>Service</dt><dd><code>{cfg.service?.name || 'urmate-local-gateway'}</code></dd>
          {#if cfg.service?.pid}<dt>PID</dt><dd>{cfg.service.pid}</dd>{/if}
          {#if cfg.service?.since}<dt>Running since</dt><dd>{fmtRelative(cfg.service.since)}</dd>{/if}
          <dt>Endpoint</dt><dd><code>http://{cfg.bind.host}:{cfg.bind.port}</code></dd>
        </dl>
        <div class="row" style="margin-top:16px;gap:8px">
          {#if !cfg.service?.installed}
            <button class="btn primary" disabled={busy === 'install'} onclick={() => serviceAction('install')}>Install service</button>
          {:else}
            <button class="btn" disabled={busy === 'restart'} onclick={() => serviceAction('restart')}>
              {busy === 'restart' ? 'Restarting…' : '↻ Restart gateway'}</button>
            <button class="btn danger right" disabled={busy === 'uninstall'} onclick={() => serviceAction('uninstall')}>Uninstall</button>
          {/if}
        </div>
      </div>
      <div class="card">
        <h3>Manual start</h3>
        <p class="muted" style="margin:10px 0">Prefer running it yourself? Any of these work:</p>
        <pre class="snippet">ulg serve --host {cfg.bind.host} --port {cfg.bind.port}
# or
./urmate-local-gateway serve</pre>
      </div>
    </div>
  </div>
{/if}
