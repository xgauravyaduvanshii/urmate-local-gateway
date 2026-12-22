<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, mutate } from '../lib/api.js';
  import { demoCompatibility } from '../lib/demo-extra.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast, go } = $props();
  let compat = $state(null), demo = $state(true), loading = $state(true), checking = $state(false);
  let checkedAt = $state('');
  onMount(async () => {
    const r = await loadEndpoint('/api/compatibility', demoCompatibility);
    compat = r.data; demo = r.demo || data.demo; loading = false;
  });
  const badge = (v) => v === 'full' ? ['● Full', ''] : v === 'translated' ? ['◐ Translated', 'amber']
    : v === 'partial' ? ['◔ Partial', 'amber'] : ['○ No', 'grey'];
  async function runChecks() {
    checking = true;
    const r = await mutate('/api/compatibility/check', 'POST', {});
    if (r.data?.clients) compat = r.data;
    await new Promise((res) => setTimeout(res, r.demo ? 700 : 0));
    checkedAt = new Date().toLocaleTimeString();
    toast(`Compatibility checks ${r.demo ? 'simulated (demo)' : 'complete'} — ${compat.clients.length} clients × ${compat.formats.length} formats`);
    checking = false;
  }
</script>

<div class="row" style="margin-bottom:12px">
  <DemoPill {demo} endpoint="/api/compatibility"/>
  {#if checkedAt}<span class="muted small">Last checked {checkedAt}</span>{/if}
  <button class="btn primary right" disabled={checking} onclick={runChecks}>
    {checking ? 'Checking…' : '▶ Run checks'}</button>
</div>

{#if loading || !compat}<div class="card empty">Loading…</div>
{:else}
  <div class="card" style="margin-bottom:12px">
    <h3>Client × format matrix</h3>
    <p class="sub">“Translated” means the gateway converts the request/response shape for you — same models, any SDK.</p>
    <div class="table-wrap" style="margin-top:10px">
      <table class="matrix">
        <thead><tr><th>Client</th>{#each compat.formats as f}<th><code>{f}</code></th>{/each}<th>Notes</th></tr></thead>
        <tbody>{#each compat.clients as c}
          <tr>
            <td><b>{c.name}</b><div class="muted small mono">{c.id}</div></td>
            {#each compat.formats as f}
              <td><span class="pill {badge(c.support?.[f])[1]}">{badge(c.support?.[f])[0]}</span></td>
            {/each}
            <td class="muted small" style="text-align:left">{c.notes || ''}</td>
          </tr>
        {/each}</tbody>
      </table>
    </div>
    <div class="row small muted" style="margin-top:10px;gap:16px">
      <span><span class="pill">● Full</span> native</span>
      <span><span class="pill amber">◐ Translated</span> gateway converts</span>
      <span><span class="pill amber">◔ Partial</span> most features</span>
      <span><span class="pill grey">○ No</span> unsupported</span>
    </div>
  </div>

  <div class="grid g2">
    <div class="card">
      <h3>Known quirks</h3><p class="sub">Translation behaviour worth knowing</p>
      <ul style="margin:14px 0 0;padding-left:20px">
        {#each compat.quirks || [] as q}<li style="padding:6px 0" class="muted">{q}</li>{/each}
      </ul>
    </div>
    <div class="card">
      <h3>Your providers</h3><p class="sub">Adapters currently connected</p>
      <div style="margin-top:12px">
        {#each data.providers as p}
          <div class="row" style="padding:10px 0;border-bottom:1px solid rgba(255,255,255,.05)">
            <span class="avatar" style="width:32px;height:32px;font-size:13px;border-radius:10px">{p.name[0]}</span>
            <b class="small">{p.name}</b><code class="muted small">{p.adapter}</code>
            <span class="pill {p.enabled ? '' : 'amber'} right">{p.enabled ? '● Ready' : '● Paused'}</span>
          </div>
        {/each}
      </div>
      <button class="btn sm" style="margin-top:10px" onclick={() => go('bridges')}>Get connection snippets →</button>
    </div>
  </div>
{/if}
