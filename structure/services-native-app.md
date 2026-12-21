# Services, native, companion (services/, native/, app/)

Telemetry collector is opt-in, stdlib-only, and stores aggregates — never prompts or keys. native/ holds small Rust helpers where a process boundary is genuinely needed. app/ is the macOS SwiftUI menu-bar companion + widget scaffold; it only reads health/usage from loopback.

MIT © Gaurav Kumar Yadav · https://urmate.tech
