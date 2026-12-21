<script>
  // Ranked breakdown rows with gradient bars. rows: [{id|label, value, sub}]
  import { fmtCompact } from '../lib/i18n.js';
  let { rows = [], unit = '', empty = 'Nothing here yet.' } = $props();
  const max = $derived(Math.max(...rows.map((r) => r.value || 0), 1));
</script>

{#if rows.length}
  {#each rows as r}
    <div style="margin-top:16px">
      <div class="row">
        <span class="avatar" style="width:32px;height:32px;font-size:13px;border-radius:10px" aria-hidden="true">
          {(String(r.label || r.id || '?').split('/').pop() || '?')[0].toUpperCase()}</span>
        <code class="small" style="overflow:hidden;text-overflow:ellipsis">{r.label || r.id}</code>
        <b class="right">{fmtCompact(r.value)}{unit ? ` ${unit}` : ''}</b>
      </div>
      <div class="bar" style="margin-top:7px" role="img" aria-label="{r.label || r.id}: {fmtCompact(r.value)}">
        <i style="width:{((r.value || 0) / max) * 100}%"></i>
      </div>
      {#if r.sub}<div class="muted small" style="margin-top:4px">{r.sub}</div>{/if}
    </div>
  {/each}
{:else}
  <div class="empty">{empty}</div>
{/if}
