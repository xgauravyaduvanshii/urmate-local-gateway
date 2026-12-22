<script>
  // Codex integration panel: status + Connect/Disconnect + Shim Codex +
  // Reload models + copyable commands, backed by /api/codex/*.
  // Used compact on Overview and full on Clients.
  import { onMount } from 'svelte';
  import { api, copyText } from '../lib/api.js';
  let { toast, compact = false } = $props();

  let status = $state(null);
  let loading = $state(true);
  let busy = $state('');
  let error = $state('');

  const fallbackCommands = {
    launch: 'codex',
    profile: 'codex --profile urmate',
    exportKey: "export ULG_API_KEY='ulg-local'",
    connect: 'ulg codex connect',
    reloadModels: 'ulg codex reload-models',
    shim: 'ulg codex shim install',
    verify: 'codex debug models'
  };
  const commands = $derived(status?.commands || fallbackCommands);
  const connected = $derived(!!status?.connected);
  const shimInstalled = $derived(!!status?.shim?.installed);
  const stateLabel = $derived(
    !status ? 'Unknown'
    : status.state === 'connected' ? '● Connected'
    : status.state === 'drift' ? '● Connected · reload needed'
    : status.state === 'partial' ? '◐ Partially connected'
    : '○ Not connected'
  );

  async function refresh() {
    try {
      status = await api.raw('GET', '/api/codex/status');
      error = '';
    } catch (e) {
      status = null;
      error = 'Gateway API unreachable — start the gateway to manage Codex from here.';
    } finally {
      loading = false;
    }
  }
  onMount(refresh);

  async function act(name, path, body, doneMessage) {
    if (busy) return;
    busy = name;
    error = '';
    try {
      const result = await api.raw('POST', path, body || {});
      status = result;
      toast?.(result.warning || doneMessage);
    } catch (e) {
      error = e.message || 'Request failed';
      toast?.(`Codex: ${error}`);
      await refresh();
    } finally {
      busy = '';
    }
  }
  const connect = () => act('connect', '/api/codex/connect', {},
    'Codex connected — restart Codex to load your models');
  const disconnect = () => act('disconnect', '/api/codex/disconnect', {},
    'Codex disconnected — previous settings restored');
  const reloadModels = () => act('reload', '/api/codex/reload-models', {},
    `Models reloaded (${status?.enabledModelCount ?? ''} in the Codex picker) — restart Codex`);
  const shim = () => act('shim', '/api/codex/shim', { action: 'install' },
    'Codex shim installed — a bare `codex` now ensures the gateway is up');
  const unshim = () => act('unshim', '/api/codex/shim', { action: 'uninstall' },
    'Codex shim removed');

  async function copy(label, text) {
    toast?.(await copyText(text) ? `${label} copied` : 'Copy failed');
  }
  const commandRows = $derived([
    ['Launch Codex', commands.launch],
    ['Launch with urmate profile', commands.profile],
    ['API key env (auth on: use your gateway key)', commands.exportKey],
    ['Connect from terminal', commands.connect],
    ['Reload models from terminal', commands.reloadModels],
    ['Install shim from terminal', commands.shim],
    ...(status?.shim?.installed && !status?.shim?.winsPath
      ? [['Put the shim first on PATH', commands.pathExport]] : []),
    ['Verify the model catalog', commands.verify]
  ].filter(([, text]) => !!text));
</script>

<div class="card" style="margin-bottom:12px;border-color:rgba(120,200,255,.4)">
  <div class="row">
    <div>
      <h3>⌘ Codex <span class="pill {connected ? '' : 'grey'}">{loading ? 'Checking…' : stateLabel}</span>
        {#if shimInstalled}<span class="pill pink">shim {status.shim.healthy ? 'healthy' : 'installed'}</span>{/if}</h3>
      <p class="sub">
        {#if status}
          {status.catalogModelCount ?? 0} of {status.enabledModelCount} enabled models in the Codex picker
          · default <code>{status.defaultModel}</code> · <code>{status.baseUrl}</code>
        {:else}
          Feed every enabled gateway model into Codex's model picker via
          <code>~/.codex/config.toml</code> + a generated model catalog.
        {/if}
      </p>
    </div>
    <div class="row right" style="gap:6px">
      {#if connected}
        <button class="btn sm" disabled={!!busy || !status} onclick={disconnect}>
          {busy === 'disconnect' ? 'Disconnecting…' : 'Disconnect'}</button>
      {:else}
        <button class="btn sm primary" disabled={!!busy || !status} onclick={connect}>
          {busy === 'connect' ? 'Connecting…' : 'Connect Codex'}</button>
      {/if}
      <button class="btn sm" disabled={!!busy || !connected}
        title={connected ? 'Regenerate the Codex model catalog from enabled models' : 'Connect Codex first'}
        onclick={reloadModels}>
        {busy === 'reload' ? 'Reloading…' : '↻ Reload models'}</button>
      <button class="btn sm" disabled={!!busy || !status}
        title="Install a `codex` launcher wrapper that starts the gateway when needed"
        onclick={shim}>
        {busy === 'shim' ? 'Installing…' : shimInstalled ? 'Repair shim' : 'Shim Codex'}</button>
      <button class="btn sm" disabled={!commands.launch}
        onclick={() => copy('Launch command', commands.launch)}>⧉ Copy launch</button>
    </div>
  </div>

  {#if error}<p class="small" style="color:#ff8a8f;margin-top:10px">⚠ {error}</p>{/if}
  {#if status?.drift?.length}
    <div style="margin-top:10px">
      {#each status.drift as reason}<div class="small" style="color:var(--amber)">⚠ {reason}</div>{/each}
    </div>
  {/if}
  {#if status?.warnings?.length}
    <div style="margin-top:8px">
      {#each status.warnings as warning}<div class="muted small">ℹ {warning}</div>{/each}
    </div>
  {/if}

  {#if !compact}
    {#if status}
      <dl class="kv" style="margin-top:14px">
        <dt>Config</dt><dd><code>{status.configPath}</code>{status.configExists ? '' : ' (not created yet)'}</dd>
        <dt>Profile</dt><dd><code>{status.profilePath}</code> · <code>codex --profile {status.profileName}</code></dd>
        <dt>Model catalog</dt>
        <dd><code>{status.catalogPath}</code>
          {#if status.catalogSyncedAt}<span class="muted"> · synced {status.catalogSyncedAt}</span>{/if}</dd>
        <dt>Models</dt>
        <dd>{#if status.models?.length}<code class="small">{status.models.slice(0, 8).join('  ·  ')}</code>
          {#if status.models.length > 8}<span class="muted small"> +{status.models.length - 8} more</span>{/if}
          {:else}<span class="muted">None enabled yet — enable a provider model first.</span>{/if}</dd>
        <dt>Shim</dt>
        <dd><code>{status.shim.path}</code>
          <span class="muted"> → {status.shim.realCodexPath || 'real Codex not found on PATH'}</span>
          {#if shimInstalled}
            <button class="btn sm" style="margin-left:8px" disabled={!!busy} onclick={unshim}>
              {busy === 'unshim' ? 'Removing…' : 'Remove shim'}</button>
          {/if}</dd>
        {#if status.backupDir}<dt>Backup</dt><dd><code>{status.backupDir}</code>
          <span class="muted"> (pre-connect snapshot; disconnect restores your previous settings)</span></dd>{/if}
      </dl>
    {/if}
    <div style="margin-top:14px">
      {#each commandRows as [label, text]}
        <div class="row" style="padding:7px 0;border-bottom:1px solid rgba(255,255,255,.05)">
          <span class="muted small" style="width:250px;flex:none">{label}</span>
          <code class="small" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">{text}</code>
          <button class="btn sm right" onclick={() => copy(label, text)}>⧉ Copy</button>
        </div>
      {/each}
      <p class="muted small" style="margin-top:10px">
        Connect backs up your existing Codex config first and preserves everything it does not own;
        Disconnect restores your previous model/provider. Restart Codex after connecting or
        reloading models so it loads the catalog.</p>
    </div>
  {/if}
</div>
