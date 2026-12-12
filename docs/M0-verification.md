# M0 本机验收记录

2026-12-12，arm64 macOS，Rust 1.100.1、Node 24.15.0、npm 11.12.1、Tauri CLI 2.13.0。构建前补齐了项目内工具链，无全局安装。依赖准备与离线验证分开。

| 检查 | 结果 |
|---|---|
| 原仓库与基线 | 前后 Git 状态相同，原有未跟踪 ARCHITECTURE_AUDIT.md 保留。两组夹具 diff 无差异，8 份语料、7 份 JSON 的 SHA-256 清单通过 |
| 架构 | 8 个工作区成员。检查正常与构建依赖树、直接边、客户端源文件和生成绑定一致性。RFC 附录与迁移逐字相同 |
| Rust | fmt、Clippy 全目标且警告视作错误、workspace build 和 26 项测试通过。含 4 个编译失败用例，另有 4 个领域、3 个加密、10 个存储、2 个帧、2 个 IPC、1 个绑定测试 |
| 进程 | 私有测试目录下实测 0700、Socket 和数据库侧文件 0600。内存密钥守护进程与真实 CLI 跨进程测试通过，含 SIGKILL 后恢复、正常退出清理、篡改后退出码 3 |
| Web | 3 个 Vitest 用例、TypeScript 和 Vite 生产构建通过。覆盖加载、空账本、损坏、权限清屏、重连与错误脱敏 |
| 原生 | Tauri v2 调试 .app 关闭签名后构建成功。在实际 macOS WebView 点击“重新检查”，检查时间更新，显示数据库版本 1、WAL 启用、三区已检查、1 条初始化审计记录及哈希链一致 |
| 浏览器 | Playwright MCP 浏览器配置被占用，使用项目内独立 Playwright 实例测试本地构建。三个尺寸均无横向溢出或控制台错误，重试可操作。浏览器只验证无原生桥时的失败状态 |

本次新增单一诊断页，没有旧版同页基线或指定的 Figma 画板。沿用原项目 Ant Design 5、配色和字号，未做系统级 UI 改版或写入 Figma。浏览器证据为 [1440×900](../artifacts/ui-upgrade/after/browser-disconnected-1440.png)、[1024×768](../artifacts/ui-upgrade/after/browser-disconnected-1024.png)、[390×844](../artifacts/ui-upgrade/after/browser-disconnected-390.png)。

权限拒绝的跨 UID 分支通过纯判断注入，真实 Socket 双端实际验证了本用户 UID。没有创建第二个系统用户。保险库验证了权限、内容、独立 inode、并发与拒绝覆盖，未测量 APFS 的实际物理块共享比例。未测试真实钥匙串或外部服务，未进行长时性能、掉电、睡眠唤醒或整库恢复演练。此记录不构成生产上线验收。
