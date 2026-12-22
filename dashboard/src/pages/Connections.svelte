<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, mutate, copyText } from '../lib/api.js';
  import { demoConnections, demoIntegrations } from '../lib/demo-extra.js';
  import { fmtNum, fmtCompact, fmtRelative } from '../lib/i18n.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast, go } = $props();
  let tab = $state('connections'), connections = $state([]), integrations = $state([]);
  let demo = $state(true), loading = $state(true), query = $state('');
  const origin = location.origin.startsWith('http') ? location.origin : 'http://127.0.0.1:20200';
  onMount(async () => {
    const [c, i] = await Promise.all([
      loadEndpoint('/api/connections', demoConnections),
      loadEndpoint('/api/integrations', demoIntegrations)
    ]);
    connections = asList(c.data, 'connections', 'clients');
    integrations = asList(i.data, 'integrations');
    demo = c.demo || data.demo; loading = false;
  });
  const filtered = $derived(connections.filter((c) =>
    !query || `${c.name} ${c.id} ${c.format}`.toLowerCase().includes(query.toLowerCase())));
  async function toggleIntegration(it) {
    const r = await mutate(`/api/integrations/${encodeURIComponent(it.id)}`, 'PUT', { enabled: !it.enabled });
    it.enabled = !it.enabled; integrations = integrations;
    toast(`${it.name} ${it.enabled ? 'enabled' : 'disabled'}${r.demo ? ' (demo)' : ''}`);
  }
  async function toggleBlock(c) {
    const r = await mutate(`/api/connections/${encodeURIComponent(c.id)}`, 'PUT', { blocked: !c.blocked });
    c.blocked = !c.blocked; connections = connections;
    toast(`${c.name} ${c.blocked ? 'blocked' : 'unblocked'}${r.demo ? ' (demo)' : ''}`);
  }
  const snippet = (c) => c.format === 'anthropic'
    ? `ANTHROPIC_BASE_URL=${origin}\nANTHROPIC_API_KEY=<gateway key>`
    : `OPENAI_BASE_URL=${origin}/v1\nOPENAI_API_KEY=<gateway key>`;
</script>

<div class="row" style="margin-bottom:12px">
  <div class="tabs" role="tablist" aria-label="Connections or integrations">
    <button role="tab" aria-selected={tab === 'connections'} class={tab === 'connections' ? 'active' : ''}
      onclick={() => (tab = 'connections')}>Connections {connections.length}</button>
    <button role="tab" aria-selected={tab === 'integrations'} class={tab === 'integrations' ? 'active' : ''}
      onclick={() => (tab = 'integrations')}>Integrations {integrations.length}</button>
  </div>
  <DemoPill {demo} endpoint={tab === 'connections' ? '/api/connections' : '/api/integrations'}/>
  {#if tab === 'connections'}
    <div class="search right" style="width:260px"><input placeholder="Search connections…" bind:value={query} aria-label="Search connections"/></div>
  {/if}
</div>

{#if loading}<div class="card empty">Loading…</div>
{:else if tab === 'connections'}
  {#if filtered.length}
    <div class="grid g2">
      {#each filtered as c (c.id)}
        <div class="card" style="padding:20px">
          <div class="row">
            <span class="avatar" style="border-radius:12px" aria-hidden="true">{(c.name || '?')[0]}</span>
            <div><b>{c.name}</b><div class="muted small mono">{c.id} · {c.kind} · {c.format}</div></div>
            <span class="pill {c.blocked ? 'pink' : c.status === 'connected' ? '' : 'grey'} right">
              {c.blocked ? '⦸ Blocked' : c.status === 'connected' ? '● Connected' : '○ Idle'}</span>
          </div>
          <div class="row small muted" style="margin-top:10px">
            <span>{fmtNum(c.requests)} requests</span><span>{fmtCompact(c.totalTokens)} tokens</span>
            <span>{fmtNum(c.errors || 0)} errors</span><span class="right">last seen {fmtRelative(c.lastSeen)}</span>
          </div>
          <div class="urlbox" style="margin-top:12px"><code>{snippet(c).split('\n')[0]}</code>
            <button class="iconbtn right" aria-label="Copy config for {c.name}"
              onclick={async () => toast(await copyText(snippet(c)) ? 'Config copied' : 'Copy failed')}>⧉</button></div>
          <div class="row" style="margin-top:10px">
            <button class="btn sm" onclick={() => go('clients')}>Client detail →</button>
            <button class="btn sm {c.blocked ? '' : 'danger'} right" onclick={() => toggleBlock(c)}>
              {c.blocked ? 'Unblock' : 'Block'}</button>
          </div>
        </div>
      {/each}
    </div>
  {:else}<div class="card empty"><div class="big">⇄</div>No client has connected yet. Point a tool at <code>{origin}/v1</code> — see Bridges.</div>{/if}
{:else}
  <div class="grid g2">
    {#each integrations as it (it.id)}
      <div class="card" style="padding:20px">
        <div class="row">
          <span class="avatar" style="border-radius:12px" aria-hidden="true">⬡</span>
          <div><b>{it.name}</b><div class="muted small">{it.category}</div></div>
          <button class="toggle {it.enabled ? 'on' : ''} right" role="switch" aria-checked={it.enabled}
            aria-label="Toggle {it.name}" onclick={() => toggleIntegration(it)}></button>
        </div>
        <p class="muted" style="margin:12px 0">{it.description}</p>
        {#if it.docs}
          <div class="urlbox"><code>{it.docs}</code>
            <button class="iconbtn right" aria-label="Copy setup for {it.name}"
              onclick={async () => toast(await copyText(it.docs) ? 'Setup copied' : 'Copy failed')}>⧉</button></div>
        {/if}
        <span class="pill {it.enabled ? '' : 'grey'}" style="margin-top:12px">{it.enabled ? '● Enabled' : '○ Disabled'}</span>
      </div>
    {/each}
  </div>
{/if}
