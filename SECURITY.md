# Security Policy

Urmate Local Gateway is local-first software that holds provider API keys,
so its security posture matters. Author: Gaurav Kumar Yadav
(gaurav@urmate.tech) · https://urmate.tech

## Reporting a vulnerability

Please report privately — do **not** open a public issue:

- GitHub: Security → Report a vulnerability (private advisory) on
  https://github.com/xgauravyaduvanshii/urmate-local-gateway
- Email: gaurav@urmate.tech with subject `SECURITY: urmate-local-gateway`

Include version (`ulg --version`), OS, reproduction steps, and impact.
Never include real provider keys or a raw config file; masked
`scripts/diagnostics.sh` output is safe after review. Expect an
acknowledgement within a few days; fixes ship in a patch release with
credit unless you prefer anonymity.

## Supported versions

The latest release line receives security fixes. Older lines are
best-effort; upgrading is the recommended remediation.

## Design commitments

- Binds `127.0.0.1:20200` by default; non-loopback exposure requires auth
  and is an explicit operator choice (Docker publishes loopback-only).
- Two credentials: gateway API keys (data plane) vs admin credential
  (management). Key secrets are shown once and stored masked/hashed at rest
  where applicable; provider keys live in an owner-only config file or
  `${VAR}` env references and are never logged.
- Client-config bridges snapshot before writing and restore byte-for-byte;
  drift is surfaced, never silently overwritten.
- Telemetry and session capture are opt-in; the collector rejects
  secret-shaped or free-text fields.
- CI runs `scripts/privacy-scan.sh` (secret shapes, foreign branding,
  personal paths) on every push/PR.
- If a key ever leaks (commit, screenshot, log), treat it as compromised:
  revoke/rotate it at the provider first, then clean up.
