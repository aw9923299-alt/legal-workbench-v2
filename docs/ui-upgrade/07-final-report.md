# 五入口改造报告

已检查今日、收件、事项、复核与交付、知识与先例，以及设置、审批、变更、原文侧栏。设置收到底部，优先显示硬期限和交付风险。来件可按原消息直接立案起草，选择已有事项后可在当前画面确认两项变更。审批、解锁和实际回执分开记录。知识版本可以反查关联意见并回到原文。

## 改动与证据

- `apps/web/src/Status.tsx` 处理入口检查及失联清屏。`Workbench.tsx` 组织五入口与编辑状态，`Local.tsx` 负责个人接入和期限，`Workspace.tsx` 负责知识、预览与原件。`style.css` 和 `main.tsx` 保持原项目主题。
- `src-tauri/src/main.rs` 和生成的 `bindings.ts` 连接到 UDS。`Status.test.tsx`、`scripts/e2e-m3.sh` 和 `scripts/e2e-m3.mjs` 验证交互与点击预算。
- [设计来源](03-figma-design-map.md)记录了 Figma 只读空页限制。[改造前](../../artifacts/ui-upgrade/before/m3) 12 张，[改造后](../../artifacts/ui-upgrade/after/m3) 18 张。每个视口分别保留今日、收件、事项、复核、批准和 PDF 六个状态。
- [验证口径](06-functional-qa.md)包含可复算路径。Vitest 21 项通过，三端基准均无横向溢出或控制台错误。真实 WKWebView 的检查范围与模拟认证边界见 [M3 验收](../M3-verification.md)。

## 后续

先按[手册](../M3-staging-runbook.md)验证系统授权与回跳，再以不同长度、模糊扫描件、多事项同名等合成任务开展可用性复测。现有基准覆盖可见范围内的已知目标，不能推断真实外部服务等待时间。尚无已批准的 Figma 组件库可对照。大规模事项和复核台账需要进一步压测响应体上限。
