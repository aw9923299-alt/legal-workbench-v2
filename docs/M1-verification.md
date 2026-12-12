# M1 本地闭环验收记录

2026-12-12 · macOS 27.2.1 · arm64 · Rust 1.100.1 · Node 24 · Vite 6.4.6

**44 项 Rust 测试和 6 项 Vitest 全部通过。** 另完成真实 UDS、CLI、原生窗口及三种宽度的本机冒烟。验收范围是合成数据和本地进程。未访问真实 Keychain、飞书、外部 Codex API，未串接生产法务材料。无全局安装。M2 未启动。

## 边界和迁移

- 旧仓库全程只读。v2 的 M0 基线为 `36f9183`。开工时检查了三处源代码。Redacted 定义在 lw-kernel/src/lib.rs，review.rs 使用的防线没有 Deref 或 AsRef。补充了两个编译失败用例。Vault 仅对 EXDEV 和 ENOTSUP 采用流式复制，权限、路径及其他错误原样返回。Status 刷新即清屏，权限拒绝后不保留上一轮状态。新增知识和意见也覆盖拒绝、断开清屏。
- 0001_init.sql 与 M0 提交逐字节相同，SHA-256 为 `76fc1ca26d6df9f03b405cdf9b467ed7d23a32ff1ea5e3611bf1800e378ac677`。0002_m1_knowledge_and_runtime.sql 的 SHA-256 为 `828dfcc41c4f768b9a501d66608a8bde2bf9e6fa621c0c5c5bc95e5781929833`。15 份夹具哈希全部一致。
- 从真实 0001 创建临时库，先追加两条 M0 审计，再用 Store::open 升到版本 2。完整性核验返回 3 条、无断点，再开库仍为 3 条。对比旧自定义索引和触发器，保留身份、租约、审核、令牌及账本约束的 M0 回归。最终有 24 张普通表，另有 FTS5 虚表及 SQLite 自建表。回滚与效力规则见 [ADR-001](ADR-001-m1-decisions.md)。
- 自动化只启用内存 KeyProvider，Codex 进程测试仅使用临时本地脚本。客户端经生成的绑定或 lw-rpc 访问守护进程。边界脚本同时核对直接边和 Cargo 传递依赖。

## 变更地图

```text
legal-workbench-v2/
├── Cargo.toml · Cargo.lock · README.md · 启动M1.command
├── docs/
│   ├── ADR-001-m1-decisions.md
│   ├── RFC-001-local-legal-engine-architecture.md
│   └── M1-verification.md
├── crates/
│   ├── lw-kernel/       资格判定、冻结证据、结构化意见与授权引用
│   ├── lw-parser/       文本、DOCX、修订、批注、编号和确定性切块
│   ├── lw-storage/      migrations/0002、zh、knowledge、search、opinion、租约与 Vault
│   ├── lw-runtime/      进程组、Schema、正例与拒绝磁带
│   ├── lw-macos/        系统随机源可注入到运行路径
│   ├── lw-rpc/          帧和共享类型
│   ├── lw-daemon/       RPC 分发、合成录制器和集成测试
│   └── lw-cli/          kb 与 opinion 命令
├── src-tauri/           RPC 代理、绑定导出和调试窗口自检
├── apps/web/            状态、知识核验、内部意见和引用侧栏
└── scripts/             boundaries.py、verify.sh、smoke.py、package-m1.sh
```

## 自动化计数

| 测试归属 | 通过 | 验证内容 |
|---|---:|---|
| lw-crypto | 3 | 密钥不可用、AAD、篡改与截断 |
| lw-kernel | 10 | 4 个领域测试和 6 个编译失败文档测试 |
| lw-parser | 3 | 动态 DOCX、异常包、UTF-8 与确定性切块 |
| lw-rpc | 2 | 帧长度、分片、版本、对端 |
| lw-storage | 15 | 原有 10 项加 5 项 M1 升级、偏移、黄金语料、DOCX 进索引、事务与过滤 |
| lw-daemon | 10 | 2 项 IPC 加 8 项运行、回放、引文与归档集成测试，含 lw-runtime |
| lw-desktop | 1 | 临时重新导出并逐字节比较 bindings.ts |
| apps/web | 6 | 重试、拒绝清屏、无效账本、异常脱敏、UTF-8 高亮、过期引用与断开 |
| **总计** | **50** | **0 失败，0 忽略** |

测试按测试函数计数。同一用例中多种失败分支、重复运行、额外冒烟均不重复累计。核验命令如下。

```sh
. ./scripts/env.sh
python3 scripts/boundaries.py
shasum -a 256 -c docs/fixtures.sha256
./scripts/verify.sh
./scripts/package-m1.sh
python3 scripts/smoke.py --window "artifacts/m1/Legal Workbench.app/Contents/MacOS/lw-desktop"
```

verify.sh 中的 cargo fmt --all -- --check、Clippy 工作区全部目标并拒绝警告、cargo test --workspace、离线构建、进程冒烟、npm run typecheck、Vitest、Vite 和 custom-protocol 调试构建均通过。依赖锁文件有效。调试包中的 lw、lw-daemon、lw-desktop 均为 Mach-O arm64。未签名公证。

## 黄金反例与原文

1. 逐份复制 8 份合成材料至临时 Dropzone，经 CAS、解析、单笔写事务导入。第二块注入 SQL 故障，确认版本表、块表、FTS 表、数据库 Blob 登记及审计均回滚。三个读连接同时持有，各自通过中文 MATCH，写操作均失败。清空后重建 FTS5 并核对行数、完整性和检索结果。隔离主体、法域、权限和不可用来源。同文两个可用来源保留法条，记录全部候选块及预算排除数。
2. **01 的不可变原文只含“责任上限”，没有“第8.2条”和“合作协议”。** 对原始 01 验证正命中和缺词不误报。02 标题命中“合作协议”，归入待核。仅在临时 Dropzone 的 01 副本末尾追加明确条款，形成第二版，重新人工核验后逐一确认三个检索词和原始 UTF-8 切片。另用动态 DOCX 验证删除内容不会进索引。未为了断言改变黄金文件。
3. 08 默认待核，设为历史后仅在显式 2024 年时点出现。另测现行版本到期边界。02 和 07 在领域层和 SQL 层均不能提权。三份拒绝磁带引用实际 02、07、08 的块，附缺失说明及 50% 置信度，全部硬拒绝。冒用授权集合外的块、分析中途撤下依据和过期 Attempt 都不会提交业务结果。
4. DOCX 动态构造第八条、8.2、插入、删除、评论范围、标题样式和自动编号。检查基线、生效投影、作者、时间、定位、哈希。拒绝高膨胀比、加密、含宏、损坏、DTD、深嵌套和超大输入。限制为文件 12 MiB、展开 32 MiB、单项膨胀比 150、条目 512、深度 64、文本 4 MiB。高膨胀比样例在展开前拒绝，未另做 RSS 峰值测量。
5. 意见引用以数据库块和冻结授权为准。原始 01 的第一条正文在投影中为 [135,342) 字节。长段测试跨越 2,048 字节分块，重组完整段落后核对高亮和引用块哈希。撤下和替代均可回查原意见及审核包。Markdown 以 0444 发布，工作区原件与目录数量不变。

## 运行与窗口证据

- 五类合成磁带全部命中，可重新序列化成一致内容。未命中直接失败，严禁回退到真实 CLI。专业场景和综合场景复用带来源的判断结构，用 Schema 枚举专业字段。未迁移旧 Python 的全部嵌套输出类型或执行多 Agent 调度。
- 本地脚本派生忽略 TERM 的孙进程。超时、取消、续租失败、Future 丢弃均核对 PID 已退出和临时目录为空。取消与丢弃测试等待 PID 文件就绪，避免把慢启动误判为清理成功。修复仅在同一上下文、同级独立目录发生一次。再次非法 JSON、管道超限均拒绝。
- 独立内存密钥守护进程和 CLI 经真实 UDS 完成状态、核验、重建、回放、归档、引用、替代、异常退出恢复及篡改报警。用故意损坏的临时库检查 doctor 退出码。
- 在本机打包应用里启用调试参数 --smoke-window。Tauri 查询真实窗口可见性和尺寸，WKWebView 回读已渲染的三个页签、版本 2、WAL、三区和账本结果。通过时为 2120 × 1560 物理像素。ScreenCaptureKit 返回 -3811，未取得系统级窗口截图。窗口交互覆盖与浏览器证据分开记录。
- Playwright MCP 的现有浏览器配置被占用，改用项目隔离的 Playwright Chromium。仅允许本机预览地址，测试桥经 CLI 调用真实 UDS。1440 × 900、1024 × 768、390 × 844 都通过搜索、抽屉、回放、引用高亮、无页面横向溢出和控制台错误检查。末次库核验 22 条审计无断点，3 份 Markdown 均为 0444。浏览器前后截图位于本机忽略目录 `artifacts/m1-check/`。浏览器证据不代表原生系统截图。

## 进入 M2 前

- 飞书仅个人 OAuth 已定。下一步须确认首批授权范围、历史回溯窗口和撤权后的本机留存策略。
- 需确认硬期限采用的工作日历、时区与休眠唤醒后的补发原则。没有启动飞书、系统通知、仿真、常驻代理、OCR、Touch ID 或五入口改版。
- 当前检索以字面短语为准，跨切块的短语、超出 64 KiB 的响应、复杂 Word 排版和真实 Codex 服务质量均不在已验证能力内。生产启用前需确认允许发给 Codex 的材料范围。离线回放不能替代法律意见的人工审核。
