# M5 Phase B　单人法务工作台离线验收

2026-12-13 · Apple Silicon Mac · [设计决策](ADR-006-m5b-efficiency-and-ui-polish.md) · [三端截图对照](../artifacts/m5b/verification/index.html) · [本机原始日志](../artifacts/m5b/verification/)

## 1　交付范围和复现条件

基线为 m5-phase-a 的 4ce0116，数据库 v10。仅在 m5-phase-b 本地开发。原有未跟踪文件 `artifacts/ui-upgrade/after/m5.zip` 保持原哈希，未纳入提交。旧项目、main 与 Phase A 均未写入。调试包、截图、日志和本机测试目录均不提交。

| 顺序 | 提交 | 内容 |
| --- | --- | --- |
| 1 | ad26e9b | 中文桌面控件、统一时间、原生底栏、队列角标、脏状态与错误处理，无迁移 |
| 2 | 77cd9d2 | 0011，红线草稿、逐项采纳、比稿与四类专业意见 |
| 3 | e4b520c | 0012，微信与邮件入卷、异步任务、分段、续审与提案 |
| 4 | 本文所在的分支提交，见[四条提交记录](../artifacts/m5b/verification/git.log) | 0013，搜索、汇报、跨模块验证、兼容性收尾、打包和文档 |

从项目根目录加载 `. ./scripts/env.sh`，设置 `CARGO_NET_OFFLINE=true`、`npm_config_offline=true` 及隔离的 `LW_HOME`。运行时不依赖新下载的 crate 或 npm 包。Cargo.lock 与 package-lock.json 与基线一致。仿真及子进程测试使用临时库、内存密钥、假认证、记录型通知器、离线磁带及合成文件。浏览器仅访问回环地址，Playwright 通过测试桥接真实临时 UDS。未访问默认业务目录、真实钥匙串、Touch ID、系统通知、飞书外网或 Codex API。

## 2　升级、冻结和构建

[迁移测试](../crates/lw-storage/src/m5_tests.rs) 在新的实际 SQLite 文件执行 0001 至 0010，写入一条高风险合同事项和含 OOXML 修订、批注的案卷原件。关闭后逐版重开。最后对同一原件 ID、事项索引、原件命中、重建和明文／脱敏报告作断言。[原始输出](../artifacts/m5b/verification/upgrade.log)

| user_version | foreign_key_check 结果行数 | verify_audit_ledger 核验条数 | 首条异常 |
| --- | ---: | ---: | --- |
| 10 | 0 | 12 | 无 |
| 11 | 0 | 13 | 无 |
| 12 | 0 | 14 | 无 |
| 13 | 0 | 15 | 无 |

| 实测命令 | 结果 |
| --- | --- |
| `python3 scripts/boundaries.py`、`shasum -a 256 -c docs/fixtures.sha256` | [通过](../artifacts/m5b/verification/boundaries.log)。0001 至 0010、清单本身和 15 份夹具逐字节一致。[开工前摘要](../artifacts/m5b/verification/pins.sha256) |
| `cargo fmt --all -- --check`、`git diff --check`、`git diff 4ce0116 --check`、`git diff --cached --check` | 通过。另检查分支相对基线的最终补丁。 |
| `cargo clippy --workspace --locked --offline --all-targets -- -D warnings` | [通过](../artifacts/m5b/verification/clippy.log) |
| `cargo test --workspace --locked --offline` | [74 通过，0 失败，0 忽略](../artifacts/m5b/verification/workspace.log)。其中 68 项单元及集成测试、6 项文档测试。含 lw-storage 26 项、lw-parser 8 项、lw-daemon 16 项。 |
| `cargo test -p lw-sim --locked --offline -- --nocapture` | [30 颗种子全部通过](../artifacts/m5b/verification/sim.log)，单独重跑不重复累加到 74。 |
| `npm run bindings`、`cargo test -p lw-desktop --locked --offline typescript_is_current` | [生成并比对通过](../artifacts/m5b/verification/bindings.log)，客户端只通过生成契约调用引擎。 |
| `npm run typecheck`、`npm test`、`npm run build` | [类型检查](../artifacts/m5b/verification/typecheck.log)通过，[Vitest 26/26](../artifacts/m5b/verification/vitest.log)，[Vite 构建](../artifacts/m5b/verification/build.log)通过。Ant 分包 685.97 kB，gzip 211.67 kB，存在超过 500 kB 的体积提示。 |

## 3　仿真、旧数据和失败场景

种子 0 至 29，每颗 22 组不变量，共 660 次组级检查，硬期限基线 60,030 条。独立重跑 126,607 ms。120／500／75 数据集的序列化峰值含信封预留 191,684 字节。计数单位为种子与不变量组的组合，组内有多条断言。原 18 组沿用 [Phase A 验收](M5-verification.md)及其前序测试。

| 新增组 | 实测断言 |
| --- | --- |
| 19 | 零选择无写入。未命中或重复片段返回未定位，唯一命中绑定第二段。草稿可回读，陈旧版本写入失败。检出增删改、删除修订和批注变化。 |
| 20 | 25 MiB 加一字节和 11 个附件均被拒绝。HTML 远程资源未进入摘要。正文及附件均未授权，知识列表不变。长件全文超预算不能确认，第 2–3 和 18–20 段合计 5 段，重叠拒绝。 |
| 21 | 真实本地替身子进程组启动后封存租约并发出取消信号，检查进程和临时目录清理、迟到意见提交失败。守护进程集成测试另经 UDS 调用 CancelJob。补件后生成第 2 版，同一前驱重复续审被拒绝。 |
| 22 | 消息可见数由 500 变为 498，再降为 0。受限知识原文和其他归属事项均不可见。周、双周、月按同源台账检查分类、时效、系列、轮次、导出及期限。另用有回执的交付和高风险事项比对，脱敏不含合成标题、相对方和业务方。 |

旧版及新录制的五种合成磁带都按精确清单回放，旧数组缺省可读。未命中的输入保留严格拒绝。新增提案同时验证类别、风险、相对方、业务方、两项行动、一条期限、陈旧版本冲突与重建。Web 测试覆盖已填写的外发回复先确认再丢弃、票据失效保留问题、权限拒绝清屏。

## 4　三端实测与截图

运行 `sh scripts/e2e-m5b.sh`。每个宽度单独启动临时引擎。每次先分页核对 120 个唯一事项 ID、500 条不同来信、75 个知识版本。CSV 与 Markdown 各 120 行，顺序与台账相同。后续新增微信、邮件和回放事项，月报与同月完整分页各 123 件。复制后逐字比较剪贴板，另存文件再读回比较。所有帧检查请求 64 KiB、响应 2 MiB 边界。[断言日志](../artifacts/m5b/verification/playwright.log) · [截图摘要](../artifacts/m5b/verification/screenshots.sha256)

| 视口 | 主流程截图 | 最大水平溢出 | 控制台错误 | 最大实测响应载荷 |
| --- | ---: | ---: | ---: | ---: |
| 1440×900 | 22 | 0 px | 0 | 191,621 B |
| 1024×768 | 22 | 0 px | 0 | 191,621 B |
| 390×844 | 22 | 0 px | 0 | 191,621 B |

[截图目录](../artifacts/ui-upgrade/after/m5b/)按场景名和宽度命名。[对照目录](../artifacts/ui-upgrade/before/m5b/)沿用 Phase A 的 27 张合成基线图。主流程 66 张的 PNG 尺寸逐一核对。

| 检查点 | 结果和截图示例 |
| --- | --- |
| 底栏与草稿 | 滚到末端后正文盒底边未越过白色 footer 顶边。多段待选时禁止生成。点击第二段、划选连续原文，关闭重开后作者和选文仍在。[底栏](../artifacts/ui-upgrade/after/m5b/redline-390.png) · [重开](../artifacts/ui-upgrade/after/m5b/draft-restored-1440.png) |
| 逐条人审 | 默认全不勾选，确认按钮禁用。人工选中后唯一命中第二段，写入一处。演示在回放后追加 DOCX，旧意见仍有来源变更提示，导出副本不批准外发。[选择](../artifacts/ui-upgrade/after/m5b/opt-in-1024.png) · [生成](../artifacts/ui-upgrade/after/m5b/reviewed-redline-390.png) |
| 回稿核对 | 在临时复制件中修改责任上限，删除费用条款并新增保修义务，同时修改既有 Word 删除修订与批注。显示新增 3、删除 3、改动 1、未变 3，统计包括修订与批注。[比稿](../artifacts/ui-upgrade/after/m5b/version-diff-1024.png) |
| 极速受理 | 微信解析后编辑标题，尝试关闭后继续编辑。合成 MIME 文件通过拖放句柄进入预览，正文与附件均显示未授权。[微信](../artifacts/ui-upgrade/after/m5b/wechat-390.png) · [邮件](../artifacts/ui-upgrade/after/m5b/mail-390.png) · [入卷](../artifacts/ui-upgrade/after/m5b/mail-private-1440.png) |
| 异步任务 | 确认后显示运行阶段，切到今日后中止。保留参数重新预览，再确认后打开意见。[运行](../artifacts/ui-upgrade/after/m5b/running-390.png) · [中止](../artifacts/ui-upgrade/after/m5b/cancelled-1024.png) |
| 全局检索 | “责任上限”命中事项 1、案卷正文 4、飞书 500、知识 2、内部意见 1、复核与交付 1。⌘K、Ctrl+K、方向键与回车分别直达高亮原文及事项。[搜索](../artifacts/ui-upgrade/after/m5b/global-1440.png) · [原文](../artifacts/ui-upgrade/after/m5b/highlight-390.png) |
| 管理层汇报 | 本月默认脱敏，受理及未响应均为 123 件，红线导出 2 份。复核草稿和回放不算对外响应。[已复制](../artifacts/ui-upgrade/after/m5b/month-report-1024.png) |
| 桌面控件 | 无原生日期输入、两字按钮插空或列表漂浮红线入口。今日卡片顶部对齐，收件和复核各六个数量角标，硬期限主次操作分层，预览主标题使用可读会话名。[今日](../artifacts/ui-upgrade/after/m5b/today-1440.png) · [更多操作](../artifacts/ui-upgrade/after/m5b/deadline-menu-390.png) · [预览](../artifacts/ui-upgrade/after/m5b/preview-390.png) |

### 追加回归

运行 `LW_SUITE=m4 sh scripts/e2e-m3.sh`，三个视口全部通过。[旧流程日志](../artifacts/m5b/verification/m4.log) · [27 张补充截图](../artifacts/ui-upgrade/after/m5b/m4/)。包含审批、人工交付、回单、补件、引文、PDF、知识原件红线写入 1 处并跳过 1 处、备份验证、5 个检查点、拒绝访问与断连清屏。各宽度横向溢出和控制台错误均为 0。加上主流程共保留 93 张本轮截图。

回归中发现窄屏切页时合成回放可能先完成，造成中止按钮变成打开意见。现按任务阶段重建按钮，仅在离线样本模式提供 3.5 秒可中止观察期。窄屏断言定位可见抽屉内的状态。旧流程故障注入限定到查备份、定位原文两项调用，防止轮询先收到模拟拒绝。最终复跑保留原权限与清屏断言。

## 5　本机包和验证边界

- `python3 scripts/smoke.py` [通过](../artifacts/m5b/verification/smoke.log)。覆盖 CLI、真实本机 UDS、临时 plist、假同步、权限、离线认证替身、分页、索引、意见、证据替代、崩溃恢复和篡改。预期回滚告警 RollbackDetected 返回退出码 3，演练库账本头 16，归档对象 4。
- `sh scripts/package-m5b.sh` 与 `sh -n 启动M5B.command` [通过](../artifacts/m5b/verification/package.log)。arm64 调试应用 36.01 MiB。双击根目录 [启动M5B.command](../启动M5B.command) 使用 [artifacts/m5b](../artifacts/m5b/) 和独立的 `.local/m5b`。本机包未签名、公证或安装。关闭工作台后可在启动终端按 Ctrl+C 停止引擎。
- `python3 scripts/smoke.py --window "$PWD/artifacts/m5b/Legal Workbench.app/Contents/MacOS/lw-desktop"` [通过](../artifacts/m5b/verification/window.log)。WKWebView 可见尺寸 2120×1560，检查六个导航入口、全局检索、任务、汇报和保全控件。
- Chromium 自动化通过桥接模拟原生选件、拖放句柄和另存目标。数据读写、解析、比稿、归档及权限判断使用真实本机引擎。未人工操作 Finder、系统保存对话框或 Word/WPS，未接真实飞书、Codex 或外部收件人。仿真进程组使用固定离线替身。未做生产签名、整库加密或真实业务数据迁移。
- 汇报对期间受理事项累计统计合同和交付数据，结案按期间事件去重，硬期限及在办按生成时点。未登记字段、辅助附件系列和系统外未留痕响应的边界见 [ADR-006](ADR-006-m5b-efficiency-and-ui-polish.md)。自动化通过范围限本机离线候选。
