#!/usr/bin/env node
'use strict';
/**
 * ulg — Urmate Local Gateway CLI
 * Owner: Gaurav Kumar Yadav — urmate.tech
 * Commands: start | gui | init | status | help
 */
const { startServer } = require('../src/server');
const { initConfig, loadConfig, configPath } = require('../src/config');
const pkg = require('../package.json');

function parseFlags(args) {
  const flags = {};
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (a === '--port' || a === '-p') flags.port = Number(args[++i]);
    else if (a.startsWith('--port=')) flags.port = Number(a.slice(7));
    else if (a === '--host') flags.host = args[++i];
    else if (a.startsWith('--host=')) flags.host = a.slice(7);
    else if (a === '--force' || a === '-f') flags.force = true;
    else if (a === '--open') flags.open = true;
  }
  return flags;
}

function gatewayUrl(flags = {}) {
  const cfg = loadConfig();
  const host = flags.host || process.env.HOST || cfg.settings.host || '127.0.0.1';
  const port = Number(flags.port || process.env.PORT || cfg.settings.port || 10100);
  const display = host === '0.0.0.0' || host === '::' ? '127.0.0.1' : host;
  return { host, port, url: `http://${display}:${port}/` };
}

function printHelp() {
  console.log(`Urmate Local Gateway v${pkg.version} — by Gaurav Kumar Yadav (urmate.tech)`);
  console.log(`
Usage: ulg <command> [options]

Commands:
  start            Start the gateway + dashboard (default)
  gui              Print the dashboard URL (use --open to open it in a browser)
  init             Create ~/.urmate-gateway/config.json if it does not exist
  status           Show whether the gateway is running, plus config summary
  help             Show this help

Options:
  --port <n>       Port to listen on (default 10100, or $PORT)
  --host <addr>    Host to bind (default 127.0.0.1, or $HOST)
  --force          With init: overwrite an existing config
  --open           With gui: open the dashboard in your default browser

Environment:
  PORT, HOST               Listen address overrides
  URMATE_GATEWAY_HOME      Config directory (default ~/.urmate-gateway)

API endpoints (once running):
  POST /v1/chat/completions   OpenAI Chat Completions
  POST /v1/responses          OpenAI Responses
  POST /v1/messages           Anthropic Messages
  GET  /v1/models             Aggregated provider/model list
`);
}

async function main() {
  const [command = 'start', ...rest] = process.argv.slice(2);
  const flags = parseFlags(rest);

  if (command === 'help' || command === '--help' || command === '-h') return printHelp();
  if (command === '--version' || command === '-v' || command === 'version') {
    return console.log(pkg.version);
  }

  if (command === 'init') {
    const { path: file, created } = initConfig(!!flags.force);
    console.log(created
      ? `Created config: ${file}\nNext: run "ulg start", open the dashboard, and add a provider.`
      : `Config already exists: ${file} (use "ulg init --force" to reset it)`);
    return;
  }

  if (command === 'gui') {
    const { url } = gatewayUrl(flags);
    console.log(url);
    if (flags.open) {
      const { exec } = require('child_process');
      const opener = process.platform === 'darwin' ? 'open'
        : process.platform === 'win32' ? 'start' : 'xdg-open';
      exec(`${opener} ${url}`, () => { /* best effort */ });
    }
    return;
  }

  if (command === 'status') {
    const { url, port } = gatewayUrl(flags);
    const cfg = loadConfig();
    console.log(`Config    : ${configPath()}`);
    console.log(`Providers : ${cfg.providers.filter((p) => p.enabled).length} enabled / ${cfg.providers.length} total`);
    console.log(`Default   : ${cfg.defaultModel || '(none set)'}`);
    console.log(`Auth      : ${cfg.apiKeys.length ? `on (${cfg.apiKeys.length} gateway key(s))` : 'off (no gateway keys)'}`);
    try {
      const resp = await fetch(`http://127.0.0.1:${port}/healthz`, { signal: AbortSignal.timeout(2000) });
      const data = await resp.json();
      console.log(`Server    : running at ${url} (v${data.version}, uptime ${data.uptimeSeconds}s, ${data.models} models)`);
    } catch {
      console.log(`Server    : not running (start it with "ulg start", dashboard would be ${url})`);
    }
    return;
  }

  if (command === 'start') {
    const { server } = await startServer({ port: flags.port, host: flags.host });
    const shutdown = () => { console.log('\nShutting down…'); server.close(() => process.exit(0)); };
    process.on('SIGINT', shutdown);
    process.on('SIGTERM', shutdown);
    return;
  }

  console.error(`Unknown command: ${command}\n`);
  printHelp();
  process.exitCode = 1;
}

main().catch((e) => {
  if (e.code === 'EADDRINUSE') {
    console.error('Port already in use — is the gateway already running? Try "ulg status" or a different --port.');
  } else {
    console.error(e.message);
  }
  process.exitCode = 1;
});
