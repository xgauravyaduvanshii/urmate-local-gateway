<script>
  import { api, copyText, mutate } from '../lib/api.js';
  import { fmtMoney } from '../lib/i18n.js';
  let { data, toast, refresh, go } = $props();
  let query = $state(''), onlyEnabled = $state(false), showHidden = $state(false), sort = $state('picker');
  const EFFORTS = ['low', 'medium', 'high', 'max'];
  const defaultModel = $derived(data.settings?.defaultModel || data.settings?.settings?.defaultModel || '');

  // Picker preferences (order / visibility / effort) persist locally and sync
  // to /api/models/:id when the gateway supports it.
  const PREF_KEY = 'ulg-model-prefs';
  let prefs = $state((() => {
    try { return JSON.parse(localStorage.getItem(PREF_KEY) || '{}'); } catch { return {}; }
  })());
  const prefOf = (m) => prefs[m.id] || {};
  const orderOf = (m, i) => prefOf(m).order ?? m.pickerOrder ?? i;
  const visibleOf = (m) => prefOf(m).visible ?? m.visible ?? true;
  const effortOf = (m) => prefOf(m).effort || m.effort || 'medium';

  const rows = $derived.by(() => {
    let list = data.models.map((m, i) => ({ ...m, _order: orderOf(m, i), _visible: visibleOf(m), _effort: effortOf(m) }));
    list = list.filter((m) =>
      (!onlyEnabled || m.enabled !== false) &&
      (showHidden || m._visible) &&
      (!query || m.id.toLowerCase().includes(query.toLowerCase())));
    if (sort === 'picker') list.sort((a, b) => a._order - b._order);
    else if (sort === 'name') list.sort((a, b) => a.id.localeCompare(b.id));
    else if (sort === 'provider') list.sort((a, b) => (a.providerName || '').localeCompare(b.providerName || '') || a.id.localeCompare(b.id));
    return list;
  });
  const hiddenCount = $derived(data.models.filter((m) => !visibleOf(m)).length);

  async function savePref(m, patch, label) {
    prefs = { ...prefs, [m.id]: { ...prefOf(m), ...patch } };
    try { localStorage.setItem(PREF_KEY, JSON.stringify(prefs)); } catch { /* noop */ }
    const r = await mutate(`/api/models/${encodeURIComponent(m.id)}`, 'PUT', patch);
    toast(`${label}${r.demo && !data.demo ? ' (saved locally)' : data.demo ? ' (demo)' : ''}`);
  }
  function move(m, dir) {
    const ordered = [...rows].sort((a, b) => a._order - b._order);
    const i = ordered.findIndex((x) => x.id === m.id), j = i + dir;
    if (j < 0 || j >= ordered.length) return;
    const other = ordered[j];
    const next = { ...prefs };
    ordered.forEach((x, k) => { next[x.id] = { ...prefOf(x), order: k }; });
    next[m.id] = { ...next[m.id], order: j };
    next[other.id] = { ...next[other.id], order: i };
    prefs = next;
    try { localStorage.setItem(PREF_KEY, JSON.stringify(prefs)); } catch { /* noop */ }
    mutate('/api/models/order', 'PUT', { order: ordered.map((x) => x.id) });
    toast(`${m.id} moved ${dir < 0 ? 'up' : 'down'} in the picker`);
  }
  async function setDefault(m) {
    try {
      if (data.demo) { data.settings.defaultModel = m.id; data.settings.settings.defaultModel = m.id; }
      else { await api.saveSettings({ defaultModel: m.id }); await refresh(); }
      toast(`Default model: ${m.id}`);
    } catch (e) { toast(e.message, true); }
  }
</script>

<div class="row" style="margin-bottom:16px">
  <span class="pill pink">{rows.length} models</span>
  {#if defaultModel}<span class="muted small">Default: <code>{defaultModel}</code></span>{/if}
  {#if hiddenCount}<span class="pill amber">{hiddenCount} hidden from picker</span>{/if}
  <div class="search right" style="width:260px"><input placeholder="Search models…" bind:value={query} aria-label="Search models"/></div>
  <select style="width:auto" bind:value={sort} aria-label="Sort models">
    <option value="picker">Picker order</option><option value="name">Name</option><option value="provider">Provider</option>
  </select>
  <label class="row" style="margin:0;gap:8px"><input type="checkbox" bind:checked={onlyEnabled}/> Enabled only</label>
  <label class="row" style="margin:0;gap:8px"><input type="checkbox" bind:checked={showHidden}/> Show hidden</label>
</div>

<div class="card" style="padding:8px 14px">
  {#if rows.length}
    <div class="table-wrap"><table>
      <thead><tr><th>Picker</th><th>Model ID (use in API calls)</th><th>Provider</th><th>Adapter</th>
        <th>Effort</th><th>Visible</th><th>Status</th><th></th></tr></thead>
      <tbody>{#each rows as m (m.id)}
        <tr style="opacity:{m._visible ? 1 : .5}">
          <td style="white-space:nowrap">
            <button class="iconbtn" aria-label="Move {m.id} up in picker" onclick={() => move(m, -1)}>↑</button>
            <button class="iconbtn" aria-label="Move {m.id} down in picker" onclick={() => move(m, 1)}>↓</button>
          </td>
          <td><code>{m.id}</code> {#if m.id === defaultModel}<span class="pill pink">DEFAULT</span>{/if}
            {#if m.contextTokens}<div class="muted small">{Math.round(m.contextTokens / 1000)}k context{m.inputPer1M != null ? ` · ${fmtMoney(m.inputPer1M)}/1M in` : ''}</div>{/if}</td>
          <td>{m.providerName || m.providerId}</td><td class="muted">{m.adapter}</td>
          <td><select style="width:auto;padding:6px 10px" value={m._effort} aria-label="Reasoning effort for {m.id}"
              onchange={(e) => savePref(m, { effort: e.target.value }, `${m.id} effort: ${e.target.value}`)}>
              {#each EFFORTS as e}<option value={e}>{e}</option>{/each}</select></td>
          <td><button class="toggle {m._visible ? 'on' : ''}" role="switch" aria-checked={m._visible}
              aria-label="Show {m.id} in model picker"
              onclick={() => savePref(m, { visible: !m._visible }, `${m.id} ${m._visible ? 'hidden from' : 'shown in'} picker`)}></button></td>
          <td><span class="pill {m.enabled === false ? 'amber' : ''}">{m.enabled === false ? 'Paused' : '● Ready'}</span></td>
          <td style="text-align:right;white-space:nowrap">
            <button class="btn sm" onclick={async () => toast(await copyText(m.id) ? 'Model ID copied' : 'Copy failed')}>⧉ Copy</button>
            {#if m.id !== defaultModel}<button class="btn sm" onclick={() => setDefault(m)}>Set default</button>{/if}
            <button class="btn sm primary" onclick={() => go('playground', m.id)}>Try →</button>
          </td>
        </tr>{/each}</tbody></table></div>
  {:else}
    <div class="empty"><div class="big">▣</div>No models match. Add a provider and discover its models, or show hidden ones.<br/>
      <button class="btn primary sm" style="margin-top:12px" onclick={() => go('providers')}>Go to Providers</button></div>
  {/if}
</div>
<p class="muted small" style="margin-top:14px">
  Picker order, visibility and effort shape what clients see in model pickers and <code>GET /v1/models</code>.
  Call any model as <code>"model": "provider/model"</code> on <code>POST /v1/chat/completions</code>,
  <code>POST /v1/responses</code> or <code>POST /v1/messages</code>. Effort maps to each provider's native reasoning control.
</p>
