---
name: nami-code-review
description: >-
  Multi-agent parallel code review, false-positive verification, structured review
  reporting, P0/P1 fix-and-retest loop, and lesson capture SOP for Nami. Use right
  after finishing code edits and core tests (before final on-device install verification
  and git commit), when explicitly asked to review code quality/performance/correctness,
  or when invoked by nami-ship as a fallback for unreviewed large changes. Does not
  perform git commit or push.
---

# Nami 多视角代码质量审查 SOP

本规范专注于**代码写完后的质量把关与缺陷收敛**（功能正确性、性能、跨平台与 UI 合规、代码精简与测试充分性）。

> **职责边界**：本流程在完成编码与核心测试后、**最终真机安装验收与 `git commit` 之前**执行，确保“先审修 → 再真机终验 → 所验即所推”，避免真机验收返工与提交历史污染。本流程**不执行 `git commit` 或 `git push`**；提交与推送由 `.agents/skills/nami-ship/SKILL.md` 负责。

## 1. 分级触发策略与审查基线

1. **自动分级触发**：
   - **全量多子 Agent 审查（Full Review）**：满足任一条件即触发：
     1. 改动涉及 **≥ 4 个源码文件**，或跨越前端 / IPC / Rust / 平台层；
     2. 触及核心高风险链路（SQLite Schema/迁移、剪贴板采集与投递、窗口生命周期/DWM/NSPanel、全局快捷键、划词/OCR/截图、IPC 权限/ACL）；
     3. 用户明确要求代码审查、质量评估或重构把关。
   - **轻量审查（Fast Review）**：单文件小修、文案同步、纯文档或局部测试调整——跳过阶段 2 的多子 Agent 扇出，由主 Agent 直接完成精简自查、复测与经验检查。
2. **界定审查范围**：基于 `git status -u` 与当前任务 `git diff` 划定待审文件清单，严禁把无关未提交改动混入审查或修改范围。

## 2. 多子 Agent 并行探索（只读）

全量审查时，主 Agent 并行派发 **4 个只读审查子 Agent**（使用只读研究角色，**严禁修改任何源码文件**），分发完整改动文件列表、diff 与变更背景，各自独立探索并输出候选发现：

1. **功能正确性、边界与并发（Correctness & Concurrency）**
   - 核查业务逻辑、状态机漏态、异步竞态与过期回调（out-of-order IPC / stale closure / 重复触发）、错误恢复与降级路径；
   - 核查剪贴板非破坏性失败不变量、翻译内存驻留与回退纪律、Tauri 命令注册与 Webview `authorize` / ACL 一致性。
2. **性能与资源上限（Performance & Resource Bounds）**
   - 核查列表分页/流式约束、缓存/队列/并发/重试显式上限；
   - 核查 Rust `async fn` 阻塞调用、持锁 `.await`、SQLite 写锁内慢 I/O、查询索引覆盖与不必要 `clone()`/分配；
   - 核查前端无意义重渲染、事件监听器泄漏、CSS 动画性能（禁止 `transition: all` 与 layout `@keyframes`）。
3. **跨平台与 UI/样式合规（Cross-Platform & UI Standards）**
   - 对照 `.agents/skills/nami-cross-platform/SKILL.md` 与 `.agents/skills/nami-ui-standards/SKILL.md` 核查 `app_snapshot.capabilities` 守卫、双端窗口宿主对齐、DPI `var(--hairline)`、双端字体栈、Windows 滚动条/模态边界、键鼠悬停互斥（单目标 `data-hovered="true"`）与 `en`/`zh-CN` 同步；
   - 核查是否误删 `// Cross-platform:` 兼容代码或破坏 Windows 路径/文件锁可移植性。
4. **代码精简、架构与测试充分性（Maintainability & Testability）**
   - 核查重复逻辑、过长函数、深层嵌套、死代码、临时调试日志、过宽类型或过度抽象；
   - 核查改动是否具备足够的自动化回归测试（含真实 CSS `getComputedStyle` 校验或跨平台边界用例）。

**子 Agent 候选条目输出格式**：
`[维度] [初判级别 P0/P1/P2] 文件:行号 | 符号/片段 | 根因与触发路径 | 最小修复方向`

## 3. 主 Agent 逐条核验与结构化审查报告

1. **逐条读码去噪**：主 Agent 汇总全部候选条目后，**必须亲自核对对应源码与调用上下文**，逐条归类：
   - **Confirmed（确认真实问题）**：证据确凿、触发路径成立：
     - **P0（阻断）**：数据损坏/丢失、安全或权限越权、崩溃/死锁、破坏跨端编译或核心工程红线；
     - **P1（必修）**：明确功能 Bug、竞态/资源泄漏、性能上限违例、跨端/UI 规范回归、明显测试缺口或严重结构缺陷；
     - **P2（建议）**：非缺陷类的风格打磨、可选重构或轻量优化。
   - **Dismissed（驳回误报）**：注明简短驳回依据（如“已有上层守卫 / `// Cross-platform:` 刻意保留 / 无真实触发路径”），避免子 Agent 误改。
2. **输出结构化审查报告（严禁污染源码）**：
   - 将核验结果写入会话临时目录或 Artifact，**严禁写入仓库跟踪目录，严禁在源码行下插入 `// REVIEW:` 等临时批注注释**（防止破坏 JSON/TOML 语法或残留提交）。
   - 报告固定包含：① 审查范围与结论摘要；② **Confirmed P0/P1 必修清单**（锚定 `file:line`、代码片段、根因、最小修复指令与验收标准）；③ **Confirmed P2 可选建议清单**；④ **Dismissed 误报清单**。

## 4. 分级修复与复测收敛（上限 2 轮）

1. **自动修复 P0/P1，保留 P2 供决策**：
   - 将核实的 **P0 / P1** 清单交给修复子 Agent 执行（按文件无重叠分片并行，或单一修复 Agent 串行处理关联文件，严禁多个 Agent 同时编辑同一文件）；
   - **P2 建议默认不自动修改**，留待最终汇报由用户决定是否采纳。
2. **防误伤红线**：严禁在修复或精简过程中删除 `// Cross-platform:` 兼容分支、`capabilities` 守卫、`html[data-platform=...]` 覆盖或只读降级路径；严禁削弱测试断言、放宽类型检查或通过新增 `#[allow(...)]` 掩盖真实问题。
3. **强制复测与收敛上限**：
   - 修复完成后按改动范围重跑完整自动化验证（前端 `npm run build && npm test`，Rust `npm run check:rust && npm run test:rust`）；
   - 若修复引入新回归，最多允许再执行 **1 轮核验与修复（总计 ≤ 2 轮）**；第 2 轮仍未收敛则立即停止、保留现场并向用户汇报阻塞点。

## 5. 经验沉淀与审查汇报

1. **经验沉淀分流（自动化优先，去重精炼）**：
   - 凡可通过自动化稳定拦截的缺陷或跨端约束，优先补写成 Vitest、`cargo test` 或 `tests/tools/repo-invariants.test.ts` 回归用例；
   - 无法纯自动化拦截的高信噪比规律，提炼为 2–3 行「现象 → 根因 → 不变量」按领域分流写入对应 Skill：
     - UI / CSS / 弹窗 / 交互规范 → `.agents/skills/nami-ui-standards/SKILL.md`
     - macOS / Windows 平台差异、能力矩阵、CI 与双端协同 → `.agents/skills/nami-cross-platform/SKILL.md`
     - 通用架构、SQLite、性能、并发、测试与工具链反模式 → `.agents/skills/nami-lessons/SKILL.md`
2. **审查收口汇报**：向用户清晰汇总已修复的 P0/P1、保留的 P2 建议、驳回的关键误报、复测命令与结果以及经验沉淀项；涉及可见功能或原生交互时，进入 `npm run build:app && npm run install:app` 真机验收；待用户确认满意并要求提交推送时，交由 `.agents/skills/nami-ship/SKILL.md` 执行交付。
