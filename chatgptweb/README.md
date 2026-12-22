# ChatGPT Web (built-in)

Your own chatgpt.com session as an OpenAI-compatible provider — no API key.
Sidecar `chatgpt_web_api.py` (pure Python stdlib, port 8768) exposes
`/v1/chat/completions` (streaming + tool calls), `/v1/responses`,
`/v1/messages` and `/v1/models` (`auto`, `gpt-4o`, `gpt-4o-mini`, `o4-mini`,
`gpt-4.1`). The gateway registers it as `chatgptweb/<model>` after MuseAI
and Gemini Web.

Setup: start the gateway, open the **ChatGPT Web** dashboard page, set a sync
password, install the Urmate extension, sign in at chatgpt.com, enable
auto-sync (same password), press **Start ChatGPT Web**. Cookies are stored
only in `~/.urmate-gateway/chatgptweb/` (0600), never in the repo.
