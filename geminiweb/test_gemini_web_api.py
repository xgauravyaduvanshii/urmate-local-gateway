#!/usr/bin/env python3
"""Offline tests for the Gemini web sidecar.

No network access and no real cookie are required: upstream generation
is stubbed out for the HTTP tests. Run with:

    python3 -m unittest test_gemini_web_api -v
"""

from __future__ import annotations

import io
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
        self.assertEqual(inner[17], [[2]])  # medium thinking (Helium alias)
        self.assertEqual(inner[18], 0)
        self.assertEqual(inner[27], 1)
        self.assertEqual(inner[30], [4])
        self.assertEqual(inner[41], [2])
        self.assertEqual(inner[53], 0)
        self.assertEqual(inner[59], "test-uuid")
        self.assertEqual(inner[61], [])
        self.assertEqual(inner[68], 1)
        self.assertEqual(inner[79], 1)  # mode for Helium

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
                         "https://gemini.google.com/u/2/app")
        self.assertEqual(headers["X-Same-Domain"], "1")
        # Header account must match the /u/2/ URL account.
        self.assertEqual(headers["X-Goog-AuthUser"], "2")
        self.assertEqual(headers["Cookie"], "SAPISID=abc; SID=def")
        self.assertTrue(headers["Authorization"].startswith(
            "SAPISIDHASH 1700000000_"))

    def test_headers_default_account_and_page_variant(self):
        config = api.Config(cookie="SAPISID=abc; SID=def")
        headers = api.build_headers(config, timestamp=1700000000)
        # Browser sends x-goog-authuser: 0 for the default account.
        self.assertEqual(headers["X-Goog-AuthUser"], "0")
        self.assertEqual(headers["Referer"],
                         "https://gemini.google.com/app")
        page = api.build_headers(config, page=True)
        self.assertNotIn("Authorization", page)
        self.assertNotIn("Origin", page)
        self.assertNotIn("X-Same-Domain", page)
        self.assertNotIn("Content-Type", page)
        self.assertEqual(page["Cookie"], "SAPISID=abc; SID=def")
        self.assertIn("text/html", page["Accept"])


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
            "gemini-auto": (4, 2, False),
            "gemini-helium": (1, 2, False),
            "gemini-neon": (2, 4, True),
            "gemini-carbon": (3, 4, True),
        }
        self.assertEqual(set(api.MODELS), set(expected))
        for model_id, (mode, think, locked) in expected.items():
            spec = api.resolve_model(model_id)
            self.assertEqual((spec.mode, spec.think, spec.locked),
                             (mode, think, locked), model_id)
        self.assertEqual(api.MODELS["gemini-helium"].display_name, "Helium")
        self.assertIn("Everyday", api.MODELS["gemini-helium"].description
                      + api.MODELS["gemini-helium"].plan_badge)
        self.assertIn("locked", api.MODELS["gemini-neon"].plan_badge)
        self.assertIn("locked", api.MODELS["gemini-carbon"].plan_badge)

    def test_legacy_aliases_resolve_to_current_models(self):
        aliases = {
            "gemini-3.6-flash": "gemini-helium",
            "gemini-flash-lite": "gemini-helium",
            "gemini-3.5-flash-thinking": "gemini-neon",
            "gemini-3.1-pro": "gemini-carbon",
            "gemini-auto": "gemini-auto",
        }
        for alias, canonical in aliases.items():
            self.assertEqual(api.resolve_model(alias).id, canonical, alias)

    def test_thinking_levels(self):
        self.assertEqual(api.THINKING_LEVELS,
                         {"low": 0, "medium": 2, "high": 4})
        for name, value in api.THINKING_LEVELS.items():
            spec = api.resolve_model(f"gemini-helium@think={name}")
            self.assertEqual(spec.think, value, name)
            self.assertEqual(spec.thinking_level, name)
        # Numeric suffix and effort argument keep working; suffix wins.
        self.assertEqual(api.resolve_model("gemini-helium@think=7").think, 7)
        self.assertEqual(
            api.resolve_model("gemini-helium", effort="high").think, 4)
        self.assertEqual(
            api.resolve_model("gemini-helium@think=low",
                              effort="high").think, 0)
        self.assertEqual(api.extract_thinking_level(
            {"reasoning_effort": "low"}), 0)
        self.assertEqual(api.extract_thinking_level(
            {"reasoning": {"effort": "medium"}}), 2)
        self.assertEqual(api.extract_thinking_level(
            {"thinking": {"type": "enabled", "budget_tokens": 16000}}), 4)
        self.assertEqual(api.extract_thinking_level(
            {"thinking": {"type": "disabled"}}), 0)
        self.assertIsNone(api.extract_thinking_level({}))

    def test_default_and_unknown_model(self):
        self.assertEqual(api.resolve_model(None).id, "gemini-auto")
        self.assertEqual(api.resolve_model("").id, "gemini-auto")
        self.assertEqual(api.DEFAULT_MODEL, "gemini-auto")
        with self.assertRaises(api.InvalidRequestError):
            api.resolve_model("gemini-unknown")
        with self.assertRaises(api.InvalidRequestError):
            api.resolve_model("gemini-carbon@think=bogus")

    def test_model_metadata(self):
        meta = api.model_metadata(api.MODELS["gemini-neon"])
        self.assertEqual(meta["id"], "gemini-neon")
        self.assertTrue(meta["locked"])
        self.assertEqual(meta["thinking_levels"], ["low", "medium", "high"])
        self.assertIn("gemini-3.5-flash-thinking", meta["aliases"])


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
        health = json.loads(body)
        self.assertEqual(health["ok"], True)
        self.assertEqual(health["cookie_configured"], False)
        self.assertEqual(health["xsrf_configured"], False)
        self.assertEqual(health["default_model"], "gemini-auto")
        self.assertEqual(health["models"], list(api.MODELS))

        status, body = self.request("GET", "/v1/models")
        self.assertEqual(status, 200)
        entries = json.loads(body)["data"]
        self.assertEqual([m["id"] for m in entries], list(api.MODELS))
        neon = next(m for m in entries if m["id"] == "gemini-neon")
        self.assertTrue(neon["locked"])
        self.assertEqual(neon["thinking_levels"], ["low", "medium", "high"])

    def test_diagnostics_endpoint_names_only(self):
        os.environ["GEMINIWEB_COOKIE"] = (
            "SAPISID=secret-sap-value; SID=secret-sid-value; "
            "GMAIL_AT=secret-gmail-value")
        for path in ("/diagnostics", "/v1/diagnostics"):
            status, body = self.request("GET", path)
            self.assertEqual(status, 200, path)
            self.assertNotIn("secret-sap-value", body)
            self.assertNotIn("secret-sid-value", body)
            self.assertNotIn("secret-gmail-value", body)
            diag = json.loads(body)
            self.assertEqual(diag["cookie_count"], 2)
            self.assertEqual(diag["cookie_names"], ["SAPISID", "SID"])
            self.assertEqual(diag["dropped_cookie_names"], ["GMAIL_AT"])
            self.assertEqual(diag["sapisid_schemes"], ["SAPISIDHASH"])
            self.assertFalse(diag["xsrf_configured"])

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
            "model": "gemini-3.1-pro", "reasoning_effort": "medium",
            "messages": [{"role": "user", "content": "Hi"}],
        })
        self.assertEqual(status, 200)
        data = json.loads(body)
        self.assertEqual(data["model"], "gemini-carbon")  # alias resolved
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


class SessionRefreshTests(unittest.TestCase):
    """401/403 -> refresh XSRF/bl from the app page -> retry once."""

    BOOTSTRAP = ('<script>window.WIZ_global_data = '
                 '{"SNlM0e":"fresh-xsrf","cfb2h":"fresh-bl"};</script>')

    def setUp(self):
        patcher = mock.patch.dict(os.environ, {"GEMINIWEB_QUIET": "1"})
        patcher.start()
        self.addCleanup(patcher.stop)

    class FakeResponse:
        def __init__(self, body):
            self._body = body if isinstance(body, bytes) else body.encode()
        def __enter__(self):
            return self
        def __exit__(self, *args):
            pass
        def read(self):
            return self._body

    def make_client(self, outcomes, **config_kwargs):
        calls = []

        def opener(request, timeout=None):
            calls.append(request)
            outcome = outcomes[len(calls) - 1]
            if isinstance(outcome, int):  # HTTP error status
                raise urllib.error.HTTPError(
                    request.full_url, outcome, "error", {},
                    io.BytesIO(b"raw-upstream-secret-body"))
            return self.FakeResponse(outcome)

        config = api.Config(cookie="SAPISID=fake; SID=fake",
                            xsrf_token="stale-xsrf", gemini_bl="stale-bl",
                            **config_kwargs)
        return api.GeminiWebClient(config, opener=opener), calls

    def test_extract_bootstrap_tokens(self):
        self.assertEqual(api.extract_bootstrap_tokens(self.BOOTSTRAP),
                         ("fresh-xsrf", "fresh-bl"))
        self.assertEqual(api.extract_bootstrap_tokens("<html></html>"),
                         ("", ""))

    def test_401_refreshes_tokens_and_retries_once(self):
        client, calls = self.make_client(
            [401, self.BOOTSTRAP, make_frame(["Recovered answer"])])
        answer = client.generate("Hi", api.resolve_model("gemini-helium"))
        self.assertEqual(answer, "Recovered answer")
        self.assertEqual([c.get_method() for c in calls],
                         ["POST", "GET", "POST"])
        self.assertIn("/app", calls[1].full_url)
        retry_form = urllib.parse.parse_qs(calls[2].data.decode())
        self.assertEqual(retry_form["at"], ["fresh-xsrf"])
        retry_query = urllib.parse.parse_qs(
            urllib.parse.urlparse(calls[2].full_url).query)
        self.assertEqual(retry_query["bl"], ["fresh-bl"])
        # Cookie is unchanged and never appears in any message.
        self.assertEqual(calls[2].headers.get("Cookie"),
                         "SAPISID=fake; SID=fake")

    def test_second_401_gives_resync_hint_without_raw_body(self):
        # Primary: POST 403, refresh, POST 401. Then each other account
        # index is probed once (app page = sign-in, so no POST).
        signin = "<html>sign in</html>"
        client, calls = self.make_client(
            [403, self.BOOTSTRAP, 401, signin, signin, signin, signin])
        with self.assertRaises(api.SessionExpiredError) as ctx:
            client.generate("Hi", api.resolve_model("gemini-auto"))
        self.assertEqual(ctx.exception.status, 401)
        self.assertEqual(ctx.exception.code, "session_expired")
        self.assertIn("Re-sync", ctx.exception.message)
        self.assertIn("extension", ctx.exception.message)
        self.assertNotIn("raw-upstream-secret-body", ctx.exception.message)
        self.assertNotIn("stale-xsrf", ctx.exception.message)
        self.assertEqual([c.get_method() for c in calls],
                         ["POST", "GET", "POST",
                          "GET", "GET", "GET", "GET"])
        probed = [c.full_url for c in calls[3:]]
        self.assertIn("/u/0/app", probed[0])
        self.assertIn("/u/3/app", probed[-1])

    def test_refresh_without_tokens_does_not_retry_same_account(self):
        signin = "<html>sign in</html>"
        client, calls = self.make_client(
            [401, signin, signin, signin, signin, signin])
        with self.assertRaises(api.SessionExpiredError):
            client.generate("Hi", api.resolve_model("gemini-auto"))
        # One POST total: no retry without fresh tokens, and variants
        # with no signed-in page are never POSTed to.
        self.assertEqual([c.get_method() for c in calls],
                         ["POST", "GET", "GET", "GET", "GET", "GET"])

    def test_missing_tokens_are_fetched_before_first_request(self):
        calls = []
        outcomes = [self.BOOTSTRAP, make_frame(["First try"])]

        def opener(request, timeout=None):
            calls.append(request)
            return self.FakeResponse(outcomes[len(calls) - 1])

        client = api.GeminiWebClient(
            api.Config(cookie="SAPISID=fake; SID=fake"), opener=opener)
        self.assertEqual(
            client.generate("Hi", api.resolve_model("gemini-auto")),
            "First try")
        self.assertEqual([c.get_method() for c in calls], ["GET", "POST"])
        form = urllib.parse.parse_qs(calls[1].data.decode())
        self.assertEqual(form["at"], ["fresh-xsrf"])

    def test_other_http_errors_are_not_retried_or_dumped(self):
        client, calls = self.make_client([500])
        with self.assertRaises(api.UpstreamError) as ctx:
            client.generate("Hi", api.resolve_model("gemini-auto"))
        self.assertEqual(ctx.exception.status, 502)
        self.assertIn("HTTP 500", ctx.exception.message)
        self.assertNotIn("raw-upstream-secret-body", ctx.exception.message)
        self.assertEqual(len(calls), 1)



class CookieNormalizeTests(unittest.TestCase):
    def test_unrelated_service_cookies_dropped_core_kept(self):
        header, dropped, duplicates = api.normalize_cookie_header(
            "SAPISID=sap; SID=sid; __Secure-1PSID=p1; "
            "__Secure-1PSIDTS=ts; GMAIL_AT=gmail-xsrf; COMPASS=mail; "
            "ACCOUNT_CHOOSER=chooser; NID=nid")
        names = api.cookie_names(header)
        self.assertIn("SAPISID", names)
        self.assertIn("__Secure-1PSIDTS", names)
        self.assertIn("NID", names)
        self.assertNotIn("GMAIL_AT", names)
        self.assertNotIn("COMPASS", names)
        self.assertEqual(set(dropped), {"GMAIL_AT", "COMPASS"})
        self.assertEqual(duplicates, ())

    def test_duplicate_first_wins_and_empty_dropped(self):
        header, dropped, duplicates = api.normalize_cookie_header(
            "SAPISID=first; SAPISID=second; SID=; HSID=h")
        self.assertEqual(api.parse_cookie_value(header, "SAPISID"), "first")
        self.assertEqual(duplicates, ("SAPISID",))
        self.assertEqual(dropped, ("SID",))

    def test_unknown_only_header_is_not_emptied(self):
        header, dropped, _ = api.normalize_cookie_header(
            "SOME_COOKIE=a; OTHER=b")
        self.assertEqual(api.cookie_names(header), ["OTHER", "SOME_COOKIE"])
        self.assertEqual(dropped, ())

    def test_config_normalizes_and_records_names_only(self):
        config = api.Config(
            cookie="SAPISID=secret-sap; GMAIL_AT=secret-gmail; SID=s")
        self.assertNotIn("GMAIL_AT", config.cookie)
        self.assertEqual(config.dropped_cookie_names, ("GMAIL_AT",))
        self.assertNotIn("secret-sap", repr(config))
        self.assertNotIn("secret-gmail", repr(config))


class AuthorizationVariantTests(unittest.TestCase):
    COOKIE = ("SAPISID=sap-value; __Secure-1PAPISID=one-value; "
              "__Secure-3PAPISID=three-value; SID=s")

    def test_all_three_schemes_signed_against_gemini_origin(self):
        import hashlib
        header = api.authorization_header(self.COOKIE, timestamp=1700000000)
        parts = header.split(" ")
        self.assertEqual([parts[i] for i in (0, 2, 4)],
                         ["SAPISIDHASH", "SAPISID1PHASH", "SAPISID3PHASH"])
        for index, value in ((1, "sap-value"), (3, "one-value"),
                             (5, "three-value")):
            expected = hashlib.sha1(
                f"1700000000 {value} https://gemini.google.com"
                .encode()).hexdigest()
            self.assertEqual(parts[index], f"1700000000_{expected}")
            # The www.google.com origin must NOT be what was signed.
            wrong = hashlib.sha1(
                f"1700000000 {value} https://www.google.com"
                .encode()).hexdigest()
            self.assertNotEqual(parts[index], f"1700000000_{wrong}")

    def test_missing_sapisid_still_signs_with_1p_3p(self):
        header = api.authorization_header(
            "__Secure-1PAPISID=one; __Secure-3PAPISID=three",
            timestamp=1700000000)
        self.assertTrue(header.startswith("SAPISID1PHASH "))
        self.assertIn("SAPISID3PHASH ", header)
        self.assertEqual(
            api.sapisid_schemes_present("__Secure-3PAPISID=three"),
            ["SAPISID3PHASH"])
        self.assertIsNone(api.authorization_header("SID=s"))


class AuthUserDerivationTests(unittest.TestCase):
    def test_derive_from_url(self):
        self.assertEqual(api.derive_auth_user_from_url(
            "https://gemini.google.com/u/1/app"), "1")
        self.assertEqual(api.derive_auth_user_from_url(
            "https://gemini.google.com/u/12/app/abc"), "12")
        self.assertEqual(api.derive_auth_user_from_url(
            "https://gemini.google.com/app"), "")
        self.assertEqual(api.derive_auth_user_from_url(
            "https://gemini.google.com/app?authuser=2"), "2")
        self.assertEqual(api.derive_auth_user_from_url(""), "")

    def test_candidates_order_and_opt_out(self):
        self.assertEqual(
            api.auth_user_candidates(api.Config(auth_user="1")),
            ["1", "", "0", "2", "3"])
        self.assertEqual(api.auth_user_candidates(api.Config()),
                         ["", "0", "1", "2", "3"])
        self.assertEqual(
            api.auth_user_candidates(api.Config(auth_user="1"),
                                     try_variants=False), ["1"])

    def test_load_config_camelcase_tab_url_and_sid(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "config.json"
            path.write_text(json.dumps({
                "cookie": "SAPISID=sap; SID=s",
                "xsrfToken": "x", "geminiBl": "bl", "geminiSid": "sid-1",
                "tab_url": "https://gemini.google.com/u/2/app",
            }))
            config = api.load_config(path, environ={})
            self.assertEqual(config.auth_user, "2")
            self.assertEqual(config.gemini_sid, "sid-1")
            self.assertTrue(config.sid_configured)
            self.assertNotIn("sid-1", repr(config))

            path.write_text(json.dumps({"authUser": "3"}))
            self.assertEqual(api.load_config(path, environ={}).auth_user,
                             "3")


class BootstrapSessionTests(unittest.TestCase):
    HTML = ('{"SNlM0e":"xsrf-1","cfb2h":"bl-1","FdrFJe":"sid-1"}')

    def test_extracts_xsrf_bl_and_sid_together(self):
        self.assertEqual(api.extract_bootstrap_session(self.HTML), {
            "xsrf_token": "xsrf-1", "gemini_bl": "bl-1",
            "gemini_sid": "sid-1"})
        self.assertEqual(api.extract_bootstrap_tokens(self.HTML),
                         ("xsrf-1", "bl-1"))

    def test_stream_generate_url_includes_f_sid(self):
        config = api.Config(cookie="SAPISID=s", gemini_bl="bl-1",
                            gemini_sid="sid-1", auth_user="1")
        url = api.build_stream_generate_url(config, now_ms=1000000)
        query = urllib.parse.parse_qs(urllib.parse.urlparse(url).query)
        self.assertEqual(query["bl"], ["bl-1"])
        self.assertEqual(query["f.sid"], ["sid-1"])
        self.assertIn("/u/1/_/BardChatUi/", url)


class DiagnosticsTests(unittest.TestCase):
    def test_names_counts_flags_only_never_values(self):
        config = api.Config(
            cookie=("SAPISID=secret-sap; __Secure-1PAPISID=secret-1p; "
                    "SID=secret-sid; GMAIL_AT=secret-gmail"),
            xsrf_token="secret-xsrf", gemini_bl="bl-1",
            gemini_sid="secret-fsid")
        diag = api.diagnostics(config)
        blob = json.dumps(diag)
        for secret in ("secret-sap", "secret-1p", "secret-sid",
                       "secret-gmail", "secret-xsrf", "secret-fsid"):
            self.assertNotIn(secret, blob)
        self.assertEqual(diag["cookie_count"], 3)
        self.assertIn("SAPISID", diag["cookie_names"])
        self.assertEqual(diag["dropped_cookie_names"], ["GMAIL_AT"])
        self.assertEqual(diag["sapisid_schemes"],
                         ["SAPISIDHASH", "SAPISID1PHASH"])
        self.assertIn("__Secure-1PSIDTS", diag["core_cookies_missing"])
        self.assertTrue(diag["xsrf_configured"])
        self.assertTrue(diag["gemini_sid_configured"])
        self.assertEqual(diag["auth_user_candidates"],
                         ["", "0", "1", "2", "3"])
        self.assertTrue(any("auth_user is not set" in hint
                            for hint in diag["hints"]))

    def test_missing_sapisid_hint(self):
        diag = api.diagnostics(api.Config(cookie="SID=s; HSID=h"))
        self.assertTrue(any("No SAPISID-family" in hint
                            for hint in diag["hints"]))


class AuthVariantClientTests(unittest.TestCase):
    """401 on the synced account -> try other indices with own tokens."""

    def setUp(self):
        patcher = mock.patch.dict(os.environ, {"GEMINIWEB_QUIET": "1"})
        patcher.start()
        self.addCleanup(patcher.stop)

    class FakeResponse:
        def __init__(self, body, url=""):
            self._body = body if isinstance(body, bytes) else body.encode()
            self._url = url
        def __enter__(self):
            return self
        def __exit__(self, *args):
            pass
        def read(self):
            return self._body
        def geturl(self):
            return self._url

    def make_client(self, outcomes, **config_kwargs):
        calls = []

        def opener(request, timeout=None):
            calls.append(request)
            outcome = outcomes[len(calls) - 1]
            if isinstance(outcome, int):
                raise urllib.error.HTTPError(
                    request.full_url, outcome, "error", {},
                    io.BytesIO(b"raw-upstream-secret-body"))
            if isinstance(outcome, tuple):
                return self.FakeResponse(outcome[0], url=outcome[1])
            return self.FakeResponse(outcome)

        config = api.Config(
            cookie="SAPISID=fake; __Secure-1PAPISID=fake1; SID=fake",
            xsrf_token="stale-xsrf", gemini_bl="stale-bl", **config_kwargs)
        return api.GeminiWebClient(config, opener=opener), calls

    @staticmethod
    def bootstrap(tag):
        return ('{"SNlM0e":"xsrf-%s","cfb2h":"bl-%s","FdrFJe":"sid-%s"}'
                % (tag, tag, tag))

    def test_variant_account_succeeds_with_its_own_tokens(self):
        signin = "<html>sign in</html>"
        client, calls = self.make_client([
            401,                      # POST default, stale tokens
            self.bootstrap("default"),  # refresh default
            401,                      # POST default, fresh tokens
            signin,                   # /u/0/app: not usable, skip POST
            self.bootstrap("one"),    # /u/1/app tokens
            make_frame(["Answer from account 1"]),  # POST /u/1/
        ])
        answer = client.generate("Hi", api.resolve_model("gemini-auto"))
        self.assertEqual(answer, "Answer from account 1")
        self.assertEqual(client.config.auth_user, "1")
        last = calls[-1]
        self.assertIn("/u/1/_/BardChatUi/", last.full_url)
        query = urllib.parse.parse_qs(
            urllib.parse.urlparse(last.full_url).query)
        self.assertEqual(query["bl"], ["bl-one"])
        self.assertEqual(query["f.sid"], ["sid-one"])
        form = urllib.parse.parse_qs(last.data.decode())
        self.assertEqual(form["at"], ["xsrf-one"])
        self.assertEqual(last.headers.get("X-goog-authuser"), "1")
        self.assertEqual(last.headers.get("Referer"),
                         "https://gemini.google.com/u/1/app")
        # Default-account tokens were never sent to /u/1/.
        self.assertNotIn("xsrf-default", last.data.decode())

    def test_redirect_adopts_real_account_index(self):
        # No synced tokens: pre-refresh GET /app redirects to /u/2/app,
        # so the first POST must already target account 2.
        calls = []
        outcomes = [
            (self.bootstrap("two"), "https://gemini.google.com/u/2/app"),
            make_frame(["Answer from account 2"]),
        ]

        def opener(request, timeout=None):
            calls.append(request)
            outcome = outcomes[len(calls) - 1]
            if isinstance(outcome, tuple):
                return self.FakeResponse(outcome[0], url=outcome[1])
            return self.FakeResponse(outcome)

        client = api.GeminiWebClient(
            api.Config(cookie="SAPISID=fake; SID=fake"), opener=opener)
        answer = client.generate("Hi", api.resolve_model("gemini-auto"))
        self.assertEqual(answer, "Answer from account 2")
        self.assertEqual(client.config.auth_user, "2")
        self.assertIn("/u/2/_/BardChatUi/", calls[1].full_url)
        query = urllib.parse.parse_qs(
            urllib.parse.urlparse(calls[1].full_url).query)
        self.assertEqual(query["f.sid"], ["sid-two"])

    def test_variants_can_be_disabled(self):
        client, calls = self.make_client(
            [401, self.bootstrap("default"), 401], auth_user="1")
        client.try_auth_variants = False
        with self.assertRaises(api.SessionExpiredError) as ctx:
            client.generate("Hi", api.resolve_model("gemini-auto"))
        self.assertEqual(len(calls), 3)
        self.assertIn("Auth account index/indices tried: 1",
                      ctx.exception.message)

if __name__ == "__main__":
    unittest.main()
