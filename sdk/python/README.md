# Urmate Local Gateway — Python SDK

Zero-dependency (stdlib only, Python ≥ 3.9) client for the gateway at
`http://127.0.0.1:20200`. MIT © Gaurav Kumar Yadav · https://urmate.tech

```python
import os
from urmate_gateway import GatewayClient, GatewayError

gw = GatewayClient(api_key=os.environ.get("ULG_API_KEY", ""))
print(gw.models())  # provider/model ids
res = gw.chat.create("openai/gpt-4o-mini", [{"role": "user", "content": "Hello"}])
for ev in gw.chat.stream("anthropic/claude-sonnet-4-5",
                         [{"role": "user", "content": "Stream please"}]):
    print(ev["choices"][0]["delta"].get("content", ""), end="")
gw.responses.create(model="openai/gpt-4o-mini", input="Hi")
gw.messages.create(model="anthropic/claude-sonnet-4-5", max_tokens=256,
                   messages=[{"role": "user", "content": "Hi"}])
gw.embeddings.create("openai/text-embedding-3-small", "text")
gw.images.generate("openai/gpt-image-1", "a pink glass cube")
```

Management API (uses `admin_key`, falling back to `api_key`):

```python
admin = GatewayClient(admin_key=os.environ["ULG_ADMIN_KEY"])
admin.management.providers.list()
admin.management.providers.create(id="groq", apiKey="...")
admin.management.combos.create(id="fast", targets=["groq/llama-3.3-70b-versatile"])
admin.management.keys.create(name="cursor")
admin.management.usage(days=7)
admin.management.logs(limit=50)
admin.management.bridges.apply("codex")
```

Errors raise `GatewayError` (`status`, `code`, `body`, `request_id`,
`is_auth` / `is_rate_limit` / `is_retryable`; status 0 = unreachable).
Inject a `transport` callable for tests.

Tests (offline): `python3 -m unittest discover -s sdk/python/tests -v`
