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
async function loadSyncSettings() {
  const s = await chrome.storage.local.get(
    ["projectUrl", "password", "autoSync", "lastSync", "lastSyncResult",
     "tunlToken"]);
  document.getElementById("projectUrl").value = s.projectUrl || "http://127.0.0.1:20200";
  document.getElementById("syncPassword").value = s.password || "";
  document.getElementById("autoSync").checked = !!s.autoSync;
  if (s.tunlToken) document.getElementById("tunlToken").value = s.tunlToken;
  syncStatusEl.textContent = s.lastSync ?
    "Last sync: " + s.lastSync + " - " + (s.lastSyncResult || "") : "";
}
const badgeEl = document.getElementById("syncBadge");
function refreshBadge() {
  const on = document.getElementById("autoSync").checked;
  badgeEl.textContent = on ? "● ON" : "● OFF";
  badgeEl.className = "badge " + (on ? "on" : "off");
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
  if (!projectUrl || !password) {
    syncStatusEl.textContent = "Both gateway URL and password are required.";
    return;
  }
  try {
    const origin = new URL(projectUrl).origin + "/*";
    await chrome.permissions.request({ origins: [origin] });
  } catch (e) { /* tunl.cloud is already allowed */ }
  await chrome.storage.local.set({ projectUrl, password, autoSync });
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
