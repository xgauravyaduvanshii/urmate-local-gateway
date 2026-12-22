<script>
  // Accessible SVG chart: bars or smooth area line, keyboard-focusable points,
  // value table for screen readers via aria-label summary + <title> per point.
  import { fmtCompact } from '../lib/i18n.js';
  let { series = [], metric = 'requests', kind = 'area', height = 240, label = 'Chart' } = $props();
  let hover = $state(-1);
  const W = 820, PAD = 36;
  const H = $derived(height);
  const max = $derived(Math.max(...series.map((d) => d[metric] || 0), 1) * 1.15);
  const pts = $derived(series.map((d, i) => ({
    x: PAD + (i / Math.max(series.length - 1, 1)) * (W - PAD * 2),
    y: H - 30 - ((d[metric] || 0) / max) * (H - 66),
    v: d[metric] || 0, label: d.label || d.date || ''
  })));
  const line = $derived.by(() => {
    if (pts.length < 2) return '';
    let d = `M ${pts[0].x} ${pts[0].y}`;
    for (let i = 0; i < pts.length - 1; i++) {
      const a = pts[i], b = pts[i + 1], mx = (a.x + b.x) / 2;
      d += ` C ${mx} ${a.y}, ${mx} ${b.y}, ${b.x} ${b.y}`;
    }
    return d;
  });
  const bw = $derived(Math.max(6, (W - PAD * 2) / Math.max(series.length, 1) - 8));
  const summary = $derived(series.length
    ? `${label}: ${series.length} points, peak ${fmtCompact(Math.max(...series.map((d) => d[metric] || 0)))}`
    : `${label}: no data`);
</script>

{#if series.length}
  <svg viewBox="0 0 {W} {H}" style="width:100%;height:auto;display:block" role="img" aria-label={summary}>
    <defs>
      <linearGradient id="chg-line" x1="0" y1="0" x2="1" y2="0">
        <stop offset="0" stop-color="#e50914"/><stop offset=".55" stop-color="#b00610"/><stop offset="1" stop-color="#7a040c"/>
      </linearGradient>
      <linearGradient id="chg-area" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stop-color="rgba(255,46,99,.45)"/><stop offset="1" stop-color="rgba(255,46,99,0)"/>
      </linearGradient>
    </defs>
    {#each [0.25, 0.5, 0.75, 1] as f}
      <line x1={PAD} x2={W - PAD} y1={H - 30 - f * (H - 66)} y2={H - 30 - f * (H - 66)}
        stroke="rgba(255,255,255,.07)" stroke-dasharray="4 6"/>
      <text x={PAD - 6} y={H - 26 - f * (H - 66)} fill="#8a7d86" font-size="11" text-anchor="end">{fmtCompact(max * f / 1.15)}</text>
    {/each}
    {#if kind === 'bars'}
      {#each pts as p, i}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (chart points are keyboard-focusable by design) -->
        <rect x={p.x - bw / 2} y={p.y} width={bw} height={H - 30 - p.y} rx="5"
          fill={hover === i ? '#e50914' : 'url(#chg-line)'} opacity={hover === -1 || hover === i ? 1 : 0.45}
          tabindex="0" role="img" aria-label="{p.label}: {fmtCompact(p.v)}"
          onmouseenter={() => (hover = i)} onmouseleave={() => (hover = -1)}
          onfocus={() => (hover = i)} onblur={() => (hover = -1)} style="cursor:pointer;outline:none">
          <title>{p.label}: {fmtCompact(p.v)}</title>
        </rect>
      {/each}
    {:else}
      <path d="{line} L {pts[pts.length - 1].x} {H - 30} L {pts[0].x} {H - 30} Z" fill="url(#chg-area)"/>
      <path d={line} fill="none" stroke="url(#chg-line)" stroke-width="3" stroke-linecap="round"/>
      {#each pts as p, i}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (chart points are keyboard-focusable by design) -->
        <circle cx={p.x} cy={p.y} r={hover === i ? 6 : 3.5} fill="#e50914" stroke="#0a0508" stroke-width="2"
          tabindex="0" role="img" aria-label="{p.label}: {fmtCompact(p.v)}"
          onmouseenter={() => (hover = i)} onmouseleave={() => (hover = -1)}
          onfocus={() => (hover = i)} onblur={() => (hover = -1)} style="cursor:pointer;outline:none">
          <title>{p.label}: {fmtCompact(p.v)}</title>
        </circle>
      {/each}
    {/if}
    {#each pts as p, i}
      {#if i % Math.ceil(pts.length / 7) === 0 || i === pts.length - 1}
        <text x={p.x} y={H - 8} fill="#8a7d86" font-size="12" text-anchor="middle">{p.label}</text>
      {/if}
    {/each}
    {#if hover >= 0 && pts[hover]}
      <g aria-hidden="true">
        <rect x={Math.min(Math.max(pts[hover].x - 74, 4), W - 152)} y={Math.max(pts[hover].y - 74, 4)}
          width="148" height="56" rx="14" fill="rgba(24,12,20,.95)" stroke="rgba(255,77,141,.5)"/>
        <text x={Math.min(Math.max(pts[hover].x - 74, 4), W - 152) + 14} y={Math.max(pts[hover].y - 74, 4) + 22}
          fill="#a79ca4" font-size="12">{pts[hover].label}</text>
        <text x={Math.min(Math.max(pts[hover].x - 74, 4), W - 152) + 14} y={Math.max(pts[hover].y - 74, 4) + 43}
          fill="#fff" font-size="15" font-weight="700">{fmtCompact(pts[hover].v)} {metric}</text>
      </g>
    {/if}
  </svg>
{:else}
  <div class="empty"><div class="big">📈</div>No data yet for this range.</div>
{/if}
