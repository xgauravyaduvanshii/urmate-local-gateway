# Urmate Cookie Sync (Chrome extension)

Companion extension for the built-in **MuseAI**, **Gemini Web**, **ChatGPT
Web**, **Claude Web** and **Grok Web** features of
[Urmate Local Gateway](../README.md).
It keeps your muse.ai, gemini.google.com / Google, chatgpt.com,
claude.ai and grok.com cookies synced to your own gateway so the
sidecars never go stale — plus one-click cookie copy and tunl login setup.

By Gaurav Kumar Yadav · [urmate.tech](https://urmate.tech) ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT

## Install

1. Open `chrome://extensions`, enable **Developer mode**.
2. **Load unpacked** → select this `extension/` folder.
   (Or run `./build-zip.sh` to package a zip first.)
3. If you are upgrading, reload the extension so Chrome picks up the new
   `gemini.google.com` / `*.google.com`, `chatgpt.com`, `claude.ai` and `grok.com`
   host permissions and the `scripting`
   permission, and approve them if prompted.

## Set up auto-sync

1. In the gateway dashboard, set a **cookie-sync password**.
2. Log in at [muse.ai](https://muse.ai), [gemini.google.com](https://gemini.google.com),
   [chatgpt.com](https://chatgpt.com), [claude.ai](https://claude.ai)
   and/or [grok.com](https://grok.com)
   in the same browser.
3. Open the extension popup: gateway URL `http://127.0.0.1:20200`
   (or your tunl URL), the same sync password, **Auto sync ON**, Save.
4. Press **Sync now** / **Sync Gemini now** / **Sync ChatGPT now** /
   **Sync Claude now** / **Sync Grok now** once to
   verify. After that,
   cookie changes, browser starts and installs re-sync automatically:
   - muse.ai cookie → `POST /api/museai/cookie-sync`
   - Google/Gemini cookies + XSRF token + build label →
     `POST /api/geminiweb/cookie-sync`
   - chatgpt.com cookies + device id → `POST /api/chatgptweb/cookie-sync`
   - claude.ai cookies + timezone → `POST /api/claudeweb/cookie-sync`
   - grok.com cookies (whitelisted names only: `sso`, `sso-rw`,
     `x-userid`, `cf_clearance`, `__cf_bm`, `grok_device_id`,
     `_cfuvid`) → `POST /api/grokweb/cookie-sync`

All syncs share the same gateway URL, password and auto-sync toggle.

## Multi-account (second Chrome profile)

Each web provider can hold extra accounts beside the default one.
Add an account on the provider's dashboard page (label + its own sync
password, generated for you if you leave it blank), then install this
extension in a **second Chrome profile**, sign in there with the
second account, and enter that account's **label** in the popup's
*Account label* field with its password. Syncs from that profile join
as that account, with its own isolated config on the gateway; the
gateway rotates requests across accounts. Leave the label blank in
your main profile — it keeps syncing the default account with the
shared password. A
manual sync press always runs (it is an
explicit action), even with auto-sync OFF.

## Gemini Web sync details

- Cookies are collected with `chrome.cookies.getAll` for the
  `gemini.google.com` URL plus both `gemini.google.com` and
  `google.com` domain scopes, then filtered to what a browser would
  actually send to Gemini: `.google.com` cookies (incl. `SAPISID`,
  `__Secure-1PSID`) and `gemini.google.com` host cookies on a matching
  path, unexpired, de-duplicated by name (host cookie beats domain
  cookie). Mail/accounts/drive host cookies from the broad
  `google.com` query are dropped — they used to shadow same-name auth
  cookies and cause a persistent HTTP 401.
- The XSRF token (`SNlM0e`), build label (`cfb2h`) and `f.sid` session
  id (`FdrFJe`) are read together from an open gemini.google.com tab
  via `chrome.scripting` (`WIZ_global_data`, with a page-HTML regex
  fallback), along with the account index from the tab URL
  (`/u/1/app` → `authUser: "1"`; a signed-in bare `/app` tab sends
  `"0"` so a stale index is overwritten). Keep a logged-in Gemini tab
  open for a complete sync; without one, only the cookie is sent and
  the popup status says `xsrf:no, bl:no, sid:no, authuser:?,
  no gemini tab open`.
- Payload: `{ password, cookie, xsrfToken, geminiBl, geminiSid,
  authUser? }` (`authUser` omitted when no tab derived it).
- The popup shows masked status only (cookie count, `sapisid:yes/no`,
  `xsrf:yes/no`, `bl:yes/no`, `sid:yes/no`, `authuser:N`) —
  cookie/token values are never logged, shown or stored by the
  extension.
- Offline tests for the cookie filtering / account derivation /
  token extraction: `node --test extension/gemini-sync.test.js` and
  `node --test extension/grok-sync.test.js`.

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
