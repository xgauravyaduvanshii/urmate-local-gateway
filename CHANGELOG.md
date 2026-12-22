# Changelog

## 0.3.0 — Full feature implementation
- Gemini + Ollama inbound, embeddings/images relay, combos, key pools, quota/pricing, OAuth, MCP, full CLI
- 31-page Svelte dashboard, i18n, classic theme
- SDKs, Docker, CI/release, docs site, localized READMEs, bridges for 12 clients


All notable changes to Urmate Local Gateway. Format follows
[Keep a Changelog](https://keepachangelog.com); versions are SemVer-ish
while pre-1.0. Author: Gaurav Kumar Yadav · https://urmate.tech

## [0.3.9]

### Added
- FreeModels preset (`fmodels`, adapter `freemodels`): free
  `gpt-6-astra` chat with no API key, streaming, prompt-emulated tool
  calling at the gateway level, static model discovery and a real
  chat-probe provider test. Vision is not supported.
- Grok Web built in: clean-room stdlib sidecar (`grokweb/`, port
  8770, hand-rolled WebSocket client) with `grok-fast` (default),
  `grok-auto`, `grok-expert`, `grok-heavy` and a phase-2
  `grok-imagine` stub; dashboard page, extension grok.com sync card
  (whitelisted cookies only) and desktop bundle resources.
- Multi-account pool for MuseAI, Gemini Web, ChatGPT Web, Claude Web
  and Grok Web: per-account label + sync password (hash stored,
  generated password shown once), isolated config and sidecar
  instance per account, round-robin rotation skipping
  paused/exhausted/cooling-down accounts, dashboard
  add/remove/pause/resume/test, and an extension account-label field
  so a second Chrome profile joins as a second account. The shared
  sync password remains the default account.
- Extension v3.5.0; the release workflow now packages the extension
  zip into the GitHub release.

## [Unreleased]

### Added
- Full JS/TS + Python SDKs: chat, responses, messages, embeddings, images,
  models, and management (providers/combos/keys/usage/logs/bridges) with
  streaming, typed errors, and offline tests.
- Agent skills pack at `skills/ulg/` (management API, recipes, failure
  semantics).
- Scripts: install (sh + PowerShell), dev, build, release packaging,
  privacy/branding scan, masked diagnostics, client-matrix generation.
- Dockerfile + docker-compose (multi-stage, non-root, healthcheck,
  bootstrap-token first-boot admin, loopback publishing).
- GitHub Actions: CI (privacy scan, cargo test, dashboard build, SDK
  tests), multi-platform release binaries, docs publishing; issue/PR
  templates and Dependabot.
- Tauri desktop shell: tray, autostart, single-instance, sidecar
  supervision, updater config (signing steps documented).
- Bridges for Codex, Claude Code, Claude Desktop, Cursor, Cline, Continue,
  Aider, OpenCode, Copilot, Grok, Antigravity, and ChatGPT Desktop
  (experimental), each with snapshot/restore instructions.
- Static docs site (dark pink glass, no build deps) and localized READMEs
  (hi, es, fr, de, ja, ko, pt, zh).
- `structure/` architecture docs, opt-in telemetry collector service,
  native helper crate scaffold, macOS Swift companion scaffold, brand
  assets, SECURITY.md and CONTRIBUTING.md.

## [0.2.0]
- Rust gateway + Svelte dashboard on 127.0.0.1:20200, 61 provider presets,
  Codex bridge, initial SDKs and desktop scaffold.
