#!/usr/bin/env node
// Built-in tunl tunnel sidecar for Urmate Local Gateway.
// MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Managed by the Rust gateway (crates/gateway/src/tunl.rs) — users never
// run this by hand. The gateway materializes this script plus package.json
// into ~/.urmate-gateway/tunl/sidecar/, runs `npm install` there on first
// start, then spawns:
//
//   node tunl-sidecar.mjs
//   env: TUNL_PORT=<gateway port> TUNL_SUBDOMAIN=<slug>
//        TUNNEL_TOKEN=<token>            (env only; never argv, never logged)
//        TUNL_CWD=<private config dir>   (SDK .env.local lands here, 0600)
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
// The gateway stops the sidecar by writing "stop" to stdin (SIGTERM /
// SIGINT work too); the sidecar then calls handle.stop() and exits 0.

import { chmod } from "node:fs/promises";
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
  process.stdout.write(JSON.stringify({ event, ...fields }) + "\n");
}

if (!Number.isInteger(port) || port < 1 || port > 65535) {
  emit("error", { message: `Invalid TUNL_PORT: ${process.env.TUNL_PORT}` });
  process.exit(2);
}
if (!token) {
  // Refuse rather than fall into the SDK's interactive device-code login:
  // this process has no terminal and the gateway cannot show the code.
  emit("error", {
    message:
      "No tunl token available. Paste a token on the dashboard Remote Link " +
      "page or set TUNNEL_TOKEN in the gateway environment.",
  });
  process.exit(2);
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
    log: (line) => emit("log", { message: redact(line) }),
  });
  // The SDK may persist the token to <cwd>/.env.local; keep it owner-only.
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
  emit("error", { message: redact(err?.message || err) });
  process.exit(1);
}
