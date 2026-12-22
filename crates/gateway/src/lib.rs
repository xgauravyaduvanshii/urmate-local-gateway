//! Urmate Local Gateway — a local AI provider gateway with OpenAI Chat,
//! OpenAI Responses and Anthropic Messages compatible APIs, cross-format
//! translation (incl. Gemini providers), 60+ provider presets, a dashboard
//! management API, client bridge configs (Codex, Claude Code, Cursor, …)
//! and the `ulg` CLI.
//!
//! Owner: Gaurav Kumar Yadav — urmate.tech <gaurav@urmate.tech>, MIT.

pub mod batch2;
pub mod bridges;
pub mod codex;
pub mod config;
pub mod features;
pub mod mgmt;
pub mod chatgptweb;
pub mod claudeweb;
pub mod geminiweb;
pub mod grokweb;
pub mod webaccounts;
pub mod museai;
pub mod presets;
pub mod server;
pub mod translate;
pub mod tunl;
pub mod upstream;
pub mod usage;
pub mod util;
