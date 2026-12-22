<script>
  // Chat — conversation sidebar (localStorage history), streaming replies via
  // /v1/chat/completions (SSE), model list from /v1/models, tool-call blocks.
  // Layout follows design/chat-design-gateway.webp (primary) + chat-design-1/2.
  import { onMount, tick } from 'svelte';
  import { streamChat, listGatewayModels, copyText, compact, fmt } from '../lib/api.js';
  import { demoReply } from '../lib/demo.js';
  let { data, toast, initialModel } = $props();

  const LS_CONVS = 'ulg-chat-conversations';
  const LS_ACTIVE = 'ulg-chat-active';
  const LS_PINNED = 'ulg-chat-pinned-models';
  const uid = () => Math.random().toString(36).slice(2, 10) + Date.now().toString(36);

  // ---- models: /v1/models first, dashboard data as fallback ----------------
  let gatewayModels = $state([]);
  const dataModels = $derived(data.models.filter((m) => m.enabled !== false).map((m) => m.id));
  const models = $derived([...new Set([...gatewayModels, ...dataModels])]);
  let model = $state('');
  $effect(() => {
    if (initialModel) model = initialModel;
    else if (!model) model = data.settings?.defaultModel || models[0] || '';
  });
  onMount(async () => {
    if (data.demo) return;
    try { gatewayModels = await listGatewayModels(); } catch { /* fallback: data.models */ }
  });
  const providerOf = (id) => (id?.includes('/') ? id.split('/')[0] : 'gateway');
  const shortOf = (id) => (id?.includes('/') ? id.slice(id.indexOf('/') + 1) : id || '—');
  const isLocal = $derived(/ollama|lmstudio|llamacpp|local/i.test(model || ''));
  const ctxLimit = $derived(
    data.models.find((m) => m.id === model)?.contextWindow ||
    data.models.find((m) => m.id === model)?.context || 128000);

  // ---- conversations (localStorage) ----------------------------------------
  function loadConvs() {
    try {
      const raw = JSON.parse(localStorage.getItem(LS_CONVS) || '[]');
      return Array.isArray(raw) ? raw.filter((c) => c && Array.isArray(c.messages)) : [];
    } catch { return []; }
  }
  let conversations = $state(loadConvs());
  let activeId = $state(localStorage.getItem(LS_ACTIVE) || '');
  let search = $state('');
  const active = $derived(conversations.find((c) => c.id === activeId) || null);
  const messages = $derived(active?.messages || []);

  function save() {
    try {
      localStorage.setItem(LS_CONVS, JSON.stringify(conversations.slice(0, 100)));
      localStorage.setItem(LS_ACTIVE, activeId);
    } catch { /* storage full/blocked — chat still works in-memory */ }
  }
  function touch(conv) {
    if (conv) conv.updatedAt = Date.now();
    conversations = [...conversations].sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0));
    save();
  }
  function newChat() {
    if (streaming) stop();
    const conv = { id: uid(), title: 'New chat', model, pinned: false, updatedAt: Date.now(), messages: [] };
    conversations = [conv, ...conversations];
    activeId = conv.id; save();
    document.getElementById('chat-input')?.focus();
  }
  function openChat(conv) {
    if (streaming) stop();
    activeId = conv.id;
    if (conv.model) model = conv.model;
    save(); scrollDown(true);
  }
  function deleteChat(conv, e) {
    e.stopPropagation();
    conversations = conversations.filter((c) => c.id !== conv.id);
    if (activeId === conv.id) activeId = conversations[0]?.id || '';
    save();
  }
  function togglePin(conv, e) {
    e.stopPropagation();
    conv.pinned = !conv.pinned; touch(null);
  }
  const relTime = (ts) => {
    if (!ts) return '';
    const s = (Date.now() - ts) / 1000;
    if (s < 120) return 'Now';
    if (s < 3600) return `${Math.floor(s / 60)}m`;
    if (s < 86400) return `${Math.floor(s / 3600)}h`;
    if (s < 172800) return 'Yesterday';
    return new Date(ts).toLocaleDateString([], { month: 'short', day: 'numeric' });
  };
  const visibleConvs = $derived(conversations.filter((c) =>
    !search.trim() || `${c.title} ${c.messages.map((m) => m.content).join(' ')}`.toLowerCase().includes(search.toLowerCase())));
  const pinnedConvs = $derived(visibleConvs.filter((c) => c.pinned));
  const recentConvs = $derived(visibleConvs.filter((c) => !c.pinned));

  // ---- pinned models --------------------------------------------------------
  let pinnedModels = $state((() => { try { return JSON.parse(localStorage.getItem(LS_PINNED) || '[]'); } catch { return []; } })());
  function togglePinModel(id) {
    pinnedModels = pinnedModels.includes(id) ? pinnedModels.filter((m) => m !== id) : [...pinnedModels, id];
    try { localStorage.setItem(LS_PINNED, JSON.stringify(pinnedModels)); } catch { /* noop */ }
  }

  // ---- composer / params ----------------------------------------------------
  let input = $state(''), streaming = $state(false), showParams = $state(false);
  let system = $state('You are a helpful assistant.'), temp = $state(0.7), topP = $state(0.95), maxTokens = $state(4096);
  let lastLatencyMs = $state(null);
  let controller, scroller;
  const ctxUsed = $derived(Math.ceil(messages.reduce((n, m) => n + (m.content?.length || 0), 0) / 4));
  const suggestions = ['Explain how a local AI gateway works in 3 lines', 'Write a debounce hook in TypeScript', 'Debug a request timeout on large prompts', 'Compare two models for coding'];

  async function scrollDown(force = false) {
    await tick();
    if (!scroller) return;
    const nearBottom = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 220;
    if (force || nearBottom) scroller.scrollTop = scroller.scrollHeight;
  }
  function stop() { controller?.abort(); }

  async function send(textOverride) {
    const text = (textOverride ?? input).trim();
    if (!text || streaming) return;
    if (!model) return toast('Add and enable a provider first', true);
    input = '';
    let conv = active;
    if (!conv) { newChat(); conv = conversations[0]; }
    conv.model = model;
    if (!conv.messages.length) conv.title = text.slice(0, 48);
    conv.messages = [...conv.messages,
      { role: 'user', content: text, ts: Date.now() },
      { role: 'assistant', content: '', reasoning: '', toolCalls: [], model, ts: Date.now(), stats: '' }];
    touch(conv); scrollDown(true);
    const idx = conv.messages.length - 1;
    const msg = conv.messages[idx];
    streaming = true;
    const started = performance.now(); let chars = 0, usage = null;
    const payload = [
      ...(system.trim() ? [{ role: 'system', content: system.trim() }] : []),
      ...conv.messages.slice(0, -1).map(({ role, content }) => ({ role, content }))
    ];
    const bump = () => { conv.messages = [...conv.messages]; scrollDown(); };
    try {
      if (data.demo) throw new Error('demo');
      controller = new AbortController();
      await streamChat({
        model, messages: payload, temperature: Number(temp), topP: Number(topP),
        maxTokens: Number(maxTokens) || undefined, signal: controller.signal,
        onToken: (t) => { chars += t.length; msg.content += t; bump(); },
        onReasoning: (t) => { msg.reasoning += t; bump(); },
        onToolCall: ({ index, id, name, argsDelta }) => {
          let tc = msg.toolCalls[index];
          if (!tc) tc = msg.toolCalls[index] = { id, name: name || 'tool', args: '', startedAt: Date.now() };
          if (id) tc.id = id;
          if (name) tc.name = name;
          tc.args += argsDelta;
          bump();
        },
        onUsage: (u) => { usage = u; }
      });
      if (!msg.content && !msg.toolCalls.length) msg.content = '(empty response)';
    } catch (e) {
      if (e.name === 'AbortError') msg.content += (msg.content ? '\n' : '') + '[stopped]';
      else if (data.demo || e instanceof TypeError) {
        for (const w of demoReply.split(/(?<=\s)/)) {
          if (!streaming) break;
          chars += w.length; msg.content += w; bump();
          await new Promise((r) => setTimeout(r, 24));
        }
      } else { msg.content = `⚠ ${e.message}`; toast(e.message, true); }
    } finally {
      streaming = false;
      const ms = Math.round(performance.now() - started);
      lastLatencyMs = ms;
      const toks = usage?.completion_tokens ?? Math.ceil(chars / 4);
      msg.stats = `${fmt(toks)} tokens · ${(ms / 1000).toFixed(1)}s${ms > 0 ? ` · ${Math.round(toks / (ms / 1000))} tok/s` : ''}`;
      for (const tc of msg.toolCalls) tc.doneMs = tc.doneMs ?? Math.max(1, ms);
      touch(conv); scrollDown();
    }
  }
  async function copyMsg(m) { toast(await copyText(m.content) ? 'Copied' : 'Copy failed'); }
  function regenerate() {
    const lastUser = [...messages].reverse().find((m) => m.role === 'user');
    if (!lastUser || streaming || !active) return;
    active.messages = active.messages.slice(0, active.messages.lastIndexOf(lastUser));
    touch(active);
    send(lastUser.content);
  }

  // ---- tiny safe markdown: fenced code, inline code, bold, lists ----------
  function segments(content) {
    const out = [];
    const parts = String(content || '').split(/```(\w*)\n?([\s\S]*?)(?:```|$)/g);
    for (let i = 0; i < parts.length; i += 3) {
      if (parts[i]) out.push({ type: 'text', text: parts[i] });
      if (parts[i + 2] !== undefined && (parts[i + 1] || parts[i + 2])) {
        out.push({ type: 'code', lang: parts[i + 1] || 'code', text: parts[i + 2].replace(/\n$/, '') });
      }
    }
    return out;
  }
  function inline(text) {
    return String(text).split(/(`[^`]+`|\*\*[^*]+\*\*)/g).filter(Boolean).map((p) =>
      p.startsWith('`') ? { t: 'code', v: p.slice(1, -1) }
      : p.startsWith('**') ? { t: 'bold', v: p.slice(2, -2) }
      : { t: 'text', v: p });
  }
  const timeOf = (ts) => ts ? new Date(ts).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }) : '';
  const prettyArgs = (args) => { try { return JSON.stringify(JSON.parse(args), null, 2); } catch { return args; } };
</script>

<div class="chat-shell">
  <!-- conversation sidebar -->
  <aside class="chat-side card">
    <button class="btn primary new-chat" onclick={newChat}>+ New Chat <span class="kbd">⌘N</span></button>
    <div class="search chat-search">
      <input placeholder="Search chats…" aria-label="Search chats" bind:value={search}/>
    </div>

    <div class="conv-scroll">
      {#if pinnedConvs.length}
        <div class="side-label">PINNED</div>
        {#each pinnedConvs as c (c.id)}{@render convRow(c)}{/each}
      {/if}
      <div class="side-label">RECENT CHATS</div>
      {#each recentConvs as c (c.id)}{@render convRow(c)}{/each}
      {#if !visibleConvs.length}
        <p class="muted small" style="padding:6px 10px">{search ? 'No chats match your search.' : 'No conversations yet — start a new chat.'}</p>
      {/if}

      {#if pinnedModels.length}
        <div class="side-label" style="margin-top:18px">PINNED MODELS</div>
        {#each pinnedModels as id (id)}
          <button class="pin-model {model === id ? 'active' : ''}" onclick={() => (model = id)}>
            <span class="dot"></span>
            <span class="pm-text"><b>{shortOf(id)}</b><small>{providerOf(id)}</small></span>
          </button>
        {/each}
      {/if}
    </div>

    <div class="gw-status">
      <div class="row"><b>Gateway Status</b>
        <span class="pill {data.demo ? 'amber' : ''} right">{data.demo ? 'Demo' : 'Online'}</span></div>
      <div class="kv-mini">
        <span>Requests</span><b>{fmt(data.overview?.requests)}</b>
        <span>Tokens</span><b>{compact(data.overview?.totalTokens)}</b>
        <span>Latency</span><b>{data.overview?.avgLatencyMs ? `${Math.round(data.overview.avgLatencyMs)}ms` : '—'}</b>
      </div>
      <div class="bar"><i style="width:{Math.min(100, data.overview?.successRate ?? 0)}%"></i></div>
      <p class="muted small" style="margin:8px 0 0">Success rate {data.overview?.successRate ?? '—'}% · runs locally</p>
    </div>
  </aside>

  {#snippet convRow(c)}
    <div class="conv {c.id === activeId ? 'active' : ''}" role="button" tabindex="0"
      onclick={() => openChat(c)}
      onkeydown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openChat(c); } }}>
      <span class="conv-ico" aria-hidden="true">💬</span>
      <span class="conv-text"><b>{c.title || 'New chat'}</b>
        <small>{c.messages[c.messages.length - 1]?.content?.slice(0, 42) || shortOf(c.model || '') || 'Empty conversation'}</small></span>
      <span class="conv-time">{relTime(c.updatedAt)}</span>
      <span class="conv-actions">
        <button class="iconbtn" title={c.pinned ? 'Unpin' : 'Pin'} aria-label={c.pinned ? 'Unpin chat' : 'Pin chat'} onclick={(e) => togglePin(c, e)}>{c.pinned ? '📌' : '📍'}</button>
        <button class="iconbtn" title="Delete chat" aria-label="Delete chat" onclick={(e) => deleteChat(c, e)}>🗑</button>
      </span>
    </div>
  {/snippet}

  <!-- main chat column -->
  <section class="chat-main card">
    <header class="chat-head">
      <div class="model-id">
        <span class="avatar model-avatar" aria-hidden="true">⬡</span>
        <div>
          <small class="provider-name">{providerOf(model)}</small>
          <div class="row" style="gap:8px">
            <select class="model-select" aria-label="Model" bind:value={model}>
              {#each models as m}<option value={m}>{shortOf(m)}</option>{/each}
              {#if !models.length}<option value="">No enabled models</option>{/if}
            </select>
            <button class="iconbtn" title={pinnedModels.includes(model) ? 'Unpin model' : 'Pin model'}
              aria-label="Pin or unpin model" onclick={() => model && togglePinModel(model)}>
              {pinnedModels.includes(model) ? '★' : '☆'}</button>
          </div>
        </div>
      </div>
      <div class="head-pills">
        {#if isLocal}<span class="pill">● Local</span>{/if}
        <span class="pill grey">🛡 Private</span>
        <span class="pill grey">◷ Ctx {compact(ctxLimit)}</span>
        {#if lastLatencyMs != null}<span class="pill pink">⚡ {lastLatencyMs} ms</span>{/if}
        {#if streaming}<span class="pill"><span class="dot"></span> Streaming</span>{/if}
        <button class="btn sm" aria-expanded={showParams} onclick={() => (showParams = !showParams)}>⚙ Parameters</button>
      </div>
    </header>

    {#if showParams}
      <div class="params">
        <div class="param"><label for="chat-temp">Temperature <b>{temp}</b></label>
          <input id="chat-temp" type="range" min="0" max="2" step="0.05" bind:value={temp}/></div>
        <div class="param"><label for="chat-topp">Top P <b>{topP}</b></label>
          <input id="chat-topp" type="range" min="0" max="1" step="0.01" bind:value={topP}/></div>
        <div class="param"><label for="chat-max">Max Tokens <b>{maxTokens}</b></label>
          <input id="chat-max" type="range" min="64" max="16384" step="64" bind:value={maxTokens}/></div>
        <div class="param wide"><label for="chat-system">System Prompt</label>
          <textarea id="chat-system" rows="2" bind:value={system}></textarea></div>
      </div>
    {/if}

    <div class="messages" bind:this={scroller} aria-live="polite">
      {#if !messages.length}
        <div class="empty" style="margin:auto">
          <div class="big">✦</div>
          <b>Message Urmate</b>
          <p class="muted small">Replies stream token by token from <code>{model || 'your model'}</code> via <code>/v1/chat/completions</code>.</p>
          <div class="chips">
            {#each suggestions as s}<button class="chip" onclick={() => send(s)}>{s}</button>{/each}
          </div>
        </div>
      {/if}

      {#each messages as m, i (i)}
        {#if m.role === 'user'}
          <div class="msg-row user">
            <div class="bubble-wrap">
              <div class="bubble user">{m.content}</div>
              <div class="msg-meta">{timeOf(m.ts)} <span aria-hidden="true">✓✓</span>
                <button class="iconbtn" title="Copy" aria-label="Copy message" onclick={() => copyMsg(m)}>⧉</button></div>
            </div>
            <span class="avatar user-avatar" aria-hidden="true">G</span>
          </div>
        {:else}
          <div class="msg-row assistant">
            <span class="avatar ai-avatar" aria-hidden="true">U</span>
            <div class="bubble-wrap">
              <div class="ai-head"><b>Urmate AI</b>
                <span class="pill pink">{shortOf(m.model || model)}</span>
                <span class="muted small">{timeOf(m.ts)}</span></div>

              {#if m.reasoning}
                <details class="reasoning"><summary>Reasoning</summary><p>{m.reasoning}</p></details>
              {/if}

              {#if m.toolCalls?.length}
                <div class="tool-label">TOOL CALLS <span class="pill grey">{m.toolCalls.length}</span></div>
                {#each m.toolCalls as tc}
                  <details class="tool-call">
                    <summary>
                      <span class="tool-ico" aria-hidden="true">⚙</span>
                      <b class="mono">{tc.name}</b>
                      <span class="muted small mono tool-args-preview">{tc.args.slice(0, 64)}</span>
                      {#if streaming && i === messages.length - 1}
                        <span class="pill pink right">Running…</span>
                      {:else}
                        <span class="pill right">✓ Completed</span>
                        {#if tc.doneMs}<span class="muted small">{tc.doneMs}ms</span>{/if}
                      {/if}
                    </summary>
                    <pre class="snippet">{prettyArgs(tc.args) || '{}'}</pre>
                  </details>
                {/each}
              {/if}

              {#if m.content}
                <div class="bubble assistant {streaming && i === messages.length - 1 ? 'cursor' : ''}">
                  {#each segments(m.content) as seg}
                    {#if seg.type === 'code'}
                      <div class="code-block">
                        <div class="code-head"><span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>
                          <span class="mono">{seg.lang}</span>
                          <button class="iconbtn right" onclick={async () => toast(await copyText(seg.text) ? 'Copied' : 'Copy failed')}>⧉ Copy</button></div>
                        <pre>{seg.text}</pre>
                      </div>
                    {:else}
                      {#each seg.text.split('\n') as line}
                        <p class="md-line">{#each inline(line) as p}{#if p.t === 'code'}<code class="inline-code">{p.v}</code>{:else if p.t === 'bold'}<b>{p.v}</b>{:else}{p.v}{/if}{/each}{#if !line}&nbsp;{/if}</p>
                      {/each}
                    {/if}
                  {/each}
                </div>
              {:else if streaming && i === messages.length - 1}
                <div class="bubble assistant typing" aria-label="Assistant is typing"><i></i><i></i><i></i></div>
              {/if}

              {#if m.stats || m.content}
                <div class="msg-meta left">
                  <button class="iconbtn" title="Copy reply" aria-label="Copy reply" onclick={() => copyMsg(m)}>⧉</button>
                  {#if i === messages.length - 1 && !streaming}
                    <button class="iconbtn" title="Regenerate" aria-label="Regenerate reply" onclick={regenerate}>↻</button>
                  {/if}
                  {#if m.stats}<span class="right">{m.stats}</span>{/if}
                </div>
              {/if}
            </div>
          </div>
        {/if}
      {/each}
    </div>

    <div class="composer">
      <textarea id="chat-input" rows="2" placeholder="Message Urmate…  (Shift + Enter for new line)"
        aria-label="Message Urmate" bind:value={input}
        onkeydown={(e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); } }}></textarea>
      <div class="composer-bar">
        <span class="pill grey">⚡ Tools: {messages[messages.length - 1]?.toolCalls?.length || 0} in last reply</span>
        <span class="muted small mono composer-model">{model || 'no model'}</span>
        {#if streaming}
          <button class="btn danger sm" onclick={stop}>■ Stop</button>
        {:else}
          <button class="send-btn" aria-label="Send message" disabled={!input.trim()} onclick={() => send()}>↑</button>
        {/if}
      </div>
    </div>

    <footer class="chat-foot">
      <span><span class="dot {data.demo ? 'off' : ''}"></span> {data.demo ? 'Demo data' : 'Gateway Online'}{isLocal ? ' · local model' : ''}</span>
      <span class="ctx">Context {fmt(ctxUsed)} / {compact(ctxLimit)} tokens
        <span class="bar ctx-bar"><i style="width:{Math.min(100, (ctxUsed / ctxLimit) * 100)}%"></i></span></span>
      <span class="mono">Model: {model || '—'}</span>
      <span>🛡 Local Only</span>
    </footer>
  </section>
</div>

<style>
  .chat-shell{display:grid;grid-template-columns:288px 1fr;gap:18px;align-items:start}
  .chat-side{padding:18px;display:flex;flex-direction:column;gap:14px;position:sticky;top:86px;max-height:calc(100vh - 110px)}
  .new-chat{width:100%;padding:13px 18px;font-size:15px}
  .kbd{margin-left:auto;font-size:11px;background:rgba(255,255,255,.22);border-radius:6px;padding:1px 6px}
  .chat-search{width:100%}
  .conv-scroll{overflow-y:auto;display:flex;flex-direction:column;gap:3px;padding-right:2px}
  .side-label{font-size:11px;letter-spacing:1.2px;color:var(--faint);font-weight:700;margin:10px 8px 5px}
  .conv{display:flex;align-items:center;gap:10px;padding:10px;border-radius:14px;border:1px solid transparent;cursor:pointer;position:relative}
  .conv:hover{background:var(--panel)}
  .conv.active{background:var(--grad-soft);border-color:rgba(255,77,141,.4)}
  .conv-ico{font-size:14px;flex:none}
  .conv-text{min-width:0;flex:1}
  .conv-text b{display:block;font-size:14px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .conv-text small{display:block;color:var(--muted);font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .conv-time{color:var(--faint);font-size:11.5px;flex:none}
  .conv-actions{display:none;gap:0;flex:none}
  .conv:hover .conv-actions,.conv:focus-within .conv-actions{display:flex}
  .conv:hover .conv-time{display:none}
  .pin-model{display:flex;align-items:center;gap:10px;text-align:left;background:none;border:1px solid transparent;border-radius:14px;padding:9px 10px;width:100%}
  .pin-model:hover{background:var(--panel)}
  .pin-model.active{background:var(--grad-soft);border-color:rgba(255,77,141,.4)}
  .pm-text b{display:block;font-size:14px;line-height:1.2}
  .pm-text small{color:var(--muted);font-size:12px}
  .gw-status{border:1px solid var(--border);background:rgba(0,0,0,.3);border-radius:18px;padding:14px}
  .kv-mini{display:grid;grid-template-columns:1fr auto;gap:5px 12px;font-size:13.5px;margin:12px 0}
  .kv-mini span{color:var(--muted)}

  .chat-main{padding:0;overflow:hidden;display:flex;flex-direction:column}
  .chat-head{display:flex;align-items:center;gap:16px;flex-wrap:wrap;padding:16px 20px;border-bottom:1px solid var(--border);background:rgba(0,0,0,.25)}
  .model-id{display:flex;align-items:center;gap:12px}
  .model-avatar{width:46px;height:46px;border-radius:14px;font-size:20px}
  .provider-name{color:var(--rose);font-size:12.5px;font-weight:700;display:block;line-height:1.1}
  .model-select{width:auto;border:none;background:none;padding:0;font-size:18px;font-weight:750;max-width:340px}
  .model-select:focus{box-shadow:none}
  .head-pills{margin-left:auto;display:flex;gap:8px;align-items:center;flex-wrap:wrap}
  .params{display:grid;grid-template-columns:repeat(3,1fr);gap:16px;padding:16px 20px;border-bottom:1px solid var(--border);background:rgba(255,46,99,.05)}
  .params .wide{grid-column:1/-1}
  .param label b{color:var(--rose);float:right}

  .messages{display:flex;flex-direction:column;gap:22px;overflow-y:auto;padding:24px 26px;min-height:420px;max-height:62vh}
  .chips{display:flex;gap:8px;flex-wrap:wrap;justify-content:center;margin-top:18px}
  .chip{background:var(--panel2);border:1px solid var(--border);color:var(--muted);border-radius:999px;padding:8px 14px;font-size:13px}
  .chip:hover{color:#fff;border-color:rgba(255,77,141,.55)}
  .msg-row{display:flex;gap:12px;align-items:flex-start}
  .msg-row.user{justify-content:flex-end}
  .bubble-wrap{max-width:min(760px,86%);min-width:0}
  .msg-row.user .bubble-wrap{display:flex;flex-direction:column;align-items:flex-end}
  .bubble{padding:14px 18px;border-radius:20px;word-break:break-word;line-height:1.6}
  .bubble.user{background:var(--grad);color:#fff;border-bottom-right-radius:6px;box-shadow:0 12px 30px rgba(255,46,99,.32);white-space:pre-wrap}
  .bubble.assistant{background:rgba(255,255,255,.045);border:1px solid var(--border);border-bottom-left-radius:6px;backdrop-filter:blur(14px)}
  .user-avatar,.ai-avatar{width:38px;height:38px;flex:none;font-size:15px}
  .ai-avatar{border-radius:12px}
  .ai-head{display:flex;align-items:center;gap:9px;margin-bottom:8px;flex-wrap:wrap}
  .msg-meta{display:flex;align-items:center;gap:4px;color:var(--faint);font-size:12px;margin-top:6px}
  .msg-meta.left{justify-content:flex-start}
  .msg-meta .right{margin-left:auto}
  .md-line{margin:0 0 6px}
  .md-line:last-child{margin-bottom:0}
  .inline-code{background:rgba(255,46,99,.14);color:#ff9dbd;border-radius:6px;padding:1px 6px;font-size:.92em}
  .code-block{background:rgba(0,0,0,.55);border:1px solid var(--border);border-radius:14px;margin:10px 0;overflow:hidden}
  .code-head{display:flex;align-items:center;gap:10px;padding:8px 12px;border-bottom:1px solid var(--border);color:var(--muted);font-size:12.5px}
  .dots{display:flex;gap:5px}.dots i{width:10px;height:10px;border-radius:50%;background:#ff5f57}
  .dots i:nth-child(2){background:#febc2e}.dots i:nth-child(3){background:#28c840}
  .code-block pre{margin:0;padding:14px;overflow:auto;font-size:13px;line-height:1.6}
  .reasoning{border:1px dashed rgba(255,77,141,.35);border-radius:14px;padding:10px 14px;margin-bottom:10px;color:var(--muted);font-size:13.5px}
  .reasoning summary{cursor:pointer;font-weight:700;color:var(--rose)}
  .tool-label{font-size:11px;letter-spacing:1.1px;color:var(--faint);font-weight:700;margin:4px 0 8px;display:flex;gap:8px;align-items:center}
  .tool-call{border:1px solid var(--border);background:rgba(0,0,0,.35);border-radius:14px;margin-bottom:8px;overflow:hidden}
  .tool-call summary{display:flex;align-items:center;gap:10px;padding:11px 14px;cursor:pointer;list-style:none}
  .tool-call summary::-webkit-details-marker{display:none}
  .tool-ico{width:30px;height:30px;flex:none;display:grid;place-items:center;border-radius:9px;background:var(--grad-soft);border:1px solid rgba(255,77,141,.35)}
  .tool-args-preview{white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:300px}
  .tool-call pre{border:none;border-radius:0;border-top:1px solid var(--border)}
  .typing{display:inline-flex;gap:6px;align-items:center;padding:18px 20px}
  .typing i{width:8px;height:8px;border-radius:50%;background:var(--rose);animation:bounce 1.1s infinite}
  .typing i:nth-child(2){animation-delay:.15s}.typing i:nth-child(3){animation-delay:.3s}
  @keyframes bounce{0%,60%,100%{transform:translateY(0);opacity:.45}30%{transform:translateY(-6px);opacity:1}}

  .composer{margin:0 20px 14px;border:1px solid rgba(255,77,141,.4);border-radius:22px;background:rgba(20,10,16,.72);backdrop-filter:blur(18px);box-shadow:0 14px 40px rgba(255,46,99,.14);padding:8px 10px 10px}
  .composer textarea{border:none;background:none;resize:none;padding:10px 12px 4px}
  .composer textarea:focus{box-shadow:none}
  .composer-bar{display:flex;align-items:center;gap:12px;padding:2px 6px 0}
  .composer-model{margin-left:auto;max-width:44%;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .send-btn{width:40px;height:40px;flex:none;border:none;border-radius:13px;background:var(--grad);color:#fff;font-size:19px;font-weight:800;box-shadow:0 10px 24px rgba(255,46,99,.42)}
  .send-btn:disabled{opacity:.45;cursor:not-allowed;box-shadow:none}
  .chat-foot{display:flex;align-items:center;gap:22px;flex-wrap:wrap;padding:10px 20px 14px;color:var(--muted);font-size:12.5px;border-top:1px solid rgba(255,255,255,.05)}
  .ctx{display:flex;align-items:center;gap:10px}
  .ctx-bar{width:130px;display:inline-block;vertical-align:middle}
  @media(max-width:1050px){.chat-shell{grid-template-columns:1fr}.chat-side{position:static;max-height:none}.conv-scroll{max-height:260px}}
  @media(max-width:640px){.params{grid-template-columns:1fr}.messages{padding:18px 14px}.bubble-wrap{max-width:92%}.model-select{max-width:200px}}
</style>
