<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList } from '../lib/api.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();
  let items = $state([]), demo = $state(true), raw = $state(null), q = $state('');
  onMount(async () => {
    const r = await loadEndpoint('/api/remote-workspace', { items: [{ id: 'demo-1', name: 'Demo entry', status: 'ready' }] });
    raw = r.data; demo = r.demo || data.demo;
    items = asList(r.data, 'items', 'data', 'results');
    if (!items.length && r.data && typeof r.data === 'object') items = Object.entries(r.data).map(([k, v]) => ({ id: k, name: k, status: typeof v === 'object' ? JSON.stringify(v).slice(0, 80) : String(v) }));
  });
  const shown = $derived(items.filter(i => JSON.stringify(i).toLowerCase().includes(q.toLowerCase())));
</script>
<div class="row" style="margin-bottom:16px"><DemoPill {demo} endpoint="/api/remote-workspace"/>
<input class="input" placeholder="Search…" bind:value={q} aria-label="Search" style="max-width:280px;margin-left:auto"/></div>
<div class="card"><h3>RemoteWorkspace</h3><p class="sub">Remote workspace identity and executor grants</p>
{#if !shown.length}<div class="empty">No entries yet.</div>{:else}
<div class="table-wrap"><table><thead><tr><th>ID</th><th>Name</th><th>Status / detail</th></tr></thead><tbody>
{#each shown as i}<tr><td class="mono">{i.id || i.name || '—'}</td><td>{i.name || i.model || i.provider || '—'}</td><td class="muted">{i.status || i.detail || i.description || ''}</td></tr>{/each}
</tbody></table></div>{/if}
<details style="margin-top:14px"><summary class="muted small">Raw API response</summary><pre class="mono small" style="white-space:pre-wrap">{JSON.stringify(raw, null, 2)}</pre></details></div>
