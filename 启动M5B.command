#!/bin/sh
# Keep the daemon in the foreground of this terminal session, independent of the webview.
set -eu
cd "$(dirname "$0")"
export LW_HOME="$PWD/.local/m5b"
mkdir -p "$PWD/.local"
bin="$PWD/artifacts/m5b"
app="$bin/Legal Workbench.app/Contents/MacOS/lw-desktop"
if [ ! -x "$bin/lw" ] || [ ! -x "$bin/lw-daemon" ] || [ ! -x "$app" ]; then
    echo '当前目录缺少本机调试包，请先运行 ./scripts/package-m5b.sh'
    exit 1
fi
if "$bin/lw" status >/dev/null 2>&1; then
    exec "$app"
fi
"$bin/lw-daemon" --offline &
daemon=$!
stop_engine() {
    kill -TERM "$daemon" 2>/dev/null || true
    wait "$daemon" 2>/dev/null || true
}
trap stop_engine EXIT
trap 'exit 0' INT TERM HUP
attempt=0
until "$bin/lw" status >/dev/null 2>&1; do
    attempt=$((attempt + 1))
    if [ "$attempt" -ge 60 ] || ! kill -0 "$daemon" 2>/dev/null; then
        echo '引擎未能启动，请检查上方错误和数据目录权限。'
        exit 1
    fi
    sleep 0.1
done
"$bin/lw" status
"$bin/lw" doctor --verify-ledger || echo '账本核验异常，请在窗口查看。'
echo '本机引擎已启动。关闭工作台窗口后引擎继续运行，在本终端按 Ctrl+C 停止。'
"$app" &
wait "$daemon" || true
trap - EXIT
