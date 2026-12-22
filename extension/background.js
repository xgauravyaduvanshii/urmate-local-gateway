"use strict";
// Urmate Cookie Sync — background worker.
// When the muse.ai, Google/Gemini, chatgpt.com, claude.ai or
// grok.com cookies change, send them to your Urmate Local Gateway
// (POST /api/{museai,geminiweb,chatgptweb,claudeweb,grokweb}/cookie-sync,
// payload { password, cookie, ... }) — only if auto-sync is ON and the
// gateway URL + sync password are set (a manual popup sync is explicit,
// so it runs even with auto-sync OFF). Cookies/tokens go only to the
// gateway URL you entered, and their values are never logged or stored
// here — status keeps masked counts/flags only.
let museTimer = null;
let geminiTimer = null;
let chatgptTimer = null;
let claudeTimer = null;
let grokTimer = null;

async function getSettings() {
  return chrome.storage.local.get(
    ["projectUrl", "password", "autoSync", "accountLabel"]);
}

// Multi-account: an account label (set in the popup on a second
// Chrome profile) routes the sync to that account on the gateway;
// blank means the default account (shared sync password).
function accountField(s) {
  const label = String((s && s.accountLabel) || "").trim();
  return label ? { accountLabel: label } : {};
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
// propagates one shared password to all five), 401 = wrong password.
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
      { password: s.password, cookie, ...accountField(s) });
    if (r.status === 404) {
      r = await postJson(base, "/local/cookie-sync",
        { password: s.password, cookie, ...accountField(s) });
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
// Only cookies a browser would actually send to gemini.google.com:
// .google.com domain cookies (SAPISID, __Secure-1PSID, ...) plus
// gemini.google.com host cookies, on a path that matches the app /
// StreamGenerate URLs. A bare getAll({domain:"google.com"}) also
// returns mail/accounts/drive host cookies; same-name ones from those
// subdomains used to win de-duplication (longest domain scored
// highest) and shadow the real auth cookie — a persistent HTTP 401
// that survived re-sync. They are filtered out here.
const GEMINI_COOKIE_DOMAINS = new Set(["google.com", "gemini.google.com"]);

function geminiCookieDomain(cookie) {
  return String((cookie && cookie.domain) || "")
    .replace(/^\./, "").toLowerCase();
}

function geminiCookiePathMatches(path) {
  const p = path || "/";
  // Browser sends the cookie to /app and to /_/BardChatUi/... only
  // when its path is a prefix of those URLs.
  return p === "/" || "/app".startsWith(p) ||
    "/_/BardChatUi/".startsWith(p);
}

function isGeminiCookie(cookie, nowSeconds) {
  if (!cookie || !cookie.name || !cookie.value) return false;
  if (!GEMINI_COOKIE_DOMAINS.has(geminiCookieDomain(cookie))) return false;
  if (!geminiCookiePathMatches(cookie.path)) return false;
  const now = nowSeconds == null ? Date.now() / 1000 : nowSeconds;
  if (cookie.expirationDate && cookie.expirationDate <= now) return false;
  return true;
}

// Pure (unit-testable): filter + de-duplicate raw chrome.cookies
// entries into the header the browser would send to Gemini. Per name,
// gemini.google.com host cookies beat .google.com ones, then the
// longer (more specific) path wins. Returns names/counts for masked
// status — callers must never log the header value itself.
function buildGoogleCookieHeader(cookies, nowSeconds) {
  const byName = new Map();
  const score = (c) =>
    (geminiCookieDomain(c) === "gemini.google.com" ? 100 : 0) +
    String(c.path || "/").length;
  for (const c of cookies || []) {
    if (!isGeminiCookie(c, nowSeconds)) continue;
    const prev = byName.get(c.name);
    if (!prev || score(c) > score(prev)) byName.set(c.name, c);
  }
  const kept = [...byName.values()]
    .sort((a, b) => a.name.localeCompare(b.name));
  const names = kept.map((c) => c.name);
  return {
    header: kept.map((c) => c.name + "=" + c.value).join("; "),
    count: kept.length,
    names,
    hasSapisid: names.includes("SAPISID"),
    hasSecure1Psid: names.includes("__Secure-1PSID"),
  };
}

async function readGoogleCookieHeader() {
  const lists = await Promise.all([
    // Exactly what the browser sends to this URL (domain+path match)…
    chrome.cookies.getAll({ url: "https://gemini.google.com/" })
      .catch(() => []),
    // …plus both domain scopes, filtered by buildGoogleCookieHeader:
    // getAll({domain:"gemini.google.com"}) misses .google.com cookies
    // such as SAPISID, and getAll({domain:"google.com"}) over-collects
    // other subdomains, so neither alone is correct.
    chrome.cookies.getAll({ domain: "gemini.google.com" }),
    chrome.cookies.getAll({ domain: "google.com" }),
  ]);
  return buildGoogleCookieHeader(lists.flat());
}

// Account index from a Gemini tab URL: /u/1/app -> "1", bare /app -> ""
// (default account; the caller decides whether "" may be sent).
function authUserFromUrl(url) {
  const m = String(url || "").match(/\/u\/(\d+)(?:\/|$|\?)/) ||
    String(url || "").match(/[?&]authuser=(\d+)/);
  return m ? m[1] : "";
}

// Runs in the gemini.google.com page (MAIN world) so it can read
// WIZ_global_data; falls back to regex over the page HTML. Returns the
// XSRF token (SNlM0e), build label (cfb2h) and f.sid session id
// (FdrFJe) — all minted for the account in the tab URL, so they must
// be captured together with that account index. Values go only to the
// user's gateway, never logged/shown/stored by the extension.
function extractGeminiTokens() {
  let xsrfToken = "";
  let geminiBl = "";
  let geminiSid = "";
  try {
    const w = window.WIZ_global_data || {};
    if (typeof w.SNlM0e === "string") xsrfToken = w.SNlM0e;
    if (typeof w.cfb2h === "string") geminiBl = w.cfb2h;
    if (typeof w.FdrFJe === "string") geminiSid = w.FdrFJe;
  } catch (e) { /* fall through to HTML regex */ }
  if ((!xsrfToken || !geminiBl || !geminiSid) &&
      typeof document !== "undefined") {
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
    if (!geminiSid) {
      const m = html.match(/"FdrFJe"\s*:\s*"([^"]+)"/);
      if (m) geminiSid = m[1];
    }
  }
  return { xsrfToken, geminiBl, geminiSid };
}

async function readGeminiTokens() {
  const empty = {
    xsrfToken: "", geminiBl: "", geminiSid: "", authUser: "",
    tabFound: false,
  };
  let tabs = [];
  try {
    tabs = await chrome.tabs.query({ url: "https://gemini.google.com/*" });
  } catch (e) { return empty; }
  // Prefer the active tab, then any open Gemini tab. A tab without
  // tokens (signed-out / landing page) must not shadow a signed-in
  // tab behind it, so keep looking until one yields an XSRF token.
  tabs.sort((a, b) => (b.active ? 1 : 0) - (a.active ? 1 : 0));
  let fallback = empty;
  for (const tab of tabs) {
    if (tab.id == null) continue;
    const tabAuthUser = authUserFromUrl(tab.url);
    if (!fallback.tabFound) {
      fallback = { ...empty, authUser: tabAuthUser, tabFound: true };
    }
    for (const world of ["MAIN", "ISOLATED"]) {
      try {
        const results = await chrome.scripting.executeScript({
          target: { tabId: tab.id },
          world,
          func: extractGeminiTokens,
        });
        const v = results && results[0] && results[0].result;
        if (v && v.xsrfToken) {
          return {
            xsrfToken: v.xsrfToken || "",
            geminiBl: v.geminiBl || "",
            geminiSid: v.geminiSid || "",
            // Tokens belong to this tab's account. A bare /app tab
            // with tokens is the default account: send "0" explicitly
            // so a stale non-default index in the gateway config is
            // overwritten instead of kept.
            authUser: tabAuthUser || "0",
            tabFound: true,
          };
        }
      } catch (e) { /* try next world/tab */ }
    }
  }
  return fallback;
}

async function syncGeminiNow(reason, force) {
  const s = await getSettings();
  if (!canSync(s, force)) {
    if (force) await recordStatus("lastGemini",
      "fail: gateway URL/password not set (save sync settings first)");
    return;
  }
  const { header: cookie, count, hasSapisid } =
    await readGoogleCookieHeader();
  if (!cookie) {
    if (force) await recordStatus("lastGemini",
      "fail: no Google cookie (log in at gemini.google.com first)");
    return;
  }
  const { xsrfToken, geminiBl, geminiSid, authUser, tabFound } =
    await readGeminiTokens();
  try {
    const base = normalizeBase(s.projectUrl);
    const payload = {
      password: s.password,
      cookie,
      ...accountField(s),
      xsrfToken,
      geminiBl,
      // f.sid session id, captured with xsrf/bl from the same tab.
      geminiSid,
    };
    // Only send the account index when it was derived from a tab:
    // omitting it leaves the gateway's stored index untouched, while
    // a derived "0"/"1"/... overwrites a stale one. (The gateway
    // already maps authUser -> auth_user in the sidecar config.)
    if (authUser !== "") payload.authUser = authUser;
    const r = await postJson(base, "/api/geminiweb/cookie-sync", payload);
    // Masked status only: counts and yes/no flags, never values.
    // authUser is an account index, not a secret.
    const detail = count + " cookies, sapisid:" +
      (hasSapisid ? "yes" : "no") +
      ", xsrf:" + (xsrfToken ? "yes" : "no") +
      ", bl:" + (geminiBl ? "yes" : "no") +
      ", sid:" + (geminiSid ? "yes" : "no") +
      ", authuser:" + (authUser === "" ? "?" : authUser) +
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
  // Dedupe by name: getAll returns the same cookie for several
  // domains/paths (e.g. cf_clearance on .claude.ai and claude.ai);
  // sending duplicates makes Cloudflare validate the wrong one.
  // Prefer the registrable-domain cookie, then the longest path.
  const byName = new Map();
  for (const c of cookies) {
    const score = (c.domain.startsWith(".") ? 2 : 0) + (c.path || "/").length / 100;
    if (!byName.has(c.name) || score > byName.get(c.name).score)
      byName.set(c.name, { c, score });
  }
  const unique = [...byName.values()].map((x) => x.c)
    .sort((a, b) => a.name.localeCompare(b.name));
  const cookie = unique.map((c) => c.name + "=" + c.value).join("; ");
  const device = cookies.find((c) => c.name === "Oai-Device-Id");
  try {
    const base = normalizeBase(s.projectUrl);
    const r = await postJson(base, "/api/chatgptweb/cookie-sync", {
      password: s.password, cookie,
      ...accountField(s),
      deviceId: device ? device.value : "",
      language: (typeof navigator !== "undefined" && navigator.language) || "en-US",
    });
    await recordStatus("lastChatGpt", r.ok
      ? "ok (" + reason + ", " + unique.length + " cookies" +
        (byName.has("cf_clearance") ? ", cf_clearance yes" : ", cf_clearance NO") + ")"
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
  const byName = new Map();
  for (const c of cookies) {
    const score = (c.domain.startsWith(".") ? 2 : 0) + (c.path || "/").length / 100;
    if (!byName.has(c.name) || score > byName.get(c.name).score)
      byName.set(c.name, { c, score });
  }
  const unique = [...byName.values()].map((x) => x.c)
    .sort((a, b) => a.name.localeCompare(b.name));
  const cookie = unique.map((c) => c.name + "=" + c.value).join("; ");
  try {
    const base = normalizeBase(s.projectUrl);
    const r = await postJson(base, "/api/claudeweb/cookie-sync", {
      password: s.password, cookie,
      ...accountField(s),
      timezone: (typeof Intl !== "undefined" &&
        Intl.DateTimeFormat().resolvedOptions().timeZone) || "",
      // cf_clearance is bound to the browser UA: the sidecar must
      // present this exact UA or Cloudflare rejects it with 403.
      userAgent: (typeof navigator !== "undefined" && navigator.userAgent) || "",
    });
    await recordStatus("lastClaude", r.ok
      ? "ok (" + reason + ", " + unique.length + " cookies" +
        (byName.has("cf_clearance") ? ", cf_clearance yes" : ", cf_clearance NO - open claude.ai and reload extension") + ", UA synced)"
      : syncFailure(r));
  } catch (e) {
    await recordStatus("lastClaude",
      "fail: " + (e && e.message ? e.message : e));
  }
}


// --- Grok Web (grok.com) ---
// Only whitelisted cookie names are ever sent; everything else the
// browser holds for grok.com stays in the browser.
const GROK_COOKIE_WHITELIST = ["sso", "sso-rw", "x-userid",
  "cf_clearance", "__cf_bm", "grok_device_id", "_cfuvid"];

// Pure (unit-testable): filter raw chrome.cookies entries to the
// whitelist, in whitelist order. Names/counts only for status —
// callers must never log the header value itself.
function buildGrokCookieHeader(cookies) {
  const byName = new Map();
  for (const c of cookies || []) {
    if (c && GROK_COOKIE_WHITELIST.includes(c.name) && c.value &&
        !byName.has(c.name)) {
      byName.set(c.name, c.value);
    }
  }
  const names = GROK_COOKIE_WHITELIST.filter((n) => byName.has(n));
  return {
    header: names.map((n) => n + "=" + byName.get(n)).join("; "),
    count: names.length,
    names,
  };
}

async function syncGrokNow(reason, force) {
  const s = await getSettings();
  if (!canSync(s, force)) {
    if (force) await recordStatus("lastGrok",
      "fail: gateway URL/password not set (save sync settings first)");
    return;
  }
  const cookies = await chrome.cookies.getAll({ domain: "grok.com" });
  const { header: cookie, count } = buildGrokCookieHeader(cookies);
  if (!cookie) {
    if (force) await recordStatus("lastGrok",
      "fail: no grok.com cookie (log in at grok.com first)");
    return;
  }
  try {
    const base = normalizeBase(s.projectUrl);
    const r = await postJson(base, "/api/grokweb/cookie-sync", {
      password: s.password,
      cookie,
      ...accountField(s),
    });
    await recordStatus("lastGrok", r.ok
      ? "ok (" + reason + ", " + count + " cookies)"
      : syncFailure(r));
  } catch (e) {
    await recordStatus("lastGrok",
      "fail: " + (e && e.message ? e.message : e));
  }
}

async function syncAll(reason) {
  await syncNow(reason, false);
  await syncGeminiNow(reason, false);
  await syncChatGptNow(reason, false);
  await syncClaudeNow(reason, false);
  await syncGrokNow(reason, false);
}

// Guarded so the pure Gemini helpers above can be unit-tested
// under Node (no chrome global there).
if (typeof chrome !== "undefined" && chrome.cookies) {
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
    } else if (domain === "grok.com" || domain.endsWith(".grok.com")) {
      clearTimeout(grokTimer);
      grokTimer = setTimeout(() => syncGrokNow("cookie change", false), 5000);
    } else if (domain === "google.com" || domain === "gemini.google.com") {
      // Only .google.com / gemini.google.com cookies are synced for
      // Gemini; mail/accounts/etc. subdomain changes are irrelevant.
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
    if (msg && msg.type === "syncGrokNow") {
      syncGrokNow("manual", true).then(() => sendResponse({ done: true }));
      return true;
    }
    if (msg && msg.type === "syncGeminiNow") {
      syncGeminiNow("manual", true).then(() => sendResponse({ done: true }));
      return true;
    }
  });
}

if (typeof module !== "undefined" && module.exports) {
  module.exports = {
    buildGoogleCookieHeader,
    buildGrokCookieHeader,
    accountField,
    isGeminiCookie,
    authUserFromUrl,
    extractGeminiTokens,
  };
}
