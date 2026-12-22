<script>
  import { onMount } from 'svelte';
  import { loadAll } from './lib/api.js';
  import { t, locale, LOCALES } from './lib/i18n.js';
  import MuseAI from './pages/MuseAI.svelte';
  import Overview from './pages/Overview.svelte';
  import Providers from './pages/Providers.svelte';
  import Models from './pages/Models.svelte';
  import Combos from './pages/Combos.svelte';
  import Usage from './pages/Usage.svelte';
  import Clients from './pages/Clients.svelte';
  import Keys from './pages/Keys.svelte';
  import Playground from './pages/Playground.svelte';
  import Testing from './pages/Testing.svelte';
  import Connections from './pages/Connections.svelte';
  import Bridges from './pages/Bridges.svelte';
  import RemoteLink from './pages/RemoteLink.svelte';
  import Sessions from './pages/Sessions.svelte';
  import Subagents from './pages/Subagents.svelte';
  import Logs from './pages/Logs.svelte';
  import Debug from './pages/Debug.svelte';
  import Advisor from './pages/Advisor.svelte';
  import Storage from './pages/Storage.svelte';
  import Startup from './pages/Startup.svelte';
  import Profiles from './pages/Profiles.svelte';
  import Compatibility from './pages/Compatibility.svelte';
  import Tray from './pages/Tray.svelte';
  import Advanced from './pages/Advanced.svelte';
  import Settings from './pages/Settings.svelte';
  import Catalog from './pages/Catalog.svelte';
  import Accounts from './pages/Accounts.svelte';
  import Importers from './pages/Importers.svelte';
  import Protocols from './pages/Protocols.svelte';
  import Messaging from './pages/Messaging.svelte';
  import Delegation from './pages/Delegation.svelte';
  import Lab from './pages/Lab.svelte';
  import RemoteWorkspace from './pages/RemoteWorkspace.svelte';

  // [id, i18n key, icon, subtitle]
  const SECTIONS = [
    ['main', [
      ['museai', 'MuseAI', '✦', 'Built-in muse.ai — chat, image, video and 1,298 voices'],
      ['overview', 'overview', '▦', 'Local gateway status and API activity at a glance'],
      ['providers', 'providers', '⬡', 'Manage upstream AI providers and local endpoints'],
      ['models', 'models', '▣', 'Every model your gateway can route to'],
      ['combos', 'combos', '⧉', 'One model name backed by several providers'],
      ['usage', 'usage', '📈', 'Requests, tokens, cost, quota and pricing'],
      ['clients', 'clients', '👥', 'Who is calling your gateway, per client'],
      ['playground', 'playground', '💬', 'Chat with any model through your gateway'],
      ['testing', 'testing', '⚡', 'Provider & model connectivity, latency and ping tests']
    ]],
    ['connect', [
      ['connections', 'connections', '⇄', 'Connected clients and integrations'],
      ['bridges', 'bridges', '⌘', 'Connect any client or coding tool'],
      ['remote', 'remote', '🔗', 'Reach this gateway from anywhere, privately'],
      ['keys', 'keys', '🔑', 'Keys clients use to call this gateway']
    ]],
    ['operate', [
      ['sessions', 'sessions', '◐', 'Live and past conversations through the gateway'],
      ['subagents', 'subagents', '✧', 'Agent tree, tasks and token spend'],
      ['logs', 'logs', '☰', 'Recent gateway activity'],
      ['debug', 'debug', '🐞', 'Memory, API explorer, telemetry and lab'],
      ['advisor', 'advisor', '💡', 'Cost, quota and reliability recommendations']
    ]],
    ['system', [
      ['storage', 'storage', '▤', 'Disk usage, retention, backup and import'],
      ['startup', 'startup', '⏻', 'Launch at login and the background service'],
      ['profiles', 'profiles', '⇶', 'Rules that decide where requests go'],
      ['compatibility', 'compatibility', '✓', 'Client × format support matrix'],
      ['tray', 'tray', '▾', 'Menu bar / system tray icon and notifications'],
      ['advanced', 'advanced', '⚒', 'Timeouts, flags, plugins and raw config'],
      ['settings', 'settings', '⚙', 'Default model, host, port and more'],
      ['catalog', 'catalog', '✦', 'Model catalog, context windows, effort ladders and free models'],
      ['accounts', 'accounts', '✦', 'OAuth accounts, key pools, placement and auto-pause'],
      ['importers', 'importers', '✦', 'Read-only import of other tool configs'],
      ['protocols', 'protocols', '✦', 'Ingress x upstream protocol contract matrix'],
      ['messaging', 'messaging', '✦', 'Agent session messaging queue and receipts'],
      ['delegation', 'delegation', '✦', 'External-agent delegation tasks'],
      ['lab', 'lab', '✦', 'Compatibility lab evidence runs'],
      ['workspace', 'workspace', '✦', 'Remote workspace identity and executor grants']
    ]]
  ];
  const PAGES = SECTIONS.flatMap(([, items]) => items);
  const parseHash = () => location.hash.replace('#/', '').split('/')[0];
  let page = $state(PAGES.some((p) => p[0] === parseHash()) ? parseHash() : 'overview');
  let data = $state(null), toastMsg = $state(''), toastErr = $state(false), toastTimer;
  let search = $state(''), pgModel = $state(''), navOpen = $state(false);
  let theme = $state(typeof localStorage !== 'undefined' && localStorage.getItem('ulg-theme') === 'classic' ? 'classic' : 'glass');
  const meta = $derived(PAGES.find((p) => p[0] === page) || PAGES[0]);
  const origin = location.origin.startsWith('http') ? location.origin : 'http://127.0.0.1:20200';

  $effect(() => {
    document.documentElement.dataset.theme = theme;
    try { localStorage.setItem('ulg-theme', theme); } catch { /* noop */ }
  });
  function go(p, model) {
    if (model) pgModel = model;
    page = p; navOpen = false;
    if (parseHash() !== p) location.hash = `/${p}`;
    window.scrollTo({ top: 0 });
    document.getElementById('main')?.focus({ preventScroll: true });
  }
  function toast(msg, err = false) {
    toastMsg = msg; toastErr = err;
    clearTimeout(toastTimer); toastTimer = setTimeout(() => (toastMsg = ''), 3600);
  }
  async function refresh() { data = await loadAll(); }
  onMount(() => {
    refresh();
    const onHash = () => { const p = parseHash(); if (PAGES.some((x) => x[0] === p)) page = p; };
    addEventListener('hashchange', onHash);
    const onKey = (e) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault(); document.getElementById('global-search')?.focus();
      }
      if (e.key === 'Escape') navOpen = false;
    };
    addEventListener('keydown', onKey);
    return () => { removeEventListener('hashchange', onHash); removeEventListener('keydown', onKey); };
  });
  // Arrow-key navigation through the sidebar (roving focus, Home/End too).
  function navKeys(e) {
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key)) return;
    const btns = [...e.currentTarget.querySelectorAll('button[data-nav]')];
    const i = btns.indexOf(document.activeElement);
    if (i < 0) return;
    e.preventDefault();
    const next = e.key === 'Home' ? 0 : e.key === 'End' ? btns.length - 1
      : (i + (e.key === 'ArrowDown' ? 1 : -1) + btns.length) % btns.length;
    btns[next].focus();
  }
  function doSearch(e) {
    if (e.key !== 'Enter' || !data) return;
    const q = search.toLowerCase().trim();
    if (!q) return;
    const pageHit = PAGES.find((p) => p[0].includes(q) || $t(p[1]).toLowerCase().includes(q));
    if (data.models.some((m) => m.id.toLowerCase().includes(q))) go('models');
    else if (data.providers.some((p) => p.name.toLowerCase().includes(q))) go('providers');
    else if (pageHit) go(pageHit[0]);
    else go('logs');
  }
  const badge = (id) => !data ? null
    : id === 'providers' ? data.providers.length
    : id === 'models' ? data.models.length
    : id === 'keys' ? data.keys.length : null;
</script>

<a class="skip-link" href="#main">{$t('skip')}</a>
<div class="shell">
  {#if navOpen}
    <button class="scrim" aria-label={$t('close')} onclick={() => (navOpen = false)}></button>
  {/if}
  <aside class="side {navOpen ? 'open' : ''}" aria-label="Sidebar">
    <div class="brand"><div class="logo" aria-hidden="true">U</div>
      <div><b>Urmate</b><span>Local Gateway</span></div>
      {#if data?.overview?.version}<span class="ver">v{data.overview.version}</span>{/if}
    </div>
    <div class="workspace"><b>local-workspace</b><span>{origin.replace(/^https?:\/\//, '')}</span></div>
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (arrow-key roving focus for nav buttons) -->
    <nav class="nav" aria-label="Primary" onkeydown={navKeys}>
      {#each SECTIONS as [section, items]}
        <div class="nav-sec" aria-hidden="true">{$t(section)}</div>
        {#each items as [id, key, ico]}
          <button data-nav class={page === id ? 'active' : ''} aria-current={page === id ? 'page' : undefined}
            onclick={() => go(id)}>
            <span class="ico" aria-hidden="true">{ico}</span>{$t(key)}
            {#if id === 'museai'}<span class="badge">NEW</span>{:else if badge(id) != null}<span class="badge">{badge(id)}</span>{/if}
          </button>
        {/each}
      {/each}
    </nav>
    <div class="side-foot">
      <div class="status-card" role="status">
        <span class="dot {data?.demo ? 'off' : ''}"></span>
        <b>{!data ? $t('connecting') : data.demo ? $t('demoData') : $t('gatewayOnline')}</b>
        <span>{origin}</span>
        {#if data && !data.demo}<span>{data.providers.filter(p => p.enabled).length} providers · {data.models.filter(m => m.enabled !== false).length} models</span>{/if}
      </div>
      <div class="owner"><div class="avatar" aria-hidden="true">G</div>
        <div><b>Gaurav Kumar Yadav</b><span><a href="https://urmate.tech" target="_blank" rel="noreferrer">urmate.tech</a></span></div>
      </div>
    </div>
  </aside>

  <main class="main" id="main" tabindex="-1">
    <div class="topbar">
      <button class="btn hamburger" aria-label={$t('menu')} aria-expanded={navOpen}
        onclick={() => (navOpen = !navOpen)}>☰</button>
      <div><h1>{$t(meta[1])}</h1><p>{meta[3]}</p></div>
      <div class="top-actions">
        <div class="search">
          <input id="global-search" placeholder="{$t('search')}  ⌘K" bind:value={search} onkeydown={doSearch}
            aria-label={$t('search')}/>
        </div>
        <select class="locale-select" bind:value={$locale} aria-label={$t('language')}>
          {#each LOCALES as [code, label]}<option value={code}>{label}</option>{/each}
        </select>
        <button class="btn" aria-pressed={theme === 'classic'}
          title={theme === 'classic' ? $t('glass') : $t('classic')}
          onclick={() => (theme = theme === 'classic' ? 'glass' : 'classic')}>
          {theme === 'classic' ? '✦' : '▤'}<span class="sr-only">{theme === 'classic' ? $t('glass') : $t('classic')}</span>
        </button>
        <button class="btn" onclick={refresh} title={$t('refresh')} aria-label={$t('refresh')}>↻</button>
        <button class="btn primary" onclick={() => go('playground')}>+ {$t('newRequest')}</button>
      </div>
    </div>

    {#if !data}
      <div class="card empty" style="padding:90px 20px" role="status"><div class="big">✦</div>{$t('loading')}</div>
    {:else}
      {#if data.demo}
        <div class="banner" role="status">⚠ <span><b>{$t('demoData')}</b> — the gateway API is unreachable from here, so sample data is shown and changes stay in this tab. Start the gateway and hit ↻ for live data.</span></div>
      {/if}
      {#key page}<svelte:boundary>
        {#if page === 'museai'}<MuseAI {data} {toast} {refresh}/>
        {:else if page === 'overview'}<Overview {data} {go} {toast}/>
        {:else if page === 'providers'}<Providers {data} {toast} {refresh}/>
        {:else if page === 'models'}<Models {data} {toast} {refresh} {go}/>
        {:else if page === 'combos'}<Combos {data} {toast}/>
        {:else if page === 'usage'}<Usage {data} {toast}/>
        {:else if page === 'clients'}<Clients {data} {toast} {go}/>
        {:else if page === 'keys'}<Keys {data} {toast} {refresh}/>
        {:else if page === 'playground'}<Playground {data} {toast} initialModel={pgModel}/>
        {:else if page === 'testing'}<Testing {data} {toast}/>
        {:else if page === 'connections'}<Connections {data} {toast} {go}/>
        {:else if page === 'bridges'}<Bridges {data} {toast}/>
        {:else if page === 'remote'}<RemoteLink {data} {toast} {go}/>
        {:else if page === 'sessions'}<Sessions {data} {toast}/>
        {:else if page === 'subagents'}<Subagents {data} {toast}/>
        {:else if page === 'logs'}<Logs {data} {toast}/>
        {:else if page === 'debug'}<Debug {data} {toast}/>
        {:else if page === 'advisor'}<Advisor {data} {toast} {go}/>
        {:else if page === 'storage'}<Storage {data} {toast}/>
        {:else if page === 'startup'}<Startup {data} {toast}/>
        {:else if page === 'profiles'}<Profiles {data} {toast}/>
        {:else if page === 'compatibility'}<Compatibility {data} {toast} {go}/>
        {:else if page === 'tray'}<Tray {data} {toast} {go}/>
        {:else if page === 'advanced'}<Advanced {data} {toast} {refresh}/>
        {:else if page === 'settings'}<Settings {data} {toast} {refresh}/>
        {:else if page === 'catalog'}<Catalog {data} {toast}/>
        {:else if page === 'accounts'}<Accounts {data} {toast}/>
        {:else if page === 'importers'}<Importers {data} {toast}/>
        {:else if page === 'protocols'}<Protocols {data} {toast}/>
        {:else if page === 'messaging'}<Messaging {data} {toast}/>
        {:else if page === 'delegation'}<Delegation {data} {toast}/>
        {:else if page === 'lab'}<Lab {data} {toast}/>
        {:else if page === 'workspace'}<RemoteWorkspace {data} {toast}/>{/if}
        {#snippet failed(error, reset)}
          <div class="card empty" role="alert">
            <div class="big">⚠</div>
            <b>{$t('somethingWrong')}</b>
            <p class="muted small mono" style="word-break:break-all">{error?.message || error}</p>
            <div class="row" style="justify-content:center;margin-top:14px">
              <button class="btn primary sm" onclick={reset}>{$t('retry')}</button>
              <button class="btn sm" onclick={() => { reset(); go('overview'); }}>{$t('overview')}</button>
            </div>
          </div>
        {/snippet}
      </svelte:boundary>{/key}
      <p class="muted small" style="text-align:center;margin-top:36px">
        Urmate Local Gateway · by Gaurav Kumar Yadav · <a href="https://urmate.tech" target="_blank" rel="noreferrer">urmate.tech</a> · {$t('runsLocally')}
      </p>
    {/if}
  </main>
</div>
{#if toastMsg}<div class="toast {toastErr ? 'err' : ''}" role="status" aria-live="polite">{toastMsg}</div>{/if}
