# ChatGPT Web (built-in)

Your own chatgpt.com session as an OpenAI-compatible provider — no API key.
Sidecar `chatgpt_web_api.py` (pure Python stdlib, port 8768) exposes
`/v1/chat/completions` (streaming + tool calls), `/v1/responses`,
`/v1/messages` and `/v1/models`. The gateway registers it as
`chatgptweb/<model>` after MuseAI and Gemini Web.

## Models

Default: **`latest`** (the web UI's recommended set). Model list
verified from the chatgpt.com picker (Dec 2026); plan gating is
enforced upstream.

| Model id | Display name | Plan badge |
| --- | --- | --- |
| `latest` (default) | Latest | Default |
| `gpt-6.2-astra` | GPT-6.2 Astra | Plus |
| `gpt-6.2-sol` | GPT-6.2 Sol | Plus |
| `gpt-6.1-terra` | GPT-6.1 Terra | Plus |
| `gpt-6-luna` | GPT-6 Luna | Free |
| `gpt-6-sol` | GPT-6 Sol | Older |
| `gpt-6.1-sol` | GPT-6.1 Sol | Older |
| `gpt-6-astra` | GPT-6 Astra | Older |
| `gpt-5.6-sol` | GPT-5.6 Sol | Older |
| `gpt-5.6-terra` | GPT-5.6 Terra | Older |
| `gpt-5.6-luna` | GPT-5.6 Luna | Older |

Reasoning effort levels are `low`, `medium`, `high` and `extra-high`.
Set one per request with a suffix (`gpt-6.2-astra@effort=extra-high`)
or with `reasoning_effort` / `reasoning: {effort}` (OpenAI style) or
`effort` / `thinking: {budget_tokens}` (Anthropic style);
`extra`/`max`/`xhigh` map to `extra-high`. Effort is forwarded
upstream only when explicitly requested.

Previously published ids keep working as aliases and resolve to the
current models (responses report the current id): `auto` -> `latest`,
`gpt-5.2`/`gpt-4o` -> `gpt-6.2-sol`, `gpt-5.2-thinking`/`o4-mini` ->
`gpt-6.2-astra`, `gpt-5.2-mini`/`gpt-4o-mini` -> `gpt-6-luna`,
`gpt-5.1`/`gpt-4.1` -> `gpt-6.1-terra`, `gpt-5` -> `gpt-6-sol`,
`gpt-5-mini` -> `gpt-5.6-luna`. Unknown model ids pass through unchanged.

## Setup

Start the gateway, open the **ChatGPT Web** dashboard page, set a sync
password, install the Urmate extension, sign in at chatgpt.com, enable
auto-sync (same password), press **Start ChatGPT Web**. Cookies are stored
only in `~/.urmate-gateway/chatgptweb/` (0600), never in the repo.

## Tests

```bash
python3 -m unittest test_chatgpt_web_api -v
```
