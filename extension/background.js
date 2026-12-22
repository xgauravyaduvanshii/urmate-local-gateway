"use strict";
// Urmate MuseAI Cookie Sync — background worker.
// When the muse.ai cookie changes, send it to your Urmate Local Gateway
// (POST /api/museai/cookie-sync) — only if auto-sync is ON and the gateway
// URL + sync password are set. The cookie goes nowhere else.
let timer = null;

async function readCookieHeader() {
  const cookies = await chrome.cookies.getAll({ domain: "muse.ai" });
  if (!cookies.length) return "";
  cookies.sort((a, b) =>
    (a.path === "/" ? 0 : 1) - (b.path === "/" ? 0 : 1) ||
    a.name.localeCompare(b.name));
  return cookies.map((c) => c.name + "=" + c.value).join("; ");
}

async function syncNow(reason) {
  const s = await chrome.storage.local.get(
    ["projectUrl", "password", "autoSync"]);
  if (!s.autoSync || !s.projectUrl || !s.password) return;
  const cookie = await readCookieHeader();
  if (!cookie) return;
  try {
    const base = s.projectUrl.replace(/\/$/, "");
    let r = await fetch(base + "/api/museai/cookie-sync", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ password: s.password, cookie }),
    });
    if (r.status === 404) {
      r = await fetch(base + "/local/cookie-sync", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ password: s.password, cookie }),
      });
    }
    const d = await r.json().catch(() => ({}));
    await chrome.storage.local.set({
      lastSync: new Date().toLocaleString(),
      lastSyncResult: d.ok ? "ok (" + reason + ")" :
        "fail: " + ((d.error && d.error.message) || d.error || r.status),
    });
  } catch (e) {
    await chrome.storage.local.set({
      lastSync: new Date().toLocaleString(),
      lastSyncResult: "fail: " + (e && e.message ? e.message : e),
    });
  }
}

chrome.cookies.onChanged.addListener((info) => {
  const domain = (info.cookie && info.cookie.domain) || "";
  if (!domain.endsWith("muse.ai")) return;
  clearTimeout(timer);
  timer = setTimeout(() => syncNow("cookie change"), 3000);
});

chrome.runtime.onStartup.addListener(() => syncNow("browser start"));
chrome.runtime.onInstalled.addListener(() => syncNow("install"));
chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (msg && msg.type === "syncNow") {
    syncNow("manual").then(() => sendResponse({ done: true }));
    return true;
  }
});
