#!/usr/bin/env python3
"""Offline tests for the Gemini web sidecar.

No network access and no real cookie are required: upstream generation
is stubbed out for the HTTP tests. Run with:

    python3 -m unittest test_gemini_web_api -v
"""

from __future__ import annotations

import json
import os
import sys
import tempfile
import threading
import unittest
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import gemini_web_api as api  # noqa: E402


def make_frame(texts):
    """Build one wrb.fr frame whose parts carry the given candidate texts."""
    inner = [None] * 5
    inner[4] = [[None, [text]] for text in texts]
    return json.dumps([["wrb.fr", None, json.dumps(inner)]])


class PayloadTests(unittest.TestCase):
    def test_inner_payload_shape(self):
        spec = api.resolve_model("gemini-3.6-flash")
        inner = api.build_inner_payload("Hello", spec,
                                        request_uuid="test-uuid")
        self.assertEqual(len(inner), 102)
        self.assertEqual(inner[0], ["Hello", 0, None, None, None, None, 0])
        self.assertEqual(inner[1], ["en"])
        self.assertEqual(inner[2],
                         ["", "", "", None, None, None, None, None, None, ""])
        self.assertEqual(inner[6], [0])
        self.assertEqual(inner[7], 1)
        self.assertEqual(inner[10], 1)
        self.assertEqual(inner[11], 0)
        self.assertEqual(inner[17], [[4]])  # think level for 3.6 flash
        self.assertEqual(inner[18], 0)
        self.assertEqual(inner[27], 1)
        self.assertEqual(inner[30], [4])
        self.assertEqual(inner[41], [2])
        self.assertEqual(inner[53], 0)
        self.assertEqual(inner[59], "test-uuid")
        self.assertEqual(inner[61], [])
        self.assertEqual(inner[68], 1)
        self.assertEqual(inner[79], 1)  # mode for 3.6 flash

    def test_inner_payload_refs_and_uuid_default(self):
        spec = api.resolve_model("gemini-auto")
        inner = api.build_inner_payload("Hi", spec, refs=[["file-ref"]])
        self.assertEqual(inner[0][3], [["file-ref"]])
        self.assertTrue(inner[59])  # generated uuid

    def test_form_body_with_and_without_xsrf(self):
        spec = api.resolve_model("gemini-3.1-pro@think=2")
        body = api.build_form_body("Prompt", spec, xsrf_token="token-1",
                                   request_uuid="u-1")
        form = urllib.parse.parse_qs(body)
        self.assertEqual(form["at"], ["token-1"])
        outer = json.loads(form["f.req"][0])
        self.assertIsNone(outer[0])
        inner = json.loads(outer[1])
        self.assertEqual(inner[0][0], "Prompt")
        self.assertEqual(inner[17], [[2]])
        self.assertEqual(inner[79], 3)

        body = api.build_form_body("Prompt", spec)
        self.assertNotIn("at", urllib.parse.parse_qs(body))

    def test_stream_generate_url(self):
        config = api.Config(cookie="x", gemini_bl="bl-value", auth_user="1")
        url = api.build_stream_generate_url(config, now_ms=123456789)
        self.assertTrue(url.startswith(
            "https://gemini.google.com/u/1/_/BardChatUi/data/"
            "assistant.lamda.BardFrontendService/StreamGenerate?"))
        query = urllib.parse.parse_qs(urllib.parse.urlparse(url).query)
        self.assertEqual(query["bl"], ["bl-value"])
        self.assertEqual(query["hl"], ["en"])
        self.assertEqual(query["_reqid"], ["456789"])
        self.assertEqual(query["rt"], ["c"])

    def test_stream_generate_url_defaults(self):
        url = api.build_stream_generate_url(api.Config(), now_ms=1000000)
        self.assertTrue(url.startswith(
            "https://gemini.google.com/_/BardChatUi/"))
        query = urllib.parse.parse_qs(urllib.parse.urlparse(url).query)
        self.assertNotIn("bl", query)
        self.assertEqual(query["_reqid"], ["0"])

    def test_headers(self):
        config = api.Config(cookie="SAPISID=abc; SID=def", auth_user="2")
        headers = api.build_headers(config, timestamp=1700000000)
        self.assertEqual(headers["Origin"], "https://gemini.google.com")
        self.assertEqual(headers["Referer"],
                         "https://gemini.google.com/u/2/")
        self.assertEqual(headers["X-Same-Domain"], "1")
        self.assertEqual(headers["Cookie"], "SAPISID=abc; SID=def")
        self.assertTrue(headers["Authorization"].startswith(
            "SAPISIDHASH 1700000000_"))


class ParseResponseTests(unittest.TestCase):
    def test_longest_candidate_wins(self):
        body = "\n".join([
            ")]}'",
            "",
            "42",
            make_frame(["Hel"]),
            "128",
            make_frame(["Hello", "Hello world, final answer"]),
            "",
        ])
        self.assertEqual(api.parse_stream_generate_response(body),
                         "Hello world, final answer")

    def test_part_texts_are_candidates_not_joined(self):
        inner = [None] * 5
        inner[4] = [[None, ["abc", "a longer candidate"]]]
        body = json.dumps([["wrb.fr", None, json.dumps(inner)]])
        self.assertEqual(api.parse_stream_generate_response(body),
                         "a longer candidate")

    def test_bard_error_info_raises(self):
        body = json.dumps([["wrb.fr", None, None],
                           ["BardErrorInfo", 123]])
        with self.assertRaises(api.UpstreamError) as ctx:
            api.parse_stream_generate_response(body)
        self.assertIn("BardErrorInfo", ctx.exception.message)
        self.assertEqual(ctx.exception.status, 502)

    def test_empty_response_raises(self):
        with self.assertRaises(api.UpstreamError):
            api.parse_stream_generate_response(")]}'\n\n0\n")


class SapisidHashTests(unittest.TestCase):
    def test_known_vector(self):
        header = api.sapisid_hash_header(
            "SID=x; SAPISID=test-sapisid; HSID=y", timestamp=1700000000)
        self.assertEqual(
            header,
            "SAPISIDHASH 1700000000_"
            "8b5814e54e0d42919ef58b02d65c57aa9e31a041")

    def test_missing_sapisid_returns_none(self):
        self.assertIsNone(api.sapisid_hash_header("SID=x; HSID=y"))
        self.assertIsNone(api.sapisid_hash_header(""))

    def test_parse_cookie_value(self):
        cookie = "A=1; SAPISID=abc=def; B=2"
        self.assertEqual(api.parse_cookie_value(cookie, "SAPISID"), "abc=def")
        self.assertIsNone(api.parse_cookie_value(cookie, "MISSING"))


class ModelTests(unittest.TestCase):
    def test_model_table(self):
        expected = {
            "gemini-3.6-flash": (1, 4),
            "gemini-3.5-flash-thinking": (2, 0),
            "gemini-3.1-pro": (3, 0),
            "gemini-auto": (4, 0),
            "gemini-flash-lite": (6, 0),
        }
        self.assertEqual(set(api.MODELS), set(expected))
        for model_id, (mode, think) in expected.items():
            spec = api.resolve_model(model_id)
            self.assertEqual((spec.mode, spec.think), (mode, think), model_id)

    def test_think_suffix_overrides(self):
        spec = api.resolve_model("gemini-3.6-flash@think=0")
        self.assertEqual((spec.id, spec.mode, spec.think),
                         ("gemini-3.6-flash", 1, 0))
        spec = api.resolve_model("gemini-flash-lite@think=7")
        self.assertEqual((spec.mode, spec.think), (6, 7))

    def test_default_and_unknown_model(self):
        self.assertEqual(api.resolve_model(None).id, "gemini-3.6-flash")
        self.assertEqual(api.resolve_model("").id, "gemini-3.6-flash")
        with self.assertRaises(api.InvalidRequestError):
            api.resolve_model("gemini-unknown")
        with self.assertRaises(api.InvalidRequestError):
            api.resolve_model("gemini-3.1-pro@think=high")


class ToolTests(unittest.TestCase):
    TOOLS = api.normalize_tools([
        {"type": "function",
         "function": {"name": "get_weather", "description": "Weather",
                      "parameters": {"type": "object",
                                     "properties": {"city": {"type": "string"}}}}},
        {"name": "get_time", "description": "Time",
         "input_schema": {"type": "object", "properties": {}}},
        {"type": "function", "name": "get_date",
         "parameters": {"type": "object", "properties": {}}},
    ])

    def test_normalize_tool_flavours(self):
        self.assertEqual([t.name for t in self.TOOLS],
                         ["get_weather", "get_time", "get_date"])
        self.assertIn("city", self.TOOLS[0].parameters["properties"])

    def test_instruction_shape(self):
        instruction = api.build_tool_instruction(self.TOOLS)
        self.assertIn('{"tool_calls":', instruction)
        self.assertIn("get_weather", instruction)

    def test_parse_plain_and_fenced(self):
        plain = '{"tool_calls": [{"name": "get_weather", ' \
                '"arguments": {"city": "Paris"}}]}'
        self.assertEqual(api.parse_tool_calls(plain, self.TOOLS),
                         [{"name": "get_weather",
                           "arguments": {"city": "Paris"}}])
        fenced = "```json\n" + plain + "\n```"
        self.assertEqual(api.parse_tool_calls(fenced, self.TOOLS)[0]["name"],
                         "get_weather")

    def test_parse_embedded_and_openai_style(self):
        text = ('Calling a tool now. {"tool_calls": [{"type": "function", '
                '"function": {"name": "get_time", "arguments": '
                '"{\\"tz\\": \\"UTC\\"}"}}]} Done.')
        self.assertEqual(api.parse_tool_calls(text, self.TOOLS),
                         [{"name": "get_time", "arguments": {"tz": "UTC"}}])

    def test_parse_anthropic_input_and_unknown_filtered(self):
        text = json.dumps({"tool_calls": [
            {"name": "get_date", "input": {"offset": 1}},
            {"name": "not_offered", "arguments": {}},
        ]})
        self.assertEqual(api.parse_tool_calls(text, self.TOOLS),
                         [{"name": "get_date", "arguments": {"offset": 1}}])

    def test_parse_no_calls(self):
        self.assertEqual(api.parse_tool_calls("Just an answer.", self.TOOLS),
                         [])
        self.assertEqual(api.parse_tool_calls("", self.TOOLS), [])


class FlattenTests(unittest.TestCase):
    def test_single_user_message_verbatim(self):
        prompt = api.flatten_messages(
            [{"role": "user", "content": "Hello there"}])
        self.assertEqual(prompt, "Hello there")

    def test_transcript_with_system_and_tool_result(self):
        prompt = api.flatten_messages([
            {"role": "system", "content": "Be brief."},
            {"role": "user", "content": "Weather?"},
            {"role": "tool", "name": "get_weather", "content": "Sunny"},
        ])
        self.assertIn("System:\nBe brief.", prompt)
        self.assertIn("User:\nWeather?", prompt)
        self.assertIn("Tool result (get_weather):\nSunny", prompt)

    def test_content_parts(self):
        prompt = api.flatten_messages([{
            "role": "user",
            "content": [{"type": "text", "text": "Describe this"},
                        {"type": "image_url",
                         "image_url": {"url": "https://example.invalid/x.png"}}],
        }])
        self.assertIn("Describe this", prompt)
        self.assertIn("Image attachment omitted", prompt)

    def test_responses_input_conversion(self):
        messages = api.responses_input_to_messages({"input": "Hi"})
        self.assertEqual(messages, [{"role": "user", "content": "Hi"}])
        messages = api.responses_input_to_messages({"input": [
            {"type": "message", "role": "user",
             "content": [{"type": "input_text", "text": "Hi"}]},
            {"type": "function_call", "call_id": "call_1",
             "name": "get_time", "arguments": "{}"},
            {"type": "function_call_output", "call_id": "call_1",
             "output": "12:00"},
        ]})
        self.assertEqual([m["role"] for m in messages],
                         ["user", "assistant", "tool"])


class ConfigTests(unittest.TestCase):
    def test_file_and_env_overrides(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "config.json"
            path.write_text(json.dumps({
                "cookie": "Cookie: SID=file-cookie",
                "xsrf_token": "file-xsrf",
                "gemini_bl": "file-bl",
                "auth_user": 1,
            }))
            config = api.load_config(path, environ={})
            self.assertEqual(config.cookie, "SID=file-cookie")
            self.assertEqual(config.xsrf_token, "file-xsrf")
            self.assertEqual(config.gemini_bl, "file-bl")
            self.assertEqual(config.auth_user, "1")

            config = api.load_config(path, environ={
                "GEMINIWEB_COOKIE": "SID=env-cookie",
                "GEMINIWEB_BL": "env-bl",
                "GEMINIWEB_AUTH_USER": "0",
            })
            self.assertEqual(config.cookie, "SID=env-cookie")
            self.assertEqual(config.gemini_bl, "env-bl")
            self.assertEqual(config.auth_user, "0")
            self.assertEqual(config.xsrf_token, "file-xsrf")

    def test_missing_file_and_redacted_repr(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = api.load_config(Path(tmp) / "missing.json", environ={
                "GEMINIWEB_COOKIE": "SAPISID=super-secret",
                "GEMINIWEB_XSRF_TOKEN": "also-secret",
            })
            self.assertTrue(config.cookie_configured)
            self.assertTrue(config.xsrf_configured)
            self.assertNotIn("super-secret", repr(config))
            self.assertNotIn("also-secret", repr(config))

    def test_invalid_auth_user(self):
        with self.assertRaises(api.ConfigError):
            api.load_config("/nonexistent/config.json",
                            environ={"GEMINIWEB_AUTH_USER": "me"})


class HttpTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.missing_config = str(Path(cls.tmp.name) / "missing.json")
        cls.server = api.make_server("127.0.0.1", 0)
        cls.port = cls.server.server_address[1]
        cls.thread = threading.Thread(target=cls.server.serve_forever,
                                      daemon=True)
        cls.thread.start()

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()
        cls.tmp.cleanup()

    def setUp(self):
        env_patcher = mock.patch.dict(os.environ, {
            "GEMINIWEB_CONFIG": self.missing_config,
            "GEMINIWEB_QUIET": "1",
        })
        env_patcher.start()
        self.addCleanup(env_patcher.stop)
        for key in ("GEMINIWEB_COOKIE", "GEMINIWEB_XSRF_TOKEN",
                    "GEMINIWEB_GEMINI_BL", "GEMINIWEB_BL",
                    "GEMINIWEB_AUTH_USER"):
            os.environ.pop(key, None)
        generate_patcher = mock.patch.object(api, "generate_text")
        self.generate = generate_patcher.start()
        self.addCleanup(generate_patcher.stop)
        self.generate.return_value = "Hello from Gemini"

    def request(self, method, path, payload=None):
        data = None
        headers = {}
        if payload is not None:
            data = json.dumps(payload).encode("utf-8")
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(
            f"http://127.0.0.1:{self.port}{path}", data=data,
            headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=10) as response:
                return response.status, response.read().decode("utf-8")
        except urllib.error.HTTPError as exc:
            return exc.code, exc.read().decode("utf-8")

    def configure_cookie(self):
        os.environ["GEMINIWEB_COOKIE"] = "SAPISID=fake; SID=fake"

    def test_health_and_models_without_cookie(self):
        status, body = self.request("GET", "/health")
        self.assertEqual(status, 200)
        self.assertEqual(json.loads(body), {
            "ok": True, "cookie_configured": False,
            "xsrf_configured": False})

        status, body = self.request("GET", "/v1/models")
        self.assertEqual(status, 200)
        ids = [m["id"] for m in json.loads(body)["data"]]
        self.assertEqual(ids, list(api.MODELS))

    def test_no_cookie_returns_clear_401(self):
        for path, payload in (
            ("/v1/chat/completions",
             {"messages": [{"role": "user", "content": "Hi"}]}),
            ("/v1/responses", {"input": "Hi"}),
            ("/v1/messages",
             {"max_tokens": 16,
              "messages": [{"role": "user", "content": "Hi"}]}),
        ):
            status, body = self.request("POST", path, payload)
            self.assertEqual(status, 401, path)
            self.assertIn("cookie is not configured", body)
            self.assertIn("GEMINIWEB_COOKIE", body)
        self.generate.assert_not_called()

    def test_chat_completion(self):
        self.configure_cookie()
        status, body = self.request("POST", "/v1/chat/completions", {
            "model": "gemini-3.1-pro@think=2",
            "messages": [{"role": "user", "content": "Hi"}],
        })
        self.assertEqual(status, 200)
        data = json.loads(body)
        self.assertEqual(data["model"], "gemini-3.1-pro")
        self.assertEqual(data["choices"][0]["message"]["content"],
                         "Hello from Gemini")
        self.assertEqual(data["choices"][0]["finish_reason"], "stop")
        prompt, spec, _config = self.generate.call_args.args
        self.assertEqual(prompt, "Hi")
        self.assertEqual((spec.mode, spec.think), (3, 2))

    def test_chat_completion_streaming(self):
        self.configure_cookie()
        status, body = self.request("POST", "/v1/chat/completions", {
            "stream": True,
            "messages": [{"role": "user", "content": "Hi"}],
        })
        self.assertEqual(status, 200)
        self.assertIn("data: [DONE]", body)
        deltas = []
        for line in body.splitlines():
            if line.startswith("data: {"):
                chunk = json.loads(line[len("data: "):])
                delta = chunk["choices"][0]["delta"]
                if "content" in delta:
                    deltas.append(delta["content"])
        self.assertEqual("".join(deltas), "Hello from Gemini")

    def test_chat_tool_calls(self):
        self.configure_cookie()
        self.generate.return_value = (
            '{"tool_calls": [{"name": "get_weather", '
            '"arguments": {"city": "Paris"}}]}')
        status, body = self.request("POST", "/v1/chat/completions", {
            "messages": [{"role": "user", "content": "Weather in Paris?"}],
            "tools": [{"type": "function",
                       "function": {"name": "get_weather",
                                    "parameters": {"type": "object"}}}],
        })
        self.assertEqual(status, 200)
        choice = json.loads(body)["choices"][0]
        self.assertEqual(choice["finish_reason"], "tool_calls")
        call = choice["message"]["tool_calls"][0]
        self.assertEqual(call["function"]["name"], "get_weather")
        self.assertEqual(json.loads(call["function"]["arguments"]),
                         {"city": "Paris"})
        # The prompt sent upstream must carry the tool instruction.
        prompt = self.generate.call_args.args[0]
        self.assertIn('"tool_calls"', prompt)

    def test_responses_basic_and_streaming(self):
        self.configure_cookie()
        status, body = self.request("POST", "/v1/responses", {
            "model": "gemini-auto", "instructions": "Be brief.",
            "input": "Hi",
        })
        self.assertEqual(status, 200)
        data = json.loads(body)
        self.assertEqual(data["object"], "response")
        self.assertEqual(data["output"][0]["content"][0]["text"],
                         "Hello from Gemini")

        status, body = self.request("POST", "/v1/responses", {
            "stream": True, "input": "Hi",
        })
        self.assertEqual(status, 200)
        self.assertIn("event: response.output_text.delta", body)
        self.assertIn("event: response.completed", body)

    def test_messages_basic_and_tool_use(self):
        self.configure_cookie()
        status, body = self.request("POST", "/v1/messages", {
            "model": "gemini-flash-lite", "max_tokens": 64,
            "system": "Be brief.",
            "messages": [{"role": "user", "content": "Hi"}],
        })
        self.assertEqual(status, 200)
        data = json.loads(body)
        self.assertEqual(data["type"], "message")
        self.assertEqual(data["content"],
                         [{"type": "text", "text": "Hello from Gemini"}])
        self.assertEqual(data["stop_reason"], "end_turn")

        self.generate.return_value = (
            '{"tool_calls": [{"name": "get_time", "arguments": {}}]}')
        status, body = self.request("POST", "/v1/messages", {
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "Time?"}],
            "tools": [{"name": "get_time",
                       "input_schema": {"type": "object"}}],
        })
        self.assertEqual(status, 200)
        data = json.loads(body)
        self.assertEqual(data["stop_reason"], "tool_use")
        self.assertEqual(data["content"][0]["type"], "tool_use")
        self.assertEqual(data["content"][0]["name"], "get_time")

    def test_unknown_model_and_route(self):
        self.configure_cookie()
        status, body = self.request("POST", "/v1/chat/completions", {
            "model": "nope",
            "messages": [{"role": "user", "content": "Hi"}],
        })
        self.assertEqual(status, 400)
        self.assertIn("Unknown model", body)

        status, _body = self.request("GET", "/v1/nope")
        self.assertEqual(status, 404)


if __name__ == "__main__":
    unittest.main()
