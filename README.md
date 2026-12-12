# 法务工作台 v2 · M5 Phase B

在 Apple Silicon Mac 上导入文档，核验知识效力，检索原文，生成带来源的内部意见。守护进程独占写连接。CLI 和 Tauri 通过校验同一 UID 的 Unix 域套接字访问引擎。

[架构 RFC](docs/RFC-001-local-legal-engine-architecture.md) · [M1 决策](docs/ADR-001-m1-decisions.md) · [M2 决策](docs/ADR-002-m2-sync-deadlines-codex.md) · [M2 本机验收](docs/M2-verification.md)

[M3 决策](docs/ADR-003-m3-dispatch-ocr-workbench.md) · [M3 验收](docs/M3-verification.md) · [真机联调](docs/M3-staging-runbook.md)

[M4 决策](docs/ADR-004-m4-redline-backup-checkpoints.md) · [M4 验收](docs/M4-verification.md) · [备份恢复与 8 项隔离联调](docs/M4-release-runbook.md)

[M5A 决策](docs/ADR-005-m5-workbench-v1-readiness.md) · [M5B 决策](docs/ADR-006-m5b-efficiency-and-ui-polish.md) · [M5B 验收](docs/M5B-verification.md)

按 ⌘K 全局搜索。新建事项时可以粘贴微信或导入邮件，核对后保存，原件需单独授权分析。点顶栏「分析任务」查看进度、取消或重新预览。事项台账可生成默认脱敏的周报、双周报和月报。

在具体事项的「案卷原件」打开「导出 Word 红线稿」，选择已导入的 DOCX，定位原文并生成只读副本。跳过项请逐条查看对照表。「设置与诊断」提供加密备份、零覆盖演练和外部账本核验。备份排除工作区，恢复时自动撤销旧飞书授权。首次创建检查点后才开启自动补写，离线调试签名密钥仅本次进程有效。正式签名需要显式启用 `--use-keychain` 并单独保管可信外部记录。

## 本机试用

从「今日」查看期限、未分诊来件和待核实交付。在「收件」立案或提交变更提案，在「事项」办件并生成内部意见，进「复核与交付」单独批准和交付。可从「知识与先例」核验制度、PDF 或图片原件。调试启动器使用离线数据，交付动作仍会请求本机认证。飞书 API 外发默认关闭。

双击 [启动M5B.command](启动M5B.command)，或从仓库根目录运行 `./启动M5B.command`。调试包使用隔离的 `.local/m5b`，不会自动打开历史版本库。关闭窗口后守护进程继续运行，在启动终端按 Ctrl+C 停止。单独打开应用不会自动启动守护进程。手动启动二进制时，给所有进程指定相同的绝对路径 `LW_HOME`，缺省为 `$HOME/.lw-v2`。

首次试用请只选合成材料。另开终端进入仓库根目录，执行以下命令。

```sh
export LW_HOME="$PWD/.local/m5b"
export PATH="$PWD/artifacts/m5b:$PATH"
lw status
cp fixtures/synthetic_corpus_v1/公司制度/01-合作与采购合同审查规范.md "$LW_HOME/vault/workspace/dropzone/"
lw kb import 01-合作与采购合同审查规范.md
lw kb list
```

在「知识与先例」打开 01 号文件的核验抽屉，选择公司制度、正式依据、已核验现行，生效日填 2024-01-01，失效日留空，填入核验人，一次保存。也可用 `lw kb verify <version_id>` 交互核验。非交互模式须同时提供 `--category company_policy --from 2024-01-01 --by 合成核验`。在「事项」的内部意见区选择合同审查，事项输入「合成演示」，问题输入「责任上限」，点击「预览材料清单」并确认离线回放。点击「原文 1」核对引用。保留意见编号用于回查。

```sh
lw kb search 责任上限
lw kb search 复核琥珀二零二四 --as-of 2024-06-01
lw kb rebuild-fts
lw opinion run contract_review 合成演示 责任上限
lw doctor --verify-ledger
```

`lw opinion detail <artifact_id>` 读取完整意见，`lw opinion excerpt <artifact_id> <chunk_id>` 返回冻结引用和当前效力。历史检索需先登记对应版本的有效期。导入同名异文将产生下一版，原版退出当前池。日期区间包含生效日，排除失效日。

## 合成回放

磁带取决于问题、场景、版本、元数据修订号、授权块、提示词、Schema 和预算。下表适用于原始夹具的第一次导入、第一次核验，均沿用上述日期和事项。重复核验会产生新修订。未命中即停止。重录样本须在开发环境人工检查差异，`cargo run --locked --offline -p lw-daemon --example record_synthetic` 只输出合成 JSON。

| 文件 | 分类 | 场景 | 问题 |
|---|---|---|---|
| 01 | 公司制度 | 合同审查 | 责任上限 |
| 03 | 公司制度 | 劳动用工 | 民主程序 |
| 04 | 业务规则 | 商事争议 | 异议提出时间 |
| 05 | 公司制度 | 知识产权 | 授权链 |
| 06 | 业务规则 | 法律咨询 | 对外承诺 |

默认只回放。仅当正式守护进程启动时显式配置 `LW_RUNTIME=codex`、绝对路径 `LW_CODEX_BIN` 和非空 `CODEX_API_KEY` 并逐次确认预览后，才允许启动真实 CLI。这会向外部服务发送问题及入选资料，本轮未进行在线验证。请勿将密钥写入仓库、命令历史或磁带。内存密钥测试进程固定走离线模式。生产钥匙串需显式启用。SQLite 正文、CAS 和只读归档均未做全文加密。不要用于真实案件或外发。

## 个人接入与硬期限

启动脚本使用 `--offline`。在「设置与诊断」的个人接入中发现合成会话，选择 7、30 或 90 天并允许同步。同步后可逐件授权附件或云文档，并关联事项查看材料预览。添加消息会改变磁带键，未预录组合会返回未命中。清除选中的消息后可核对上表中的原始回放。「今日」读取当前库的硬期限。空库不自动填入伪造事项，批量数据只在仿真临时库中创建。

```sh
lw feishu status
lw feishu discover
lw feishu scopes
lw feishu scope <scope_id> <version> allowed 7
lw feishu sync <scope_id>
lw feishu messages <scope_id>
lw deadlines list
lw deadlines ack <id> <revision>
lw sim --seeds 50
lw sim --seed 18446744073709551615
lw daemon render-launchd
```

`lw feishu sync` 不带参数时仅遍历已批准的范围。作用域状态也可改为 `paused` 或 `excluded`。列表的下一页传入返回值中的 `next_cursor`。`lw daemon render-launchd` 输出到终端，指定 `--output-dir` 时才落盘。`install-agent`、`uninstall-agent` 未提供该参数时会操作当前用户 LaunchAgents。两者仅管理 plist，不调用 launchctl。

正式模式需另选数据目录。`LWEngine.app/Contents/MacOS/lw-daemon --native` 装配系统休眠监听与通知。个人 OAuth 需再加 `--use-keychain --personal`，由进程环境提供 `LW_FEISHU_APP_ID`、`LW_FEISHU_APP_SECRET` 和已登记的 `LW_FEISHU_REDIRECT`。不要将凭证放入脚本或 plist。桌面显示授权链接，需通过系统浏览器完成并粘贴完整回调地址。真实单聊须登记已知会话 ID 并审批，个人令牌下载附件的限制见 [ADR-002](docs/ADR-002-m2-sync-deadlines-codex.md)。本轮仅完成离线验收。

## 开发与验收

验收文档中的调试包、示例文件及 各阶段界面截图保留在本机。新检出的工作区可按下方命令构建 M5B 调试包并生成回归截图。

工具链与缓存位于本机忽略目录 `.local/`。命令仅影响当前 shell。新环境需先准备 Apple Command Line Tools、Rust 2024 工具链及 rustfmt、Clippy、Node 和 npm。只有首次准备依赖需要联网，可在授权后单独执行 `CARGO_NET_OFFLINE=false cargo fetch --locked --target aarch64-apple-darwin` 和 `npm ci --no-audit --no-fund`。Tauri CLI 使用项目依赖。

```sh
. ./scripts/env.sh
./scripts/verify.sh
./scripts/package-m5b.sh
python3 scripts/smoke.py --window "artifacts/m5b/Legal Workbench.app/Contents/MacOS/lw-desktop"
```

验证脚本覆盖离线构建、边界、15 份夹具、格式、Clippy、Rust 测试、真实 UDS、Vitest、类型检查、前端构建与三端 Playwright 业务验收。浏览器使用本机已有的 Chromium，可用 PW_BIN 指向其可执行文件。最后一条在临时库启动内存密钥守护进程，检查 macOS 原生窗口后自动退出。调试包位于 `artifacts/m5b/`，未签名、公证或安装到系统目录。调试前端可运行 `npm run tauri -- dev`，需另开终端运行相同 `LW_HOME` 的守护进程。RPC 命令更新后运行 `npm run bindings`，勿手改生成文件。
