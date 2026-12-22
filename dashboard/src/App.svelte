<script>
  import { onMount, untrack } from 'svelte';
  import { loadAll } from './lib/api.js';
  import { t, locale, LOCALES } from './lib/i18n.js';
  import MuseAI from './pages/MuseAI.svelte';
  import GeminiWeb from './pages/GeminiWeb.svelte';
  import ChatGptWeb from './pages/ChatGptWeb.svelte';
  import ClaudeWeb from './pages/ClaudeWeb.svelte';
  import GrokWeb from './pages/GrokWeb.svelte';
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

  // Compact grouped navigation (reference-style): a short Everyday list,
  // web providers nested under Providers, and everything else behind two
  // collapsible sections — every page stays reachable, few top-level rows.
  // Item: { id, key (i18n), sub, children? } — children render indented
  // behind a chevron on the parent row; the parent row itself navigates.
  const item = (id, key, sub, children) => ({ id, key, sub, children });
  const SECTIONS = [
    { id: 'everyday', collapsible: false, items: [
      item('overview', 'home', 'Local gateway status and API activity at a glance'),
      item('playground', 'playground', 'Chat with any model through your gateway'),
      item('profiles', 'route', 'Rules that decide where requests go', [
        item('combos', 'combos', 'One model name backed by several providers')
      ]),
      item('providers', 'providers', 'Manage upstream AI providers and local endpoints', [
        item('museai', 'MuseAI', 'Built-in muse.ai — chat, image, video and 1,298 voices'),
        item('geminiweb', 'Gemini Web', 'Built-in gemini.google.com — your session as an OpenAI provider'),
        item('chatgptweb', 'ChatGPT Web', 'Built-in chatgpt.com — your session as an OpenAI provider'),
        item('claudeweb', 'Claude Web', 'Built-in claude.ai — your session as an OpenAI provider'),
        item('grokweb', 'Grok Web', 'Built-in grok.com — your session as an OpenAI provider')
      ]),
      item('models', 'models', 'Every model your gateway can route to'),
      item('accounts', 'accountsLimits', 'OAuth accounts, key pools, placement and auto-pause'),
      item('subagents', 'subagents', 'Agent tree, tasks and token spend'),
      item('usage', 'usageLogs', 'Requests, tokens, cost, quota and pricing', [
        item('logs', 'logs', 'Recent gateway activity'),
        item('sessions', 'sessions', 'Live and past conversations through the gateway')
      ]),
      item('remote', 'remote', 'Reach this gateway from anywhere, privately')
    ]},
    { id: 'fineTuning', collapsible: true, items: [
      item('debug', 'proxyDetails', 'Memory, API explorer, telemetry and lab'),
      item('advisor', 'advisor', 'Cost, quota and reliability recommendations'),
      item('settings', 'allSettings', 'Default model, host, port and more'),
      item('advanced', 'advanced', 'Timeouts, flags, plugins and raw config'),
      item('catalog', 'catalog', 'Model catalog, context windows, effort ladders and free models'),
      item('protocols', 'protocols', 'Ingress x upstream protocol contract matrix'),
      item('compatibility', 'compatibility', 'Client × format support matrix'),
      item('lab', 'lab', 'Compatibility lab evidence runs')
    ]},
    { id: 'moreTools', collapsible: true, items: [
      item('connections', 'connections', 'Connected clients and integrations'),
      item('bridges', 'bridges', 'Connect any client or coding tool'),
      item('clients', 'clients', 'Who is calling your gateway, per client'),
      item('keys', 'keys', 'Keys clients use to call this gateway'),
      item('testing', 'testing', 'Provider & model connectivity, latency and ping tests'),
      item('messaging', 'messaging', 'Agent session messaging queue and receipts'),
      item('delegation', 'delegation', 'External-agent delegation tasks'),
      item('workspace', 'workspace', 'Remote workspace identity and executor grants'),
      item('storage', 'storage', 'Disk usage, retention, backup and import'),
      item('startup', 'startup', 'Launch at login and the background service'),
      item('tray', 'tray', 'Menu bar / system tray icon and notifications'),
      item('importers', 'importers', 'Read-only import of other tool configs')
    ]}
  ];
  const flattenItems = (items) => items.flatMap((i) => [i, ...flattenItems(i.children || [])]);
  const PAGES = SECTIONS.flatMap((s) => flattenItems(s.items));
  const parseHash = () => location.hash.replace('#/', '').split('/')[0];
  let page = $state(PAGES.some((p) => p.id === parseHash()) ? parseHash() : 'overview');
  let data = $state(null), toastMsg = $state(''), toastErr = $state(false), toastTimer;
  let search = $state(''), pgModel = $state(''), navOpen = $state(false);
  let theme = $state(typeof localStorage !== 'undefined' && localStorage.getItem('ulg-theme') === 'classic' ? 'classic' : 'glass');
  const meta = $derived(PAGES.find((p) => p.id === page) || PAGES[0]);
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
    const onHash = () => { const p = parseHash(); if (PAGES.some((x) => x.id === p)) page = p; };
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
    const pageHit = PAGES.find((p) => p.id.includes(q) || $t(p.key).toLowerCase().includes(q));
    if (data.models.some((m) => m.id.toLowerCase().includes(q))) go('models');
    else if (data.providers.some((p) => p.name.toLowerCase().includes(q))) go('providers');
    else if (pageHit) go(pageHit.id);
    else go('logs');
  }
  const badge = (id) => !data ? null
    : id === 'providers' ? data.providers.length
    : id === 'models' ? data.models.length
    : id === 'keys' ? data.keys.length : null;

  // ---- Self-update (sidebar foot): check -> confirm -> download/apply ->
  // restart -> poll /healthz. Backend: /api/update/{check,download-apply,
  // progress,restart}; progress stages drive the bar.
  let upd = $state({ stage: 'idle', percent: 0, latest: '', current: '',
    asset: null, error: '', note: '', manualInstallUrl: '' });
  let updBusy = $derived(['checking', 'downloading', 'verifying', 'extracting',
    'applying', 'restarting'].includes(upd.stage));
  const updVersion = $derived(data?.overview?.version || upd.current || '');
  async function updFetch(path, opts) {
    const res = await fetch(path, { headers: { 'content-type': 'application/json' }, ...opts });
    const body = await res.json().catch(() => null);
    if (!res.ok) {
      const err = new Error(body?.error?.message || body?.message || `HTTP ${res.status}`);
      // Structured manual-install fallback from the gateway (403
      // install-permission errors carry it beside the message).
      err.manualInstallUrl = body?.manualInstallUrl || '';
      throw err;
    }
    return body;
  }
  async function checkUpdate() {
    if (data?.demo) { toast('Demo data — start the gateway to check for updates', true); return; }
    upd = { ...upd, stage: 'checking', percent: 0, error: '', note: '' };
    try {
      const r = await updFetch('/api/update/check');
      upd = { ...upd, current: r.current || '', latest: r.latest || '',
        asset: r.asset || null, note: r.note || '',
        manualInstallUrl: r.manualInstallUrl || upd.manualInstallUrl,
        stage: r.updateAvailable ? 'available' : 'uptodate' };
      if (r.updateAvailable && !r.asset) {
        upd = { ...upd, stage: 'error',
          error: r.note || 'No release asset matches this platform' };
      }
    } catch (e) { upd = { ...upd, stage: 'error', error: e.message,
      manualInstallUrl: e.manualInstallUrl || upd.manualInstallUrl }; }
  }
  async function applyUpdate() {
    upd = { ...upd, stage: 'downloading', percent: 0, error: '' };
    try {
      await updFetch('/api/update/download-apply', { method: 'POST', body: '{}' });
      for (let i = 0; i < 600; i++) {
        await new Promise((r) => setTimeout(r, 700));
        const p = await updFetch('/api/update/progress');
        upd = { ...upd, stage: p.stage, percent: p.percent || 0,
          latest: p.version || upd.latest, error: p.error || '',
          manualInstallUrl: p.manualInstallUrl || upd.manualInstallUrl };
        if (p.stage === 'done') return restartGateway();
        if (p.stage === 'error') throw new Error(p.error || 'Update failed');
      }
      throw new Error('Update timed out — check gateway logs');
    } catch (e) { upd = { ...upd, stage: 'error', error: e.message,
      manualInstallUrl: e.manualInstallUrl || upd.manualInstallUrl }; }
  }
  async function restartGateway(force = false) {
    upd = { ...upd, stage: 'restarting', percent: 100, error: '' };
    try {
      await updFetch('/api/update/restart',
        { method: 'POST', body: JSON.stringify({ force }) });
    } catch (e) {
      // Dev builds refuse without force; offer the explicit override.
      upd = { ...upd, stage: 'applied', error: e.message };
      return;
    }
    // Poll health until the new binary answers (it waits for the old
    // process to release the port, so brief downtime is expected).
    for (let i = 0; i < 90; i++) {
      await new Promise((r) => setTimeout(r, 1000));
      try {
        const h = await updFetch('/healthz');
        if (h?.version && (!upd.latest || h.version === upd.latest || i > 5)) {
          upd = { stage: 'uptodate', percent: 0, latest: h.version,
            current: h.version, asset: null, error: '', note: '' };
          toast(`Updated — gateway v${h.version} is running`);
          refresh();
          return;
        }
      } catch { /* still restarting */ }
    }
    upd = { ...upd, stage: 'error',
      error: 'Gateway did not come back after restart — check update-restart.log in the gateway home, or roll back with: ulg update --rollback' };
  }
  // Manual fallback when automatic install cannot write (permissions,
  // read-only install dir, …): the gateway's manualInstallUrl first —
  // it points at the release page with the per-user NSIS installer,
  // whereas upd.asset is the bare gateway tarball, which does not fix
  // a per-machine desktop install. Derived links are last resorts.
  const updManualUrl = $derived(
    upd.manualInstallUrl
    || upd.asset?.downloadUrl || upd.asset?.url || upd.asset?.browserDownloadUrl
    || upd.asset?.browser_download_url
    || (upd.latest
      ? `https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases/tag/v${upd.latest}`
      : 'https://github.com/xgauravyaduvanshii/urmate-local-gateway/releases/latest'));
  const updPermHint = $derived(/permission|denied|read-only|readonly|eacces|eperm|not permitted/i
    .test(upd.error || ''));
  const updLabel = $derived(
    upd.stage === 'checking' ? 'Checking for updates…'
    : upd.stage === 'available' ? `Update available: v${upd.latest}`
    : upd.stage === 'confirm' ? `Update to v${upd.latest}?`
    : upd.stage === 'uptodate' ? `Up to date${updVersion ? ` (v${updVersion})` : ''}`
    : upd.stage === 'applied' ? `v${upd.latest} applied — restart to finish`
    : upd.stage === 'error' ? 'Update failed'
    : updBusy ? `${upd.stage[0].toUpperCase()}${upd.stage.slice(1)}… ${upd.percent}%`
    : `Check for updates${updVersion ? ` · v${updVersion}` : ''}`);

  // Sidebar icons: one monochrome outline set (24x24, stroke = currentColor).
  const ICONS = {
    museai: '<path d="M12 3l1.9 5.4L19.5 10l-5.6 1.9L12 17.5l-1.9-5.6L4.5 10l5.6-1.6z"/><path d="M19 15.5l.8 2.2 2.2.8-2.2.8L19 21.5l-.8-2.2-2.2-.8 2.2-.8z"/>',
    overview: '<rect x="3.5" y="3.5" width="7" height="7" rx="1.5"/><rect x="13.5" y="3.5" width="7" height="7" rx="1.5"/><rect x="3.5" y="13.5" width="7" height="7" rx="1.5"/><rect x="13.5" y="13.5" width="7" height="7" rx="1.5"/>',
    providers: '<path d="M12 3l7.8 4.5v9L12 21l-7.8-4.5v-9z"/><circle cx="12" cy="12" r="3"/>',
    models: '<path d="M12 3l8 4.5v9L12 21l-8-4.5v-9z"/><path d="M4 7.5l8 4.5 8-4.5M12 12v9"/>',
    combos: '<path d="M12 3.5l9 4.8-9 4.8-9-4.8z"/><path d="M3.5 12.5l8.5 4.5 8.5-4.5M3.5 17l8.5 4.5 8.5-4.5"/>',
    usage: '<path d="M5 20v-6M12 20V5M19 20v-9"/>',
    clients: '<circle cx="9" cy="8" r="3.4"/><path d="M3 20c.6-3.4 3-5.2 6-5.2s5.4 1.8 6 5.2"/><path d="M15.5 5.2a3.4 3.4 0 0 1 0 6M17.8 15c1.8.7 2.9 2.4 3.2 5"/>',
    playground: '<path d="M4 5.5A1.5 1.5 0 0 1 5.5 4h13A1.5 1.5 0 0 1 20 5.5v9A1.5 1.5 0 0 1 18.5 16H9l-5 4z"/>',
    testing: '<path d="M13 2.5L4.5 13.5H11l-1 8 8.5-11H12z"/>',
    connections: '<path d="M7 4L3.5 7.5 7 11M3.5 7.5H17M17 13l3.5 3.5L17 20M20.5 16.5H7"/>',
    bridges: '<path d="M10.5 13.5a4.6 4.6 0 0 0 6.5 0l3-3a4.6 4.6 0 1 0-6.5-6.5l-1.6 1.6"/><path d="M13.5 10.5a4.6 4.6 0 0 0-6.5 0l-3 3a4.6 4.6 0 1 0 6.5 6.5l1.6-1.6"/>',
    remote: '<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c2.4 2.5 3.6 5.4 3.6 8.5s-1.2 6-3.6 8.5c-2.4-2.5-3.6-5.4-3.6-8.5s1.2-6 3.6-8.5z"/>',
    keys: '<circle cx="8" cy="15.5" r="4.5"/><path d="M11.3 12.2L20 3.5M16.5 7l3 3"/>',
    sessions: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
    subagents: '<circle cx="6" cy="5.5" r="2.5"/><circle cx="6" cy="18.5" r="2.5"/><circle cx="18" cy="12" r="2.5"/><path d="M6 8v8M6 12h6.5a3 3 0 0 1 3 0"/>',
    logs: '<path d="M8.5 6H20M8.5 12H20M8.5 18H20"/><path d="M4 6h.01M4 12h.01M4 18h.01"/>',
    debug: '<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><path d="M7 9.5l3 2.5-3 2.5M12.5 15H17"/>',
    advisor: '<path d="M9.5 18h5M10.5 21h3"/><path d="M12 3a6 6 0 0 1 3.6 10.8c-.6.5-1.1 1.2-1.3 2.2h-4.6c-.2-1-.7-1.7-1.3-2.2A6 6 0 0 1 12 3z"/>',
    storage: '<ellipse cx="12" cy="5.5" rx="7.5" ry="2.8"/><path d="M4.5 5.5v13c0 1.5 3.4 2.8 7.5 2.8s7.5-1.3 7.5-2.8v-13"/><path d="M4.5 12c0 1.5 3.4 2.8 7.5 2.8s7.5-1.3 7.5-2.8"/>',
    startup: '<path d="M12 3.5V11"/><path d="M6.3 6.5a8 8 0 1 0 11.4 0"/>',
    profiles: '<circle cx="6" cy="5.5" r="2.5"/><circle cx="6" cy="18.5" r="2.5"/><circle cx="18" cy="7.5" r="2.5"/><path d="M6 8v8M18 10v1.5a4 4 0 0 1-4 4H8.5"/>',
    compatibility: '<circle cx="12" cy="12" r="8.5"/><path d="M8.5 12.3l2.4 2.4 4.6-5"/>',
    tray: '<path d="M3.5 13.5l2.2-7A2 2 0 0 1 7.6 5h8.8a2 2 0 0 1 1.9 1.5l2.2 7V18a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/><path d="M3.5 13.5H9l1.2 2h3.6l1.2-2h5.5"/>',
    advanced: '<path d="M8.5 7L4 12l4.5 5M15.5 7L20 12l-4.5 5"/>',
    settings: '<circle cx="12" cy="12" r="3.2"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M18.4 5.6l-2.1 2.1M7.7 16.3l-2.1 2.1"/>',
    catalog: '<path d="M5 4.5A1.5 1.5 0 0 1 6.5 3H19v15H6.5A1.5 1.5 0 0 0 5 19.5z"/><path d="M5 18V4.5M19 18H6.5A1.5 1.5 0 0 0 5 19.5 1.5 1.5 0 0 0 6.5 21H19z"/>',
    accounts: '<rect x="3" y="5.5" width="18" height="13" rx="2"/><circle cx="8.5" cy="11" r="2"/><path d="M5.8 16c.5-1.5 1.5-2.2 2.7-2.2s2.2.7 2.7 2.2M14.5 10h4M14.5 14h4"/>',
    importers: '<path d="M12 3.5v11M7.5 10.5L12 15l4.5-4.5"/><path d="M4 17v2A1.5 1.5 0 0 0 5.5 20.5h13A1.5 1.5 0 0 0 20 19v-2"/>',
    protocols: '<path d="M4 8h13M13.5 4.5L17 8l-3.5 3.5M20 16H7M10.5 12.5L7 16l3.5 3.5"/>',
    messaging: '<rect x="3" y="5.5" width="18" height="13" rx="2"/><path d="M4 7l8 6 8-6"/>',
    delegation: '<path d="M20.5 3.5L11 13M20.5 3.5L14 20.5l-3-7.5-7.5-3z"/>',
    lab: '<path d="M10 3.5h4M10.5 3.5v5L5 18a2 2 0 0 0 1.8 3h10.4A2 2 0 0 0 19 18l-5.5-9.5v-5"/><path d="M7.5 14.5h9"/>',
    fineTuning: '<path d="M5 7h9M18 7h1M5 12h3M12 12h7M5 17h11M20 17h-1"/><circle cx="16" cy="7" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="17" r="2"/>',
    moreTools: '<circle cx="5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="19" cy="12" r="1.6"/>',
    geminiweb: '<path d="M12 3l1.9 5.4L19.5 10l-5.6 1.9L12 17.5l-1.9-5.6L4.5 10l5.6-1.6z"/>',
    chatgptweb: '<circle cx="12" cy="12" r="8.5"/><path d="M8.5 10.5c1-1.8 6-1.8 7 0M8.5 14.5c1 1.8 6 1.8 7 0"/>',
    claudeweb: '<path d="M12 3v18M4.2 7.5l15.6 9M19.8 7.5l-15.6 9"/>',
    grokweb: '<path d="M5 4l14 16M19 4L5 20"/>',
    workspace: '<path d="M3.5 7A1.5 1.5 0 0 1 5 5.5h4l2 2.5h8A1.5 1.5 0 0 1 20.5 9.5v8A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z"/>'
  };
  const icon = (id) => `<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">${ICONS[id] || ICONS.overview}</svg>`;

  // Collapsed icon rail (desktop). On mobile the same button closes the drawer.
  let collapsed = $state(typeof localStorage !== 'undefined' && localStorage.getItem('ulg-sidebar-collapsed') === '1');
  function toggleSidebar() {
    if (window.innerWidth <= 860) { navOpen = false; return; }
    collapsed = !collapsed;
    try { localStorage.setItem('ulg-sidebar-collapsed', collapsed ? '1' : '0'); } catch { /* noop */ }
  }
  // Collapsed rail has no visible toggle button: the logo itself expands
  // (hover/focus reveals the expand icon). Expanded, it goes to Overview;
  // the visible collapse button stays next to it.
  function brandLogoClick() {
    if (collapsed && window.innerWidth > 860) toggleSidebar();
    else go('overview');
  }

  // Collapsible nav sections/groups, persisted. The group/section holding
  // the active page auto-opens on navigation; the user can still close it.
  let openNav = $state((() => {
    try { return JSON.parse(localStorage.getItem('ulg-nav-open') || '{}') || {}; }
    catch { return {}; }
  })());
  function toggleNav(id) {
    openNav = { ...openNav, [id]: !openNav[id] };
    try { localStorage.setItem('ulg-nav-open', JSON.stringify(openNav)); } catch { /* noop */ }
  }
  const sectionOpen = (sec) => !sec.collapsible || !!openNav[sec.id];
  const groupOpen = (it) => !!openNav['grp:' + it.id];
  const holdsPage = (items, id) => items.some((i) => i.id === id || holdsPage(i.children || [], id));
  $effect(() => {
    const next = { ...untrack(() => openNav) }; let changed = false;
    for (const sec of SECTIONS) {
      if (sec.collapsible && holdsPage(sec.items, page) && !next[sec.id]) { next[sec.id] = true; changed = true; }
      for (const it of flattenItems(sec.items)) {
        if (it.children?.length && holdsPage(it.children, page) && !next['grp:' + it.id]) {
          next['grp:' + it.id] = true; changed = true;
        }
      }
    }
    if (changed) {
      openNav = next;
      try { localStorage.setItem('ulg-nav-open', JSON.stringify(next)); } catch { /* noop */ }
    }
  });
  // In the collapsed rail a section header expands the sidebar + section.
  function sectionHeaderClick(sec) {
    if (collapsed && window.innerWidth > 860) {
      toggleSidebar();
      if (!openNav[sec.id]) toggleNav(sec.id);
    } else toggleNav(sec.id);
  }

  // Recent chats: titles from the Chat page's localStorage history.
  let recentChats = $state([]);
  function loadRecentChats() {
    try {
      const raw = JSON.parse(localStorage.getItem('ulg-chat-conversations') || '[]');
      recentChats = (Array.isArray(raw) ? raw : [])
        .filter((c) => c && typeof c === 'object')
        .sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0))
        .slice(0, 3)
        .map((c) => ({ id: c.id || '', title: (c.title || '').trim() || 'New chat' }));
    } catch { recentChats = []; }
  }
  function openRecentChat(chat) {
    if (chat.id) { try { localStorage.setItem('ulg-chat-active', chat.id); } catch { /* noop */ } }
    go('playground');
  }
  $effect(() => { void page; loadRecentChats(); });
  onMount(() => {
    loadRecentChats();
    const onStorage = (e) => { if (e.key === 'ulg-chat-conversations') loadRecentChats(); };
    addEventListener('storage', onStorage);
    addEventListener('focus', loadRecentChats);
    return () => { removeEventListener('storage', onStorage); removeEventListener('focus', loadRecentChats); };
  });
</script>

<a class="skip-link" href="#main">{$t('skip')}</a>
<div class="shell {collapsed ? 'collapsed' : ''}">
  {#if navOpen}
    <button class="scrim" aria-label={$t('close')} onclick={() => (navOpen = false)}></button>
  {/if}
  <aside class="side {navOpen ? 'open' : ''}" aria-label="Sidebar">
    <div class="brand">
      <button class="brand-logo" onclick={brandLogoClick}
        aria-label={collapsed ? 'Expand sidebar' : 'Urmate Local Gateway — Overview'}
        aria-expanded={!collapsed}
        title={collapsed ? 'Expand sidebar' : 'Urmate Local Gateway — Overview'}>
        <img class="logo" src="./logo.png" alt="" aria-hidden="true"/>
        <span class="expand-ico" aria-hidden="true"><svg viewBox="0 0 24 24"><rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><path d="M9.5 4.5v15M13 9.5l3 2.5-3 2.5"/></svg></span>
      </button>
      <div class="brand-text"><span class="brand-name">Urmate</span>
        <span class="brand-sub">Local Gateway</span></div>
      {#if data?.overview?.version}<span class="ver">v{data.overview.version}</span>{/if}
      <button class="collapse-btn" onclick={toggleSidebar}
        aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}
        aria-expanded={!collapsed} title={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"
          stroke-linecap="round" aria-hidden="true"><rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><path d="M9.5 4.5v15"/></svg>
      </button>
    </div>
    <button class="workspace" onclick={() => go('overview')} title="Local workspace — {origin}">
      <span class="ws-thumb {data?.demo ? 'off' : ''}" aria-hidden="true">U</span>
      <span class="ws-text"><b>Local workspace</b>
        <span class="ws-sub">{origin.replace(/^https?:\/\//, '')}</span></span>
    </button>
    {#if recentChats.length}<section class="recent" aria-label="Recent chats">
      <div class="recent-head">
        <h2>Recent chats</h2>
        {#if recentChats.length}<span class="recent-count">{recentChats.length}</span>{/if}
        <button onclick={() => go('playground')} aria-label="Open chat" title="Open chat">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 5l7 7-7 7"/></svg>
        </button>
      </div>
      {#if recentChats.length}
        <ul class="recent-list">
          {#each recentChats as chat (chat.id || chat.title)}
            <li><button onclick={() => openRecentChat(chat)} title={chat.title}>
              <span class="ico" aria-hidden="true">{@html icon('playground')}</span>
              <span class="recent-title">{chat.title}</span>
            </button></li>
          {/each}
        </ul>
      {/if}
    </section>{/if}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (arrow-key roving focus for nav buttons) -->
    <nav class="nav" aria-label="Primary" onkeydown={navKeys}>
      {#each SECTIONS as sec (sec.id)}
        {#if sec.collapsible}
          <button class="nav-sec-btn" onclick={() => sectionHeaderClick(sec)}
            aria-expanded={sectionOpen(sec)} title={$t(sec.id)}>
            <span class="ico" aria-hidden="true">{@html icon(sec.id)}</span>
            <span class="nav-label">{$t(sec.id)}</span>
            <span class="chev {sectionOpen(sec) ? 'open' : ''}" aria-hidden="true">
              <svg viewBox="0 0 24 24"><path d="M9 5l7 7-7 7"/></svg></span>
          </button>
        {:else}
          <div class="nav-sec" aria-hidden="true">{$t(sec.id)}</div>
        {/if}
        {#if sectionOpen(sec)}
          {#each sec.items as it (it.id)}
            <div class="nav-row">
              <button data-nav class="nav-item {page === it.id ? 'active' : ''} {it.children && holdsPage(it.children, page) ? 'active-parent' : ''}"
                title={$t(it.key)} aria-current={page === it.id ? 'page' : undefined}
                onclick={() => go(it.id)}>
                <span class="ico" aria-hidden="true">{@html icon(it.id)}</span>
                <span class="nav-label">{$t(it.key)}</span>
                {#if badge(it.id) != null}<span class="badge">{badge(it.id)}</span>{/if}
              </button>
              {#if it.children?.length}
                <button class="nav-chev" onclick={() => toggleNav('grp:' + it.id)}
                  aria-expanded={groupOpen(it)}
                  aria-label="{groupOpen(it) ? 'Collapse' : 'Expand'} {$t(it.key)}"
                  title="{groupOpen(it) ? 'Collapse' : 'Expand'} {$t(it.key)}">
                  <span class="chev {groupOpen(it) ? 'open' : ''}" aria-hidden="true">
                    <svg viewBox="0 0 24 24"><path d="M9 5l7 7-7 7"/></svg></span>
                </button>
              {/if}
            </div>
            {#if it.children?.length && groupOpen(it)}
              <div class="nav-children">
                {#each it.children as child (child.id)}
                  <button data-nav class="nav-item nav-child {page === child.id ? 'active' : ''}"
                    title={$t(child.key)} aria-current={page === child.id ? 'page' : undefined}
                    onclick={() => go(child.id)}>
                    <span class="ico" aria-hidden="true">{@html icon(child.id)}</span>
                    <span class="nav-label">{$t(child.key)}</span>
                    {#if ['museai','geminiweb','chatgptweb','claudeweb','grokweb'].includes(child.id)}
                      <span class="new-dot" title="New" aria-label="New"></span>{/if}
                  </button>
                {/each}
              </div>
            {/if}
          {/each}
        {/if}
      {/each}
    </nav>
    <div class="side-foot">
      <div class="update-card" role="status" aria-live="polite">
        <button class="update-btn" onclick={checkUpdate} disabled={updBusy || upd.stage === 'confirm'}
          title="Check GitHub releases for a newer Urmate Local Gateway">
          <span class="ico" aria-hidden="true"><svg viewBox="0 0 24 24"><path d="M12 3.5v11M7.5 10.5L12 15l4.5-4.5"/><path d="M4 17v2A1.5 1.5 0 0 0 5.5 20.5h13A1.5 1.5 0 0 0 20 19v-2"/></svg></span>
          <span class="update-meta"><b>{updLabel}</b>
            {#if upd.stage === 'available' && upd.asset}<span class="update-sub">{upd.asset.name}{upd.asset.size ? ` · ${(upd.asset.size / 1048576).toFixed(1)} MB` : ''}</span>
            {:else if upd.stage === 'idle' && updVersion}<span class="update-sub">Current version v{updVersion}</span>{/if}
          </span>
          {#if upd.stage === 'available'}<span class="badge new">NEW</span>{/if}
        </button>
        {#if updBusy && upd.stage !== 'checking'}
          <div class="update-bar" role="progressbar" aria-valuemin="0" aria-valuemax="100"
            aria-valuenow={upd.percent} aria-label="Update progress">
            <span style="width:{upd.percent}%"></span>
          </div>
        {/if}
        {#if upd.stage === 'available'}
          <button class="btn primary sm update-action" onclick={() => (upd = { ...upd, stage: 'confirm' })}>
            Update to v{upd.latest}</button>
        {:else if upd.stage === 'confirm'}
          <p class="update-sub">Downloads the release, verifies its SHA-256, backs up the
            current binary + config, swaps it in and restarts. Rollback stays available.</p>
          <div class="row update-actions">
            <button class="btn primary sm" onclick={applyUpdate}>Download &amp; restart</button>
            <button class="btn sm" onclick={() => (upd = { ...upd, stage: 'available' })}>Cancel</button>
          </div>
          <a class="update-sub" href={updManualUrl} target="_blank" rel="noreferrer">
            Or download v{upd.latest} manually ↗</a>
        {:else if upd.stage === 'applied'}
          {#if upd.error}<p class="update-sub update-err" role="alert">{upd.error}</p>{/if}
          <button class="btn primary sm update-action" onclick={() => restartGateway(true)}>
            Restart anyway</button>
          <div class="update-manual">
            <p class="update-sub">If restart keeps failing, install manually: download the
              release, replace the gateway binary, then start it again.</p>
            <a class="btn sm update-action" href={updManualUrl} target="_blank" rel="noreferrer">
              Download manually ↗</a>
          </div>
        {:else if upd.stage === 'error'}
          <p class="update-sub update-err" role="alert">{upd.error}</p>
          <div class="update-manual">
            <p class="update-sub">{updPermHint
              ? 'Automatic install could not write to the install folder (permission denied). Download the release manually, replace the gateway binary (or run the gateway from a folder you own), then restart it.'
              : 'You can still update manually: download the release, replace the gateway binary, then restart it.'}</p>
            <a class="btn primary sm update-action" href={updManualUrl} target="_blank" rel="noreferrer">
              Download manually ↗</a>
            <button class="btn sm update-action" onclick={checkUpdate}>Retry check</button>
          </div>
        {:else if upd.stage === 'uptodate' && upd.note}
          <p class="update-sub">{upd.note}</p>
        {/if}
      </div>
      <div class="status-card" role="status"
        title={!data ? $t('connecting') : data.demo ? $t('demoData') : $t('gatewayOnline')}>
        <div class="status-line">
          <span class="dot {data?.demo ? 'off' : ''}" aria-hidden="true"></span>
          <b class="status-text">{!data ? $t('connecting') : data.demo ? $t('demoData') : $t('gatewayOnline')}</b>
        </div>
        <span class="status-sub status-text">{origin}</span>
        {#if data && !data.demo}<span class="status-sub status-text">{data.providers.filter(p => p.enabled).length} providers · {data.models.filter(m => m.enabled !== false).length} models</span>{/if}
      </div>
      <div class="owner">
        <div class="avatar" aria-hidden="true">G</div>
        <div class="owner-text"><b>Gaurav Kumar Yadav</b>
          <span class="owner-sub"><a href="https://urmate.tech" target="_blank" rel="noreferrer">urmate.tech</a></span></div>
        <button class="owner-dots" onclick={() => go('settings')}
          aria-label="Owner settings" title="Owner settings">⋮</button>
      </div>
    </div>
  </aside>

  <main class="main" id="main" tabindex="-1">
    <div class="topbar">
      <button class="btn icon hamburger" aria-label={$t('menu')} aria-expanded={navOpen}
        onclick={() => (navOpen = !navOpen)}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16"/></svg>
      </button>
      <div><h1>{$t(meta.key)}</h1><p>{meta.sub}</p></div>
      <div class="top-actions">
        <div class="search">
          <input id="global-search" placeholder="{$t('search')}  ⌘K" bind:value={search} onkeydown={doSearch}
            aria-label={$t('search')}/>
        </div>
        <select class="locale-select" bind:value={$locale} aria-label={$t('language')}>
          {#each LOCALES as [code, label]}<option value={code}>{label}</option>{/each}
        </select>
        <button class="btn icon" aria-pressed={theme === 'classic'}
          title={theme === 'classic' ? $t('glass') : $t('classic')}
          onclick={() => (theme = theme === 'classic' ? 'glass' : 'classic')}>
          {#if theme === 'classic'}
            <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 4l1.7 4.8L18.5 10l-4.8 1.7L12 16.5l-1.7-4.8L5.5 10l4.8-1.2z"/><path d="M18.5 15.5l.7 2 2 .7-2 .7-.7 2-.7-2-2-.7 2-.7z"/></svg>
          {:else}
            <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="4" width="16" height="16" rx="2"/><path d="M4 9.5h16M9.5 9.5V20"/></svg>
          {/if}
          <span class="sr-only">{theme === 'classic' ? $t('glass') : $t('classic')}</span>
        </button>
        <button class="btn icon" onclick={refresh} title={$t('refresh')} aria-label={$t('refresh')}>
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 12a8 8 0 1 1-2.3-5.6M20 3.5V8h-4.5"/></svg>
        </button>
        <button class="btn primary" onclick={() => go('playground')}>+ {$t('newRequest')}</button>
      </div>
    </div>

    {#if !data}
      <div class="card empty" style="padding:56px 20px" role="status"><div class="big">✦</div>{$t('loading')}</div>
    {:else}
      {#if data.demo}
        <div class="banner" role="status">⚠ <span><b>{$t('demoData')}</b> — the gateway API is unreachable from here, so sample data is shown and changes stay in this tab. Start the gateway and hit ↻ for live data.</span></div>
      {/if}
      {#key page}<svelte:boundary>
        {#if page === 'museai'}<MuseAI {data} {toast} {refresh}/>
        {:else if page === 'geminiweb'}<GeminiWeb {data} {toast} {refresh}/>
        {:else if page === 'chatgptweb'}<ChatGptWeb {data} {toast} {refresh}/>
        {:else if page === 'claudeweb'}<ClaudeWeb {data} {toast} {refresh}/>
        {:else if page === 'grokweb'}<GrokWeb {data} {toast} {refresh}/>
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
      <p class="muted small footer-note">
        Urmate Local Gateway · by Gaurav Kumar Yadav · <a href="https://urmate.tech" target="_blank" rel="noreferrer">urmate.tech</a> · {$t('runsLocally')}
      </p>
    {/if}
  </main>
</div>
{#if toastMsg}<div class="toast {toastErr ? 'err' : ''}" role="status" aria-live="polite">{toastMsg}</div>{/if}
