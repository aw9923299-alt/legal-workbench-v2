#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
. ./scripts/env.sh
export CARGO_NET_OFFLINE=true npm_config_offline=true
export LW_HOME="$PWD/.local/tmp/verify-isolation"
sh -n scripts/staging-check.sh
cargo fmt --all -- --check
python3 scripts/boundaries.py
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
cargo test --workspace --locked --offline
cargo build --workspace --locked --offline
cargo build -p lw-daemon --example offline --locked --offline
python3 scripts/smoke.py
npm run typecheck
npm test
npm run build
LW_SUITE=m4 ./scripts/e2e-m3.sh
./scripts/e2e-m5b.sh
cargo build -p lw-desktop --features custom-protocol --locked --offline
