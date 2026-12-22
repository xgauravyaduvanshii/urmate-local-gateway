<script>
  import { api, copyText } from '../lib/api.js';
  let { data, toast, refresh } = $props();
  let created = $state(''), custom = $state(''), busy = $state(false);
  async function create() {
    busy = true;
    try {
      if (data.demo) {
        created = custom.trim() || 'ulg-' + Math.random().toString(16).slice(2, 10) + Math.random().toString(16).slice(2, 10);
        data.keys = [...data.keys, { id: Math.random().toString(16).slice(2, 14), masked: 'ulg-…' + created.slice(-4), preview: 'ulg-…' + created.slice(-4) }];
        data.authEnabled = true;
      } else {
        const r = await api.createKey(custom.trim() ? { key: custom.trim() } : {});
        created = r.key; await refresh();
      }
      custom = ''; toast('Gateway key created — copy it now, it is shown once');
    } catch (e) { toast(e.message, true); } finally { busy = false; }
  }
  async function remove(k) {
    if (!confirm(`Revoke key ${k.masked || k.preview}? Clients using it will stop working.`)) return;
    try {
      if (data.demo) { data.keys = data.keys.filter((x) => x.id !== k.id); data.authEnabled = data.keys.length > 0; }
      else { await api.deleteKey(k.id); await refresh(); }
      toast('Key revoked');
    } catch (e) { toast(e.message, true); }
  }
</script>

<div class="grid" style="grid-template-columns:2fr 1fr" id="keys-grid">
  <div class="card">
    <div class="row"><div><h3>Gateway API keys</h3>
      <p class="sub">{data.authEnabled ? 'Auth is ON — clients must send a key.' : 'Auth is OFF — anyone who can reach the gateway can call it. Create a key to turn auth on.'}</p></div>
      <span class="pill {data.authEnabled ? '' : 'amber'} right">{data.authEnabled ? '● Auth enabled' : '○ Auth disabled'}</span></div>
    {#if created}
      <div class="banner" style="margin-top:12px;border-color:rgba(255,77,141,.5);background:rgba(255,46,99,.1);color:#ffd7e4">
        <div style="min-width:0"><b>Your new key (shown once):</b><br/><code style="word-break:break-all">{created}</code></div>
        <button class="btn sm primary right" onclick={async () => toast(await copyText(created) ? 'Key copied' : 'Copy failed')}>⧉ Copy</button>
        <button class="iconbtn" onclick={() => (created = '')}>✕</button>
      </div>
    {/if}
    {#if data.keys.length}
      <table style="margin-top:10px"><thead><tr><th>Key</th><th>ID</th><th></th></tr></thead>
      <tbody>{#each data.keys as k (k.id)}
        <tr><td><code>{k.masked || k.preview}</code></td><td class="muted mono small">{k.id}</td>
        <td style="text-align:right"><button class="btn sm danger" onclick={() => remove(k)}>Revoke</button></td></tr>
      {/each}</tbody></table>
    {:else}<div class="empty"><div class="big">🔑</div>No keys yet.</div>{/if}
  </div>
  <div class="card">
    <h3>Create a key</h3><p class="sub">Leave blank to auto-generate a strong key.</p>
    <div class="field" style="margin-top:12px"><label for="ck">Custom key (optional)</label>
      <input id="ck" placeholder="ulg-…" bind:value={custom} autocomplete="off"/></div>
    <button class="btn primary" style="width:100%;padding:13px" disabled={busy} onclick={create}>{busy ? 'Creating…' : '+ Create key'}</button>
    <p class="muted small" style="margin-top:10px">Clients send it as <code>Authorization: Bearer &lt;key&gt;</code> or <code>x-api-key: &lt;key&gt;</code>. Provider keys stay on this machine and are never exposed to clients.</p>
  </div>
</div>
<style>@media(max-width:1000px){#keys-grid{grid-template-columns:1fr !important}}</style>
