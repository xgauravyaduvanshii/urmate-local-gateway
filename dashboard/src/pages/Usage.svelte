<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, download } from '../lib/api.js';
  import { demoUsage, demoQuota, demoPricing } from '../lib/demo-extra.js';
  import { t, fmtNum, fmtCompact, fmtMoney, fmtPct, fmtDate } from '../lib/i18n.js';
  import Chart from '../components/Chart.svelte';
  import Breakdown from '../components/Breakdown.svelte';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();
  let usage = $state(null), quota = $state([]), pricing = $state([]);
  let demo = $state(true), range = $state('14d'), metric = $state('requests'), kind = $state('area');
  let breakdown = $state('byModel');

  async function load() {
    const [u, q, p] = await Promise.all([
      loadEndpoint(`/api/usage?range=${range}`, demoUsage),
      loadEndpoint('/api/quota', demoQuota),
      loadEndpoint('/api/pricing', demoPricing)
    ]);
    usage = u.data; quota = asList(q.data, 'quota', 'quotas'); pricing = asList(p.data, 'pricing', 'prices');
    demo = u.demo || data.demo;
  }
  onMount(load);
  const totals = $derived(usage?.totals || usage || {});
  const series = $derived((usage?.series || []).map((d) => ({ ...d, label: d.label || (d.date || '').slice(5) })));
  const breakdownList = $derived(Array.isArray(usage?.[breakdown]) ? usage[breakdown] : Object.entries(usage?.[breakdown] || {}).map(([id, v]) => ({ id, ...v })));
  const rows = $derived(breakdownList.map((r) => ({
    id: r.id, value: metric === 'totalTokens' ? r.totalTokens : metric === 'errors' ? r.errors : r.requests,
    sub: `${fmtNum(r.requests)} req · ${fmtCompact(r.totalTokens)} tokens · ${fmtNum(r.errors || 0)} errors${r.costUsd != null ? ` · ${fmtMoney(r.costUsd)}` : ''}`
  })).sort((a, b) => b.value - a.value));
  function exportCsv() {
    const head = 'date,requests,totalTokens,promptTokens,completionTokens,errors,avgLatencyMs,costUsd';
    const body = series.map((d) => [d.date || d.label, d.requests, d.totalTokens, d.promptTokens || '', d.completionTokens || '', d.errors || '', d.avgLatencyMs || '', d.costUsd ?? ''].join(',')).join('\n');
    download(`usage-${range}.csv`, `${head}\n${body}`, 'text/csv');
    toast('Usage CSV downloaded');
  }
</script>

<div class="row" style="margin-bottom:16px">
  <div class="tabs" role="tablist" aria-label="Range">
    {#each [['24h', '24h'], ['7d', '7 days'], ['14d', '14 days'], ['30d', '30 days']] as [id, label]}
      <button role="tab" aria-selected={range === id} class={range === id ? 'active' : ''}
        onclick={() => { range = id; load(); }}>{label}</button>
    {/each}
  </div>
  <DemoPill {demo} endpoint="/api/usage"/>
  <button class="btn sm right" onclick={exportCsv}>⬇ Export CSV</button>
</div>

{#if !usage}<div class="card empty">{$t('loading')}</div>
{:else}
  <div class="grid g4" style="margin-bottom:18px">
    <div class="card stat"><div class="ico">⚡</div><div class="lbl">{$t('requests')}</div>
      <div class="val">{fmtNum(totals.requests)}</div>
      <span class="muted small">{fmtNum(totals.errors)} {$t('errors')} · {fmtPct(totals.requests ? 1 - totals.errors / totals.requests : 1)} ok</span></div>
    <div class="card stat"><div class="ico">◈</div><div class="lbl">{$t('tokens')}</div>
      <div class="val">{fmtCompact(totals.totalTokens)}</div>
      <span class="muted small">{fmtCompact(totals.promptTokens)} prompt · {fmtCompact(totals.completionTokens)} completion</span></div>
    <div class="card stat"><div class="ico">◷</div><div class="lbl">{$t('latency')} (avg)</div>
      <div class="val">{fmtNum(totals.avgLatencyMs)}<small>ms</small></div>
      <span class="muted small">across all providers</span></div>
    <div class="card stat"><div class="ico">₹</div><div class="lbl">{$t('cost')}</div>
      <div class="val">{fmtMoney(totals.costUsd)}</div>
      <span class="muted small">local models cost $0</span></div>
  </div>

  <div class="grid" style="grid-template-columns:2fr 1fr;margin-bottom:18px" id="usage-mid">
    <div class="card">
      <div class="row"><div><h3>Timeline</h3><p class="sub">Per-day activity, {range} window</p></div>
        <span class="right row" style="gap:6px">
          <div class="tabs" aria-label="Metric">
            {#each [['requests', $t('requests')], ['totalTokens', $t('tokens')], ['errors', $t('errors')]] as [id, label]}
              <button class={metric === id ? 'active' : ''} aria-pressed={metric === id} onclick={() => (metric = id)}>{label}</button>
            {/each}
          </div>
          <button class="btn sm" aria-pressed={kind === 'bars'} onclick={() => (kind = kind === 'bars' ? 'area' : 'bars')}>
            {kind === 'bars' ? 'Line' : 'Bars'}</button>
        </span></div>
      <Chart {series} {metric} {kind} label="Usage timeline"/>
    </div>
    <div class="card">
      <div class="row"><h3>Breakdown</h3>
        <div class="tabs right" aria-label="Breakdown by">
          {#each [['byModel', $t('model')], ['byProvider', $t('provider')], ['byClient', $t('client')]] as [id, label]}
            <button class={breakdown === id ? 'active' : ''} aria-pressed={breakdown === id} onclick={() => (breakdown = id)}>{label}</button>
          {/each}
        </div></div>
      <Breakdown {rows} empty="No usage recorded yet."/>
    </div>
  </div>

  <div class="grid g2">
    <div class="card">
      <div class="row"><h3>{$t('quota')}</h3><span class="muted small right">budgets & rate limits</span></div>
      {#each quota as q}
        <div style="margin-top:16px">
          <div class="row"><b class="small">{q.label || q.provider}</b>
            <span class="right small {q.limit && q.used >= q.limit ? 'sev-high' : 'muted'}">
              {q.unit === 'USD' ? fmtMoney(q.used) : fmtNum(q.used)}{q.limit ? ` / ${q.unit === 'USD' ? fmtMoney(q.limit) : fmtNum(q.limit)}` : ' · unlimited'}
            </span></div>
          {#if q.limit}
            <div class="bar" style="margin-top:7px" role="progressbar" aria-valuenow={Math.min(100, Math.round(q.used / q.limit * 100))}
              aria-valuemin="0" aria-valuemax="100" aria-label={q.label || q.provider}>
              <i style="width:{Math.min(100, q.used / q.limit * 100)}%"></i></div>
          {/if}
          {#if q.resetsAt}<div class="muted small" style="margin-top:4px">Resets {fmtDate(q.resetsAt)}</div>{/if}
        </div>
      {/each}
      {#if !quota.length}<div class="empty">No quotas configured.</div>{/if}
    </div>
    <div class="card">
      <div class="row"><h3>Pricing</h3><span class="muted small right">per 1M tokens</span></div>
      <div class="table-wrap"><table>
        <thead><tr><th>{$t('model')}</th><th>Input</th><th>Output</th></tr></thead>
        <tbody>{#each pricing as p}
          <tr><td><code class="small">{p.model}</code></td>
            <td>{p.inputPer1M ? fmtMoney(p.inputPer1M, p.currency || 'USD') : 'Free'}</td>
            <td>{p.outputPer1M ? fmtMoney(p.outputPer1M, p.currency || 'USD') : 'Free'}</td></tr>
        {/each}</tbody></table></div>
      <p class="muted small" style="margin-top:10px">Estimates use these rates; your provider invoice is the source of truth.</p>
    </div>
  </div>
{/if}
<style>@media(max-width:1100px){#usage-mid{grid-template-columns:1fr !important}}</style>
