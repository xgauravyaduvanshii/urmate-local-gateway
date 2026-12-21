# Gateway core (crates/)

Rust axum/tokio binary `ulg` on 127.0.0.1:20200. Canonical request/stream model; per-format encoders (Chat, Responses, Messages, Gemini); provider adapters; combos; usage/logs; management API under /api with a separate admin credential. Owns config persistence (atomic writes, owner-only file). Must never log secrets or prompt bodies by default.

MIT © Gaurav Kumar Yadav · https://urmate.tech
