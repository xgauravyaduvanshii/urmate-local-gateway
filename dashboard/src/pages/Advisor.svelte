<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, mutate } from '../lib/api.js';
  import { demoAdvisor } from '../lib/demo-extra.js';
  import { fmtMoney } from '../lib/i18n.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast, go } = $props();
  let recs = $state([]), demo = $state(true), loading = $state(true);
  let question = $state(''), answer = $state(''), asking = $state(false), showDismissed = $state(false);
  onMount(async () => {
    const r = await loadEndpoint('/api/advisor', demoAdvisor);
    recs = asList(r.data, 'recommendations', 'advisor', 'advice');
    demo = r.demo || data.demo; loading = false;
  });
  const visible = $derived(recs.filter((r) => showDismissed || !r.dismissed));
  const saving = $derived(recs.filter((r) => !r.dismissed && !r.applied)
    .reduce((a, r) => a + (r.savingUsd || 0), 0));
  async function act(r, kind) {
    const res = await mutate(`/api/advisor/${encodeURIComponent(r.id)}/${kind}`, 'POST', {});
    if (kind === 'apply') r.applied = true; else r.dismissed = true;
    recs = recs;
    toast(`${kind === 'apply' ? 'Applied' : 'Dismissed'}: ${r.title}${res.demo ? ' (demo)' : ''}`);
  }
  async function ask(e) {
    e.preventDefault();
    if (!question.trim() || asking) return;
    asking = true; answer = '';
    const r = await mutate('/api/advisor/ask', 'POST', { question: question.trim() });
    answer = r.data?.answer || r.data?.reply ||
      `Based on local usage: ${data.overview.requests.toLocaleString()} requests, ` +
      `${data.overview.errors} errors (${data.overview.successRate}% success). ` +
      `Top model is ${data.overview.topModels[0]?.id || '—'}. ` +
      `Cheapest reliable path is a combo with a local fallback — see Combos. (demo answer)`;
    asking = false;
  }
</script>

<div class="row" style="margin-bottom:12px">
  <span class="pill pink">{visible.filter(r => !r.applied).length} open recommendations</span>
  {#if saving}<span class="pill">≈ {fmtMoney(saving)}/mo potential saving</span>{/if}
  <DemoPill {demo} endpoint="/api/advisor"/>
  <label class="row right" style="margin:0;gap:8px">
    <input type="checkbox" bind:checked={showDismissed}/> Show dismissed</label>
</div>

<div class="grid" style="grid-template-columns:2fr 1fr" id="adv-grid">
  <div style="display:flex;flex-direction:column;gap:16px">
    {#if loading}<div class="card empty">Analysing local usage…</div>
    {:else if visible.length}
      {#each visible as r (r.id)}
        <div class="card" style="padding:20px;opacity:{r.dismissed ? .55 : 1}">
          <div class="row">
            <span class="sev-{r.severity}" aria-hidden="true" style="font-size:20px">
              {r.severity === 'high' ? '▲' : r.severity === 'medium' ? '◆' : '●'}</span>
            <b>{r.title}</b>
            <span class="pill {r.severity === 'high' ? 'pink' : r.severity === 'medium' ? 'amber' : 'grey'}">
              {r.severity}</span>
            {#if r.savingUsd}<span class="pill right">save ≈ {fmtMoney(r.savingUsd)}/mo</span>{/if}
            {#if r.applied}<span class="pill right">✓ Applied</span>{/if}
          </div>
          <p class="muted" style="margin:10px 0 14px">{r.detail}</p>
          <div class="row">
            {#if r.page}<button class="btn sm primary" onclick={() => go(r.page)}>{r.action || 'Open'} →</button>{/if}
            {#if !r.applied && !r.dismissed}
              <button class="btn sm" onclick={() => act(r, 'apply')}>Mark applied</button>
              <button class="btn sm right" onclick={() => act(r, 'dismiss')}>Dismiss</button>
            {/if}
          </div>
        </div>
      {/each}
    {:else}<div class="card empty"><div class="big">✦</div>All clear — no recommendations right now.</div>{/if}
  </div>

  <form class="card" style="align-self:start" onsubmit={ask}>
    <h3>Ask the advisor</h3>
    <p class="sub">Answers from your local usage, quota and routing data. Nothing leaves this machine unless a provider model is configured for it.</p>
    <div class="field" style="margin-top:12px"><label for="adv-q">Question</label>
      <textarea id="adv-q" rows="3" placeholder="Why are Gemini requests failing? How do I cut cost?"
        bind:value={question}></textarea></div>
    <button class="btn primary" style="width:100%;padding:13px" type="submit" disabled={asking}>
      {asking ? 'Thinking…' : 'Ask'}</button>
    {#if answer}
      <div class="msg assistant" style="max-width:100%;margin-top:12px" role="status">
        <div class="who">Advisor</div>{answer}</div>
    {/if}
    <div class="row" style="margin-top:10px;gap:6px">
      {#each ['Cut my cost', 'Fix rate limits', 'Fastest setup?'] as q}
        <button type="button" class="btn sm" onclick={() => (question = q)}>{q}</button>
      {/each}
    </div>
  </form>
</div>
<style>@media(max-width:1000px){#adv-grid{grid-template-columns:1fr !important}}</style>
