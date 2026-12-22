"use strict";

let cookieHeader = "";

const statusEl = document.getElementById("status");
const resultEl = document.getElementById("result");
const metaEl = document.getElementById("meta");
const previewEl = document.getElementById("preview");

function setStatus(text, kind) {
  statusEl.textContent = text;
  statusEl.className = "status" + (kind ? " " + kind : "");
}

const emptyEl = document.getElementById("emptyState");
const countEl = document.getElementById("cookieCount");
let onMuseAi = false;
function showEmpty(show) {
  // Ghost card only when the active tab is NOT muse.ai.
  if (emptyEl) emptyEl.hidden = onMuseAi || !show;
}
async function checkActiveTab() {
  try {
    const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
    const url = (tabs[0] && tabs[0].url) || "";
    onMuseAi = /^https:\/\/(www\.)?muse\.ai(\/|$)/.test(url);
  } catch (e) { onMuseAi = false; }
  showEmpty(!onMuseAi);
}
checkActiveTab();

document.getElementById("openBtn").addEventListener("click", async () => {
  const tabs = await chrome.tabs.query({ url: "https://muse.ai/*" });
  if (tabs.length && tabs[0].id != null) {
    await chrome.tabs.update(tabs[0].id, { active: true });
    if (tabs[0].windowId != null) {
      await chrome.windows.update(tabs[0].windowId, { focused: true });
    }
  } else {
    await chrome.tabs.create({ url: "https://muse.ai/" });
  }
  window.close();
});

document.getElementById("getBtn").addEventListener("click", async () => {
  setStatus("Looking for your cookie...");
  resultEl.hidden = true;
  cookieHeader = "";
  try {
    const cookies = await chrome.cookies.getAll({ domain: "muse.ai" });
    if (!cookies.length) {
      showEmpty(true);
      if (countEl) countEl.textContent = "Cookies: 0 found";
      setStatus("No cookie found. Open muse.ai and log in first, then try again.", "err");
      return;
    }
    // Path "/" first, then by name — keeps the header stable.
    cookies.sort((a, b) =>
      (a.path === "/" ? 0 : 1) - (b.path === "/" ? 0 : 1) ||
      a.name.localeCompare(b.name));
    cookieHeader = cookies.map((c) => c.name + "=" + c.value).join("; ");
    const names = cookies.map((c) => c.name).join(", ");
    metaEl.textContent = cookies.length + " cookies found: " + names;
    previewEl.textContent =
      cookieHeader.slice(0, 60) + "..." + cookieHeader.slice(-20) +
      "  (total " + cookieHeader.length + " chars, the full cookie will be copied)";
    resultEl.hidden = false;
    showEmpty(false);
    if (countEl) countEl.textContent = "Cookies: " + cookies.length + " found";
    setStatus("Found it! Copy it below.", "ok");
  } catch (e) {
    setStatus("Error: " + (e && e.message ? e.message : e), "err");
  }
});

async function copyText(text, label) {
  if (!cookieHeader) {
    setStatus("Click 'Get cookie' first.", "err");
    return;
  }
  try {
    await navigator.clipboard.writeText(text);
    setStatus(label + " copied ✅ Now paste it into config.json.", "ok");
  } catch (e) {
    setStatus("Copy failed: " + (e && e.message ? e.message : e), "err");
  }
}

document.getElementById("copyBtn").addEventListener("click", () =>
  copyText(cookieHeader, "Cookie"));

document.getElementById("copyConfigBtn").addEventListener("click", () =>
  copyText(JSON.stringify({ cookie: cookieHeader }, null, 2), "config.json"));

// --- Auto sync settings ---
const syncStatusEl = document.getElementById("syncStatus");
const geminiSyncStatusEl = document.getElementById("geminiSyncStatus");
const claudeSyncStatusEl = document.getElementById("claudeSyncStatus");
const chatgptSyncStatusEl = document.getElementById("chatgptSyncStatus");
const grokSyncStatusEl = document.getElementById("grokSyncStatus");
async function loadSyncSettings() {
  const s = await chrome.storage.local.get(
    ["projectUrl", "password", "autoSync", "lastSync", "lastSyncResult",
     "lastGeminiSync", "lastGeminiSyncResult",
     "lastClaudeSync", "lastClaudeSyncResult",
     "lastChatGptSync", "lastChatGptSyncResult",
     "lastGrokSync", "lastGrokSyncResult", "accountLabel", "tunlToken"]);
  document.getElementById("projectUrl").value = s.projectUrl || "http://127.0.0.1:20200";
  document.getElementById("syncPassword").value = s.password || "";
  document.getElementById("autoSync").checked = !!s.autoSync;
  document.getElementById("accountLabel").value = s.accountLabel || "";
  if (s.tunlToken) document.getElementById("tunlToken").value = s.tunlToken;
  syncStatusEl.textContent = s.lastSync ?
    "Last sync: " + s.lastSync + " - " + (s.lastSyncResult || "") : "";
  geminiSyncStatusEl.textContent = s.lastGeminiSync ?
    "Last Gemini sync: " + s.lastGeminiSync + " - " +
      (s.lastGeminiSyncResult || "") : "";
  claudeSyncStatusEl.textContent = s.lastClaudeSync ?
    "Last Claude sync: " + s.lastClaudeSync + " - " +
      (s.lastClaudeSyncResult || "") : "";
  chatgptSyncStatusEl.textContent = s.lastChatGptSync ?
    "Last ChatGPT sync: " + s.lastChatGptSync + " - " +
      (s.lastChatGptSyncResult || "") : "";
  grokSyncStatusEl.textContent = s.lastGrokSync ?
    "Last Grok sync: " + s.lastGrokSync + " - " +
      (s.lastGrokSyncResult || "") : "";
}
const badgeEl = document.getElementById("syncBadge");
const geminiBadgeEl = document.getElementById("geminiBadge");
const claudeBadgeEl = document.getElementById("claudeBadge");
const chatgptBadgeEl = document.getElementById("chatgptBadge");
const grokBadgeEl = document.getElementById("grokBadge");
function refreshBadge() {
  const on = document.getElementById("autoSync").checked;
  for (const el of [badgeEl, geminiBadgeEl, claudeBadgeEl, chatgptBadgeEl, grokBadgeEl]) {
    el.textContent = on ? "● ON" : "● OFF";
    el.className = "badge " + (on ? "on" : "off");
  }
}
document.getElementById("autoSync").addEventListener("change", refreshBadge);
document.getElementById("eyeBtn").addEventListener("click", () => {
  const pw = document.getElementById("syncPassword");
  pw.type = pw.type === "password" ? "text" : "password";
});
loadSyncSettings().then(refreshBadge);

document.getElementById("saveSyncBtn").addEventListener("click", async () => {
  const projectUrl = document.getElementById("projectUrl").value.trim()
    .replace(/\/$/, "");
  const password = document.getElementById("syncPassword").value;
  const autoSync = document.getElementById("autoSync").checked;
  const accountLabel = document.getElementById("accountLabel").value.trim();
  if (!projectUrl || !password) {
    syncStatusEl.textContent = "Both gateway URL and password are required.";
    return;
  }
  try {
    const origin = new URL(projectUrl).origin + "/*";
    await chrome.permissions.request({ origins: [origin] });
  } catch (e) { /* tunl.cloud is already allowed */ }
  await chrome.storage.local.set(
    { projectUrl, password, autoSync, accountLabel });
  refreshBadge();
  syncStatusEl.textContent = "Saved. Auto-sync is " +
    (autoSync ? "ON." : "OFF.");
});

document.getElementById("syncNowBtn").addEventListener("click", async () => {
  syncStatusEl.textContent = "Syncing...";
  await chrome.runtime.sendMessage({ type: "syncNow" });
  await loadSyncSettings();
  refreshBadge();
});

// --- Gemini Web sync (same gateway URL + password + auto-sync toggle) ---
// Cookie values/names are never shown — masked count only.
async function refreshGeminiCount() {
  const el = document.getElementById("geminiCookieCount");
  try {
    const lists = await Promise.all([
      chrome.cookies.getAll({ domain: "gemini.google.com" }),
      chrome.cookies.getAll({ domain: "google.com" }),
    ]);
    // Count only what sync actually sends: .google.com +
    // gemini.google.com cookies on a matching path (the domain query
    // also returns mail/accounts/etc. host cookies, which are dropped).
    const names = new Set();
    for (const c of lists.flat()) {
      const domain = String(c.domain || "").replace(/^\./, "").toLowerCase();
      const path = c.path || "/";
      if (!c.name || !c.value) continue;
      if (domain !== "google.com" && domain !== "gemini.google.com") {
        continue;
      }
      if (!(path === "/" || "/app".startsWith(path) ||
            "/_/BardChatUi/".startsWith(path))) continue;
      names.add(c.name);
    }
    el.textContent = "Google cookies: " + names.size + " found";
  } catch (e) {
    el.textContent = "";
  }
}
refreshGeminiCount();

document.getElementById("openGeminiBtn").addEventListener("click", async () => {
  const tabs = await chrome.tabs.query({ url: "https://gemini.google.com/*" });
  if (tabs.length && tabs[0].id != null) {
    await chrome.tabs.update(tabs[0].id, { active: true });
    if (tabs[0].windowId != null) {
      await chrome.windows.update(tabs[0].windowId, { focused: true });
    }
  } else {
    await chrome.tabs.create({ url: "https://gemini.google.com/" });
  }
  window.close();
});

document.getElementById("syncGeminiBtn").addEventListener("click", async () => {
  geminiSyncStatusEl.textContent = "Syncing Gemini...";
  await chrome.runtime.sendMessage({ type: "syncGeminiNow" });
  await loadSyncSettings();
  refreshBadge();
  refreshGeminiCount();
});

// --- Claude Web sync (same gateway URL + password + auto-sync toggle) ---
// Cookie values/names are never shown — masked count only.
async function refreshClaudeCount() {
  const el = document.getElementById("claudeCookieCount");
  try {
    const cookies = await chrome.cookies.getAll({ domain: "claude.ai" });
    el.textContent = "Claude cookies: " + cookies.length + " found";
  } catch (e) {
    el.textContent = "";
  }
}
refreshClaudeCount();

document.getElementById("openClaudeBtn").addEventListener("click", async () => {
  const tabs = await chrome.tabs.query({ url: "https://claude.ai/*" });
  if (tabs.length && tabs[0].id != null) {
    await chrome.tabs.update(tabs[0].id, { active: true });
    if (tabs[0].windowId != null) {
      await chrome.windows.update(tabs[0].windowId, { focused: true });
    }
  } else {
    await chrome.tabs.create({ url: "https://claude.ai/" });
  }
  window.close();
});

document.getElementById("syncClaudeBtn").addEventListener("click", async () => {
  claudeSyncStatusEl.textContent = "Syncing Claude...";
  await chrome.runtime.sendMessage({ type: "syncClaudeNow" });
  await loadSyncSettings();
  refreshBadge();
  refreshClaudeCount();
});

// --- ChatGPT Web sync (same gateway URL + password + auto-sync toggle) ---
// Cookie values/names are never shown — masked count only.
async function refreshChatGptCount() {
  const el = document.getElementById("chatgptCookieCount");
  try {
    const cookies = await chrome.cookies.getAll({ domain: "chatgpt.com" });
    el.textContent = "ChatGPT cookies: " + cookies.length + " found";
  } catch (e) {
    el.textContent = "";
  }
}
refreshChatGptCount();

document.getElementById("openChatGptBtn").addEventListener("click", async () => {
  const tabs = await chrome.tabs.query({ url: "https://chatgpt.com/*" });
  if (tabs.length && tabs[0].id != null) {
    await chrome.tabs.update(tabs[0].id, { active: true });
    if (tabs[0].windowId != null) {
      await chrome.windows.update(tabs[0].windowId, { focused: true });
    }
  } else {
    await chrome.tabs.create({ url: "https://chatgpt.com/" });
  }
  window.close();
});

document.getElementById("syncChatGptBtn").addEventListener("click", async () => {
  chatgptSyncStatusEl.textContent = "Syncing ChatGPT...";
  await chrome.runtime.sendMessage({ type: "syncChatGptNow" });
  await loadSyncSettings();
  refreshBadge();
  refreshChatGptCount();
});


// --- Grok Web sync (same gateway URL + password + auto-sync toggle) ---
// Cookie values/names are never shown — masked count only.
async function refreshGrokCount() {
  const el = document.getElementById("grokCookieCount");
  try {
    const cookies = await chrome.cookies.getAll({ domain: "grok.com" });
    const whitelist = ["sso", "sso-rw", "x-userid", "cf_clearance",
      "__cf_bm", "grok_device_id", "_cfuvid"];
    const count = new Set(cookies.map((c) => c.name)
      .filter((n) => whitelist.includes(n))).size;
    el.textContent = "Grok cookies: " + count + " found";
  } catch (e) {
    el.textContent = "";
  }
}
refreshGrokCount();

document.getElementById("openGrokBtn").addEventListener("click", async () => {
  const tabs = await chrome.tabs.query({ url: "https://grok.com/*" });
  if (tabs.length && tabs[0].id != null) {
    await chrome.tabs.update(tabs[0].id, { active: true });
    if (tabs[0].windowId != null) {
      await chrome.windows.update(tabs[0].windowId, { focused: true });
    }
  } else {
    await chrome.tabs.create({ url: "https://grok.com/" });
  }
  window.close();
});

document.getElementById("syncGrokBtn").addEventListener("click", async () => {
  grokSyncStatusEl.textContent = "Syncing Grok...";
  await chrome.runtime.sendMessage({ type: "syncGrokNow" });
  await loadSyncSettings();
  refreshBadge();
  refreshGrokCount();
});

// --- Tunl login setup ---
document.getElementById("tunlTokenBtn").addEventListener("click", () => {
  chrome.tabs.create({
    url: "https://urmate.tech/dashboard/tunnel/settings/api-tokens" });
});
document.getElementById("saveTokenBtn").addEventListener("click", async () => {
  const token = document.getElementById("tunlToken").value.trim();
  const el = document.getElementById("tunlStatus");
  if (!token) { el.textContent = "Token is empty."; return; }
  await chrome.storage.local.set({ tunlToken: token });
  try {
    await navigator.clipboard.writeText(token);
    el.textContent = "Token saved + copied. In your project run " +
      "TUNNEL_TOKEN=" + "<token>" + " node tunl-sdk.mjs to get a " +
      "fresh tunl URL.";
  } catch (e) {
    el.textContent = "Token saved, copy failed: " + e.message;
  }
});

// --- Tunl section collapse ---
document.getElementById("tunlToggle").addEventListener("click", () => {
  const body = document.getElementById("tunlBody");
  const open = body.hidden;
  body.hidden = !open;
  document.getElementById("tunlToggle").setAttribute("aria-expanded", String(open));
  document.getElementById("tunlChevron").textContent = open ? "▾" : "▸";
});
