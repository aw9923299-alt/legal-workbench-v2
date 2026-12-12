# M3 本机验收记录

2026-12-12 · MacBook Air Apple M1 / 16 GB · macOS 27.2.1 arm64 · APFS · Rust 1.100.1 · Node 24.15.0

**结论**　离线工程、业务基准、原生文档提取与桌面调试包通过验收。真实系统授权与外部服务保留为分项手工联调。所有样本为合成材料。未访问用户默认数据目录，未读写真实钥匙串、弹出认证框、发出系统通知、访问真实飞书或调用外部 Codex。

[启动 M3](../启动M3.command) · [本机包](../artifacts/m3) · [决策](ADR-003-m3-dispatch-ocr-workbench.md) · [手工联调](M3-staging-runbook.md) · [界面证据](ui-upgrade/07-final-report.md)

## 交付范围

```text
legal-workbench-v2/
├── README.md · 启动M3.command
├── docs/ADR-003-m3-dispatch-ocr-workbench.md · RFC-001-local-legal-engine-architecture.md
├── docs/M3-verification.md · M3-staging-runbook.md · ui-upgrade/00…07
├── crates/
│   ├── lw-kernel/src/{review,work}.rs
│   ├── lw-storage/migrations/0004_m3_reviews_dispatch_ocr_and_workbench.sql
│   ├── lw-storage/src/{lib,work,dispatch,knowledge,sync,simulation,…}.rs
│   ├── lw-macos/src/{document.m,native.m,visual.rs} · build.rs
│   ├── lw-parser/src/lib.rs · lw-integrations/src/personal.rs
│   ├── lw-daemon/src/{lib,service,work,staging,main}.rs · tests/m3.rs
│   ├── lw-sim/src/{main,m3}.rs
│   └── lw-rpc/src/lib.rs · lw-cli/src/main.rs
├── src-tauri/src/main.rs
├── apps/web/src/{Status,Status.test,Workbench,Local,Workspace}.tsx · bindings.ts · style.css
├── scripts/{boundaries.py,verify.sh,smoke.py,e2e-m3.sh,e2e-m3.mjs,package-m3.sh,staging-check.sh}
└── artifacts/{m3,ui-upgrade/before/m3,ui-upgrade/after/m3}
```

双击启动器在 `.local/m3` 启动本机离线引擎。空库不冒充已接入个人账户。在设置中发现并批准合成会话后同步，在收件分诊。正常调试程序的交付仍请求真实本机认证。自动化用单独的临时宿主注入模拟认证。调试包在本机生成，未签名、公证、全局安装或部署 LaunchAgent。

## 只读基线与数据库

`scripts/boundaries.py` 和 `shasum -a 256` 复核通过。8 份合成语料、7 份评测文件逐项一致。旧项目仅作为参考。

| 冻结文件 | SHA-256 |
|---|---|
| 0001_init.sql | `76fc1ca26d6df9f03b405cdf9b467ed7d23a32ff1ea5e3611bf1800e378ac677` |
| 0002_m1_knowledge_and_runtime.sql | `828dfcc41c4f768b9a501d66608a8bde2bf9e6fa621c0c5c5bc95e5781929833` |
| 0003_m2_sync_deadlines_and_sim.sql | `d5d2ac1a5f7afaaccd7a9c18932f4ea27cd7ffd447b1d35ce81684e6c9dde70e` |
| docs/fixtures.sha256 | `1a4934e7086a88a11919f03da04da63889e6f80c60f69d000bb260b1feae8ddd` |

真实执行 0001 → 0002 → 0003，写入身份、知识版本、运行、原稿、外发包、批准与结果未知的交付记录，再由 Store 打开升级至 0004。`PRAGMA user_version` 为 4，写连接外键为 1，`foreign_key_check` 返回 0 行，`verify_audit_ledger()` 核验 5 条事件且无首个错误。保留原知识标题和未知结果，直接更新为排队状态失败。六个关键触发器存在。业务表共 42 张，不含 SQLite 内部表和 FTS 辅助表。

## 离线门禁

从仓库根执行 `. ./scripts/env.sh`、`./scripts/verify.sh`。最后补强迁移断言和旧记录归档空时间兼容后，重跑 Rust 全套门禁并重建调试包。以下次数按测试用例计，重复执行、仿真内断言、浏览器和窗口冒烟不重复加总。

| 检查 | 实测 |
|---|---|
| `cargo fmt --all -- --check`、`scripts/boundaries.py`、`cargo clippy --workspace --all-targets -- -D warnings` | 通过。CLI 和 Tauri 的内部依赖仅 lw-rpc，内核保持确定性 |
| `cargo test --workspace` | 61 通过，0 失败，0 忽略。含 6 项编译失败契约测试 |
| Rust 明细 | crypto 3、daemon 16、desktop 1、integrations 1、kernel 10、macos 2、parser 3、rpc 3、runtime 2、sim 1、storage 19 |
| 绑定与前端 | `npm run bindings` 重新导出，`typescript_is_current` 校验一致。`npm run typecheck`、`npm test` 21/21、`npm run build` 通过 |
| 全工作区与命令行 | `cargo build --workspace`、Tauri 调试构建和 `python3 scripts/smoke.py` 通过。含临时 plist、同步、授权、断连、分页、权限、索引、意见、版本替代、恢复与篡改检测 |
| 调试包 | `scripts/package-m3.sh` 生成 arm64 客户端、LWEngine、lw-daemon、lw、lw-sim。两个 plist 检查通过 |
| 真窗口 | `python3 scripts/smoke.py --window "artifacts/m3/Legal Workbench.app/Contents/MacOS/lw-desktop"` 确认 WKWebView 可见和五个入口，退出后清理临时库 |

**自动化总数为 82 项**，另有三端业务基准与桌面冒烟。前端包含内部包禁外发、空白改稿、只读定稿、取消无旧目标、提案冲突重建及关闭、401/403/断连清屏、低置信度原件叠框、移动导航和后页来件附件绑定。

## 原件与材料授权

在本机动态生成 1200 × 480 中文文字 PDF、仅含位图的 PNG、空白 PNG、加密 PDF 和 201 页 PDF，另测损坏输入和大于 25 MiB 输入。对 PDF 与 PNG 实际运行 Apple 框架并经原生 FTS5 命中「责任上限」，按需获取 PNG 页图，检查矩形宽高为正、边界位于 [0,1]。下表为实测坐标，原点位于左上，取四位小数。

| 输入 | 提取文本 | x / y / 宽 / 高 | 置信度与标记 |
|---|---|---|---|
| PDFKit 文字层 | 合作协议 责任上限 | 0.0750 / 0.2432 / 0.6111 / 0.2567 | 1.0，文字层 |
| Vision 扫描 PNG | 合作协议 责任上限 | 0.0733 / 0.2792 / 0.6167 / 0.1958 | 1.0，无预警 |
| 空白 PNG | 空 | 无框 | 0.0，低置信度警告 |

早期测试发现本机默认 Vision 第 3 版在第二次调用出现 `CRImageReaderError`，独立原生程序重现。改用第 2 版准确识别并串行执行后，连续识别三次中文扫描件，期间插入空白页也通过。分数是此合成样本的系统输出，不能外推到真实案件。损坏 PDF 负例会产生 CoreGraphics 系统诊断，断言确认拒绝。

同一消息内模拟个人下载成功的扫描件、下载失败的 PDF 和损坏文件。成功件从 CAS 提取，缺件授权被拒，手动绑定 PDF 后单独授权，不影响其他附件。附件不会进入普通本地知识列表或未授权搜索结果。

## 确定性仿真与交付

`cargo test -p lw-sim -- --nocapture` 实测 `seeds=30 first=0 passed=30 invariants=330 deadlines=60030 elapsed_ms=11989`。种子 0–29，用例内耗时 11.989 秒，11 项不变量共 330 次检查，失败 0。M2 和 M3 每颗种子分别使用独立数据库，以免批准产物混入旧版禁止产物场景。

- ①–⑧ 延续[原基线](M2-verification.md)的账本、单活尝试、撤权、材料范围、云文档修订、硬期限、休眠唤醒和证据保全。
- ⑨ 内部包入队数为 0，空串及纯空白改稿被拒，未退回原稿。另测人工草稿、内部派生、补件待办、原消息变化、撤回、旧制度失效和人工核对。
- ⑩ 并发入队两个请求仅一个成功。模拟超时、发送中重启、远端有回执但本地写入失败。结果未知后原批准与同目标同正文换包重发都被拒，空原因无效。显式对账后分别覆盖已交付与未送出新版本。人工回执后模拟归档中断，重开两次恢复仅生成一份内部和一份外发档案，均为 0444，投递区原件数量不变。
- ⑪ 递归检查行动依赖无环。阻塞时不能完成，前置行动完成后仍需显式恢复。并发提案冲突后保留修改，可关闭或重建。

取消、认证失败、跨包或跨渠道重用凭据、超 60 秒凭据、未来时间均另有拒绝断言。真实系统认证未调用。

## 三端业务基准

[详细步骤和计数规则](ui-upgrade/06-functional-qa.md) · [三端截图](../artifacts/ui-upgrade/after/m3)。本地 Playwright 使用 Chromium、生成绑定与测试桥，背后为真实 UDS、守护进程、SQLite 和 CAS。浏览器测试不会验证原生认证窗口，另用真实 WKWebView 做启动冒烟。

| 各列均为换页数 / 点击数 | 1440×900 | 1024×768 | 390×844 | 产品审计目标 |
|---|---|---|---|---|
| 收件立案、人工起草至原样批准 | 0 / 5 | 0 / 5 | 0 / 5 | 0 / 5 |
| 同一流程累计至手动交付解锁 | 0 / 6 | 0 / 6 | 0 / 6 | 0 / 6 |
| 累计至复制并回填合成回执 | 0 / 9 | 0 / 9 | 0 / 9 | 另计 |
| 补充材料确认进展和下一步 | 0 / 6 | 0 / 6 | 0 / 6 | 0 / 6 |
| 制度反查关联意见和原段 | 0 / 4 | 0 / 4 | 0 / 4 | 0 / 4 |
| 关键词检索至 PDF 坐标叠层 | 0 / 3 | 0 / 3 | 0 / 3 | 补充路径 |
| 横向溢出 / 控制台错误 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |

起点为已进入对应入口。必填空框聚焦计一次，输入内容不计。来件采用可编辑首行标题和当前唯一原消息目标，补件对象位于近期事项。实际身份认证、在飞书操作、改稿、重新选目标和阅读核验另计。数据仅代表这些成功路径。

## 尚未联调的范围与使用边界

1. `scripts/staging-check.sh` 仅做语法与编译检查，未运行分项。按[真机手册](M3-staging-runbook.md)独立验证单 KEK、两条通知与回跳、本机认证、自选合成 OCR、个人单会话 OAuth、合成 Codex 预览与执行。该脚本不提供真实发信测试。
2. 飞书 API 默认关闭，发送限定个人账户回复授权原消息。真实下载权限、原消息点查、发送和同人哈希匹配仍需受控会话验证。离线人工核对受时效限制，线上故障不会自动放行。通用设备所有者认证不披露凭据时保留 `device_owner`，不推断成密码。
3. 历史外发包只有哈希时不能还原目标，禁止据此续发。大规模复核和事项聚合响应受 2 MiB 限制。未完成跨机型压力测试、长周期休眠或大批真实扫描件准确率评估。Figma 文件为只读空页，最终画面以本地截图为准。
4. 本轮未做整库加密。令牌信封加密不涵盖全部 SQLite、CAS 和归档正文。仅建议在完成真实授权、权限和数据保护验收前使用合成材料。

## 进入 M4 前确认

- Word 红线写回是否仅生成独立副本，如何处理原修订、批注、作者及特殊排版。
- 加密备份包含哪些库区、密钥恢复和保管责任、恢复演练与保留周期。
- 外部账本检查点由谁签名和托管，允许出机的摘要字段与频率。
- 旧 PostgreSQL 映射、只读快照时点、迁移演练、增量差异验收和回滚窗口。

本轮至 M3 为止，未执行 M4 或真实外发。
