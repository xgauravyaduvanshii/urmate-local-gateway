# SDKs

Official clients for Urmate Local Gateway (`http://127.0.0.1:20200`):

| SDK | Path | Install (from repo) | Tests |
|---|---|---|---|
| JavaScript / TypeScript | `sdk/js/` | `npm install ./sdk/js` | `cd sdk/js && npm test` |
| Python ≥ 3.9 (stdlib only) | `sdk/python/` | `pip install ./sdk/python` | `python3 -m unittest discover -s sdk/python/tests -v` |

Both cover chat, responses, messages, embeddings, images, models and the
management API (providers, combos, keys, usage, logs, bridges), stream SSE,
and raise a typed `GatewayError`. Author: Gaurav Kumar Yadav
(gaurav@urmate.tech) · https://urmate.tech · MIT.
