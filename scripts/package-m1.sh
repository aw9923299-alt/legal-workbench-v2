#!/bin/sh
# Local debugging only. No certificate selection, global installation or LaunchAgent.
set -eu
cd "$(dirname "$0")/.."
. ./scripts/env.sh
export CARGO_NET_OFFLINE=true npm_config_offline=true
cargo build --locked --offline -p lw-cli -p lw-daemon
tauri build --debug --no-sign --bundles app --config '{"bundle":{"active":true}}'
mkdir -p artifacts/m1
ditto "target/debug/bundle/macos/Legal Workbench.app" "artifacts/m1/Legal Workbench.app"
cp -p target/debug/lw target/debug/lw-daemon artifacts/m1/
