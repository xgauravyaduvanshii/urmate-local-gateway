<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, mutate, download, api } from '../lib/api.js';
  import { demoMemory, demoTelemetry, demoLab } from '../lib/demo-extra.js';
  import { fmtBytes, fmtNum, fmtPct } from '../lib/i18n.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();
  let mem = $state(null), telemetry = $state(null), lab = $state([]);
  let demo = $state(true), loading = $state(true);
  let method = $state('GET'), path = $state('/api/status'), body = $state('');
  let response = $state(''), sending = $state(false), inspect = $state(null);
  onMount(async () => {
    const [m, t, l] = await Promise.all([
      loadEndpoint('/api/system/memory', demoMemory),
      loadEndpoint('/api/telemetry', demoTelemetry),
      loadEndpoint('/api/lab', demoLab)
    ]);
    mem = m.data; telemetry = t.data; lab = asList(l.data, 'experiments', 'lab', 'flags');
    demo = m.demo || data.demo; loading = false;
  });
  const heapPct = $derived(mem?.heapTotalBytes ? mem.heapUsedBytes / mem.heapTotalBytes : 0);
  const sysPct = $derived(mem?.systemTotalBytes ? 1 - mem.systemFreeBytes / mem.systemTotalBytes : 0);
  async function send(e) {
    e.preventDefault(); sending = true; response = '';
    try {
      const parsed = body.trim() ? JSON.parse(body) : undefined;
      const r = await api.raw(method, path.trim(), method === 'GET' ? undefined : parsed);
      response = JSON.stringify(r, null, 2);
    } catch (err) {
      response = `⚠ ${err.message}\n\n(The endpoint may not exist yet, or the gateway is unreachable — demo mode.)`;
    } finally { sending = false; }
  }
  async function toggleTelemetry(key) {
    telemetry[key] = !telemetry[key];
    const r = await mutate('/api/telemetry', 'PUT', telemetry);
    toast(`Telemetry ${key}: ${telemetry[key] ? 'on' : 'off'}${r.demo ? ' (demo)' : ''}`);
  }
  async function toggleLab(x) {
    const r = await mutate(`/api/lab/${encodeURIComponent(x.id)}`, 'PUT', { enabled: !x.enabled });
    x.enabled = !x.enabled; lab = lab;
    toast(`${x.name} ${x.enabled ? 'enabled' : 'disabled'}${r.demo ? ' (demo)' : ''}`);
  }
  function exportDiagnostics() {
    download('ulg-diagnostics.json', JSON.stringify({
      exportedAt: new Date().toISOString(), demo: data.demo,
      overview: data.overview, memory: mem, telemetry,
      providers: data.providers.map((p) => ({ id: p.id, adapter: p.adapter, enabled: p.enabled, models: p.models })),
      recentLogs: data.logs.slice(0, 50)
    }, null, 2));
    toast('Diagnostics downloaded (keys redacted)');
  }
</script>

<div class="row" style="margin-bottom:12px">
  <span class="pill pink">Diagnostics</span>
  <DemoPill {demo} endpoint="/api/system/memory"/>
  <button class="btn sm right" onclick={exportDiagnostics}>⬇ Export diagnostics</button>
</div>

{#if loading}<div class="card empty">Loading…</div>
{:else}
  <div class="grid g4" style="margin-bottom:12px">
    <div class="card stat"><div class="ico">▦</div><div class="lbl">Gateway RSS</div>
      <div class="val" style="font-size:30px">{fmtBytes(mem?.rssBytes)}</div>
      <span class="muted small">heap {fmtBytes(mem?.heapUsedBytes)} / {fmtBytes(mem?.heapTotalBytes)} ({fmtPct(heapPct)})</span>
      <div class="bar" style="margin-top:10px"><i style="width:{heapPct * 100}%"></i></div></div>
    <div class="card stat"><div class="ico">⬡</div><div class="lbl">System memory</div>
      <div class="val" style="font-size:30px">{fmtPct(sysPct)}</div>
      <span class="muted small">{fmtBytes(mem?.systemFreeBytes)} free of {fmtBytes(mem?.systemTotalBytes)}</span>
      <div class="bar" style="margin-top:10px"><i style="width:{sysPct * 100}%"></i></div></div>
    <div class="card stat"><div class="ico">◷</div><div class="lbl">Uptime</div>
      <div class="val" style="font-size:30px">{mem?.uptimeSeconds ? `${Math.floor(mem.uptimeSeconds / 86400)}d ${Math.floor(mem.uptimeSeconds % 86400 / 3600)}h` : '—'}</div>
      <span class="muted small">CPU {mem?.cpuPercent ?? '—'}% · {fmtNum(mem?.openConnections)} open connections</span></div>
    <div class="card stat"><div class="ico">⚠</div><div class="lbl">Errors (window)</div>
      <div class="val" style="font-size:30px">{fmtNum(data.overview.errors)}</div>
      <span class="muted small">{data.overview.successRate}% success · {fmtNum(data.overview.requests)} requests</span></div>
  </div>

  <div class="grid g2" style="margin-bottom:12px">
    <form class="card" onsubmit={send}>
      <h3>API explorer</h3><p class="sub">Call any management endpoint on this gateway.</p>
      <div class="row" style="margin-top:12px;flex-wrap:nowrap">
        <select style="width:110px;flex:none" bind:value={method} aria-label="HTTP method">
          {#each ['GET', 'POST', 'PUT', 'DELETE'] as m}<option value={m}>{m}</option>{/each}</select>
        <input bind:value={path} aria-label="Path" placeholder="/api/status" class="mono"/>
        <button class="btn primary" type="submit" disabled={sending}>{sending ? '…' : 'Send'}</button>
      </div>
      <div class="row" style="margin-top:10px;gap:6px">
        {#each ['/api/status', '/api/usage', '/api/combos', '/api/sessions', '/api/system/memory', '/healthz'] as p}
          <button type="button" class="btn sm mono" onclick={() => { path = p; method = 'GET'; }}>{p}</button>
        {/each}
      </div>
      {#if method !== 'GET'}
        <div class="field" style="margin-top:12px"><label for="dbg-body">JSON body</label>
          <textarea id="dbg-body" rows="4" class="mono" placeholder={'{ }'} bind:value={body}></textarea></div>
      {/if}
      {#if response}<pre class="snippet" style="margin-top:10px;max-height:320px" role="status">{response}</pre>{/if}
    </form>

    <div style="display:flex;flex-direction:column;gap:18px">
      <div class="card">
        <h3>Request inspector</h3><p class="sub">Pick a recent log entry to see its full record (secrets redacted).</p>
        <div style="margin-top:12px;max-height:220px;overflow:auto">
          {#each data.logs.slice(0, 12) as l, i}
            <button class="row" style="width:100%;text-align:left;background:{inspect === i ? 'var(--grad-soft)' : 'none'};
              border:1px solid {inspect === i ? 'rgba(255,77,141,.4)' : 'transparent'};border-radius:12px;padding:9px 12px"
              onclick={() => (inspect = inspect === i ? null : i)} aria-expanded={inspect === i}>
              <span class="dot {l.status >= 400 || l.level === 'error' ? 'off' : ''}"></span>
              <code class="small" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">{l.message}</code>
              <span class="muted small right">{l.status || ''}</span>
            </button>
          {/each}
        </div>
        {#if inspect != null && data.logs[inspect]}
          <pre class="snippet" style="margin-top:12px">{JSON.stringify(data.logs[inspect], null, 2)}</pre>
        {/if}
      </div>

      <div class="card">
        <h3>Telemetry & lab</h3><p class="sub">Off by default. Everything stays local unless you opt in.</p>
        {#if telemetry}
          {#each [['enabled', 'Telemetry', 'Send anonymous usage counters'], ['crashReports', 'Crash reports', 'Send stack traces on crash'], ['anonymousUsage', 'Anonymous usage', 'Aggregate feature counts only']] as [key, label, sub]}
            <div class="switch-row"><div><b>{label}</b><div class="muted small">{sub}</div></div>
              <button class="toggle {telemetry[key] ? 'on' : ''} right" role="switch" aria-checked={telemetry[key]}
                aria-label={label} onclick={() => toggleTelemetry(key)}></button></div>
          {/each}
        {/if}
        {#each lab as x (x.id)}
          <div class="switch-row"><div><b>{x.name}</b> <span class="pill amber">lab</span>
              <div class="muted small">{x.description}</div></div>
            <button class="toggle {x.enabled ? 'on' : ''} right" role="switch" aria-checked={x.enabled}
              aria-label={x.name} onclick={() => toggleLab(x)}></button></div>
        {/each}
      </div>
    </div>
  </div>
{/if}
