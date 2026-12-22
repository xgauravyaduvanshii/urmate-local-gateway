<script>
  // Chat — conversation sidebar (localStorage history), streaming replies via
  // /v1/chat/completions (SSE), model list from /v1/models, tool-call blocks.
  // Media testing: file attachments (images as OpenAI image_url data-URI
  // parts, text files inlined, audio/video playable in the bubble) plus
  // Image / Video / Audio modes backed by the MuseAI sidecar
  // (/api/museai/image|video|tts). When the sidecar/cookie is unavailable the
  // bubble shows the exact error and a clearly labelled DEMO placeholder.
  // Layout follows design/chat-design-gateway.webp (primary) + chat-design-1/2.
  import { onMount, tick } from 'svelte';
  import { streamChat, listGatewayModels, copyText, compact, fmt,
    museaiStatus, museaiImage, museaiVideo, museaiTts } from '../lib/api.js';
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

  // Persist conversations, but never blow up localStorage with media:
  // data URIs longer than 200 KB (and session-only blob: URLs) are replaced
  // with a placeholder note in the stored copy. In-memory messages keep the
  // real media, so the current session is unaffected.
  const MAX_PERSIST_DATA = 200 * 1024;
  const stripDataUris = (text, limit = MAX_PERSIST_DATA) =>
    String(text ?? '').replace(/data:[^)\s"']+/g, (u) =>
      u.length > limit ? '[media omitted from local history — larger than 200 KB]' : u);
  function convsForStorage(limit = MAX_PERSIST_DATA, textLimit = 64 * 1024) {
    return conversations.slice(0, 100).map((c) => ({
      ...c,
      messages: c.messages.map((m) => ({
        ...m,
        pending: '',
        content: stripDataUris(m.content, limit),
        reasoning: stripDataUris(m.reasoning || '', limit),
        attachments: (m.attachments || []).map((a) => {
          const { src, dataUrl, ...rest } = a;
          const keep = dataUrl && dataUrl.length <= limit ? { dataUrl } : {};
          const dropped = src || (dataUrl && !keep.dataUrl);
          if (rest.text && rest.text.length > textLimit) {
            rest.text = rest.text.slice(0, textLimit);
            rest.truncated = true;
          }
          return { ...rest, ...keep,
            ...(dropped && !rest.note
              ? { note: 'Media preview was not saved locally (session-only or larger than 200 KB).' }
              : {}) };
        }),
        media: (m.media || []).map((x) => {
          const keepSrc = x.src && !x.src.startsWith('blob:') && x.src.length <= limit;
          return { ...x,
            src: keepSrc ? x.src : null,
            poster: x.poster && x.poster.length <= limit ? x.poster : undefined,
            note: x.note || (x.src && !keepSrc
              ? 'Media was not saved locally (larger than 200 KB) — regenerate to view it again.'
              : undefined) };
        })
      }))
    }));
  }
  function save() {
    try {
      localStorage.setItem(LS_CONVS, JSON.stringify(convsForStorage()));
      localStorage.setItem(LS_ACTIVE, activeId);
    } catch {
      // Quota hit anyway: retry with every data URI stripped.
      try {
        localStorage.setItem(LS_CONVS, JSON.stringify(convsForStorage(0, 2048)));
        localStorage.setItem(LS_ACTIVE, activeId);
      } catch { /* storage full/blocked — chat still works in-memory */ }
    }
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
  let voiceId = $state(''); // optional MuseAI voice override for Audio mode

  // Generation mode (segmented control in the composer).
  let mode = $state('chat'); // chat | image | video | audio
  const MODES = [['chat', '💬 Chat'], ['image', '🖼 Image'], ['video', '🎬 Video'], ['audio', '🔊 Audio']];
  const composerPlaceholder = $derived(
    mode === 'image' ? 'Describe the image to generate…  (Enter to generate)'
    : mode === 'video' ? 'Describe the video to generate…  (Enter to generate)'
    : mode === 'audio' ? 'Type the text to speak…  (Enter to generate audio)'
    : 'Message Urmate…  (Shift + Enter for new line, paste or drop files to attach)');
  const canSend = $derived(!streaming &&
    (mode === 'chat' ? !!(input.trim() || attachments.length) : !!input.trim()));

  // ---- attachments ----------------------------------------------------------
  // { id, name, size, type, kind: image|audio|video|file,
  //   dataUrl? (images), src? (audio/video object URL), text? (text files),
  //   truncated?, note? }
  let attachments = $state([]);
  let dragOver = $state(false);
  let fileInput;
  const MAX_ATTACHMENTS = 10;
  const TEXT_EXT = /\.(txt|md|markdown|json|jsonl|csv|tsv|log|xml|ya?ml|toml|ini|env|js|mjs|cjs|ts|tsx|jsx|svelte|vue|html?|css|scss|py|rb|go|rs|java|c|h|cpp|hpp|cs|php|sh|sql)$/i;
  const fmtBytes = (n) => n == null ? ''
    : n < 1024 ? `${n} B`
    : n < 1024 * 1024 ? `${(n / 1024).toFixed(1)} KB`
    : `${(n / (1024 * 1024)).toFixed(1)} MB`;
  const kindOf = (file) =>
    file.type.startsWith('image/') ? 'image'
    : file.type.startsWith('audio/') ? 'audio'
    : file.type.startsWith('video/') ? 'video' : 'file';
  const isTextLike = (file) =>
    file.type.startsWith('text/') ||
    ['application/json', 'application/xml', 'application/javascript'].includes(file.type) ||
    TEXT_EXT.test(file.name || '');
  const readAsDataUrl = (file) => new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(r.result);
    r.onerror = () => reject(r.error || new Error('read failed'));
    r.readAsDataURL(file);
  });

  async function addFiles(fileList) {
    const files = [...(fileList || [])];
    if (!files.length) return;
    for (const file of files) {
      if (attachments.length >= MAX_ATTACHMENTS) {
        toast(`At most ${MAX_ATTACHMENTS} attachments per message`, true);
        break;
      }
      const kind = kindOf(file);
      if (kind === 'image' && file.size > 10 * 1024 * 1024) {
        toast(`${file.name} is larger than 10 MB — image skipped`, true);
        continue;
      }
      if (file.size > 25 * 1024 * 1024) {
        toast(`${file.name} is larger than 25 MB — skipped`, true);
        continue;
      }
      const att = { id: uid(), name: file.name || 'pasted-image.png',
        size: file.size, type: file.type || '', kind };
      try {
        if (kind === 'image') att.dataUrl = await readAsDataUrl(file);
        else if (kind === 'audio' || kind === 'video') att.src = URL.createObjectURL(file);
        else if (isTextLike(file)) {
          att.text = await file.slice(0, 64 * 1024).text();
          att.truncated = file.size > 64 * 1024;
        } else {
          att.note = 'Binary file — name and type are sent, contents are not included.';
        }
      } catch {
        att.note = 'Could not read this file.';
      }
      attachments = [...attachments, att];
    }
  }
  function removeAttachment(id) {
    const att = attachments.find((a) => a.id === id);
    if (att?.src?.startsWith('blob:')) URL.revokeObjectURL(att.src);
    attachments = attachments.filter((a) => a.id !== id);
  }
  function onPaste(e) {
    const files = [...(e.clipboardData?.files || [])];
    if (files.length) { e.preventDefault(); addFiles(files); }
  }
  function onDrop(e) {
    e.preventDefault(); dragOver = false;
    if (e.dataTransfer?.files?.length) addFiles(e.dataTransfer.files);
  }

  // ---- microphone dictation (Web Speech API) --------------------------------
  const sttSupported = typeof window !== 'undefined' &&
    !!(window.SpeechRecognition || window.webkitSpeechRecognition);
  let listening = $state(false);
  let recognition = null;
  function toggleMic() {
    if (listening) { recognition?.stop(); return; }
    if (!sttSupported) return toast('Speech recognition is not supported in this browser — try Chrome', true);
    const SR = window.SpeechRecognition || window.webkitSpeechRecognition;
    recognition = new SR();
    recognition.lang = 'en-US';
    recognition.interimResults = true;
    recognition.continuous = true;
    const base = input.trim() ? input.replace(/\s*$/, '') + ' ' : '';
    recognition.onresult = (e) => {
      let fin = '', interim = '';
      for (const r of e.results) {
        if (r.isFinal) fin += r[0].transcript;
        else interim += r[0].transcript;
      }
      input = (base + fin + (interim ? ' ' + interim : '')).replace(/\s+/g, ' ').trimStart();
    };
    recognition.onerror = (e) => {
      listening = false;
      if (e.error !== 'aborted' && e.error !== 'no-speech') {
        toast(`Microphone error: ${e.error}`, true);
      }
    };
    recognition.onend = () => { listening = false; };
    try { recognition.start(); listening = true; }
    catch { toast('Could not start the microphone', true); }
  }
  let lastLatencyMs = $state(null);
  let controller, scroller;
  const ctxUsed = $derived(Math.ceil(messages.reduce((n, m) =>
    n + stripDataUris(m.content, 0).length +
    (m.attachments || []).reduce((k, a) => k + (a.text?.length || 0) + (a.kind === 'image' ? 1024 : 0), 0),
    0) / 4));
  const suggestions = ['Explain how a local AI gateway works in 3 lines', 'Write a debounce hook in TypeScript', 'Debug a request timeout on large prompts', 'Compare two models for coding'];

  async function scrollDown(force = false) {
    await tick();
    if (!scroller) return;
    const nearBottom = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 220;
    if (force || nearBottom) scroller.scrollTop = scroller.scrollHeight;
  }
  function stop() { controller?.abort(); }

  // ---- payload building -----------------------------------------------------
  function attNote(a) {
    const head = `[Attachment: ${a.name} (${a.type || a.kind}, ${fmtBytes(a.size)})]`;
    if (a.text != null) {
      return `${head}\n\`\`\`\n${a.text}\n\`\`\`${a.truncated ? '\n[truncated at 64 KB]' : ''}`;
    }
    if (a.kind === 'image') {
      return `${head}\n[Image data was not saved locally and is not resent.]`;
    }
    if (a.kind === 'audio' || a.kind === 'video') {
      return `${head}\n[${a.kind} file attached in the UI; its contents are not sent to the model.]`;
    }
    return `${head}\n[${a.note || 'Binary file; contents not included.'}]`;
  }
  // One stored message -> one OpenAI message. Images become image_url
  // data-URI parts; everything else is plain text (backward compatible).
  function payloadMessage(m) {
    if (m.role === 'user') {
      const images = (m.attachments || []).filter((a) => a.kind === 'image' && a.dataUrl);
      const notes = (m.attachments || [])
        .filter((a) => a.kind !== 'image' || !a.dataUrl).map(attNote).join('\n\n');
      const text = [m.content, notes].filter(Boolean).join('\n\n') ||
        (images.length ? 'Please analyze the attached image(s).' : '');
      if (!images.length) return { role: 'user', content: text };
      return { role: 'user', content: [
        { type: 'text', text },
        ...images.map((a) => ({ type: 'image_url', image_url: { url: a.dataUrl } }))
      ] };
    }
    const text = stripDataUris(m.content, 0);
    const mediaNotes = (m.media || [])
      .map((x) => `[generated ${x.kind}${x.demo ? ' (demo placeholder)' : ''}]`).join(' ');
    return { role: 'assistant', content: [text, mediaNotes].filter(Boolean).join('\n\n') || '(no text)' };
  }

  // ---- DEMO placeholder media (sidecar/cookie unavailable) ------------------
  // Clearly labelled DEMO everywhere; never presented as real generation.
  const escXml = (t) => String(t).replace(/[<>&"']/g,
    (c) => ({ '<': '&lt;', '>': '&gt;', '&': '&amp;', '"': '&quot;', "'": '&apos;' }[c]));
  function demoImageSrc(prompt) {
    const words = String(prompt).slice(0, 90).split(/\s+/);
    const lines = ['', ''];
    for (const w of words) {
      const i = lines[0].length <= lines[1].length && lines[0].length < 42 ? 0 : 1;
      if (lines[i].length < 46) lines[i] = (lines[i] + ' ' + w).trim();
    }
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="800" height="500" viewBox="0 0 800 500">
<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
<stop offset="0" stop-color="#1a0a12"/><stop offset=".55" stop-color="#ff2e63"/><stop offset="1" stop-color="#ff6a3d"/>
</linearGradient></defs>
<rect width="800" height="500" fill="url(#g)"/>
<rect x="24" y="24" width="752" height="452" rx="24" fill="none" stroke="rgba(255,255,255,.55)" stroke-width="2" stroke-dasharray="10 8"/>
<text x="400" y="205" text-anchor="middle" font-family="sans-serif" font-size="72" font-weight="800" fill="#ffffff">DEMO</text>
<text x="400" y="252" text-anchor="middle" font-family="sans-serif" font-size="24" fill="rgba(255,255,255,.92)">Placeholder image — MuseAI is unavailable</text>
<text x="400" y="312" text-anchor="middle" font-family="sans-serif" font-size="21" fill="rgba(255,255,255,.85)">${escXml(lines[0])}</text>
<text x="400" y="344" text-anchor="middle" font-family="sans-serif" font-size="21" fill="rgba(255,255,255,.85)">${escXml(lines[1])}</text>
</svg>`;
    return 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg);
  }
  // Short two-tone beep as a real WAV blob, so the audio player is testable.
  function demoAudioBlob() {
    const rate = 22050, seconds = 0.9, n = Math.floor(rate * seconds);
    const buf = new ArrayBuffer(44 + n * 2), v = new DataView(buf);
    const wstr = (off, t) => { for (let i = 0; i < t.length; i++) v.setUint8(off + i, t.charCodeAt(i)); };
    wstr(0, 'RIFF'); v.setUint32(4, 36 + n * 2, true); wstr(8, 'WAVEfmt ');
    v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
    v.setUint32(24, rate, true); v.setUint32(28, rate * 2, true);
    v.setUint16(32, 2, true); v.setUint16(34, 16, true);
    wstr(36, 'data'); v.setUint32(40, n * 2, true);
    for (let i = 0; i < n; i++) {
      const t = i / rate, freq = t < seconds / 2 ? 660 : 880;
      const fade = Math.min(1, i / (rate * 0.03), (n - i) / (rate * 0.08));
      v.setInt16(44 + i * 2, Math.sin(2 * Math.PI * freq * t) * 0.35 * fade * 32767, true);
    }
    return new Blob([buf], { type: 'audio/wav' });
  }
  const blobToDataUrl = (blob) => new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(r.result);
    r.onerror = () => reject(r.error || new Error('read failed'));
    r.readAsDataURL(blob);
  });
  // Animated DEMO clip recorded from a canvas (WebM), so the video player is
  // testable. Resolves null where MediaRecorder/captureStream is unavailable.
  async function demoVideoSrc(prompt, signal) {
    try {
      if (typeof MediaRecorder === 'undefined' || !document.createElement('canvas').captureStream) return null;
      const canvas = document.createElement('canvas');
      canvas.width = 640; canvas.height = 360;
      const ctx = canvas.getContext('2d');
      const stream = canvas.captureStream(30);
      const mime = MediaRecorder.isTypeSupported('video/webm;codecs=vp9')
        ? 'video/webm;codecs=vp9'
        : MediaRecorder.isTypeSupported('video/webm') ? 'video/webm' : '';
      const rec = new MediaRecorder(stream, mime ? { mimeType: mime } : undefined);
      const chunks = [];
      rec.ondataavailable = (e) => { if (e.data.size) chunks.push(e.data); };
      const stopped = new Promise((resolve) => { rec.onstop = resolve; });
      const startedAt = performance.now();
      let raf;
      const draw = () => {
        const t = (performance.now() - startedAt) / 1000;
        const g = ctx.createLinearGradient(0, 0, 640, 360);
        g.addColorStop(0, '#1a0a12'); g.addColorStop(0.55, '#ff2e63'); g.addColorStop(1, '#ff6a3d');
        ctx.fillStyle = g; ctx.fillRect(0, 0, 640, 360);
        ctx.fillStyle = 'rgba(255,255,255,.9)';
        ctx.beginPath();
        ctx.arc(320 + Math.sin(t * 3.2) * 150, 150 + Math.cos(t * 4.1) * 34, 30, 0, Math.PI * 2);
        ctx.fill();
        ctx.textAlign = 'center'; ctx.fillStyle = '#ffffff';
        ctx.font = '800 58px sans-serif'; ctx.fillText('DEMO', 320, 262);
        ctx.font = '20px sans-serif';
        ctx.fillText('Placeholder video — MuseAI is unavailable', 320, 296);
        ctx.font = '17px sans-serif'; ctx.fillStyle = 'rgba(255,255,255,.85)';
        ctx.fillText(String(prompt).slice(0, 52), 320, 326);
        if (t < 1.6 && !signal?.aborted) raf = requestAnimationFrame(draw);
      };
      rec.start(200); draw();
      await sleep(1700, signal).catch(() => {});
      cancelAnimationFrame(raf);
      if (rec.state !== 'inactive') rec.stop();
      await stopped;
      if (signal?.aborted) throw Object.assign(new Error('Aborted'), { name: 'AbortError' });
      if (!chunks.length) return null;
      return await blobToDataUrl(new Blob(chunks, { type: rec.mimeType || 'video/webm' }));
    } catch (e) {
      if (e.name === 'AbortError') throw e;
      return null;
    }
  }
  const sleep = (ms, signal) => new Promise((resolve, reject) => {
    const t = setTimeout(resolve, ms);
    signal?.addEventListener('abort', () => {
      clearTimeout(t);
      reject(Object.assign(new Error('Aborted'), { name: 'AbortError' }));
    }, { once: true });
  });

  async function demoMedia(sendMode, prompt, msg, bump, signal, why) {
    msg.error = `${why} Showing a clearly labelled DEMO placeholder instead — ` +
      'this is not real generated media.';
    msg.pending = `Preparing demo ${sendMode} placeholder…`;
    bump();
    await sleep(450, signal);
    if (sendMode === 'image') {
      msg.media = [{ kind: 'image', src: demoImageSrc(prompt), demo: true,
        name: 'demo-image.svg', prompt }];
    } else if (sendMode === 'video') {
      const src = await demoVideoSrc(prompt, signal);
      msg.media = [{ kind: 'video', src, poster: demoImageSrc(prompt), demo: true,
        name: 'demo-video.webm', prompt,
        note: src ? undefined
          : 'This browser cannot record a demo clip, so only the DEMO poster is shown.' }];
    } else {
      msg.media = [{ kind: 'audio', src: await blobToDataUrl(demoAudioBlob()), demo: true,
        name: 'demo-audio.wav', prompt }];
    }
    msg.content = sendMode === 'audio'
      ? `DEMO audio placeholder (beep) for: “${prompt}”`
      : `DEMO ${sendMode} placeholder for: “${prompt}”`;
    msg.pending = '';
    bump();
  }

  // Image / Video / Audio modes via the MuseAI sidecar.
  async function runMedia(sendMode, prompt, msg, bump, signal) {
    let status = null, statusError = '';
    if (data.demo) {
      statusError = 'The gateway API is unreachable (demo mode), so MuseAI cannot run.';
    } else {
      try { status = await museaiStatus(); }
      catch (e) { statusError = `The MuseAI sidecar is unavailable (${e.message}).`; }
    }
    if (!(status?.running && status?.cookieConfigured)) {
      const why = statusError || (!status?.running
        ? 'The MuseAI sidecar is not running. Start it on the MuseAI page.'
        : 'The MuseAI cookie is not synced yet. Sync it on the MuseAI page with the extension.');
      await demoMedia(sendMode, prompt, msg, bump, signal, why);
      return;
    }
    try {
      if (sendMode === 'image') {
        msg.pending = 'Generating image with MuseAI…'; bump();
        const src = await museaiImage(prompt, { signal });
        msg.media = [{ kind: 'image', src, name: 'generated-image.png', prompt }];
        msg.content = `Generated image for: “${prompt}”`;
      } else if (sendMode === 'video') {
        msg.pending = 'Submitting video job to MuseAI…'; bump();
        const src = await museaiVideo(prompt, { signal,
          onStatus: (t) => { msg.pending = t; bump(); } });
        msg.media = [{ kind: 'video', src, name: 'generated-video.mp4', prompt }];
        msg.content = `Generated video for: “${prompt}”`;
      } else {
        msg.pending = 'Generating audio with MuseAI…'; bump();
        const blob = await museaiTts(prompt,
          { voice: voiceId.trim() || status.voiceId || undefined, signal });
        const ext = /wav/.test(blob.type) ? 'wav' : /ogg/.test(blob.type) ? 'ogg' : 'mp3';
        msg.media = [{ kind: 'audio', src: await blobToDataUrl(blob),
          name: `generated-audio.${ext}`, prompt }];
        msg.content = `Generated audio for: “${prompt}”`;
      }
      msg.pending = '';
      bump();
    } catch (e) {
      if (e.name === 'AbortError') throw e;
      await demoMedia(sendMode, prompt, msg, bump, signal,
        `MuseAI ${sendMode} generation failed: ${e.message}.`);
    }
  }

  async function send(textOverride, opts = {}) {
    const sendMode = opts.forceMode || mode;
    const atts = sendMode === 'chat' ? (opts.attachments ?? attachments) : [];
    const text = (textOverride ?? input).trim();
    if (streaming) return;
    if (sendMode === 'chat' ? (!text && !atts.length) : !text) return;
    if (sendMode === 'chat' && !model) return toast('Add and enable a provider first', true);
    if (textOverride === undefined) input = '';
    if (sendMode === 'chat' && !opts.attachments) attachments = [];
    if (listening) recognition?.stop();
    let conv = active;
    if (!conv) { newChat(); conv = conversations[0]; }
    if (sendMode === 'chat') conv.model = model;
    if (!conv.messages.length) {
      conv.title = (sendMode === 'chat'
        ? (text || atts[0]?.name || 'New chat')
        : `${sendMode[0].toUpperCase() + sendMode.slice(1)}: ${text}`).slice(0, 48);
    }
    conv.messages = [...conv.messages,
      { role: 'user', content: text, mode: sendMode, attachments: atts, ts: Date.now() },
      { role: 'assistant', content: '', reasoning: '', toolCalls: [], media: [],
        error: '', pending: '', mode: sendMode,
        model: sendMode === 'chat' ? model : `museai-${sendMode === 'audio' ? 'tts' : sendMode}`,
        ts: Date.now(), stats: '' }];
    touch(conv); scrollDown(true);
    const msg = conv.messages[conv.messages.length - 1];
    const bump = () => { conv.messages = [...conv.messages]; scrollDown(); };
    streaming = true;
    controller = new AbortController();
    const started = performance.now(); let chars = 0, usage = null;
    try {
      if (sendMode !== 'chat') {
        await runMedia(sendMode, text, msg, bump, controller.signal);
      } else {
        if (data.demo) throw new Error('demo');
        const payload = [
          ...(system.trim() ? [{ role: 'system', content: system.trim() }] : []),
          ...conv.messages.slice(0, -1).map(payloadMessage)
        ];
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
      }
    } catch (e) {
      msg.pending = '';
      if (e.name === 'AbortError') msg.content += (msg.content ? '\n' : '') + '[stopped]';
      else if (sendMode === 'chat' && (data.demo || e instanceof TypeError)) {
        for (const w of demoReply.split(/(?<=\s)/)) {
          if (!streaming) break;
          chars += w.length; msg.content += w; bump();
          await new Promise((r) => setTimeout(r, 24));
        }
      } else { msg.error = e.message; toast(e.message, true); }
    } finally {
      streaming = false;
      msg.pending = '';
      const ms = Math.round(performance.now() - started);
      lastLatencyMs = ms;
      if (sendMode === 'chat') {
        const toks = usage?.completion_tokens ?? Math.ceil(chars / 4);
        msg.stats = `${fmt(toks)} tokens · ${(ms / 1000).toFixed(1)}s${ms > 0 ? ` · ${Math.round(toks / (ms / 1000))} tok/s` : ''}`;
      } else {
        msg.stats = `${sendMode} · ${(ms / 1000).toFixed(1)}s`;
      }
      for (const tc of msg.toolCalls) tc.doneMs = tc.doneMs ?? Math.max(1, ms);
      touch(conv); scrollDown();
    }
  }
  async function copyMsg(m) { toast(await copyText(m.content) ? 'Copied' : 'Copy failed'); }
  function regenerate() {
    const lastUser = [...messages].reverse().find((m) => m.role === 'user');
    if (!lastUser || streaming || !active) return;
    const atts = (lastUser.attachments || []).filter((a) => a.dataUrl || a.text != null || a.src);
    if (!lastUser.content && !atts.length) {
      return toast('The original attachments were not saved locally, so this cannot be regenerated', true);
    }
    active.messages = active.messages.slice(0, active.messages.lastIndexOf(lastUser));
    touch(active);
    send(lastUser.content, { forceMode: lastUser.mode || 'chat', attachments: atts });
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
  // Split a text segment into text / image / video / audio / link tokens.
  // Handles markdown image data URIs and the museai-chat media links
  // (![generated image](…), [generated video](…), [generated audio](…)),
  // plus plain media-file links. "Saved to: [/abs/path](/abs/path)" becomes
  // a path token (rendered as code, not a broken link).
  function richParts(text) {
    // While a media data URI is still streaming in, show a placeholder
    // instead of dumping partial base64 into the bubble.
    text = String(text).replace(/!?\[[^\]]*\]\(data:[^)]*$/, '🖼 Receiving media…');
    const out = [];
    const re = /!\[([^\]]*)\]\((data:[^)\s]+|https?:\/\/[^)\s]+|\/[^)\s]+)\)|\[([^\]]+)\]\((data:[^)\s]+|https?:\/\/[^)\s]+|\/[^)\s]+)\)/g;
    let last = 0, m;
    const pushText = (t) => { if (t) out.push({ t: 'text', v: t }); };
    while ((m = re.exec(text))) {
      pushText(text.slice(last, m.index));
      const isImgMd = m[1] !== undefined;
      const label = isImgMd ? m[1] : m[3];
      const url = isImgMd ? m[2] : m[4];
      const clean = url.split('?')[0].toLowerCase();
      let kind = null;
      if (!isImgMd && label === url) kind = 'path';
      else if (/^data:video\//.test(url) || /generated video/i.test(label) || /\.(mp4|webm|mov|m4v)$/.test(clean)) kind = 'video';
      else if (/^data:audio\//.test(url) || /generated audio/i.test(label) || /\.(mp3|wav|ogg|m4a|flac)$/.test(clean)) kind = 'audio';
      else if (isImgMd || /^data:image\//.test(url) || /\.(png|jpe?g|webp|gif|avif|svg)$/.test(clean)) kind = 'image';
      if (kind === 'path') out.push({ t: 'path', v: label });
      else if (kind) out.push({ t: kind, src: url, label: label || `generated ${kind}` });
      else out.push({ t: 'link', href: url, label });
      last = m.index + m[0].length;
    }
    pushText(text.slice(last));
    return out.length ? out : [{ t: 'text', v: text }];
  }
  function downloadName(kind, src) {
    const mime = /^data:([\w.+-]+)\/([\w.+-]+)/.exec(src || '');
    const ext = mime ? mime[2].replace('jpeg', 'jpg').replace('svg+xml', 'svg').replace('mpeg', 'mp3')
      : ((src || '').split('?')[0].match(/\.(\w{2,5})$/)?.[1] ||
         (kind === 'video' ? 'mp4' : kind === 'audio' ? 'mp3' : 'png'));
    return `generated-${kind}.${ext}`;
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
        <div class="param"><label for="chat-voice">MuseAI Voice ID <span class="muted">(Audio mode, optional)</span></label>
          <input id="chat-voice" placeholder="Sidecar default voice" bind:value={voiceId}/></div>
        <div class="param wide"><label for="chat-system">System Prompt</label>
          <textarea id="chat-system" rows="2" bind:value={system}></textarea></div>
      </div>
    {/if}

    <div class="messages" bind:this={scroller} aria-live="polite">
      {#if !messages.length}
        <div class="empty" style="margin:auto">
          <div class="big">✦</div>
          <b>Message Urmate</b>
          <p class="muted small">Replies stream token by token from <code>{model || 'your model'}</code> via <code>/v1/chat/completions</code>.
            Attach images, audio, video or documents with 📎, or switch to Image / Video / Audio mode below to test MuseAI media generation.</p>
          <div class="chips">
            {#each suggestions as s}<button class="chip" onclick={() => send(s, { forceMode: 'chat' })}>{s}</button>{/each}
          </div>
        </div>
      {/if}

      {#snippet mediaBlock(item)}
        <figure class="media-block">
          {#if item.demo}<span class="demo-badge">DEMO placeholder — not real generated media</span>{/if}
          {#if item.kind === 'image' && item.src}
            <img class="media-img" src={item.src} alt={item.label || item.prompt || 'Generated image'} loading="lazy"/>
          {:else if item.kind === 'video' && item.src}
            <!-- svelte-ignore a11y_media_has_caption -->
            <video class="media-video" src={item.src} poster={item.poster} controls preload="metadata"></video>
          {:else if item.kind === 'audio' && item.src}
            <audio class="media-audio" src={item.src} controls preload="metadata"></audio>
          {:else}
            <div class="media-missing">
              {#if item.poster}<img class="media-img" src={item.poster} alt="Demo placeholder poster" loading="lazy"/>{/if}
              <p>{item.note || 'Media is not available in local history — regenerate to view it again.'}</p>
            </div>
          {/if}
          <figcaption>
            <span class="media-cap">{item.demo ? 'Demo ' : ''}{item.kind}{item.prompt ? ` · ${item.prompt}` : ''}</span>
            {#if item.src}
              <a class="btn sm" href={item.src} download={item.name || downloadName(item.kind, item.src)}
                target={item.src.startsWith('http') ? '_blank' : undefined} rel="noreferrer">⬇ Download</a>
            {/if}
          </figcaption>
        </figure>
      {/snippet}

      {#each messages as m, i (i)}
        {#if m.role === 'user'}
          <div class="msg-row user">
            <div class="bubble-wrap">
              <div class="bubble user">
                {#if m.attachments?.length}
                  <div class="att-list">
                    {#each m.attachments as a (a.id)}
                      {#if a.kind === 'image' && a.dataUrl}
                        <a href={a.dataUrl} target="_blank" rel="noreferrer" title={a.name}>
                          <img class="att-img" src={a.dataUrl} alt={a.name}/></a>
                      {:else if a.kind === 'audio' && a.src}
                        <div class="att-file"><span>🎵 {a.name} · {fmtBytes(a.size)}</span>
                          <audio controls preload="metadata" src={a.src}></audio></div>
                      {:else if a.kind === 'video' && a.src}
                        <div class="att-file"><span>🎬 {a.name} · {fmtBytes(a.size)}</span>
                          <!-- svelte-ignore a11y_media_has_caption -->
                          <video controls preload="metadata" src={a.src}></video></div>
                      {:else}
                        <div class="att-file"><span>{a.kind === 'image' ? '🖼' : a.kind === 'audio' ? '🎵' : a.kind === 'video' ? '🎬' : '📄'}
                          {a.name} · {fmtBytes(a.size)}</span>
                          {#if a.note}<small>{a.note}</small>{/if}</div>
                      {/if}
                    {/each}
                  </div>
                {/if}
                {#if m.content}<div class="user-text">{m.content}</div>{/if}
                {#if m.mode && m.mode !== 'chat'}<div class="mode-tag">{m.mode} mode</div>{/if}
              </div>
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

              {#if m.content || m.media?.length || m.error || m.pending}
                <div class="bubble assistant {streaming && i === messages.length - 1 ? 'cursor' : ''}">
                  {#if m.error}<div class="error-box" role="alert">⚠ {m.error}</div>{/if}
                  {#each segments(m.content) as seg}
                    {#if seg.type === 'code'}
                      <div class="code-block">
                        <div class="code-head"><span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>
                          <span class="mono">{seg.lang}</span>
                          <button class="iconbtn right" onclick={async () => toast(await copyText(seg.text) ? 'Copied' : 'Copy failed')}>⧉ Copy</button></div>
                        <pre>{seg.text}</pre>
                      </div>
                    {:else}
                      {#each richParts(seg.text) as part}
                        {#if part.t === 'image' || part.t === 'video' || part.t === 'audio'}
                          {@render mediaBlock({ kind: part.t, src: part.src, label: part.label })}
                        {:else if part.t === 'link'}
                          <p class="md-line"><a class="md-link" href={part.href} target="_blank" rel="noreferrer">{part.label}</a></p>
                        {:else if part.t === 'path'}
                          <p class="md-line"><code class="inline-code path-note">{part.v}</code></p>
                        {:else}
                          {#each part.v.split('\n') as line}
                            <p class="md-line">{#each inline(line) as p}{#if p.t === 'code'}<code class="inline-code">{p.v}</code>{:else if p.t === 'bold'}<b>{p.v}</b>{:else}{p.v}{/if}{/each}{#if !line}&nbsp;{/if}</p>
                          {/each}
                        {/if}
                      {/each}
                    {/if}
                  {/each}
                  {#each m.media || [] as item}
                    {@render mediaBlock(item)}
                  {/each}
                  {#if m.pending}
                    <div class="pending-line" role="status"><span class="typing-dots"><i></i><i></i><i></i></span>{m.pending}</div>
                  {/if}
                </div>
              {:else if streaming && i === messages.length - 1}
                <div class="bubble assistant typing" aria-label="Assistant is typing"><i></i><i></i><i></i></div>
              {/if}

              {#if m.stats || m.content || m.media?.length}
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

    <div class="composer {dragOver ? 'drag-over' : ''}" role="group" aria-label="Message composer"
      ondragover={(e) => { e.preventDefault(); dragOver = true; }}
      ondragleave={() => (dragOver = false)}
      ondrop={onDrop}>
      {#if dragOver}<div class="drop-hint">Drop files to attach them</div>{/if}
      <div class="mode-tabs" role="tablist" aria-label="Generation mode">
        {#each MODES as [id, label]}
          <button type="button" role="tab" aria-selected={mode === id}
            class="mode-tab {mode === id ? 'active' : ''}" onclick={() => (mode = id)}>{label}</button>
        {/each}
        {#if mode !== 'chat'}<span class="muted small mode-hint">via MuseAI sidecar</span>{/if}
      </div>

      {#if attachments.length}
        <div class="att-chips">
          {#each attachments as a (a.id)}
            <span class="att-chip" title={a.name}>
              {#if a.kind === 'image' && a.dataUrl}
                <img class="att-thumb" src={a.dataUrl} alt=""/>
              {:else}
                <span class="att-ico" aria-hidden="true">{a.kind === 'audio' ? '🎵' : a.kind === 'video' ? '🎬' : '📄'}</span>
              {/if}
              <span class="att-meta"><b>{a.name}</b><small>{fmtBytes(a.size)}{a.truncated ? ' · text capped at 64 KB' : ''}</small></span>
              <button class="iconbtn" title="Remove attachment" aria-label={`Remove ${a.name}`}
                onclick={() => removeAttachment(a.id)}>✕</button>
            </span>
          {/each}
        </div>
        {#if mode !== 'chat'}
          <p class="composer-note">Attachments are sent in Chat mode only — they stay attached when you switch back.</p>
        {/if}
      {/if}

      <textarea id="chat-input" rows="2" placeholder={composerPlaceholder}
        aria-label="Message Urmate" bind:value={input} onpaste={onPaste}
        onkeydown={(e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); } }}></textarea>
      <input bind:this={fileInput} type="file" multiple hidden
        accept="image/*,audio/*,video/*,text/*,.md,.json,.csv,.log,.pdf,.doc,.docx,.xls,.xlsx,.ppt,.pptx,.zip"
        aria-label="Attach files"
        onchange={(e) => { addFiles(e.currentTarget.files); e.currentTarget.value = ''; }}/>
      <div class="composer-bar">
        <button class="iconbtn composer-tool" title="Attach files — images, audio, video, documents (or drag & drop / paste)"
          aria-label="Attach files" onclick={() => fileInput?.click()}>📎</button>
        <button class="iconbtn composer-tool {listening ? 'listening' : ''}"
          title={sttSupported ? (listening ? 'Stop dictation' : 'Dictate with the microphone')
            : 'Speech recognition is not supported in this browser'}
          aria-label="Dictate with the microphone" aria-pressed={listening}
          disabled={!sttSupported} onclick={toggleMic}>🎤</button>
        {#if listening}<span class="pill pink" role="status">Listening…</span>{/if}
        <span class="pill grey">⚡ Tools: {messages[messages.length - 1]?.toolCalls?.length || 0} in last reply</span>
        <span class="muted small mono composer-model">{mode === 'chat' ? (model || 'no model') : `museai-${mode === 'audio' ? 'tts' : mode}`}</span>
        {#if streaming}
          <button class="btn danger sm" onclick={stop}>■ Stop</button>
        {:else}
          <button class="send-btn" aria-label="Send message" disabled={!canSend} onclick={() => send()}>↑</button>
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
  /* media: mode tabs, attachments, players */
  .mode-tabs{display:flex;gap:4px;align-items:center;background:rgba(0,0,0,.35);border:1px solid var(--border);border-radius:999px;padding:4px;width:fit-content;max-width:100%;flex-wrap:wrap;margin:2px 2px 6px}
  .mode-tab{border:none;background:none;color:var(--muted);border-radius:999px;padding:7px 16px;font-size:13.5px;font-weight:650;cursor:pointer}
  .mode-tab:hover{color:#fff}
  .mode-tab.active{background:var(--grad);color:#fff;box-shadow:0 6px 18px rgba(255,46,99,.42)}
  .mode-hint{margin:0 8px 0 4px}
  .composer{position:relative}
  .composer.drag-over{border-color:var(--rose);box-shadow:0 0 0 2px rgba(255,77,141,.45),0 14px 40px rgba(255,46,99,.2)}
  .drop-hint{position:absolute;inset:0;z-index:2;display:grid;place-items:center;border-radius:22px;background:rgba(20,10,16,.82);color:#fff;font-weight:750;font-size:16px;pointer-events:none}
  .composer-tool{font-size:17px;padding:6px 8px;border-radius:10px}
  .composer-tool:disabled{opacity:.35;cursor:not-allowed}
  .composer-tool.listening{background:var(--grad);color:#fff;animation:micpulse 1.2s infinite}
  @keyframes micpulse{0%,100%{box-shadow:0 0 0 0 rgba(255,46,99,.5)}50%{box-shadow:0 0 0 7px rgba(255,46,99,0)}}
  .composer-note{margin:2px 10px 4px;color:var(--faint);font-size:12.5px}
  .att-chips{display:flex;gap:8px;flex-wrap:wrap;padding:6px 8px 2px}
  .att-chip{display:flex;align-items:center;gap:9px;background:var(--panel2);border:1px solid var(--border);border-radius:14px;padding:6px 8px 6px 6px;max-width:280px}
  .att-thumb{width:40px;height:40px;object-fit:cover;border-radius:9px;flex:none}
  .att-ico{width:40px;height:40px;flex:none;display:grid;place-items:center;border-radius:9px;background:var(--grad-soft);border:1px solid rgba(255,77,141,.35);font-size:17px}
  .att-meta{min-width:0}
  .att-meta b{display:block;font-size:13px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .att-meta small{display:block;color:var(--muted);font-size:11.5px}
  .att-list{display:flex;flex-direction:column;gap:10px;margin-bottom:8px}
  .att-list:only-child{margin-bottom:0}
  .att-img{max-width:min(420px,100%);max-height:360px;border-radius:14px;display:block}
  .att-file{display:flex;flex-direction:column;gap:7px;background:rgba(0,0,0,.22);border:1px solid rgba(255,255,255,.25);border-radius:14px;padding:10px 12px;font-size:13.5px;word-break:break-all}
  .att-file small{color:rgba(255,255,255,.85)}
  .att-file audio{width:min(340px,100%)}
  .att-file video{max-width:min(420px,100%);border-radius:10px}
  .user-text{white-space:pre-wrap}
  .mode-tag{margin-top:7px;font-size:11px;font-weight:750;letter-spacing:.8px;text-transform:uppercase;color:rgba(255,255,255,.85)}
  .error-box{border:1px solid rgba(255,176,32,.5);background:rgba(255,176,32,.1);color:#ffd27a;border-radius:14px;padding:11px 14px;margin-bottom:10px;font-size:13.5px;line-height:1.55}
  .pending-line{display:flex;align-items:center;gap:10px;color:var(--muted);font-size:13.5px;margin-top:8px}
  .typing-dots{display:inline-flex;gap:5px}
  .typing-dots i{width:7px;height:7px;border-radius:50%;background:var(--rose);animation:bounce 1.1s infinite}
  .typing-dots i:nth-child(2){animation-delay:.15s}.typing-dots i:nth-child(3){animation-delay:.3s}
  .media-block{margin:10px 0;max-width:min(560px,100%)}
  .media-img,.media-video{max-width:100%;border-radius:16px;display:block;border:1px solid var(--border)}
  .media-video{width:min(560px,100%);background:#000}
  .media-audio{width:min(420px,100%);display:block}
  .media-block figcaption{display:flex;align-items:center;gap:12px;margin-top:8px}
  .media-cap{color:var(--muted);font-size:12.5px;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;text-transform:capitalize}
  .media-block figcaption .btn{margin-left:auto;flex:none}
  .demo-badge{display:inline-block;background:#ffb020;color:#1a1200;font-size:11px;font-weight:800;letter-spacing:.6px;border-radius:999px;padding:3px 10px;margin-bottom:8px;text-transform:uppercase}
  .media-missing{border:1px dashed rgba(255,176,32,.5);border-radius:16px;padding:12px;color:var(--muted);font-size:13.5px}
  .media-missing p{margin:8px 0 0}
  .md-link{color:var(--rose);font-weight:650}
  .path-note{word-break:break-all}
  @media(max-width:1050px){.chat-shell{grid-template-columns:1fr}.chat-side{position:static;max-height:none}.conv-scroll{max-height:260px}}
  @media(max-width:640px){.params{grid-template-columns:1fr}.messages{padding:18px 14px}.bubble-wrap{max-width:92%}.model-select{max-width:200px}}
</style>
