"use strict";
// Offline unit tests for the Grok sync + multi-account helpers in
// background.js. Synthetic cookies only — no real session data. Run:
//   node --test extension/grok-sync.test.js
const test = require("node:test");
const assert = require("node:assert/strict");
const { buildGrokCookieHeader, accountField } = require("./background.js");

const cookie = (name, value) => ({ name, value, domain: ".grok.com" });

test("keeps only whitelisted grok.com cookie names", () => {
  const result = buildGrokCookieHeader([
    cookie("sso", "a"), cookie("evil", "drop"), cookie("x-userid", "u1"),
    cookie("cf_clearance", "b"), cookie("session", "drop"),
    cookie("__cf_bm", "c"), cookie("grok_device_id", "d"),
    cookie("_cfuvid", "e"), cookie("sso-rw", "f"),
  ]);
  assert.equal(result.count, 7);
  assert.equal(result.header,
    "sso=a; sso-rw=f; x-userid=u1; cf_clearance=b; __cf_bm=c; " +
    "grok_device_id=d; _cfuvid=e");
  assert.ok(!result.header.includes("drop"));
});

test("empty and duplicate cookies are dropped", () => {
  const result = buildGrokCookieHeader([
    cookie("sso", ""), cookie("sso", "first"), cookie("sso", "second"),
  ]);
  assert.equal(result.header, "sso=first");
  assert.equal(buildGrokCookieHeader([]).header, "");
});

test("account label field is present only when set", () => {
  assert.deepEqual(accountField({ accountLabel: "Work" }),
    { accountLabel: "Work" });
  assert.deepEqual(accountField({ accountLabel: "  " }), {});
  assert.deepEqual(accountField({}), {});
});
