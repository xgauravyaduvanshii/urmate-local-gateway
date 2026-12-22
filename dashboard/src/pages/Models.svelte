<script>
  import { api, copyText, mutate } from '../lib/api.js';
  import { fmtMoney } from '../lib/i18n.js';
  let { data, toast, refresh, go } = $props();

  let query = $state(''), filter = $state('all'); // all | visible | hidden
  let collapsed = $state({}); // providerId -> true
  const EFFORTS = ['low', 'medium', 'high', 'max'];
  const defaultModel = $derived(data.settings?.defaultModel || data.settings?.settings?.defaultModel || '');

  // Picker preferences (order / visibility / effort) persist locally and sync
  // to /api/models/:id when the gateway supports it.
  const PREF_KEY = 'ulg-model-prefs';
  let prefs = $state((() => {
    try { return JSON.parse(localStorage.getItem(PREF_KEY) || '{}'); } catch { return {}; }
  })());
  const prefOf = (m) => prefs[m.id] || {};
  const visibleOf = (m) => prefOf(m).visible ?? m.visible ?? true;
  const effortOf = (m) => prefOf(m).effort || m.effort || 'medium';
  const providerKey = (m) => m.providerId || m.provider || (m.id.includes('/') ? m.id.split('/')[0] : 'other');
  const shortName = (m) => m.model || (m.id.includes('/') ? m.id.slice(m.id.indexOf('/') + 1) : m.id);

  const all = $derived(data.models.map((m, i) => ({
    ...m, _i: i, _visible: visibleOf(m), _effort: effortOf(m),
    _order: prefOf(m).order ?? m.pickerOrder ?? i, _pk: providerKey(m), _short: shortName(m)
  })));
  const visibleTotal = $derived(all.filter((m) => m._visible).length);

  const matches = (m) => {
    const q = query.trim().toLowerCase();
    if (filter === 'visible' && !m._visible) return false;
    if (filter === 'hidden' && m._visible) return false;
    return !q || m.id.toLowerCase().includes(q) || (m.providerName || '').toLowerCase().includes(q);
  };

  // Group by provider, keeping first-seen provider order; models inside a
  // group keep picker order. Counts are always visible/total for the whole
  // group, even while searching (matches shown separately).
  const groups = $derived.by(() => {
    const byKey = new Map();
    for (const m of all) {
      if (!byKey.has(m._pk)) byKey.set(m._pk, {
        key: m._pk, name: m.providerName || m._pk, adapter: m.adapter || '',
        models: [], shown: [], visible: 0, hasDefault: false
      });
      const g = byKey.get(m._pk);
      g.models.push(m);
      if (m._visible) g.visible++;
      if (m.id === defaultModel) g.hasDefault = true;
      if (matches(m)) g.shown.push(m);
    }
    for (const g of byKey.values()) g.shown.sort((a, b) => a._order - b._order || a._i - b._i);
    return [...byKey.values()].filter((g) => g.shown.length);
  });
  const shownCount = $derived(groups.reduce((n, g) => n + g.shown.length, 0));
  const searching = $derived(!!query.trim() || filter !== 'all');
  const isOpen = (g) => searching || !collapsed[g.key];

  function persist() { try { localStorage.setItem(PREF_KEY, JSON.stringify(prefs)); } catch { /* noop */ } }
  const localNote = (r) => (r.demo && !data.demo ? ' (saved locally)' : data.demo ? ' (demo)' : '');

  async function savePref(m, patch, label) {
    prefs = { ...prefs, [m.id]: { ...prefOf(m), ...patch } };
    persist();
    const r = await mutate(`/api/models/${encodeURIComponent(m.id)}`, 'PUT', patch);
    toast(`${label}${localNote(r)}`);
  }

  // All on / All off for a list of models (one group, or everything).
  async function setVisible(models, visible, scope) {
    const changed = models.filter((m) => m._visible !== visible);
    if (!changed.length) { toast(`${scope}: already ${visible ? 'all visible' : 'all hidden'}`); return; }
    const next = { ...prefs };
    for (const m of changed) next[m.id] = { ...prefOf(m), visible };
    prefs = next; persist();
    const r = await mutate('/api/models/visibility', 'PUT', { ids: changed.map((m) => m.id), visible });
    toast(`${scope}: ${changed.length} model${changed.length === 1 ? '' : 's'} ${visible ? 'shown in' : 'hidden from'} picker${localNote(r)}`);
  }

  function move(m, dir) {
    const ordered = [...all].sort((a, b) => a._order - b._order || a._i - b._i);
    const i = ordered.findIndex((x) => x.id === m.id), j = i + dir;
    if (j < 0 || j >= ordered.length) return;
    const other = ordered[j], next = { ...prefs };
    ordered.forEach((x, k) => { next[x.id] = { ...prefOf(x), order: k }; });
    next[m.id] = { ...next[m.id], order: j };
    next[other.id] = { ...next[other.id], order: i };
    prefs = next; persist();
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
  const meta = (m) => [
    m.contextTokens ? `${Math.round(m.contextTokens / 1000)}k ctx` : '',
    m.inputPer1M != null ? `${fmtMoney(m.inputPer1M)}/1M in` : '',
    m.combo ? 'combo' : ''
  ].filter(Boolean).join(' · ');
</script>

<div class="toolbar">
  <span class="pill pink" title="Visible in model pickers / total models">{visibleTotal}/{all.length} visible</span>
  {#if all.length - visibleTotal}<span class="pill amber">{all.length - visibleTotal} hidden</span>{/if}
  {#if defaultModel}<span class="muted small">Default <code>{defaultModel}</code></span>{/if}
  <div class="search"><input placeholder="Search models or providers…" bind:value={query} aria-label="Search models"/></div>
  <div class="seg" role="group" aria-label="Visibility filter">
    {#each [['all', 'All'], ['visible', 'Visible'], ['hidden', 'Hidden']] as [v, label]}
      <button class={{active: filter === v}} onclick={() => (filter = v)}>{label}</button>
    {/each}
  </div>
  <button class="btn sm" onclick={() => setVisible(all, true, 'All providers')} disabled={!all.length}>All on</button>
  <button class="btn sm" onclick={() => setVisible(all, false, 'All providers')} disabled={!all.length}>All off</button>
  <button class="btn sm ghost" onclick={() => (collapsed = {})}>Expand all</button>
  <button class="btn sm ghost" onclick={() => (collapsed = Object.fromEntries(groups.map((g) => [g.key, true])))}>Collapse all</button>
</div>

{#if searching && all.length}
  <p class="muted small count-line">{shownCount} of {all.length} models match
    <button class="linkbtn" onclick={() => { query = ''; filter = 'all'; }}>clear</button></p>
{/if}

{#if groups.length}
  <div class="groups">
    {#each groups as g (g.key)}
      <section class="group">
        <header class="ghead">
          <button class="chev" aria-expanded={isOpen(g)} aria-label="{isOpen(g) ? 'Collapse' : 'Expand'} {g.name}"
            onclick={() => (collapsed = { ...collapsed, [g.key]: isOpen(g) })}>{isOpen(g) ? '▾' : '▸'}</button>
          <button class="gname" onclick={() => (collapsed = { ...collapsed, [g.key]: isOpen(g) })}>
            {g.name}{#if g.adapter}<span class="muted"> · {g.adapter}</span>{/if}
          </button>
          {#if g.hasDefault}<span class="pill pink">★ default here</span>{/if}
          <span class="gbar" title="{g.visible} of {g.models.length} visible">
            <i style="width:{g.models.length ? (g.visible / g.models.length) * 100 : 0}%"></i>
          </span>
          <span class="count" title="Visible / total">{g.visible}/{g.models.length}</span>
          {#if searching && g.shown.length !== g.models.length}<span class="muted small">{g.shown.length} match</span>{/if}
          <span class="gactions">
            <button class="btn sm" onclick={() => setVisible(g.models, true, g.name)}>All on</button>
            <button class="btn sm" onclick={() => setVisible(g.models, false, g.name)}>All off</button>
          </span>
        </header>
        {#if isOpen(g)}
          <div class="rows">
            {#each g.shown as m (m.id)}
              <div class={['mrow', {dim: !m._visible, 'is-default': m.id === defaultModel}]}>
                <span class="moves">
                  <button class="iconbtn" aria-label="Move {m.id} up in picker" onclick={() => move(m, -1)}>↑</button>
                  <button class="iconbtn" aria-label="Move {m.id} down in picker" onclick={() => move(m, 1)}>↓</button>
                </span>
                <span class="mid">
                  <span class="mname">{m._short}
                    {#if m.id === defaultModel}<span class="pill pink">DEFAULT</span>{/if}
                    {#if m.enabled === false}<span class="pill amber">provider paused</span>{/if}
                  </span>
                  <code class="muted">{m.id}</code>{#if meta(m)}<span class="muted small"> · {meta(m)}</span>{/if}
                </span>
                <select class="effort" value={m._effort} aria-label="Reasoning effort for {m.id}"
                  onchange={(e) => savePref(m, { effort: e.target.value }, `${m.id} effort: ${e.target.value}`)}>
                  {#each EFFORTS as e}<option value={e}>{e}</option>{/each}
                </select>
                <button class="toggle sm {m._visible ? 'on' : ''}" role="switch" aria-checked={m._visible}
                  title={m._visible ? 'Visible in picker — click to hide' : 'Hidden from picker — click to show'}
                  aria-label="Show {m.id} in model picker"
                  onclick={() => savePref(m, { visible: !m._visible }, `${m.id} ${m._visible ? 'hidden from' : 'shown in'} picker`)}></button>
                <span class="ractions">
                  <button class="iconbtn" title="Copy model ID" aria-label="Copy {m.id}"
                    onclick={async () => toast(await copyText(m.id) ? 'Model ID copied' : 'Copy failed')}>⧉</button>
                  {#if m.id !== defaultModel}
                    <button class="iconbtn" title="Make default model" aria-label="Make {m.id} the default model"
                      onclick={() => setDefault(m)}>☆</button>
                  {/if}
                  <button class="btn sm primary" onclick={() => go('playground', m.id)}>Try →</button>
                </span>
              </div>
            {/each}
          </div>
        {/if}
      </section>
    {/each}
  </div>
{:else if all.length}
  <div class="card empty"><div class="big">▣</div>No models match “{query}”.
    <br/><button class="btn sm" style="margin-top:10px" onclick={() => { query = ''; filter = 'all'; }}>Clear search</button></div>
{:else}
  <div class="card empty"><div class="big">▣</div>No models yet — add a provider and its models appear here.
    <br/><button class="btn primary sm" style="margin-top:10px" onclick={() => go('providers')}>Go to Providers</button></div>
{/if}

<div class="hint">
  <span><b>Missing a model?</b> Add a custom model ID under <b>Providers → edit provider → Models</b>
    (one ID per line, exactly as the upstream API names it), or add a custom provider for a new endpoint.
    It then shows up here as <code>provider/model</code> for <code>POST /v1/chat/completions</code>,
    <code>/v1/responses</code> and <code>/v1/messages</code>.</span>
  <button class="btn sm" onclick={() => go('providers')}>+ Add custom model</button>
</div>
<p class="muted small foot">Toggles control picker visibility (<code>GET /v1/models</code>); effort maps to each provider's native reasoning control. Hidden models still answer direct API calls.</p>

<style>
  .toolbar{display:flex;align-items:center;gap:8px;flex-wrap:wrap;margin-bottom:10px}
  .toolbar .search{width:250px;max-width:100%;margin-left:auto}
  .toolbar .search input{padding:8px 12px 8px 34px}
  .btn.ghost{background:none;border-color:transparent;color:var(--muted)}
  .btn.ghost:hover{color:var(--text);background:var(--panel2)}
  .seg{display:flex;background:#0c0c0c;border:1px solid var(--border);border-radius:9px;padding:2px;gap:2px}
  .seg button{background:none;border:none;color:var(--muted);border-radius:7px;padding:5px 11px;font-size:13px;font-weight:550}
  .seg button.active{background:var(--accent);color:#fff}
  .count-line{margin:0 0 8px}
  .linkbtn{background:none;border:none;color:var(--rose);padding:0;font-size:13px;text-decoration:underline}
  .groups{display:flex;flex-direction:column;gap:10px}
  .group{background:var(--panel);border:1px solid var(--border);border-radius:14px;overflow:hidden}
  .ghead{display:flex;align-items:center;gap:9px;padding:8px 12px;background:#0c0c0c;flex-wrap:wrap}
  .chev{background:none;border:none;color:var(--muted);font-size:14px;padding:2px 4px;line-height:1}
  .chev:hover{color:#fff}
  .gname{background:none;border:none;color:var(--text);font-weight:650;font-size:14px;padding:2px 0;text-align:left}
  .gbar{width:74px;height:6px;border-radius:99px;background:#262626;overflow:hidden;flex:none}
  .gbar i{display:block;height:100%;background:var(--accent);border-radius:99px;transition:width .2s}
  .count{font-size:13px;font-weight:650;color:var(--muted);font-variant-numeric:tabular-nums}
  .gactions{margin-left:auto;display:flex;gap:6px}
  .rows{display:flex;flex-direction:column}
  .mrow{display:flex;align-items:center;gap:10px;padding:6px 12px;border-top:1px solid var(--border-soft);min-height:42px}
  .mrow:hover{background:#131313}
  .mrow.dim{opacity:.48}
  .mrow.is-default{background:rgba(229,9,20,.05)}
  .moves{display:flex;flex-direction:column;line-height:1}
  .moves .iconbtn{padding:0 5px;font-size:11px}
  .mid{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .mname{font-weight:600;font-size:13.5px;margin-right:8px}
  .mid code{font-size:12.5px}
  .effort{width:auto;padding:4px 8px;font-size:12.5px;border-radius:8px}
  .toggle.sm{width:40px;height:23px}
  .toggle.sm::after{width:15px;height:15px}
  .toggle.sm.on::after{left:20px}
  .ractions{display:flex;align-items:center;gap:4px;flex:none}
  .hint{display:flex;align-items:center;gap:14px;flex-wrap:wrap;margin-top:12px;padding:11px 14px;
    border:1px dashed #3a3a3a;border-radius:14px;background:#0c0c0c;font-size:13.5px;color:var(--muted)}
  .hint b{color:var(--text)} .hint .btn{margin-left:auto;flex:none}
  .foot{margin-top:10px}
  @media(max-width:760px){
    .toolbar .search{margin-left:0;flex:1}
    .gbar{display:none}
    .effort{display:none}
    .mid{white-space:normal}
  }
</style>
