# ADR-002　个人只读同步、硬期限和 Codex 确认

2026-12-12 · M2 已采纳 · [RFC-001](RFC-001-local-legal-engine-architecture.md) · [验收记录](M2-verification.md)

## 1　权限与同步

延续 [ADR-001 的 3A](ADR-001-m1-decisions.md)。唯一飞书身份是个人 OAuth。发现会话只读元数据，默认 `unapproved`，不取消息，也不创建分析任务。`allowed` 需法务明确选择。`paused` 和 `excluded` 立即使在途页和原材料快照过期。状态变更使用 `scope_version` 乐观锁，递增 `sync_fence`，重置检查点，再批准时按已选窗口回溯。账号与会话 ID 共同确定作用域。

| 操作 | 允许范围与失败处理 |
|---|---|
| 个人授权 | [授权码](https://open.feishu.cn/document/common-capabilities/sso/api/obtain-oauth-code) 使用 PKCE S256、独立随机 state、五分钟有效期、一次消费。只在内存保存 verifier。回调由用户从浏览器复制到桌面端，未安装 URL handler。 |
| 权限 | `offline_access` 用于轮换，`im:chat:readonly` 发现群组，`im:message:readonly` 与 `im:message.p2p_msg:get_as_user`、`im:message.group_msg:get_as_user` 读取指定会话历史，`docx:document:readonly` 读取关联文档。授权响应缺少范围或超出白名单时拒绝保存。[会话历史接口](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/reference/im-v1/message/list.md) |
| 单聊 | [群列表](https://open.feishu.cn/document/server-docs/group/chat/list.md)不枚举个人单聊。允许登记已知的 `oc_` 会话 ID 和本地名称，登记与批准分开。实际可读范围仍由个人令牌和飞书服务端决定。 |
| 消息资源 | 仅对批准范围使用个人令牌尝试 GET。[资源接口](https://open.feishu.cn/document/server-docs/im-v1/message/get-2.md)当前列出 `tenant_access_token`，个人下载能力尚待平台确认。无权、无字节或无法提取时不可授权。M2 不换取租户令牌，不增设机器人、Webhook、长连接、发信或上传路径。 |
| 网络 | `lw-integrations` 通过 macOS 自带 `/usr/bin/curl` 访问固定 HTTPS 主机，禁用默认配置和重定向。令牌和请求体经标准输入传递。仅换码与[刷新](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/authentication-management/access-token/refresh-user-access-token.md)可 POST。没有任意 URL 代理。测试只用 Fake。 |
| 回溯 | 默认 7 天，可选 30 和 90 天。按创建时间升序，50 条一页，单轮最多 10 页。每页与检查点同事务，终页推进水位，下轮重叠 60 秒。未完成窗口保留原起止时间与游标。重复游标按摘要熔断，429 至少等待 60 秒。 |
| 修订 | 同一账号的消息按来源时间和来源修订比较。撤回墓碑优先于创建、编辑，父消息和根消息一并校验。云文档先后读取版本号，版本发生变化时放弃该页。按摘要复用正文，按单调来源修订选择当前版本。新修订撤销旧授权，A→B→A 留三条版本、两份正文。 |

主密钥只由显式 `--use-keychain` 装配的 Security.framework 提供，Service 为 `local.legal-workbench.v2`，Account 为 `vault-kek-v1`。只保存一个 32 字节 KEK。每个令牌包使用随机 DEK、XChaCha20-Poly1305 和独立 nonce。两层 AAD 分别绑定用途及 `identity_id / auth_generation / revocation_fence`。钥匙串不可用时返回锁定状态，阻止依赖凭证的同步，禁止退化为文件密钥。SQLite 正文、CAS、归档未做全文加密。

刷新先以当前代次和撤销计数认领 60 秒独占权，再访问远端。提交须匹配认领令牌、有效期、身份状态和两个计数。断连事务一次完成删除密文、清除认领、递增撤销计数、暂停范围、停用任务、删除检查点和写审计。同一 `(tenant_key,open_id)` 重连复用稳定 ID，推进两个计数，原同步范围需重新批准。远端一次性令牌已消耗而本地未能落盘时需重新授权。

断连后隐藏收件箱。只有显式清理操作才可删除无证据关联的消息修订、从属缓存和无引用的云文档正文。保留墓碑、已关联事项、已确认候选、意见、审核记录与相关附件。共享 CAS 不做物理清扫，清理按钮不承诺安全擦除磁盘字节。

## 2　材料网关与确认

`lw-kernel::SourceAccessPolicy` 定义统一准入条件。存储层从同一 SQLite 快照还原身份、会话、修订、父根墓碑、事项关联及逐件授权。模型不能指定任意本地路径或直接传入正文。限定本机主体、CN 和 local。正式依据只取核验有效且非 `restricted` 的版本。显式参考块只能作参考，专案保密先例不能发送。内部先例默认限制，核验抽屉可设置保密标识。常见凭证形态在内容进入模型前被拦截，启发式检查不能保证识别任意无标记秘密。

1. `preview_codex_manifest` 按选中事项生成只读候选快照，列出消息数、逐件授权文件名、制度版本、排除原因和上下文 UTF-8 字节数。Token 按字节数除以四向上取整，不含固定提示词和协议开销。
2. 引擎保管候选内容，返回随机 256 位票据。最多 16 份，两分钟过期，重启或断连即失效。确认只接收一次性票据，禁止改写预览载荷。再次验证并冻结 `EvidenceManifest`，写入运行与上下文后方可启动。`RunLocalOpinion` 旧入口只允许离线回放。
3. 运行前、心跳与产物提交事务重验来源、授权版本、正文摘要和知识效力。失效即中止并拒绝业务写入。撤权无法收回此前已被远端接收的字节。系统只生成内部草稿，保留 M1 的引用核验和归档。
4. 默认走严格磁带。只有正式模式显式设置 `LW_RUNTIME=codex`、绝对路径 `LW_CODEX_BIN` 和 `CODEX_API_KEY`，并在桌面确认当次预览，才允许启动真实 CLI。`--offline` 忽略在线环境变量，禁与其他运行开关混用。

| 阶段 | 默认总时限 | stdout 上限 | 配置前缀 |
|---|---:|---:|---|
| 分流 | 90 秒 | 64 KiB | `LW_TRIAGE_` |
| 专项 | 240 秒 | 256 KiB | `LW_SPECIALIST_` |
| 综合 | 240 秒 | 256 KiB | `LW_SYNTHESIS_` |

后缀为 `SECONDS` 或 `OUTPUT_BYTES`，范围分别为 1–600 和 1–262144。总时限包含管道 I/O 和至多一次原快照格式修复。分流预算为后续调用预留，不对飞书新消息自动分析。M1 磁带的预算哈希保留原录制值，不能因环境变量变化回退在线运行。

## 3　时钟、提醒与租约

业务固定 `Asia/Shanghai`，以 Unix 毫秒存储绝对时间。硬期限和软计划分别按事项、来源、类型、修订管理，延期原子停用旧版并追加新版。人工确认绑定 ID 与修订号。过期且未确认的硬期限在列表持续标红，已确认、延期或结项的旧版停止提醒。客户端按 `(due_at,id)` 顺序遍历所有活动硬期限。

- 自然到期时间永不顺延。常规档位为 72、24、2 小时及到点。非工作日另加前一工作日 09:30。内置[年度 JSON](../config/cn-holidays.json)依据[2026 年通知](https://www.beijing.gov.cn/zhengce/zhengcefagui/202511/t20251104_4258873.html)和[2027 年通知](https://chinajob.mohrss.gov.cn/h5/c/2026-11-09/635850.shtml)。调休工作日优先，缺失年份按周一至周五。正式进程可用 `LW_CALENDAR` 指向本地替换表，重启读取。
- `--native` 通过 [NSWorkspace](https://developer.apple.com/documentation/AppKit/NSWorkspace/didWakeNotification) 和主线程运行循环监听。WillSleep 持久化时间并阻断新任务。DidWake 重读时钟，只有睡前仍有效的 fast_io 租约能顺延，最长 36 小时。同步、刷新和 Agent Attempt 走原过期条件。重启时也处理未结束的睡眠记录。
- 扫描所有活动、未确认硬期限。同一版本错过多个档位只选最紧急一档，逾期选择 `overdue_wake`，其余写 suppressed。唯一键为期限 ID、修订、档位。先持久化再投递，通知标注睡眠遗漏。拒绝或失败保留待重试。系统接受请求后记 delivered_at，点击记 clicked_at，点击不代替人工确认。系统接收和 SQLite 提交之间无法实现跨进程原子性，使用稳定通知标识降低重复风险。
- 三个 Tokio 信号量分别限制 fast_io、feishu_sync、codex_exec 为 2、2、1。数据库单写者认领，完成时核验租约。守护进程启动补归档、恢复到期租约与检查点，清理失去确认的推理任务。重试任务不能自动重发模型请求。LaunchAgent 仅管理 plist，默认不启用个人鉴权和在线模型。

## 4　迁移、兼容性与测试

`0001`、`0002`、夹具清单及内容冻结。仅 [0003](../crates/lw-storage/migrations/0003_m2_sync_deadlines_and_sim.sql) 改动结构，在同一事务写 `user_version=3` 与 `schema.m2` 审计。零 ID 的本地占位行不可激活、不可轮换。生产回退需停机并恢复升级前一致备份与配套旧二进制，禁止手改版本号或删审计。迁移事务失败由 SQLite 回滚。

UDS 协议 v1 的请求限 64 KiB，响应限 2 MiB。版本、消息、范围和硬期限以游标加 1–100 的页长查询。客户端需与引擎同步更新。意见检索提取最多八个不同法律词或条款号，FTS5 OR 召回后按覆盖率、BM25、权重精排。跨文件名替代需明确选择旧版 ID，事务中同步撤下旧版并返回关联意见。

`lw sim` 仅启动同目录 `lw-sim`。种子驱动虚拟时钟、随机字节、故障顺序与重开点。独立临时库运行真实迁移、WAL 事务、Fake、CassetteRunner 和 RecordingNotifier。仿真覆盖应用事件交错，无法证明操作系统或网络的所有并发行为。M3 的 OCR、Touch ID、外发对账和正式工作台须另行确认。
