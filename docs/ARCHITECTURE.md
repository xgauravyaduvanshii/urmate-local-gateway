# Architecture
Rust gateway (axum/tokio) on 127.0.0.1:20200 translates Chat Completions / Responses / Anthropic Messages / Gemini dialects, routes provider/model, streams SSE, preserves tool calls.
Svelte dashboard (Vite) served by gateway. Tauri desktop wraps both. SDKs in sdk/. Bridges generate client configs. Config ~/.urmate-gateway/config.json (0600).
