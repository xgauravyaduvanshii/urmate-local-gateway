import json, os, sys, unittest
sys.path.insert(0, __file__.rsplit('/',1)[0])
import claude_web_api as api
class T(unittest.TestCase):
    def test_extract_completion(self):
        self.assertEqual(api.extract_delta({"type":"completion","completion":"hi"}), "hi")
        self.assertEqual(api.extract_delta({"type":"message_limit"}), "")
        self.assertEqual(api.extract_delta({"delta":{"text":"x"}}), "x")
        self.assertEqual(api.extract_delta("nope"), "")
    def test_pick_org(self):
        self.assertEqual(api.pick_org_id([{"uuid":"org-1"}]), "org-1")
        self.assertEqual(api.pick_org_id({"organizations":[{"id":"org-2"}]}), "org-2")
        self.assertEqual(api.pick_org_id([]), "")
    def test_prompt(self):
        self.assertEqual(api.prompt_from_messages([{"role":"user","content":"hi"}]), "hi")
        self.assertIn("[system]", api.prompt_from_messages([{"role":"system","content":"s"},{"role":"user","content":"u"}]))
        self.assertEqual(api.prompt_from_messages([{"role":"user","content":[{"type":"text","text":"a"}]}]), "a")
    def test_tools(self):
        calls=api.parse_tool_calls('{"tool_calls":[{"name":"exec","arguments":{"cmd":"ls"}}]}')
        self.assertEqual(calls[0]["function"]["name"],"exec")
        self.assertIsNone(api.parse_tool_calls("plain text"))
    def test_models(self):
        self.assertEqual(api.DEFAULT_MODEL, "claude-sonnet-5.6")
        self.assertEqual(api.MODELS, [
            "claude-sonnet-5.6", "claude-haiku-5.5", "claude-fable-5.2",
            "claude-fable-5.1", "claude-fable-5", "claude-opus-5.6",
            "claude-opus-5.5", "claude-opus-5", "claude-opus-4.8",
            "claude-opus-4.7", "claude-opus-4.6", "claude-opus-3"])
        badges = {m["id"]: m["plan_badge"] for m in api.MODEL_CATALOG}
        self.assertTrue(all(badges.values()))
        self.assertEqual(badges["claude-sonnet-5.6"], "Pro")
        self.assertEqual(api.EFFORT_LEVELS,
                         ["low", "medium", "high", "extra", "max"])
    def test_aliases_and_effort(self):
        self.assertEqual(api.resolve_model("claude-sonnet-4")["id"],
                         "claude-sonnet-5.6")
        self.assertEqual(api.resolve_model("claude-opus-4")["id"],
                         "claude-opus-5.6")
        self.assertEqual(api.resolve_model("claude-3-7-sonnet")["id"],
                         "claude-sonnet-5.6")
        self.assertEqual(api.resolve_model("claude-3-5-sonnet")["id"],
                         "claude-sonnet-5.6")
        self.assertEqual(api.resolve_model("claude-3-5-haiku")["id"],
                         "claude-haiku-5.5")
        r = api.resolve_model("claude-fable-5.2@effort=max")
        self.assertEqual((r["id"], r["upstream_id"], r["effort"]),
                         ("claude-fable-5.2", "claude-fable-5-2", "max"))
        self.assertEqual(api.resolve_model(None)["id"], "claude-sonnet-5.6")
        self.assertEqual(api.resolve_model("claude-future-9")["id"],
                         "claude-future-9")  # unknown passes through
        self.assertEqual(api.extract_effort({"reasoning_effort": "extra"}),
                         "extra")
        self.assertEqual(api.extract_effort(
            {"output_config": {"effort": "max"}}), "max")
        self.assertEqual(api.extract_effort(
            {"thinking": {"type": "enabled", "budget_tokens": 4096}}),
            "medium")
        meta = api.model_metadata(api.MODEL_CATALOG[0])
        self.assertEqual(meta["plan_badge"], "Pro")
        self.assertTrue(meta["default"])
        self.assertIn("claude-sonnet-4", meta["aliases"])
    def test_no_cookie_401(self):
        old = os.environ.pop("CLAUDEWEB_COOKIE", None)
        os.environ["CLAUDEWEB_CONFIG"] = "/nonexistent/claudeweb-config.json"
        try:
            with self.assertRaises(api.ApiError) as cm:
                api.Client().chat(api.DEFAULT_MODEL, "hi")
            self.assertEqual(cm.exception.status, 401)
            self.assertEqual(cm.exception.code, "cookie_not_configured")
        finally:
            os.environ.pop("CLAUDEWEB_CONFIG", None)
            if old is not None: os.environ["CLAUDEWEB_COOKIE"] = old
    def test_chat_flow_with_fake_transport(self):
        # Fake _req: org -> create -> SSE completion -> delete, in order.
        calls = []
        class FakeResp:
            def __init__(self, payload=b"{}", lines=()): self.payload, self.lines = payload, lines
            def __enter__(self): return self
            def __exit__(self, *a): pass
            def read_all(self): return self.payload
            def iter_lines(self): return iter(self.lines)
        client = api.Client.__new__(api.Client)
        client.cfg = {"cookie": "x", "timezone": "Asia/Kolkata", "proxy": "", "org_id": ""}
        client._org_id = ""
        def fake_req(method, path, body=None, headers=None, stream=False):
            calls.append((method, path, body))
            if path == "/api/organizations":
                return FakeResp(json.dumps([{"uuid": "org-9"}]).encode())
            if method == "POST" and path.endswith("/chat_conversations"):
                return FakeResp(json.dumps({"uuid": body["uuid"]}).encode())
            if path.endswith("/completion"):
                return FakeResp(lines=[
                    'data: {"type":"completion","completion":"Hel"}',
                    'data: {"type":"completion","completion":"lo"}',
                    'data: {"type":"message_limit"}', 'data: [DONE]'])
            return FakeResp()
        client._req = fake_req
        deltas = []
        text = client.chat("claude-sonnet-4", "hi", on_delta=deltas.append)
        self.assertEqual(text, "Hello")
        self.assertEqual(deltas, ["Hel", "lo"])
        self.assertEqual([c[0] for c in calls], ["GET", "POST", "POST", "DELETE"])
        completion_body = calls[2][2]
        # Legacy alias resolves to the current model upstream.
        self.assertEqual(completion_body["model"], "claude-sonnet-5-6")
        self.assertNotIn("effort", completion_body)
        self.assertEqual(completion_body["attachments"], [])
        # Explicit effort is forwarded.
        calls.clear()
        client.chat("claude-opus-5.6", "hi", effort="extra")
        self.assertEqual(calls[1][2]["model"], "claude-opus-5-6")
        self.assertEqual(calls[1][2]["effort"], "extra")
        self.assertIn("/organizations/org-9/", calls[1][1])
if __name__=="__main__": unittest.main()
