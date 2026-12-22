<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, mutate, download } from '../lib/api.js';
  import { demoAdvanced, demoPlugins } from '../lib/demo-extra.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast, refresh } = $props();
  let cfg = $state(null), plugins = $state([]), demo = $state(true), loading = $state(true);
  let raw = $state(''), rawErr = $state('');
  onMount(async () => {
    const [a, p] = await Promise.all([
      loadEndpoint('/api/advanced', demoAdvanced),
      loadEndpoint('/api/plugins', demoPlugins)
    ]);
    cfg = { timeoutMs: 120000, retries: 2, concurrency: 32, cacheTtlSeconds: 300, cacheEnabled: true, ...(a.data.advanced || a.data), flags: { streamingUsage: true, toolCallRepair: true, strictModelNames: false, experimentalResponsesWs: false, ...((a.data.advanced || a.data).flags || {}) } }; plugins = asList(p.data, 'plugins');
    demo = a.demo || data.demo; loading = false;
    raw = JSON.stringify(cfg, null, 2);
  });
  async function save(label = 'Advanced settings saved') {
    const r = await mutate('/api/advanced', 'PUT', cfg);
    raw = JSON.stringify(cfg, null, 2); rawErr = '';
    toast(`${label}${r.demo ? ' (demo)' : ''}`);
  }
  async function saveRaw() {
    try {
      cfg = JSON.parse(raw); rawErr = '';
      await save('Raw config saved');
    } catch (e) { rawErr = `Invalid JSON: ${e.message}`; }
  }
  async function togglePlugin(p) {
    const r = await mutate(`/api/plugins/${encodeURIComponent(p.id)}`, 'PUT', { enabled: !p.enabled });
    p.enabled = !p.enabled; plugins = plugins;
    toast(`${p.name} ${p.enabled ? 'enabled' : 'disabled'}${r.demo ? ' (demo)' : ''}`);
  }
  async function danger(action) {
    const label = action === 'reset' ? 'Reset all gateway settings to defaults?' : 'Clear the response cache?';
    if (!confirm(label)) return;
    const r = await mutate(`/api/advanced/${action}`, 'POST', {});
    toast(`${action === 'reset' ? 'Settings reset' : 'Cache cleared'}${r.demo ? ' (demo)' : ''}`);
    if (!r.demo) refresh();
  }
  const FLAGS = [
    ['streamingUsage', 'Streaming usage chunks', 'Emit token usage in the final stream chunk'],
    ['toolCallRepair', 'Tool-call repair', 'Fix malformed tool calls from weaker models'],
    ['strictModelNames', 'Strict model names', 'Reject bare model names without a provider prefix'],
    ['experimentalResponsesWs', 'Responses over WebSocket', 'Experimental transport (lab)']
  ];
</script>

<div class="row" style="margin-bottom:16px">
  <DemoPill {demo} endpoint="/api/advanced"/>
  <button class="btn sm right" onclick={() => { download('ulg-advanced.json', raw); toast('Config downloaded'); }}>⬇ Export config</button>
</div>

{#if loading || !cfg}<div class="card empty">Loading…</div>
{:else}
  <div class="grid g2" style="margin-bottom:18px">
    <div class="card">
      <h3>Request handling</h3><p class="sub">Timeouts, retries and concurrency for upstream calls</p>
      <div style="margin-top:16px">
        <div class="grid g2">
          <div class="field"><label for="adv-timeout">Timeout (ms)</label>
            <input id="adv-timeout" type="number" min="1000" step="1000" bind:value={cfg.timeoutMs}/></div>
          <div class="field"><label for="adv-retries">Retries</label>
            <input id="adv-retries" type="number" min="0" max="10" bind:value={cfg.retries}/></div>
          <div class="field"><label for="adv-conc">Max concurrency</label>
            <input id="adv-conc" type="number" min="1" max="256" bind:value={cfg.concurrency}/></div>
          <div class="field"><label for="adv-ttl">Cache TTL (seconds)</label>
            <input id="adv-ttl" type="number" min="0" step="30" bind:value={cfg.cacheTtlSeconds}/></div>
        </div>
        <div class="switch-row"><div><b>Response cache</b><div class="muted small">Exact-match cache for repeated prompts</div></div>
          <button class="toggle {cfg.cacheEnabled ? 'on' : ''} right" role="switch" aria-checked={cfg.cacheEnabled}
            aria-label="Response cache" onclick={() => (cfg.cacheEnabled = !cfg.cacheEnabled)}></button></div>
        <button class="btn primary" style="margin-top:14px" onclick={() => save()}>Save request handling</button>
      </div>
      <h3 style="margin-top:26px">Feature flags</h3>
      <div style="margin-top:6px">
        {#each FLAGS as [key, label, sub]}
          <div class="switch-row"><div><b>{label}</b><div class="muted small">{sub}</div></div>
            <button class="toggle {cfg.flags[key] ? 'on' : ''} right" role="switch" aria-checked={cfg.flags[key]}
              aria-label={label}
              onclick={() => { cfg.flags[key] = !cfg.flags[key]; cfg = cfg; save(`${label}: ${cfg.flags[key] ? 'on' : 'off'}`); }}></button></div>
        {/each}
      </div>
    </div>

    <div style="display:flex;flex-direction:column;gap:18px">
      <div class="card">
        <h3>Plugins</h3><p class="sub">Local extensions — nothing runs without your toggle</p>
        <div style="margin-top:8px">
          {#each plugins as p (p.id)}
            <div class="switch-row">
              <div><b>{p.name}</b> <span class="pill grey">v{p.version}</span>
                <div class="muted small">{p.description}</div></div>
              <button class="toggle {p.enabled ? 'on' : ''} right" role="switch" aria-checked={p.enabled}
                aria-label="Toggle {p.name}" onclick={() => togglePlugin(p)}></button></div>
          {/each}
          {#if !plugins.length}<div class="empty">No plugins installed.</div>{/if}
        </div>
      </div>

      <div class="card">
        <h3>Raw config</h3><p class="sub">The advanced section as JSON — validated before saving</p>
        <textarea class="mono" rows="10" style="margin-top:14px;font-size:13px" bind:value={raw}
          aria-label="Raw advanced config JSON" spellcheck="false"></textarea>
        {#if rawErr}<p class="sev-high small" role="alert">{rawErr}</p>{/if}
        <div class="row" style="margin-top:12px">
          <button class="btn primary" onclick={saveRaw}>Validate & save</button>
          <button class="btn" onclick={() => { raw = JSON.stringify(cfg, null, 2); rawErr = ''; }}>Revert</button>
        </div>
      </div>

      <div class="card" style="border-color:rgba(255,59,48,.4)">
        <h3>Danger zone</h3><p class="sub">Irreversible — you will be asked to confirm</p>
        <div class="row" style="margin-top:14px;gap:8px">
          <button class="btn danger" onclick={() => danger('clear-cache')}>Clear response cache</button>
          <button class="btn danger" onclick={() => danger('reset')}>Reset all settings</button>
        </div>
      </div>
    </div>
  </div>
{/if}
