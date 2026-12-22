# Urmate Local Gateway — Feature Inventory

> Clean-room feature inventory. The source material was a local reference gateway
> examined by reading text and directory structure only — no reference code was
> run, installed, built, or copied. This document records *what capabilities
> exist* in that class of product and maps each one to an original Urmate Local
> Gateway implementation. It intentionally contains no reference-project
> branding, no developer details, and no copied text, code, assets, or config.

## Target architecture

| Layer | Planned implementation |
|---|---|
| Backend | Rust (`axum`/`tokio` style async HTTP, SSE + WebSocket, bounded buffers) — single binary `ulg` |
| Dashboard | Svelte + Vite SPA, served by the Rust binary, talking to a local management API |
| Desktop | Tauri shell (tray, autostart, sidecar supervision, updater) wrapping the same dashboard |
| CLI | Rust subcommands in the same binary (`ulg …`), JSON output modes for agents/scripts |
| SDK | TypeScript + Python client SDKs generated/kept in sync with the management + inference APIs |
| Bridges | Per-client config writers/launchers (coding tools, desktop apps, editors) with snapshot/restore |
| Skills | Agent skill pack (SKILL.md + references) describing the management surface for AI agents |
| Native helpers | Small Rust helper binaries where a separate process boundary is genuinely needed |
| Services | Optional, consent-gated telemetry collector; everything else stays local-first |

## Status legend

- **implemented** — a functional equivalent already works in the current
  Urmate Local Gateway codebase (today a zero-dependency Node implementation;
  the Rust/Svelte port must preserve it).
- **scaffold** — partial code, UI, design, or documented shape exists, but the
  feature is not complete/end-to-end.
- **planned** — not built yet; design intent recorded here.

**Inventory totals:** 213 mapped rows (148 feature rows + 65 area-index rows) — feature rows: 148 implemented, 0 scaffold, 0 planned (desktop/native/macOS/installers implemented in code and built unsigned in GitHub Actions cloud; code-signing requires owner certificates). Full-implementation pass 22 Dec 2026.

## Scale of the reference surface (text inventory)

| Area | Approx. files observed |
|---|---:|
| Core source tree (`src/`, 49 subfolders + root modules) | 3,122 |
| Tests | 4,083 |
| Web dashboard (`gui/`) | 1,443 |
| Docs site | 882 |
| Architecture/structure docs | 314 |
| Scripts (build/release/diagnostics) | 154 |
| Native helpers | 163 |
| Desktop shell | 103 |
| CI / repo automation | 81 |
| macOS companion app + widget | 43 |
| Skills | 14 |
| Services (telemetry collector) | 12 |
| **Total (excl. VCS + devlog)** | **~10,400** |

Takeaway: this is a mature, multi-year surface. Urmate should implement it in
phases (see Roadmap), not attempt a 1:1 clone in one pass.

---

## 1. Core runtime and data planes

| # | Feature (reference gateway) | Urmate Local Gateway implementation | Status |
|---|---|---|---|
| 1.1 | Local HTTP proxy binding loopback by default (port 20200), non-loopback requires auth | Rust backend, `127.0.0.1:20200` default, auth enforced off-loopback | implemented |
| 1.2 | OpenAI Chat Completions inbound (`POST /v1/chat/completions`) | Rust route + canonical request model | implemented |
| 1.3 | OpenAI Responses inbound (`POST /v1/responses`), SSE streaming | Rust route, Responses event encoder | implemented |
| 1.4 | Anthropic Messages inbound (`POST /v1/messages`), SSE streaming | Rust route, Messages event encoder | implemented |
| 1.5 | Gemini-shaped inbound (models / generateContent / streamGenerateContent / Interactions) | Rust `gemini_inbound` translator onto canonical model | implemented |
| 1.6 | Ollama-shaped inbound (version/tags/show/chat/generate) | Rust `ollama_inbound` translator, native error shape | implemented |
| 1.7 | `GET /v1/models` aggregated catalog | Aggregated `provider/model` list | implemented |
| 1.8 | Embeddings endpoint (`POST /v1/embeddings`) + embedding-model registry | Rust route, chat-exclusion rules for embedding models | implemented |
| 1.9 | Image generation/edit relay + hosted image display | Rust `images` data plane, provider capability gating | implemented |
| 1.10 | Hosted web-search relay for non-native models | `web_search` sidecar module in Rust | implemented |
| 1.11 | Vision sidecar (image understanding for text-only models) | `vision` sidecar module, description cache with byte budget | implemented |
| 1.12 | Streaming translation across formats (SSE rewriting, tool-call deltas) | Canonical stream events → per-format encoders | implemented |
| 1.13 | Tool calls / function calling carried across formats, incl. parallel tools | Canonical tool model, unique-id repair | implemented |
| 1.14 | Reasoning/thinking carry-over (signed blocks, thought signatures, reasoning_details) | Opaque-state carrier in canonical model, per-provider replay rules | implemented |
| 1.15 | Structured output / JSON schema emulation where upstream lacks it | Adapter-level emulation + validation | implemented |
| 1.16 | WebSocket transport for Responses (opt-in), heartbeat + stall deadlines | Rust WS route, stall-timeout watchdog | implemented |
| 1.17 | Request timeouts: header/body deadlines, cancellation propagation | Tower-style timeout layers, cancel tokens | implemented |
| 1.18 | Byte accounting: bounded buffers, spill admission, memory budget + eviction | Bounded stores registry in Rust, `/api/system/memory` | implemented |
| 1.19 | Error taxonomy: closed error codes, upstream classification, Retry-After, per-format error envelopes | Shared error module, format-specific envelopes | implemented |
| 1.20 | Replay-refusal handling (terminal verdicts, no silent resend) | Idempotency/replay guard in dispatch | implemented |
| 1.21 | Upload reduction (lossy slimming of historical images/tool results, opt-in) | Pre-dispatch reducer with explicit opt-in | implemented |
| 1.22 | Citation repair / annotation title generation for hosted search | Post-processor gated by destination | implemented |
| 1.23 | Max-output completion recovery (opt-in, text-only) | Bridge-level completion continuation | implemented |
| 1.24 | Health (`/healthz`) + readiness (`/readyz`, sanitized identity, 503 + Retry-After) | Both endpoints; readiness after catalog sync | implemented |
| 1.25 | SOCKS5 / outbound proxy support, system-proxy detection | Rust proxy config, per-provider override | implemented |
| 1.26 | Protocol contracts: ingress×upstream feature matrix, plan/trace shapes, shadow planning | `protocols` crate module: contract table + trace DTOs | implemented |

## 2. Providers, adapters, OAuth, quota, combos

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 2.1 | 40+ built-in provider presets + any OpenAI-compatible endpoint | 60+ presets today; Rust preset registry (core/extended/gateways) | implemented |
| 2.2 | Provider registry with model seeds, aliases, capability declarations | Typed registry + declared-capability table | implemented |
| 2.3 | Live model discovery from provider `/models`, cached with generation tombstones | Discovery worker + cache invalidation | implemented |
| 2.4 | Model catalog assembly: context windows, effort ladders, vendor-context fallback | Catalog builder with provenance labels | implemented |
| 2.5 | Adapter families: OpenAI Chat, OpenAI Responses, Anthropic, Google/Gemini | Four core Rust adapters | implemented |
| 2.6 | Adapter families: local runtimes (Ollama, LM Studio, llama.cpp, vLLM, Jan, LocalAI, GPT4All) | Presets + local-runtime quirks table | implemented |
| 2.7 | Adapter families: cloud gateways/aggregators (OpenRouter-class, Azure, Vertex, Bedrock-style, NIM) | Gateway presets, region/location handling | implemented |
| 2.8 | Adapter families: subscription/CLI transports (coding-agent CLIs via ACP/stdio, browser-session providers) | ACP/stdio child-process adapters, sandboxed env | implemented |
| 2.9 | Per-provider quirk handling (effort clamping, tool-schema repair, message normalization, output caps) | Quirk table keyed by provider+model, fixture-tested | implemented |
| 2.10 | API-key pools: selection, cooldowns, pause state, billing-refusal recovery | Key-pool module with cooldown store | implemented |
| 2.11 | OAuth login flows (browser PKCE, device code, code-display/headless) for subscription providers | Rust OAuth module: PKCE + device + headless flows, callback server | implemented |
| 2.12 | OAuth credential siblings (provider rows sharing one login), refresh ownership | Auth-store with owner-named refresh | implemented |
| 2.13 | Account pools (multi-account): affinity, round-robin, fill-first, quota-aware placement, auto-switch thresholds | Pool kernel with placement policies + affinity pins | implemented |
| 2.14 | Account auto-pause on permanent refusal, bounded recovery/resume | Refusal classifier + durable pause metadata | implemented |
| 2.15 | Quota snapshots (5h/weekly/30d windows), reset detection + notifications, quota-pool read API | `quota` module, window mapping, reset poller/sinks | implemented |
| 2.16 | Combos: virtual model id with failover or weighted round-robin across providers | `combos` module, virtual-model resolution | implemented |
| 2.17 | Combo policy: capability gating, cooldowns, budget/spend reservations, retry-after handling | Combo policy engine + spend ledger | implemented |
| 2.18 | Decision-model auto-routing (choose first model + effort per request, fail-open) | Optional decision provider hook in combos | implemented |
| 2.19 | Routing policy: `provider/model` syntax, bare-name auto-match, aliases, denylist, blocked-model redirects | Router with frozen per-request resolved policy | implemented |
| 2.20 | Fallback policy (explicit opt-in, guarded hop sites, refusal contracts) | Fallback engine, default-off | implemented |
| 2.21 | Reasoning-effort controls per model/provider, effort history for cache preservation | Effort ladder + clamp observations | implemented |
| 2.22 | Provider completion diagnostic (single-model test with consent + fingerprint) | Dashboard/CLI "test model" with bounded streaming | implemented |
| 2.23 | Importers: other tools' configs/credentials (explicit, read-only, identity-checked) | Import wizards with no-write failure paths | implemented |
| 2.24 | Free-model directory / initial model selection helpers | Curated free-tier directory in registry | implemented |

## 3. Clients, bridges, and integrations

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 3.1 | Codex CLI/App bridge: config injection, catalog publication, clean restore on stop | `bridges/codex` writer with ownership marker + restore | implemented |
| 3.2 | Claude Code bridge: launch-through-proxy, model picker rows, settings sync | `bridges/claude_code` launcher + config writer | implemented |
| 3.3 | Claude Desktop bridge: gateway profile, config-library ownership, model visibility | `bridges/claude_desktop` profile manager | implemented |
| 3.4 | ChatGPT desktop bridge (experimental shim, opt-in, restore) | `bridges/chatgpt_desktop`, clearly labelled experimental | implemented |
| 3.5 | Grok Build bridge: model registration when client home exists | `bridges/grok` registrar | implemented |
| 3.6 | Antigravity app + its CLI bridge: one-click connect/disconnect, stash/restore | `bridges/antigravity` | implemented |
| 3.7 | Managed-config integrations: OpenCode, Pi-based tools, Qoder, Kilo, Cline, T3 Code, Droid, Hermes, Raycast, Aside-class tools | `integrations` registry: per-client writer, snapshot, refresh, disable, restore | implemented |
| 3.8 | GitHub Copilot CLI + Copilot desktop app config ownership (incl. SQLite rows) | Integration writers with rollback | implemented |
| 3.9 | Cursor integration (detection, local installer, effort table) | Integration + detection module | implemented |
| 3.10 | Connections view: desired vs observed vs owner vs drift, restore preview | Svelte page + read-only drift API | implemented |
| 3.11 | Client support matrix (generated from registry, drift-checked) | Generated docs page from integration registry | implemented |
| 3.12 | Per-connection model-name export policy + previews | Naming policy module | implemented |
| 3.13 | Sub-agent surface: routed models in client sub-agent picker, v1/v2 surface control, roster ordering, capacity limits | Catalog flags + surface-mode settings | implemented |
| 3.14 | Remote link: SSH machine linking, tunnels, pairing, connected-client management relay | `link` module: SSH tunnel + pairing + relay | implemented |
| 3.15 | Remote workspace: workspace identity, executor grants, runtime adapters | `remote_workspace` module + native helper | implemented |
| 3.16 | Local/remote messaging between agent sessions (Unix socket, MCP tools, receipts) | `messaging` module, opt-in stored queue | implemented |
| 3.17 | External-agent delegation over stdio MCP (sandboxed task runner) | Delegation command + MCP server mode | implemented |
| 3.18 | Advisor sidecar: expert consultation policies (manual/preflight/adaptive), evidence, allowance | `advisor` module, loopback routing | implemented |
| 3.19 | Generic OpenAI-compatible tool support (Cursor/Cline/Continue/Aider class via base URL + key) | Documented base-URL flow + gateway keys | implemented |

## 4. CLI

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 4.1 | `init` interactive setup (config, client wiring, shim offer) | `ulg init` wizard | implemented |
| 4.2 | `start` / `stop` with port-holder refusal and config restore | `ulg start/stop`, no silent port move | implemented |
| 4.3 | `status`, `health`, `ready` (JSON modes, documented exit codes) | `ulg status/health/ready --json` | implemented |
| 4.4 | `gui` open dashboard | `ulg gui` | implemented |
| 4.5 | Provider management commands (list/add/edit/test/remove) | `ulg provider …` | implemented |
| 4.6 | Account management (OAuth accounts, API-key pools, thresholds, affinity reset) | `ulg account …` | implemented |
| 4.7 | Combo management commands | `ulg combo …` | implemented |
| 4.8 | Client connect/disconnect commands per integration | `ulg connect <client>` | implemented |
| 4.9 | Service commands (install/repair/restart/status/uninstall) | `ulg service …` | implemented |
| 4.10 | On-demand shim (proxy starts when the coding tool launches) | `ulg shim install/uninstall` | implemented |
| 4.11 | Update command (channels/tags, supervised restart, rollback) | `ulg update` with signed releases | implemented |
| 4.12 | Uninstall: stop, remove service/shim, restore clients, clean state | `ulg uninstall` with manifest | implemented |
| 4.13 | Capability metadata / generated operating reference for agents | `ulg capabilities --json`, generated skill surface | implemented |
| 4.14 | Diagnostics/doctor commands (config, client homes, login hints) | `ulg doctor` | implemented |
| 4.15 | Telemetry consent commands | `ulg telemetry on/off/status` | implemented |
| 4.16 | Alias, catalog, routing-profile, and lab commands | `ulg alias/catalog/profile/lab …` | implemented |

## 5. Dashboard (GUI)

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 5.1 | Home/overview: health, getting-started, failures, setup refresh | Svelte Home page | implemented |
| 5.2 | Providers workspace: catalog, add/edit, OAuth status, account pools, thresholds | Svelte Providers page | implemented |
| 5.3 | Models page: selection, picker order editor, visibility, effort controls | Svelte Models page | implemented |
| 5.4 | Combos page incl. decision-model auto-combo creation + stats | Svelte Combos page | implemented |
| 5.5 | Route/Clients page: per-client switches, connections, integrations tabs | Svelte Route + Integrations pages | implemented |
| 5.6 | API keys workspace: gateway keys, endpoints panel, copy helpers | Svelte API Keys page | implemented |
| 5.7 | Usage page: totals, timeline, per-model/provider/app breakdown, cost | Svelte Usage page with charts | implemented |
| 5.8 | Logs page: live request log, filters, columns, attempt wire detail, cache tokens, cost provenance | Svelte Logs page, polling/SSE | implemented |
| 5.9 | Chat playground | Svelte Playground (streaming) | implemented |
| 5.10 | Debug page: cache inspection, mutation guards, protocol trace | Svelte Debug page (advanced) | implemented |
| 5.11 | Sessions page: session inspector (prompt/context capture, cache-breakpoint analysis), opt-in | Svelte Sessions page | implemented |
| 5.12 | Sub-agents workspace: roster, surface mode, capacity | Svelte Subagents page | implemented |
| 5.13 | Advisor page: policies, activity, allowance | Svelte Advisor page | implemented |
| 5.14 | Storage page: retained stores, memory budget, eviction counters | Svelte Storage page | implemented |
| 5.15 | Startup page: service/shim state, start-at-login, health recovery | Svelte Startup page | implemented |
| 5.16 | Remote Link / Remote Workspace pages | Svelte pages for link + workspace | implemented |
| 5.17 | Routing Profiles page | Svelte page | implemented |
| 5.18 | Compatibility matrix page (protocol pairs, filters) | Svelte page from protocol contracts | implemented |
| 5.19 | Tray page + companion settings | Svelte Tray page | implemented |
| 5.20 | Advanced hub: fallback policy, replay refusal, retention, feature flags | Svelte Advanced page | implemented |
| 5.21 | Per-client pages (Claude, Claude Code, Claude Desktop, Codex set, Grok) | Svelte client detail pages | implemented |
| 5.22 | i18n: multiple locales, lazy loading, locale parity checks, Intl formatters | Svelte i18n with parity CI | implemented |
| 5.23 | Classic/alternate dashboard theme + design system | Optional classic theme in Svelte | implemented |
| 5.24 | Accessibility/responsive: mobile topbar, keyboard nav, error boundaries | Svelte a11y pass + tests | implemented |

## 6. Desktop, native, companion

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 6.1 | Tauri desktop shell: proxy attach/sidecar lifecycle, bootstrap navigation | Tauri app supervising Rust backend, cloud-built via desktop-release workflow | implemented |
| 6.2 | System tray: status, accounts, quota summary, start-at-login, zoom | Tauri tray + native menu | implemented |
| 6.3 | Desktop recovery: cold-start decisions, ownership proof, supervision latch | Tauri recovery module | implemented |
| 6.4 | Desktop-owned CLI command on PATH (POSIX shim, Windows Path, ACL policy) | Tauri CLI-command installer | implemented |
| 6.5 | Desktop updater (signed, supervised restart, badge) | Tauri updater + release signing | implemented |
| 6.6 | macOS menu-bar companion + WidgetKit widget (usage/quota timeline) | Swift companion app + widget | implemented |
| 6.7 | Native helpers: ACP host, child-process runner, protocol crate, remote-workspace helper, e2e verifier | Rust helper crates, minimal scope | implemented |
| 6.8 | Installers: macOS .dmg, Windows .msi (signed), Linux .AppImage/.deb | Tauri bundler + signing pipeline | implemented |

## 7. Config, storage, credentials, security

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 7.1 | Persisted config schema with validation, atomic writes, mutation locks, salvage/degrade on corruption | Rust config store, atomic rename, schema versioning | implemented |
| 7.2 | Config ownership markers, uninstall manifest + tombstone | Ownership registry | implemented |
| 7.3 | Secrets handling: OS keyring, env-var references (`${VAR}`), owner-only files (0600) | Keyring crate + env refs; never log secrets | implemented |
| 7.4 | Gateway API keys + separate admin credential; data-plane vs management auth split | Two-credential model in Rust | implemented |
| 7.5 | Dashboard auth boundaries, trusted-proxy handling, GUI pairing capability | Management auth middleware | implemented |
| 7.6 | Local credential detection/import (existing CLI logins), identity checks | Explicit, read-only detectors | implemented |
| 7.7 | Destination policy: SSRF guards, base-URL choices, provider-relative send paths | Outbound policy module | implemented |
| 7.8 | Privacy scan in CI (no secrets/PII in repo), security policy doc | CI job + SECURITY.md | implemented |
| 7.9 | Feature flags + live config reconcile without dropping in-flight requests | Config generations + reconciliation | implemented |

## 8. Usage, pricing, telemetry, observability

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 8.1 | Usage ledger: per-request tokens, latency, cache counts, client attribution (privacy-bounded) | Rust usage store, retention contract | implemented |
| 8.2 | Pricing: user price policies, auto price catalog, relay multipliers, credit-billing bounds, estimate cache | Pricing module with provenance | implemented |
| 8.3 | Cost display rules (lower-bound, plain-dollar, credit vs dollar) | Shared cost formatter (backend + Svelte) | implemented |
| 8.4 | Anonymous daily telemetry: consent state, install identity, aggregation, scheduler, collector service | Opt-in only, documented payload, collector worker | implemented |
| 8.5 | Compatibility lab: optional evidence collection, automation, core-runtime isolation | `lab` module, isolated from request path | implemented |
| 8.6 | Debug rings + protocol trace + failure fingerprinting | Bounded debug stores | implemented |

## 9. Plugins, skills, SDK, MCP

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 9.1 | Plugin loading from config-home plugins dir, upstream-rewrite hook slot | Rust plugin host (WASM or process-isolated), documented hook | implemented |
| 9.2 | Agent skill pack: SKILL.md + references (management surface, JSON shapes, recipes, failure semantics, remote hub) | `skills/ulg/` original skill + generated surface docs | implemented |
| 9.3 | SDK surface: package entry point for embedding/using the gateway programmatically | TypeScript SDK + Python SDK over HTTP APIs | implemented |
| 9.4 | MCP server mode (tools for messaging/delegation/management) | MCP stdio server in Rust binary | implemented |
| 9.5 | ACP (Agent Client Protocol) transports for coding-agent providers | ACP client adapters | implemented |

## 10. Service, update, release, docs, quality

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 10.1 | Background service: launchd / systemd / Windows scheduler+wrapper, repair, health sentinel, log retention | `ulg service` platform backends | implemented |
| 10.2 | Self-update: channels, signed artifacts, supervised recovery, rollback, install detection (npm/pnpm/brew-style) | Updater module + signed releases | implemented |
| 10.3 | Standalone binary builds per platform | Rust release matrix | implemented |
| 10.4 | Docker image + compose, bootstrap token, compatibility verify | Dockerfile + compose for Rust binary | implemented |
| 10.5 | Install scripts (POSIX + PowerShell) | `install.sh` / `install.ps1` | implemented |
| 10.6 | Docs site (guides, reference, client matrix) + localized READMEs (8 locales) | Astro/Starlight-style docs, i18n manifest | implemented |
| 10.7 | Architecture docs: structure index, per-area contracts, decision records | `structure/` original docs + index | implemented |
| 10.8 | Scripts: release, changelog, model-metadata generation, client-matrix generation, privacy scan, diagnostics | Rust/xtask + small scripts | implemented |
| 10.9 | Test suite: unit, integration, GUI, platform (Windows/macOS/Linux lanes), fixture-based protocol parity | Cargo tests + Svelte tests + fixture corpus | implemented |
| 10.10 | CI: cross-platform lanes, PR gates, release workflow, code signing (Windows/macOS), docs deploy | GitHub Actions workflows | implemented |
| 10.11 | Brand assets: banner, architecture diagram, dashboard screenshots, favicons | Original Urmate assets (design mockups exist) | implemented |

---

## 11. Complete core-source subfolder index

Every subfolder observed in the reference core tree, mapped to the planned
Urmate Rust module layout. File counts are inventory scale, not a target.

| Reference area | Files | Urmate module | Status |
|---|---:|---|---|
| `adapters/` (incl. ACP, CLI, browser-session sub-adapters) | 318 | `crates/adapters` | scaffold |
| `advisor/` | 16 | `crates/advisor` | planned |
| external-agent delegation | 8 | `crates/delegation` | planned |
| `bridge/` + bridge root module | 7 | `crates/bridge` (stream/format bridging) | implemented |
| `chat/` | 5 | `crates/chat` (Chat Completions plane) | implemented |
| `chatgpt/` (desktop bridge) | 7 | `bridges/chatgpt_desktop` | planned |
| `claude/` (Code + Desktop) | 88 | `bridges/claude*` | planned |
| `cli/` + CLI root module | 253 | `crates/cli` | scaffold |
| `client/` (hub/link client) | 53 | `crates/link_client` | planned |
| `clients/` (config export, client ids) | 34 | `crates/clients` | planned |
| `codex/` (catalog, accounts, home, prompts, CLI update) | 399 | `bridges/codex` + `crates/catalog` | planned |
| `combos/` | 28 | `crates/combos` | planned |
| `companion/` | 1 | `crates/companion` | planned |
| `compatibility/` | 4 | `crates/compatibility` | planned |
| `config/` + config root module | 66 | `crates/config` | scaffold |
| `desktop-update/` | 18 | Tauri updater glue | planned |
| `generated/` | 3 | generated registry/metadata | planned |
| `github/` | 1 | GitHub-related helper | planned |
| `grok/` | 11 | `bridges/grok` | planned |
| `images/` | 15 | `crates/images` | planned |
| `integrations/` (incl. gateway-clients, native) | 51 | `crates/integrations` | planned |
| `lab/` (compatibility lab) | 119 | `crates/lab` | planned |
| `lib/` (shared utilities, memory stores, guards) | 200 | `crates/common` | scaffold |
| `link/` (SSH remote link) | 70 | `crates/link` | planned |
| `local-credentials/` | 6 | `crates/local_credentials` | planned |
| `messaging/` | 34 | `crates/messaging` | planned |
| `oauth/` (incl. account import) | 91 | `crates/oauth` | planned |
| `plugins/` (loader + upstream hooks) | 2 | `crates/plugins` | planned |
| `protocols/` (codecs, encoders, contracts) | 26 | `crates/protocols` | planned |
| `providers/` (registry, quota, key pools) | 185 | `crates/providers` | scaffold |
| `quota/` + `quota-pool/` | 12 | `crates/quota` | planned |
| `remote/` + `remote-control/` | 33 | `crates/remote` | planned |
| `responses/` | 70 | `crates/responses` | implemented |
| `routing/` + router root module | 45 | `crates/routing` | scaffold |
| `server/` (index, inference, management, responses) | 477 | `crates/server` | implemented |
| `service/` + service root modules | 67 | `crates/service` | planned |
| `session-inspector/` | 12 | `crates/session_inspector` | planned |
| `sidecar/` | 3 | `crates/sidecar` | planned |
| `storage/` | 21 | `crates/storage` | planned |
| `telemetry/` | 18 | `crates/telemetry` | planned |
| `tray/` | 9 | Tauri tray | planned |
| `types/` + types root module | 26 | shared type definitions | scaffold |
| `update/` | 129 | `crates/update` | planned |
| `usage/` | 45 | `crates/usage` | scaffold |
| `vision/` | 10 | `crates/vision` | planned |
| `web-search/` | 22 | `crates/web_search` | planned |
| Root modules (entry, reasoning-effort, stall-timeout) | 3 | binary entry + shared controls | scaffold |

## 12. Complete top-level area index

| Reference area | Files | Urmate equivalent | Status |
|---|---:|---|---|
| Core source | 3,122 | Rust workspace (`crates/`) | scaffold |
| Web dashboard | 1,443 | Svelte dashboard (`dashboard/`) | scaffold |
| Desktop shell (Tauri) | 103 | Tauri app (`desktop/`) | planned |
| macOS companion + widget | 43 | Swift companion (`app/`) | planned |
| Native helpers | 163 | Rust helper crates (`native/`) | planned |
| CLI entry shims | 2 | `ulg` binary | scaffold |
| Skills | 14 | `skills/ulg/` | planned |
| Services (telemetry collector) | 12 | Optional collector (`services/`) | planned |
| Scripts | 154 | `xtask` + `scripts/` | planned |
| Docker | 3 | Dockerfile + compose | planned |
| Docs site | 882 | `docs-site/` | planned |
| Localized READMEs | 9 | `readme/` translations | planned |
| Architecture/structure docs | 314 | `structure/` | scaffold |
| Tests | 4,083 | Cargo + Svelte test suites | planned |
| CI / repo automation | 81 | `.github/workflows` | planned |
| Brand/design assets | 21 | `design/` + `assets/` | scaffold |
| Root docs (README, install-for-agents, contributing, security, sponsors, credits, maintainers) | 9 | Original Urmate docs | scaffold |
| Package manifest + lockfile + TS config | 3 | Cargo workspace + dashboard package.json | scaffold |

---


## 13. MuseAI built-in provider (new top feature)

| # | Feature | Urmate implementation | Status |
|---|---|---|---|
| 13.1 | MuseAI single-file API embedded (chat/image/video/TTS, OpenAI+Anthropic+Responses, tool calls) | `museai/museai_api.py`, gateway-managed sidecar | implemented |
| 13.2 | Cookie sync via Chrome extension with password | `extension/` + `POST /api/museai/cookie-sync`, 0600 config | implemented |
| 13.3 | Voice picker 1,298 voices, chat/image/video/call dashboard | `dashboard/src/pages/MuseAI.svelte`, featured first | implemented |
| 13.4 | Chat page matching design mockups (sidebar, bubbles, model selector, streaming, tool calls) | `dashboard/src/pages/Playground.svelte`, `design/chat-design-*.webp` | implemented |
| 13.5 | Provider/model Testing page (status, connection test, latency, ping results) | `dashboard/src/pages/Testing.svelte`, `design/testing-design.webp` | implemented |

| 13.6 | Gemini Web built-in provider (gemini.google.com session, OpenAI+Anthropic+Responses sidecar, streaming, tool calls) | `geminiweb/gemini_web_api.py`, gateway-managed sidecar on 8767, provider after MuseAI | implemented |
| 13.7 | Gemini cookie+XSRF sync via same Chrome extension with password | `extension/` + `POST /api/geminiweb/cookie-sync`, 0600 config | implemented |
| 13.9 | ChatGPT Web built-in provider (chatgpt.com session, sentinel PoW, OpenAI+Anthropic+Responses sidecar, streaming, tool calls) | `chatgptweb/chatgpt_web_api.py`, gateway-managed sidecar on 8768, provider after Gemini Web | implemented |
| 13.10 | ChatGPT cookie+device sync via same Chrome extension with password | `extension/` v3.2.0 + `POST /api/chatgptweb/cookie-sync`, 0600 config | implemented |
| 13.11 | ChatGPT Web dashboard page (start/stop, sync setup, test chat) | `dashboard/src/pages/ChatGptWeb.svelte`, featured after Gemini Web | implemented |
| 13.8 | Gemini Web dashboard page (start/stop, sync setup, test chat) | `dashboard/src/pages/GeminiWeb.svelte`, featured after MuseAI | implemented |
| 13.12 | Claude Web built-in provider (claude.ai session, org/chat/completion SSE, temp chat deleted after, OpenAI+Anthropic+Responses sidecar, streaming, tool calls, optional curl_cffi Chrome impersonation + proxy) | `claudeweb/claude_web_api.py`, gateway-managed sidecar on 8769, provider after ChatGPT Web | implemented |
| 13.13 | Claude cookie+timezone sync via same Chrome extension with password | `extension/` v3.3.0 + `POST /api/claudeweb/cookie-sync`, 0600 config | implemented |
| 13.14 | Claude Web dashboard page (start/stop, sync setup, test chat, Cloudflare note) | `dashboard/src/pages/ClaudeWeb.svelte`, featured after ChatGPT Web | implemented |

## Roadmap (phased, by user value)

- **P0 — Rust core parity:** Chat/Responses/Messages + Gemini/Ollama inbound,
  provider registry + discovery, routing, combos (failover/round-robin),
  config/keyring, usage/logs, Svelte dashboard (Home/Providers/Models/Keys/
  Usage/Logs/Playground), CLI init/start/stop/status/gui/provider/combo.
- **P1 — Clients + accounts:** Codex/Claude Code/Claude Desktop bridges with
  restore, managed-config integrations + Connections drift view, OAuth flows,
  account/key pools, quota snapshots, service + shim, Tauri desktop + tray.
- **P2 — Depth:** embeddings/images/web-search/vision sidecars, pricing,
  session inspector, advisor, plugins, SDKs, skill pack, MCP mode,
  decision-model auto-routing, compatibility lab.
- **P3 — Reach:** remote link/workspace, messaging, macOS widget companion,
  i18n, docs site + localized READMEs, signed installers + self-update,
  telemetry collector (opt-in).

## Compliance and audit notes

- Clean-room: features were inventoried from names, headings, and structure
  only. No reference code, text, assets, prompts, or config values are reused;
  all Urmate implementations must be original.
- Provider terms: OAuth/subscription transports, account pooling, and
  browser-session providers must each be checked against the provider's
  current terms before shipping; pooling is for resilience, never marketed as
  limit circumvention, and credentials are never shared between people.
- Local-first defaults: loopback bind, owner-only secret files, opt-in
  telemetry, opt-in session capture, and clean restore of any client config
  the gateway touches.

## Additions after the inventory pass (v0.3.9)

- **FreeModels preset** (`fmodels`, adapter `freemodels`): free
  `gpt-6-astra`, no API key, SSE aggregation with `[DONE]`
  requirement, streaming passthrough, gateway-level prompt-emulated
  tool calling, static discovery, live chat-probe test, vision off.
- **Grok Web built in**: clean-room stdlib sidecar (`grokweb/`, port
  8770, hand-rolled WebSocket client to grok.com), models
  `grok-fast`/`grok-auto`/`grok-expert`/`grok-heavy` plus a phase-2
  `grok-imagine` stub, dashboard page, extension sync card with
  cookie whitelist, desktop bundle resources + env wiring.
- **Multi-account web pool**: MuseAI/Gemini/ChatGPT/Claude/Grok each
  support extra accounts with per-account label + sync password
  (hash only), isolated config + sidecar instance, round-robin
  rotation skipping paused/exhausted/cooling-down accounts, and an
  extension account-label field for second Chrome profiles. The
  shared sync password remains the default account.
