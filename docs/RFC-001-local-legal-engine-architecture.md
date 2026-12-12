# RFC-001　单机法务引擎架构

> M5 Phase B 当前约束见 [ADR-006](ADR-006-m5b-efficiency-and-ui-polish.md) 和 [M5B 离线验收](M5B-verification.md)。数据库 v13，增加按原件暂存、逐段比稿、离线受理、异步分析、续审、六域搜索与脱敏汇报。
>
> M5 Phase A 历史基线见 [ADR-005](ADR-005-m5-workbench-v1-readiness.md) 和 [M5 离线验收与手验清单](M5-verification.md)。数据库 v10。单机工作台支持多渠道人工受理、私有案卷、送审覆盖核对、独立硬期限、红线交付和可回查台账。真实外部接入仍按场景单独验收。
>
> M4 历史基线见 [ADR-004](ADR-004-m4-redline-backup-checkpoints.md)、[收官验收](M4-verification.md) 与 [发布及恢复手册](M4-release-runbook.md)。数据库为 v5，增加原生 Word 红线副本、认证加密备份、恢复演练及签名检查点。决策 4A 仅提供 Dropzone 批量迁入，不实现 PostgreSQL 全量迁库。下文涉及旧库迁移的历史计划由此取代。
>
> M3 历史基线见 [ADR-003](ADR-003-m3-dispatch-ocr-workbench.md)、[M3 验收](M3-verification.md) 与 [隔离联调手册](M3-staging-runbook.md)。该阶段数据库为 v4，新增办件、复核、双轨交付和 PDFKit / Vision 原页核验。
>
> M2 历史基线见 [ADR-002](ADR-002-m2-sync-deadlines-codex.md) 和 [M2 验收](M2-verification.md)，涵盖个人只读 OAuth、硬期限、休眠、模型预览与确定性仿真。该阶段数据库为 v3。
>
> M1 增补见 [ADR-001](ADR-001-m1-decisions.md) 和 [M1 验收](M1-verification.md)。下文为 M0 历史基线。

**M0 定稿 · 2026-12-12 · Apple M1 / 16 GB / macOS / APFS**

本 RFC 只约束 v2。v1 只读基线为 `01cde456b47520d5cc5ab120f9f9363d84584f7d`，参考同日《架构、性能与可靠性重审》《产品功能与端到端业务审计》和 v1 的正式设计、交接文档、四份 Agent 源码。审计中的反例用于设计回归条件，不代表已发生线上事故。v2 独立建库，未触碰原库、原 LaunchAgent 或真实材料。

**M0 允许的操作**是本机建库、准备保险库、通过只读 RPC 查看引擎和库目录状态、核验账本。下文涉及外发、检索、Agent、同步和提醒的流程是后续接入必须遵循的约束。M0 没有相应业务入口。

| 五根承重柱 | 本期可执行的保证 | 验证入口 |
|---|---|---|
| 进程隔离与 IPC | 独占守护进程、双向 UID 核验、限长限时、生成绑定 | lw-rpc、lw-daemon/tests/ipc.rs、scripts/smoke.py、桌面绑定测试 |
| 领域与仿真边界 | 内外分型、定稿、逐源重验、三池、确定性端口、穷举任务 | lw-kernel/tests/invariants.rs、编译失败用例 |
| 单写事务与审计 | WAL、只读池、单活租约、版本锁、硬期限、可复核哈希链 | lw-storage/src/tests.rs |
| APFS 三区保险库 | 克隆或受限回退、只读原子发布、内容校验、不覆盖笔记 | Vault 导入、并发、损坏与符号链接用例 |
| 单 KEK 与撤销 | 双层 AEAD、绑定三元组、撤销与换代的条件写入 | lw-crypto/tests/envelope.rs、存储授权与回滚测试 |

## 决策 1　唯一的本机业务进程

```text
React → 生成的 bindings.ts → Tauri v2 命令 ─┐
                                           ├─ lw-rpc / UDS ─ lw-daemon
                                      lw ──┘                    ├─ lw-storage → lw-crypto
                                                               ├─ lw-macos
                                                               └─ lw-kernel
```

箭头表示调用路径。Cargo 依赖以清单和 `scripts/boundaries.py` 为准。两个客户端的唯一工作区依赖均为 lw-rpc。**src-tauri 禁止直接或间接依赖 lw-storage，禁止打开 SQLite、读业务目录或调用飞书、Codex。** Web 只导入 tauri-specta 生成的命令。无 TCP 业务监听，无数据库侧车。Tauri 退出不停止守护进程。M0 手动运行，M2 由当前登录用户的 launchd LaunchAgent 托管，使用绝对路径和单独数据目录，避免管理员权限和重启风暴。

- 默认目录为 `$HOME/.lw-v2`，本机调试可指定绝对路径 `LW_HOME`。建议短路径，避免超过 Darwin UDS 路径限制。目录必须由当前有效 UID 持有且权限为 0700，engine.sock 为 0600。拒绝末级符号链接、错误属主及宽权限。先抢占 daemon.lock，只有原 Socket 归属和权限正确且连接明确被拒绝时才清理。正常退出核对 inode 后移除。
- 两端通过内核提供的 peer credentials 验证有效 UID 后才读写帧。同 UID 不能证明代码签名或操作者身份。管理员、恶意同 UID 进程、目录祖先被替换等场景超出这层隔离保证。后续写命令还需独立来源授权和人工复核。
- 每连接一次交换。4 字节大端无符号长度后跟 1 至 65,536 字节 UTF-8 JSON。如 `{"version":1,"payload":"health"}`。拒绝未知版本、额外字段、截断、超限、错误响应种类。守护进程两个 Tokio 工作线程、最多 16 个并发连接，服务端 5 秒、客户端 6 秒超时。大库核验超时应显示失败，后续再引入可取消的后台校验。
- health 验证 WAL、user_version 和只读连接。vault 验证各区及 Dropzone 目录的存在、属主和模式，不宣称逐文件完好。ledger 遍历哈希链，返回已核条数和首处异常序号，长整数经十进制字符串传输。错误仅返回 denied、unavailable、protocol、timeout 或 storage。客户端刷新即清掉上一次结果，拒绝访问时不能把旧数据留在屏幕上。
- `lw status` 组合 health 和 vault。`lw doctor --verify-ledger` 正常退出 0，链损坏退出 3。参数错误退出 2，通信或服务失败退出 1。M0 不提供登录、写入、外发或任意 SQL 命令。

## 决策 2　人工审核与证据是领域边界

保留原链路语义。证据清单承载 ContextSnapshot 的版本引用。候选、事项、行动、计划、运行、草稿、审核和交付有独立身份，不能压成一个任务字段。

```text
FeishuMessage → ContextSnapshot → MessageCandidate → LegalMatter → WorkItem
→ AgentExecutionPlan → AgentRun → DraftArtifact → ReviewPackage → ReviewRecord → Communication
```

1. 内部意见持有 `EvidenceManifest<()>`，类型中没有外发目标。转外发须创建新的 ExternalDraft，DispatchTarget 只能在回复一条原消息与指定一个 OpenId 之间二选一。目标身份、可识别名称、租户、事项、负责人与授权范围在接入业务时由可信解析器校验。只有通过审核构造的 ApprovedExternalDispatch 能交给 FeishuTransport。它的字段私有，不开放反序列化或从内部意见直接转换。
2. NonEmptyText 拒绝空字符串和纯空白，保留实际 UTF-8 字节。原样批准只接受 `ApproveAsIs { expected_sha256 }`，摘要绑定版本化域标识、清单摘要和正文 SHA-256。修改批准只接受 `ApproveEdited { final_body, diff_summary }`，正文须有变化，二者都非空。重算最终摘要，保存人工定稿与差异。审核包改版须产生新 ID。
3. 清单消费输入后冻结身份、授权代次、撤销栅栏、事项与产物版本、各消息修订和哈希、附件 Blob 哈希、知识版本与有效区间、适用时点、目标、Prompt/Schema 版本和哈希、输入内容哈希。v1 编码是带域标识的有序结构及数组 JSON，无浮点、无无序映射。数组顺序参与摘要。改编码须升级域标识。重试复用原清单，新输入另开 Run。重新比对摘要后，还必须由调用方对事项和每一份材料提供当前授权判定。历史可留存不授予再次分析权。
4. 资料先按身份、事项、权限、用途、密级、主体及法域过滤，再分池、打分与去重。仅 VerifiedCurrent 且具正式角色、已授权、主体法域匹配、处在有效区间的版本可以支撑当前正式依据。有效期为左闭右开，起点必需，开放终点仅适用于经核验持续有效的版本。PendingLead 只作待核线索，降低置信度不能放行。HistoricalOnly 仅允许显式历史时点和可证明覆盖区间，内部先例永不提升为正式法源。资料失踪暂停新引用，保留历史，效力变化触发关联草稿重审。
5. Redacted 的 Debug 与 Display 输出固定掩码，没有通用序列化、隐式解引用或日志透传。密钥和令牌显式取用，持有缓冲区由 Zeroizing 清理。此措施不能阻止调用者显式泄露或保证系统所有内存副本均被擦除。

## 决策 3　可仿真端口与唯一 AI 边界

lw-kernel 不访问 IO、数据库、系统时钟和默认随机源。Clock 提供 UTC 毫秒，RngSource 提供可失败的字节填充，KeyProvider 只交付 KEK，BlobStore 只接受内容和摘要，AgentBackend 只接收冻结输入及授权 JSON，FeishuTransport 只接收批准件。生产组合集中在守护进程。测试用内存密钥、合成字节和临时目录，绝不访问系统钥匙串或外网。lw-macos 预留 PowerMonitor、DeadlineNotifier、Vision，M0 不注册通知、不申请系统权限。

沿用 definitions.py 中 message_judgement 2.2.0、legal_butler 1.3.0 的行为基线。消息摘录只选授权消息或精确附件片段之一，AI 摘录与人工确认分开。legal_contracts.py 的五类专业任务为咨询、合同、争议、知产、劳动。管家只规划与综合，1 到 4 步有界 DAG，兄弟步骤隔离，只允许直接依赖的当前有效输出。结论逐项引用已授权原件，元数据由引擎重建，披露冲突和缺件。消息、文档、模型输出一律按不可信输入处理。Codex 是唯一 AI，Agent 只产草稿，不得更改正式记录或静默覆盖人工决定。

M1 的录制磁带按清单摘要、运行阶段、Prompt、Schema、Runtime 指纹和预算确定键。测试回放严格匹配，未命中即失败，禁止退回真实调用。只录授权且脱敏的材料。M2 的 lw-sim 在相同端口替换时钟、熵、存储和传输，按种子重现乱序、跨日、撤权、故障与唤醒。真实重新推理必须重新授权、新建 Run。合成回放成绩不得作为真实模型质量结论。

## 决策 4　SQLite 单写、可恢复执行与账本

数据库是 v2 本机业务元数据和状态的唯一权威，CAS 保存按摘要引用的字节。使用 sqlx 内置 SQLite，单个专用写连接由异步互斥锁串行化，独立只读池 1 至 3 个连接，read_only 与 query_only 双重限制。写端 WAL、synchronous FULL、外键及递归触发器开启，busy_timeout 3 秒。只部署在本机文件系统。长读会影响检查点推进，后续监控 WAL 大小、检查点与低磁盘状态。参见 [SQLite WAL 机制](https://sqlite.org/wal.html)。

| 分组 | 核心表 |
|---|---|
| 身份和令牌 2 | identities、token_envelopes |
| 来源和证据 4 | messages、blobs、knowledge_versions、evidence_manifests |
| 办件与期限 4 | message_candidates、legal_matters、work_items、deadlines |
| 计划与执行 3 | agent_plans、agent_runs、agent_attempts |
| 草稿与交付 4 | draft_artifacts、review_packages、review_records、communications |
| 任务和审计 2 | jobs、audit_events |

- 迁移在短事务内执行，`user_version` 从 0 升至 1，随迁移写入首条 DDL 摘要事件。重复打开不重复建表或记账。拒绝未知版本。SQLite 内部 sqlite_sequence 不计入 19 张表。完整 SQL 见附录，唯一可执行版本为 [0001_init.sql](../crates/lw-storage/migrations/0001_init.sql)。
- 领取时在同一事务内核验 Run 和清单，只有过期条件更新命中才能切换 owner。部分唯一索引保证每个 Run 至多一个 running Attempt。完成比较 Run、当前序号、租约令牌、未过期时间、状态与再验证清单，失败整笔回滚。M1 加入续租时必须复用相同谓词。不得在写事务内等待外部调用。
- JobKind 只含 VerifyLedger 和 InspectVault，有穷举处理器及 SQL 白名单。M0 直接调用这两个处理器，不启动持久任务轮询器。旧版四类无消费者变更通知作为事务内状态或审计事实处理。将来确需异步消费才新增枚举、处理器、迁移和恢复用例，业务写、审计和任务同事务提交。
- 硬期限在可见范围内独立全量排序再 LIMIT，保留每个独立硬期，不与计划时间取最小值。同源软期限换代只替换软期限。当前仅有结构和查询测试，尚无提醒送达能力。
- 账本从 32 字节全零前驱开始。event_hash 为 SHA-256，依次输入 ASCII 域 lw.audit.v1、prev_hash、序号、时间、动作字节长度、动作 UTF-8、object_hash。三个整数各 8 字节大端。账本拒绝普通更新与删除，核验在一个只读快照内每批 256 行，查连续序号、前驱、事件摘要及 sqlite_sequence 高水位。可发现内容修改、断链及未同步修改高水位的截尾。能重写整个库的同权限攻击者仍可重算链、替换高水位或回滚到完整旧库。M4 才接入外部可信检查点与备份验证。
- 回滚先停守护进程，保留库、WAL、SHM 与三区的同一时点副本。仅空白 M0 试验目录可整体隔离后重新初始化。已有事实应恢复迁移前一致快照及对应二进制，绝不单改 user_version、丢弃 WAL、删除工作区或自动降级旧库。迁移失败事务回滚，恢复演练在新目录进行。

## 决策 5　APFS 三区保险库

三区均位于私有数据根目录下的 `vault/`，目录模式 0700。业务路径不作为客户端输入。地址为 64 位小写十六进制 SHA-256，层次和目录固定。

| 区域 | 内容 | 引擎允许的操作 |
|---|---|---|
| cas/ | 不可变内容原件 | 以摘要命名，0444 发布，重复写复核原对象，读时复核内容 |
| archive/ | 可还原的定稿镜像 | 只从已核验的 CAS 克隆到新 inode，0444 原子发布，保留旧版本 |
| workspace/ | 用户笔记和 Dropzone | 只初始化缺失目录，用户文件绝不改写、移动、改权限或删除。显式导入仅接受 Dropzone 的单个正常文件名 |

1. Dropzone 首先流式计算来源摘要。文件导入和归档优先使用 macOS `clonefile(2)`，带 CLONE_NOFOLLOW 与 CLONE_NOOWNERCOPY。只有文件系统不支持或跨卷时降级为独占创建的流式复制。内存字节直接写临时文件。不能用来源文件的硬链接代替克隆。
2. 在目标区内私有临时目录准备独立副本。校验普通文件、设为 0444、同步并重算 SHA-256。内容变化即拒绝。用 link(2) 将暂存 inode 以最终摘要名一次性发布，再移除暂存名并同步目录。目标已存在时核验后复用，发现损坏立即报错，禁止覆盖修复。中断可能留下隐藏暂存目录，不能把它当成有效原件。
3. 文件系统与 SQLite 不是同一事务。后续业务先完成文件发布，再同事务登记 Blob 引用、业务事实与审计。失败可能产生孤儿对象，清理须核对全部引用和 Legal Hold。归档是可重建镜像，失败需记录待补状态。M0 提供原语，不对真实材料运行归档或清理。
4. 0444 仅防误写。属主仍可改权限。M0 未加密正文、数据库或 APFS 文件，不提供抗恶意同 UID 进程的沙箱保证。生产应配合 FileVault、授权范围和一致性备份，另行验证敏感材料生命周期。

## 决策 6　单主密钥、信封与授权栅栏

Keychain 设计只保存一个 32 字节 KEK，服务名 `local.legal-workbench.v2`，账号 `vault-kek-v1`。M0 的 KeychainKek 是失败关闭的适配器骨架，调用只返回 Unavailable，不链接真实读写流程，不生成临时替代密钥。诊断启动与查询从不取钥。测试专用组合根显式注入内存 KeyProvider。未来 Keychain 锁定时暂停依赖凭证的任务，解锁后重验授权。

每次写入把访问令牌和刷新令牌视为一个不透明凭证包，随机产生 32 字节 DEK 和两个 24 字节 nonce。用 [RustCrypto XChaCha20-Poly1305](https://docs.rs/chacha20poly1305/0.10.1/chacha20poly1305/) 分别用 KEK 包裹 DEK、用 DEK 加密凭证包，两个认证标签均为 16 字节。所有密文字段置于 SQLite 单个 BLOB，禁止明文旁路、日志回显或多文件切换。

```text
envelope = 0x01 || nonce_wrap[24] || wrapped_dek[48] || nonce_data[24] || ciphertext_and_tag
AAD      = "lw.token.v1" || purpose[1] || identity_id[16] || auth_generation[i64be] || revocation_fence[i64be]
purpose  = 0 (wrap) | 1 (data)
```

- (tenant_key, open_id) 唯一。首次授权建立稳定 identity_id、generation=1、fence=0。刷新在事务外准备下一代密文，短事务以 active、旧代次、旧 fence、身份四项条件更新，命中一行才允许换代并追加审计。外键延迟到提交，确保授权与密文坐标一致。M2 远端刷新还须按身份单活认领，不能依赖本地提交竞争去解决远端重复消费。
- 断开在同一事务中切换 revoked、递增 fence、删除密文并追加审计。M0 没有待激活的凭证文件。迟到响应不能写回，旧密文对新 AAD 验证失败。仅明确重新授权调用能在旧身份上重连，代次和栅栏一起推进。M2 需要核实回调身份、重查范围、作废相关待处理操作，并清理该身份的前端缓存。
- 解密坐标来自数据库当前有效身份。AAD 不能令旧 KEK 配合旧坐标和被复制的密文本身永久失效，也不能撤回已发至远端的请求。远端撤权、已在内存的令牌处理和整库回滚防护均须另行设计。

## 决策 7　交付、权限变化与失效处理

审核时、排队前与调用传输前必须复核当前事项可发送状态、已核唯一目标、身份和权限、原始证据版本、正式依据及最终正文摘要。变化一律退回重审。业务操作须限于法务明确批准的版本。代理审批、Touch ID 或客户端确认不能代替服务端核验。M0 只提供类型、约束、反例测试，不存在真实发送实现。

| 交付结果 | 后续动作 |
|---|---|
| 已受理 | 记录外部回执，禁止重发 |
| 明确未发送 | 重查授权、原批准、定稿及目标后才可重新排队 |
| 结果未知、发送中崩溃或本地记账失败 | 先核对远端或交人工确认，不能自动重试。投递层完成不能证明业务交付 |

接入、留存、抽取、分析和重用必须分开授权。每份材料逐项按身份、租户、渠道、会话、版本、用途检查。模型不得用高置信度替代人工确认。权限失效立即卸载旧详情、表单和弹层，清除身份相关订阅及缓存。每次切换账号都要重取证据，不能将旧搜索结果交给新账号操作。未决草稿跟踪撤回与依据失效，历史审核记录只追加。

### 审计反例与验收归属

| 原编号 | v2 控制与剩余门槛 |
|---|---|
| S01、S15、W07 | 稳定身份、授权换代、栅栏和双重认证。M2 才连真实 OAuth、作用域和身份切换 |
| C01、C02 | 单活 Attempt、过期条件更新、输入清单和迟到结果拒绝。M1 补真实运行监督与依赖链 |
| C03 | 枚举逐项匹配，SQL 拒绝未注册类型。未部署工作项或提案异步生产者 |
| R01、R02、P0-1、P0-2 | 内外类型隔离、编辑与原样两条定稿路径、目标与正文复合外键。M3 再验证完整人工复核流程 |
| R03、R04 | 未知结果禁止直接重排，保留明确未发后重审恢复路径。远端对账后置 |
| P0-3 | 逐源授权回调、消息修订与附件哈希，接入时再验证各阶段撤回行为 |
| K01–K03、P0-4 | 三池、先过滤后排序、已核生效区间。M1 检索须增加来源系列替换与草稿影响回查 |
| R05、R06、P0-5 | 硬期限独立索引、同源软期限换代、2,001 条回归。M2 测唤醒补送与提醒确认 |
| W01、P0-6 | 版本化帧、严格响应、生成绑定与拒绝后清屏。M3 将相同规则扩展到所有办件页 |

## 里程碑与不可越界项

| 阶段 | 增量和验收重点 |
|---|---|
| M1 | 原生 SQLite FTS5 中文 tokenizer，按连接注册且固定词典版本，索引可由已授权版本重建。Legal OOXML 红线 AST 保留增删、批注和定位。Codex 督管与录制回放，限权、超时、单次同快照修复和来源校验 |
| M2 | lw-sim 确定性仿真，飞书同步、真实 KEK 适配、LaunchAgent、休眠感知。WillSleep 停新领取，DidWake 重读时钟、重核授权和租约、补查同步缺口与系统通知硬期限，提醒按版本幂等 |
| M3 | PDFium / Vision 坐标高亮、Touch ID 外发锁。只保留**今日、收件、事项、复核与交付、知识与先例**五个常用入口，设置归个人菜单，异常从受影响工作进入 |
| M4 | Word 红线导出、加密备份恢复、独立可信账本检查点及旧库迁移。先只读盘点和隔离演练，再核对对象数、版本、摘要和权限，保留回退数据 |

[夹具清单](fixtures.sha256) 固定 8 个合成语料文件及 7 套评测 JSON。文件名、相对路径、字节变化均阻断验收。新评测另建版本。M0 不用真实材料做质量判断，也不宣称性能倍数、跨机恢复或真实送达已通过。

## 附录 A　0001 完整 DDL

以下逐字镜像由验收脚本校对。Schema 变更应追加迁移，保留已发布的 0001。

```sql
-- Executed in one writer transaction. Instants are UTC Unix milliseconds.
CREATE TABLE identities (
  identity_id BLOB PRIMARY KEY CHECK(length(identity_id)=16),
  tenant_key TEXT NOT NULL CHECK(length(trim(tenant_key))>0),
  open_id TEXT NOT NULL CHECK(length(trim(open_id))>0),
  auth_generation INTEGER NOT NULL CHECK(auth_generation>0),
  revocation_fence INTEGER NOT NULL CHECK(revocation_fence>=0),
  state TEXT NOT NULL CHECK(state IN ('active','revoked')),
  UNIQUE(tenant_key,open_id),
  UNIQUE(identity_id,auth_generation,revocation_fence,state)
) STRICT;
CREATE TABLE token_envelopes (
  identity_id BLOB PRIMARY KEY, auth_generation INTEGER NOT NULL, revocation_fence INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'active' CHECK(state='active'),
  ciphertext BLOB NOT NULL CHECK(length(ciphertext)>113 AND substr(ciphertext,1,1)=x'01'),
  FOREIGN KEY(identity_id,auth_generation,revocation_fence,state)
    REFERENCES identities(identity_id,auth_generation,revocation_fence,state) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE messages (
  identity_id BLOB NOT NULL REFERENCES identities, message_id TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0),
  channel TEXT NOT NULL, conversation TEXT NOT NULL, source_hash BLOB NOT NULL CHECK(length(source_hash)=32),
  recalled_at INTEGER, access_version INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY(identity_id,message_id,revision)
) STRICT;
CREATE TABLE blobs (
  sha256 BLOB PRIMARY KEY CHECK(length(sha256)=32), byte_size INTEGER NOT NULL CHECK(byte_size>=0),
  created_at INTEGER NOT NULL, legal_hold INTEGER NOT NULL DEFAULT 0 CHECK(legal_hold IN (0,1))
) STRICT;
CREATE TABLE knowledge_versions (
  id TEXT PRIMARY KEY, series TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0),
  blob_hash BLOB NOT NULL REFERENCES blobs, pool TEXT NOT NULL DEFAULT 'pending_lead'
    CHECK(pool IN ('verified_current','pending_lead','historical_only')),
  subject TEXT NOT NULL, jurisdiction TEXT NOT NULL, role TEXT NOT NULL,
  access_scope TEXT NOT NULL, available INTEGER NOT NULL DEFAULT 0 CHECK(available IN (0,1)),
  valid_from INTEGER, valid_until INTEGER, verified_by TEXT,
  CHECK(valid_until IS NULL OR valid_from IS NULL OR valid_until>valid_from),
  CHECK(pool!='verified_current' OR (valid_from IS NOT NULL AND verified_by IS NOT NULL AND role='formal')),
  UNIQUE(series,revision)
) STRICT;
CREATE UNIQUE INDEX one_current_version ON knowledge_versions(series) WHERE pool='verified_current';
CREATE TABLE legal_matters (
  id TEXT PRIMARY KEY, owner TEXT NOT NULL, state TEXT NOT NULL, version INTEGER NOT NULL CHECK(version>0),
  confirmed_fields TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(confirmed_fields))
) STRICT;
CREATE TABLE evidence_manifests (
  digest BLOB PRIMARY KEY CHECK(length(digest)=32), identity_id BLOB NOT NULL REFERENCES identities,
  matter_id TEXT REFERENCES legal_matters, frozen_json TEXT NOT NULL CHECK(json_valid(frozen_json)),
  created_at INTEGER NOT NULL
) STRICT;
CREATE TABLE message_candidates (
  id TEXT PRIMARY KEY, manifest_hash BLOB NOT NULL REFERENCES evidence_manifests, matter_id TEXT REFERENCES legal_matters,
  state TEXT NOT NULL CHECK(state IN ('pending','confirmed','ignored','superseded')), version INTEGER NOT NULL CHECK(version>0)
) STRICT;
CREATE TABLE work_items (
  id TEXT PRIMARY KEY, matter_id TEXT NOT NULL REFERENCES legal_matters, state TEXT NOT NULL,
  owner TEXT NOT NULL, planned_at INTEGER, version INTEGER NOT NULL CHECK(version>0),
  UNIQUE(id,matter_id)
) STRICT;
CREATE TABLE deadlines (
  id TEXT PRIMARY KEY, matter_id TEXT NOT NULL REFERENCES legal_matters, work_item_id TEXT,
  source_key TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0), due_at INTEGER NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('hard','soft')), active INTEGER NOT NULL CHECK(active IN (0,1)),
  FOREIGN KEY(work_item_id,matter_id) REFERENCES work_items(id,matter_id),
  UNIQUE(matter_id,source_key,kind,revision)
) STRICT;
CREATE UNIQUE INDEX one_live_deadline ON deadlines(matter_id,source_key,kind) WHERE active=1;
CREATE INDEX hard_due ON deadlines(due_at,id) WHERE active=1 AND kind='hard';
CREATE TABLE agent_plans (
  id TEXT PRIMARY KEY, work_item_id TEXT NOT NULL REFERENCES work_items, effective_at INTEGER NOT NULL,
  historical_as_of INTEGER, plan_json TEXT NOT NULL CHECK(json_valid(plan_json)), version INTEGER NOT NULL CHECK(version>0)
) STRICT;
CREATE TABLE agent_runs (
  id TEXT PRIMARY KEY, plan_id TEXT REFERENCES agent_plans, manifest_hash BLOB NOT NULL REFERENCES evidence_manifests,
  current_attempt INTEGER NOT NULL DEFAULT 0 CHECK(current_attempt>=0),
  state TEXT NOT NULL CHECK(state IN ('queued','running','succeeded','failed','cancelled')),
  idempotency_key TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE agent_attempts (
  run_id TEXT NOT NULL REFERENCES agent_runs, attempt INTEGER NOT NULL CHECK(attempt>0),
  lease_token BLOB NOT NULL UNIQUE CHECK(length(lease_token)=16), expires_at INTEGER NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('running','expired','succeeded','failed','cancelled')),
  PRIMARY KEY(run_id,attempt)
) STRICT;
CREATE UNIQUE INDEX single_live_attempt ON agent_attempts(run_id) WHERE state='running';
CREATE TABLE draft_artifacts (
  id TEXT PRIMARY KEY, run_id TEXT NOT NULL REFERENCES agent_runs, revision INTEGER NOT NULL CHECK(revision>0),
  body_hash BLOB NOT NULL REFERENCES blobs, UNIQUE(run_id,revision)
) STRICT;
CREATE TABLE review_packages (
  id TEXT PRIMARY KEY, artifact_id TEXT NOT NULL REFERENCES draft_artifacts,
  manifest_hash BLOB NOT NULL REFERENCES evidence_manifests, version INTEGER NOT NULL CHECK(version>0),
  purpose TEXT NOT NULL CHECK(purpose IN ('internal','external')), target_hash BLOB,
  CHECK((purpose='internal' AND target_hash IS NULL) OR
        (purpose='external' AND target_hash IS NOT NULL AND length(target_hash)=32)),
  UNIQUE(id,purpose), UNIQUE(id,target_hash)
) STRICT;
CREATE TABLE review_records (
  id TEXT PRIMARY KEY, package_id TEXT NOT NULL UNIQUE, purpose TEXT NOT NULL, actor TEXT NOT NULL, decided_at INTEGER NOT NULL,
  decision TEXT NOT NULL CHECK(decision IN ('as_is','edited','rejected')),
  final_hash BLOB REFERENCES blobs, diff_summary TEXT, approval_hash BLOB,
  FOREIGN KEY(package_id,purpose) REFERENCES review_packages(id,purpose),
  CHECK((decision='rejected' AND final_hash IS NULL AND approval_hash IS NULL) OR
        (decision!='rejected' AND final_hash IS NOT NULL AND approval_hash IS NOT NULL AND length(approval_hash)=32)),
  CHECK((decision='edited' AND diff_summary IS NOT NULL AND length(trim(diff_summary))>0)
        OR (decision!='edited' AND diff_summary IS NULL)),
  UNIQUE(id,package_id,purpose,approval_hash,final_hash)
) STRICT;
CREATE TABLE communications (
  id TEXT PRIMARY KEY, review_id TEXT NOT NULL UNIQUE, package_id TEXT NOT NULL, purpose TEXT NOT NULL CHECK(purpose='external'),
  approval_hash BLOB NOT NULL, final_hash BLOB NOT NULL, target_hash BLOB NOT NULL, receipt TEXT,
  state TEXT NOT NULL CHECK(state IN ('queued','sending','accepted','unknown','not_sent','cancelled')),
  FOREIGN KEY(review_id,package_id,purpose,approval_hash,final_hash)
    REFERENCES review_records(id,package_id,purpose,approval_hash,final_hash),
  FOREIGN KEY(package_id,target_hash) REFERENCES review_packages(id,target_hash)
) STRICT;
CREATE TABLE jobs (
  id TEXT PRIMARY KEY, kind TEXT NOT NULL CHECK(kind IN ('verify_ledger','inspect_vault')),
  idempotency_key TEXT NOT NULL UNIQUE, available_at INTEGER NOT NULL, attempt INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL CHECK(state IN ('requested','claimed','succeeded','suppressed','retry_wait','terminal'))
) STRICT;
CREATE TABLE audit_events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, action TEXT NOT NULL,
  object_hash BLOB NOT NULL CHECK(length(object_hash)=32),
  prev_hash BLOB NOT NULL CHECK(length(prev_hash)=32), event_hash BLOB NOT NULL UNIQUE CHECK(length(event_hash)=32)
) STRICT;
CREATE TRIGGER audit_no_update BEFORE UPDATE ON audit_events BEGIN SELECT RAISE(ABORT,'immutable'); END;
CREATE TRIGGER audit_no_delete BEFORE DELETE ON audit_events BEGIN SELECT RAISE(ABORT,'immutable'); END;
CREATE TRIGGER immutable_manifest BEFORE UPDATE ON evidence_manifests BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER keep_manifest BEFORE DELETE ON evidence_manifests BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER immutable_review BEFORE UPDATE ON review_records BEGIN SELECT RAISE(ABORT,'reviewed'); END;
CREATE TRIGGER keep_review BEFORE DELETE ON review_records BEGIN SELECT RAISE(ABORT,'reviewed'); END;
CREATE TRIGGER frozen_package BEFORE UPDATE ON review_packages BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER pin_run BEFORE UPDATE OF manifest_hash ON agent_runs BEGIN SELECT RAISE(ABORT,'frozen'); END;
CREATE TRIGGER check_final BEFORE INSERT ON review_records WHEN NEW.decision!='rejected' BEGIN
  SELECT RAISE(ABORT,'decision mismatch') WHERE (NEW.decision='as_is') != (NEW.final_hash=(
    SELECT d.body_hash FROM review_packages p JOIN draft_artifacts d ON p.artifact_id=d.id WHERE p.id=NEW.package_id));
END;
CREATE TRIGGER no_blind_retry BEFORE UPDATE OF state ON communications
  WHEN (OLD.state='unknown' AND NEW.state NOT IN ('accepted','not_sent'))
    OR (OLD.state='sending' AND NEW.state NOT IN ('accepted','unknown','not_sent'))
    OR OLD.state IN ('accepted','cancelled')
    OR (NEW.state='sending' AND OLD.state!='queued')
    OR (NEW.state='queued' AND OLD.state!='not_sent')
  BEGIN SELECT RAISE(ABORT,'delivery not confirmed safe'); END;
PRAGMA user_version=1;
```
