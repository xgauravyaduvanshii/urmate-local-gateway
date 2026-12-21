// Offline tests: mock fetch, no gateway required. Run: npm test
import test from "node:test";
import assert from "node:assert/strict";
import { GatewayClient, GatewayError, _parseSseChunk } from "../src/index.js";

function mockFetch(handler) {
  const calls = [];
  const fn = async (url, init = {}) => { calls.push({ url, init }); return handler(url, init); };
  fn.calls = calls; return fn;
}
const jsonRes = (body, status = 200) => new Response(JSON.stringify(body),
  { status, headers: { "Content-Type": "application/json", "x-request-id": "req-1" } });

test("defaults to 127.0.0.1:20200 and sends bearer key", async () => {
  const fetch = mockFetch(() => jsonRes({ data: [] }));
  const gw = new GatewayClient({ apiKey: "gw-test", fetch });
  await gw.models.list();
  assert.equal(fetch.calls[0].url, "http://127.0.0.1:20200/v1/models");
  assert.equal(fetch.calls[0].init.headers.Authorization, "Bearer gw-test");
});

test("chat.create posts OpenAI-shaped body; flat gw.chat() still works", async () => {
  const fetch = mockFetch(() => jsonRes({ choices: [{ message: { content: "hi" } }] }));
  const gw = new GatewayClient({ fetch });
  const body = { model: "openai/gpt-4o-mini", messages: [{ role: "user", content: "hi" }] };
  assert.equal((await gw.chat.create(body)).choices[0].message.content, "hi");
  await gw.chat(body);
  assert.equal(fetch.calls.length, 2);
  assert.deepEqual(JSON.parse(fetch.calls[0].init.body), body);
});

test("messages sends x-api-key + anthropic-version", async () => {
  const fetch = mockFetch(() => jsonRes({ content: [] }));
  const gw = new GatewayClient({ apiKey: "k", fetch });
  await gw.messages.create({ model: "anthropic/claude", max_tokens: 16, messages: [] });
  assert.equal(fetch.calls[0].init.headers["x-api-key"], "k");
  assert.ok(fetch.calls[0].init.headers["anthropic-version"]);
});

test("embeddings, images, responses hit the right paths", async () => {
  const fetch = mockFetch(() => jsonRes({ ok: true }));
  const gw = new GatewayClient({ fetch });
  await gw.embeddings.create({ model: "openai/text-embedding-3-small", input: "x" });
  await gw.images.generate({ model: "openai/gpt-image-1", prompt: "cat" });
  await gw.images.edit({ model: "openai/gpt-image-1", prompt: "dog", image: "data:..." });
  await gw.responses.create({ model: "openai/gpt-4o-mini", input: "hi" });
  assert.deepEqual(fetch.calls.map(c => new URL(c.url).pathname),
    ["/v1/embeddings", "/v1/images/generations", "/v1/images/edits", "/v1/responses"]);
});

test("management CRUD uses admin key and encodes ids", async () => {
  const fetch = mockFetch(() => jsonRes({ ok: true }));
  const gw = new GatewayClient({ apiKey: "data", adminKey: "admin", fetch });
  await gw.management.providers.create({ id: "openai", apiKey: "sk-x" });
  await gw.management.combos.update("fast lane", { targets: [] });
  await gw.management.keys.delete("key/1");
  await gw.management.usage({ days: 7 });
  await gw.management.logs({ limit: 50 });
  await gw.management.bridges.apply("codex");
  assert.equal(fetch.calls[0].init.headers.Authorization, "Bearer admin");
  assert.match(fetch.calls[1].url, /\/api\/combos\/fast%20lane$/);
  assert.equal(fetch.calls[2].init.method, "DELETE");
  assert.match(fetch.calls[3].url, /\/api\/usage\?days=7$/);
  assert.match(fetch.calls[5].url, /\/api\/bridges\/codex\/apply$/);
});

test("non-2xx becomes GatewayError with status/code/requestId", async () => {
  const fetch = mockFetch(() => jsonRes({ error: { message: "bad key", code: "invalid_api_key" } }, 401));
  const gw = new GatewayClient({ fetch });
  await assert.rejects(() => gw.models.list(), (e) =>
    e instanceof GatewayError && e.status === 401 && e.code === "invalid_api_key" && e.isAuth && e.requestId === "req-1");
});

test("network failure is a retryable GatewayError(status 0)", async () => {
  const gw = new GatewayClient({ fetch: async () => { throw new Error("ECONNREFUSED"); } });
  await assert.rejects(() => gw.health(), (e) => e instanceof GatewayError && e.status === 0 && e.isRetryable);
});

test("SSE parser handles split chunks and [DONE]", () => {
  const [a, rest] = _parseSseChunk('data: {"n":1}\n\ndata: {"n"');
  assert.deepEqual(a, [{ n: 1 }]);
  const [b] = _parseSseChunk(rest + ':2}\n\ndata: [DONE]\n\n');
  assert.deepEqual(b, [{ n: 2 }, "[DONE]"]);
});

test("chat.stream yields parsed events and stops at [DONE]", async () => {
  const sse = 'data: {"choices":[{"delta":{"content":"he"}}]}\n\n' +
              'data: {"choices":[{"delta":{"content":"llo"}}]}\n\ndata: [DONE]\n\n';
  const fetch = mockFetch(() => new Response(sse, { headers: { "Content-Type": "text/event-stream" } }));
  const gw = new GatewayClient({ fetch });
  let out = "";
  for await (const ev of gw.chat.stream({ model: "m", messages: [] })) out += ev.choices[0].delta.content;
  assert.equal(out, "hello");
  assert.equal(JSON.parse(fetch.calls[0].init.body).stream, true);
});
