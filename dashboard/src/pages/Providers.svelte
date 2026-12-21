<script>
  import { api, copyText } from '../lib/api.js';
  let { data, toast, refresh } = $props();
  let tab = $state('all'), query = $state(''), presetQuery = $state('');
  let drawer = $state(null); // {mode:'add'|'edit', form:{...}}
  let busy = $state(''), testResult = $state(null);
  const ADAPTERS = ['openai-chat', 'anthropic', 'responses', 'gemini'];

  const isLocal = (p) => /localhost|127\.0\.0\.1|\[::1\]/.test(p.baseUrl || '');
  const filtered = $derived(data.providers.filter((p) =>
    (tab === 'all' || (tab === 'enabled' && p.enabled) || (tab === 'local' && isLocal(p)) || (tab === 'custom' && !p.presetId)) &&
    (!query || `${p.name} ${p.id} ${(p.models || []).join(' ')}`.toLowerCase().includes(query.toLowerCase()))));
  const presets = $derived(data.presets.filter((p) =>
    !presetQuery || `${p.name} ${p.id} ${p.category || ''}`.toLowerCase().includes(presetQuery.toLowerCase())));

  function openAdd(preset) {
    testResult = null;
    drawer = { mode: 'add', form: preset
      ? { name: preset.name, id: preset.id, adapter: preset.adapter, baseUrl: preset.baseUrl, apiKey: '', models: (preset.models || []).join('\n'), enabled: true, presetId: preset.id }
      : { name: '', id: '', adapter: 'openai-chat', baseUrl: '', apiKey: '', models: '', enabled: true } };
  }
  function openEdit(p) {
    testResult = null;
    drawer = { mode: 'edit', form: { name: p.name, id: p.id, adapter: p.adapter, baseUrl: p.baseUrl, apiKey: '', models: (p.models || []).join('\n'), enabled: p.enabled, presetId: p.presetId } };
  }
  const payload = (f) => ({
    name: f.name.trim(), ...(f.id.trim() ? { id: f.id.trim() } : {}), adapter: f.adapter,
    baseUrl: f.baseUrl.trim(), enabled: f.enabled, ...(f.presetId ? { presetId: f.presetId } : {}),
    models: f.models.split(/[\n,]/).map((s) => s.trim()).filter(Boolean),
    ...(f.apiKey.trim() ? { apiKey: f.apiKey.trim() } : {})
  });

  async function save() {
    const f = drawer.form;
    if (!f.name.trim() || !f.baseUrl.trim()) return toast('Name and Base URL are required', true);
    busy = 'save';
    try {
      if (data.demo) {
        const body = payload(f);
        if (drawer.mode === 'edit') {
          const i = data.providers.findIndex((p) => p.id === f.id);
          data.providers[i] = { ...data.providers[i], ...body, hasApiKey: !!f.apiKey || data.providers[i].hasApiKey, apiKeyMasked: f.apiKey ? '•••' + f.apiKey.slice(-4) : data.providers[i].apiKeyMasked };
        } else {
          body.id = body.id || f.name.toLowerCase().replace(/[^a-z0-9]+/g, '-');
          if (data.providers.some((p) => p.id === body.id)) body.id += '-2';
          data.providers = [...data.providers, { ...body, hasApiKey: !!f.apiKey, apiKeyMasked: f.apiKey ? '•••' + f.apiKey.slice(-4) : '' }];
        }
        syncModels(); toast(`Provider ${drawer.mode === 'edit' ? 'updated' : 'added'} (demo)`);
      } else if (drawer.mode === 'edit') {
        await api.updateProvider(f.id, payload(f)); await refresh(); toast('Provider updated');
      } else {
        await api.createProvider(payload(f)); await refresh(); toast('Provider added');
      }
      drawer = null;
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }
  function syncModels() {
    data.models = data.providers.flatMap((p) => (p.models || []).map((m) => ({
      id: `${p.id}/${m}`, model: m, providerId: p.id, providerName: p.name, adapter: p.adapter, enabled: p.enabled })));
  }
  async function toggle(p) {
    try {
      if (data.demo) { p.enabled = !p.enabled; syncModels(); }
      else { await api.updateProvider(p.id, { enabled: !p.enabled }); await refresh(); }
      toast(`${p.name} ${p.enabled ? 'enabled' : 'paused'}`);
    } catch (e) { toast(e.message, true); }
  }
  async function remove(p) {
    if (!confirm(`Delete provider "${p.name}"?`)) return;
    try {
      if (data.demo) { data.providers = data.providers.filter((x) => x.id !== p.id); syncModels(); }
      else { await api.deleteProvider(p.id); await refresh(); }
      toast('Provider deleted');
    } catch (e) { toast(e.message, true); }
  }
  async function test(p, discover = false) {
    busy = p.id;
    try {
      let r;
      if (data.demo) {
        await new Promise((res) => setTimeout(res, 600));
        r = { ok: true, models: p.models || [], latencyMs: 18 + Math.floor(Math.random() * 120) };
      } else r = await api.testProvider(p.id, discover ? { updateModels: true } : {});
      if (r.ok) {
        toast(`${p.name}: OK${r.latencyMs != null ? ` · ${r.latencyMs}ms` : ''} · ${(r.models || []).length} models${discover ? ' saved' : ''}`);
        if (!data.demo && discover) await refresh();
      } else toast(`${p.name}: ${r.error || 'test failed'}`, true);
    } catch (e) { toast(e.message, true); } finally { busy = ''; }
  }
  async function testForm() {
    const f = drawer.form;
    if (!f.baseUrl.trim()) return toast('Enter a Base URL first', true);
    busy = 'testform'; testResult = null;
    try {
      if (data.demo) {
        await new Promise((res) => setTimeout(res, 600));
        testResult = { ok: true, latencyMs: 42, models: f.models.split(/[\n,]/).map((s) => s.trim()).filter(Boolean) };
      } else {
        testResult = drawer.mode === 'edit'
          ? await api.testProvider(f.id, { baseUrl: f.baseUrl, adapter: f.adapter, ...(f.apiKey ? { apiKey: f.apiKey } : {}) })
          : await api.testUnsaved(payload(f));
      }
      if (testResult.ok && testResult.models?.length) f.models = testResult.models.join('\n');
    } catch (e) { testResult = { ok: false, error: e.message }; } finally { busy = ''; }
  }
</script>

<div class="row" style="margin-bottom:16px">
  <div class="tabs">
    {#each [['all', `All providers ${data.providers.length}`], ['enabled', `Enabled ${data.providers.filter(p => p.enabled).length}`], ['local', 'Local'], ['custom', 'Custom']] as [id, label]}
      <button class={tab === id ? "active" : ""} onclick={() => (tab = id)}>{label}</button>
    {/each}
  </div>
  <div class="search right" style="width:260px"><input placeholder="Search providers or models…" bind:value={query}/></div>
  <button class="btn primary" onclick={() => openAdd(null)}>+ Add Provider</button>
</div>

{#if filtered.length}
  <div class="grid g2">
    {#each filtered as p (p.id)}
      <div class="card" style="padding:20px">
        <div class="row">
          <span class="avatar" style="width:52px;height:52px;border-radius:16px;font-size:22px">{p.name[0]}</span>
          <div><b style="font-size:18px">{p.name}</b>
            {#if isLocal(p)}<span class="pill grey">LOCAL</span>{/if}
            {#if !p.presetId}<span class="pill pink">CUSTOM</span>{/if}
            <div class="muted small mono">{p.id} · {p.adapter}</div></div>
          <span class="pill {p.enabled ? '' : 'amber'} right">{p.enabled ? '● Connected' : '● Paused'}</span>
        </div>
        <div class="urlbox" style="margin:16px 0"><span>🔗</span><code>{p.baseUrl}</code>
          <button class="iconbtn right" title="Copy base URL" onclick={async () => toast(await copyText(p.baseUrl) ? 'Copied' : 'Copy failed')}>⧉</button></div>
        <div class="row">
          <span class="muted small">⬡ {p.models?.length || 0} models · {(p.models || []).slice(0, 3).join(' · ') || 'none yet'}</span>
          <button class="toggle {p.enabled ? 'on' : ''} right" aria-label="Toggle {p.name}" onclick={() => toggle(p)}></button>
        </div>
        <div class="row" style="margin-top:16px;border-top:1px solid rgba(255,255,255,.06);padding-top:14px">
          <span class="muted small">{p.hasApiKey ? `Key ${p.apiKeyMasked || 'set'}` : 'No API key'}</span>
          <span class="right row" style="gap:6px">
            <button class="btn sm" disabled={busy === p.id} onclick={() => test(p)}>{busy === p.id ? 'Testing…' : 'Test'}</button>
            <button class="btn sm" disabled={busy === p.id} onclick={() => test(p, true)}>Discover models</button>
            <button class="btn sm" onclick={() => openEdit(p)}>Edit</button>
            <button class="btn sm danger" onclick={() => remove(p)}>Delete</button>
          </span>
        </div>
      </div>
    {/each}
  </div>
{:else}
  <div class="card empty"><div class="big">⬡</div>No providers match. Add one from a preset below.</div>
{/if}

<div class="card" style="margin-top:20px">
  <div class="row"><div><h3>Provider presets</h3><p class="sub">{data.presets.length} built-in presets — pick one, paste your key, done.</p></div>
    <div class="search right" style="width:260px"><input placeholder="Search presets…" bind:value={presetQuery}/></div></div>
  <div class="grid g3" style="margin-top:18px">
    {#each presets as p (p.id)}
      <button onclick={() => openAdd(p)} style="text-align:left;background:rgba(0,0,0,.28);border:1px solid var(--border);border-radius:18px;padding:16px;transition:.18s" class="preset">
        <div class="row"><span class="avatar" style="border-radius:12px">{p.name[0]}</span>
          <div style="min-width:0"><b>{p.name}</b><div class="muted small">{p.adapter} · {p.category || 'cloud'}{p.requiresApiKey === false ? ' · no key' : ''}</div></div>
          <span class="right" style="color:var(--rose);font-weight:800">+</span></div>
        <div class="muted small mono" style="margin-top:10px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap">{p.baseUrl}</div>
        {#if p.description}<div class="muted small" style="margin-top:4px">{p.description}</div>{/if}
      </button>
    {/each}
  </div>
  {#if !presets.length}<div class="empty">No presets match “{presetQuery}”.</div>{/if}
</div>

{#if drawer}
  <div class="drawer-wrap" role="presentation" onclick={(e) => e.target === e.currentTarget && (drawer = null)}>
    <div class="drawer">
      <div class="row"><span class="avatar" style="border-radius:13px">{drawer.mode === 'edit' ? '✎' : '+'}</span>
        <div><h3 style="margin:0;font-size:20px">{drawer.mode === 'edit' ? 'Edit Provider' : 'Add Provider'}</h3>
        <div class="muted small">Connect an upstream to your gateway</div></div>
        <button class="iconbtn right" onclick={() => (drawer = null)}>✕</button></div>
      <div style="margin-top:22px">
        <div class="field"><label for="pn">Name</label><input id="pn" placeholder="e.g. My Provider" bind:value={drawer.form.name}/></div>
        <div class="field"><label for="pid">Provider ID {drawer.mode === 'edit' ? '(fixed)' : '(optional, used as model prefix)'}</label>
          <input id="pid" placeholder="my-provider" bind:value={drawer.form.id} disabled={drawer.mode === 'edit'}/></div>
        <div class="field"><label for="pa">Adapter</label>
          <select id="pa" bind:value={drawer.form.adapter}>{#each ADAPTERS as a}<option value={a}>{a}</option>{/each}</select></div>
        <div class="field"><label for="pu">Base URL</label><input id="pu" placeholder="https://api.example.com/v1" bind:value={drawer.form.baseUrl}/>
          <div class="muted small" style="margin-top:5px">Must support the selected adapter.</div></div>
        <div class="field"><label for="pk">API Key {drawer.mode === 'edit' ? '(leave blank to keep current)' : ''}</label>
          <input id="pk" type="password" placeholder="••••••••••••••••" bind:value={drawer.form.apiKey} autocomplete="off"/>
          <div class="muted small" style="margin-top:5px">Stored locally in your gateway config. Never sent anywhere else.</div></div>
        <div class="field"><label for="pm">Models (one per line)</label>
          <textarea id="pm" rows="5" placeholder="model-a&#10;model-b" bind:value={drawer.form.models}></textarea></div>
        <div class="row" style="margin:6px 0 18px"><div><b>Enable immediately</b><div class="muted small">Route traffic to this provider after saving</div></div>
          <button class="toggle {drawer.form.enabled ? 'on' : ''} right" aria-label="Enable immediately" onclick={() => (drawer.form.enabled = !drawer.form.enabled)}></button></div>
        {#if testResult}
          <div class="banner" style={testResult.ok ? 'border-color:rgba(52,211,153,.45);background:rgba(52,211,153,.08);color:#a7f3d0' : ''}>
            {testResult.ok ? `✓ Connected${testResult.latencyMs != null ? ` · ${testResult.latencyMs}ms` : ''} · ${(testResult.models || []).length} models discovered` : `✕ ${testResult.error || 'Connection failed'}`}
          </div>
        {/if}
        <button class="btn" style="width:100%;margin-bottom:10px" disabled={busy === 'testform'} onclick={testForm}>
          {busy === 'testform' ? 'Testing connection…' : 'Test connection / discover models'}</button>
        <button class="btn primary" style="width:100%;padding:14px" disabled={busy === 'save'} onclick={save}>
          {busy === 'save' ? 'Saving…' : drawer.mode === 'edit' ? 'Save changes' : 'Add Provider'}</button>
        <button class="btn" style="width:100%;margin-top:10px" onclick={() => (drawer = null)}>Cancel</button>
        <p class="muted small" style="text-align:center;margin-top:14px">🛡 Test before saving · No data leaves your machine</p>
      </div>
    </div>
  </div>
{/if}
<style>.preset:hover{border-color:rgba(255,77,141,.55) !important;transform:translateY(-2px)}</style>
