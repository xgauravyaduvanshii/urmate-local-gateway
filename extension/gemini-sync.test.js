"use strict";
// Offline unit tests for the Gemini sync helpers in background.js.
// Synthetic cookies only — no real session data. Run with:
//   node --test extension/gemini-sync.test.js
const test = require("node:test");
const assert = require("node:assert/strict");
const {
  buildGoogleCookieHeader,
  isGeminiCookie,
  authUserFromUrl,
  extractGeminiTokens,
} = require("./background.js");

const NOW = 1_700_000_000;
const cookie = (name, value, domain, path = "/", extra = {}) =>
  ({ name, value, domain, path, ...extra });

test("keeps .google.com auth cookies incl. SAPISID", () => {
  const result = buildGoogleCookieHeader([
    cookie("SAPISID", "sap", ".google.com"),
    cookie("__Secure-1PSID", "p1", ".google.com"),
    cookie("__Secure-1PAPISID", "pa1", ".google.com"),
    cookie("SID", "sid", ".google.com"),
    cookie("NID", "nid", ".google.com"),
  ], NOW);
  assert.equal(result.count, 5);
  assert.equal(result.hasSapisid, true);
  assert.equal(result.hasSecure1Psid, true);
  assert.match(result.header, /SAPISID=sap/);
});

test("drops other Google subdomain host cookies", () => {
  const result = buildGoogleCookieHeader([
    cookie("SAPISID", "sap", ".google.com"),
    cookie("GMAIL_AT", "gmail", "mail.google.com"),
    cookie("COMPASS", "mail", "mail.google.com"),
    cookie("LSID", "accounts", "accounts.google.com"),
    cookie("DRIVE_STREAM", "drive", "drive.google.com"),
  ], NOW);
  assert.deepEqual(result.names, ["SAPISID"]);
});

test("same-name subdomain cookie cannot shadow .google.com cookie", () => {
  // Regression: longest-domain-wins de-duplication let an
  // accounts.google.com cookie replace the real .google.com one.
  const result = buildGoogleCookieHeader([
    cookie("SID", "real", ".google.com"),
    cookie("SID", "shadow", "accounts.google.com"),
    cookie("SAPISID", "sap", ".google.com"),
  ], NOW);
  assert.match(result.header, /SID=real/);
  assert.doesNotMatch(result.header, /shadow/);
});

test("gemini host cookie beats .google.com, longer path wins", () => {
  const result = buildGoogleCookieHeader([
    cookie("EXAMPLE", "domain", ".google.com", "/"),
    cookie("EXAMPLE", "host", "gemini.google.com", "/"),
    cookie("PATHED", "root", ".google.com", "/"),
    cookie("PATHED", "app", ".google.com", "/app"),
  ], NOW);
  assert.match(result.header, /EXAMPLE=host/);
  assert.match(result.header, /PATHED=app/);
});

test("drops non-matching paths, expired and empty cookies", () => {
  const result = buildGoogleCookieHeader([
    cookie("SAPISID", "sap", ".google.com"),
    cookie("MAILONLY", "x", ".google.com", "/mail"),
    cookie("OLD", "x", ".google.com", "/",
      { expirationDate: NOW - 10 }),
    cookie("EMPTY", "", ".google.com"),
  ], NOW);
  assert.deepEqual(result.names, ["SAPISID"]);
  assert.equal(isGeminiCookie(
    cookie("A", "1", ".google.com", "/_/"), NOW), true);
});

test("authUserFromUrl derives the account index", () => {
  assert.equal(authUserFromUrl("https://gemini.google.com/u/1/app"), "1");
  assert.equal(authUserFromUrl("https://gemini.google.com/u/12/app/x"),
    "12");
  assert.equal(authUserFromUrl("https://gemini.google.com/app"), "");
  assert.equal(authUserFromUrl("https://gemini.google.com/app?authuser=2"),
    "2");
  assert.equal(authUserFromUrl(""), "");
});

test("extractGeminiTokens reads xsrf, bl and f.sid together", () => {
  global.window = {
    WIZ_global_data: { SNlM0e: "xsrf-1", cfb2h: "bl-1", FdrFJe: "sid-1" },
  };
  global.document = { documentElement: { innerHTML: "" } };
  try {
    assert.deepEqual(extractGeminiTokens(), {
      xsrfToken: "xsrf-1", geminiBl: "bl-1", geminiSid: "sid-1",
    });
    // HTML regex fallback when WIZ_global_data is absent.
    global.window = {};
    global.document = {
      documentElement: {
        innerHTML: '{"SNlM0e":"x2","cfb2h":"b2","FdrFJe":"s2"}',
      },
    };
    assert.deepEqual(extractGeminiTokens(), {
      xsrfToken: "x2", geminiBl: "b2", geminiSid: "s2",
    });
  } finally {
    delete global.window;
    delete global.document;
  }
});
