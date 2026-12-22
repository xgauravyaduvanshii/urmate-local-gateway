import json, sys, unittest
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
    def test_models(self): self.assertIn("auto", api.MODELS)
if __name__=="__main__": unittest.main()
