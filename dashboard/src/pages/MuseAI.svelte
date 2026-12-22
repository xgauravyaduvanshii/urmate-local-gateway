<script>
  import { onMount } from 'svelte';
  import WebAccounts from '../components/WebAccounts.svelte';
  let { data, toast, refresh } = $props();

  // Built-in MuseAI — the gateway's top feature. All state comes from
  // /api/museai/* (sidecar lifecycle, cookie sync, voice catalog, media).
  let status = $state(null);
  let unreachable = $state(false);
  let busy = $state('');
  let tab = $state('chat');

  // Setup
  let syncPassword = $state('');
  let port = $state(8766);

  // Voice picker
  let voiceQuery = $state('');
  let voiceGender = $state('');
  let voices = $state([]);
  let voiceTotal = $state(0);
  let voiceCatalogTotal = $state(1298);
  let selectedVoice = $state(null);
  let voiceTimer;

  // Chat
  let chatInput = $state('');
  let chatMessages = $state([]);
  let chatting = $state(false);

  // Image / video
  let imagePrompt = $state('');
  let imageResult = $state(null);
  let imaging = $state(false);
  let videoPrompt = $state('');
  let videoResult = $state(null);
  let videoStatus = $state('');
  let videoing = $state(false);

  // Call (mic + speech recognition + MuseAI chat + TTS loop)
  let callActive = $state(false);
  let callState = $state('idle'); // idle | listening | thinking | speaking
  let callLog = $state([]);
  let recognition = null;
  let callAudio = null;
  const sttSupported = typeof window !== 'undefined' &&
    !!(window.SpeechRecognition || window.webkitSpeechRecognition);

  async function api(path, opts = {}) {
    const res = await fetch(path, {
      headers: { 'content-type': 'application/json' },
      ...opts,
      body: opts.body === undefined ? undefined : JSON.stringify(opts.body)
    });
    const text = await res.text();
    let body = null;
    try { body = text ? JSON.parse(text) : null; } catch { /* non-JSON */ }
    if (!res.ok) throw new Error(body?.error?.message || body?.error || `HTTP ${res.status}`);
    return body;
  }

  async function loadStatus() {
    try {
      status = await api('/api/museai/status');
      unreachable = false;
      port = status.port;
      if (!selectedVoice && status.voiceId) {
        selectedVoice = { voiceId: status.voiceId, name: status.voiceId };
      }
    } catch {
      unreachable = true;
    }
  }

  async function loadVoices() {
    try {
      const q = new URLSearchParams({ limit: '60' });
      if (voiceQuery.trim()) q.set('q', voiceQuery.trim());
      if (voiceGender) q.set('gender', voiceGender);
      const r = await api(`/api/museai/voices?${q}`);
      voices = r.voices || [];
      voiceTotal = r.total ?? voices.length;
      voiceCatalogTotal = r.catalogTotal ?? voiceCatalogTotal;
    } catch { /* status banner already explains */ }
  }
  function queueVoiceSearch() {
    clearTimeout(voiceTimer);
    voiceTimer = setTimeout(loadVoices, 250);
  }

  onMount(() => { loadStatus(); loadVoices(); });

  async function act(name, fn, doneMsg) {
    busy = name;
    try {
      status = await fn();
      if (doneMsg) toast(doneMsg);
      refresh?.();
    } catch (e) { toast(e.message, true); }
    finally { busy = ''; }
  }
  const start = () => act('start', () => api('/api/museai/start', { method: 'POST', body: {} }),
    'MuseAI started — its models now lead /v1/models');
  const stop = () => { endCall(); act('stop', () => api('/api/museai/stop', { method: 'POST', body: {} }),
    'MuseAI stopped'); };
  const savePassword = () => act('password', async () => {
    const s = await api('/api/museai/sync-password', { method: 'POST', body: { password: syncPassword } });
    syncPassword = '';
    return s;
  }, 'Sync password saved (stored hashed). Use the same password in the extension.');
  const savePort = () => act('port',
    () => api('/api/museai/config', { method: 'POST', body: { port: Number(port) } }),
    'MuseAI port saved');
  async function pickVoice(v) {
    selectedVoice = v;
    try {
      status = await api('/api/museai/config', { method: 'POST', body: { voiceId: v.voiceId } });
      toast(`Voice set to ${v.name}`);
    } catch (e) { toast(e.message, true); }
  }

  const running = $derived(!!status?.running);
  const ready = $derived(running && status?.cookieConfigured);

  // Split a chat reply into text + embedded images (markdown data URIs / URLs).
  function parts(content) {
    const out = [];
    const re = /!\[[^\]]*\]\((data:image\/[^)]+|https?:\/\/[^)\s]+)\)/g;
    let last = 0, m;
    while ((m = re.exec(content))) {
      if (m.index > last) out.push({ type: 'text', text: content.slice(last, m.index) });
      out.push({ type: 'image', src: m[1] });
      last = m.index + m[0].length;
    }
    if (last < content.length) out.push({ type: 'text', text: content.slice(last) });
    return out.length ? out : [{ type: 'text', text: content }];
  }

  async function sendChat() {
    const text = chatInput.trim();
    if (!text || chatting) return;
    chatInput = '';
    chatMessages = [...chatMessages, { role: 'user', content: text }];
    chatting = true;
    try {
      const r = await api('/api/museai/chat', {
        method: 'POST',
        body: { model: 'museai-chat', messages: chatMessages.map(({ role, content }) => ({ role, content })) }
      });
      const reply = r.choices?.[0]?.message?.content || '(empty response)';
      chatMessages = [...chatMessages, { role: 'assistant', content: reply }];
    } catch (e) {
      chatMessages = [...chatMessages, { role: 'assistant', content: `⚠ ${e.message}` }];
      toast(e.message, true);
    } finally { chatting = false; }
  }

  function mediaSrc(item, kind) {
    if (!item) return null;
    if (item.url) return item.url;
    if (item.b64_json) return `data:${kind === 'video' ? 'video/mp4' : 'image/png'};base64,${item.b64_json}`;
    return null;
  }

  async function generateImage() {
    const prompt = imagePrompt.trim();
    if (!prompt || imaging) return;
    imaging = true; imageResult = null;
    try {
      const r = await api('/api/museai/image', { method: 'POST', body: { prompt } });
      imageResult = mediaSrc(r.data?.[0], 'image');
      if (!imageResult) toast('Image finished but no image data was returned', true);
    } catch (e) { toast(e.message, true); }
    finally { imaging = false; }
  }

  async function generateVideo() {
    const prompt = videoPrompt.trim();
    if (!prompt || videoing) return;
    videoing = true; videoResult = null; videoStatus = 'Submitting job…';
    try {
      const job = await api('/api/museai/video', { method: 'POST', body: { prompt } });
      if (mediaSrc(job.data?.[0], 'video')) {
        videoResult = mediaSrc(job.data[0], 'video');
        videoStatus = 'Completed';
        return;
      }
      const id = job.id;
      if (!id) throw new Error('Video job returned no id');
      for (let i = 0; i < 90; i++) {
        videoStatus = `Generating… (${(i + 1) * 4}s)`;
        await new Promise((r) => setTimeout(r, 4000));
        const poll = await api(`/api/museai/video/${id}`);
        if (poll.status === 'completed' || mediaSrc(poll.data?.[0], 'video')) {
          videoResult = mediaSrc(poll.data?.[0], 'video');
          videoStatus = 'Completed';
          return;
        }
        if (poll.status === 'failed') throw new Error(poll.error?.message || 'Video generation failed');
      }
      videoStatus = 'Still generating — check back in a minute.';
    } catch (e) { videoStatus = ''; toast(e.message, true); }
    finally { videoing = false; }
  }

  async function speak(text) {
    const res = await fetch('/api/museai/tts', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ input: text, voice: selectedVoice?.voiceId || status?.voiceId })
    });
    if (!res.ok) {
      const body = await res.json().catch(() => null);
      throw new Error(body?.error?.message || `TTS failed (HTTP ${res.status})`);
    }
    const url = URL.createObjectURL(await res.blob());
    callAudio = new Audio(url);
    await new Promise((resolve, reject) => {
      callAudio.onended = resolve;
      callAudio.onerror = reject;
      callAudio.play().catch(reject);
    });
    URL.revokeObjectURL(url);
  }

  async function callTurn(heard) {
    callState = 'thinking';
    callLog = [...callLog, { role: 'user', content: heard }];
    try {
      const r = await api('/api/museai/chat', {
        method: 'POST',
        body: {
          model: 'museai-chat',
          messages: [
            { role: 'system', content: 'You are in a voice call. Reply briefly and naturally, in plain spoken sentences with no markdown.' },
            ...callLog.map(({ role, content }) => ({ role, content }))
          ]
        }
      });
      const reply = (r.choices?.[0]?.message?.content || '').replace(/!\[[^\]]*\]\([^)]*\)/g, '').trim();
      callLog = [...callLog, { role: 'assistant', content: reply }];
      if (!callActive) return;
      callState = 'speaking';
      await speak(reply);
    } catch (e) {
      callLog = [...callLog, { role: 'assistant', content: `⚠ ${e.message}` }];
    }
    if (callActive) listen();
    else callState = 'idle';
  }

  function listen() {
    if (!sttSupported || !callActive) return;
    const SR = window.SpeechRecognition || window.webkitSpeechRecognition;
    recognition = new SR();
    recognition.lang = 'en-US';
    recognition.interimResults = false;
    callState = 'listening';
    recognition.onresult = (e) => {
      const heard = e.results?.[0]?.[0]?.transcript?.trim();
      if (heard && callActive) callTurn(heard);
      else if (callActive) listen();
    };
    recognition.onerror = () => { if (callActive && callState === 'listening') setTimeout(listen, 600); };
    recognition.onend = () => {
      if (callActive && callState === 'listening') setTimeout(listen, 300);
    };
    try { recognition.start(); } catch { /* already started */ }
  }

  function startCall() {
    if (!ready) return toast('Start MuseAI and sync your cookie first', true);
    if (!sttSupported) return toast('Speech recognition is not supported in this browser — try Chrome', true);
    callActive = true;
    listen();
  }
  function endCall() {
    callActive = false;
    callState = 'idle';
    try { recognition?.stop(); } catch { /* noop */ }
    try { callAudio?.pause(); } catch { /* noop */ }
  }
</script>

<div class="card" style="margin-bottom:12px;border-color:rgba(255,77,141,.45)">
  <div class="row">
    <div>
      <h3>✦ MuseAI <span class="pill pink">NEW · Top feature</span></h3>
      <p class="sub">Built-in muse.ai API — chat with tool calls, image &amp; video generation and
        text-to-speech in {voiceCatalogTotal.toLocaleString()} voices, managed by this gateway.
        When running, <code>museai/museai-chat</code>, <code>museai-image</code>,
        <code>museai-video</code> and <code>museai-tts</code> lead <code>/v1/models</code>.</p>
    </div>
    <span class="pill {running ? '' : 'amber'} right">{running ? '● Running' : '● Stopped'}</span>
  </div>

  {#if unreachable || data.demo}
    <div class="banner" style="margin-top:10px" role="status">⚠ <span>The gateway API is unreachable,
      so MuseAI controls are unavailable here. Start the gateway and reload for live controls.</span></div>
  {:else if !status}
    <p class="muted small" style="margin-top:10px">Loading MuseAI status…</p>
  {:else}
    <div class="grid g4" style="margin-top:12px">
      <div><div class="muted small">Sidecar</div>
        <b>{running ? `Running · pid ${status.pid}` : 'Stopped'}</b>
        <div class="muted small mono">{status.baseUrl}</div></div>
      <div><div class="muted small">Cookie</div>
        <b>{status.cookieConfigured ? '✓ Synced' : 'Not set'}</b>
        <div class="muted small">{status.lastSyncAt ? `last sync ${new Date(status.lastSyncAt).toLocaleString()}` : 'sync via the extension'}</div></div>
      <div><div class="muted small">Cookie sync</div>
        <b>{status.syncPasswordSet ? '✓ Password set' : 'No password'}</b>
        <div class="muted small">extension → <code>/api/museai/cookie-sync</code></div></div>
      <div><div class="muted small">Voices</div>
        <b>{voiceCatalogTotal.toLocaleString()} voices</b>
        <div class="muted small mono" style="overflow:hidden;text-overflow:ellipsis">{selectedVoice?.name || status.voiceId}</div></div>
    </div>

    <div class="row" style="margin-top:12px;flex-wrap:wrap;gap:8px">
      {#if running}
        <button class="btn" disabled={busy} onclick={stop}>{busy === 'stop' ? 'Stopping…' : '■ Stop MuseAI'}</button>
      {:else}
        <button class="btn primary" disabled={busy || !status.scriptFound} onclick={start}>
          {busy === 'start' ? 'Starting…' : '▶ Start MuseAI'}</button>
      {/if}
      <button class="btn" onclick={() => { loadStatus(); loadVoices(); }}>↻ Refresh status</button>
      {#if !status.scriptFound}
        <span class="pill amber">Sidecar not found — run from the repo root or set ULG_MUSEAI_SCRIPT</span>
      {:else if running && !status.cookieConfigured}
        <span class="pill amber">Running, but no cookie yet — sync one below</span>
      {:else if ready}
        <span class="pill">✓ Ready — models are live at the top of /v1/models</span>
      {/if}
    </div>
  {/if}
</div>

<div class="grid g2" style="margin-bottom:12px" id="museai-setup">
  <div class="card">
    <h3>Cookie sync</h3>
    <p class="sub">Set a password here, install the <b>Urmate MuseAI Cookie Sync</b> extension
      (<code>extension/</code> in this repo), log in at muse.ai, and enter the same password with
      gateway URL <code>{location.origin}</code>. Your cookie then stays synced automatically —
      it is stored only in <code>~/.urmate-gateway/museai/</code> and never shown here.</p>
    <div class="field" style="margin-top:10px"><label for="mai-pw">Sync password</label>
      <input id="mai-pw" type="password" bind:value={syncPassword} autocomplete="new-password"
        placeholder={status?.syncPasswordSet ? 'Set a new password…' : 'At least 6 characters'}/></div>
    <button class="btn primary sm" disabled={busy || syncPassword.length < 6} onclick={savePassword}>
      {busy === 'password' ? 'Saving…' : status?.syncPasswordSet ? 'Change password' : 'Set password'}</button>
    <div class="field" style="margin-top:12px"><label for="mai-port">Sidecar port</label>
      <input id="mai-port" type="number" min="1024" max="65535" bind:value={port}/></div>
    <button class="btn sm" disabled={busy} onclick={savePort}>Save port</button>
    <span class="muted small">Python 3 + <code>pip install cryptography</code> required.</span>
  </div>

  <div class="card">
    <div class="row"><div><h3>Voice picker</h3>
      <p class="sub">Search all {voiceCatalogTotal.toLocaleString()} MuseAI voices for TTS and calls.</p></div>
      <span class="pill pink right">{voiceTotal.toLocaleString()} match{voiceTotal === 1 ? '' : 'es'}</span></div>
    <div class="row" style="margin-top:12px;gap:8px">
      <input style="flex:1" placeholder="Search name, tone, language…" bind:value={voiceQuery}
        oninput={queueVoiceSearch} aria-label="Search voices"/>
      <select bind:value={voiceGender} onchange={loadVoices} aria-label="Gender filter">
        <option value="">All genders</option><option value="female">Female</option><option value="male">Male</option>
      </select>
    </div>
    <div style="max-height:300px;overflow:auto;margin-top:10px">
      {#each voices as v (v.voiceId + v.name)}
        <button class="check {selectedVoice?.voiceId === v.voiceId ? 'done' : ''}"
          style="width:100%;text-align:left;background:none;border:none;border-bottom:1px solid rgba(255,255,255,.05);cursor:pointer;color:inherit"
          onclick={() => pickVoice(v)}>
          <span class="box" aria-hidden="true">{selectedVoice?.voiceId === v.voiceId ? '✓' : '♪'}</span>
          <span style="min-width:0"><b>{v.name}</b>
            <span class="muted small" style="display:block">{v.tone} · {v.language} · {v.gender}</span></span>
          <code class="small right muted">{v.voiceId}</code>
        </button>
      {:else}
        <div class="empty">No voices match — clear the search.</div>
      {/each}
    </div>
    {#if voiceTotal > voices.length}
      <p class="muted small">Showing first {voices.length} — refine the search to narrow down.</p>
    {/if}
  </div>
</div>

<div class="card">
  <div class="tabs" role="tablist" aria-label="MuseAI tools">
    {#each [['chat', '💬 Chat'], ['image', '🖼 Image'], ['video', '🎬 Video'], ['call', '📞 Call']] as [id, label]}
      <button role="tab" aria-selected={tab === id} class={tab === id ? 'active' : ''}
        onclick={() => { if (id !== 'call') endCall(); tab = id; }}>{label}</button>
    {/each}
  </div>

  {#if tab === 'chat'}
    <div class="chat" style="margin-top:10px">
      {#each chatMessages as m}
        <div class="msg {m.role}">
          {#each parts(m.content) as p}
            {#if p.type === 'image'}<img src={p.src} alt="Generated by MuseAI" style="max-width:100%;border-radius:14px;display:block;margin:8px 0"/>
            {:else}<span style="white-space:pre-wrap">{p.text}</span>{/if}
          {/each}
        </div>
      {:else}
        <div class="empty"><div class="big">💬</div>Chat with <code>museai-chat</code> — tool calls and generated images included.</div>
      {/each}
      {#if chatting}<div class="msg assistant muted">MuseAI is thinking…</div>{/if}
    </div>
    <div class="row" style="margin-top:12px;gap:8px">
      <input style="flex:1" placeholder="Message MuseAI…" bind:value={chatInput}
        onkeydown={(e) => e.key === 'Enter' && sendChat()} aria-label="Chat message"/>
      <button class="btn primary" disabled={chatting || !chatInput.trim()} onclick={sendChat}>Send</button>
      {#if chatMessages.length}<button class="btn" onclick={() => (chatMessages = [])}>Clear</button>{/if}
    </div>

  {:else if tab === 'image'}
    <div class="row" style="margin-top:10px;gap:8px">
      <input style="flex:1" placeholder="Describe the image…" bind:value={imagePrompt}
        onkeydown={(e) => e.key === 'Enter' && generateImage()} aria-label="Image prompt"/>
      <button class="btn primary" disabled={imaging || !imagePrompt.trim()} onclick={generateImage}>
        {imaging ? 'Generating…' : 'Generate image'}</button>
    </div>
    {#if imaging}<div class="empty" style="margin-top:10px"><div class="big">🖼</div>Generating your image — this can take a little while…</div>
    {:else if imageResult}
      <img src={imageResult} alt={imagePrompt} style="max-width:100%;border-radius:18px;margin-top:10px;display:block"/>
    {:else}<div class="empty" style="margin-top:10px"><div class="big">🖼</div>Generated images appear here and are saved under <code>~/.urmate-gateway/museai/generated/</code>.</div>{/if}

  {:else if tab === 'video'}
    <div class="row" style="margin-top:10px;gap:8px">
      <input style="flex:1" placeholder="Describe the video…" bind:value={videoPrompt}
        onkeydown={(e) => e.key === 'Enter' && generateVideo()} aria-label="Video prompt"/>
      <button class="btn primary" disabled={videoing || !videoPrompt.trim()} onclick={generateVideo}>
        {videoing ? 'Generating…' : 'Generate video'}</button>
    </div>
    {#if videoStatus}<p class="muted small" style="margin-top:12px" role="status">{videoStatus}</p>{/if}
    {#if videoResult}
      <!-- svelte-ignore a11y_media_has_caption (generated clip, no caption track exists) -->
      <video src={videoResult} controls style="max-width:100%;border-radius:18px;margin-top:10px;display:block"></video>
    {:else if !videoing}<div class="empty" style="margin-top:10px"><div class="big">🎬</div>Video generation runs as an async job and can take a few minutes.</div>{/if}

  {:else if tab === 'call'}
    <p class="sub" style="margin-top:10px">Talk to MuseAI: your microphone is transcribed in the
      browser, MuseAI replies, and the reply is spoken in the selected voice
      (<b>{selectedVoice?.name || status?.voiceId || 'default'}</b>). The loop continues until you hang up.</p>
    {#if !sttSupported}
      <div class="banner" style="margin-top:12px" role="status">⚠ <span>Speech recognition is not
        supported in this browser — open the dashboard in Chrome to use Call.</span></div>
    {/if}
    <div class="row" style="margin-top:10px;gap:8px">
      {#if callActive}
        <button class="btn primary" onclick={endCall}>■ Hang up</button>
        <span class="pill pink" role="status">
          {callState === 'listening' ? '🎙 Listening…' : callState === 'thinking' ? '💭 Thinking…' : callState === 'speaking' ? '🔊 Speaking…' : 'In call'}
        </span>
      {:else}
        <button class="btn primary" disabled={!sttSupported} onclick={startCall}>📞 Start call</button>
        {#if callLog.length}<button class="btn" onclick={() => (callLog = [])}>Clear transcript</button>{/if}
      {/if}
    </div>
    <div class="chat" style="margin-top:10px">
      {#each callLog as m}
        <div class="msg {m.role}"><span style="white-space:pre-wrap">{m.content}</span></div>
      {:else}
        <div class="empty"><div class="big">📞</div>The call transcript appears here.</div>
      {/each}
    </div>
  {/if}
</div>


  <WebAccounts provider="museai" name="MuseAI" {toast}/>

<style>@media(max-width:1100px){#museai-setup{grid-template-columns:1fr !important}}</style>
