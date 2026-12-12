# M2 本机验收记录

2026-12-12 · Apple Silicon arm64 · macOS · [架构决定](ADR-002-m2-sync-deadlines-codex.md) · [本机操作](../README.md)

**结论**　M2 离线工程门禁、临时库故障仿真和本机窗口冒烟通过。真实飞书、真实 Keychain、真实外部 Codex 和系统通知送达仍待单独联调。旧仓库只读。所有工程变更位于 legal-workbench-v2。未发布、未推送 M2，未启动 M3。

## 1　变更目录

```text
legal-workbench-v2/
├── Cargo.toml、Cargo.lock、README.md、启动M2.command
├── config/cn-holidays.json
├── docs/
│   ├── ADR-002-m2-sync-deadlines-codex.md
│   ├── RFC-001-local-legal-engine-architecture.md
│   └── M2-verification.md
├── crates/
│   ├── lw-kernel/src/{local,knowledge,lib}.rs
│   ├── lw-storage/
│   │   ├── migrations/0003_m2_sync_deadlines_and_sim.sql
│   │   └── src/{access,auth,sync,deadlines,jobs,attempts,knowledge,search,opinion,simulation,m2_tests,…}.rs
│   ├── lw-integrations/src/{lib,personal}.rs
│   ├── lw-sim/src/main.rs
│   ├── lw-runtime/src/lib.rs
│   ├── lw-macos/{build.rs,src/{lib.rs,calendar.rs,native.m}}
│   ├── lw-daemon/{src/{main,lib,service}.rs,tests/{ipc,m1,m2}.rs}
│   ├── lw-rpc/src/lib.rs
│   └── lw-cli/src/{main,launch}.rs
├── src-tauri/src/main.rs
├── apps/web/{vite.config.ts,src/{Local.tsx,Workspace.tsx,Status.tsx,Status.test.tsx,bindings.ts,style.css}}
├── scripts/{boundaries.py,smoke.py,package-m2.sh,verify.sh}
└── artifacts/m2/    本机忽略的调试产物
```

## 2　迁移、架构及 M1 回归

| 核验项 | 结果 |
|---|---|
| `0001_init.sql` SHA-256 | `76fc1ca26d6df9f03b405cdf9b467ed7d23a32ff1ea5e3611bf1800e378ac677`，与指定值一致 |
| `0002_m1_knowledge_and_runtime.sql` SHA-256 | `828dfcc41c4f768b9a501d66608a8bde2bf9e6fa621c0c5c5bc95e5781929833`，与指定值一致 |
| `docs/fixtures.sha256` | `1a4934e7086a88a11919f03da04da63889e6f80c60f69d000bb260b1feae8ddd`，合成语料 8 份、评测 7 份全部通过 |
| `0003` | `d5d2ac1a5f7afaaccd7a9c18932f4ea27cd7ffd447b1d35ce81684e6c9dde70e`。新建与重建的表均为 STRICT |
| 升级链 | 实际执行 0001、0002，插入本地占位、个人身份、知识和审计后关闭。Store 重开升级到 3，历史制度仍在，四条审计连续。空库初始化三条迁移事件，强杀重开后核验通过。刻意篡改的临时库定位到首条异常 |
| 帧和分页 | 64 KiB 请求，2 MiB 响应，约 1.8 MB 中文响应通过，超长拒绝。知识、会话、消息与硬期限使用键集分页。2,001 条硬期限逐页与完整 SQL 排序对账 |
| 联合检索 | 多词、条款号、FTS5、权威优先、精确偏移和索引重建回归通过 |
| 阶段预算 | 分流和专项、综合默认值，模拟配置覆盖、错误值、超上限、管道超限、中止与租约丢失通过 |
| 身份隔离 | 迁移后个人账号列表不返回占位行，拒绝占位行激活、认领刷新及发现会话 |
| 跨文件名替代 | 明确传入旧版 ID，新版生效与旧版移出、受影响内部意见反查通过 |
| 进程边界 | Tauri 与 CLI 仅直接引用 lw-rpc，没有存储、解析、集成、运行或仿真依赖链。CLI 复现仿真通过相邻的 lw-sim 独立进程 |

## 3　测试计数

`scripts/verify.sh` 成功结束。执行 `cargo fmt --all -- --check`、`python3 scripts/boundaries.py`、`cargo clippy --workspace --locked --offline --all-targets -- -D warnings`、`cargo test --workspace --locked --offline`、工作区与自定义协议调试构建、内存密钥守护进程、`python3 scripts/smoke.py`、`npm run typecheck`、`npm test` 和 `npm run build`。`npm run bindings` 已重新生成绑定，Rust 测试将重新导出的临时文件与工作区文件逐字比较。

| 套件 | 通过 |
|---|---:|
| lw-crypto | 3 |
| lw-daemon 的 IPC、M1、M2 | 2 + 9 + 1 |
| lw-desktop 绑定一致性 | 1 |
| lw-integrations 的 PKCE 标准向量、state 过期与重用 | 1 |
| lw-kernel 领域约束及编译失败文档测试 | 4 + 6 |
| lw-macos 日历 | 1 |
| lw-parser 红线及安全限额 | 3 |
| lw-rpc | 3 |
| lw-runtime | 2 |
| lw-sim | 1 |
| lw-storage | 19 |
| **Rust 小计** | **56** |
| **前端 Vitest** | **9** |
| **合计** | **65** |

Rust 和前端均无失败、无跳过。30 颗种子的仿真门禁按一个 Rust 测试计算。CLI 重跑、浏览器、plutil 及原生窗口冒烟另计，不重复相加。

## 4　确定性仿真

| 命令 | 种子 | 用例内耗时 | 八组不变量累计检查 | 硬期限累计 |
|---|---|---:|---:|---:|
| `cargo test --offline --locked -p lw-sim -- --nocapture` | 0–29 | 3.355 秒 | 240 | 60,030 |
| `target/debug/lw sim --seeds 50` | 0–49 | 5.483 秒 | 400 | 100,050 |
| `target/debug/lw sim --seed 18446744073709551615` | u64 最大值 | 0.163 秒 | 8 | 2,001 |

全部通过。第一批是第二批的子集，共 51 个不同种子。计时由仿真进程报告，排除编译。每颗种子有独立临时 SQLite、虚拟时钟、确定性随机源、内存 KEK、Fake、真实磁带和录制通知器。并发上限为四颗种子，每颗种子内按确定性顺序交错，四批并发写请求由 SQLite 单写者串行提交。

| 不变量 | 实测判据 |
|---|---|
| ① 账本 | 随机重开与终态均无断链 |
| ② Attempt | 运行中重投拒绝，过期接管后旧令牌写入失败，旧产物 0，单活冲突 0 |
| ③ 账号 | 认领期间断连、延迟响应与同账号重连，已撤销身份无密文且不可选，旧刷新无法复活 |
| ④ 材料 | 429、重复游标、10 页预算、暂停及排除、先撤回后创建、父根撤回、旧编辑、错误事项、错误附件修订与专案限制均有拒绝断言。许可变化使旧票据失效 |
| ⑤ 云文档 | A→B→A 使用两份正文、三条修订，最终读取第三版 A |
| ⑥ 期限 | 501 个合成事项，2,001 条硬期限另加同源软期，软期两次延期后硬期不动，分页漏项 0 |
| ⑦ 唤醒 | 6 小时及 36 小时时钟跳变，安全租约可完成，已过期 Attempt 心跳失败。重复唤醒只产生一条逾期补发。另有到期前最高档 h2、常规四档、预提醒、通知重试、点击和确认测试 |
| ⑧ 保全 | 断连后消息不可读取。人工清理删去未关联缓存，已立案的修订、附件关联与 CAS 内容仍可逐字核对 |

覆盖 S01、S04、S06、S11、S12、S14、S15、S16、S18、C01、R05、R06 等场景。日历另测 2026、2027 春节与国庆、周末、调休上班和年度缺失回退。12 月 12 日周六的预提醒为上海时间 12 月 11 日 09:30，截止时间未移动。

## 5　实机、隔离和未验边界

- `scripts/package-m2.sh` 生成 `artifacts/m2/Legal Workbench.app`、`LWEngine.app` 以及 lw、lw-daemon、lw-sim。两个主程序均为 arm64 Mach-O。Tauri 调试构建明确跳过签名，未公证、未系统安装。
- `python3 scripts/smoke.py --window "artifacts/m2/Legal Workbench.app/Contents/MacOS/lw-desktop"` 打开真实 macOS 窗口，WKWebView 可见，内部尺寸 2120 × 1560，五个页签标题、WAL、schema 3、三区和账本均通过。这里的五个页签是验证台，M3 完整信息架构尚未开发。
- 离线 Playwright 使用临时测试桥将生成的命令转交本机 UDS。在 1060 和 390 宽度验证合成会话、批准后同步、材料抽屉、硬期限空态、预览和离线归档。窄屏首次未找到期限页签，改为换行后两种宽度均通过。真实 Tauri 窗口冒烟与 Chromium 交互测试分别计证。
- CLI 测试覆盖目录及套接字权限、个人接入的 Fake 流程、断连及清理、期限列表和无效确认、导入、检索、归档、替代及篡改检查。仅在临时目录生成、安装、校验、卸载 plist，`plutil -lint` 通过。未修改真实 LaunchAgents，也未调用 launchctl。
- 测试未访问真实钥匙串、飞书服务或外部 Codex。M1 进程组回归使用本机 stub。原生 Keychain、NSWorkspace 和系统通知桥已构建，实际授权、锁屏、合盖、唤醒、通知送达及点击仍需真机专项验证。RecordingNotifier 可以证明调度与去重行为，不能代替系统送达凭据。
- 飞书 API 的边界见 [ADR-002](ADR-002-m2-sync-deadlines-codex.md)。单聊须提供已知 ID。个人令牌附件下载未验通，失败保留不可用状态并禁止分析。按创建时间的增量窗口无法保证捕获窗口以外旧消息的每次后续撤回、编辑或云文档变更。墓碑与版本屏障只对已观测的事件生效。
- 资料脱敏是规则过滤和人工确认，无法保证识别任意未标记秘密。缓存清理保守保留 CAS。M2 验证台没有自动创建真实业务期限或自动启动推理。建议只用合成材料试用。

## 6　进入 M3 前

需确认个人只读范围下允许的附件替代路径与旧消息复核策略、测试租户及系统权限联调范围、外部 Codex 可发送的材料与审批标准、Touch ID 失败与发送结果不明时的处置，以及 PDF/OCR 和五入口工作台的验收样例。M3 未启动。
