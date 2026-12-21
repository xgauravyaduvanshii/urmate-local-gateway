<script>
  // Labels a panel whose endpoint is unreachable / not implemented yet.
  import { t } from '../lib/i18n.js';
  let { demo = false, endpoint = '' } = $props();
</script>

{#if demo}
  <span class="pill amber" title={endpoint ? `${endpoint} unreachable — showing sample data` : 'Sample data'}>
    {$t('demoData')}{endpoint ? ` · ${endpoint}` : ''}
  </span>
{:else}
  <span class="pill">● {$t('live')}</span>
{/if}
