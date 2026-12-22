import io, json, sys, time, unittest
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
    # Synthetic leak resembling the reported one: repeated greeting plus
    # ADIL/__dil render markup, a genui/modelDataBindings object and a
    # {"key":"body:0"} node fragment around the real answer.
    LEAK = ("Hello! How can I help you today?\n"
            "Hello! How can I help you today?\n"
            'ADIL.render(__dil.jsx("div", {className: "card-wrap", '
            'children: [__dil.jsx("p", null, "Constants say hi"), '
            '__dil.jsx("span", {key: "body:0"})]}))\n'
            '{"type":"genui","props":{"modelDataBindings":'
            '[{"key":"body:0","value":"x"}]}}\n'
            '{"key":"body:0"}\n'
            "Here is the real answer.")
    CLEAN = "Hello! How can I help you today?\nHere is the real answer."
    def test_sanitize_internal_markup(self):
        self.assertEqual(api.sanitize_assistant_text(self.LEAK), self.CLEAN)
        for marker in ("ADIL", "__dil", "genui", "modelDataBindings", "body:0"):
            self.assertNotIn(marker, api.sanitize_assistant_text(self.LEAK))
        # Idempotent: handler boundaries sanitize a second time.
        self.assertEqual(api.sanitize_assistant_text(self.CLEAN), self.CLEAN)
        self.assertEqual(api.sanitize_assistant_text(
            'genui: {"modelDataBindings": [{"key":"body:1"}]}\nReal text.'),
            "Real text.")
        self.assertEqual(api.sanitize_assistant_text(
            '{"answer":"ok","genui":{"modelDataBindings":[1,2]}}'),
            '{"answer":"ok"}')
        self.assertEqual(api.sanitize_assistant_text(
            '[{"key":"body:0"}, {"key":"body:1","children":"x"}]\nAfter.'),
            "After.")
    def test_sanitize_salvages_prose_when_markup_is_whole_reply(self):
        only = ('ADIL.render(__dil.jsx("div", {className: "card", children: '
                '__dil.jsx("p", null, "Hello! Welcome to the demo.")}))')
        self.assertEqual(api.sanitize_assistant_text(only),
                         "Hello! Welcome to the demo.")
        # Mid-stream the same text stays empty until it is final, so later
        # real text is not preceded by salvaged fragments.
        self.assertEqual(api.sanitize_assistant_text(only, final=False), "")
    def test_sanitize_preserves_legit_content(self):
        for text in (
                "The genui feature uses modelDataBindings to bind data.",
                '{"answer":"genui is a UI feature"}',
                '{"answer": "ok", "items": [1, 2]}',
                "Hello world is a program.\nHello world is a program.",
                "Ha!\nHa!",
                "Plain answer.  \nSecond line."):
            self.assertEqual(api.sanitize_assistant_text(text), text)
        fenced = ('Example:\n```js\nADIL.render(__dil.jsx("div", null, "hi"))'
                  '\n```\nDone.')
        self.assertEqual(api.sanitize_assistant_text(fenced), fenced)
        tool = '{"tool_calls":[{"name":"exec","arguments":{"cmd":"echo genui"}}]}'
        self.assertEqual(api.sanitize_assistant_text(tool), tool)
        self.assertEqual(api.parse_tool_calls(
            api.sanitize_assistant_text(tool))[0]["function"]["name"], "exec")
    def test_greeting_dedupe(self):
        s = api.sanitize_assistant_text
        self.assertEqual(s("Hello!\n\nHello!\n\nAnswer."), "Hello!\nAnswer.")
        self.assertEqual(s("Hello! How can I help? Hello! How can I help? "
                           "The answer is 42."),
                         "Hello! How can I help? The answer is 42.")
        self.assertEqual(s("Hello!\nIntro line.\nHello!\nAnswer."),
                         "Hello!\nIntro line.\nAnswer.")
        self.assertEqual(s("Good morning everyone!\nGood morning everyone!\n"
                           "Answer."), "Good morning everyone!\nAnswer.")
    def test_extract_delta_ignores_internal_events(self):
        part = "/message/content/parts/0"
        self.assertEqual(api.extract_delta(
            {"p": part, "o": "append", "v": "hi"}), "hi")
        self.assertEqual(api.extract_delta(
            {"p": "/message/metadata/genui", "o": "append", "v": "ADIL"}), "")
        self.assertEqual(api.extract_delta({"o": "patch", "v": [
            {"p": part, "o": "append", "v": "a"},
            {"p": "/message/metadata/modelDataBindings", "v": "junk"},
            {"p": part, "o": "append", "v": "b"}]}), "ab")
        self.assertEqual(api.extract_delta(
            {"p": part, "o": "replace", "v": "hello world"}, "hello "), "world")
        def message(**over):
            msg = {"author": {"role": "assistant"},
                   "content": {"content_type": "text", "parts": ["hi"]}}
            msg.update(over)
            return {"message": msg}
        self.assertEqual(api.extract_delta(message()), "hi")
        self.assertEqual(api.extract_delta(message(channel="commentary")), "")
        self.assertEqual(api.extract_delta(message(channel="analysis")), "")
        self.assertEqual(api.extract_delta(message(recipient="python")), "")
        self.assertEqual(api.extract_delta(message(
            content={"content_type": "genui", "parts": ["ADIL"]})), "")
        self.assertEqual(api.extract_delta(message(
            author={"role": "user"})), "")
    def _fake_client(self, chunks):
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
        lines = [("data: " + json.dumps({"v": c})).encode() for c in chunks]
        lines.append(b"data: [DONE]")
        client._req = lambda m, p, body=None, headers=None, stream=False: \
            FakeResp(lines=lines) if "conversation" in p else FakeResp()
        return client
    def test_streaming_never_leaks_markup(self):
        # Markers split across deltas (down to one char) must not leak,
        # and streamed deltas must reassemble into the final text.
        for size in (1, 7, len(self.LEAK)):
            chunks = [self.LEAK[i:i + size]
                      for i in range(0, len(self.LEAK), size)]
            deltas = []
            text = self._fake_client(chunks).chat(
                "latest", "hi", on_delta=deltas.append)
            self.assertEqual(text, self.CLEAN)
            self.assertEqual("".join(deltas), self.CLEAN)
    def test_all_formats_sanitize(self):
        class LeakyClient:
            def chat(self, model, prompt, on_delta=None, effort=""):
                return T.LEAK
        def post(path, body):
            handler = api.Handler.__new__(api.Handler)
            handler.path, sent = path, []
            handler.body = lambda: body
            handler.send_json = lambda status, obj: sent.append((status, obj))
            handler.do_POST()
            return sent[0][1]
        original, api.Client = api.Client, LeakyClient
        try:
            chat = post("/v1/chat/completions",
                        {"messages": [{"role": "user", "content": "hi"}]})
            self.assertEqual(chat["choices"][0]["message"]["content"],
                             self.CLEAN)
            responses = post("/v1/responses", {"input": "hi"})
            self.assertEqual(responses["output_text"], self.CLEAN)
            self.assertEqual(
                responses["output"][0]["content"][0]["text"], self.CLEAN)
            messages = post("/v1/messages",
                            {"messages": [{"role": "user", "content": "hi"}]})
            self.assertEqual(messages["content"][0]["text"], self.CLEAN)
        finally:
            api.Client = original
        # Streaming chat format, fed the leak one character at a time.
        handler = api.Handler.__new__(api.Handler)
        handler.wfile = io.BytesIO()
        handler.send_response = lambda *a: None
        handler.send_header = lambda *a: None
        handler.end_headers = lambda: None
        handler.stream_chat(self._fake_client(list(self.LEAK)),
                            "latest", "hi")
        streamed = ""
        for line in handler.wfile.getvalue().decode().splitlines():
            if line.startswith("data: {"):
                chunk = json.loads(line[6:])
                streamed += chunk["choices"][0]["delta"].get("content", "")
        self.assertEqual(streamed, self.CLEAN)
if __name__=="__main__": unittest.main()
