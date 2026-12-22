# Urmate Cookie Sync (Chrome extension)

Companion extension for the built-in **MuseAI**, **Gemini Web**, **ChatGPT
Web** and **Claude Web** features of [Urmate Local Gateway](../README.md).
It keeps your muse.ai, gemini.google.com / Google, chatgpt.com and
claude.ai cookies synced to your own gateway so the
sidecars never go stale — plus one-click cookie copy and tunl login setup.

By Gaurav Kumar Yadav · [urmate.tech](https://urmate.tech) ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT

## Install

1. Open `chrome://extensions`, enable **Developer mode**.
2. **Load unpacked** → select this `extension/` folder.
   (Or run `./build-zip.sh` to package a zip first.)
3. If you are upgrading, reload the extension so Chrome picks up the new
   `gemini.google.com` / `*.google.com`, `chatgpt.com` and `claude.ai`
   host permissions and the `scripting`
   permission, and approve them if prompted.

## Set up auto-sync

1. In the gateway dashboard, set a **cookie-sync password**.
2. Log in at [muse.ai](https://muse.ai), [gemini.google.com](https://gemini.google.com),
   [chatgpt.com](https://chatgpt.com) and/or [claude.ai](https://claude.ai)
   in the same browser.
3. Open the extension popup: gateway URL `http://127.0.0.1:20200`
   (or your tunl URL), the same sync password, **Auto sync ON**, Save.
4. Press **Sync now** / **Sync Gemini now** / **Sync ChatGPT now** /
   **Sync Claude now** once to
   verify. After that,
   cookie changes, browser starts and installs re-sync automatically:
   - muse.ai cookie → `POST /api/museai/cookie-sync`
   - Google/Gemini cookies + XSRF token + build label →
     `POST /api/geminiweb/cookie-sync`
   - chatgpt.com cookies + device id → `POST /api/chatgptweb/cookie-sync`
   - claude.ai cookies + timezone → `POST /api/claudeweb/cookie-sync`

All syncs share the same gateway URL, password and auto-sync toggle. A
manual sync press always runs (it is an
explicit action), even with auto-sync OFF.

## Gemini Web sync details

- Cookies are collected with `chrome.cookies.getAll` for
  `gemini.google.com` and `google.com`, de-duplicated by name (the most
  specific domain wins) and joined into one cookie header.
- The XSRF token (`SNlM0e`) and build label (`cfb2h`) are read from an open
  gemini.google.com tab via `chrome.scripting` (`WIZ_global_data`, with a
  page-HTML regex fallback). Keep a logged-in Gemini tab open for a
  complete sync; without one, only the cookie is sent and the popup status
  says `xsrf:no, bl:no, no gemini tab open`.
- Payload: `{ password, cookie, xsrfToken, geminiBl }`.
- The popup shows masked status only (cookie count, `xsrf:yes/no`,
  `bl:yes/no`) — cookie/token values are never logged, shown or stored by
  the extension.

The gateway verifies the password against its stored hash before accepting
a sync. Cookies/tokens are sent only to the gateway URL you configured,
with your password — nowhere else. Treat them like passwords: never share
them or commit them.

## Also in the popup

- **Get cookie / Copy cookie / Copy config.json** — manual fallback for
  standalone MuseAI use (see [`../museai/README.md`](../museai/README.md)).
- **Tunl login setup** — save a tunl token for a fresh public gateway URL.
- A sponsored card for [Urmate](https://urmate.tech), the AI self-study
  platform by the same author.
