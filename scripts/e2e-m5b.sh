#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
. ./scripts/env.sh
export CARGO_NET_OFFLINE=true npm_config_offline=true
export PW_BIN="${PW_BIN:-$HOME/Library/Caches/ms-playwright/chromium_headless_shell-1243/chrome-headless-shell-mac-arm64/chrome-headless-shell}"
test -x "$PW_BIN"
mkdir -p "artifacts/ui-upgrade/after/m5b"
cargo build --locked --offline -p lw-daemon --example offline -p lw-cli --bins
python3 -m http.server 1431 -b 127.0.0.1 -d apps/web/dist >.local/e2e-m5b-server.log 2>&1 &
web=$!
stop_e2e() {
  if [ -n "${daemon:-}" ]; then kill "$daemon" 2>/dev/null || true; wait "$daemon" 2>/dev/null || true; fi
  kill "$web" 2>/dev/null || true
  wait "$web" 2>/dev/null || true
}
trap stop_e2e EXIT
for width in ${WIDTHS:-1440 1024 390}; do
  temp=$(mktemp -d "$PWD/.local/tmp/m5.XXXXXX")
  export LW_HOME="$temp/state"
  target/debug/examples/offline --synthetic-pdf --m5-stress &
  daemon=$!
  until target/debug/lw status >/dev/null 2>&1; do kill -0 "$daemon"; sleep 0.1; done
  kill -0 "$web"
  node scripts/e2e-m5b.mjs "$width"
  kill "$daemon"; wait "$daemon"; unset daemon
  rm -r "$temp"
done
