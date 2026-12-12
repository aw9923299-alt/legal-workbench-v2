#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
. ./scripts/env.sh
export CARGO_NET_OFFLINE=true npm_config_offline=true
export PW_BIN="${PW_BIN:-$HOME/Library/Caches/ms-playwright/chromium_headless_shell-1243/chrome-headless-shell-mac-arm64/chrome-headless-shell}"
test -x "$PW_BIN"
mkdir -p "artifacts/ui-upgrade/after/m5b/${LW_SUITE:-m3}"
cargo build --locked --offline -p lw-daemon --example offline -p lw-cli --bins
python3 -m http.server 1429 -b 127.0.0.1 -d apps/web/dist >.local/e2e-server.log 2>&1 &
web=$!
stop_e2e() {
  if [ -n "${daemon:-}" ]; then kill "$daemon" 2>/dev/null || true; wait "$daemon" 2>/dev/null || true; fi
  kill "$web" 2>/dev/null || true
  wait "$web" 2>/dev/null || true
}
trap stop_e2e EXIT
for width in ${WIDTHS:-1440 1024 390}; do
  temp=$(mktemp -d "$PWD/.local/tmp/m3.XXXXXX")
  export LW_HOME="$temp/state"
  target/debug/examples/offline --synthetic-pdf &
  daemon=$!
  until target/debug/lw status >/dev/null 2>&1; do kill -0 "$daemon"; sleep 0.1; done
  kill -0 "$web"
  cp fixtures/synthetic_corpus_v1/公司制度/01-*.md "$LW_HOME/vault/workspace/dropzone/"
  id=$(target/debug/lw kb import 01-合作与采购合同审查规范.md | python3 -c 'import sys,json;print(json.load(sys.stdin)["changed"]["version"]["meta"]["version_id"])')
  target/debug/lw kb verify "$id" --category company_policy --from 2024-01-01 --by 合成核验 >/dev/null
  target/debug/lw opinion run contract_review 合成演示 责任上限 >/dev/null
  target/debug/lw kb import 合成页.pdf >/dev/null
  if [ "${LW_SUITE:-m3}" = m4 ]; then
    export LW_PROOF_TEST="$temp/checkpoints"
    target/debug/lw checkpoint create "$LW_PROOF_TEST" >/dev/null
    target/debug/lw kb import 合成合同.docx >/dev/null
  fi
  node scripts/e2e-m3.mjs "$width"
  kill "$daemon"; wait "$daemon"; unset daemon
  rm -r "$temp"
done
