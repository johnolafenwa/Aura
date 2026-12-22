#!/usr/bin/env bash
# Rust ships a matching wasm-ld, WASI startup object and libc.
set -euo pipefail
cd "$(dirname "$0")/.."
rustup target add wasm32-wasip1 wasm32-unknown-unknown
linker="$(rustc --print target-libdir)/../bin/gcc-ld/wasm-ld"
"$linker" --version
for target in wasm32-wasip1 wasm32-unknown-unknown; do
    cargo build --locked --release -p aura-runtime --target "$target"
done
