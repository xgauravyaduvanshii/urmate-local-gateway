#!/usr/bin/env bash
set -e
# Urmate Local Gateway installer — MIT (c) Gaurav Kumar Yadav
command -v cargo >/dev/null || { echo "Install Rust: https://rustup.rs"; exit 1; }
cargo build --release --manifest-path crates/gateway/Cargo.toml
mkdir -p "$HOME/.local/bin"
cp crates/gateway/target/release/ulg "$HOME/.local/bin/ulg"
echo "Installed ulg to ~/.local/bin — run: ulg start"
