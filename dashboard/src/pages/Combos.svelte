<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, mutate, copyText } from '../lib/api.js';
  import { demoCombos } from '../lib/demo-extra.js';
  import { fmtNum } from '../lib/i18n.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();
  let combos = $state([]), demo = $state(true), loading = $state(true);
  let drawer = $state(null), busy = $state('');
  const STRATEGIES = [
    ['fallback', 'Fallback — try in priority order'],
    ['round-robin', 'Round-robin — rotate members'],
    ['weighted', 'Weighted — split by weight'],
    ['least-latency', 'Least latency — fastest member first']
  ];
  onMount(async () => {
    const r = await loadEndpoint('/api/combos', demoCombos);
    combos = asList(r.data, 'combos'); demo = r.demo || data.demo; loading = false;
  });
  const blank = () => ({ name: '', strategy: 'fallback', enabled: true,
    members: [{ model: data.models[0]?.id || '', weight: 1, priority: 1 }] });
  function openEdit(c) { drawer = { mode: 'edit', form: structuredClone(c) }; }
  async function save() {
    const f = drawer.form;
    f.name = f.name.trim().toLowerCase().replace(/[^a-z0-9-_]+/g, '-');
    f.members = f.members.filter((m) => m.model).map((m, i) => ({ ...m, weight: Number(m.weight) || 1, priority: i + 1 }));
    if (!f.name || !f.members.length) return toast('Name and at least one member model are required', true);
    busy = 'save';
    const r = drawer.mode === 'edit'
      ? await mutate(`/api/combos/${encodeURIComponent(f.id)}`, 'PUT', f)
      : await mutate('/api/combos', 'POST', f);
    if (r.demo) {
      if (drawer.mode === 'edit') combos = combos.map((c) => (c.id === f.id ? { ...c, ...f } : c));
      else combos = [...combos, { ...f, id: f.name, requests: 0 }];
      toast(`Combo ${drawer.mode === 'edit' ? 'updated' : 'created'} (demo)`);
    } else toast(`Combo ${drawer.mode === 'edit' ? 'updated' : 'created'}`);
    drawer = null; busy = '';
  }
  async function toggle(c) {
    const r = await mutate(`/api/combos/${encodeURIComponent(c.id)}`, 'PUT', { enabled: !c.enabled });
    c.enabled = !c.enabled; combos = combos;
    toast(`combo/${c.name} ${c.enabled ? 'enabled' : 'paused'}${r.demo ? ' (demo)' : ''}`);
  }
  async function remove(c) {
    if (!confirm(`Delete combo "${c.name}"? Clients calling combo/${c.name} will fail.`)) return;
    await mutate(`/api/combos/${encodeURIComponent(c.id)}`, 'DELETE');
    combos = combos.filter((x) => x.id !== c.id); toast('Combo deleted');
  }
  async function test(c) {
    busy = c.id;
    const r = await mutate(`/api/combos/${encodeURIComponent(c.id)}/test`, 'POST', {});
    await new Promise((res) => setTimeout(res, r.demo ? 500 : 0));
    toast(r.demo
      ? `combo/${c.name}: would route to ${c.members[0]?.model} first (demo)`
      : `combo/${c.name}: ${r.data?.model || 'OK'}${r.data?.latencyMs != null ? ` · ${r.data.latencyMs}ms` : ''}`);
    busy = '';
  }
  const move = (i, d) => {
    const m = drawer.form.members, j = i + d;
    if (j < 0 || j >= m.length) return;
    [m[i], m[j]] = [m[j], m[i]]; drawer = drawer;
  };
</script>

<div class="row" style="margin-bottom:12px">
  <span class="pill pink">{combos.length} combos</span>
  <DemoPill {demo} endpoint="/api/combos"/>
  <span class="muted small">Call a combo as <code>"model": "combo/name"</code> — members fail over automatically.</span>
  <button class="btn primary right" onclick={() => (drawer = { mode: 'add', form: blank() })}>+ New Combo</button>
</div>

{#if loading}<div class="card empty">Loading combos…</div>
{:else if combos.length}
  <div class="grid g2">
    {#each combos as c (c.id)}
      <div class="card" style="padding:20px">
        <div class="row">
          <span class="avatar" style="border-radius:12px" aria-hidden="true">⧉</span>
          <div><b style="font-size:17px">combo/{c.name}</b>
            <div class="muted small">{STRATEGIES.find((s) => s[0] === c.strategy)?.[1] || c.strategy}</div></div>
          <span class="pill {c.enabled ? '' : 'amber'} right">{c.enabled ? '● Active' : '● Paused'}</span>
          <button class="toggle {c.enabled ? 'on' : ''}" role="switch" aria-checked={c.enabled}
            aria-label="Toggle combo {c.name}" onclick={() => toggle(c)}></button>
        </div>
        <ol style="margin:16px 0 0;padding-left:20px">
          {#each c.members as m}
            <li style="padding:5px 0"><code class="small">{m.model}</code>
              <span class="muted small">· weight {m.weight} · priority {m.priority}</span></li>
          {/each}
        </ol>
        <div class="row" style="margin-top:10px;border-top:1px solid rgba(255,255,255,.06);padding-top:14px">
          <span class="muted small">{fmtNum(c.requests || 0)} requests routed</span>
          <span class="right row" style="gap:6px">
            <button class="btn sm" onclick={async () => toast(await copyText(`combo/${c.name}`) ? 'Combo ID copied' : 'Copy failed')}>⧉ Copy ID</button>
            <button class="btn sm" disabled={busy === c.id} onclick={() => test(c)}>{busy === c.id ? 'Testing…' : 'Test route'}</button>
            <button class="btn sm" onclick={() => openEdit(c)}>Edit</button>
            <button class="btn sm danger" onclick={() => remove(c)}>Delete</button>
          </span>
        </div>
      </div>
    {/each}
  </div>
{:else}
  <div class="card empty"><div class="big">⧉</div>No combos yet. A combo is one model name backed by several providers.<br/>
    <button class="btn primary sm" style="margin-top:12px" onclick={() => (drawer = { mode: 'add', form: blank() })}>+ Create combo</button></div>
{/if}

{#if drawer}
  <div class="drawer-wrap" role="presentation" onclick={(e) => e.target === e.currentTarget && (drawer = null)}>
    <div class="drawer" role="dialog" aria-modal="true" aria-label="{drawer.mode === 'edit' ? 'Edit' : 'New'} combo">
      <div class="row"><h3 style="margin:0;font-size:20px">{drawer.mode === 'edit' ? 'Edit Combo' : 'New Combo'}</h3>
        <button class="iconbtn right" aria-label="Close" onclick={() => (drawer = null)}>✕</button></div>
      <div style="margin-top:20px">
        <div class="field"><label for="cn">Name (called as combo/&lt;name&gt;)</label>
          <input id="cn" placeholder="fast" bind:value={drawer.form.name}/></div>
        <div class="field"><label for="cs">Strategy</label>
          <select id="cs" bind:value={drawer.form.strategy}>
            {#each STRATEGIES as [id, label]}<option value={id}>{label}</option>{/each}</select></div>
        <div class="small muted" style="margin-bottom:6px">Members (in priority order)</div>
        {#each drawer.form.members as m, i}
          <div class="row" style="margin-bottom:8px;flex-wrap:nowrap">
            <select aria-label="Member {i + 1} model" bind:value={m.model}>
              {#each data.models as mod}<option value={mod.id}>{mod.id}</option>{/each}
            </select>
            <input aria-label="Member {i + 1} weight" type="number" min="1" max="100" style="width:76px;flex:none" bind:value={m.weight}/>
            <button class="iconbtn" aria-label="Move member {i + 1} up" onclick={() => move(i, -1)}>↑</button>
            <button class="iconbtn" aria-label="Move member {i + 1} down" onclick={() => move(i, 1)}>↓</button>
            <button class="iconbtn" aria-label="Remove member {i + 1}"
              onclick={() => { drawer.form.members.splice(i, 1); drawer = drawer; }}>✕</button>
          </div>
        {/each}
        <button class="btn sm" onclick={() => { drawer.form.members.push({ model: data.models[0]?.id || '', weight: 1, priority: drawer.form.members.length + 1 }); drawer = drawer; }}>
          + Add member</button>
        <div class="switch-row" style="margin-top:10px"><div><b>Enabled</b><div class="muted small">Route traffic immediately</div></div>
          <button class="toggle {drawer.form.enabled ? 'on' : ''} right" role="switch" aria-checked={drawer.form.enabled}
            aria-label="Enabled" onclick={() => (drawer.form.enabled = !drawer.form.enabled)}></button></div>
        <button class="btn primary" style="width:100%;padding:14px;margin-top:12px" disabled={busy === 'save'} onclick={save}>
          {busy === 'save' ? 'Saving…' : drawer.mode === 'edit' ? 'Save changes' : 'Create combo'}</button>
        <button class="btn" style="width:100%;margin-top:10px" onclick={() => (drawer = null)}>Cancel</button>
      </div>
    </div>
  </div>
{/if}
