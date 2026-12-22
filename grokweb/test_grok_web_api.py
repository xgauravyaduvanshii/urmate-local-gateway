import json, os, stat, sys, tempfile, threading, unittest
import urllib.request
from http.server import ThreadingHTTPServer
from pathlib import Path
sys.path.insert(0, __file__.rsplit('/', 1)[0])
import grok_web_api as api


class T(unittest.TestCase):
    def test_cookie_whitelist(self):
        header = ("sso=aaa; evil=drop-me; x-userid=user-1; "
                  "cf_clearance=bbb; session=drop; __cf_bm=ccc")
        filtered = api.filter_cookie_header(header)
        self.assertEqual(
            filtered, "sso=aaa; x-userid=user-1; cf_clearance=bbb; __cf_bm=ccc")
        self.assertNotIn("drop", filtered)
        for name in api.COOKIE_WHITELIST:
            self.assertIn(name + "=", api.filter_cookie_header(name + "=v"))
        self.assertEqual(api.uid_for({"cookie": filtered, "uid": ""}), "user-1")

    def test_config_saved_0600_and_filtered(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "config.json"
            old = os.environ.get("GROKWEB_CONFIG")
            os.environ["GROKWEB_CONFIG"] = str(path)
            try:
                api.save_config({"cookie": "sso=aaa; nope=drop"})
                self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
                cfg = api.load_config()
                self.assertEqual(cfg["cookie"], "sso=aaa")
            finally:
                if old is None:
                    os.environ.pop("GROKWEB_CONFIG", None)
                else:
                    os.environ["GROKWEB_CONFIG"] = old

    def test_frame_roundtrip_masked_and_lengths(self):
        for payload in ("hi", "x" * 200, "y" * 70000):
            frame = api.encode_frame(payload, mask_key=b"\x01\x02\x03\x04")
            fin, opcode, decoded, rest = api.decode_frame(frame)
            self.assertTrue(fin)
            self.assertEqual(opcode, 0x1)
            self.assertEqual(decoded.decode(), payload)
            self.assertEqual(rest, b"")
        self.assertIsNone(api.decode_frame(b"\x81"))
        # Server-style unmasked frame.
        fin, opcode, decoded, _ = api.decode_frame(b"\x81\x02hi")
        self.assertEqual((fin, opcode, decoded), (True, 1, b"hi"))

    def test_handshake_request(self):
        req, key = api.handshake_request(
            "wss://grok.com/ws/mgw/?uid=user-1", "sso=aaa")
        text = req.decode()
        self.assertIn("GET /ws/mgw/?uid=user-1 HTTP/1.1", text)
        self.assertIn("Origin: https://grok.com", text)
        self.assertIn("Cookie: sso=aaa", text)
        self.assertTrue(api.accept_key(key))

    def test_extract_event(self):
        self.assertEqual(api.extract_event(
            {"type": "response.output_text.delta", "delta": "Hel"}),
            ("Hel", "", False, ""))
        self.assertEqual(api.extract_event(
            {"type": "chunk", "content": "lo"}), ("lo", "", False, ""))
        self.assertEqual(api.extract_event({"chunk": "!"}),
                         ("!", "", False, ""))
        self.assertEqual(api.extract_event(
            {"type": "response.reasoning_summary_text.delta",
             "delta": "thinking"}), ("", "thinking", False, ""))
        text, _, done, err = api.extract_event(
            {"type": "response.completed",
             "response": {"output_text": "Hello!"}})
        self.assertEqual((text, done, err), ("Hello!", True, ""))
        _, _, done, err = api.extract_event(
            {"type": "error", "error": {"message": "nope"}})
        self.assertTrue(done)
        self.assertEqual(err, "nope")
        self.assertEqual(api.extract_event(
            {"type": "session.created"}), ("", "", False, ""))

    def test_models_and_imagine_stub(self):
        self.assertEqual(api.DEFAULT_MODEL, "grok-fast")
        self.assertEqual(api.MODELS, ["grok-fast", "grok-auto",
                                      "grok-expert", "grok-heavy",
                                      "grok-imagine"])
        self.assertEqual(api.resolve_model(None)["id"], "grok-fast")
        self.assertTrue(api.resolve_model("grok-imagine")["stub"])
        with self.assertRaises(api.ApiError) as cm:
            api.Client().chat("grok-imagine", "draw a cat")
        self.assertEqual(cm.exception.status, 501)
        self.assertIn("phase-2 stub", cm.exception.message)

    def test_no_cookie_401(self):
        old = os.environ.pop("GROKWEB_COOKIE", None)
        os.environ["GROKWEB_CONFIG"] = "/nonexistent/grokweb-config.json"
        try:
            with self.assertRaises(api.ApiError) as cm:
                api.Client().chat("grok-fast", "hi")
            self.assertEqual(cm.exception.status, 401)
            self.assertEqual(cm.exception.code, "cookie_not_configured")
        finally:
            os.environ.pop("GROKWEB_CONFIG", None)
            if old is not None:
                os.environ["GROKWEB_COOKIE"] = old

    def test_tools(self):
        tools = [{"type": "function", "function": {"name": "exec"}}]
        calls = api.parse_tool_calls(
            '{"tool_calls":[{"name":"exec","arguments":{"cmd":"ls"}}]}',
            tools)
        self.assertEqual(calls[0]["function"]["name"], "exec")
        self.assertIsNone(api.parse_tool_calls(
            '{"tool_calls":[{"name":"nope","arguments":{}}]}', tools))
        self.assertIsNone(api.parse_tool_calls("plain text", tools))
        self.assertIn("exec", api.tool_instruction(tools))

    def test_chat_flow_with_fake_websocket(self):
        sent = []
        events = [
            {"type": "session.created"},
            {"type": "response.reasoning_summary_text.delta",
             "delta": "thinking"},
            {"type": "response.output_text.delta", "delta": "Hel"},
            {"type": "chunk", "content": "lo"},
            {"type": "response.completed",
             "response": {"output_text": "Hello"}},
        ]

        class FakeWS:
            class sock:
                @staticmethod
                def settimeout(_):
                    pass

            def send_json(self, obj):
                sent.append(obj)

            def recv_json(self):
                return events.pop(0)

            def close(self):
                pass

        client = api.Client.__new__(api.Client)
        client.cfg = {"cookie": "sso=aaa; x-userid=user-1", "uid": ""}
        client._connect = lambda timeout: FakeWS()
        deltas = []
        text, reasoning = client.chat("grok-fast", "hi",
                                      on_delta=deltas.append)
        self.assertEqual(text, "Hello")
        self.assertEqual(reasoning, "thinking")
        self.assertEqual("".join(deltas), "Hello")
        self.assertEqual([s["type"] for s in sent],
                         ["session.create", "conversation.item.create",
                          "response.create"])
        self.assertEqual(sent[0]["session"]["model"], "grok-fast")
        self.assertIn("hi", json.dumps(sent[1]))

    def test_http_endpoints(self):
        original = api.Client.chat
        api.Client.chat = lambda self, model, prompt, **kw: (
            kw.get("on_delta") and kw["on_delta"]("OK"), ("OK", ""))[1]
        server = ThreadingHTTPServer(("127.0.0.1", 0), api.Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        base = f"http://127.0.0.1:{server.server_address[1]}"
        try:
            with urllib.request.urlopen(base + "/health") as r:
                health = json.loads(r.read())
            self.assertTrue(health["ok"])
            self.assertEqual(health["default_model"], "grok-fast")
            with urllib.request.urlopen(base + "/v1/models") as r:
                models = json.loads(r.read())["data"]
            self.assertEqual([m["id"] for m in models], api.MODELS)
            for path, payload, key in (
                ("/v1/chat/completions",
                 {"model": "grok-fast",
                  "messages": [{"role": "user", "content": "hi"}]},
                 "choices"),
                ("/v1/responses", {"model": "grok-fast", "input": "hi"},
                 "output_text"),
                ("/v1/messages",
                 {"model": "grok-fast", "max_tokens": 10,
                  "messages": [{"role": "user", "content": "hi"}]},
                 "content"),
            ):
                req = urllib.request.Request(
                    base + path, data=json.dumps(payload).encode(),
                    headers={"Content-Type": "application/json"})
                with urllib.request.urlopen(req) as r:
                    self.assertIn(key, json.loads(r.read()))
            req = urllib.request.Request(
                base + "/v1/chat/completions",
                data=json.dumps({"model": "grok-fast", "stream": True,
                                 "messages": [{"role": "user",
                                               "content": "hi"}]}).encode(),
                headers={"Content-Type": "application/json"})
            with urllib.request.urlopen(req) as r:
                body = r.read().decode()
            self.assertIn("OK", body)
            self.assertIn("[DONE]", body)
        finally:
            server.shutdown()
            api.Client.chat = original


if __name__ == "__main__":
    unittest.main()
