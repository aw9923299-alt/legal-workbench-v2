# 法务工作台 v2 · M0

Apple Silicon 本机诊断版。一个 Rust 守护进程管理 SQLite、保险库与审计。CLI 和 Tauri v2 都通过同一 UDS 接口读取状态。架构决策、审计反例、完整 19 表 DDL 与回滚策略见 [RFC-001](docs/RFC-001-local-legal-engine-architecture.md)。

## 在这台 Mac 上启动

双击 [启动M0.command](启动M0.command)，或在项目根目录执行 `./启动M0.command`。脚本使用本轮构建的本地调试包，数据留在本项目的 `.local/m0`。首次启动只初始化空库、首条审计记录和三区目录。另开终端可在同一目录运行以下命令。

```sh
export LW_HOME="$PWD/.local/m0"
./artifacts/m0/lw status
./artifacts/m0/lw doctor --verify-ledger
```

关闭桌面窗口后，独立的守护进程继续运行。在启动终端按 Ctrl+C 停止。单独打开 .app 不会启动守护进程。直接运行二进制而未指定 LW_HOME 时默认使用 `$HOME/.lw-v2`，所有进程必须指向相同路径。

M0 只有本机诊断能力。不要放入真实法务材料。没有实际令牌、飞书、Codex、文档解析、OCR、提醒或发送能力。Keychain 适配器固定返回不可用，自动测试只注入内存密钥。未注册常驻进程，未签名公证或安装到系统应用目录。

## 开发与验收

本机已将 Rust 工具链和包缓存隔离在 `.local/`，Tauri CLI 使用 npm 工作区依赖。环境脚本只影响当前 shell。新开终端后从项目根目录运行。

```sh
. ./scripts/env.sh
./scripts/verify.sh
./scripts/package-m0.sh
```

- verify.sh 离线执行格式、依赖方向与夹具校验、Clippy、Rust 测试、构建、临时库跨进程检查、Vitest、TypeScript、Vite 及嵌入前端的 Tauri 构建。目标或证据失配、陈旧租约、令牌撤销、篡改、故障恢复与权限失效都有回归测试。结果见 [本机验收记录](docs/M0-verification.md)。
- package-m0.sh 生成 `artifacts/m0/` 下的 arm64 调试二进制和未签名 .app。二进制、工具链、缓存和本机数据均由 Git 忽略。源码副本需要先构建。
- 更新 Rust RPC 命令后运行 `npm run bindings` 并检查生成差异。切勿手改 bindings.ts。开发时在一个终端运行 `LW_HOME="$PWD/.local/m0" cargo run -p lw-daemon`，另一个终端运行 `LW_HOME="$PWD/.local/m0" npm run tauri -- dev`，两边均先加载 env.sh。普通浏览器没有 Tauri 桥，只会显示未连接。
- 仅在全新环境准备依赖时需要联网。前提是已具备 Apple Command Line Tools、支持 edition 2024 的近期 Rust（含 rustfmt 和 Clippy，本机 1.100.1）及 Node 24 和 npm。先执行 `. ./scripts/env.sh`，再执行 `CARGO_NET_OFFLINE=false cargo fetch --locked --target aarch64-apple-darwin` 与 `npm ci --no-audit --no-fund`。项目默认配置 Cargo 离线，测试阶段不得联网。

## 仓库地图

| 路径 | 范围 |
|---|---|
| crates/lw-kernel | 类型防线、授权来源、作业枚举和端口 |
| crates/lw-crypto、crates/lw-macos | 信封及认证上下文、系统适配骨架 |
| crates/lw-storage | 单写连接、只读池、DDL、租约、令牌事务、账本、Vault |
| crates/lw-rpc、crates/lw-daemon、crates/lw-cli | 帧、进程与命令行 |
| src-tauri、apps/web | 仅代理三个只读命令的桌面壳 |
| fixtures | synthetic_corpus_v1 与 evaluations，清单见 docs/fixtures.sha256 |
