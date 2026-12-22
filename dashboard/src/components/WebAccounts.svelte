<script>
  import { onMount } from 'svelte';
  // Multi-account pool for one built-in web provider. The default
  // account uses the shared sync password; extra accounts each have
  // their own label + sync password, isolated config and sidecar
  // instance. A second Chrome profile running the extension with an
  // account's label + password joins as that account. Cookie and
  // password values are never shown (a generated password appears
  // exactly once, at creation).
  let { provider, name, toast } = $props();

  let accounts = $state([]);
  let loaded = $state(false);
  let busy = $state('');
  let label = $state('');
  let password = $state('');
  let generated = $state(null); // {label, password} shown once
  let testResult = $state({});

  async function api(path, opts = {}) {
    const res = await fetch(path, {
      headers: { 'content-type': 'application/json' }, ...opts,
      body: opts.body === undefined ? undefined : JSON.stringify(opts.body)
    });
    const text = await res.text();
    let body = null;
    try { body = text ? JSON.parse(text) : null; } catch { /* non-JSON */ }
    if (!res.ok) throw new Error(body?.error?.message || body?.error || `HTTP ${res.status}`);
    return body;
  }

  async function load() {
    try {
      const r = await api(`/api/web-accounts/${provider}`);
      accounts = r.accounts || [];
      loaded = true;
    } catch { loaded = false; }
  }
  onMount(() => {
    load();
    // Cookie sync happens outside this component (extension); poll so
    // the Default account never disagrees with the page status card,
    // which reads the same config file.
    const timer = setInterval(load, 5000);
    const onFocus = () => load();
    window.addEventListener('focus', onFocus);
    return () => { clearInterval(timer); window.removeEventListener('focus', onFocus); };
  });

  async function act(key, fn, okMsg) {
    busy = key;
    try {
      const r = await fn();
      if (r?.accounts) accounts = r.accounts;
      if (okMsg) toast?.(okMsg);
      return r;
    } catch (e) { toast?.(e.message || String(e), true); }
    finally { busy = ''; }
  }

  async function addAccount() {
    const accountLabel = label.trim();
    if (!accountLabel) { toast?.('Enter an account label first', true); return; }
    const r = await act('add', () => api(`/api/web-accounts/${provider}`, {
      method: 'POST',
      body: { label: accountLabel, ...(password ? { password } : {}) }
    }), `${name} account "${accountLabel}" added`);
    if (r) {
      generated = r.generatedPassword
        ? { label: accountLabel, password: r.generatedPassword } : null;
      label = ''; password = '';
    }
  }

  async function testAccount(account) {
    const r = await act(`test:${account.id}`, () =>
      api(`/api/web-accounts/${provider}/${account.id}/test`,
        { method: 'POST', body: {} }));
    if (r) {
      testResult = { ...testResult, [account.id]: r };
      toast?.(r.ok ? `${account.label}: test chat OK (${r.latencyMs} ms)`
                   : `${account.label}: ${r.error?.message || r.error || 'test failed'}`,
              !r.ok);
      load();
    }
  }

  const stateOf = (a) => a.paused ? 'Paused'
    : a.exhausted ? 'Exhausted (cooling down)'
    : a.cooldownUntilUnix * 1000 > Date.now() ? 'Cooling down'
    : a.cookieConfigured ? 'Ready' : 'Waiting for cookie sync';
</script>

<div class="card">
  <h3>Accounts</h3>
  <p>Requests rotate round-robin across usable accounts, skipping paused,
    exhausted or cooling-down ones. The <b>Default</b> account uses the shared
    sync password. Add an account here, then install the extension in a second
    Chrome profile and enter that account's <b>label</b> and its own
    <b>password</b> there — it joins as a second account with its own isolated
    config and sidecar instance.</p>

  {#if !loaded}
    <p>Loading accounts…</p>
  {:else}
    <div class="acct-list">
      {#each accounts as a (a.id)}
        <div class="acct-row">
          <div class="acct-main">
            <span class="acct-title"><b>{a.label}</b>
              {#if a.isDefault}<span class="badge">DEFAULT</span>{/if}
              <span class="badge {a.usable && a.cookieConfigured ? 'new' : ''}">{stateOf(a)}</span>
            </span>
            <small>port {a.port} · cookie {a.cookieConfigured ? 'synced ✓' : 'not synced'}
              {#if a.lastSyncAt}· last sync {a.lastSyncAt}{/if}
              {#if !a.isDefault}· sidecar {a.running ? 'running' : 'starts on demand'}{/if}
            </small>
            {#if testResult[a.id]}
              <small>{testResult[a.id].ok
                ? `Test OK in ${testResult[a.id].latencyMs} ms — reply: ${testResult[a.id].reply || ''}`
                : `Test failed: ${testResult[a.id].error?.message || testResult[a.id].error || ''}`}</small>
            {/if}
          </div>
          {#if !a.isDefault}
            <div class="acct-actions">
              <button class="btn sm" disabled={busy} onclick={() => testAccount(a)}>Test</button>
              {#if a.paused}
                <button class="btn sm" disabled={busy}
                  onclick={() => act(`resume:${a.id}`, () =>
                    api(`/api/web-accounts/${provider}/${a.id}/resume`,
                      { method: 'POST', body: {} }), `${a.label} resumed`)}>Resume</button>
              {:else}
                <button class="btn sm" disabled={busy}
                  onclick={() => act(`pause:${a.id}`, () =>
                    api(`/api/web-accounts/${provider}/${a.id}/pause`,
                      { method: 'POST', body: {} }), `${a.label} paused`)}>Pause</button>
              {/if}
              <button class="btn sm" disabled={busy}
                onclick={() => { if (confirm(`Remove ${name} account "${a.label}" and its synced cookie?`))
                  act(`delete:${a.id}`, () =>
                    api(`/api/web-accounts/${provider}/${a.id}`, { method: 'DELETE' }),
                    `${a.label} removed`); }}>Remove</button>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/if}

  <div class="row">
    <input placeholder="New account label (e.g. Work)" bind:value={label}
      aria-label="New account label" style="flex:1;min-width:160px">
    <input type="password" placeholder="Sync password (blank = generate)"
      bind:value={password} aria-label="Account sync password"
      autocomplete="new-password" style="flex:1;min-width:160px">
    <button class="btn primary" disabled={busy === 'add'} onclick={addAccount}>
      Add account</button>
    <button class="btn" disabled={busy} onclick={load}>Refresh</button>
  </div>
  {#if generated}
    <p class="generated">Password for <b>{generated.label}</b> (shown once — copy it now):
      <code>{generated.password}</code>
      Enter this password with the label <b>{generated.label}</b> in the extension
      on the second Chrome profile.</p>
  {/if}
</div>

<style>
  .row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin: 8px 0; }
  .acct-list { display: flex; flex-direction: column; gap: 8px; margin: 10px 0; }
  .acct-row { display: flex; gap: 10px; align-items: flex-start; flex-wrap: wrap;
    padding: 10px 12px; border: 1px solid rgba(255,255,255,.09); border-radius: 13px; }
  .acct-main { flex: 1; min-width: 220px; display: flex; flex-direction: column; gap: 3px; }
  .acct-title { display: flex; gap: 6px; align-items: center; flex-wrap: wrap; }
  .acct-actions { display: flex; gap: 6px; flex-wrap: wrap; }
  .generated { padding: 10px 12px; border-radius: 13px;
    background: rgba(255,45,85,.14); overflow-wrap: anywhere; }
</style>
