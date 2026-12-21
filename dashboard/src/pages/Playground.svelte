<script>
  import { streamChat } from '../lib/api.js';
  import { demoReply } from '../lib/demo.js';
  let { data, toast, initialModel } = $props();
  const models = $derived(data.models.filter((m) => m.enabled !== false));
  let model = $state(''), system = $state('You are a helpful assistant.'), temp = $state(0.7);
  let input = $state(''), messages = $state([]), streaming = $state(false), stats = $state('');
  let controller;
  $effect(() => {
    if (!model) model = initialModel || data.settings?.defaultModel || models[0]?.id || '';
  });
  $effect(() => { if (initialModel) model = initialModel; });

  async function send() {
    const text = input.trim();
    if (!text || streaming) return;
    if (!model) return toast('Add and enable a provider first', true);
    input = ''; stats = '';
    messages = [...messages, { role: 'user', content: text }, { role: 'assistant', content: '' }];
    const idx = messages.length - 1;
    streaming = true;
    const started = performance.now(); let chars = 0;
    const payload = [
      ...(system.trim() ? [{ role: 'system', content: system.trim() }] : []),
      ...messages.slice(0, -1).map(({ role, content }) => ({ role, content }))
    ];
    const onToken = (t) => { chars += t.length; messages[idx].content += t; messages = messages; };
    try {
      if (data.demo) throw new Error('demo');
      controller = new AbortController();
      await streamChat({ model, messages: payload, temperature: Number(temp), signal: controller.signal, onToken });
      if (!messages[idx].content) messages[idx].content = '(empty response)';
    } catch (e) {
      if (e.name === 'AbortError') messages[idx].content += '\n[stopped]';
      else if (data.demo || e instanceof TypeError) {
        for (const w of demoReply.split(/(?<=\s)/)) {
          if (!streaming) break;
          onToken(w); await new Promise((r) => setTimeout(r, 24));
        }
      } else { messages[idx].content = `⚠ ${e.message}`; toast(e.message, true); }
    } finally {
      streaming = false;
      const secs = (performance.now() - started) / 1000;
      stats = `${model} · ${secs.toFixed(1)}s · ~${Math.ceil(chars / 4)} tokens${secs > 0 ? ` · ${Math.round(chars / 4 / secs)} tok/s` : ''}`;
    }
  }
</script>

<div class="grid" style="grid-template-columns:300px 1fr" id="pg-grid">
  <div class="card" style="align-self:start">
    <h3>Playground</h3><p class="sub">Stream from any connected model via <code>/v1/chat/completions</code>.</p>
    <div class="field" style="margin-top:18px"><label for="pgm">Model</label>
      <select id="pgm" bind:value={model}>
        {#each models as m}<option value={m.id}>{m.id}</option>{/each}
        {#if !models.length}<option value="">No enabled models</option>{/if}
      </select></div>
    <div class="field"><label for="pgs">System prompt</label><textarea id="pgs" rows="3" bind:value={system}></textarea></div>
    <div class="field"><label for="pgt">Temperature · {temp}</label>
      <input id="pgt" type="range" min="0" max="2" step="0.1" bind:value={temp}/></div>
    <button class="btn" style="width:100%" onclick={() => { messages = []; stats = ''; }}>Clear conversation</button>
    {#if stats}<p class="muted small" style="margin-top:14px">{stats}</p>{/if}
  </div>

  <div class="card">
    <div class="chat">
      {#if !messages.length}
        <div class="empty" style="margin:auto"><div class="big">✦</div>
          Ask anything — replies stream token by token.<br/>
          <span class="small">Try: “Explain how a local AI gateway works in 3 lines.”</span></div>
      {/if}
      {#each messages as m, i}
        <div class="msg {m.role} {streaming && i === messages.length - 1 && m.role === 'assistant' ? 'cursor' : ''}">
          <div class="who">{m.role === 'user' ? 'You' : model}</div>{m.content || '…'}</div>
      {/each}
    </div>
    <div class="row" style="margin-top:16px;align-items:flex-end">
      <textarea rows="2" placeholder="Message… (Enter to send, Shift+Enter for new line)" bind:value={input}
        onkeydown={(e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); } }}></textarea>
      {#if streaming}
        <button class="btn danger" onclick={() => { streaming = false; controller?.abort(); }}>■ Stop</button>
      {:else}
        <button class="btn primary" style="padding:13px 26px" onclick={send}>Send →</button>
      {/if}
    </div>
  </div>
</div>
<style>@media(max-width:900px){#pg-grid{grid-template-columns:1fr !important}}</style>
