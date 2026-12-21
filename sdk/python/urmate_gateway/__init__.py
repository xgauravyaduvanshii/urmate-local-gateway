"""Urmate Local Gateway Python SDK — MIT (c) Gaurav Kumar Yadav, https://urmate.tech"""
import json, urllib.request
class GatewayClient:
    def __init__(self, base_url="http://127.0.0.1:20200", api_key=""):
        self.base_url = base_url.rstrip("/"); self.api_key = api_key
    def _req(self, path, body=None):
        req = urllib.request.Request(self.base_url+path, data=json.dumps(body).encode() if body else None,
            headers={"Content-Type":"application/json", **({"Authorization":f"Bearer {self.api_key}"} if self.api_key else {})})
        with urllib.request.urlopen(req) as r: return json.loads(r.read())
    def health(self): return self._req("/healthz")
    def models(self): return self._req("/v1/models")
    def chat(self, model, messages, **kw): return self._req("/v1/chat/completions", {"model":model,"messages":messages,**kw})
    def responses(self, **body): return self._req("/v1/responses", body)
    def messages(self, **body): return self._req("/v1/messages", body)
