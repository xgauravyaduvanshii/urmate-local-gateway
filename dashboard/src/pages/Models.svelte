<script>
  import { api, copyText } from '../lib/api.js';
  let { data, toast, refresh, go } = $props();
  let query = $state(''), onlyEnabled = $state(true);
  const defaultModel = $derived(data.settings?.defaultModel || data.settings?.settings?.defaultModel || '');
  const filtered = $derived(data.models.filter((m) =>
    (!onlyEnabled || m.enabled !== false) &&
    (!query || m.id.toLowerCase().includes(query.toLowerCase()))));
  async function setDefault(m) {
    try {
      if (data.demo) { data.settings.defaultModel = m.id; data.settings.settings.defaultModel = m.id; }
      else { await api.saveSettings({ defaultModel: m.id }); await refresh(); }
      toast(`Default model: ${m.id}`);
    } catch (e) { toast(e.message, true); }
  }
</script>

<div class="row" style="margin-bottom:16px">
  <span class="pill pink">{filtered.length} models</span>
  {#if defaultModel}<span class="muted small">Default: <code>{defaultModel}</code></span>{/if}
  <div class="search right" style="width:280px"><input placeholder="Search models…" bind:value={query}/></div>
  <label class="row" style="margin:0;gap:8px"><input type="checkbox" style="width:auto" bind:checked={onlyEnabled}/> Enabled only</label>
</div>

<div class="card" style="padding:8px 14px">
  {#if filtered.length}
    <table><thead><tr><th>Model ID (use in API calls)</th><th>Provider</th><th>Adapter</th><th>Status</th><th></th></tr></thead>
    <tbody>{#each filtered as m (m.id)}
      <tr>
        <td><code>{m.id}</code> {#if m.id === defaultModel}<span class="pill pink">DEFAULT</span>{/if}</td>
        <td>{m.providerName || m.providerId}</td><td class="muted">{m.adapter}</td>
        <td><span class="pill {m.enabled === false ? 'amber' : ''}">{m.enabled === false ? 'Paused' : '● Ready'}</span></td>
        <td style="text-align:right;white-space:nowrap">
          <button class="btn sm" onclick={async () => toast(await copyText(m.id) ? 'Model ID copied' : 'Copy failed')}>⧉ Copy</button>
          {#if m.id !== defaultModel}<button class="btn sm" onclick={() => setDefault(m)}>Set default</button>{/if}
          <button class="btn sm primary" onclick={() => go('playground', m.id)}>Try →</button>
        </td>
      </tr>{/each}</tbody></table>
  {:else}
    <div class="empty"><div class="big">▣</div>No models found. Add a provider and discover its models.<br/>
      <button class="btn primary sm" style="margin-top:12px" onclick={() => go('providers')}>Go to Providers</button></div>
  {/if}
</div>
<p class="muted small" style="margin-top:14px">Call any model as <code>"model": "provider/model"</code> on <code>POST /v1/chat/completions</code>, <code>POST /v1/responses</code> or <code>POST /v1/messages</code>. List them live with <code>GET /v1/models</code>.</p>
