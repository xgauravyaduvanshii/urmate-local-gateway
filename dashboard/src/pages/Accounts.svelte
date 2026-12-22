<script>
  import { onMount } from 'svelte';
  import { api, loadEndpoint, asList, fmt } from '../lib/api.js';
  import DemoPill from '../components/DemoPill.svelte';
  let { data, toast } = $props();

  // Multi-account pool page over /api/accounts*. The backend shape is still
  // settling, so every field is read defensively (alias/name, plan/tier,
  // quotas/limits/windows, selected/active/current, creditsEnabled/…).
  const DEMO = {
    accounts: [
      { id: 'codex-main', alias: 'Main', email: 'main@example.com', provider: 'codex', providerName: 'Codex',
        plan: 'Pro', status: 'ready', selected: true, creditsEnabled: true,
        quotas: [{ label: '5-hour', used: 62, limit: 100, resetsAt: Date.now() / 1000 + 5400 },
                 { label: 'Weekly', used: 41, limit: 100, resetsAt: Date.now() / 1000 + 3 * 86400 }] },
      { id: 'codex-work', alias: 'Work', email: 'work@example.com', provider: 'codex', providerName: 'Codex',
        plan: 'Plus', status: 'ready', selected: false, creditsEnabled: false,
        quotas: [{ label: '5-hour', used: 8, limit: 100 }, { label: 'Weekly', used: 93, limit: 100 }] },
      { id: 'codex-old', alias: 'Old spare', email: 'spare@example.com', provider: 'codex', providerName: 'Codex',
        plan: 'Plus', status: 'exhausted', selected: false, creditsEnabled: false,
        quotas: [{ label: 'Weekly', used: 100, limit: 100, resetsAt: Date.now() / 1000 + 86400 }] },
      { id: 'claude-main', alias: 'Claude main', email: 'main@example.com', provider: 'claude', providerName: 'Claude',
        plan: 'Max', status: 'ready', selected: true, creditsEnabled: true,
        quotas: [{ label: 'Session', usedPercent: 27 }, { label: 'Weekly', usedPercent: 58 }] },
      { id: 'claude-paused', alias: 'Paused one', email: 'two@example.com', provider: 'claude', providerName: 'Claude',
        plan: 'Pro', status: 'paused', paused: true, pauseReason: 'manual pause', selected: false, creditsEnabled: false,
        quotas: [{ label: 'Weekly', usedPercent: 12 }] }
    ],
    pools: [{ id: 'codex', policy: 'fill_first' }, { id: 'claude', policy: 'round_robin' }],
    creditsEnabled: true
  };

  let accounts = $state([]), pools = $state([]), demo = $state(true), loading = $state(true);
  let globalCredits = $state(true);
  let query = $state(''), busy = $state(''), panel = $state(''); // '' | 'add' | 'import'
  let editing = $state(''), editAlias = $state('');
  let form = $state({ provider: '', label: '', alias: '', email: '', plan: '', credits: '' });
  let importText = $state('');

  // ---- normalisation -------------------------------------------------------
  const pick = (o, ...keys) => { for (const k of keys) if (o?.[k] != null && o[k] !== '') return o[k]; return undefined; };
  function quotaRows(a) {
    // Backend quota_view: quota.windows = {fiveHour|weekly|monthly30d: {percentUsed,…}}
    const win = a.quota?.windows;
    if (win && !Array.isArray(win)) {
      const names = { fiveHour: '5-hour', weekly: 'Weekly', monthly30d: 'Monthly', monthly: 'Monthly' };
      const rows = Object.entries(win).filter(([, w]) => w?.percentUsed != null).map(([k, w]) => ({
        label: names[k] || k, used: w.totalTokens || w.requests, limit: null, remaining: null,
        pct: Math.max(0, Math.min(100, Math.round(w.percentUsed))), resetsAt: w.resetsAt
      }));
      if (rows.length) return rows;
    }
    let raw = pick(a, 'quotas', 'limits', 'quotaWindows', 'windows') || a.usage?.quotas;
    if (!Array.isArray(raw)) raw = a.quota && typeof a.quota === 'object' ? [a.quota] : [];
    const rows = raw.map((q, i) => {
      const used = pick(q, 'used', 'usage', 'consumed', 'usedCount');
      const limit = pick(q, 'limit', 'total', 'cap', 'max', 'quota');
      const remaining = pick(q, 'remaining', 'left', 'available');
      let pct = used != null && limit ? (used / limit) * 100
        : pick(q, 'usedPercent', 'percentUsed', 'percent', 'pct', 'usagePercent');
      if (pct != null && pct <= 1 && used == null) pct *= 100;
      if (pct == null && remaining != null && limit) pct = ((limit - remaining) / limit) * 100;
      return {
        label: pick(q, 'label', 'name', 'window', 'period', 'kind') || `Quota ${i + 1}`,
        used, limit, remaining,
        pct: pct == null ? null : Math.max(0, Math.min(100, Math.round(pct))),
        resetsAt: pick(q, 'resetsAt', 'resetAt', 'resets_at', 'resetTime', 'reset')
      };
    });
    if (!rows.length) { // flat fields on the account itself
      const pct = pick(a, 'usedPercent', 'percentUsed', 'quotaPercent', 'usagePercent');
      const used = pick(a, 'quotaUsed', 'requestsUsed', 'tokensUsed', 'used');
      const limit = pick(a, 'quotaLimit', 'requestLimit', 'tokenLimit', 'limit');
      if (pct != null || (used != null && limit)) rows.push({
        label: 'Quota', used, limit, remaining: pick(a, 'quotaRemaining', 'remaining'),
        pct: Math.max(0, Math.min(100, Math.round(pct != null ? (pct <= 1 ? pct * 100 : pct) : (used / limit) * 100))),
        resetsAt: pick(a, 'resetsAt', 'resetAt', 'quotaResetsAt')
      });
    }
    return rows;
  }
  function normalize(raw) {
    const list = asList(raw, 'accounts', 'items', 'data', 'results');
    const selectedIds = new Set([
      raw?.selectedId, raw?.activeId, raw?.selectedAccountId, raw?.activeAccountId,
      ...(raw?.selected && typeof raw.selected === 'object' ? Object.values(raw.selected) : []),
      ...(raw?.active && typeof raw.active === 'object' ? Object.values(raw.active) : [])
    ].filter(Boolean).map(String));
    return list.map((a, i) => {
      const id = String(pick(a, 'id', 'accountId', 'providerId', 'provider') ?? `account-${i + 1}`);
      const quotas = quotaRows(a);
      const statusRaw = String(pick(a, 'status', 'state', 'health') || '').toLowerCase();
      const paused = a.paused === true || statusRaw === 'paused';
      const exhausted = statusRaw === 'exhausted' || a.exhausted === true ||
        (quotas.length > 0 && quotas.some((q) => q.pct >= 100 || (q.remaining != null && q.remaining <= 0 && q.limit)));
      const status = paused ? 'paused' : exhausted ? 'exhausted'
        : a.enabled === false || statusRaw === 'disabled' ? 'disabled'
        : ['error', 'failed', 'unhealthy'].includes(statusRaw) ? 'error'
        : statusRaw === 'unlinked' ? 'unlinked' : 'ready';
      return {
        raw: a, id, quotas, status, paused, exhausted,
        alias: pick(a, 'label', 'alias', 'name', 'displayName') || id,
        aliasRaw: a.alias || '',
        email: pick(a, 'maskedLabel', 'email', 'accountEmail', 'username', 'account'),
        providerKey: String(pick(a, 'providerId', 'provider', 'poolId', 'accountPool', 'siblingGroup') || 'accounts'),
        providerName: pick(a, 'providerName', 'poolName') ||
          data.providers?.find((pr) => pr.id === pick(a, 'providerId', 'provider'))?.name ||
          pick(a, 'providerId', 'provider', 'accountPool') || 'Accounts',
        source: a.source || '', connected: a.connected === true || statusRaw === 'connected',
        plan: pick(a, 'plan', 'planName', 'tier') || a.subscription?.plan || a.subscription?.tier,
        selected: a.selected === true || a.active === true || a.isActive === true || a.current === true || selectedIds.has(id),
        credits: a.creditsEnabled ?? a.allowCredits ?? a.useCredits ?? true,
        creditBalance: pick(a, 'creditBalance', 'creditsRemaining', 'creditsBalance') ?? (typeof a.credits === 'number' ? a.credits : undefined),
        pauseReason: a.pauseReason || '', pausedUntil: pick(a, 'pausedUntilUnix', 'pausedUntil'),
        failures: a.consecutiveFailures || 0,
        meta: [a.source === 'oauth' ? 'OAuth' : a.source === 'provider' ? 'provider card' : '',
               a.keyCount ? `${a.keyCount} key${a.keyCount === 1 ? '' : 's'}` : '',
               Array.isArray(a.models) && a.models.length ? `${a.models.length} models` : '',
               a.usage?.totalTokens ? `${fmt(a.usage.totalTokens)} tokens used` : '',
               a.adapter || ''].filter(Boolean).join(' · ')
      };
    });
  }

  async function load() {
    const r = await loadEndpoint('/api/accounts', DEMO);
    demo = r.demo || !!data.demo;
    accounts = normalize(demo && r.demo ? DEMO : r.data);
    pools = asList(r.data, 'pools') || [];
    globalCredits = (demo && r.demo ? DEMO : r.data)?.creditsEnabled ?? true;
    loading = false;
  }
  onMount(load);

  const groups = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const byKey = new Map();
    for (const a of accounts) {
      if (!byKey.has(a.providerKey)) byKey.set(a.providerKey, {
        key: a.providerKey, name: a.providerName, accounts: [], shown: [],
        policy: pools.find((p) => String(p.id) === a.providerKey)?.policy || ''
      });
      const g = byKey.get(a.providerKey);
      g.accounts.push(a);
      if (!q || `${a.alias} ${a.email || ''} ${a.id} ${a.providerName} ${a.plan || ''} ${a.status}`.toLowerCase().includes(q)) g.shown.push(a);
    }
    const rank = { ready: 0, error: 1, unlinked: 2, paused: 3, exhausted: 4, disabled: 5 };
    for (const g of byKey.values()) g.shown.sort((x, y) =>
      (y.selected - x.selected) || (rank[x.status] - rank[y.status]) || String(x.alias).localeCompare(String(y.alias)));
    return [...byKey.values()].filter((g) => g.shown.length);
  });
  const counts = $derived({
    total: accounts.length,
    ready: accounts.filter((a) => a.status === 'ready').length,
    paused: accounts.filter((a) => a.status === 'paused').length,
    exhausted: accounts.filter((a) => a.status === 'exhausted').length
  });

  // ---- actions -------------------------------------------------------------
  // Live: call the gateway, then reload so the page shows gateway truth.
  // Demo (endpoint unreachable): apply locally, clearly labelled.
  async function act(key, label, live, applyLocal) {
    if (busy) return false;
    busy = key;
    try {
      if (demo) { applyLocal?.(); toast(`${label} (demo)`); }
      else { await live(); await load(); toast(label); }
      return true;
    } catch (e) {
      toast(`${label} failed: ${e.message}`, true);
      if (!demo) await load().catch(() => {});
      return false;
    } finally { busy = ''; }
  }
  // Try the primary route; only a 404/405 (route not there yet) falls through
  // to the alternate spelling — never a double-apply on a real error.
  async function tryRoutes(calls) {
    let last;
    for (const [method, path, body] of calls) {
      try { return await api.raw(method, path, body); }
      catch (e) { last = e; if (e.status !== 404 && e.status !== 405) throw e; }
    }
    throw last;
  }
  const patchLocal = (id, patch) => { accounts = accounts.map((a) => a.id === id ? normalize([{ ...a.raw, ...patch }])[0] : a); };

  const togglePause = (a) => act(`pause:${a.id}`, a.paused ? `${a.alias} resumed` : `${a.alias} paused`,
    () => api.raw('POST', `/api/accounts/${encodeURIComponent(a.id)}/${a.paused ? 'resume' : 'pause'}`,
      a.paused ? undefined : { reason: 'manual pause' }),
    () => patchLocal(a.id, { paused: !a.paused, status: a.paused ? 'ready' : 'paused', pauseReason: a.paused ? '' : 'manual pause' }));

  const toggleCredits = (a) => act(`credits:${a.id}`, `${a.alias}: credits ${a.credits ? 'off' : 'on'}`,
    () => api.raw('POST', '/api/accounts/credits', { id: a.id, enabled: !a.credits }),
    () => patchLocal(a.id, { creditsEnabled: !a.credits }));
  const toggleGlobalCredits = () => act('credits:global', `Credits ${globalCredits ? 'off' : 'on'} for all accounts`,
    () => api.raw('POST', '/api/accounts/credits', { enabled: !globalCredits }),
    () => { globalCredits = !globalCredits; });

  // POST /api/accounts/:id/use-next selects that account next;
  // POST /api/accounts/use-next rotates to the next usable account overall.
  const selectAccount = (a) => act(`use:${a.id}`, `Now using ${a.alias}`,
    () => api.raw('POST', `/api/accounts/${encodeURIComponent(a.id)}/use-next`),
    () => { accounts = accounts.map((x) => ({ ...x, selected: x.id === a.id, raw: { ...x.raw, selected: x.id === a.id } })); });
  function useNextInGroup(g) {
    const usable = g.accounts.filter((a) => a.status === 'ready');
    if (!usable.length) { toast(`No ready ${g.name} account to switch to`, true); return; }
    const cur = usable.findIndex((a) => a.selected);
    return selectAccount(usable[(cur + 1) % usable.length]);
  }
  const useNext = () => act('next:all', 'Switched to next account',
    () => api.raw('POST', '/api/accounts/use-next', {}),
    () => {
      const usable = accounts.filter((a) => a.status === 'ready');
      if (!usable.length) return;
      const cur = usable.findIndex((a) => a.selected);
      const next = usable[(cur + 1) % usable.length];
      accounts = accounts.map((x) => ({ ...x, selected: x.id === next.id, raw: { ...x.raw, selected: x.id === next.id } }));
    });

  const pauseExhausted = () => act('pause-exhausted',
    counts.exhausted ? `Paused ${counts.exhausted} exhausted account${counts.exhausted === 1 ? '' : 's'}` : 'No exhausted accounts',
    () => api.raw('POST', '/api/accounts/pause-exhausted', {}),
    () => { accounts = accounts.map((a) => a.exhausted && !a.paused
      ? normalize([{ ...a.raw, paused: true, status: 'paused', pauseReason: 'quota exhausted' }])[0] : a); });

  const refreshQuotas = () => act('refresh-quotas', 'Quotas refreshed',
    () => tryRoutes([['POST', '/api/accounts/refresh-quotas', {}], ['POST', '/api/accounts/refresh', {}]]),
    () => {});

  async function saveAlias(a) {
    const alias = editAlias.trim();
    if (!alias || alias === a.alias) { editing = ''; return; }
    editing = '';
    await act(`alias:${a.id}`, `Renamed to “${alias}”`,
      () => tryRoutes([
        ['PATCH', `/api/accounts/${encodeURIComponent(a.id)}`, { alias, label: alias }],
        ['PUT', `/api/accounts/${encodeURIComponent(a.id)}`, { alias, label: alias }]
      ]),
      () => patchLocal(a.id, { alias, label: alias }));
  }

  async function submitAdd() {
    if (!form.provider.trim() && !form.label.trim()) { toast('Give the account a provider or a label', true); return; }
    const body = { providerId: form.provider.trim(), label: form.label.trim() || form.alias.trim(),
      alias: form.alias.trim() || form.label.trim(), email: form.email.trim(), plan: form.plan.trim(),
      ...(form.credits !== '' && !isNaN(Number(form.credits)) ? { credits: Number(form.credits) } : {}) };
    const ok = await act('add', `Account “${body.label || body.providerId}” added`,
      () => api.raw('POST', '/api/accounts', body),
      () => { accounts = [...accounts, ...normalize([{ id: `demo-${Date.now()}`, ...body,
        providerName: body.providerId, status: 'ready', creditsEnabled: true }])]; });
    if (ok) { panel = ''; form = { provider: '', label: '', alias: '', email: '', plan: '', credits: '' }; }
  }

  async function submitImport() {
    const text = importText.trim();
    if (!text) { toast('Paste the accounts JSON to import', true); return; }
    let parsed;
    try { parsed = JSON.parse(text); }
    catch { toast('That is not valid JSON — paste an array or {"accounts":[…]}', true); return; }
    const ok = await act('import', 'Accounts imported',
      () => api.raw('POST', '/api/accounts/import', parsed),
      () => {
        const list = Array.isArray(parsed) ? parsed : parsed?.accounts;
        if (Array.isArray(list)) accounts = [...accounts, ...normalize(list)];
      });
    if (ok) { panel = ''; importText = ''; }
  }

  const resetText = (ts) => {
    if (!ts) return '';
    const t = typeof ts === 'number' ? (ts < 1e12 ? ts * 1000 : ts) : new Date(ts).getTime();
    if (!t || isNaN(t)) return '';
    const mins = Math.round((t - Date.now()) / 60000);
    if (mins <= 0) return 'reset due';
    if (mins < 60) return `resets in ${mins}m`;
    if (mins < 1440) return `resets in ${Math.round(mins / 60)}h`;
    return `resets ${new Date(t).toLocaleDateString()}`;
  };
  const statusPill = { ready: ['', '● Ready'], paused: ['amber', 'Paused'], exhausted: ['pink', 'Exhausted'],
    disabled: ['grey', 'Disabled'], error: ['pink', 'Error'], unlinked: ['amber', 'Not linked'] };
</script>

<div class="toolbar">
  <DemoPill {demo} endpoint="/api/accounts"/>
  <span class="pill grey">{counts.total} accounts</span>
  {#if counts.ready}<span class="pill">{counts.ready} ready</span>{/if}
  {#if counts.paused}<span class="pill amber">{counts.paused} paused</span>{/if}
  {#if counts.exhausted}<span class="pill pink">{counts.exhausted} exhausted</span>{/if}
  <div class="search"><input placeholder="Search accounts…" bind:value={query} aria-label="Search accounts"/></div>
  <button class="btn sm" disabled={!!busy} onclick={refreshQuotas}>{busy === 'refresh-quotas' ? 'Refreshing…' : '↻ Refresh quotas'}</button>
  <button class="btn sm" disabled={!!busy || !counts.exhausted} onclick={pauseExhausted}
    title="Pause every account whose quota is used up">{busy === 'pause-exhausted' ? 'Pausing…' : 'Pause exhausted'}</button>
  <button class="btn sm" disabled={!!busy || !accounts.length} onclick={useNext}
    title="Rotate selection to the next usable account">Use next ⏭</button>
  <label class="credits global" title="Master switch: let accounts spend paid credits">
    <span>Credits</span>
    <button class="toggle sm {globalCredits ? 'on' : ''}" role="switch" aria-checked={globalCredits}
      aria-label="Credits for all accounts" disabled={!!busy} onclick={toggleGlobalCredits}></button>
  </label>
  <button class="btn sm primary" onclick={() => (panel = panel === 'add' ? '' : 'add')}>+ Add account</button>
  <button class="btn sm" onclick={() => (panel = panel === 'import' ? '' : 'import')}>Import</button>
</div>

{#if panel === 'add'}
  <div class="panel">
    <div class="pgrid">
      <label>Provider
        {#if data.providers?.length}
          <select bind:value={form.provider}><option value="">Choose…</option>
            {#each data.providers as p}<option value={p.id}>{p.name} ({p.id})</option>{/each}</select>
        {:else}<input bind:value={form.provider} placeholder="codex, claude, openai…"/>{/if}
      </label>
      <label>Label<input bind:value={form.label} placeholder="Work, Main, Spare…"/></label>
      <label>Alias<input bind:value={form.alias} placeholder="short name (optional)"/></label>
      <label>Email <span class="muted">(shown masked)</span><input bind:value={form.email} placeholder="you@example.com"/></label>
      <label>Plan<input bind:value={form.plan} placeholder="Pro, Plus, Max…"/></label>
      <label>Credits balance<input type="number" min="0" bind:value={form.credits} placeholder="optional"/></label>
    </div>
    <div class="prow">
      <span class="muted small">No keys stored here — the account links to its provider / OAuth sign-in (Providers page). Secret fields are stripped by the gateway.</span>
      <button class="btn sm" onclick={() => (panel = '')}>Cancel</button>
      <button class="btn sm primary" disabled={!!busy} onclick={submitAdd}>{busy === 'add' ? 'Adding…' : 'Add to pool'}</button>
    </div>
  </div>
{:else if panel === 'import'}
  <div class="panel">
    <label>Accounts JSON — an array, or <code>{'{"accounts":[…]}'}</code>, as exported by another gateway
      <textarea rows="6" bind:value={importText} spellcheck="false"
        placeholder={'[{"providerId":"codex","label":"Work","alias":"work","plan":"Plus","credits":25}]'}></textarea></label>
    <div class="prow">
      <span class="muted small">Secret fields (keys/tokens) in the JSON are stripped, never stored.</span>
      <button class="btn sm" onclick={() => (panel = '')}>Cancel</button>
      <button class="btn sm primary" disabled={!!busy} onclick={submitImport}>{busy === 'import' ? 'Importing…' : 'Import accounts'}</button>
    </div>
  </div>
{/if}

{#if loading}
  <div class="card empty">Loading accounts…</div>
{:else if groups.length}
  <div class="groups">
    {#each groups as g (g.key)}
      <section class="group">
        <header class="ghead">
          <b>{g.name}</b>
          <span class="muted small">{g.accounts.length} account{g.accounts.length === 1 ? '' : 's'}{g.policy ? ` · ${g.policy.replaceAll('_', ' ')}` : ''}</span>
          {#if g.accounts.find((a) => a.selected)}
            <span class="muted small">using <b class="sel-name">{g.accounts.find((a) => a.selected).alias}</b></span>
          {/if}
          <button class="btn sm gnext" disabled={!!busy || g.accounts.length < 2} onclick={() => useNextInGroup(g)}
            title="Switch {g.name} to its next ready account">'Use next ⏭'</button>
        </header>
        {#each g.shown as a (a.id)}
          <article class={['arow', {selected: a.selected, dim: a.status === 'paused' || a.status === 'disabled'}]}>
            <span class="avatar" aria-hidden="true">{String(a.alias).slice(0, 1).toUpperCase()}</span>
            <div class="amain">
              <div class="aline">
                {#if editing === a.id}
                  <input class="alias-input" bind:value={editAlias} aria-label="Alias for {a.id}"
                    onkeydown={(e) => { if (e.key === 'Enter') saveAlias(a); if (e.key === 'Escape') editing = ''; }}/>
                  <button class="btn sm primary" disabled={!!busy} onclick={() => saveAlias(a)}>Save</button>
                  <button class="btn sm" onclick={() => (editing = '')}>Cancel</button>
                {:else}
                  <b>{a.alias}</b>
                  <button class="iconbtn" title="Rename (alias)" aria-label="Rename {a.alias}"
                    onclick={() => { editing = a.id; editAlias = a.alias; }}>✎</button>
                {/if}
                {#if a.selected}<span class="pill pink">★ SELECTED</span>{/if}
                {#if a.plan}<span class="pill grey">{a.plan}</span>{/if}
                <span class="pill {statusPill[a.status][0]}">{statusPill[a.status][1]}</span>
                {#if a.failures}<span class="muted small">{a.failures} recent failures</span>{/if}
              </div>
              <div class="muted small asub">
                {a.email || a.id}{#if a.email} · <code>{a.id}</code>{/if}{#if a.meta} · {a.meta}{/if}
                {#if a.paused && a.pauseReason} · {a.pauseReason}{/if}
                {#if a.creditBalance != null} · credits left: {fmt(a.creditBalance)}{/if}
              </div>
              {#if a.quotas.length}
                <div class="quotas">
                  {#each a.quotas as q}
                    <div class="quota">
                      <span class="qlabel">{q.label}</span>
                      <span class="qbar" role="progressbar" aria-valuenow={q.pct ?? 0} aria-valuemin="0" aria-valuemax="100"
                        aria-label="{a.alias} {q.label} quota used">
                        <i class={{warn: q.pct >= 80 && q.pct < 100, full: q.pct >= 100}} style="width:{q.pct ?? 0}%"></i>
                      </span>
                      <span class="qtext">{q.pct != null ? `${q.pct}% used` : '—'}
                        {#if q.used != null && q.limit}· {fmt(q.used)}/{fmt(q.limit)}{:else if q.remaining != null}· {fmt(q.remaining)} left{/if}
                        {#if resetText(q.resetsAt)}· {resetText(q.resetsAt)}{/if}</span>
                    </div>
                  {/each}
                </div>
              {:else}
                <div class="muted small">No quota data yet — hit “Refresh quotas”.</div>
              {/if}
            </div>
            <div class="aactions">
              <label class="credits" title={globalCredits ? 'Let this account spend paid credits when its quota runs out' : 'Credits are off for all accounts (toolbar switch)'}>
                <span>Credits</span>
                <button class="toggle sm {a.credits && globalCredits ? 'on' : ''}" role="switch" aria-checked={!!(a.credits && globalCredits)}
                  aria-label="Use paid credits for {a.alias}" disabled={!!busy || !globalCredits} onclick={() => toggleCredits(a)}></button>
              </label>
              {#if !a.selected}
                <button class="btn sm primary" disabled={!!busy || a.status !== 'ready'} onclick={() => selectAccount(a)}
                  title="Use {a.alias} next">{busy === `use:${a.id}` ? '…' : 'Use ⏭'}</button>
              {/if}
              <button class="btn sm" disabled={!!busy} onclick={() => togglePause(a)}>
                {busy === `pause:${a.id}` ? '…' : a.paused ? '▶ Resume' : '⏸ Pause'}</button>
            </div>
          </article>
        {/each}
      </section>
    {/each}
  </div>
{:else}
  <div class="card empty"><div class="big">◎</div>
    {accounts.length ? `No accounts match “${query}”.` : 'No accounts in the pool yet — add one above, or sign in a provider under Providers.'}
    {#if accounts.length}<br/><button class="btn sm" style="margin-top:10px" onclick={() => (query = '')}>Clear search</button>{/if}
  </div>
{/if}

<p class="muted small foot">Requests use the ★ selected account in each pool and fail over to the next ready one.
  “Pause exhausted” parks used-up accounts until their quota resets; credits let an account keep going on paid balance.</p>

<style>
  .toolbar{display:flex;align-items:center;gap:8px;flex-wrap:wrap;margin-bottom:10px}
  .toolbar .search{width:220px;max-width:100%;margin-left:auto}
  .toolbar .search input{padding:8px 12px 8px 34px}
  .panel{background:#0c0c0c;border:1px solid var(--border);border-radius:14px;padding:14px;margin-bottom:12px}
  .pgrid{display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:10px}
  .panel label{margin:0}
  .panel input,.panel select,.panel textarea{width:100%;margin-top:5px;padding:8px 11px}
  .panel textarea{font-family:ui-monospace,monospace;font-size:12.5px;resize:vertical}
  .prow{display:flex;align-items:center;gap:8px;flex-wrap:wrap;margin-top:12px}
  .prow .muted{margin-right:auto}
  .groups{display:flex;flex-direction:column;gap:10px}
  .group{background:var(--panel);border:1px solid var(--border);border-radius:14px;overflow:hidden}
  .ghead{display:flex;align-items:center;gap:10px;padding:8px 14px;background:#0c0c0c;flex-wrap:wrap}
  .ghead b{font-size:14px}
  .sel-name{color:#ff6b74}
  .gnext{margin-left:auto}
  .arow{display:flex;gap:12px;padding:11px 14px;border-top:1px solid var(--border-soft);align-items:flex-start}
  .arow:hover{background:#131313}
  .arow.selected{background:rgba(229,9,20,.05);box-shadow:inset 3px 0 0 var(--accent)}
  .arow.dim{opacity:.55}
  .avatar{width:34px;height:34px;flex:none;border-radius:50%;background:#262626;color:#fff;
    display:grid;place-items:center;font-weight:700;font-size:14px}
  .arow.selected .avatar{background:var(--accent)}
  .amain{flex:1;min-width:0}
  .aline{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
  .aline b{font-size:14.5px}
  .aline .iconbtn{padding:2px 5px;font-size:12px}
  .alias-input{width:180px;padding:5px 10px}
  .asub{margin-top:2px;overflow-wrap:anywhere}
  .quotas{display:flex;flex-direction:column;gap:5px;margin-top:8px;max-width:560px}
  .quota{display:flex;align-items:center;gap:10px;font-size:12.5px}
  .qlabel{width:64px;flex:none;color:var(--muted);font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .qbar{flex:1;height:7px;border-radius:99px;background:#262626;overflow:hidden;min-width:70px}
  .qbar i{display:block;height:100%;background:var(--accent);border-radius:99px;transition:width .25s}
  .qbar i.warn{background:var(--amber)}
  .qbar i.full{background:#ff2e3a}
  .qtext{color:var(--muted);font-variant-numeric:tabular-nums;white-space:nowrap}
  .aactions{display:flex;flex-direction:column;align-items:flex-end;gap:8px;flex:none}
  .credits{display:flex;align-items:center;gap:8px;margin:0;font-size:12.5px;color:var(--muted);cursor:pointer}
  .credits.global{border:1px solid var(--border);border-radius:9px;padding:5px 10px;background:var(--panel2)}
  .toggle.sm{width:40px;height:23px}
  .toggle.sm::after{width:15px;height:15px}
  .toggle.sm.on::after{left:20px}
  .foot{margin-top:10px}
  @media(max-width:760px){
    .toolbar .search{margin-left:0;flex:1}
    .arow{flex-wrap:wrap}
    .aactions{flex-direction:row;align-items:center;width:100%;justify-content:flex-end}
    .qtext{white-space:normal}
  }
</style>
