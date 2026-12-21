<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, mutate, download } from '../lib/api.js';
  import { demoSessions } from '../lib/demo-extra.js';
  import { t, fmtNum, fmtCompact, fmtMoney, fmtRelative, fmtDate } from '../lib/i18n.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();
  let sessions = $state([]), demo = $state(true), loading = $state(true);
  let status = $state('all'), query = $state(''), detail = $state(null);
  onMount(async () => {
    const r = await loadEndpoint('/api/sessions', demoSessions);
    sessions = asList(r.data, 'sessions'); demo = r.demo || data.demo; loading = false;
  });
  const filtered = $derived(sessions.filter((s) =>
    (status === 'all' || s.status === status) &&
    (!query || `${s.id} ${s.client} ${s.model}`.toLowerCase().includes(query.toLowerCase()))));
  const pillFor = (s) => s === 'active' ? '' : s === 'error' ? 'pink' : s === 'idle' ? 'amber' : 'grey';
  async function terminate(s) {
    if (!confirm(`Terminate session ${s.id}?`)) return;
    const r = await mutate(`/api/sessions/${encodeURIComponent(s.id)}`, 'DELETE');
    s.status = 'ended'; sessions = sessions; if (detail?.id === s.id) detail = { ...s };
    toast(`Session terminated${r.demo ? ' (demo)' : ''}`);
  }
  function exportOne(s) {
    download(`${s.id}.json`, JSON.stringify(s, null, 2));
    toast('Session exported');
  }
</script>

<div class="row" style="margin-bottom:16px">
  <div class="tabs" aria-label="Filter by status">
    {#each [['all', $t('all')], ['active', 'Active'], ['idle', 'Idle'], ['ended', 'Ended'], ['error', 'Error']] as [id, label]}
      <button class={status === id ? 'active' : ''} aria-pressed={status === id} onclick={() => (status = id)}>{label}</button>
    {/each}
  </div>
  <DemoPill {demo} endpoint="/api/sessions"/>
  <div class="search right" style="width:260px"><input placeholder="Search sessions…" bind:value={query} aria-label="Search sessions"/></div>
</div>

<div class="grid g4" style="margin-bottom:18px">
  {#each [['Active', sessions.filter(s => s.status === 'active').length, '●'],
          ['Idle', sessions.filter(s => s.status === 'idle').length, '◐'],
          ['Messages', sessions.reduce((a, s) => a + (s.messages || 0), 0), '✉'],
          ['Tokens', fmtCompact(sessions.reduce((a, s) => a + (s.totalTokens || 0), 0)), '◈']] as [label, val, ico]}
    <div class="card stat"><div class="ico">{ico}</div><div class="lbl">{label}</div><div class="val">{val}</div></div>
  {/each}
</div>

<div class="card" style="padding:8px 14px">
  {#if loading}<div class="empty">{$t('loading')}</div>
  {:else if filtered.length}
    <div class="table-wrap"><table>
      <thead><tr><th>Session</th><th>{$t('client')}</th><th>{$t('model')}</th><th>Messages</th>
        <th>{$t('tokens')}</th><th>{$t('cost')}</th><th>Last activity</th><th>{$t('status')}</th><th></th></tr></thead>
      <tbody>{#each filtered as s (s.id)}
        <tr>
          <td><code class="small">{s.id}</code><div class="muted small">{fmtDate(s.startedAt)}</div></td>
          <td>{s.client}</td><td><code class="small">{s.model}</code></td>
          <td>{fmtNum(s.messages)}</td><td>{fmtCompact(s.totalTokens)}</td>
          <td>{fmtMoney(s.costUsd)}</td><td class="muted small">{fmtRelative(s.lastActivity)}</td>
          <td><span class="pill {pillFor(s.status)}">{s.status}</span></td>
          <td style="text-align:right;white-space:nowrap">
            <button class="btn sm" onclick={() => (detail = s)}>View</button>
            {#if s.status === 'active' || s.status === 'idle'}
              <button class="btn sm danger" onclick={() => terminate(s)}>Terminate</button>{/if}
          </td>
        </tr>
      {/each}</tbody></table></div>
  {:else}<div class="empty"><div class="big">◐</div>No sessions match.</div>{/if}
</div>

{#if detail}
  <div class="drawer-wrap" role="presentation" onclick={(e) => e.target === e.currentTarget && (detail = null)}>
    <div class="drawer" role="dialog" aria-modal="true" aria-label="Session {detail.id}">
      <div class="row"><div><h3 style="margin:0;font-size:19px"><code>{detail.id}</code></h3>
        <div class="muted small">{detail.client} · {detail.model}</div></div>
        <span class="pill {pillFor(detail.status)} right">{detail.status}</span>
        <button class="iconbtn" aria-label="Close" onclick={() => (detail = null)}>✕</button></div>
      <dl class="kv" style="margin:18px 0">
        <dt>Started</dt><dd>{fmtDate(detail.startedAt)}</dd>
        <dt>Last activity</dt><dd>{fmtDate(detail.lastActivity)}</dd>
        <dt>Messages</dt><dd>{fmtNum(detail.messages)}</dd>
        <dt>Tokens</dt><dd>{fmtNum(detail.totalTokens)}</dd>
        <dt>Est. cost</dt><dd>{fmtMoney(detail.costUsd)}</dd>
      </dl>
      <h4 style="margin:0 0 10px">Transcript</h4>
      {#if detail.transcript?.length}
        <div class="chat" style="min-height:0;max-height:46vh">
          {#each detail.transcript as m}
            <div class="msg {m.role === 'user' ? 'user' : 'assistant'}">
              <div class="who">{m.role}{m.ts ? ` · ${fmtRelative(m.ts)}` : ''}</div>{m.content}</div>
          {/each}
        </div>
      {:else}<p class="muted small">No transcript stored for this session (privacy retention may have cleared it).</p>{/if}
      <div class="row" style="margin-top:18px">
        <button class="btn sm" onclick={() => exportOne(detail)}>⬇ Export JSON</button>
        {#if detail.status === 'active' || detail.status === 'idle'}
          <button class="btn sm danger right" onclick={() => terminate(detail)}>Terminate session</button>{/if}
      </div>
    </div>
  </div>
{/if}
