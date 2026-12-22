import json, os, subprocess, sys, tempfile, types, unittest
from pathlib import Path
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
class CurlBootstrap(unittest.TestCase):
    """Auto-install of curl_cffi: pip + importer fully mocked, so the
    suite never touches the network or a real vendor dir."""
    def setUp(self):
        self._saved = (api._curl_requests, api._curl_state,
                       api._curl_source, api._curl_detail,
                       api._curl_thread, api._curl_attempted)
        api._curl_requests, api._curl_state = None, "missing"
        api._curl_source, api._curl_detail = "none", ""
        api._curl_thread, api._curl_attempted = None, False
        self._env = {k: os.environ.pop(k, None) for k in
                     ("CLAUDEWEB_NO_AUTO_INSTALL", "CLAUDEWEB_VENDOR_DIR",
                      "CLAUDEWEB_WHEELS_DIR", "CLAUDEWEB_CONFIG")}
        self.tmp = tempfile.TemporaryDirectory()
        self.vendor = Path(self.tmp.name) / "vendor"
        self.sentinel = object()
    def tearDown(self):
        if api._curl_thread is not None:
            api._curl_thread.join(10)
        (api._curl_requests, api._curl_state, api._curl_source,
         api._curl_detail, api._curl_thread,
         api._curl_attempted) = self._saved
        for k, v in self._env.items():
            os.environ.pop(k, None)
            if v is not None: os.environ[k] = v
        self.tmp.cleanup()
    def runner(self, outcomes):
        """Fake subprocess.run returning/raising queued outcomes."""
        calls = []
        def run(cmd, **kw):
            calls.append((list(cmd), kw))
            outcome = outcomes.pop(0) if outcomes else 0
            if isinstance(outcome, Exception): raise outcome
            if isinstance(outcome, tuple):
                return types.SimpleNamespace(returncode=outcome[0],
                                             stdout="", stderr=outcome[1])
            return types.SimpleNamespace(returncode=outcome,
                                         stdout="", stderr="")
        run.calls = calls
        return run
    def ensure(self, run, wheels=(None, 0), importer=None):
        return api.ensure_curl_cffi(
            wait_seconds=10, runner=run,
            importer=importer or (lambda target: self.sentinel),
            candidates=[self.vendor], wheels=wheels)
    def test_pypi_install_into_local_vendor_once(self):
        run = self.runner([0])
        self.assertTrue(self.ensure(run))
        self.assertIs(api._curl_requests, self.sentinel)
        self.assertEqual(api.curl_status(),
                         {"curl_cffi_available": True,
                          "curl_cffi_status": "available",
                          "curl_cffi_source": "pypi"})
        cmd, kw = run.calls[0]
        self.assertEqual(cmd[:3], [sys.executable, "-m", "pip"])
        self.assertIn("--target", cmd)
        self.assertEqual(cmd[cmd.index("--target") + 1], str(self.vendor))
        self.assertEqual(cmd[-1], "curl_cffi")
        self.assertNotIn("--no-index", cmd)
        self.assertIn("timeout", kw)  # bounded install
        # Once per process: a second call must not re-run pip.
        self.assertTrue(self.ensure(run))
        self.assertEqual(len(run.calls), 1)
    def test_bundled_wheels_install_offline_first(self):
        wheels = Path(self.tmp.name) / "wheels"; wheels.mkdir()
        run = self.runner([0])
        self.assertTrue(self.ensure(run, wheels=(wheels, 4)))
        self.assertEqual(api._curl_source, "bundled-wheels")
        cmd = run.calls[0][0]
        self.assertIn("--no-index", cmd)
        self.assertEqual(cmd[cmd.index("--find-links") + 1], str(wheels))
    def test_bundled_wheel_failure_falls_back_to_pypi(self):
        wheels = Path(self.tmp.name) / "wheels"; wheels.mkdir()
        run = self.runner([1, 0])  # wrong platform/python for wheels
        self.assertTrue(self.ensure(run, wheels=(wheels, 4)))
        self.assertEqual(api._curl_source, "pypi")
        self.assertEqual(len(run.calls), 2)
        self.assertNotIn("--no-index", run.calls[1][0])
    def test_install_failure_is_clear_and_not_retried(self):
        run = self.runner([1])
        self.assertFalse(self.ensure(run))
        self.assertEqual((api._curl_state, api._curl_detail),
                         ("failed", "pip-exit-1"))
        hint = api.cloudflare_hint()
        self.assertIn("auto-install failed (pip-exit-1)", hint)
        self.assertIn("pip install curl_cffi", hint)
        self.assertFalse(self.ensure(run))  # once per process
        self.assertEqual(len(run.calls), 1)
    def test_install_timeout(self):
        run = self.runner([subprocess.TimeoutExpired("pip", 180)])
        self.assertFalse(self.ensure(run))
        self.assertEqual((api._curl_state, api._curl_detail),
                         ("failed", "timeout"))
    def test_missing_pip_bootstraps_via_ensurepip(self):
        run = self.runner([(1, "No module named pip"), 0, 0])
        self.assertTrue(self.ensure(run))
        self.assertIn("ensurepip", run.calls[1][0])
        self.assertEqual(len(run.calls), 3)
    def test_opt_out_disables_install(self):
        os.environ["CLAUDEWEB_NO_AUTO_INSTALL"] = "1"
        run = self.runner([0])
        self.assertFalse(self.ensure(run))
        self.assertEqual(run.calls, [])
        self.assertEqual(api._curl_state, "disabled")
        self.assertIn("auto-install is disabled", api.cloudflare_hint())
    def test_already_available_skips_install(self):
        api._curl_requests = self.sentinel
        run = self.runner([0])
        self.assertTrue(self.ensure(run))
        self.assertEqual(run.calls, [])
    def test_import_failure_removes_partial_vendor_copy(self):
        def run(cmd, **kw):
            (self.vendor / "curl_cffi").mkdir(parents=True, exist_ok=True)
            return types.SimpleNamespace(returncode=0, stdout="", stderr="")
        self.assertFalse(self.ensure(run, importer=lambda target: None))
        self.assertEqual((api._curl_state, api._curl_detail),
                         ("failed", "import-failed"))
        self.assertFalse((self.vendor / "curl_cffi").exists())
    def test_no_writable_vendor_dir(self):
        blocker = Path(self.tmp.name) / "file"; blocker.write_text("x")
        run = self.runner([0])
        ok = api.ensure_curl_cffi(
            wait_seconds=10, runner=run,
            importer=lambda target: self.sentinel,
            candidates=[blocker / "vendor"], wheels=(None, 0))
        self.assertFalse(ok)
        self.assertEqual(api._curl_detail, "no-writable-vendor-dir")
        self.assertEqual(run.calls, [])
    def test_vendor_candidate_order(self):
        os.environ["CLAUDEWEB_VENDOR_DIR"] = str(Path(self.tmp.name) / "a")
        os.environ["CLAUDEWEB_CONFIG"] = str(
            Path(self.tmp.name) / "home" / "config.json")
        candidates = api._vendor_candidates()
        self.assertEqual(candidates[0], Path(self.tmp.name) / "a")
        self.assertEqual(candidates[1],
                         Path(self.tmp.name) / "home" / "vendor")
        self.assertEqual(candidates[2].name, "vendor")  # beside script
    def test_bundled_wheels_counted(self):
        wheels = Path(self.tmp.name) / "wheels"; wheels.mkdir()
        (wheels / "curl_cffi-0.1-cp310-abi3-win_amd64.whl").write_bytes(b"x")
        (wheels / "notes.txt").write_text("x")
        os.environ["CLAUDEWEB_WHEELS_DIR"] = str(wheels)
        self.assertEqual(api._bundled_wheels(), (wheels, 1))
        os.environ["CLAUDEWEB_WHEELS_DIR"] = str(Path(self.tmp.name) / "no")
        self.assertEqual(api._bundled_wheels(), (None, 0))
    def test_hint_while_installing(self):
        api._curl_state = "installing"
        self.assertIn("still auto-installing", api.cloudflare_hint())
if __name__=="__main__": unittest.main()
