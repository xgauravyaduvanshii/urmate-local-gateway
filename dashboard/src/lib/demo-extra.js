// Demo fallbacks for the management APIs. Shown (labelled "demo") only when
// an endpoint is unreachable or not implemented yet — same contract as demo.js.
const now = Date.now();
const iso = (minsAgo) => new Date(now - minsAgo * 60000).toISOString();
const day = (d) => new Date(now - d * 86400000).toISOString().slice(0, 10);

export const demoCombos = [
  { id: 'fast', name: 'fast', strategy: 'least-latency', enabled: true, requests: 4210,
    members: [
      { model: 'gemini/gemini-2.5-flash', weight: 3, priority: 1 },
      { model: 'openai/gpt-4o-mini', weight: 2, priority: 2 },
      { model: 'ollama/llama3.1', weight: 1, priority: 3 } ] },
  { id: 'smart', name: 'smart', strategy: 'fallback', enabled: true, requests: 1932,
    members: [
      { model: 'anthropic/claude-sonnet-4-20250514', weight: 1, priority: 1 },
      { model: 'openai/gpt-4o', weight: 1, priority: 2 },
      { model: 'gemini/gemini-2.5-pro', weight: 1, priority: 3 } ] },
  { id: 'local-only', name: 'local-only', strategy: 'round-robin', enabled: false, requests: 640,
    members: [
      { model: 'ollama/llama3.1', weight: 2, priority: 1 },
      { model: 'ollama/qwen2.5-coder', weight: 1, priority: 2 } ] }
];

const usageSeries = Array.from({ length: 14 }, (_, i) => {
  const requests = 620 + Math.round(420 * Math.sin(i / 2.1) + i * 38);
  return { date: day(13 - i), label: day(13 - i).slice(5), requests,
    totalTokens: requests * 371, promptTokens: requests * 238, completionTokens: requests * 133,
    errors: Math.round(requests * 0.013), avgLatencyMs: 128 + (i % 5) * 17, costUsd: +(requests * 0.0019).toFixed(2) };
});
export const demoUsage = {
  totals: { requests: 12847, errors: 167, totalTokens: 4821900, promptTokens: 3102400,
    completionTokens: 1719500, avgLatencyMs: 142, costUsd: 24.61 },
  series: usageSeries,
  byModel: [
    { id: 'ollama/llama3.1', requests: 4321, totalTokens: 1610000, errors: 21, avgLatencyMs: 184, costUsd: 0 },
    { id: 'openai/gpt-4o-mini', requests: 2847, totalTokens: 980000, errors: 34, avgLatencyMs: 642, costUsd: 6.42 },
    { id: 'anthropic/claude-sonnet-4-20250514', requests: 1932, totalTokens: 1210000, errors: 18, avgLatencyMs: 918, costUsd: 14.85 },
    { id: 'gemini/gemini-2.5-flash', requests: 1204, totalTokens: 540000, errors: 87, avgLatencyMs: 96, costUsd: 1.08 },
    { id: 'combo/fast', requests: 2543, totalTokens: 481900, errors: 7, avgLatencyMs: 121, costUsd: 2.26 } ],
  byProvider: [
    { id: 'ollama', requests: 4321, totalTokens: 1610000, errors: 21, costUsd: 0 },
    { id: 'openai', requests: 3902, totalTokens: 1240000, errors: 41, costUsd: 8.1 },
    { id: 'anthropic', requests: 1932, totalTokens: 1210000, errors: 18, costUsd: 14.85 },
    { id: 'gemini', requests: 2692, totalTokens: 761900, errors: 87, costUsd: 1.66 } ],
  byClient: [
    { id: 'curl', requests: 5210, totalTokens: 1980000, errors: 62, costUsd: 9.4 },
    { id: 'openai-js', requests: 3844, totalTokens: 1420000, errors: 44, costUsd: 7.9 },
    { id: 'anthropic-sdk', requests: 2210, totalTokens: 980000, errors: 31, costUsd: 5.6 },
    { id: 'dashboard-playground', requests: 1583, totalTokens: 441900, errors: 30, costUsd: 1.71 } ]
};
export const demoQuota = [
  { provider: 'openai', label: 'OpenAI monthly budget', used: 8.1, limit: 25, unit: 'USD', resetsAt: iso(-60 * 24 * 9) },
  { provider: 'anthropic', label: 'Anthropic monthly budget', used: 14.85, limit: 20, unit: 'USD', resetsAt: iso(-60 * 24 * 9) },
  { provider: 'gemini', label: 'Gemini requests / day', used: 2692, limit: 1500, unit: 'requests', resetsAt: iso(-60 * 7) },
  { provider: 'ollama', label: 'Ollama (local)', used: 4321, limit: null, unit: 'requests', resetsAt: null }
];
export const demoPricing = [
  { model: 'openai/gpt-4o', inputPer1M: 2.5, outputPer1M: 10, currency: 'USD' },
  { model: 'openai/gpt-4o-mini', inputPer1M: 0.15, outputPer1M: 0.6, currency: 'USD' },
  { model: 'anthropic/claude-sonnet-4-20250514', inputPer1M: 3, outputPer1M: 15, currency: 'USD' },
  { model: 'gemini/gemini-2.5-flash', inputPer1M: 0.3, outputPer1M: 2.5, currency: 'USD' },
  { model: 'ollama/llama3.1', inputPer1M: 0, outputPer1M: 0, currency: 'USD' }
];

export const demoConnections = [
  { id: 'curl', name: 'cURL / scripts', kind: 'cli', status: 'connected', format: 'openai-chat',
    requests: 5210, totalTokens: 1980000, errors: 62, lastSeen: iso(2), firstSeen: iso(60 * 24 * 21), blocked: false, rateLimitPerMin: 120 },
  { id: 'openai-js', name: 'OpenAI JS SDK app', kind: 'sdk', status: 'connected', format: 'openai-chat',
    requests: 3844, totalTokens: 1420000, errors: 44, lastSeen: iso(11), firstSeen: iso(60 * 24 * 14), blocked: false, rateLimitPerMin: 60 },
  { id: 'anthropic-sdk', name: 'Anthropic SDK app', kind: 'sdk', status: 'idle', format: 'anthropic',
    requests: 2210, totalTokens: 980000, errors: 31, lastSeen: iso(95), firstSeen: iso(60 * 24 * 10), blocked: false, rateLimitPerMin: 60 },
  { id: 'dashboard-playground', name: 'Dashboard Playground', kind: 'dashboard', status: 'connected', format: 'openai-chat',
    requests: 1583, totalTokens: 441900, errors: 30, lastSeen: iso(4), firstSeen: iso(60 * 24 * 21), blocked: false, rateLimitPerMin: null },
  { id: 'responses-client', name: 'Responses API client', kind: 'sdk', status: 'idle', format: 'responses',
    requests: 412, totalTokens: 188000, errors: 5, lastSeen: iso(60 * 26), firstSeen: iso(60 * 24 * 6), blocked: false, rateLimitPerMin: 30 }
];
export const demoIntegrations = [
  { id: 'openai-sdk', name: 'OpenAI SDKs (JS / Python)', category: 'sdk', enabled: true,
    description: 'Point baseURL at the gateway; every provider becomes an OpenAI model.', docs: 'OPENAI_BASE_URL=http://127.0.0.1:20200/v1' },
  { id: 'anthropic-sdk', name: 'Anthropic SDK', category: 'sdk', enabled: true,
    description: 'Messages format translated to any provider.', docs: 'ANTHROPIC_BASE_URL=http://127.0.0.1:20200' },
  { id: 'coding-tools', name: 'Coding tools (env vars)', category: 'tool', enabled: true,
    description: 'Any tool that reads OPENAI_* / ANTHROPIC_* env vars routes through the gateway.', docs: 'See Bridges for copy-paste env blocks.' },
  { id: 'webhooks', name: 'Usage webhooks', category: 'automation', enabled: false,
    description: 'POST a JSON summary when quota thresholds are crossed.', docs: 'Configure a URL in Advanced → Plugins.' },
  { id: 'metrics', name: 'Prometheus metrics', category: 'observability', enabled: false,
    description: 'Expose /metrics for local scraping.', docs: 'GET /metrics (loopback only).' }
];

export const demoSessions = [
  { id: 'ses_8f31', client: 'openai-js', model: 'anthropic/claude-sonnet-4-20250514', status: 'active',
    startedAt: iso(18), lastActivity: iso(1), messages: 24, totalTokens: 48200, costUsd: 0.61,
    transcript: [
      { role: 'user', content: 'Refactor the router to support weighted combos.', ts: iso(18) },
      { role: 'assistant', content: 'Here is a weighted picker with smooth round-robin…', ts: iso(17) },
      { role: 'user', content: 'Now add tests for the fallback path.', ts: iso(2) },
      { role: 'assistant', content: 'Added 6 tests covering provider 5xx and timeouts.', ts: iso(1) } ] },
  { id: 'ses_7c02', client: 'curl', model: 'ollama/llama3.1', status: 'idle',
    startedAt: iso(64), lastActivity: iso(31), messages: 8, totalTokens: 9100, costUsd: 0,
    transcript: [{ role: 'user', content: 'Summarise this log file.', ts: iso(64) },
      { role: 'assistant', content: 'Mostly 200s; one 429 burst at 14:02.', ts: iso(63) }] },
  { id: 'ses_6aa9', client: 'anthropic-sdk', model: 'combo/smart', status: 'ended',
    startedAt: iso(60 * 5), lastActivity: iso(60 * 4), messages: 41, totalTokens: 121400, costUsd: 1.84, transcript: [] },
  { id: 'ses_5b17', client: 'dashboard-playground', model: 'gemini/gemini-2.5-flash', status: 'error',
    startedAt: iso(26), lastActivity: iso(26), messages: 2, totalTokens: 640, costUsd: 0.01,
    transcript: [{ role: 'user', content: 'Hello?', ts: iso(26) }] }
];
export const demoSubagents = [
  { id: 'agt_root', name: 'orchestrator', parentId: null, model: 'anthropic/claude-sonnet-4-20250514',
    status: 'running', task: 'Ship the dashboard batch', totalTokens: 84200, startedAt: iso(42) },
  { id: 'agt_ui', name: 'ui-pages', parentId: 'agt_root', model: 'combo/smart',
    status: 'running', task: 'Build Usage + Combos pages', totalTokens: 39100, startedAt: iso(30) },
  { id: 'agt_api', name: 'api-checks', parentId: 'agt_root', model: 'openai/gpt-4o-mini',
    status: 'done', task: 'Verify management endpoints', totalTokens: 12800, startedAt: iso(38) },
  { id: 'agt_docs', name: 'docs', parentId: 'agt_ui', model: 'ollama/llama3.1',
    status: 'queued', task: 'Update dashboard README', totalTokens: 0, startedAt: iso(3) }
];

export const demoAdvisor = [
  { id: 'adv_1', severity: 'high', title: 'Gemini is rate-limiting (87 errors, 429)',
    detail: 'gemini/gemini-2.5-flash hit its daily request quota. Add it to combo/fast with a fallback, or raise the provider quota.',
    action: 'Open Combos', page: 'combos', savingUsd: 0, applied: false, dismissed: false },
  { id: 'adv_2', severity: 'medium', title: 'Route short prompts to a cheaper model',
    detail: '38% of claude-sonnet requests are under 500 prompt tokens. A routing profile sending those to gpt-4o-mini saves an estimated $6.20/mo.',
    action: 'Open Routing Profiles', page: 'profiles', savingUsd: 6.2, applied: false, dismissed: false },
  { id: 'adv_3', severity: 'low', title: 'Local model is under-used at night',
    detail: 'ollama/llama3.1 handles 34% of traffic and costs $0. A night profile could push background jobs local.',
    action: 'Open Usage', page: 'usage', savingUsd: 3.1, applied: false, dismissed: false },
  { id: 'adv_4', severity: 'medium', title: 'No gateway key on a non-loopback bind',
    detail: 'If you enable Remote Link, create a gateway key first so the tunnel is not an open relay.',
    action: 'Open API Keys', page: 'keys', savingUsd: 0, applied: false, dismissed: false }
];

export const demoStorage = {
  totalBytes: 184 * 1024 * 1024, freeBytes: 42 * 1024 ** 3,
  categories: [
    { id: 'logs', label: 'Request logs', bytes: 96 * 1024 * 1024, items: 12847, path: '~/.urmate-gateway/logs' },
    { id: 'sessions', label: 'Sessions & transcripts', bytes: 41 * 1024 * 1024, items: 312, path: '~/.urmate-gateway/sessions' },
    { id: 'cache', label: 'Response cache', bytes: 33 * 1024 * 1024, items: 1890, path: '~/.urmate-gateway/cache' },
    { id: 'config', label: 'Config & keys', bytes: 2 * 1024 * 1024, items: 14, path: '~/.urmate-gateway/config' },
    { id: 'backups', label: 'Backups', bytes: 12 * 1024 * 1024, items: 3, path: '~/.urmate-gateway/backups' } ],
  retention: { logDays: 30, sessionDays: 14, cacheMaxMb: 256, autoCleanup: true }
};
export const demoStartup = {
  launchAtLogin: true, startMinimized: true, openDashboardOnStart: false,
  service: { installed: true, running: true, name: 'urmate-local-gateway', pid: 4213, since: iso(60 * 74) },
  bind: { host: '127.0.0.1', port: 20200 }, restartOnCrash: true, checkUpdates: true
};
export const demoRemote = {
  enabled: false, url: '', status: 'off', expiresAt: null,
  accessCode: '••••-••••', requireKey: true, allowDashboard: false,
  visitors: [ { id: 'phone', name: 'My phone', lastSeen: iso(60 * 30), requests: 84 } ]
};
export const demoProfiles = [
  { id: 'default', name: 'Default', active: true,
    rules: [ { match: 'model: combo/*', target: 'combo members', effort: 'medium' },
             { match: 'everything else', target: 'named provider', effort: 'medium' } ],
    fallback: ['combo/fast', 'ollama/llama3.1'] },
  { id: 'cheap', name: 'Cheap & local first', active: false,
    rules: [ { match: 'prompt < 500 tokens', target: 'ollama/llama3.1', effort: 'low' },
             { match: 'code tasks', target: 'ollama/qwen2.5-coder', effort: 'medium' } ],
    fallback: ['openai/gpt-4o-mini'] },
  { id: 'quality', name: 'Quality first', active: false,
    rules: [ { match: 'everything', target: 'combo/smart', effort: 'high' } ],
    fallback: ['anthropic/claude-sonnet-4-20250514', 'openai/gpt-4o'] }
];
export const demoCompatibility = {
  formats: ['openai-chat', 'responses', 'anthropic', 'gemini'],
  clients: [
    { id: 'openai-js', name: 'OpenAI JS SDK', support: { 'openai-chat': 'full', responses: 'full', anthropic: 'translated', gemini: 'translated' },
      notes: 'Streaming + tool calls verified.' },
    { id: 'openai-python', name: 'OpenAI Python SDK', support: { 'openai-chat': 'full', responses: 'full', anthropic: 'translated', gemini: 'translated' },
      notes: 'Async client verified.' },
    { id: 'anthropic-sdk', name: 'Anthropic SDK', support: { 'openai-chat': 'translated', responses: 'partial', anthropic: 'full', gemini: 'translated' },
      notes: 'Cache-control blocks are dropped in translation.' },
    { id: 'curl', name: 'cURL / raw HTTP', support: { 'openai-chat': 'full', responses: 'full', anthropic: 'full', gemini: 'partial' },
      notes: 'Gemini-native shape is read-only via /v1beta.' } ],
  quirks: [
    'Tool-call IDs are normalised to the client format on every hop.',
    'Reasoning effort maps: low/medium/high → provider-native controls where supported.',
    'Images pass through for vision models; audio input is rejected with a clear 400.' ]
};
export const demoTray = {
  showIcon: true, iconStyle: 'gradient', clickAction: 'open-dashboard',
  notifications: { errors: true, quota: true, updates: false, requests: false },
  menu: { status: true, openDashboard: true, playground: true, copyUrl: true, pauseGateway: true, quit: true }
};
export const demoAdvanced = {
  timeoutMs: 120000, retries: 2, concurrency: 16, cacheEnabled: true, cacheTtlSeconds: 300,
  flags: { streamingUsage: true, toolCallRepair: true, strictModelNames: false, experimentalResponsesWs: false }
};
export const demoPlugins = [
  { id: 'quota-webhook', name: 'Quota webhook', version: '0.2.0', enabled: false, description: 'POST when a provider crosses 80% of budget.' },
  { id: 'prompt-cache', name: 'Prompt cache', version: '0.4.1', enabled: true, description: 'Exact-match response cache for repeated prompts.' },
  { id: 'metrics', name: 'Prometheus metrics', version: '0.1.3', enabled: false, description: 'Local /metrics endpoint.' }
];
export const demoTelemetry = { enabled: false, crashReports: false, anonymousUsage: false, endpoint: '' };
export const demoLab = [
  { id: 'responses-ws', name: 'Responses over WebSocket', enabled: false, description: 'Experimental streaming transport.' },
  { id: 'speculative', name: 'Speculative routing', enabled: false, description: 'Race two providers, keep the first token.' },
  { id: 'auto-effort', name: 'Auto effort', enabled: true, description: 'Pick reasoning effort from prompt complexity.' }
];
export const demoMemory = {
  rssBytes: 96 * 1024 * 1024, heapUsedBytes: 58 * 1024 * 1024, heapTotalBytes: 80 * 1024 * 1024,
  systemTotalBytes: 16 * 1024 ** 3, systemFreeBytes: 6.4 * 1024 ** 3,
  uptimeSeconds: 86400 * 3 + 4210, cpuPercent: 2.4, openConnections: 7, version: ''
};
// OAuth + account pools per provider id (Providers enhancement fallback).
export const demoAccounts = {
  openai: { oauth: { connected: true, account: 'gaurav@urmate.tech', expiresAt: iso(-60 * 24 * 12), scopes: ['models.read', 'chat'] },
    pool: { strategy: 'round-robin', accounts: [
      { id: 'oa-1', label: 'Main key', kind: 'api-key', status: 'healthy', quotaUsedPct: 32, requests: 3902 },
      { id: 'oa-2', label: 'Backup key', kind: 'api-key', status: 'standby', quotaUsedPct: 4, requests: 118 } ] } },
  anthropic: { oauth: { connected: true, account: 'gaurav@urmate.tech', expiresAt: iso(-60 * 30), scopes: ['messages'] },
    pool: { strategy: 'fallback', accounts: [
      { id: 'an-1', label: 'OAuth account', kind: 'oauth', status: 'healthy', quotaUsedPct: 74, requests: 1932 } ] } },
  gemini: { oauth: { connected: false, account: '', expiresAt: null, scopes: [] },
    pool: { strategy: 'round-robin', accounts: [
      { id: 'gm-1', label: 'AI Studio key', kind: 'api-key', status: 'rate-limited', quotaUsedPct: 100, requests: 2692 },
      { id: 'gm-2', label: 'Second key', kind: 'api-key', status: 'healthy', quotaUsedPct: 41, requests: 640 } ] } },
  ollama: { oauth: { connected: false, account: '', expiresAt: null, scopes: [] },
    pool: { strategy: 'single', accounts: [
      { id: 'ol-1', label: 'localhost:11434', kind: 'local', status: 'healthy', quotaUsedPct: null, requests: 4321 } ] } }
};
