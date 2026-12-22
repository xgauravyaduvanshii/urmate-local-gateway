<script>
  // Testing — provider connectivity + per-model ping.
  // Provider test: POST /api/providers/:id/test (existing management endpoint).
  // Model ping: tiny /v1/chat/completions call (max_tokens: 1) via pingModel().
  // Layout follows design/testing-design.webp. Results persist in localStorage.
  import { api, pingModel, download, fmt, ago } from '../lib/api.js';
  let { data, toast } = $props();

  const LS = 'ulg-testing-results';
  function loadSaved() {
    try { return JSON.parse(localStorage.getItem(LS) || '{}'); } catch { return {}; }
  }
  const saved = loadSaved();
  let providerResults = $state(saved.providers || {}); // id -> {ok, latencyMs, models, error, ts}
  let modelResults = $state(saved.models || {});       // modelId -> {ok, latencyMs, error, timeout, ts}
  let lastFullTest = $state(saved.lastFullTest || null);
  let lastDurationMs = $state(saved.lastDurationMs || null);
  let busyProviders = $state(new Set());
  let busyModels = $state(new Set());
  let runningAll = $state(false);
  let cancelRun = false;
  let tab = $state('all'); // all | connected | failed
  let query = $state('');
  let selected = $state(new Set());

  const providers = $derived(data.providers);
  const models = $derived(data.models.filter((m) => m.enabled !== false));
  function persist() {
    try {
      localStorage.setItem(LS, JSON.stringify({
        providers: providerResults, models: modelResults, lastFullTest, lastDurationMs
      }));
    } catch { /* noop */ }
  }
  const hostOf = (url) => { try { return new URL(url).host + new URL(url).pathname.replace(/\/$/, ''); } catch { return url || '—'; } };

  // ---- derived stats ---------------------------------------------------------
  const testedProviders = $derived(providers.filter((p) => providerResults[p.id]));
  const onlineCount = $derived(providers.filter((p) =>
    providerResults[p.id] ? providerResults[p.id].ok : p.enabled).length);
  const allLatencies = $derived([
    ...Object.values(providerResults).filter((r) => r.ok && r.latencyMs != null).map((r) => r.latencyMs),
    ...Object.values(modelResults).filter((r) => r.ok && r.latencyMs != null).map((r) => r.latencyMs)
  ].sort((a, b) => a - b));
  const avgLatency = $derived(allLatencies.length
    ? Math.round(allLatencies.reduce((a, b) => a + b, 0) / allLatencies.length) : null);
  const pct = (p) => allLatencies.length
    ? allLatencies[Math.min(allLatencies.length - 1, Math.floor((p / 100) * allLatencies.length))] : null;
  const totalTests = $derived(Object.keys(providerResults).length + Object.keys(modelResults).length);
  const passedTests = $derived(
    Object.values(providerResults).filter((r) => r.ok).length +
    Object.values(modelResults).filter((r) => r.ok).length);
  const successRate = $derived(totalTests ? Math.round((passedTests / totalTests) * 1000) / 10 : null);

  function providerStatus(p) {
    const r = providerResults[p.id];
    if (busyProviders.has(p.id)) return { label: 'Testing…', cls: 'pink' };
    if (!p.enabled) return { label: 'Paused', cls: 'amber' };
    if (!r) return { label: 'Not tested', cls: 'grey' };
    if (!r.ok) return { label: 'Failed', cls: 'red' };
    if (r.latencyMs > 600) return { label: 'Degraded', cls: 'amber' };
    return { label: 'Connected', cls: '' };
  }
  const visibleProviders = $derived(providers.filter((p) => {
    const q = query.trim().toLowerCase();
    if (q && !`${p.name} ${p.id} ${p.baseUrl} ${(p.models || []).join(' ')}`.toLowerCase().includes(q)) return false;
    if (tab === 'connected') return providerStatus(p).label === 'Connected' || providerStatus(p).label === 'Degraded';
    if (tab === 'failed') return providerStatus(p).label === 'Failed';
    return true;
  }));
  const visibleModels = $derived(models.filter((m) => {
    const q = query.trim().toLowerCase();
    return !q || `${m.id} ${m.providerName || ''}`.toLowerCase().includes(q);
  }));

  // ---- test actions ----------------------------------------------------------
  async function testProvider(p) {
    if (busyProviders.has(p.id)) return;
    busyProviders = new Set([...busyProviders, p.id]);
    const started = performance.now();
    try {
      let r;
      if (data.demo) {
        await new Promise((res) => setTimeout(res, 500 + Math.random() * 500));
        r = { ok: p.enabled, models: p.models || [], latencyMs: 12 + Math.floor(Math.random() * 220),
              error: p.enabled ? undefined : 'Provider is paused (demo)' };
      } else {
        r = await api.testProvider(p.id, {});
      }
      providerResults = { ...providerResults, [p.id]: {
        ok: !!r.ok, latencyMs: r.latencyMs ?? Math.round(performance.now() - started),
        models: (r.models || []).length, error: r.error || '', ts: Date.now()
      }};
      if (!r.ok) toast(`${p.name}: ${r.error || 'test failed'}`, true);
    } catch (e) {
      providerResults = { ...providerResults, [p.id]: {
        ok: false, latencyMs: Math.round(performance.now() - started), models: 0, error: e.message, ts: Date.now()
      }};
      toast(`${p.name}: ${e.message}`, true);
    } finally {
      busyProviders = new Set([...busyProviders].filter((id) => id !== p.id));
      persist();
    }
  }

  async function pingOne(m) {
    if (busyModels.has(m.id)) return;
    busyModels = new Set([...busyModels, m.id]);
    try {
      let r;
      if (data.demo) {
        const latencyMs = 40 + Math.floor(Math.random() * 420);
        await new Promise((res) => setTimeout(res, Math.min(latencyMs, 700)));
        r = { ok: true, latencyMs };
      } else {
        r = await pingModel(m.id);
      }
      modelResults = { ...modelResults, [m.id]: { ...r, ts: Date.now() } };
    } finally {
      busyModels = new Set([...busyModels].filter((id) => id !== m.id));
      persist();
    }
  }

  async function runPool(items, fn, concurrency = 4) {
    let i = 0;
    async function worker() {
      while (i < items.length && !cancelRun) { const item = items[i++]; await fn(item); }
    }
    await Promise.all(Array.from({ length: Math.min(concurrency, items.length) }, worker));
  }

  async function runAll() {
    if (runningAll) return;
    runningAll = true; cancelRun = false;
    const started = performance.now();
    try {
      await runPool(providers.filter((p) => p.enabled), testProvider, 3);
      await runPool(models, pingOne, 4);
      lastFullTest = Date.now();
      lastDurationMs = Math.round(performance.now() - started);
      persist();
      toast(cancelRun ? 'Test run stopped' : `All tests done · ${passedTests}/${totalTests} passed · ${(lastDurationMs / 1000).toFixed(1)}s`);
    } finally { runningAll = false; }
  }
  async function runSelected() {
    const chosen = models.filter((m) => selected.has(m.id));
    if (!chosen.length || runningAll) return;
    runningAll = true; cancelRun = false;
    try { await runPool(chosen, pingOne, 4); }
    finally { runningAll = false; }
  }
  function toggleSelect(id) {
    selected = selected.has(id)
      ? new Set([...selected].filter((x) => x !== id))
      : new Set([...selected, id]);
  }
  function exportResults() {
    download('urmate-testing-results.json', JSON.stringify({
      exportedAt: new Date().toISOString(), demo: data.demo,
      providers: providerResults, models: modelResults, lastFullTest, lastDurationMs
    }, null, 2));
    toast('Results exported');
  }

  // Latency chart points (provider + model results, oldest → newest).
  const chartPoints = $derived([
    ...Object.entries(providerResults).map(([id, r]) => ({ id, ...r })),
    ...Object.entries(modelResults).map(([id, r]) => ({ id, ...r }))
  ].filter((r) => r.latencyMs != null).sort((a, b) => (a.ts || 0) - (b.ts || 0)).slice(-40));
  const chartPath = $derived.by(() => {
    if (chartPoints.length < 2) return '';
    const max = Math.max(...chartPoints.map((r) => r.latencyMs), 100);
    const pts = chartPoints.map((r, i) =>
      `${(i / (chartPoints.length - 1)) * 560},${150 - (r.latencyMs / max) * 130}`).join(' ');
    return { line: pts, area: `0,160 ${pts} 560,160`, max };
  });
</script>

<div class="row" style="margin-bottom:16px">
  <p class="muted" style="margin:0">Check connectivity, latency and health across all configured providers and models.</p>
  <span class="right row" style="gap:10px">
    <div class="search" style="width:270px"><input placeholder="Search providers or models…" aria-label="Search providers or models" bind:value={query}/></div>
    {#if runningAll}
      <button class="btn danger" onclick={() => (cancelRun = true)}>■ Stop</button>
    {:else}
      <button class="btn primary" onclick={runAll}>⚡ Test All</button>
    {/if}
  </span>
</div>

<div class="grid g4" style="margin-bottom:18px">
  <div class="card stat"><div class="lbl">Providers Online <span class="dot"></span></div>
    <div class="val">{onlineCount} <small>/ {providers.length}</small></div>
    <p class="muted small" style="margin:4px 0 0">{providers.length ? Math.round((onlineCount / providers.length) * 1000) / 10 : 0}% of configured providers</p></div>
  <div class="card stat"><div class="lbl">Avg Latency</div>
    <div class="val">{avgLatency ?? '—'}{#if avgLatency != null}<small> ms</small>{/if}</div>
    <p class="muted small" style="margin:4px 0 0">{allLatencies.length ? `across ${allLatencies.length} successful tests` : 'run a test to measure'}</p></div>
  <div class="card stat"><div class="lbl">Success Rate</div>
    <div class="val">{successRate ?? '—'}{#if successRate != null}<small>%</small>{/if}</div>
    <div class="bar" style="margin:8px 0 6px"><i style="width:{successRate ?? 0}%"></i></div>
    <p class="muted small" style="margin:0">{passedTests} of {totalTests} tests passed</p></div>
  <div class="card stat"><div class="lbl">Last Full Test</div>
    <div class="val" style="font-size:30px">{lastFullTest ? ago(lastFullTest) : 'Never'}</div>
    <p class="muted small" style="margin:4px 0 0">{lastDurationMs ? `took ${(lastDurationMs / 1000).toFixed(1)}s · ` : ''}{models.length} models available to ping</p></div>
</div>

<div class="testing-grid">
  <!-- provider list -->
  <div class="card" style="padding:0;overflow:hidden">
    <div class="row" style="padding:18px 20px 12px">
      <div><h3>AI Providers</h3>
        <p class="sub">{providers.length} configured · {onlineCount} connected · {testedProviders.length} tested</p></div>
      <div class="tabs right">
        {#each [['all', 'All'], ['connected', 'Connected'], ['failed', 'Failed']] as [id, label]}
          <button class={tab === id ? 'active' : ''} onclick={() => (tab = id)}>{label}</button>
        {/each}
      </div>
    </div>
    {#each visibleProviders as p (p.id)}
      {const st = $derived(providerStatus(p))}
      {const r = $derived(providerResults[p.id])}
      <div class="provider-row">
        <span class="avatar provider-avatar" aria-hidden="true">{p.name[0]}</span>
        <div class="provider-id">
          <b><span class="dot {st.label === 'Failed' ? 'red' : st.label === 'Connected' ? '' : 'off'}"></span> {p.name}</b>
          <small class="mono">{hostOf(p.baseUrl)}</small>
          {#if r && !r.ok && r.error}<small class="err-text">{r.error}</small>{/if}
        </div>
        <div class="provider-meta">
          <span class="pill {st.cls}">{st.label}</span>
          <small>{r?.latencyMs != null ? `${r.latencyMs} ms` : '—'}{r?.models ? ` · ${r.models} models` : ''}</small>
        </div>
        <button class="btn sm {busyProviders.has(p.id) ? 'primary' : ''}" disabled={busyProviders.has(p.id) || runningAll}
          onclick={() => testProvider(p)}>
          {busyProviders.has(p.id) ? '◌ Testing…' : r && !r.ok ? 'Retry' : '▦ Test'}
        </button>
      </div>
    {/each}
    {#if !visibleProviders.length}
      <div class="empty">No providers match. Add one on the Providers page.</div>
    {/if}
  </div>

  <!-- latency + model results -->
  <div style="display:flex;flex-direction:column;gap:18px;min-width:0">
    <div class="card">
      <div class="row"><div><h3>Latency Overview</h3><p class="sub">Response time across recent tests</p></div>
        <span class="pill pink right">● Latency (ms)</span></div>
      {#if chartPath}
        <svg viewBox="0 0 560 170" class="latency-chart" role="img" aria-label="Latency chart, max {chartPath.max} milliseconds">
          <defs><linearGradient id="lat-fill" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="rgba(255,46,99,.55)"/><stop offset="100%" stop-color="rgba(255,46,99,.02)"/>
          </linearGradient></defs>
          <polygon points={chartPath.area} fill="url(#lat-fill)"/>
          <polyline points={chartPath.line} fill="none" stroke="#e50914" stroke-width="2.5" stroke-linejoin="round"/>
        </svg>
        <div class="pct-row">
          <div><span>P50</span><b>{pct(50)} ms</b></div>
          <div><span>P95</span><b>{pct(95)} ms</b></div>
          <div><span>P99</span><b>{pct(99)} ms</b></div>
          <div><span>MAX</span><b>{chartPath.max} ms</b></div>
        </div>
      {:else}
        <div class="empty" style="padding:30px 16px">No latency data yet — run <b>Test All</b> to chart provider and model response times.</div>
      {/if}
    </div>

    <div class="card" style="padding:0;overflow:hidden">
      <div class="row" style="padding:18px 20px 8px">
        <div><h3>Model Test Results</h3>
          <p class="sub">Individual model ping · tiny completion, max 1 token{data.demo ? ' · demo values' : ''}</p></div>
        <button class="btn sm right" disabled={runningAll || !models.length} onclick={runAll}>▷ Run All Tests</button>
      </div>
      <div class="table-wrap" style="max-height:520px;overflow-y:auto">
        <table>
          <thead><tr><th></th><th>Model</th><th>Provider</th><th>Ping</th><th>Status</th><th></th></tr></thead>
          <tbody>
            {#each visibleModels as m (m.id)}
              {const r = $derived(modelResults[m.id])}
              <tr>
                <td><input type="checkbox" aria-label="Select {m.id}" checked={selected.has(m.id)} onchange={() => toggleSelect(m.id)}/></td>
                <td><span class="status-ico {r ? (r.ok ? 'ok' : 'bad') : ''}">{r ? (r.ok ? '✓' : '!') : '○'}</span>
                  <span class="mono">{m.model || m.id}</span>
                  {#if r && !r.ok && r.error}<div class="err-text small">{r.error}</div>{/if}</td>
                <td class="muted">{m.providerName || m.providerId || '—'}</td>
                <td class="mono">{busyModels.has(m.id) ? '…' : r?.latencyMs != null ? `${r.latencyMs} ms` : '—'}</td>
                <td>{#if busyModels.has(m.id)}<span class="pill pink">Pinging…</span>
                  {:else if !r}<span class="pill grey">Not tested</span>
                  {:else if r.ok}<span class="pill">Success</span>
                  {:else if r.timeout}<span class="pill amber">Timeout</span>
                  {:else}<span class="pill red">Failed</span>{/if}</td>
                <td><button class="btn sm" disabled={busyModels.has(m.id) || runningAll} onclick={() => pingOne(m)}>Ping</button></td>
              </tr>
            {/each}
            {#if !visibleModels.length}
              <tr><td colspan="6"><div class="empty">No enabled models to ping.</div></td></tr>
            {/if}
          </tbody>
        </table>
      </div>
      <div class="row" style="padding:14px 20px;border-top:1px solid var(--border)">
        <button class="btn sm" onclick={exportResults}>⬇ Export Results</button>
        <button class="btn primary sm right" disabled={!selected.size || runningAll} onclick={runSelected}>
          Test Selected ({selected.size})</button>
      </div>
    </div>
  </div>
</div>

<div class="card status-bar">
  <span><span class="dot {data.demo ? 'off' : ''}"></span>
    {data.demo ? 'Demo data — start the gateway for live tests' : 'Gateway healthy · all systems operational'}</span>
  <span class="muted">{lastFullTest ? `Last check: ${new Date(lastFullTest).toLocaleTimeString()}` : 'No full run yet'}
    {lastDurationMs ? ` · Duration: ${(lastDurationMs / 1000).toFixed(2)}s` : ''} · {fmt(totalTests)} tests recorded</span>
</div>

<style>
  .testing-grid{display:grid;grid-template-columns:minmax(380px,1.05fr) 1.35fr;gap:18px;align-items:start}
  .provider-row{display:flex;align-items:center;gap:14px;padding:15px 20px;border-top:1px solid rgba(255,255,255,.05)}
  .provider-row:hover{background:rgba(255,255,255,.025)}
  .provider-avatar{width:48px;height:48px;border-radius:14px;font-size:20px;flex:none}
  .provider-id{min-width:0;flex:1}
  .provider-id b{display:block;font-size:15.5px}
  .provider-id small{display:block;color:var(--muted);font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .provider-meta{display:flex;flex-direction:column;align-items:flex-end;gap:4px;flex:none}
  .provider-meta small{color:var(--muted);font-size:12.5px}
  .dot.red{background:var(--red);box-shadow:0 0 12px var(--red)}
  .pill.red{background:rgba(255,59,48,.16);color:#ff8a80}
  .err-text{color:#ff8a80;white-space:normal !important}
  .latency-chart{width:100%;height:170px;margin-top:14px}
  .pct-row{display:grid;grid-template-columns:repeat(4,1fr);gap:12px;border-top:1px solid var(--border);padding-top:14px;margin-top:6px}
  .pct-row span{display:block;color:var(--faint);font-size:11.5px;letter-spacing:.8px;font-weight:700}
  .pct-row b{font-size:19px}
  .status-ico{display:inline-grid;place-items:center;width:22px;height:22px;border-radius:50%;border:1px solid var(--border);color:var(--faint);font-size:12px;margin-right:8px;vertical-align:middle}
  .status-ico.ok{color:var(--green);border-color:rgba(52,211,153,.5);background:rgba(52,211,153,.1)}
  .status-ico.bad{color:var(--amber);border-color:rgba(251,191,36,.5);background:rgba(251,191,36,.1)}
  .status-bar{display:flex;align-items:center;gap:22px;flex-wrap:wrap;margin-top:18px;padding:15px 20px;font-size:14px}
  .status-bar .muted{margin-left:auto}
  @media(max-width:1180px){.testing-grid{grid-template-columns:1fr}}
</style>
