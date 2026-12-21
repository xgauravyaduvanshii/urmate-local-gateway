"""Offline unit tests (injected transport, no gateway needed).

Run: python3 -m unittest discover -s sdk/python/tests -v
"""
import json
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from urmate_gateway import GatewayClient, GatewayError  # noqa: E402


class FakeTransport:
    def __init__(self, status=200, payload=None, chunks=None):
        self.calls = []
        self.status, self.payload, self.chunks = status, payload or {"ok": True}, chunks

    def __call__(self, method, url, headers, data):
        self.calls.append({"method": method, "url": url, "headers": headers,
                           "body": json.loads(data) if data else None})
        body = self.chunks if self.chunks is not None else json.dumps(self.payload).encode()
        return self.status, {"x-request-id": "req-1"}, body


class ClientTests(unittest.TestCase):
    def test_default_base_url_and_bearer(self):
        t = FakeTransport(payload={"data": []})
        gw = GatewayClient(api_key="gw-test", transport=t)
        gw.models()
        self.assertEqual(t.calls[0]["url"], "http://127.0.0.1:20200/v1/models")
        self.assertEqual(t.calls[0]["headers"]["Authorization"], "Bearer gw-test")

    def test_chat_and_messages_headers(self):
        t = FakeTransport()
        gw = GatewayClient(api_key="k", transport=t)
        gw.chat.create("openai/gpt-4o-mini", [{"role": "user", "content": "hi"}])
        gw.messages.create(model="anthropic/claude", max_tokens=16, messages=[])
        self.assertTrue(t.calls[0]["url"].endswith("/v1/chat/completions"))
        self.assertEqual(t.calls[1]["headers"]["x-api-key"], "k")
        self.assertIn("anthropic-version", t.calls[1]["headers"])

    def test_embeddings_images_responses_paths(self):
        t = FakeTransport()
        gw = GatewayClient(transport=t)
        gw.embeddings.create("openai/text-embedding-3-small", "x")
        gw.images.generate("openai/gpt-image-1", "cat")
        gw.images.edit(model="openai/gpt-image-1", prompt="dog", image="data:...")
        gw.responses.create(model="openai/gpt-4o-mini", input="hi")
        paths = [c["url"].split("20200")[1] for c in t.calls]
        self.assertEqual(paths, ["/v1/embeddings", "/v1/images/generations",
                                 "/v1/images/edits", "/v1/responses"])

    def test_management_admin_key_and_encoding(self):
        t = FakeTransport()
        gw = GatewayClient(api_key="data", admin_key="admin", transport=t)
        gw.management.providers.create(id="groq", apiKey="x")
        gw.management.combos.update("fast lane", targets=[])
        gw.management.keys.delete("key/1")
        gw.management.usage(days=7)
        gw.management.bridges.apply("codex")
        self.assertEqual(t.calls[0]["headers"]["Authorization"], "Bearer admin")
        self.assertTrue(t.calls[1]["url"].endswith("/api/combos/fast%20lane"))
        self.assertEqual(t.calls[2]["method"], "DELETE")
        self.assertTrue(t.calls[3]["url"].endswith("/api/usage?days=7"))

    def test_error_mapping(self):
        t = FakeTransport(status=401, payload={"error": {"message": "bad key", "code": "invalid_api_key"}})
        gw = GatewayClient(transport=t)
        with self.assertRaises(GatewayError) as ctx:
            gw.models()
        e = ctx.exception
        self.assertEqual((e.status, e.code, e.request_id), (401, "invalid_api_key", "req-1"))
        self.assertTrue(e.is_auth)

    def test_unreachable_is_retryable(self):
        def boom(*a):
            raise ConnectionRefusedError("refused")
        gw = GatewayClient(transport=boom)
        with self.assertRaises(GatewayError) as ctx:
            gw.health()
        self.assertEqual(ctx.exception.status, 0)
        self.assertTrue(ctx.exception.is_retryable)

    def test_streaming_sse(self):
        sse = (b'data: {"choices":[{"delta":{"content":"he"}}]}\n\n'
               b'data: {"choices":[{"delta":{"content":"llo"}}]}\n\n'
               b'data: [DONE]\n\n')
        # split mid-event to prove buffering works
        t = FakeTransport(chunks=[sse[:20], sse[20:]])
        gw = GatewayClient(transport=t)
        out = "".join(ev["choices"][0]["delta"]["content"]
                      for ev in gw.chat.stream("m", [{"role": "user", "content": "hi"}]))
        self.assertEqual(out, "hello")
        self.assertTrue(t.calls[0]["body"]["stream"])


if __name__ == "__main__":
    unittest.main()
