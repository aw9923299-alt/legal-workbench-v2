# M3 界面清单

界面运行于 Tauri v2 的单窗口。旧验证台把本机状态、知识导入、意见预览、个人接入和期限平铺。改造前用合成会话与本地 UDS 捕获 [12 张基线](../../artifacts/ui-upgrade/before/m3)，涵盖账户、材料、期限、预览及三种视口。

| 职责 | 实现位置 |
|---|---|
| 主题、初始权限、引擎诊断 | apps/web/src/main.tsx、Status.tsx |
| 导航、分诊、办件、复核 | apps/web/src/Workbench.tsx |
| 个人同步与期限 | apps/web/src/Local.tsx |
| 知识、内部意见、原件核验 | apps/web/src/Workspace.tsx |
| 生成契约及代理 | apps/web/src/bindings.ts、src-tauri/src/main.rs、lw-rpc |
| 权限、状态机、原件、证据 | lw-daemon、lw-kernel、lw-storage、lw-macos |

客户端不读库、不直接请求飞书或模型。业务页面仅用生成绑定，窗口与命令行均依赖本机守护进程。
