# Contributing

Thanks for helping improve Urmate Local Gateway
(Gaurav Kumar Yadav · https://urmate.tech · MIT).

## Ground rules

- **Clean-room only**: original code, text, and assets. Do not copy code,
  docs, prompts, or config values from other gateway projects.
- **No secrets, ever**: no provider keys/tokens in code, tests, fixtures,
  or screenshots. `bash scripts/privacy-scan.sh` must pass.
- **Local-first defaults**: loopback bind, opt-in telemetry/capture,
  snapshot-before-write for anything touching another tool's config.
- Port is **20200**; model ids are `provider/model`; author credit stays
  Gaurav Kumar Yadav / urmate.tech.

## Dev setup

```bash
./scripts/dev.sh        # dashboard build + gateway on http://127.0.0.1:20200
cargo test --manifest-path crates/gateway/Cargo.toml
cd sdk/js && npm test
python3 -m unittest discover -s sdk/python/tests -v
```

## Making a change

1. Open an issue first for anything large (new provider family, bridge,
   protocol surface) so the shape can be agreed.
2. Keep PRs scoped; update docs (`docs/`, `docs-site/`, READMEs) and the
   skills pack (`skills/ulg/`) in the same PR when behaviour changes.
3. Adding a client bridge: add it to `bridges/clients.json`, create
   `bridges/<id>/` (README + template, snapshot/restore steps), run
   `scripts/generate-client-matrix.sh`, and commit the regenerated matrix.
4. Adding an SDK endpoint: mirror it in both SDKs with offline tests.
5. Fill in the PR template checklist — CI enforces the privacy scan,
   Rust tests, dashboard build, SDK tests, and matrix freshness.

## Releases

Maintainer-only: tag `v*`, CI builds multi-platform binaries with sha256
checksums. Signing/notarization steps live in `desktop/README.md`.

## Contribution flow

1. Fork the repository and create a branch.
2. Make your change with tests.
3. Open a pull request using the PR template.
4. A maintainer reviews and merges.
