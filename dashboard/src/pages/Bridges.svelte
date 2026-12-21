<script>
  import { copyText } from '../lib/api.js';
  let { data, toast } = $props();
  const origin = typeof location !== 'undefined' && location.origin.startsWith('http') ? location.origin : 'http://127.0.0.1:10100';
  const model = $derived(data.settings?.defaultModel || data.models.find((m) => m.enabled !== false)?.id || 'provider/model');
  let tab = $state('curl');

  // Prefer server-provided snippets (/api/bridges); else generate from origin + default model.
  const generated = $derived({
    curl: `# OpenAI-compatible chat (streaming)\ncurl ${origin}/v1/chat/completions \\\n  -H "Content-Type: application/json" \\\n  -H "Authorization: Bearer $ULG_KEY" \\\n  -d '{\n    "model": "${model}",\n    "stream": true,\n    "messages": [{"role": "user", "content": "Hello!"}]\n  }'`,
    javascript: `import OpenAI from "openai";\n\nconst client = new OpenAI({\n  baseURL: "${origin}/v1",\n  apiKey: process.env.ULG_KEY, // gateway key (any value if auth is off)\n});\n\nconst stream = await client.chat.completions.create({\n  model: "${model}",\n  stream: true,\n  messages: [{ role: "user", content: "Hello!" }],\n});\nfor await (const chunk of stream) {\n  process.stdout.write(chunk.choices[0]?.delta?.content ?? "");\n}`,
    python: `from openai import OpenAI\n\nclient = OpenAI(\n    base_url="${origin}/v1",\n    api_key="your-gateway-key",  # any value if auth is off\n)\n\nstream = client.chat.completions.create(\n    model="${model}",\n    stream=True,\n    messages=[{"role": "user", "content": "Hello!"}],\n)\nfor chunk in stream:\n    print(chunk.choices[0].delta.content or "", end="")`,
    anthropic: `# Anthropic Messages format — same gateway, same models\ncurl ${origin}/v1/messages \\\n  -H "Content-Type: application/json" \\\n  -H "x-api-key: $ULG_KEY" \\\n  -H "anthropic-version: 2023-06-01" \\\n  -d '{\n    "model": "${model}",\n    "max_tokens": 1024,\n    "messages": [{"role": "user", "content": "Hello!"}]\n  }'\n\n# Or point the Anthropic SDK at the gateway:\n#   ANTHROPIC_BASE_URL=${origin}\n#   ANTHROPIC_API_KEY=<gateway key>`,
    env: `# Point any OpenAI-compatible client / coding tool at the gateway\nOPENAI_BASE_URL=${origin}/v1\nOPENAI_API_BASE=${origin}/v1\nOPENAI_API_KEY=<gateway key from the API Keys page>\n\nANTHROPIC_BASE_URL=${origin}\nANTHROPIC_API_KEY=<gateway key>\n\n# Model format: provider/model, e.g. ${model}\n# Endpoints: /v1/chat/completions · /v1/responses · /v1/messages · /v1/models`
  });
  const snippets = $derived.by(() => {
    const b = data.bridges;
    const list = b?.bridges || b?.snippets || (Array.isArray(b) ? b : null);
    if (list?.length) return Object.fromEntries(list.map((s) => [s.id || s.name, s.code || s.snippet || s.content || '']));
    return generated;
  });
  const tabs = $derived(Object.keys(snippets));
  $effect(() => { if (!tabs.includes(tab)) tab = tabs[0]; });
  const labels = { curl: 'cURL', javascript: 'JavaScript', python: 'Python', anthropic: 'Anthropic format', env: 'Env vars / tools' };
</script>

<div class="card" style="margin-bottom:18px">
  <div class="row"><div><h3>Bridge any client to your gateway</h3>
    <p class="sub">One local endpoint speaks OpenAI Chat, OpenAI Responses and Anthropic Messages — route every tool through your providers.</p></div>
    <span class="pill pink right mono">{origin}</span></div>
  <div class="grid g3" style="margin-top:18px">
    {#each [['POST', '/v1/chat/completions', 'OpenAI Chat Completions'], ['POST', '/v1/responses', 'OpenAI Responses API'], ['POST', '/v1/messages', 'Anthropic Messages'], ['GET', '/v1/models', 'List connected models'], ['GET', '/healthz', 'Health check'], ['model', model, 'Your default model']] as [m, p, d]}
      <div style="border:1px solid var(--border);border-radius:16px;padding:14px;background:rgba(0,0,0,.28)">
        <span class="pill pink">{m}</span> <code class="small">{p}</code>
        <div class="muted small" style="margin-top:6px">{d}</div>
      </div>
    {/each}
  </div>
</div>

<div class="card">
  <div class="row" style="margin-bottom:16px">
    <div class="tabs">{#each tabs as t}<button class={tab === t ? "active" : ""} onclick={() => (tab = t)}>{labels[t] || t}</button>{/each}</div>
    <button class="btn sm primary right" onclick={async () => toast(await copyText(snippets[tab] || '') ? 'Snippet copied' : 'Copy failed')}>⧉ Copy snippet</button>
  </div>
  <pre class="snippet">{snippets[tab]}</pre>
  <p class="muted small" style="margin-top:14px">Swap the model for any <code>provider/model</code> from the Models page. If gateway auth is on, use a key from API Keys; provider keys never leave this machine.</p>
</div>
