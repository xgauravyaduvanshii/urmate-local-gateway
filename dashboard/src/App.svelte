<script>
  import { onMount } from 'svelte';
  import { loadAll } from './lib/api.js';
  import Overview from './pages/Overview.svelte';
  import Providers from './pages/Providers.svelte';
  import Models from './pages/Models.svelte';
  import Keys from './pages/Keys.svelte';
  import Logs from './pages/Logs.svelte';
  import Playground from './pages/Playground.svelte';
  import Bridges from './pages/Bridges.svelte';
  import Settings from './pages/Settings.svelte';

  const PAGES = [
    ['overview', 'Overview', '▦', 'Local gateway status and API activity at a glance'],
    ['providers', 'Providers', '⬡', 'Manage upstream AI providers and local endpoints'],
    ['models', 'Models', '▣', 'Every model your gateway can route to'],
    ['keys', 'API Keys', '🔑', 'Keys clients use to call this gateway'],
    ['playground', 'Playground', '✦', 'Stream a chat through your gateway'],
    ['bridges', 'Bridges', '⇄', 'Connect any client or coding tool'],
    ['logs', 'Logs', '☰', 'Recent gateway activity'],
    ['settings', 'Settings', '⚙', 'Default model, host, port and more']
  ];
  let page = $state(location.hash.replace('#/', '') || 'overview');
  let data = $state(null), toastMsg = $state(''), toastErr = $state(false), toastTimer;
  let search = $state(''), pgModel = $state('');
  const meta = $derived(PAGES.find((p) => p[0] === page) || PAGES[0]);
  const origin = location.origin.startsWith('http') ? location.origin : 'http://127.0.0.1:20200';

  function go(p, model) {
    if (model) pgModel = model;
    page = p; location.hash = `/${p}`; window.scrollTo({ top: 0 });
  }
  function toast(msg, err = false) {
    toastMsg = msg; toastErr = err;
    clearTimeout(toastTimer); toastTimer = setTimeout(() => (toastMsg = ''), 3600);
  }
  async function refresh() { data = await loadAll(); }
  onMount(() => {
    refresh();
    const onHash = () => { const p = location.hash.replace('#/', ''); if (PAGES.some((x) => x[0] === p)) page = p; };
    addEventListener('hashchange', onHash);
    const onKey = (e) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); document.getElementById('global-search')?.focus(); }
    };
    addEventListener('keydown', onKey);
    return () => { removeEventListener('hashchange', onHash); removeEventListener('keydown', onKey); };
  });
  function doSearch(e) {
    if (e.key !== 'Enter' || !data) return;
    const q = search.toLowerCase();
    if (data.models.some((m) => m.id.toLowerCase().includes(q))) go('models');
    else if (data.providers.some((p) => p.name.toLowerCase().includes(q))) go('providers');
    else go('logs');
  }
</script>

<div class="shell">
  <aside class="side">
    <div class="brand"><div class="logo">U</div>
      <div><b>Urmate</b><span>Local Gateway</span></div>
      {#if data?.overview?.version}<span class="ver">v{data.overview.version}</span>{/if}
    </div>
    <div class="workspace"><b>local-workspace</b><span>{origin.replace(/^https?:\/\//, '')}</span></div>
    <nav class="nav">
      {#each PAGES as [id, label, ico]}
        <button class={page === id ? "active" : ""} onclick={() => go(id)}>
          <span class="ico">{ico}</span>{label}
          {#if id === 'providers' && data}<span class="badge">{data.providers.length}</span>{/if}
          {#if id === 'models' && data}<span class="badge">{data.models.length}</span>{/if}
        </button>
      {/each}
    </nav>
    <div class="side-foot">
      <div class="status-card">
        <span class="dot {data?.demo ? 'off' : ''}"></span> <b>{!data ? 'Connecting…' : data.demo ? 'Demo mode' : 'Gateway Online'}</b>
        <span>{origin}</span>
        {#if data && !data.demo}<span>{data.providers.filter(p => p.enabled).length} providers · {data.models.filter(m => m.enabled !== false).length} models</span>{/if}
      </div>
      <div class="owner"><div class="avatar">G</div>
        <div><b>Gaurav Kumar Yadav</b><span><a href="https://urmate.tech" target="_blank" rel="noreferrer">urmate.tech</a></span></div>
      </div>
    </div>
  </aside>

  <main class="main">
    <div class="topbar">
      <div><h1>{meta[1]}</h1><p>{meta[3]}</p></div>
      <div class="top-actions">
        <div class="search"><input id="global-search" placeholder="Search models, providers, logs…  ⌘K" bind:value={search} onkeydown={doSearch}/></div>
        <button class="btn" onclick={refresh} title="Reload from gateway">↻</button>
        <button class="btn primary" onclick={() => go('playground')}>+ New Request</button>
      </div>
    </div>

    {#if !data}
      <div class="card empty" style="padding:90px 20px"><div class="big">✦</div>Loading Urmate Local Gateway…</div>
    {:else}
      {#if data.demo}
        <div class="banner">⚠ <span><b>Demo data</b> — the gateway API is unreachable from here, so sample data is shown and changes stay in this tab. Start the gateway and hit ↻ for live data.</span></div>
      {/if}
      {#if page === 'overview'}<Overview {data} {go}/>
      {:else if page === 'providers'}<Providers {data} {toast} {refresh}/>
      {:else if page === 'models'}<Models {data} {toast} {refresh} {go}/>
      {:else if page === 'keys'}<Keys {data} {toast} {refresh}/>
      {:else if page === 'playground'}<Playground {data} {toast} initialModel={pgModel}/>
      {:else if page === 'bridges'}<Bridges {data} {toast}/>
      {:else if page === 'logs'}<Logs {data} {toast}/>
      {:else if page === 'settings'}<Settings {data} {toast} {refresh}/>{/if}
      <p class="muted small" style="text-align:center;margin-top:36px">
        Urmate Local Gateway · by Gaurav Kumar Yadav · <a href="https://urmate.tech" target="_blank" rel="noreferrer">urmate.tech</a> · runs 100% locally
      </p>
    {/if}
  </main>
</div>
{#if toastMsg}<div class="toast {toastErr ? 'err' : ''}">{toastMsg}</div>{/if}
