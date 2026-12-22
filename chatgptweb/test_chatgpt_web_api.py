import json, sys, time, unittest
sys.path.insert(0, __file__.rsplit('/',1)[0])
import chatgpt_web_api as api
class T(unittest.TestCase):
    def test_pow(self):
        tok = api.proof_token("seed123", "0f")
        self.assertTrue(tok.startswith("gAAAAAB"))
    def test_extract_patch(self):
        self.assertEqual(api.extract_delta({"v":"hello"}), "hello")
        self.assertEqual(api.extract_delta({"o":"patch","v":[{"v":"a"},{"v":"b"}]}), "ab")
    def test_extract_full_dedupe(self):
        obj={"message":{"author":{"role":"assistant"},"content":{"content_type":"text","parts":["hello world"]}}}
        self.assertEqual(api.extract_delta(obj,"hello "), "world")
    def test_prompt(self):
        self.assertEqual(api.prompt_from_messages([{"role":"user","content":"hi"}]), "hi")
        self.assertIn("[system]", api.prompt_from_messages([{"role":"system","content":"s"},{"role":"user","content":"u"}]))
    def test_tools(self):
        calls=api.parse_tool_calls('{"tool_calls":[{"name":"exec","arguments":{"cmd":"ls"}}]}')
        self.assertEqual(calls[0]["function"]["name"],"exec")
        self.assertIsNone(api.parse_tool_calls("plain text"))
    def test_models(self):
        self.assertEqual(api.DEFAULT_MODEL, "latest")
        self.assertEqual(api.MODELS, ["latest", "gpt-6.2-astra",
            "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna", "gpt-6-sol",
            "gpt-6.1-sol", "gpt-6-astra", "gpt-5.6-sol",
            "gpt-5.6-terra", "gpt-5.6-luna"])
        self.assertTrue(all(m["verified"] is True
                            for m in api.MODEL_CATALOG))
        self.assertEqual(api.EFFORT_LEVELS,
                         ["low", "medium", "high", "extra-high"])
    def test_aliases_and_effort(self):
        self.assertEqual(api.resolve_model("auto")["id"], "latest")
        self.assertEqual(api.resolve_model("gpt-4o")["id"], "gpt-6.2-sol")
        self.assertEqual(api.resolve_model("gpt-4o-mini")["id"], "gpt-6-luna")
        self.assertEqual(api.resolve_model("gpt-4.1")["id"], "gpt-6.1-terra")
        self.assertEqual(api.resolve_model("o4-mini")["id"], "gpt-6.2-astra")
        self.assertEqual(api.resolve_model("gpt-5")["id"], "gpt-6-sol")
        self.assertEqual(api.resolve_model("gpt-5-mini")["id"], "gpt-5.6-luna")
        self.assertEqual(api.resolve_model(None)["id"], "latest")
        r = api.resolve_model("gpt-5.2@effort=extra-high")
        self.assertEqual((r["id"], r["effort"]), ("gpt-6.2-sol", "extra-high"))
        self.assertEqual(api.resolve_model("gpt-future")["id"], "gpt-future")
        self.assertEqual(api.extract_effort({"reasoning_effort": "max"}),
                         "extra-high")
        self.assertEqual(api.extract_effort(
            {"reasoning": {"effort": "low"}}), "low")
        meta = api.model_metadata(api.MODEL_CATALOG[1])
        self.assertTrue(meta["verified"])
        self.assertIn("o4-mini", meta["aliases"])
    def test_chat_flow_with_fake_transport(self):
        calls = []
        class FakeResp:
            def __init__(self, payload=b"{}", lines=()):
                self.payload, self.lines = payload, lines
            def __enter__(self): return self
            def __exit__(self, *a): pass
            def read(self): return self.payload
            def __iter__(self): return iter(self.lines)
        client = api.Client.__new__(api.Client)
        client.cfg = {"cookie": "x", "device_id": "", "language": "en-US"}
        client._token, client._token_at = "tok", time.time()
        def fake_req(method, path, body=None, headers=None, stream=False):
            calls.append((method, path, body))
            if "sentinel" in path:
                return FakeResp(b"{}")
            return FakeResp(lines=[
                b'data: {"v":"Hel"}', b'data: {"v":"lo"}', b"data: [DONE]"])
        client._req = fake_req
        # Legacy alias + explicit effort reach the conversation body.
        text = client.chat("o4-mini", "hi", effort="high")
        self.assertEqual(text, "Hello")
        body = calls[1][2]
        self.assertEqual(body["model"], "gpt-6.2-astra")
        self.assertEqual(body["reasoning_effort"], "high")
        self.assertEqual(body["suggestions"], ["reason"])
        calls.clear()
        client.chat("auto", "hi")
        self.assertNotIn("reasoning_effort", calls[1][2])
if __name__=="__main__": unittest.main()
