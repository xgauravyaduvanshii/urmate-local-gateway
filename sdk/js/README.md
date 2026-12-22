# Urmate Local Gateway — JavaScript / TypeScript SDK

Zero-dependency client for the gateway at `http://127.0.0.1:20200`
(Node 18+, browsers, Deno, Bun). MIT © Gaurav Kumar Yadav · https://urmate.tech

```js
import { GatewayClient, GatewayError } from "@urmatetech/local-gateway-sdk";

const gw = new GatewayClient({ apiKey: process.env.ULG_API_KEY }); // baseUrl defaults to 127.0.0.1:20200

console.log(await gw.models.list());                       // provider/model ids
const res = await gw.chat.create({
  model: "openai/gpt-4o-mini",
  messages: [{ role: "user", content: "Hello" }],
});
for await (const ev of gw.chat.stream({ model: "anthropic/claude-sonnet-4-5",
    messages: [{ role: "user", content: "Stream please" }] })) {
  process.stdout.write(ev.choices?.[0]?.delta?.content ?? "");
}
await gw.responses.create({ model: "openai/gpt-4o-mini", input: "Hi" });
await gw.messages.create({ model: "anthropic/claude-sonnet-4-5", max_tokens: 256,
  messages: [{ role: "user", content: "Hi" }] });
await gw.embeddings.create({ model: "openai/text-embedding-3-small", input: "text" });
await gw.images.generate({ model: "openai/gpt-image-1", prompt: "a pink glass cube" });
```

Management API (uses `adminKey`, falling back to `apiKey`):

```js
const admin = new GatewayClient({ adminKey: process.env.ULG_ADMIN_KEY });
await admin.management.providers.list();
await admin.management.providers.create({ id: "groq", apiKey: "..." });
await admin.management.combos.create({ id: "fast", targets: ["groq/llama-3.3-70b-versatile"] });
await admin.management.keys.create({ name: "cursor" });
await admin.management.usage({ days: 7 });
await admin.management.logs({ limit: 50 });
await admin.management.bridges.apply("codex");
```

Errors throw `GatewayError` with `status`, `code`, `body`, `requestId`,
and helpers `isAuth` / `isRateLimit` / `isRetryable` (status 0 = unreachable).
Inject `fetch` for tests or custom agents; `timeoutMs` defaults to 120000.

Tests (offline, mock fetch): `npm test`
