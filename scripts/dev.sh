#!/usr/bin/env bash
set -e
(cd dashboard && npm install && npm run build)
cargo run --manifest-path crates/gateway/Cargo.toml -- start
