# Urmate MuseAI Cookie Sync (Chrome extension)

Companion extension for the built-in **MuseAI** feature of
[Urmate Local Gateway](../README.md). It keeps your muse.ai cookie synced
to your own gateway so the MuseAI sidecar never goes stale — plus one-click
cookie copy and tunl login setup.

By Gaurav Kumar Yadav · [urmate.tech](https://urmate.tech) ·
[GitHub](https://github.com/xgauravyaduvanshii) · MIT

## Install

1. Open `chrome://extensions`, enable **Developer mode**.
2. **Load unpacked** → select this `extension/` folder.
   (Or run `./build-zip.sh` to package a zip first.)

## Set up auto-sync

1. In the gateway dashboard, open the **MuseAI** page and set a
   **cookie-sync password**.
2. Log in at [muse.ai](https://muse.ai) in the same browser.
3. Open the extension popup: gateway URL `http://127.0.0.1:20200`
   (or your tunl URL), the same sync password, **Auto sync ON**, Save.
4. Press **Sync now** once to verify. After that, cookie changes, browser
   starts and installs re-sync automatically to
   `POST /api/museai/cookie-sync` on your gateway.

The gateway verifies the password against its stored hash and writes the
cookie to `~/.urmate-gateway/museai/config.json` (owner-only). The cookie
is sent only to the gateway URL you configured, with your password —
nowhere else. Treat it like a password: never share it or commit it.

## Also in the popup

- **Get cookie / Copy cookie / Copy config.json** — manual fallback for
  standalone MuseAI use (see [`../museai/README.md`](../museai/README.md)).
- **Tunl login setup** — save a tunl token for a fresh public gateway URL.
- A sponsored card for [Urmate](https://urmate.tech), the AI self-study
  platform by the same author.
