#!/bin/sh
# Local debugging only. No certificate selection, global installation or LaunchAgent.
set -eu
cd "$(dirname "$0")/.."
. ./scripts/env.sh
export CARGO_NET_OFFLINE=true npm_config_offline=true LW_HOME="$PWD/.local/m5"
cargo build --locked --offline -p lw-cli -p lw-daemon -p lw-sim
tauri build --debug --no-sign --bundles app --config '{"bundle":{"active":true}}'
mkdir -p artifacts/m5
ditto "target/debug/bundle/macos/Legal Workbench.app" "artifacts/m5/Legal Workbench.app"
cp -p target/debug/lw target/debug/lw-daemon artifacts/m5/
cp -p target/debug/lw-sim artifacts/m5/
agent="artifacts/m5/LWEngine.app/Contents"
mkdir -p "$agent/MacOS" "$agent/Resources"
cp -p target/debug/lw-daemon "$agent/MacOS/"
cp config/cn-holidays.json "$agent/Resources/"
cat > "$agent/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.legal-workbench.v2.engine</string>
<key>CFBundleExecutable</key><string>lw-daemon</string>
<key>CFBundleName</key><string>LWEngine</string>
<key>CFBundleVersion</key><string>5</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
plutil -lint "$agent/Info.plist"
./artifacts/m5/lw daemon render-launchd | plutil -lint -
file "$agent/MacOS/lw-daemon" "artifacts/m5/Legal Workbench.app/Contents/MacOS/lw-desktop"
