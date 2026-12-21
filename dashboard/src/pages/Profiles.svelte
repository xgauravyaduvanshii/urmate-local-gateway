<script>
  import { onMount } from 'svelte';
  import { loadEndpoint, asList, mutate } from '../lib/api.js';
  import { demoProfiles } from '../lib/demo-extra.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();
  let profiles = $state([]), demo = $state(true), loading = $state(true);
  let drawer = $state(null);
  const EFFORTS = ['low', 'medium', 'high', 'max'];
  onMount(async () => {
    const r = await loadEndpoint('/api/profiles', demoProfiles);
    profiles = asList(r.data, 'profiles'); demo = r.demo || data.demo; loading = false;
  });
  async function activate(p) {
    const r = await mutate(`/api/profiles/${encodeURIComponent(p.id)}/activate`, 'POST', {});
    profiles = profiles.map((x) => ({ ...x, active: x.id === p.id }));
    toast(`Profile "${p.name}" active${r.demo ? ' (demo)' : ''}`);
  }
  async function duplicate(p) {
    const copy = structuredClone(p);
    copy.id = `${p.id}-copy`; copy.name = `${p.name} copy`; copy.active = false;
    const r = await mutate('/api/profiles', 'POST', copy);
    profiles = [...profiles, copy];
    toast(`Duplicated as "${copy.name}"${r.demo ? ' (demo)' : ''}`);
  }
  async function remove(p) {
    if (p.active) return toast('Activate another profile before deleting this one', true);
    if (!confirm(`Delete profile "${p.name}"?`)) return;
    await mutate(`/api/profiles/${encodeURIComponent(p.id)}`, 'DELETE');
    profiles = profiles.filter((x) => x.id !== p.id); toast('Profile deleted');
  }
  async function save() {
    const f = drawer.form;
    f.name = f.name.trim();
    f.rules = f.rules.filter((r) => r.match.trim() && r.target.trim());
    f.fallback = f.fallbackText.split(/[,\n]/).map((s) => s.trim()).filter(Boolean);
    if (!f.name || !f.rules.length) return toast('Name and at least one rule are required', true);
    const { fallbackText, ...body } = f;
    const r = drawer.mode === 'edit'
      ? await mutate(`/api/profiles/${encodeURIComponent(f.id)}`, 'PUT', body)
      : await mutate('/api/profiles', 'POST', body);
    if (drawer.mode === 'edit') profiles = profiles.map((x) => (x.id === f.id ? { ...x, ...body } : x));
    else profiles = [...profiles, { ...body, id: f.name.toLowerCase().replace(/[^a-z0-9]+/g, '-'), active: false }];
    toast(`Profile ${drawer.mode === 'edit' ? 'updated' : 'created'}${r.demo ? ' (demo)' : ''}`);
    drawer = null;
  }
  const openNew = () => (drawer = { mode: 'add', form: { name: '', active: false,
    rules: [{ match: 'everything', target: data.models[0]?.id || '', effort: 'medium' }], fallbackText: '' } });
  const openEdit = (p) => (drawer = { mode: 'edit',
    form: { ...structuredClone(p), fallbackText: (p.fallback || []).join(', ') } });
</script>

<div class="row" style="margin-bottom:16px">
  <span class="pill pink">{profiles.length} profiles</span>
  <DemoPill {demo} endpoint="/api/profiles"/>
  <span class="muted small">One active profile decides where every request goes.</span>
  <button class="btn primary right" onclick={openNew}>+ New Profile</button>
</div>

{#if loading}<div class="card empty">Loading…</div>
{:else}
  <div class="grid g2">
    {#each profiles as p (p.id)}
      <div class="card" style="padding:20px;{p.active ? 'border-color:rgba(255,77,141,.55)' : ''}">
        <div class="row">
          <span class="avatar" style="border-radius:12px" aria-hidden="true">⇶</span>
          <div><b style="font-size:17px">{p.name}</b><div class="muted small mono">{p.id}</div></div>
          {#if p.active}<span class="pill right">● Active</span>
          {:else}<button class="btn sm primary right" onclick={() => activate(p)}>Activate</button>{/if}
        </div>
        <div class="table-wrap" style="margin-top:12px"><table>
          <thead><tr><th>When</th><th>Route to</th><th>Effort</th></tr></thead>
          <tbody>{#each p.rules as r}
            <tr><td class="small">{r.match}</td><td><code class="small">{r.target}</code></td>
              <td><span class="pill grey">{r.effort || 'medium'}</span></td></tr>
          {/each}</tbody></table></div>
        {#if p.fallback?.length}
          <p class="muted small" style="margin-top:10px">Fallback chain: {#each p.fallback as f, i}<code>{f}</code>{i < p.fallback.length - 1 ? ' → ' : ''}{/each}</p>
        {/if}
        <div class="row" style="margin-top:14px;border-top:1px solid rgba(255,255,255,.06);padding-top:14px">
          <button class="btn sm" onclick={() => openEdit(p)}>Edit</button>
          <button class="btn sm" onclick={() => duplicate(p)}>Duplicate</button>
          <button class="btn sm danger right" disabled={p.active} onclick={() => remove(p)}>Delete</button>
        </div>
      </div>
    {/each}
  </div>
{/if}

{#if drawer}
  <div class="drawer-wrap" role="presentation" onclick={(e) => e.target === e.currentTarget && (drawer = null)}>
    <div class="drawer" role="dialog" aria-modal="true" aria-label="{drawer.mode === 'edit' ? 'Edit' : 'New'} routing profile">
      <div class="row"><h3 style="margin:0;font-size:20px">{drawer.mode === 'edit' ? 'Edit Profile' : 'New Profile'}</h3>
        <button class="iconbtn right" aria-label="Close" onclick={() => (drawer = null)}>✕</button></div>
      <div style="margin-top:20px">
        <div class="field"><label for="pf-name">Name</label><input id="pf-name" bind:value={drawer.form.name} placeholder="Cheap & local first"/></div>
        <div class="small muted" style="margin-bottom:6px">Rules (first match wins)</div>
        {#each drawer.form.rules as r, i}
          <div style="border:1px solid var(--border);border-radius:14px;padding:12px;margin-bottom:10px">
            <div class="field" style="margin-bottom:8px"><label for="pf-m{i}">When</label>
              <input id="pf-m{i}" bind:value={r.match} placeholder="prompt &lt; 500 tokens / model: combo/* / everything"/></div>
            <div class="row" style="flex-wrap:nowrap">
              <input aria-label="Rule {i + 1} target" bind:value={r.target} placeholder="provider/model or combo/name"/>
              <select aria-label="Rule {i + 1} effort" style="width:120px;flex:none" bind:value={r.effort}>
                {#each EFFORTS as e}<option value={e}>{e}</option>{/each}</select>
              <button class="iconbtn" aria-label="Remove rule {i + 1}"
                onclick={() => { drawer.form.rules.splice(i, 1); drawer = drawer; }}>✕</button>
            </div>
          </div>
        {/each}
        <button class="btn sm" onclick={() => { drawer.form.rules.push({ match: '', target: '', effort: 'medium' }); drawer = drawer; }}>+ Add rule</button>
        <div class="field" style="margin-top:16px"><label for="pf-fb">Fallback chain (comma separated)</label>
          <input id="pf-fb" bind:value={drawer.form.fallbackText} placeholder="combo/fast, ollama/llama3.1"/></div>
        <button class="btn primary" style="width:100%;padding:14px;margin-top:8px" onclick={save}>
          {drawer.mode === 'edit' ? 'Save changes' : 'Create profile'}</button>
        <button class="btn" style="width:100%;margin-top:10px" onclick={() => (drawer = null)}>Cancel</button>
      </div>
    </div>
  </div>
{/if}
