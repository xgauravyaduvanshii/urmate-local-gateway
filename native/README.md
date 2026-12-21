# Native helpers

Small Rust helper binaries for jobs that genuinely need a separate process
boundary (sandboxed child-process running, protocol bridging,
remote-workspace execution). MIT © Gaurav Kumar Yadav · https://urmate.tech

Rules:
- Helpers never read provider keys or `~/.urmate-gateway/config.json`;
  the gateway passes explicit, minimal arguments.
- Loopback by default; non-loopback targets need an explicit flag + auth.
- Each helper mode ships with tests; `cargo test --manifest-path native/Cargo.toml`.

Current scaffold: `ulg-helper` (`--version`, `ping`) + loopback guard in
the library. Build: `cargo build --release --manifest-path native/Cargo.toml`.
