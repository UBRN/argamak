#!/bin/sh
# Builds the core for the web page into web/argamak.wasm. Needs the Rust target
# wasm32-unknown-unknown (`rustup target add wasm32-unknown-unknown`). More arguments go to cargo.
set -eu
cd "$(dirname "$0")/.."
target=wasm32-unknown-unknown
cargo rustc --locked --release --lib --crate-type cdylib --target "$target" "$@"
cp "${CARGO_TARGET_DIR:-target}/$target/release/argamak.wasm" web/argamak.wasm
