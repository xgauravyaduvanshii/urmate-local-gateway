'use strict';
const crypto = require('crypto');

function uid(prefix = 'id') {
  return `${prefix}_${crypto.randomBytes(12).toString('hex')}`;
}
function slugify(s) {
  return String(s || '')
    .toLowerCase().trim()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 64) || uid('provider');
}
function maskKey(key) {
  if (!key) return '';
  const k = String(key);
  if (k.length <= 8) return '••••';
  return `${k.slice(0, 4)}••••${k.slice(-4)}`;
}
function isMaskedKey(v) {
  return typeof v === 'string' && (v.includes('••••') || v.includes('...') || v.includes('***'));
}
function estimateTokens(text) {
  if (!text) return 0;
  const s = typeof text === 'string' ? text : JSON.stringify(text);
  return Math.max(1, Math.ceil(s.length / 4));
}
function nowIso() { return new Date().toISOString(); }
function safeJsonParse(text, fallback = null) {
  try { return JSON.parse(text); } catch { return fallback; }
}
function trimSlash(u) { return String(u || '').replace(/\/+$/, ''); }
function timingSafeEqualStr(a, b) {
  const ba = Buffer.from(String(a)); const bb = Buffer.from(String(b));
  if (ba.length !== bb.length) return false;
  return crypto.timingSafeEqual(ba, bb);
}
module.exports = { uid, slugify, maskKey, isMaskedKey, estimateTokens, nowIso, safeJsonParse, trimSlash, timingSafeEqualStr };
