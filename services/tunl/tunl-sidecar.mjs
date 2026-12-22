#!/usr/bin/env node
// Built-in tunl tunnel sidecar for Urmate Local Gateway.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Managed by the Rust gateway (crates/gateway/src/tunl.rs) — users never
// run this by hand. The gateway materializes this script plus the
// vendored @urmatetech/tunl-sdk node_modules into
// ~/.urmate-gateway/tunl/sidecar/ (desktop builds bundle both the SDK
// and a Node.js runtime; CLI builds fall back to `npm install` there on
// first start), then spawns:
//
//   node tunl-sidecar.mjs
//   env: TUNL_PORT=<gateway port> TUNL_SUBDOMAIN=<slug>
//        TUNNEL_TOKEN=<token>            (env only; never argv, never logged)
//        TUNL_CWD=<absolute private config dir>  (SDK .env.local lands here)
//
// Verified @urmatetech/tunl-sdk@0.1.0 API (npm view + package README):
//   import { startTunnel } from "@urmatetech/tunl-sdk";
//   const handle = await startTunnel({ port, subdomain, name, cwd,
//                                      localHost, log });
//   handle.publicUrl  // "https://<slug>.tunl.cloud" (may be null)
//   handle.tunnelId
//   handle.stop()
// There is NO `token` option: the SDK resolves the token from
// process.env.TUNNEL_TOKEN, then TUNNEL_TOKEN in <cwd>/.env.local, then
// the tunl CLI config, and otherwise starts an interactive device-code
// login. The gateway always supplies TUNNEL_TOKEN so this sidecar stays
// fully non-interactive.
//
// Protocol with the gateway: one JSON object per line on stdout —
//   {"event":"ready","publicUrl":"https://…","tunnelId":"…"}
//   {"event":"log","message":"…"}
//   {"event":"error","message":"…"}
//   {"event":"stopped"}
// Errors are ALSO written synchronously to stderr: stdout writes to a
// pipe are asynchronous in Node and `process.exit()` can truncate a
// pending write (notably on Windows), which used to leave the gateway
// with nothing but "sidecar exited (exit code: 1)".
// Exit codes: 0 clean stop, 1 generic failure, 2 bad config/no token,
// 3 token rejected by the edge (gateway must not auto-retry).
// The gateway stops the sidecar by writing "stop" to stdin (SIGTERM /
// SIGINT work too); the sidecar then calls handle.stop() and exits 0.

import { chmod, mkdir } from "node:fs/promises";
import { mkdirSync, writeSync } from "node:fs";
import { join } from "node:path";

const port = Number.parseInt(process.env.TUNL_PORT || "20200", 10);
const subdomain = (process.env.TUNL_SUBDOMAIN || "").trim() || undefined;
const cwd = process.env.TUNL_CWD || process.cwd();
const token = process.env.TUNNEL_TOKEN || "";

function redact(text) {
  let out = String(text ?? "");
  if (token) out = out.split(token).join("[redacted]");
  // Defensive: never let a token-shaped value reach the gateway log.
  return out.replace(/TUNNEL_TOKEN=\S+/g, "TUNNEL_TOKEN=[redacted]");
}

function emit(event, fields = {}) {
  // Synchronous write: protocol lines are tiny and must survive an
  // immediate process.exit() (async pipe writes get truncated).
  try {
    writeSync(1, JSON.stringify({ event, ...fields }) + "\n");
  } catch {
    /* stdout closed; stderr copy below still carries errors */
  }
}

function fail(message, code = 1) {
  const clean = redact(message);
  emit("error", { message: clean });
  try {
    writeSync(2, `tunl-sidecar: ${clean}\n`);
  } catch {
    /* nothing else we can do */
  }
  process.exit(code);
}

if (!Number.isInteger(port) || port < 1 || port > 65535) {
  fail(`Invalid TUNL_PORT: ${process.env.TUNL_PORT}`, 2);
}
if (!token && process.env.TUNL_ALLOW_CLI_LOGIN !== "1") {
  // Refuse rather than fall into the SDK's interactive device-code login:
  // this process has no terminal and the gateway cannot show the code.
  fail(
    "No tunl token available. Paste a token on the dashboard Remote Link " +
      "page or set TUNNEL_TOKEN in the gateway environment.",
    2,
  );
}

// The SDK writes <cwd>/.env.local with writeFileSync and does not
// create the directory: a missing/relative TUNL_CWD used to kill the
// sidecar with ENOENT (exit code 1) after the tunnel was created.
try {
  mkdirSync(cwd, { recursive: true });
} catch (err) {
  fail(`Cannot create tunl config directory ${cwd}: ${err?.message || err}`);
}

let handle = null;
let stopping = false;

async function shutdown(code = 0) {
  if (stopping) return;
  stopping = true;
  try {
    handle?.stop();
  } catch {
    /* tunnel already gone */
  }
  emit("stopped");
  // Give the SDK a moment to close its socket before exiting.
  setTimeout(() => process.exit(code), 150).unref();
  process.exitCode = code;
}

process.on("SIGTERM", () => void shutdown(0));
process.on("SIGINT", () => void shutdown(0));
process.on("uncaughtException", (err) => fail(err?.stack || err?.message || err));
process.on("unhandledRejection", (err) => fail(err?.stack || err?.message || err));
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => {
  if (String(chunk).split(/\r?\n/).some((line) => line.trim() === "stop")) {
    void shutdown(0);
  }
});
process.stdin.on("end", () => void shutdown(0));

try {
  const { startTunnel } = await import("@urmatetech/tunl-sdk");
  handle = await startTunnel({
    port,
    subdomain,
    name: "Urmate Local Gateway",
    cwd,
    localHost: "127.0.0.1",
    log: (line) => {
      const clean = redact(line);
      // The SDK reports "ready" even when the edge rejects the token,
      // then loops this line forever — the public URL looks live but
      // serves nothing. Surface it as a hard, non-retryable error.
      if (/unauthorized/i.test(clean) && /token/i.test(clean)) {
        try {
          handle?.stop();
        } catch {
          /* ignore */
        }
        fail(
          "The tunl token was rejected by the edge (Unauthorized: invalid " +
            "or missing Tunnel token). Paste a valid token from urmate.tech " +
            "→ Tunnel → API Tokens, then start the tunnel again.",
          3,
        );
      }
      emit("log", { message: clean });
    },
  });
  // The SDK may persist the token to <cwd>/.env.local; keep it owner-only.
  await mkdir(cwd, { recursive: true }).catch(() => {});
  await chmod(join(cwd, ".env.local"), 0o600).catch(() => {});
  const publicUrl =
    handle.publicUrl ||
    (subdomain ? `https://${subdomain}.tunl.cloud` : null);
  emit("ready", { publicUrl, tunnelId: handle.tunnelId ?? null });
  // Stay alive until the gateway stops us (stdin/SIGTERM). The SDK keeps
  // its own socket open; this interval just guarantees the event loop
  // does not drain if the SDK ever lets go.
  setInterval(() => {}, 60_000);
} catch (err) {
  fail(err?.message || err, 1);
}
