# M4　本地收官验收报告

**2026-12-13 · 已通过离线验收 · 保留本地工作区，未推送 GitHub。** 本次未进行真实授权、真实外发或正式数据迁移。对外发布前仍需完成下方人工清单。

[启动 M4](../启动M4.command) · [调试包](../artifacts/m4/) · [合成红线稿](../artifacts/m4/合成示例/合成合同-法务修订-2026-12-13.docx) · [修改对照表](../artifacts/m4/合成示例/条款修改对照表.md) · [ADR-004](ADR-004-m4-redline-backup-checkpoints.md) · [换机恢复及联调手册](M4-release-runbook.md)

## 1　执行口径

Apple M1，macOS 27.2.1，arm64，Rust 1.100.1，Node 24.15.0，npm 11.12.1。依赖预取与自动化分开，使用项目本地缓存。`scripts/verify.sh` 以 Cargo 和 npm 离线模式运行，退出码 0。测试以临时库、内存密钥、假认证、合成消息和离线磁带运行。浏览器仅访问本机回环静态站，桥接真实 UDS。未运行 `staging-check.sh` 的任何真实子命令，未访问默认数据目录、真实 Keychain、Touch ID、飞书或外部 Codex。原仓库只读，未安装全局工具。

| 门禁 | 实测结果 |
|---|---|
| `python3 scripts/boundaries.py` | 通过。五个冻结文件、15 个夹具、RFC、STRICT DDL、依赖方向和客户端隔离均符合规则 |
| `cargo fmt --all -- --check`、`git diff --check` | 通过 |
| `cargo clippy --workspace --locked --offline --all-targets -- -D warnings` | 通过 |
| `cargo test --workspace --locked --offline` | 69 通过，0 失败，0 忽略，含 6 个文档测试 |
| `cargo test -p lw-sim --locked --offline -- --nocapture` | 单独复跑 30 颗种子全部通过，14 项不变量共 420 次检查，60,030 条基线期限，21.340 秒 |
| `npm run bindings` 和 `typescript_is_current` | 已生成并逐字节比较，测试包含在 Rust 统计内 |
| `npm run typecheck`、`npm test`、`npm run build` | 类型与构建通过。Vitest 23 通过，0 失败。Vite 提示 Ant Design 分包 511.29 kB，gzip 160.02 kB |
| `python3 scripts/smoke.py` | 真实 UDS、CLI、备份、撤权、历史回滚及三项旧链路权限检查通过。补充的 CLI 红线导出断言在原生冒烟中复跑通过 |
| `LW_SUITE=m4 ./scripts/e2e-m3.sh` | 三个尺寸通过，27 张本机截图。每个尺寸均完成 M3 基准和 M4 扩展 |
| `./scripts/package-m4.sh` | 生成 arm64 桌面程序、引擎、CLI、仿真器，两个 plist 检查通过 |
| `python3 scripts/smoke.py --window "artifacts/m4/Legal Workbench.app/Contents/MacOS/lw-desktop"` | 退出码 0。WKWebView 可见区域为 2120 × 1560 物理像素，五入口可见，实际点开事项、设置，检查 Word 入口和两张保全卡片 |
| 本机交付物 | `启动M4.command` 和脚本语法检查通过。`artifacts/m4/SHA256SUMS` 中 11 个文件均校验通过，含额外生成的 3 份只读合成示例 |

Rust 分项为 lw-crypto 4、lw-daemon 16、lw-desktop 1、lw-integrations 1、lw-kernel 4、lw-macos 2、lw-parser 7、lw-rpc 3、lw-runtime 2、lw-sim 1、lw-storage 22、文档测试 6。lw-cli 由真实子进程冒烟覆盖。Rust 和前端合计 **92 个测试**，单独复跑、仿真种子和浏览器步骤均未重复加总。

## 2　升级和冻结检查

真实 M0 临时库先写入两条审计，打开后依次执行 0002、0003、0004、0005。断言原始事件和四条迁移事件顺序，`user_version=5`、`foreign_key_check` 返回 0 行、`verify_audit_ledger()` 检查 6 条无断链。重开仍为 6 条。全新库从 0001 起建，初始账本为 5 条。原复合约束、不可变触发器、外发批准和重试保护继续由测试覆盖。迁移仅增加四张 STRICT 元数据表。

| 文件 | 实测 SHA-256 |
|---|---|
| 0001_init.sql | `76fc1ca26d6df9f03b405cdf9b467ed7d23a32ff1ea5e3611bf1800e378ac677` |
| 0002_m1_knowledge_and_runtime.sql | `828dfcc41c4f768b9a501d66608a8bde2bf9e6fa621c0c5c5bc95e5781929833` |
| 0003_m2_sync_deadlines_and_sim.sql | `d5d2ac1a5f7afaaccd7a9c18932f4ea27cd7ffd447b1d35ce81684e6c9dde70e` |
| 0004_m3_reviews_dispatch_ocr_and_workbench.sql | `5c2771f7258f3ef027dea3a23492ed72dcbfaf3b443687af3c8f6bd0d437b9d9`，开工与收尾相同 |
| docs/fixtures.sha256 | `1a4934e7086a88a11919f03da04da63889e6f80c60f69d000bb260b1feae8ddd` |
| 新增 0005_m4_redline_backup_and_checkpoints.sql | `0c7b21ec74849b8b7e30e356dcd6996d607d5cf81b8837f3dc4329509abde9bb` |

## 3　专项实测

### ⑫ 原件和修订

动态构造对方已有插入、删除和批注各 1 处的合同。执行替换、后插、删除、只批注和一次内容控件删除。结果 4 项写入，`w:sdt` 1 项跳过。重读后插入 3、删除 3、批注 5，最大 ID 从 15 到 23。样式、编号、页眉、媒体和既有关系等未修改部件逐字节比较。缺批注部件时补建关系和类型声明。加密、宏、保护锁拒绝，歧义跳过，全跳过仍输出独立副本。只读归档文件权限 0444，原 CAS 和 Dropzone 原件字节未变。删除两项合成归档后按事务登记重放，恢复字节一致。

独立使用调试包 CLI 经测试守护进程生成 [原件](../artifacts/m4/合成示例/合成合同.docx)、[修订稿](../artifacts/m4/合成示例/合成合同-法务修订-2026-12-13.docx) 和 [对照表](../artifacts/m4/合成示例/条款修改对照表.md)，两个 ZIP 另行通过 CRC 检查。未通过 Word 或 WPS 进行人工排版签收。

### ⑬ 备份和跨机恢复

- 30 个场景逐次写入合成事项、行动、硬期限、意见、复核、交付、知识、CAS 与一份真实算法加密的假身份令牌。模拟单字节损坏及错误口令，均拒绝。另测头参数、跨帧认证、截断和尾部追加。故意破坏受管 CAS 后创建中止，无备份记录或残包。
- 演练后无本次临时目录。非空目标拒绝且哨兵文件不变。空目标恢复后逐表比较业务字段、原账本前缀和只读文件。个人身份为 revoked，栅栏加 1，旧密文为 0，追加恢复事件，工作区为空。验证不依赖旧 KEK。跨机按新目录和无旧密钥模拟，未在第二台物理机器重授权。
- 生产 KDF 的 UDS 演练样本含 1 库、3 个 CAS 文件，账本头 8。全量门禁实测 RTO 1,398 毫秒，原生复跑 1,289 毫秒。该时间只覆盖这份小样本。托管滚动测试创建 9 份，保留最近 7 份，外部指定副本、移出副本和未登记文件均未删除。
- 批量导入 3 份合成制度、1 份损坏 DOCX、1 个符号链接。逐项返回 3 成功、2 拒绝，父目录穿越与符号链接子目录均拒绝。

### ⑭ 可信外部历史

真实守护进程在序号 5 写检查点并用 SQLite 备份接口保留旧库，三次导入后在序号 8 再签。两项核验成功。创建加密备份后自动增加第三项。停止临时守护进程并换回旧库，重新启动，对两项和三项外部记录分别调用 doctor，均返回 3，输出 `RollbackDetected`。仿真另回滚 5 条事件，以及改写首项并重算整个哈希链。后者本地链自洽，外部核验报 `LedgerDiverged`。30 颗种子两种故障均被拦截。

检查 JSON 限定 9 字段，拒绝附加字段、伪造签名、缺尾、异钥续签。模拟外盘缺席时，原样批准、改后批准、交付、备份 4 条排队，重启后全部补写。模拟文件已发布而指针未更新，重试不分叉。可信外部历史与公钥需要独立保全，已签范围以外的事实不在该证明内。

## 4　工作台与三端基准

基准从已进入对应入口开始，计算真实点击，导航准备和文本键入不计入换页。三个尺寸均为 0 次跨入口换页。脚本复用 M3 用例，向真实临时守护进程发送版本化 UDS 帧，授权拒绝和断连仅在最后两步从浏览器桥注入故障。

| 视口 | 立案至批准 / 手动交付确认 / 回填 | 补件确认 | 引用原段 / PDF 核验 | 横向溢出 / 控制台错误 |
|---|---|---|---|---|
| 1440 × 900 | 5 / 6 / 9 | 6 | 4 / 3 | 0 / 0 |
| 1024 × 768 | 5 / 6 / 9 | 6 | 4 / 3 | 0 / 0 |
| 390 × 844 | 5 / 6 / 9 | 6 | 4 / 3 | 0 / 0 |

每端完成「定位原文 → 红线写入 1 项、控件跳过 1 项 → 备份创建并验证 → 检查点新增及核验 5 项」。观察到审批、交付、备份自动签名。输入口令提交即清空，拒绝后卸载设置，断连后卸载红线编辑抽屉。保留真实离线 PDFKit 和 Vision 合成中文测试。浏览器布局证据见 [390 红线](../artifacts/ui-upgrade/after/m4/redline-390.png)、[1024 备份](../artifacts/ui-upgrade/after/m4/backup-1024.png)、[1440 检查点](../artifacts/ui-upgrade/after/m4/proof-1440.png)。

## 5　待人工验收及使用限制

1. [隔离联调手册](M4-release-runbook.md) 的八项均未执行。包括隔离 KEK、两条通知、设备认证、指定原件 OCR、个人测试会话、合成 Codex、隔离 Ed25519 密钥、Word/WPS 目视。不要在正式工作区试跑。
2. 调试包未公证，启动器使用 `.local/m4` 和进程内密钥。离线签名进程重启后只可核验旧链，正式持续签名须在首次绑定之前显式选择 `--use-keychain`。恢复后旧公钥保留，不能用其他私钥续写。合法旧快照会落后于外部记录，须核验分叉。
3. 复杂排版仅对安全范围写回。单请求 64 KiB、最多 100 项修改。两份归档分别原子发布，崩溃由持久化记录补齐。工作区、外部检查点和钥匙串需独立保护。快照与还原暂存需要本机明文空间，验收时磁盘可用约 1.8 GiB，请在使用大库前预留余量。
4. 遵循决策 4A，不提供 PostgreSQL 全库迁移。未将本轮代码、调试包、样例或截图推送到远程。

本机执行日志在忽略目录 `.local/gate4b`、`.local/sim4final`、`.local/pkg4` 和 `.local/native4b`。复现命令见 [README](../README.md)。
