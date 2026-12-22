<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, mutate } from '../lib/api.js';
  import { demoConnections, demoUsage } from '../lib/demo-extra.js';
  import { t, fmtNum, fmtCompact, fmtMoney, fmtPct, fmtRelative, fmtDate } from '../lib/i18n.js';
  import Breakdown from '../components/Breakdown.svelte';
  import DemoPill from '../components/DemoPill.svelte';
  import CodexPanel from '../components/CodexPanel.svelte';
  let { data, toast, go } = $props();
  let clients = $state([]), demo = $state(true), loading = $state(true);
  let selected = $state(null), query = $state(''), sort = $state('requests');
  onMount(async () => {
    const r = await loadEndpoint('/api/connections', demoConnections);
    clients = asList(r.data, 'connections', 'clients');
    demo = r.demo || data.demo; loading = false;
    const fromHash = location.hash.split('/')[2];
    if (fromHash) selected = clients.find((c) => c.id === decodeURIComponent(fromHash)) || null;
  });
  const list = $derived(clients
    .filter((c) => !query || `${c.name} ${c.id}`.toLowerCase().includes(query.toLowerCase()))
    .sort((a, b) => (b[sort] || 0) - (a[sort] || 0)));
  function open(c) { selected = c; location.hash = `/clients/${encodeURIComponent(c.id)}`; }
  function back() { selected = null; location.hash = '/clients'; }
  // Per-client model mix: real payloads may carry byModel; demo derives a share.
  const modelRows = $derived.by(() => {
    if (!selected) return [];
    const src = selected.byModel || demoUsage.byModel;
    const share = selected.requests / Math.max(demoUsage.totals.requests, 1);
    return src.map((m) => ({ id: m.id, value: Math.round((m.requests || 0) * (selected.byModel ? 1 : share)),
      sub: `${fmtCompact(Math.round((m.totalTokens || 0) * (selected.byModel ? 1 : share)))} tokens` }))
      .filter((r) => r.value > 0).sort((a, b) => b.value - a.value);
  });
  const recent = $derived(selected
    ? data.logs.filter((l) => !l.client || l.client === selected.id).slice(0, 8) : []);
  async function saveLimit() {
    const r = await mutate(`/api/connections/${encodeURIComponent(selected.id)}`, 'PUT',
      { rateLimitPerMin: selected.rateLimitPerMin === '' ? null : Number(selected.rateLimitPerMin) });
    toast(`Rate limit saved${r.demo ? ' (demo)' : ''}`);
  }
  async function toggleBlock() {
    const r = await mutate(`/api/connections/${encodeURIComponent(selected.id)}`, 'PUT', { blocked: !selected.blocked });
    selected.blocked = !selected.blocked; clients = clients;
    toast(`${selected.name} ${selected.blocked ? 'blocked' : 'unblocked'}${r.demo ? ' (demo)' : ''}`);
  }
</script>

{#if loading}<div class="card empty">{$t('loading')}</div>
{:else if selected}
  <div class="row" style="margin-bottom:12px">
    <button class="btn sm" onclick={back}>← All clients</button>
    <DemoPill {demo} endpoint="/api/connections"/>
    <span class="pill {selected.blocked ? 'pink' : selected.status === 'connected' ? '' : 'grey'} right">
      {selected.blocked ? '⦸ Blocked' : selected.status === 'connected' ? '● Connected' : '○ Idle'}</span>
  </div>
  <div class="grid g4" style="margin-bottom:12px">
    <div class="card stat"><div class="ico">{(selected.name || '?')[0]}</div><div class="lbl">{selected.name}</div>
      <div class="val" style="font-size:24px">{selected.id}</div>
      <span class="muted small">{selected.kind} · {selected.format} · since {fmtDate(selected.firstSeen)}</span></div>
    <div class="card stat"><div class="ico">⚡</div><div class="lbl">{$t('requests')}</div>
      <div class="val">{fmtNum(selected.requests)}</div>
      <span class="muted small">{fmtPct(selected.requests ? 1 - (selected.errors || 0) / selected.requests : 1)} success</span></div>
    <div class="card stat"><div class="ico">◈</div><div class="lbl">{$t('tokens')}</div>
      <div class="val">{fmtCompact(selected.totalTokens)}</div>
      <span class="muted small">last seen {fmtRelative(selected.lastSeen)}</span></div>
    <div class="card stat"><div class="ico">⚠</div><div class="lbl">{$t('errors')}</div>
      <div class="val">{fmtNum(selected.errors || 0)}</div>
      <button class="pill pink" style="border:none;cursor:pointer" onclick={() => go('logs')}>Inspect in Logs →</button></div>
  </div>
  <div class="grid" style="grid-template-columns:1fr 1fr;margin-bottom:12px" id="client-mid">
    <div class="card"><h3>Models used</h3><p class="sub">Share of this client's requests</p>
      <Breakdown rows={modelRows} empty="No model usage for this client yet."/></div>
    <div class="card">
      <h3>Controls</h3><p class="sub">Applied to this client only</p>
      <div class="field" style="margin-top:12px"><label for="rl">Rate limit (requests / minute, blank = none)</label>
        <input id="rl" type="number" min="1" bind:value={selected.rateLimitPerMin} placeholder="No limit"/></div>
      <button class="btn primary" onclick={saveLimit}>Save rate limit</button>
      <div class="switch-row" style="margin-top:8px">
        <div><b>Block client</b><div class="muted small">Reject every request from {selected.id} with 403</div></div>
        <button class="toggle {selected.blocked ? 'on' : ''} right" role="switch" aria-checked={selected.blocked}
          aria-label="Block {selected.name}" onclick={toggleBlock}></button></div>
      <dl class="kv" style="margin-top:10px">
        <dt>Client ID</dt><dd><code>{selected.id}</code></dd>
        <dt>Format</dt><dd>{selected.format}</dd>
        <dt>First seen</dt><dd>{fmtDate(selected.firstSeen)}</dd>
        <dt>Last seen</dt><dd>{fmtDate(selected.lastSeen)} ({fmtRelative(selected.lastSeen)})</dd>
      </dl>
    </div>
  </div>
  <div class="card">
    <div class="row"><h3>Recent requests</h3><button class="iconbtn right" onclick={() => go('logs')}>All logs →</button></div>
    {#if recent.length}
      <div class="table-wrap"><table>
        <thead><tr><th>When</th><th>{$t('model')}</th><th>Path</th><th>{$t('status')}</th><th>{$t('latency')}</th></tr></thead>
        <tbody>{#each recent as l}
          <tr><td class="muted small">{fmtRelative(l.ts)}</td><td><code class="small">{l.model || '—'}</code></td>
            <td class="mono small">{l.method || ''} {l.path || ''}</td>
            <td>{#if l.status}<span class="pill {l.status >= 400 ? 'pink' : ''}">{l.status}</span>{/if}</td>
            <td class="muted">{l.latencyMs != null ? `${l.latencyMs}ms` : '—'}</td></tr>
        {/each}</tbody></table></div>
    {:else}<div class="empty">No recent requests recorded for this client.</div>{/if}
  </div>
{:else}
  <CodexPanel {toast} />
  <div class="row" style="margin-bottom:12px">
    <span class="pill pink">{list.length} clients</span>
    <DemoPill {demo} endpoint="/api/connections"/>
    <div class="search right" style="width:260px"><input placeholder="Search clients…" bind:value={query} aria-label="Search clients"/></div>
    <select style="width:auto" bind:value={sort} aria-label="Sort clients">
      <option value="requests">Most requests</option><option value="totalTokens">Most tokens</option>
      <option value="errors">Most errors</option>
    </select>
  </div>
  <div class="card" style="padding:8px 14px">
    {#if list.length}
      <div class="table-wrap"><table>
        <thead><tr><th>{$t('client')}</th><th>Format</th><th>{$t('requests')}</th><th>{$t('tokens')}</th>
          <th>{$t('errors')}</th><th>Last seen</th><th>{$t('status')}</th><th></th></tr></thead>
        <tbody>{#each list as c (c.id)}
          <tr>
            <td><b>{c.name}</b><div class="muted small mono">{c.id}</div></td>
            <td class="muted">{c.format}</td><td>{fmtNum(c.requests)}</td>
            <td>{fmtCompact(c.totalTokens)}</td><td>{fmtNum(c.errors || 0)}</td>
            <td class="muted small">{fmtRelative(c.lastSeen)}</td>
            <td><span class="pill {c.blocked ? 'pink' : c.status === 'connected' ? '' : 'grey'}">
              {c.blocked ? 'Blocked' : c.status}</span></td>
            <td style="text-align:right"><button class="btn sm primary" onclick={() => open(c)}>Detail →</button></td>
          </tr>
        {/each}</tbody></table></div>
    {:else}<div class="empty"><div class="big">👥</div>No clients yet — connect a tool via Bridges.</div>{/if}
  </div>
{/if}
<style>@media(max-width:1000px){#client-mid{grid-template-columns:1fr !important}}</style>
