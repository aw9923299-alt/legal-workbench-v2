#!/bin/sh
# Manual opt-in only. No invocation from verify.sh, smoke or unit tests.
set -eu
cd "$(dirname "$0")/.."
umask 077
: "${HOME:?missing HOME}"
root="$HOME/.lw-v2-staging"
if [ "${LW_HOME-$root}" != "$root" ] || [ -L "$root" ]; then
  echo "拒绝联调。仅允许独立的 $root，禁止符号链接。" >&2
  exit 2
fi
export LW_HOME="$root"
unset LW_RUNTIME LW_ENABLE_FEISHU_SEND LW_CALENDAR
case "${1-}" in
 keychain|notify|touchid|codex|checkpoint-key|redline-open) [ "$#" -eq 1 ] || exit 2 ;;
 ocr) [ "$#" -eq 2 ] && [ -f "$2" ] && [ ! -L "$2" ] || exit 2 ;;
 feishu) [ "$#" -eq 2 ] && [ -n "$2" ] || exit 2 ;;
 *) echo '用法 staging-check.sh keychain | notify | touchid | ocr <合成文件> | feishu <oc_测试会话> | codex | checkpoint-key | redline-open' >&2; exit 2 ;;
esac
if [ ! -d "$root" ]; then mkdir -m 700 "$root"; fi
test "$(cd "$root" && pwd -P)" = "$root"
engine="$PWD/artifacts/m4/LWEngine.app/Contents/MacOS/lw-daemon"
test -x "$engine" || { echo '请先运行 scripts/package-m4.sh' >&2; exit 1; }
export LW_STAGING_DESKTOP="$PWD/artifacts/m4/Legal Workbench.app/Contents/MacOS/lw-desktop"
exec "$engine" --staging "$@"
