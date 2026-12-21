# Security model

Loopback by default; non-loopback requires auth. Two credentials (data plane vs management). Owner-only secret files, env-var secret references, masked display, SSRF-conscious outbound policy, privacy scan in CI. Telemetry and session capture are opt-in. See SECURITY.md for reporting.

MIT © Gaurav Kumar Yadav · https://urmate.tech
