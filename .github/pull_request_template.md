## What & why

<!-- One or two sentences. Link the issue if there is one. -->

## Checklist

- [ ] `bash scripts/privacy-scan.sh` passes (no secrets, no foreign branding)
- [ ] SDK tests pass if `sdk/` changed (`cd sdk/js && npm test`; `python3 -m unittest discover -s sdk/python/tests`)
- [ ] Client matrix regenerated if `bridges/clients.json` changed (`scripts/generate-client-matrix.sh`)
- [ ] Docs updated (`docs/`, `docs-site/`, or the relevant README)
- [ ] No provider keys, tokens, or personal paths in code, tests, or fixtures
- [ ] Port references use 20200; author credit stays Gaurav Kumar Yadav / urmate.tech
