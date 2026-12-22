<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, mutate, download } from '../lib/api.js';
  import { demoStorage } from '../lib/demo-extra.js';
  import { t, fmtBytes, fmtNum } from '../lib/i18n.js';
  import Breakdown from '../components/Breakdown.svelte';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();
  let store = $state(null), demo = $state(true), loading = $state(true), busy = $state('');
  onMount(async () => {
    const r = await loadEndpoint('/api/storage', demoStorage);
    store = { freeBytes: 0, retention: { logDays: 30, sessionDays: 30, cacheMaxMb: 512, autoCleanup: true }, ...r.data,
      categories: r.data.categories || (r.data.files || []).map((f) => ({ id: f.name, label: f.name, bytes: f.bytes, items: 1, path: r.data.gatewayHome || '' })) };
    demo = r.demo || data.demo; loading = false;
  });
  const rows = $derived((store?.categories || []).map((c) => ({
    id: c.id, label: c.label, value: c.bytes,
    sub: `${fmtBytes(c.bytes)} · ${fmtNum(c.items)} items · ${c.path || ''}`
  })).sort((a, b) => b.value - a.value));
  async function cleanup(cat) {
    if (!confirm(`Clear ${cat.label}? This frees ${fmtBytes(cat.bytes)} and cannot be undone.`)) return;
    busy = cat.id;
    const r = await mutate(`/api/storage/${encodeURIComponent(cat.id)}/clear`, 'POST', {});
    store.totalBytes -= cat.bytes; cat.bytes = 0; cat.items = 0; store = store;
    toast(`${cat.label} cleared${r.demo ? ' (demo)' : ''}`); busy = '';
  }
  async function saveRetention() {
    const r = await mutate('/api/storage/retention', 'PUT', store.retention);
    toast(`Retention saved${r.demo ? ' (demo)' : ''}`);
  }
  function exportConfig() {
    download('ulg-config-backup.json', JSON.stringify({
      exportedAt: new Date().toISOString(),
      settings: data.settings, retention: store?.retention,
      providers: data.providers.map((p) => ({ ...p, apiKey: undefined, apiKeyMasked: undefined }))
    }, null, 2));
    toast('Config backup downloaded (provider keys excluded)');
  }
  async function importConfig(e) {
    const file = e.target.files?.[0];
    if (!file) return;
    try {
      const parsed = JSON.parse(await file.text());
      const r = await mutate('/api/storage/import', 'POST', parsed);
      toast(r.demo ? 'Config parsed OK — import applies when the gateway endpoint is live (demo)' : 'Config imported');
    } catch { toast('That file is not valid JSON', true); }
    e.target.value = '';
  }
</script>

<div class="row" style="margin-bottom:12px">
  <DemoPill {demo} endpoint="/api/storage"/>
  <span class="right row" style="gap:8px">
    <button class="btn sm" onclick={exportConfig}>⬇ Backup config</button>
    <label class="btn sm" style="margin:0;cursor:pointer">⬆ Import config
      <input type="file" accept="application/json" class="sr-only" onchange={importConfig}/></label>
  </span>
</div>

{#if loading || !store}<div class="card empty">{$t('loading')}</div>
{:else}
  <div class="grid g3" style="margin-bottom:12px">
    <div class="card stat"><div class="ico">▤</div><div class="lbl">Gateway data</div>
      <div class="val" style="font-size:32px">{fmtBytes(store.totalBytes)}</div>
      <span class="muted small">logs, sessions, cache, config</span></div>
    <div class="card stat"><div class="ico">◈</div><div class="lbl">Disk free</div>
      <div class="val" style="font-size:32px">{fmtBytes(store.freeBytes)}</div>
      <span class="muted small">on the gateway volume</span></div>
    <div class="card stat"><div class="ico">♻</div><div class="lbl">Auto-cleanup</div>
      <div class="val" style="font-size:32px">{store.retention?.autoCleanup ? 'On' : 'Off'}</div>
      <span class="muted small">logs {store.retention?.logDays}d · sessions {store.retention?.sessionDays}d</span></div>
  </div>

  <div class="grid g2">
    <div class="card">
      <h3>By category</h3><p class="sub">Where gateway data lives</p>
      <Breakdown {rows} empty="No stored data yet."/>
      <div style="margin-top:12px;border-top:1px solid rgba(255,255,255,.06);padding-top:14px">
        {#each store.categories.filter(c => ['logs', 'cache', 'sessions'].includes(c.id)) as c}
          <div class="switch-row"><div><b>Clear {c.label.toLowerCase()}</b>
              <div class="muted small">Frees {fmtBytes(c.bytes)}</div></div>
            <button class="btn sm danger right" disabled={busy === c.id || !c.bytes} onclick={() => cleanup(c)}>
              {busy === c.id ? 'Clearing…' : 'Clear'}</button></div>
        {/each}
      </div>
    </div>
    <div class="card" style="align-self:start">
      <h3>Retention</h3><p class="sub">Old data is pruned automatically when auto-cleanup is on.</p>
      <div style="margin-top:12px">
        <div class="grid g2">
          <div class="field"><label for="ret-log">Keep logs (days)</label>
            <input id="ret-log" type="number" min="1" max="365" bind:value={store.retention.logDays}/></div>
          <div class="field"><label for="ret-ses">Keep sessions (days)</label>
            <input id="ret-ses" type="number" min="1" max="365" bind:value={store.retention.sessionDays}/></div>
        </div>
        <div class="field"><label for="ret-cache">Cache size cap (MB)</label>
          <input id="ret-cache" type="number" min="0" step="64" bind:value={store.retention.cacheMaxMb}/></div>
        <div class="switch-row"><div><b>Auto-cleanup</b><div class="muted small">Prune on schedule, no prompts</div></div>
          <button class="toggle {store.retention.autoCleanup ? 'on' : ''} right" role="switch"
            aria-checked={store.retention.autoCleanup} aria-label="Auto-cleanup"
            onclick={() => (store.retention.autoCleanup = !store.retention.autoCleanup)}></button></div>
        <button class="btn primary" style="width:100%;padding:13px;margin-top:10px" onclick={saveRetention}>Save retention</button>
        <p class="muted small" style="margin-top:12px">Provider API keys are never included in backups — re-enter them after an import.</p>
      </div>
    </div>
  </div>
{/if}
