<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, mutate } from '../lib/api.js';
  import { demoSubagents } from '../lib/demo-extra.js';
  import { fmtCompact, fmtRelative } from '../lib/i18n.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();
  let agents = $state([]), demo = $state(true), loading = $state(true);
  let form = $state({ name: '', model: '', task: '', parentId: '' });
  onMount(async () => {
    // No dedicated route in the contract yet: try /api/subagents, then sessions.
    let r = await loadEndpoint('/api/subagents', demoSubagents);
    if (r.demo) {
      const s = await loadEndpoint('/api/sessions?kind=subagent', demoSubagents);
      if (!s.demo) r = s;
    }
    agents = asList(r.data, 'subagents', 'agents', 'sessions');
    demo = r.demo || data.demo; loading = false;
    form.model = data.models.find((m) => m.enabled !== false)?.id || '';
  });
  const roots = $derived(agents.filter((a) => !a.parentId || !agents.some((x) => x.id === a.parentId)));
  const childrenOf = (id) => agents.filter((a) => a.parentId === id);
  const pillFor = (s) => s === 'running' ? '' : s === 'error' || s === 'failed' ? 'pink' : s === 'queued' ? 'amber' : 'grey';
  async function spawn(e) {
    e.preventDefault();
    if (!form.name.trim() || !form.task.trim()) return toast('Name and task are required', true);
    const body = { ...form, name: form.name.trim(), task: form.task.trim(), parentId: form.parentId || null };
    const r = await mutate('/api/subagents', 'POST', body);
    agents = [...agents, r.data?.id ? r.data : {
      id: `agt_${Math.random().toString(16).slice(2, 8)}`, ...body,
      status: 'queued', totalTokens: 0, startedAt: new Date().toISOString() }];
    toast(`Subagent "${body.name}" queued${r.demo ? ' (demo)' : ''}`);
    form = { ...form, name: '', task: '' };
  }
  async function stop(a) {
    const r = await mutate(`/api/subagents/${encodeURIComponent(a.id)}/stop`, 'POST', {});
    a.status = 'stopped'; agents = agents;
    toast(`${a.name} stopped${r.demo ? ' (demo)' : ''}`);
  }
</script>

{#snippet node(a)}
  <li>
    <div class="row" style="border:1px solid var(--border);border-radius:16px;padding:13px 16px;background:rgba(0,0,0,.25)">
      <span class="avatar" style="width:36px;height:36px;font-size:14px;border-radius:11px" aria-hidden="true">✦</span>
      <div style="min-width:0"><b>{a.name}</b> <span class="pill {pillFor(a.status)}">{a.status}</span>
        <div class="muted small" style="overflow:hidden;text-overflow:ellipsis">{a.task}</div>
        <div class="muted small mono">{a.model} · {fmtCompact(a.totalTokens)} tokens · {fmtRelative(a.startedAt)}</div></div>
      {#if a.status === 'running' || a.status === 'queued'}
        <button class="btn sm danger right" onclick={() => stop(a)}>Stop</button>{/if}
    </div>
    {#if childrenOf(a.id).length}
      <ul class="tree">{#each childrenOf(a.id) as c (c.id)}{@render node(c)}{/each}</ul>
    {/if}
  </li>
{/snippet}

<div class="row" style="margin-bottom:12px">
  <span class="pill pink">{agents.filter(a => a.status === 'running').length} running</span>
  <span class="muted small">{agents.length} subagents in this workspace</span>
  <DemoPill {demo} endpoint="/api/subagents"/>
</div>

<div class="grid" style="grid-template-columns:2fr 1fr" id="sub-grid">
  <div class="card">
    <h3>Agent tree</h3><p class="sub">Parent orchestrators and the subagents they spawned</p>
    {#if loading}<div class="empty">Loading…</div>
    {:else if roots.length}
      <ul class="tree root" style="margin-top:10px">{#each roots as a (a.id)}{@render node(a)}{/each}</ul>
    {:else}<div class="empty"><div class="big">✦</div>No subagents yet. Spawn one →</div>{/if}
  </div>
  <form class="card" style="align-self:start" onsubmit={spawn}>
    <h3>Spawn subagent</h3><p class="sub">Runs against your gateway like any client.</p>
    <div style="margin-top:12px">
      <div class="field"><label for="sa-name">Name</label><input id="sa-name" placeholder="researcher" bind:value={form.name}/></div>
      <div class="field"><label for="sa-model">Model</label>
        <select id="sa-model" bind:value={form.model}>
          {#each data.models.filter(m => m.enabled !== false) as m}<option value={m.id}>{m.id}</option>{/each}
        </select></div>
      <div class="field"><label for="sa-parent">Parent (optional)</label>
        <select id="sa-parent" bind:value={form.parentId}>
          <option value="">— root —</option>
          {#each agents as a}<option value={a.id}>{a.name}</option>{/each}
        </select></div>
      <div class="field"><label for="sa-task">Task</label>
        <textarea id="sa-task" rows="3" placeholder="What should it do?" bind:value={form.task}></textarea></div>
      <button class="btn primary" style="width:100%;padding:13px" type="submit">Spawn subagent</button>
      <p class="muted small" style="margin-top:12px">Subagents inherit gateway keys and routing profiles; stop them any time from the tree.</p>
    </div>
  </form>
</div>
<style>@media(max-width:1000px){#sub-grid{grid-template-columns:1fr !important}}</style>
