'use strict';
const fs = require('fs');
const path = require('path');
const { usagePath, gatewayHome } = require('./config');
const { nowIso } = require('./util');

const MAX_ENTRIES = 500;
const MAX_LOGS = 500;

class UsageStore {
  constructor() {
    this.entries = [];
    this.logs = [];
    this.load();
  }
  load() {
    try {
      const raw = JSON.parse(fs.readFileSync(usagePath(), 'utf8'));
      if (Array.isArray(raw.entries)) this.entries = raw.entries.slice(-MAX_ENTRIES);
    } catch { this.entries = []; }
  }
  persist() {
    try {
      fs.mkdirSync(gatewayHome(), { recursive: true });
      const file = usagePath();
      const tmp = `${file}.tmp-${process.pid}`;
      fs.writeFileSync(tmp, JSON.stringify({ entries: this.entries }, null, 2) + '\n');
      fs.renameSync(tmp, file);
    } catch { /* usage persistence is best-effort */ }
  }
  record(entry) {
    const e = { ts: nowIso(), ...entry };
    this.entries.push(e);
    if (this.entries.length > MAX_ENTRIES) this.entries = this.entries.slice(-MAX_ENTRIES);
    this.persist();
    this.log(
      e.status >= 400 ? 'error' : 'info',
      `${e.clientFormat || '-'} ${e.provider || '-'}/${e.model || '-'} -> ${e.status} in ${e.latencyMs}ms` +
        (e.error ? ` (${e.error})` : ''),
      {
        model: e.displayModel || e.model || null, provider: e.provider || null,
        status: e.status, latencyMs: e.latencyMs, method: 'POST',
        path: e.clientFormat === 'anthropic' ? '/v1/messages'
          : e.clientFormat === 'responses' ? '/v1/responses' : '/v1/chat/completions',
        promptTokens: e.promptTokens, completionTokens: e.completionTokens, totalTokens: e.totalTokens,
      },
    );
    return e;
  }
  log(level, message, meta = {}) {
    const ts = nowIso();
    this.logs.push({ ts, time: ts, level, message, status: 200, ...meta });
    if (this.logs.length > MAX_LOGS) this.logs = this.logs.slice(-MAX_LOGS);
  }
  summary() {
    const totals = {
      requests: this.entries.length, errors: 0,
      promptTokens: 0, completionTokens: 0, totalTokens: 0, avgLatencyMs: 0,
    };
    const byProvider = {}; const byModel = {}; const byDay = {};
    let latency = 0;
    for (const e of this.entries) {
      if (e.status >= 400) totals.errors++;
      totals.promptTokens += e.promptTokens || 0;
      totals.completionTokens += e.completionTokens || 0;
      totals.totalTokens += e.totalTokens || 0;
      latency += e.latencyMs || 0;
      const pk = e.provider || 'unknown';
      byProvider[pk] = byProvider[pk] || { requests: 0, errors: 0, totalTokens: 0 };
      byProvider[pk].requests++; byProvider[pk].totalTokens += e.totalTokens || 0;
      if (e.status >= 400) byProvider[pk].errors++;
      const mk = e.displayModel || `${pk}/${e.model || ''}`;
      byModel[mk] = byModel[mk] || { requests: 0, errors: 0, totalTokens: 0 };
      byModel[mk].requests++; byModel[mk].totalTokens += e.totalTokens || 0;
      if (e.status >= 400) byModel[mk].errors++;
      const day = (e.ts || '').slice(0, 10);
      if (day) {
        byDay[day] = byDay[day] || { date: day, requests: 0, totalTokens: 0 };
        byDay[day].requests++; byDay[day].totalTokens += e.totalTokens || 0;
      }
    }
    totals.avgLatencyMs = this.entries.length ? Math.round(latency / this.entries.length) : 0;
    return {
      totals, byProvider, byModel,
      // top-level aliases for dashboard convenience
      requests: totals.requests, errors: totals.errors,
      promptTokens: totals.promptTokens, completionTokens: totals.completionTokens,
      totalTokens: totals.totalTokens, avgLatencyMs: totals.avgLatencyMs,
      series: Object.values(byDay).sort((a, b) => a.date.localeCompare(b.date)),
      recent: [...this.entries].reverse().slice(0, 100),
      entries: [...this.entries].reverse(),
    };
  }
}

module.exports = { UsageStore, MAX_ENTRIES };
