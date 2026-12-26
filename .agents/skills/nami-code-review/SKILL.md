---
name: nami-code-review
description: >-
  Multi-agent parallel code review, false-positive verification, structured review
  reporting, P0/P1 fix-and-retest loop, documentation sync, lesson capture, and
  pre-push/dual-OS CI closure SOP for Nami. Use after completing large, multi-file,
  or core-path changes, whenever performing quality/performance/correctness review,
  and before committing or pushing code.
---

# Nami 多视角代码审查与质量交付 SOP

本规范定义 Nami 从代码质量评估、缺陷核验修复、复测收敛、文档与经验沉淀到静态门禁及双端 CI 闭环的统一工程流程，确保 macOS 与 Windows 双端 Agent 采用同一套高标准审查体系。

## 1. 分级触发策略

根据改动范围自动选择审查深度，避免小改动过重或大改动失守：

- **全量多子 Agent 审查（Full Review）**：满足任一条件即执行完整 6 阶段流程：
  1. 改动涉及 **≥ 4 个源码文件**，或跨越前端 / IPC / Rust / 平台层；
  2. 触及核心高风险链路（SQLite Schema/迁移、剪贴板采集与投递、窗口生命周期/DWM/NSPanel、全局快捷键、划词/OCR/截图、IPC 权限/ACL）；
  3. 用户明确要求代码审查、全面质量评估或重构把关。
- **轻量审查（Fast Review）**：单文件小修、文案同步、纯文档或局部测试调整——跳过阶段 2 的多子 Agent 扇出，由主 Agent 直接完成精简自查、文档/经验检查，并执行阶段 5–6 的验证与交付流程。

## 2. 阶段一：远端对齐、上次 CI 回查与审查基线

1. 检查远端最新提交与上一次双端 CI 状态（约 1 秒完成，不阻塞）：
   ```bash
   git fetch origin && git log --oneline -n 10 --stat origin/main && gh run list --branch main --limit 3
   ```
   若发现上一次推送在另一端（macOS 或 Windows）CI 失败，先执行 `gh run view <run-id> --log-failed` 定位根因，纳入本轮一并修复后再继续交付。
2. 明确本次审查范围（`git status -u` 与目标 `git diff` 区间），严格限定于当前任务改动，不将无关未提交改动混入审查与修复范围。

## 3. 阶段二：多子 Agent 并行探索（只读）

全量审查时，主 Agent 并行派发 **4 个只读审查子 Agent**（使用只读研究角色，**严禁修改任何源码文件**），将改动文件清单、diff 范围与变更意图分发给各子 Agent，各自独立探索并输出候选发现：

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

## 4. 阶段三：主 Agent 逐条核验与结构化审查报告

1. **逐条查证去噪**：主 Agent 汇总全部候选条目后，**必须亲自阅读对应源码与上下文逐条核验**，区分：
   - **Confirmed（确认真实问题）**：证据确凿、触发路径成立，定级如下：
     - **P0（阻断）**：数据损坏/丢失、安全或权限越权、崩溃/死锁、破坏跨端编译或核心工程红线；
     - **P1（必修）**：明确功能 Bug、竞态/资源泄漏、性能上限违例、跨端/UI 规范回归、明显测试缺口或严重结构缺陷；
     - **P2（建议）**：非缺陷类的风格打磨、可选重构或轻量优化。
   - **Dismissed（驳回误报）**：注明简短驳回理由（如“已有上层守卫 / `// Cross-platform:` 刻意保留 / 无真实触发路径”），避免后续误改。
2. **产出结构化审查报告（严禁在源码中插入临时批注注释）**：
   - 将核验结果写入会话临时目录或 Artifact（严禁写入仓库跟踪目录或向源码行下写入 `// REVIEW:` 等临时注释，避免污染工作区、破坏 JSON/TOML 语法或残留提交）。
   - 报告按固定结构组织：① 审查范围与结论摘要；② **Confirmed P0/P1 必修清单**（每条锚定 `file:line`、原代码片段、根因、明确最小修复指令与验收方式）；③ **Confirmed P2 可选建议清单**；④ **Dismissed 误报清单**。

## 5. 阶段四：分级修复与复测收敛（上限 2 轮）

1. **自动修复 P0/P1，保留 P2 供决策**：
   - 将已核实的 **P0 / P1** 清单交给修复子 Agent 执行（按文件无重叠分片并行，或由单一修复 Agent 串行修改同一批关联文件，严禁多个 Agent 同时写同一文件）；
   - **P2 建议默认不自动修改**，在最终交付汇报中列出供用户按需采纳。
2. **防误伤红线**：修复阶段严禁删除 `// Cross-platform:` 兼容分支、`capabilities` 守卫、`html[data-platform=...]` 覆盖或只读降级路径；严禁削弱测试断言、放宽类型检查或通过新增 `#[allow(...)]` 掩盖真实问题。
3. **强制复测与轮次上限**：
   - 修复完成后必须按改动范围执行全量本机验收：
     - 前端 / 工具 / 配置：`npm run build && npm test`
     - Rust / `src/themes/`：`npm run check:rust && npm run test:rust`
     - 可见功能 / 原生交互：执行 `npm run build:app && npm run install:app` 真机验证（macOS 核心原生大改动建议补跑 `npm run test:smoke`）
   - 若复测暴露新回归，最多允许再执行 **1 轮核验与修复（总计 ≤ 2 轮）**；第 2 轮仍未收敛则立即停止、保留现场并向用户汇报阻塞点。

## 6. 阶段五：文档更新与经验沉淀

修复与复测全部通过后，在交付前完成知识闭环：

1. **项目文档同步**：若改动影响了用户可见能力、快捷键、配置项、架构边界或构建/验证命令，同步更新 `README.md`、`README.zh-CN.md`、`AGENTS.md` 或相关工具说明。
2. **经验沉淀分流（自动化优先，去重精炼）**：
   - **第一优先级（自动拦截）**：凡可稳定自动化的 Bug 边界或跨端约束，优先补写成 Vitest、`cargo test` 或 `tests/tools/repo-invariants.test.ts` 回归用例；
   - **第二优先级（按领域入库 Skill）**：无法纯自动化拦截的规律，提炼为 2–3 行「现象 → 根因 → 不变量」并按领域分流写入对应 Skill（避免跨 Skill 重复）：
     - UI / CSS / 弹窗 / 交互规范 → `.agents/skills/nami-ui-standards/SKILL.md`
     - macOS / Windows 平台差异、能力矩阵、CI 与双端协同 → `.agents/skills/nami-cross-platform/SKILL.md`
     - 通用架构、SQLite、性能、并发、测试与工具链反模式 → `.agents/skills/nami-lessons/SKILL.md`

## 7. 阶段六：静态门禁、分批提交与非阻塞推送

1. **授权前提**：未经用户明确要求，不执行 `git commit`、`git push` 或修改 Git 配置；先汇报审查摘要（含已修复的 P0/P1、保留的 P2 建议、文档/经验更新项及实测结果）。
2. **分批提交与严格 `pre-push`**：获授权后核对 `git status -u` 与 `git diff`，仅暂存当前任务文件并按功能边界分批提交（简洁英文提交信息，共享层改动附注 `Shared impact:` 与 `Other-OS verify:`）；推送时依赖 `.githooks/pre-commit` 与严格 `.githooks/pre-push` 门禁二次校验，不得随意绕过。
3. **非阻塞 CI 策略（禁止推后干等）**：推送完成后立即结束交付、恢复后续开发，**默认不运行 `gh run watch` 阻塞等待 CI**（仅在修复 CI 流水线本身或用户明确要求盯跑时例外）。双端 CI（`.github/workflows/check.yml`）在后台异步执行，其结果统一在下一次开工或下一次提交推送前的阶段一中通过 `gh run list --branch main --limit 3` 自动回查；若发现失败则拉取日志优先统一修复，并按阶段五沉淀教训。
