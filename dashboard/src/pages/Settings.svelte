<script>
  import { untrack } from 'svelte';
  import { api } from '../lib/api.js';
  import { t, locale, LOCALES, fmtNum, fmtMoney, fmtDate } from '../lib/i18n.js';
  let theme = $state(document.documentElement.dataset.theme === 'classic' ? 'classic' : 'glass');
  function setTheme(v) {
    theme = v;
    document.documentElement.dataset.theme = v;
    try { localStorage.setItem('ulg-theme', v); } catch { /* noop */ }
    toast(v === 'classic' ? 'Classic theme on' : 'Glass theme on');
  }
  let { data, toast, refresh } = $props();
  // Initial values only — the form is edited locally, then saved explicitly.
  let form = $state(untrack(() => {
    const s0 = data.settings?.settings || {};
    return {
      defaultModel: data.settings?.defaultModel || s0.defaultModel || '',
      host: s0.host || data.settings?.host || '127.0.0.1',
      port: s0.port || data.settings?.port || 20200,
      logLevel: s0.logLevel || 'info'
    };
  }));
  let busy = $state(false);
  async function save() {
    busy = true;
    try {
      const body = { defaultModel: form.defaultModel, host: form.host, port: Number(form.port), logLevel: form.logLevel };
      if (data.demo) {
        data.settings.defaultModel = body.defaultModel;
        data.settings.settings = { ...data.settings.settings, ...body };
        toast('Settings saved (demo)');
      } else { await api.saveSettings(body); await refresh(); toast('Settings saved'); }
    } catch (e) { toast(e.message, true); } finally { busy = false; }
  }
</script>

<div class="grid g2">
  <div class="card">
    <h3>Gateway settings</h3><p class="sub">Saved to your local gateway config.</p>
    <div style="margin-top:18px">
      <div class="field"><label for="sdm">Default model (used when a request names none / a bare model)</label>
        <select id="sdm" bind:value={form.defaultModel}>
          <option value="">— first enabled provider —</option>
          {#each data.models as m}<option value={m.id}>{m.id}{m.enabled === false ? ' (paused)' : ''}</option>{/each}
        </select></div>
      <div class="grid g2">
        <div class="field"><label for="sh">Host</label><input id="sh" bind:value={form.host}/></div>
        <div class="field"><label for="sp">Port</label><input id="sp" type="number" min="1" max="65535" bind:value={form.port}/></div>
      </div>
      <div class="field"><label for="sl">Log level</label>
        <select id="sl" bind:value={form.logLevel}>
          {#each ['debug', 'info', 'warn', 'error'] as l}<option value={l}>{l}</option>{/each}
        </select></div>
      <button class="btn primary" style="width:100%;padding:13px" disabled={busy} onclick={save}>{busy ? 'Saving…' : 'Save settings'}</button>
      <p class="muted small" style="margin-top:12px">Host/port changes apply on the next gateway restart. Keep the host on <code>127.0.0.1</code> unless you add a gateway key and understand the exposure.</p>
    </div>
  </div>

  <div style="display:flex;flex-direction:column;gap:18px">
    <div class="card">
      <h3>About</h3>
      <table style="margin-top:8px"><tbody>
        <tr><td class="muted">Product</td><td><b>Urmate Local Gateway</b>{data.overview.version ? ` v${data.overview.version}` : ''}</td></tr>
        <tr><td class="muted">By</td><td>Gaurav Kumar Yadav</td></tr>
        <tr><td class="muted">Website</td><td><a href="https://urmate.tech" target="_blank" rel="noreferrer">urmate.tech</a></td></tr>
        <tr><td class="muted">Providers</td><td>{data.providers.filter(p => p.enabled).length} enabled / {data.providers.length} total</td></tr>
        <tr><td class="muted">Auth</td><td>{data.authEnabled ? 'Gateway key required' : 'Open (no gateway key)'}</td></tr>
        {#if data.settings?.configPath}<tr><td class="muted">Config</td><td><code class="small" style="word-break:break-all">{data.settings.configPath}</code></td></tr>{/if}
        <tr><td class="muted">Mode</td><td>{data.demo ? 'Demo data (API unreachable)' : 'Live'}</td></tr>
      </tbody></table>
    </div>
    <div class="card">
      <h3>Appearance & language</h3>
      <p class="sub">Stored in this browser only.</p>
      <div class="grid g2" style="margin-top:16px">
        <div class="field"><label for="set-lang">{$t('language')}</label>
          <select id="set-lang" bind:value={$locale}>
            {#each LOCALES as [code, label]}<option value={code}>{label}</option>{/each}
          </select></div>
        <div class="field"><label for="set-theme">Theme</label>
          <select id="set-theme" value={theme} onchange={(e) => setTheme(e.target.value)}>
            <option value="glass">Glass (gradient)</option>
            <option value="classic">Classic (flat)</option>
          </select></div>
      </div>
      <p class="muted small">Locale preview: {fmtNum(1234567)} · {fmtMoney(24.61)} · {fmtDate(Date.now())}</p>
    </div>
    <div class="card">
      <h3>Privacy</h3>
      <p class="muted" style="margin:10px 0 0">Everything runs on your machine. Provider API keys live only in your local config, requests go directly from the gateway to the provider you chose, and usage logs stay local. No telemetry.</p>
    </div>
  </div>
</div>
