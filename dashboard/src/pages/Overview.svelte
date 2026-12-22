<script>
  import { fmt, compact, ago } from '../lib/api.js';
  import CodexPanel from '../components/CodexPanel.svelte';
  let { data, go, toast } = $props();
  const o = $derived(data.overview);
  // Getting-started checklist + recent failures
  let gsDismissed = $state(typeof localStorage !== 'undefined' && localStorage.getItem('ulg-gs-dismissed') === '1');
  const steps = $derived([
    { done: data.providers.some((p) => p.enabled), title: 'Add a provider',
      sub: 'Connect OpenAI, Anthropic, Gemini, Ollama or any OpenAI-compatible endpoint', page: 'providers', cta: 'Providers' },
    { done: data.models.some((m) => m.enabled !== false), title: 'Discover models',
      sub: 'Pick which models clients can call, set a default and effort', page: 'models', cta: 'Models' },
    { done: data.authEnabled, title: 'Create a gateway key',
      sub: 'Turn auth on so only your clients can call the gateway', page: 'keys', cta: 'API Keys' },
    { done: o.requests > 0, title: 'Send your first request',
      sub: 'Stream a chat in the Playground, then point your tools at Bridges', page: 'playground', cta: 'Playground' },
    { done: false, title: 'Connect a client',
      sub: 'Copy an env block or SDK snippet for your coding tool', page: 'bridges', cta: 'Bridges' }
  ]);
  const gsDone = $derived(steps.filter((s) => s.done).length);
  const failures = $derived.by(() => {
    const errs = data.logs.filter((l) => l.level === 'error' || (l.status && l.status >= 400));
    const byKey = {};
    for (const l of errs) {
      const k = `${l.status || 'error'} · ${l.model || 'gateway'}`;
      byKey[k] = byKey[k] || { key: k, count: 0, last: l };
      byKey[k].count++;
    }
    return { total: errs.length, groups: Object.values(byKey).sort((a, b) => b.count - a.count).slice(0, 5), recent: errs.slice(0, 4) };
  });
  function dismissGs() {
    gsDismissed = true;
    try { localStorage.setItem('ulg-gs-dismissed', '1'); } catch { /* noop */ }
    toast?.('Getting started hidden — everything is still in the sidebar');
  }
  const enabled = $derived(data.providers.filter((p) => p.enabled).length);
  const modelCount = $derived(data.models.filter((m) => m.enabled !== false).length);
  let hover = $state(-1);

  // Smooth SVG area chart from o.series
  const W = 820, H = 260, PAD = 34;
  const pts = $derived.by(() => {
    const s = o.series.length ? o.series : [{ label: '', requests: 0 }, { label: '', requests: 0 }];
    const max = Math.max(...s.map((d) => d.requests), 1) * 1.15;
    return s.map((d, i) => ({
      x: PAD + (i / Math.max(s.length - 1, 1)) * (W - PAD * 2),
      y: H - 30 - (d.requests / max) * (H - 70),
      ...d
    }));
  });
  const line = $derived.by(() => {
    if (pts.length < 2) return '';
    let d = `M ${pts[0].x} ${pts[0].y}`;
    for (let i = 0; i < pts.length - 1; i++) {
      const a = pts[i], b = pts[i + 1], mx = (a.x + b.x) / 2;
      d += ` C ${mx} ${a.y}, ${mx} ${b.y}, ${b.x} ${b.y}`;
    }
    return d;
  });
  const area = $derived(line ? `${line} L ${pts[pts.length - 1].x} ${H - 30} L ${pts[0].x} ${H - 30} Z` : '');
  const maxTop = $derived(Math.max(...o.topModels.map((m) => m.requests), 1));
  const uptime = $derived(o.uptimeSeconds == null ? '—'
    : o.uptimeSeconds >= 86400 ? `${Math.floor(o.uptimeSeconds / 86400)}d ${Math.floor((o.uptimeSeconds % 86400) / 3600)}h`
    : o.uptimeSeconds >= 3600 ? `${Math.floor(o.uptimeSeconds / 3600)}h ${Math.floor((o.uptimeSeconds % 3600) / 60)}m`
    : `${Math.floor(o.uptimeSeconds / 60)}m`);
</script>

<div class="card" style="margin-bottom:12px;border-color:rgba(255,77,141,.45)">
  <div class="row">
    <div>
      <h3>✦ MuseAI <span class="pill pink">NEW · Top feature</span></h3>
      <p class="sub">Built-in muse.ai API, managed by this gateway — chat with tool calls, image &amp;
        video generation and text-to-speech in 1,298 voices. Start it once and
        <code>museai/museai-chat</code>, <code>museai-image</code>, <code>museai-video</code> and
        <code>museai-tts</code> lead <code>/v1/models</code> for every client.</p>
    </div>
    <button class="btn primary right" onclick={() => go('museai')}>Open MuseAI →</button>
  </div>
  <div class="row" style="margin-top:10px;flex-wrap:wrap;gap:8px">
    <span class="pill">💬 Chat + tools</span><span class="pill">🖼 Image</span>
    <span class="pill">🎬 Video</span><span class="pill">🎙 1,298 voices</span>
    <span class="pill">📞 Voice call</span><span class="pill">🍪 Cookie auto-sync extension</span>
  </div>
</div>

<div class="card" style="margin-bottom:12px;border-color:rgba(120,160,255,.45)">
  <div class="row">
    <div>
      <h3>✦ Gemini Web <span class="pill pink">NEW · Top feature</span></h3>
      <p class="sub">Built-in gemini.google.com API, managed by this gateway — your own
        Gemini session as an OpenAI provider, no API key. Sync cookies with the extension,
        start it once and <code>geminiweb/gemini-auto</code> routes for every client.</p>
    </div>
    <button class="btn primary right" onclick={() => go('geminiweb')}>Open Gemini Web →</button>
  </div>
</div>

<div class="card" style="margin-bottom:12px;border-color:rgba(80,220,180,.45)">
  <div class="row">
    <div>
      <h3>✦ ChatGPT Web <span class="pill pink">NEW · Top feature</span></h3>
      <p class="sub">Built-in chatgpt.com API, managed by this gateway — your own
        ChatGPT session as an OpenAI provider, no API key. Sync cookies with the extension,
        start it once and <code>chatgptweb/latest</code> routes for every client.</p>
    </div>
    <button class="btn primary right" onclick={() => go('chatgptweb')}>Open ChatGPT Web →</button>
  </div>
</div>

<div class="card" style="margin-bottom:12px;border-color:rgba(255,150,80,.45)">
  <div class="row">
    <div>
      <h3>✦ Claude Web <span class="pill pink">NEW · Top feature</span></h3>
      <p class="sub">Built-in claude.ai API, managed by this gateway — your own
        Claude session as an OpenAI provider, no API key. Sync cookies with the extension,
        start it once and <code>claudeweb/claude-sonnet-4</code> routes for every client.</p>
    </div>
    <button class="btn primary right" onclick={() => go('claudeweb')}>Open Claude Web →</button>
  </div>
</div>

<div class="card" style="margin-bottom:12px;border-color:rgba(255,255,255,.35)">
  <div class="row">
    <div>
      <h3>✦ Grok Web <span class="pill pink">NEW · Top feature</span></h3>
      <p class="sub">Built-in grok.com API, managed by this gateway — your own
        Grok session as an OpenAI provider, no API key. Sync cookies with the extension,
        start it once and <code>grokweb/grok-fast</code> routes for every client.
        Add extra accounts on any web-provider page and requests rotate across them.</p>
    </div>
    <button class="btn primary right" onclick={() => go('grokweb')}>Open Grok Web →</button>
  </div>
</div>

<div class="grid g4" style="margin-bottom:12px">
  <div class="card stat"><div class="ico">⚡</div><div class="lbl">Requests</div>
    <div class="val">{fmt(o.requests)}</div>
    <span class="pill">{o.successRate}% success</span> <span class="muted small">{fmt(o.errors)} errors</span></div>
  <div class="card stat"><div class="ico">⬡</div><div class="lbl">Active providers</div>
    <div class="val">{enabled} <small>/ {data.providers.length}</small></div>
    <button class="pill pink" style="border:none;cursor:pointer" onclick={() => go('providers')}>Manage providers →</button></div>
  <div class="card stat"><div class="ico">▣</div><div class="lbl">Models connected</div>
    <div class="val">{modelCount}</div>
    <span class="muted small">{data.models.length} total across providers</span></div>
  <div class="card stat"><div class="ico">◷</div><div class="lbl">Avg latency</div>
    <div class="val">{fmt(o.avgLatencyMs)}<small>ms</small></div>
    <span class="muted small">{compact(o.totalTokens)} tokens · uptime {uptime}</span></div>
</div>

<CodexPanel {toast} compact />

{#if !gsDismissed && gsDone < steps.length}
  <div class="card" style="margin-bottom:12px">
    <div class="row"><div><h3>Getting started</h3>
      <p class="sub">{gsDone} of {steps.length} done — a working gateway in five steps</p></div>
      <span class="pill pink right">{Math.round(gsDone / steps.length * 100)}%</span>
      <button class="iconbtn" aria-label="Dismiss getting started" onclick={dismissGs}>✕</button></div>
    <div class="bar" style="margin:14px 0 4px" role="progressbar" aria-valuenow={gsDone} aria-valuemin="0"
      aria-valuemax={steps.length} aria-label="Getting started progress">
      <i style="width:{gsDone / steps.length * 100}%"></i></div>
    {#each steps as s, i}
      <div class="check {s.done ? 'done' : ''}">
        <span class="box" aria-hidden="true">{s.done ? '✓' : i + 1}</span>
        <div style="min-width:0"><b>{s.title}</b><div class="muted small">{s.sub}</div></div>
        {#if !s.done}<button class="btn sm primary right" onclick={() => go(s.page)}>{s.cta} →</button>
        {:else}<span class="pill right">Done</span>{/if}
      </div>
    {/each}
  </div>
{/if}

{#if failures.total}
  <div class="card" style="margin-bottom:12px;border-color:rgba(255,59,48,.35)">
    <div class="row"><div><h3>Recent failures</h3>
      <p class="sub">{fmt(failures.total)} error{failures.total === 1 ? '' : 's'} in the log window, grouped by status and model</p></div>
      <span class="right row" style="gap:6px">
        <button class="btn sm" onclick={() => go('advisor')}>Ask Advisor</button>
        <button class="btn sm primary" onclick={() => go('logs')}>Open Logs →</button>
      </span></div>
    <div class="grid g2" style="margin-top:10px">
      <div>
        {#each failures.groups as g}
          <div class="row" style="padding:9px 0;border-bottom:1px solid rgba(255,255,255,.05)">
            <span class="pill pink">{g.count}×</span><code class="small">{g.key}</code>
            <span class="muted small right">{ago(g.last.ts)}</span>
          </div>
        {/each}
      </div>
      <div>
        {#each failures.recent as l}
          <div class="row" style="padding:9px 0;border-bottom:1px solid rgba(255,255,255,.05)">
            <span class="dot off"></span>
            <code class="small" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">{l.message}</code>
            <span class="muted small right">{ago(l.ts)}</span>
          </div>
        {/each}
      </div>
    </div>
  </div>
{/if}

<div class="grid" style="grid-template-columns:2fr 1fr;margin-bottom:12px" id="ov-mid">
  <div class="card">
    <div class="row"><div><h3>API usage</h3><p class="sub">Requests {o.series.length > 12 ? 'per hour' : 'per day'}</p></div>
      <span class="pill pink right">{fmt(o.requests)} total</span></div>
    {#if o.series.length}
      <svg viewBox="0 0 {W} {H}" style="width:100%;height:auto;display:block;margin-top:10px" role="img" aria-label="API usage chart">
        <defs>
          <linearGradient id="lg" x1="0" y1="0" x2="1" y2="0">
            <stop offset="0" stop-color="#e50914"/><stop offset=".55" stop-color="#b00610"/><stop offset="1" stop-color="#7a040c"/>
          </linearGradient>
          <linearGradient id="ag" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0" stop-color="rgba(255,46,99,.45)"/><stop offset="1" stop-color="rgba(255,46,99,0)"/>
          </linearGradient>
        </defs>
        {#each [0.25, 0.5, 0.75, 1] as f}
          <line x1={PAD} x2={W - PAD} y1={H - 30 - f * (H - 70)} y2={H - 30 - f * (H - 70)} stroke="rgba(255,255,255,.07)" stroke-dasharray="4 6"/>
        {/each}
        <path d={area} fill="url(#ag)"/>
        <path d={line} fill="none" stroke="url(#lg)" stroke-width="3" stroke-linecap="round"/>
        {#each pts as p, i}
          <!-- svelte-ignore a11y_no_static_element_interactions (chart hover point; values also in stats) -->
          <circle cx={p.x} cy={p.y} r={hover === i ? 6 : 3.5} fill="#e50914" stroke="#0a0508" stroke-width="2"
            onmouseenter={() => (hover = i)} onmouseleave={() => (hover = -1)} style="cursor:pointer"/>
          {#if i % Math.ceil(pts.length / 6) === 0 || i === pts.length - 1}
            <text x={p.x} y={H - 8} fill="#8a7d86" font-size="12" text-anchor="middle">{p.label}</text>
          {/if}
        {/each}
        {#if hover >= 0 && pts[hover]}
          <g>
            <rect x={Math.min(Math.max(pts[hover].x - 74, 4), W - 152)} y={Math.max(pts[hover].y - 74, 4)} width="148" height="56" rx="14" fill="rgba(24,12,20,.95)" stroke="rgba(255,77,141,.5)"/>
            <text x={Math.min(Math.max(pts[hover].x - 74, 4), W - 152) + 14} y={Math.max(pts[hover].y - 74, 4) + 22} fill="#a79ca4" font-size="12">{pts[hover].label}</text>
            <text x={Math.min(Math.max(pts[hover].x - 74, 4), W - 152) + 14} y={Math.max(pts[hover].y - 74, 4) + 43} fill="#fff" font-size="15" font-weight="700">{fmt(pts[hover].requests)} requests</text>
          </g>
        {/if}
      </svg>
    {:else}
      <div class="empty"><div class="big">📈</div>No requests yet — send one from the Playground.</div>
    {/if}
    <div class="row small muted"><span><span class="dot"></span> Successful</span><span>{o.successRate}% success rate</span>
      <span class="right">{compact(o.promptTokens)} prompt · {compact(o.completionTokens)} completion tokens</span></div>
  </div>

  <div class="card">
    <div class="row"><h3>Top models</h3><button class="iconbtn right" onclick={() => go('models')}>View all →</button></div>
    {#if o.topModels.length}
      {#each o.topModels as m}
        <div style="margin-top:12px">
          <div class="row"><span class="avatar" style="width:34px;height:34px;font-size:14px;border-radius:11px">{(m.id.split('/').pop() || '?')[0].toUpperCase()}</span>
            <code class="small" style="overflow:hidden;text-overflow:ellipsis">{m.id}</code>
            <b class="right">{fmt(m.requests)}</b></div>
          <div class="bar" style="margin-top:8px"><i style="width:{(m.requests / maxTop) * 100}%"></i></div>
        </div>
      {/each}
    {:else}<div class="empty">No model usage yet.</div>{/if}
  </div>
</div>

<div class="grid" style="grid-template-columns:2fr 1fr" id="ov-bot">
  <div class="card">
    <div class="row"><div><h3>Provider connections</h3><p class="sub">Local and remote endpoints</p></div>
      <button class="iconbtn right" onclick={() => go('providers')}>Manage providers →</button></div>
    {#if data.providers.length}
      <div class="grid g2" style="margin-top:12px">
        {#each data.providers.slice(0, 4) as p}
          <div style="border:1px solid var(--border);border-radius:18px;padding:16px;background:rgba(0,0,0,.25)">
            <div class="row"><span class="avatar" style="border-radius:12px">{p.name[0]}</span>
              <div><b>{p.name}</b><div class="muted small mono">{p.id}</div></div>
              <span class="pill {p.enabled ? '' : 'amber'} right">{p.enabled ? '● Connected' : '● Paused'}</span></div>
            <div class="muted small" style="margin-top:10px;word-break:break-all">{p.baseUrl}</div>
            <div class="small" style="margin-top:6px">{p.models?.length || 0} models · {p.adapter}</div>
          </div>
        {/each}
      </div>
    {:else}<div class="empty"><div class="big">⬡</div>No providers yet.<br/><button class="btn primary sm" style="margin-top:12px" onclick={() => go('providers')}>+ Add provider</button></div>{/if}
  </div>
  <div class="card">
    <div class="row"><h3>Recent activity</h3><button class="iconbtn right" onclick={() => go('logs')}>View logs →</button></div>
    {#if o.recent.length}
      {#each o.recent.slice(0, 6) as r}
        <div class="row" style="padding:11px 0;border-bottom:1px solid rgba(255,255,255,.05)">
          <span class="dot {r.status >= 400 ? 'off' : ''}"></span>
          <div style="min-width:0"><code class="small">{r.method} {r.path}</code>
            <div class="muted small">{r.model || ''} · {r.status}{r.latencyMs != null ? ` · ${r.latencyMs}ms` : ''}</div></div>
          <span class="muted small right">{ago(r.ts)}</span>
        </div>
      {/each}
    {:else}<div class="empty">No activity yet.</div>{/if}
  </div>
</div>

<style>@media(max-width:1100px){#ov-mid,#ov-bot{grid-template-columns:1fr !important}}</style>
