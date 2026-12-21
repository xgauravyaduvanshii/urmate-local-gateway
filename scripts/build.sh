#!/usr/bin/env bash
set -e
(cd dashboard && npm ci && npm run build)
cargo build --release --manifest-path crates/gateway/Cargo.toml
echo 'Built: crates/gateway/target/release/ulg'
