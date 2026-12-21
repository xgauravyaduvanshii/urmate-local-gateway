// Offline demo data — shown only when the gateway API is unreachable,
// so the dashboard always renders. Clearly labelled in the UI.
const now = Date.now();
const iso = (minsAgo) => new Date(now - minsAgo * 60000).toISOString();

export const demoProviders = [
  { id: 'openai', name: 'OpenAI', adapter: 'openai-chat', baseUrl: 'https://api.openai.com/v1', enabled: true, hasApiKey: true, apiKeyMasked: 'sk-…4f2a', models: ['gpt-4o', 'gpt-4o-mini', 'gpt-4.1', 'o4-mini'], presetId: 'openai' },
  { id: 'anthropic', name: 'Anthropic', adapter: 'anthropic', baseUrl: 'https://api.anthropic.com/v1', enabled: true, hasApiKey: true, apiKeyMasked: 'sk-ant-…9c1e', models: ['claude-sonnet-4-20250514', 'claude-3-5-haiku-latest'], presetId: 'anthropic' },
  { id: 'gemini', name: 'Google Gemini', adapter: 'gemini', baseUrl: 'https://generativelanguage.googleapis.com/v1beta', enabled: true, hasApiKey: true, apiKeyMasked: 'AIza…77bd', models: ['gemini-2.5-pro', 'gemini-2.5-flash'], presetId: 'gemini' },
  { id: 'ollama', name: 'Ollama (local)', adapter: 'openai-chat', baseUrl: 'http://localhost:11434/v1', enabled: true, hasApiKey: false, apiKeyMasked: '', models: ['llama3.1', 'qwen2.5-coder', 'mistral'], presetId: 'ollama' },
  { id: 'my-vllm', name: 'Custom endpoint', adapter: 'openai-chat', baseUrl: 'https://llm.example.internal/v1', enabled: false, hasApiKey: true, apiKeyMasked: 'sk-…b310', models: ['qwen2.5-coder', 'deepseek-r1'] }
];

export const demoPresets = [
  ['openai', 'OpenAI', 'openai-chat', 'https://api.openai.com/v1', ['gpt-4o', 'gpt-4o-mini', 'gpt-4.1'], 'cloud'],
  ['anthropic', 'Anthropic', 'anthropic', 'https://api.anthropic.com/v1', ['claude-sonnet-4-20250514', 'claude-3-5-haiku-latest'], 'cloud'],
  ['gemini', 'Google Gemini', 'gemini', 'https://generativelanguage.googleapis.com/v1beta', ['gemini-2.5-pro', 'gemini-2.5-flash'], 'cloud'],
  ['deepseek', 'DeepSeek', 'openai-chat', 'https://api.deepseek.com', ['deepseek-chat', 'deepseek-reasoner'], 'cloud'],
  ['mistral', 'Mistral AI', 'openai-chat', 'https://api.mistral.ai/v1', ['mistral-large-latest', 'codestral-latest'], 'cloud'],
  ['groq', 'Groq', 'openai-chat', 'https://api.groq.com/openai/v1', ['llama-3.3-70b-versatile'], 'cloud'],
  ['openrouter', 'OpenRouter', 'openai-chat', 'https://openrouter.ai/api/v1', ['openai/gpt-4o'], 'cloud'],
  ['ollama', 'Ollama (local)', 'openai-chat', 'http://localhost:11434/v1', ['llama3.1', 'qwen2.5-coder'], 'local'],
  ['lmstudio', 'LM Studio (local)', 'openai-chat', 'http://localhost:1234/v1', ['local-model'], 'local'],
  ['llamacpp', 'llama.cpp (local)', 'openai-chat', 'http://127.0.0.1:8080/v1', ['local-model'], 'local']
].map(([id, name, adapter, baseUrl, models, category]) => ({
  id, name, adapter, baseUrl, models, category, requiresApiKey: category !== 'local'
}));

const hourly = [280, 340, 420, 560, 690, 820, 940, 1010, 980, 860, 790, 840, 960, 1120, 1260, 1380, 1440, 1390, 1280, 1190, 1120, 1060, 990, 920];
export const demoOverview = {
  requests: 12847, errors: 167, totalTokens: 4821900, promptTokens: 3102400, completionTokens: 1719500,
  avgLatencyMs: 142, successRate: 98.7, uptimeSeconds: 86400 * 3 + 4210,
  series: hourly.map((requests, h) => ({ label: `${String(h).padStart(2, '0')}:00`, requests, totalTokens: requests * 375 })),
  topModels: [
    { id: 'ollama/llama3.1', requests: 4321, totalTokens: 1610000 },
    { id: 'openai/gpt-4o-mini', requests: 2847, totalTokens: 980000 },
    { id: 'anthropic/claude-sonnet-4-20250514', requests: 1932, totalTokens: 1210000 },
    { id: 'gemini/gemini-2.5-flash', requests: 1204, totalTokens: 540000 }
  ],
  recent: [
    { ts: iso(2), method: 'POST', path: '/v1/chat/completions', model: 'ollama/llama3.1', status: 200, latencyMs: 184 },
    { ts: iso(8), method: 'GET', path: '/v1/models', model: null, status: 200, latencyMs: 12 },
    { ts: iso(14), method: 'POST', path: '/v1/chat/completions', model: 'openai/gpt-4o-mini', status: 200, latencyMs: 642 },
    { ts: iso(26), method: 'POST', path: '/v1/chat/completions', model: 'gemini/gemini-2.5-flash', status: 429, latencyMs: 96 },
    { ts: iso(31), method: 'GET', path: '/healthz', model: null, status: 200, latencyMs: 3 }
  ]
};

export const demoKeys = [
  { id: 'a1b2c3d4e5f6', masked: 'ulg-…8f3c', preview: 'ulg-…8f3c' },
  { id: 'f6e5d4c3b2a1', masked: 'ulg-…21ad', preview: 'ulg-…21ad' }
];

export const demoLogs = [
  { ts: iso(1), level: 'info', message: 'chat ollama/llama3.1 -> 200 in 184ms', status: 200, latencyMs: 184, model: 'ollama/llama3.1', method: 'POST', path: '/v1/chat/completions' },
  { ts: iso(4), level: 'info', message: 'Provider test ollama: ok, 3 models', status: 200 },
  { ts: iso(9), level: 'info', message: 'chat openai/gpt-4o-mini -> 200 in 642ms', status: 200, latencyMs: 642, model: 'openai/gpt-4o-mini', method: 'POST', path: '/v1/chat/completions' },
  { ts: iso(26), level: 'error', message: 'chat gemini/gemini-2.5-flash -> 429 in 96ms (rate limit)', status: 429, latencyMs: 96, model: 'gemini/gemini-2.5-flash', method: 'POST', path: '/v1/chat/completions' },
  { ts: iso(58), level: 'info', message: 'Gateway API key created', status: 200 },
  { ts: iso(180), level: 'info', message: 'Urmate Local Gateway started', status: 200 }
];

export const demoSettings = {
  settings: { host: '127.0.0.1', port: 20200, logLevel: 'info', defaultModel: 'ollama/llama3.1' },
  defaultModel: 'ollama/llama3.1', host: '127.0.0.1', port: 20200, authEnabled: true
};

export const demoReply =
  'This is a demo reply — the gateway API is unreachable, so the Playground is showing offline sample text. ' +
  'Start Urmate Local Gateway, add a provider, and this same chat will stream live tokens from your chosen model.';
