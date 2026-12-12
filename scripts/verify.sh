#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
. ./scripts/env.sh
export CARGO_NET_OFFLINE=true npm_config_offline=true
cargo fmt --all -- --check
python3 scripts/boundaries.py
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
cargo test --workspace --locked --offline
cargo build --workspace --locked --offline
cargo build -p lw-daemon --example offline --locked --offline
python3 scripts/smoke.py
npm test
npm run build
cargo build -p lw-desktop --features custom-protocol --locked --offline
