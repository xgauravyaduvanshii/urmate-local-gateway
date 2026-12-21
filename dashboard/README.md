# Urmate Local Gateway — Dashboard

Svelte + Vite dashboard for **Urmate Local Gateway** by Gaurav Kumar Yadav ([urmate.tech](https://urmate.tech)).
Dark glassmorphism UI with pink/red gradient accents.

Pages: Overview (stats, usage chart, top models) · Providers (preset grid, add/edit/test/discover/toggle) ·
Models · API Keys · Playground (streaming chat) · Bridges (client config snippets) · Logs · Settings.

## Develop

```bash
npm install
npm run dev     # http://localhost:5173 — proxies /api and /v1 to the gateway on 127.0.0.1:10100
```

## Build

```bash
npm run build   # outputs dist/ (static, same-origin API)
npm run preview # preview the production build
```

The dashboard talks to the same origin: `/api/overview` (falls back to `/api/status` + `/api/usage`),
`/api/providers`, `/api/presets`, `/api/models`, `/api/keys`, `/api/logs`, `/api/settings`,
`/api/bridges` (falls back to locally generated snippets) and `POST /v1/chat/completions` (streaming).
If the API is unreachable it renders clearly-labelled demo data so the UI always works.
