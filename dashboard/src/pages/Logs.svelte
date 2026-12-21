<script>
  import { api, ago } from '../lib/api.js';
  let { data, toast } = $props();
  let level = $state('all'), query = $state(''), auto = $state(false), timer;
  const filtered = $derived(data.logs.filter((l) =>
    (level === 'all' || l.level === level) &&
    (!query || `${l.message} ${l.model || ''} ${l.path || ''}`.toLowerCase().includes(query.toLowerCase()))));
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
  const time = (ts) => ts ? new Date(ts).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' }) : '';
</script>

<div class="row" style="margin-bottom:16px">
  <div class="tabs">{#each [['all', 'All'], ['info', 'Info'], ['error', 'Errors']] as [id, label]}
    <button class={level === id ? "active" : ""} onclick={() => (level = id)}>{label}</button>{/each}</div>
  <div class="search" style="width:260px"><input placeholder="Search logs…" bind:value={query}/></div>
  <span class="right row">
    <label class="row" style="margin:0;gap:8px"><input type="checkbox" style="width:auto" bind:checked={auto}/> Auto-refresh</label>
    <button class="btn sm" onclick={() => reload(false)}>↻ Refresh</button>
  </span>
</div>

<div class="card" style="padding:8px 14px">
  {#if filtered.length}
    <table><thead><tr><th>Time</th><th>Level</th><th>Message</th><th>Status</th><th>Latency</th></tr></thead>
    <tbody>{#each filtered as l}
      <tr>
        <td class="muted small" style="white-space:nowrap">{time(l.ts)}<div>{ago(l.ts)}</div></td>
        <td><span class="pill {l.level === 'error' ? 'pink' : 'grey'}">{l.level}</span></td>
        <td><code class="small">{l.message}</code>{#if l.path}<div class="muted small mono">{l.method || ''} {l.path}</div>{/if}</td>
        <td>{#if l.status}<span class="pill {l.status >= 400 ? 'pink' : ''}">{l.status}</span>{/if}</td>
        <td class="muted">{l.latencyMs != null ? `${l.latencyMs}ms` : '—'}</td>
      </tr>{/each}</tbody></table>
  {:else}<div class="empty"><div class="big">☰</div>No log entries match.</div>{/if}
</div>
