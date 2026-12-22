"use strict";
// Urmate Cookie Sync — background worker.
// When the muse.ai, Google/Gemini, chatgpt.com or claude.ai cookies
// change, send them to your Urmate Local Gateway
// (POST /api/{museai,geminiweb,chatgptweb,claudeweb}/cookie-sync,
// payload { password, cookie, ... }) — only if auto-sync is ON and the
// gateway URL + sync password are set (a manual popup sync is explicit,
// so it runs even with auto-sync OFF). Cookies/tokens go only to the
// gateway URL you entered, and their values are never logged or stored
// here — status keeps masked counts/flags only.
let museTimer = null;
let geminiTimer = null;
let chatgptTimer = null;
let claudeTimer = null;

async function getSettings() {
  return chrome.storage.local.get(["projectUrl", "password", "autoSync"]);
}

function canSync(s, force) {
  return !!(s.projectUrl && s.password && (force || s.autoSync));
}

async function postJson(base, path, payload) {
  const r = await fetch(base + path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  const d = await r.json().catch(() => ({}));
  return { status: r.status, ok: !!d.ok, data: d };
}

// Gateway URL as entered may carry trailing slashes/spaces; the sync
// routes are exact paths, so normalize before appending one.
function normalizeBase(url) {
  return String(url || "").trim().replace(/\/+$/, "");
}

// Human-readable failure from a gateway sync response. The gateway
// returns { ok:false, error:"..." }: 403 = no sync password stored for
// that sidecar yet (set/re-set it on the dashboard MuseAI page — that
// propagates one shared password to all four), 401 = wrong password.
// Surfacing the message (never cookie/password values) beats a bare
// "HTTP 403" the user cannot act on.
function syncFailure(r) {
  const msg = (r.data && ((r.data.error && r.data.error.message) ||
    r.data.error)) || "";
  let hint = "";
  if (r.status === 403) {
    hint = " — set (or re-set) the sync password on the gateway " +
      "MuseAI page, save the same password here, then sync again";
  } else if (r.status === 401) {
    hint = " — check the password saved here matches the gateway";
  }
  return "fail: HTTP " + r.status + (msg ? " " + msg : "") + hint;
}

async function recordStatus(prefix, result) {
  const patch = {};
  patch[prefix + "Sync"] = new Date().toLocaleString();
  patch[prefix + "SyncResult"] = result;
  await chrome.storage.local.set(patch);
}

// --- MuseAI (muse.ai) ---
async function readCookieHeader() {
  const cookies = await chrome.cookies.getAll({ domain: "muse.ai" });
  if (!cookies.length) return "";
  cookies.sort((a, b) =>
    (a.path === "/" ? 0 : 1) - (b.path === "/" ? 0 : 1) ||
    a.name.localeCompare(b.name));
  return cookies.map((c) => c.name + "=" + c.value).join("; ");
}

async function syncNow(reason, force) {
  const s = await getSettings();
  if (!canSync(s, force)) {
    if (force) await recordStatus("last",
      "fail: gateway URL/password not set (save sync settings first)");
    return;
  }
  const cookie = await readCookieHeader();
  if (!cookie) {
    if (force) await recordStatus("last",
      "fail: no muse.ai cookie (log in at muse.ai first)");
    return;
  }
  try {
    const base = normalizeBase(s.projectUrl);
    let r = await postJson(base, "/api/museai/cookie-sync",
      { password: s.password, cookie });
    if (r.status === 404) {
      r = await postJson(base, "/local/cookie-sync",
        { password: s.password, cookie });
    }
    await recordStatus("last", r.ok ? "ok (" + reason + ")" :
      "fail: " + ((r.data.error && r.data.error.message) ||
        r.data.error || r.status));
  } catch (e) {
    await recordStatus("last",
      "fail: " + (e && e.message ? e.message : e));
  }
}

// --- Gemini Web (gemini.google.com) ---
async function readGoogleCookieHeader() {
  const lists = await Promise.all([
    chrome.cookies.getAll({ domain: "gemini.google.com" }),
    chrome.cookies.getAll({ domain: "google.com" }),
  ]);
  // One entry per cookie name: the most specific domain wins
  // (gemini.google.com over .google.com), then path "/".
  const byName = new Map();
  for (const c of lists.flat()) {
    if (!c.name || !c.value) continue;
    const prev = byName.get(c.name);
    const score = (x) =>
      x.domain.replace(/^\./, "").length * 2 + (x.path === "/" ? 1 : 0);
    if (!prev || score(c) > score(prev)) byName.set(c.name, c);
  }
  const cookies = [...byName.values()]
    .sort((a, b) => a.name.localeCompare(b.name));
  return {
    header: cookies.map((c) => c.name + "=" + c.value).join("; "),
    count: cookies.length,
  };
}

// Runs in the gemini.google.com page (MAIN world) so it can read
// WIZ_global_data; falls back to regex over the page HTML. Returns the
// XSRF token (SNlM0e) and build label (cfb2h) — values are passed only
// to the user's gateway, never logged/shown/stored by the extension.
function extractGeminiTokens() {
  let xsrfToken = "";
  let geminiBl = "";
  try {
    const w = window.WIZ_global_data || {};
    if (typeof w.SNlM0e === "string") xsrfToken = w.SNlM0e;
    if (typeof w.cfb2h === "string") geminiBl = w.cfb2h;
  } catch (e) { /* fall through to HTML regex */ }
  if (!xsrfToken || !geminiBl) {
    const html = document.documentElement
      ? document.documentElement.innerHTML : "";
    if (!xsrfToken) {
      const m = html.match(/"SNlM0e"\s*:\s*"([^"]+)"/);
      if (m) xsrfToken = m[1];
    }
    if (!geminiBl) {
      const m = html.match(/"cfb2h"\s*:\s*"([^"]+)"/);
      if (m) geminiBl = m[1];
    }
  }
  return { xsrfToken, geminiBl };
}

async function readGeminiTokens() {
  const empty = { xsrfToken: "", geminiBl: "", tabFound: false };
  let tabs = [];
  try {
    tabs = await chrome.tabs.query({ url: "https://gemini.google.com/*" });
  } catch (e) { return empty; }
  // Prefer the active tab, then any open Gemini tab.
  tabs.sort((a, b) => (b.active ? 1 : 0) - (a.active ? 1 : 0));
  for (const tab of tabs) {
    if (tab.id == null) continue;
    for (const world of ["MAIN", "ISOLATED"]) {
      try {
        const results = await chrome.scripting.executeScript({
          target: { tabId: tab.id },
          world,
          func: extractGeminiTokens,
        });
        const v = results && results[0] && results[0].result;
        if (v && (v.xsrfToken || v.geminiBl)) {
          return {
            xsrfToken: v.xsrfToken || "",
            geminiBl: v.geminiBl || "",
            tabFound: true,
          };
        }
      } catch (e) { /* try next world/tab */ }
    }
    return { ...empty, tabFound: true };
  }
  return empty;
}

async function syncGeminiNow(reason, force) {
  const s = await getSettings();
  if (!canSync(s, force)) {
    if (force) await recordStatus("lastGemini",
      "fail: gateway URL/password not set (save sync settings first)");
    return;
  }
  const { header: cookie, count } = await readGoogleCookieHeader();
  if (!cookie) {
    if (force) await recordStatus("lastGemini",
      "fail: no Google cookie (log in at gemini.google.com first)");
    return;
  }
  const { xsrfToken, geminiBl, tabFound } = await readGeminiTokens();
  try {
    const base = normalizeBase(s.projectUrl);
    const r = await postJson(base, "/api/geminiweb/cookie-sync", {
      password: s.password,
      cookie,
      xsrfToken,
      geminiBl,
    });
    // Masked status only: counts and yes/no flags, never values.
    const detail = count + " cookies, xsrf:" + (xsrfToken ? "yes" : "no") +
      ", bl:" + (geminiBl ? "yes" : "no") +
      (tabFound ? "" : ", no gemini tab open");
    await recordStatus("lastGemini", r.ok
      ? "ok (" + reason + ", " + detail + ")"
      : syncFailure(r) + " (" + detail + ")");
  } catch (e) {
    await recordStatus("lastGemini",
      "fail: " + (e && e.message ? e.message : e));
  }
}

// --- ChatGPT Web (chatgpt.com) ---
async function syncChatGptNow(reason, force) {
  const s = await getSettings();
  if (!canSync(s, force)) {
    if (force) await recordStatus("lastChatGpt",
      "fail: gateway URL/password not set (save sync settings first)");
    return;
  }
  const cookies = await chrome.cookies.getAll({ domain: "chatgpt.com" });
  if (!cookies.length) {
    if (force) await recordStatus("lastChatGpt",
      "fail: no chatgpt.com cookie (log in at chatgpt.com first)");
    return;
  }
  cookies.sort((a, b) => a.name.localeCompare(b.name));
  const cookie = cookies.map((c) => c.name + "=" + c.value).join("; ");
  const device = cookies.find((c) => c.name === "Oai-Device-Id");
  try {
    const base = normalizeBase(s.projectUrl);
    const r = await postJson(base, "/api/chatgptweb/cookie-sync", {
      password: s.password, cookie,
      deviceId: device ? device.value : "",
      language: (typeof navigator !== "undefined" && navigator.language) || "en-US",
    });
    await recordStatus("lastChatGpt", r.ok
      ? "ok (" + reason + ", " + cookies.length + " cookies)"
      : syncFailure(r));
  } catch (e) {
    await recordStatus("lastChatGpt", "fail: " + (e && e.message ? e.message : e));
  }
}

// --- Claude Web (claude.ai) ---
async function syncClaudeNow(reason, force) {
  const s = await getSettings();
  if (!canSync(s, force)) {
    if (force) await recordStatus("lastClaude",
      "fail: gateway URL/password not set (save sync settings first)");
    return;
  }
  const cookies = await chrome.cookies.getAll({ domain: "claude.ai" });
  if (!cookies.length) {
    if (force) await recordStatus("lastClaude",
      "fail: no claude.ai cookie (log in at claude.ai first)");
    return;
  }
  cookies.sort((a, b) => a.name.localeCompare(b.name));
  const cookie = cookies.map((c) => c.name + "=" + c.value).join("; ");
  try {
    const base = normalizeBase(s.projectUrl);
    const r = await postJson(base, "/api/claudeweb/cookie-sync", {
      password: s.password, cookie,
      timezone: (typeof Intl !== "undefined" &&
        Intl.DateTimeFormat().resolvedOptions().timeZone) || "",
    });
    await recordStatus("lastClaude", r.ok
      ? "ok (" + reason + ", " + cookies.length + " cookies)"
      : syncFailure(r));
  } catch (e) {
    await recordStatus("lastClaude",
      "fail: " + (e && e.message ? e.message : e));
  }
}

async function syncAll(reason) {
  await syncNow(reason, false);
  await syncGeminiNow(reason, false);
  await syncChatGptNow(reason, false);
  await syncClaudeNow(reason, false);
}

chrome.cookies.onChanged.addListener((info) => {
  const domain = ((info.cookie && info.cookie.domain) || "")
    .replace(/^\./, "");
  if (domain === "muse.ai" || domain.endsWith(".muse.ai")) {
    clearTimeout(museTimer);
    museTimer = setTimeout(() => syncNow("cookie change", false), 3000);
  } else if (domain === "chatgpt.com" || domain.endsWith(".chatgpt.com")) {
    clearTimeout(chatgptTimer);
    chatgptTimer = setTimeout(() => syncChatGptNow("cookie change", false), 5000);
  } else if (domain === "claude.ai" || domain.endsWith(".claude.ai")) {
    clearTimeout(claudeTimer);
    claudeTimer = setTimeout(() => syncClaudeNow("cookie change", false), 5000);
  } else if (domain === "google.com" || domain.endsWith(".google.com")) {
    // Google rotates cookies often — coalesce bursts before syncing.
    clearTimeout(geminiTimer);
    geminiTimer = setTimeout(
      () => syncGeminiNow("cookie change", false), 5000);
  }
});

chrome.runtime.onStartup.addListener(() => syncAll("browser start"));
chrome.runtime.onInstalled.addListener(() => syncAll("install"));
chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (msg && msg.type === "syncNow") {
    syncNow("manual", true).then(() => sendResponse({ done: true }));
    return true;
  }
  if (msg && msg.type === "syncChatGptNow") {
    syncChatGptNow("manual", true).then(() => sendResponse({ done: true }));
    return true;
  }
  if (msg && msg.type === "syncClaudeNow") {
    syncClaudeNow("manual", true).then(() => sendResponse({ done: true }));
    return true;
  }
  if (msg && msg.type === "syncGeminiNow") {
    syncGeminiNow("manual", true).then(() => sendResponse({ done: true }));
    return true;
  }
});
