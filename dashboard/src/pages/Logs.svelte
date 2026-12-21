<script>
  import { api, ago, download, copyText } from '../lib/api.js';
  import { fmtTime, fmtRelative } from '../lib/i18n.js';
  let { data, toast } = $props();
  let level = $state('all'), query = $state(''), auto = $state(false), timer;
  let statusClass = $state('all'), model = $state('all'), range = $state('all');
  let detail = $state(null), showCols = $state(false);
  let cols = $state({ time: true, level: true, message: true, model: true, client: false,
    path: true, status: true, latency: true, tokens: false });
  const models = $derived([...new Set(data.logs.map((l) => l.model).filter(Boolean))].sort());
  const filtered = $derived(data.logs.filter((l) => {
    if (level !== 'all' && l.level !== level) return false;
    if (model !== 'all' && l.model !== model) return false;
    if (statusClass !== 'all') {
      const s = l.status || 0;
      if (statusClass === '2xx' && !(s >= 200 && s < 300)) return false;
      if (statusClass === '4xx' && !(s >= 400 && s < 500)) return false;
      if (statusClass === '5xx' && !(s >= 500)) return false;
      if (statusClass === 'none' && s) return false;
    }
    if (range !== 'all' && l.ts) {
      const mins = { '15m': 15, '1h': 60, '24h': 1440 }[range];
      if (Date.now() - new Date(l.ts).getTime() > mins * 60000) return false;
    }
    if (query) {
      try {
        if (!new RegExp(query, 'i').test(`${l.message} ${l.model || ''} ${l.path || ''} ${l.client || ''}`)) return false;
      } catch {
        if (!`${l.message} ${l.model || ''}`.toLowerCase().includes(query.toLowerCase())) return false;
      }
    }
    return true;
  }));
  const counts = $derived({
    all: data.logs.length,
    info: data.logs.filter((l) => l.level === 'info').length,
    warn: data.logs.filter((l) => l.level === 'warn').length,
    error: data.logs.filter((l) => l.level === 'error').length
  });
  async function reload(silent) {
    if (data.demo) { if (!silent) toast('Demo data — start the gateway for live logs'); return; }
    try { data.logs = (await api.logs()).logs || []; if (!silent) toast('Logs refreshed'); }
    catch (e) { toast(e.message, true); }
  }
  $effect(() => {
    clearInterval(timer);
    if (auto) timer = setInterval(() => reload(true), 5000);
    return () => clearInterval(timer);
  });
  function exportLogs(format) {
    if (format === 'json') download('ulg-logs.json', JSON.stringify(filtered, null, 2));
    else {
      const esc = (v) => `"${String(v ?? '').replaceAll('"', '""')}"`;
      download('ulg-logs.csv',
        'ts,level,message,model,client,method,path,status,latencyMs\n' +
        filtered.map((l) => [l.ts, l.level, l.message, l.model, l.client, l.method, l.path, l.status, l.latencyMs].map(esc).join(',')).join('\n'),
        'text/csv');
    }
    toast(`${filtered.length} log entries exported`);
  }
  const COLS = [['time', 'Time'], ['level', 'Level'], ['message', 'Message'], ['model', 'Model'],
    ['client', 'Client'], ['path', 'Path'], ['status', 'Status'], ['latency', 'Latency'], ['tokens', 'Tokens']];
</script>

<div class="row" style="margin-bottom:14px">
  <div class="tabs" aria-label="Filter by level">
    {#each [['all', `All ${counts.all}`], ['info', `Info ${counts.info}`], ['warn', `Warn ${counts.warn}`], ['error', `Errors ${counts.error}`]] as [id, label]}
      <button class={level === id ? 'active' : ''} aria-pressed={level === id} onclick={() => (level = id)}>{label}</button>
    {/each}
  </div>
  <div class="search" style="width:240px"><input placeholder="Search or regex…" bind:value={query} aria-label="Search logs"/></div>
  <span class="right row" style="gap:8px">
    <label class="row" style="margin:0;gap:8px"><input type="checkbox" bind:checked={auto}/> Live tail</label>
    <button class="btn sm" aria-expanded={showCols} onclick={() => (showCols = !showCols)}>Columns</button>
    <button class="btn sm" onclick={() => exportLogs('json')}>⬇ JSON</button>
    <button class="btn sm" onclick={() => exportLogs('csv')}>⬇ CSV</button>
    <button class="btn sm" onclick={() => reload(false)}>↻ Refresh</button>
  </span>
</div>

<div class="row" style="margin-bottom:16px;gap:8px">
  <select style="width:auto" bind:value={statusClass} aria-label="Filter by status">
    <option value="all">Any status</option><option value="2xx">2xx success</option>
    <option value="4xx">4xx client error</option><option value="5xx">5xx server error</option>
    <option value="none">No status</option></select>
  <select style="width:auto" bind:value={model} aria-label="Filter by model">
    <option value="all">All models</option>
    {#each models as m}<option value={m}>{m}</option>{/each}</select>
  <select style="width:auto" bind:value={range} aria-label="Filter by time range">
    <option value="all">All time</option><option value="15m">Last 15 min</option>
    <option value="1h">Last hour</option><option value="24h">Last 24 hours</option></select>
  <span class="muted small">{filtered.length} of {data.logs.length} entries</span>
  {#if showCols}
    <span class="row right" style="gap:12px" role="group" aria-label="Toggle columns">
      {#each COLS as [id, label]}
        <label class="row" style="margin:0;gap:6px"><input type="checkbox" bind:checked={cols[id]}/> {label}</label>
      {/each}
    </span>
  {/if}
</div>

<div class="card" style="padding:8px 14px">
  {#if filtered.length}
    <div class="table-wrap"><table>
      <thead><tr>
        {#if cols.time}<th>Time</th>{/if}{#if cols.level}<th>Level</th>{/if}
        {#if cols.message}<th>Message</th>{/if}{#if cols.model}<th>Model</th>{/if}
        {#if cols.client}<th>Client</th>{/if}{#if cols.path}<th>Path</th>{/if}
        {#if cols.status}<th>Status</th>{/if}{#if cols.latency}<th>Latency</th>{/if}
        {#if cols.tokens}<th>Tokens</th>{/if}<th></th>
      </tr></thead>
      <tbody>{#each filtered as l}
        <tr>
          {#if cols.time}<td class="muted small" style="white-space:nowrap">{fmtTime(l.ts)}<div>{ago(l.ts)}</div></td>{/if}
          {#if cols.level}<td><span class="pill {l.level === 'error' ? 'pink' : l.level === 'warn' ? 'amber' : 'grey'}">{l.level}</span></td>{/if}
          {#if cols.message}<td><code class="small">{l.message}</code></td>{/if}
          {#if cols.model}<td><code class="small">{l.model || '—'}</code></td>{/if}
          {#if cols.client}<td class="muted small">{l.client || '—'}</td>{/if}
          {#if cols.path}<td class="muted small mono">{l.method || ''} {l.path || ''}</td>{/if}
          {#if cols.status}<td>{#if l.status}<span class="pill {l.status >= 400 ? 'pink' : ''}">{l.status}</span>{/if}</td>{/if}
          {#if cols.latency}<td class="muted">{l.latencyMs != null ? `${l.latencyMs}ms` : '—'}</td>{/if}
          {#if cols.tokens}<td class="muted">{l.totalTokens ?? l.tokens ?? '—'}</td>{/if}
          <td style="text-align:right"><button class="btn sm" onclick={() => (detail = l)}>Detail</button></td>
        </tr>
      {/each}</tbody></table></div>
  {:else}<div class="empty"><div class="big">☰</div>No log entries match these filters.</div>{/if}
</div>

{#if detail}
  <div class="drawer-wrap" role="presentation" onclick={(e) => e.target === e.currentTarget && (detail = null)}>
    <div class="drawer" role="dialog" aria-modal="true" aria-label="Log entry detail">
      <div class="row"><div><h3 style="margin:0;font-size:19px">Log entry</h3>
        <div class="muted small">{fmtRelative(detail.ts)} · {detail.level}</div></div>
        <button class="iconbtn right" aria-label="Close" onclick={() => (detail = null)}>✕</button></div>
      <dl class="kv" style="margin:18px 0">
        <dt>Message</dt><dd><code class="small">{detail.message}</code></dd>
        {#if detail.model}<dt>Model</dt><dd><code>{detail.model}</code></dd>{/if}
        {#if detail.client}<dt>Client</dt><dd>{detail.client}</dd>{/if}
        {#if detail.path}<dt>Request</dt><dd><code>{detail.method || ''} {detail.path}</code></dd>{/if}
        {#if detail.status}<dt>Status</dt><dd>{detail.status}</dd>{/if}
        {#if detail.latencyMs != null}<dt>Latency</dt><dd>{detail.latencyMs}ms</dd>{/if}
        {#if detail.totalTokens != null}<dt>Tokens</dt><dd>{detail.totalTokens}</dd>{/if}
        <dt>Timestamp</dt><dd>{detail.ts || '—'}</dd>
      </dl>
      <h4 style="margin:0 0 10px">Raw record</h4>
      <pre class="snippet">{JSON.stringify(detail, null, 2)}</pre>
      <button class="btn" style="width:100%;margin-top:16px"
        onclick={async () => toast(await copyText(JSON.stringify(detail, null, 2)) ? 'Entry copied' : 'Copy failed')}>
        ⧉ Copy JSON</button>
    </div>
  </div>
{/if}
