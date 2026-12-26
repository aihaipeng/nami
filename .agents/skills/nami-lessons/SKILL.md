---
name: nami-lessons
description: >-
  Repository-wide engineering lessons, recurring anti-patterns, concurrency/SQLite/
  performance/testing pitfalls, and root-cause invariants for Nami (orthogonal to
  UI-only rules in nami-ui-standards and OS-specific rules in nami-cross-platform).
  Use when designing complex logic, fixing tricky bugs, optimizing performance,
  writing async/UI/Rust tests, or capturing new engineering lessons during review.
---

# Nami 通用工程经验与反模式库

本 Skill 沉淀 Nami 在日常开发、缺陷修复与性能优化中提炼的**通用工程教训**（不限于单一操作系统或纯视觉样式）。遵循领域分工原则：
- 纯 UI / CSS / 弹窗与键鼠交互规范 → `.agents/skills/nami-ui-standards/SKILL.md`
- macOS / Windows 平台差异、能力矩阵、CI 与双端协同 → `.agents/skills/nami-cross-platform/SKILL.md`
- 通用架构、并发、SQLite、性能、测试与工具链教训 → **本 Skill**

> **准入原则**：能通过 Vitest、`cargo test` 或 `tests/tools/repo-invariants.test.ts` 自动拦截的约束，优先写测试；本文件只保留真实踩过且有复发风险的高信噪比条目，每条 2–4 行，定期合并同类项，禁止写成流水账。

## 1. 前端状态、异步清理与测试稳定性

1. **模态框卸载异步解封 `inert` 导致的焦点测试竞态**：
   - **现象**：`BookmarkGroupDialog` 等模态框在卸载的 `useEffect` cleanup 中异步调用 `records_editor_set(open: false)`，需等待 `window_state` 清除 `editorBlocked`（解除 `<section inert>`）后，`Clipboard.tsx` 的 `useLayoutEffect` 才会把焦点归还工作区。
   - **不变量**：集成测试在 `<dialog>` 从 DOM 移除后，不得立刻同步断言 `document.activeElement !== document.body`，必须使用 `await waitFor(...)` 等待异步 IPC 状态回流与焦点恢复完成，防止高并发 CPU 负载下偶发失败。

## 2. Rust、SQLite 与性能边界

1. **严禁持 SQLite 写锁执行慢磁盘 I/O**：
   - **根因**：在 `BEGIN IMMEDIATE` 事务内计算大内容 SHA-256、落盘外部 blob 或 `fsync` 会拉长写锁持有时间，导致并发采集/查询阻塞或 `SQLITE_BUSY`。
   - **不变量**：外部文件准备、哈希与落盘必须在开启 SQLite 写事务之前完成；若事务提交失败，再清理本次新建的孤儿文件（参见 `src-tauri/src/database/clipboard/records.rs`）。
2. **异步运行时与锁纪律**：
   - **不变量**：Rust `async fn` 禁止阻塞式 `std::thread::sleep`（已由 `repo-invariants.test.ts` 拦截），且已开启 `clippy::await_holding_lock = "deny"`；需要延时的异步流程统一使用 `tokio::time::sleep`，临界区数据须先克隆/取出并在 `.await` 前释放锁。
3. **避免无意义的惰性闭包触发新版 Clippy 失败**：
   - **现象**：对低成本值构造（如 `Cow::Borrowed(s)`、空容器/字面量）使用 `.map_or_else(|| ..., ...)` 在 Rust 1.101+ 的 `-D warnings` 下会触发 `clippy::unnecessary_lazy_evaluations`。
   - **不变量**：无副作用且无分配的默认值优先使用 `.map_or(...)` / `.unwrap_or(...)`，仅在默认值构造成本较高或含函数调用时使用 `*_else`。

## 3. 工具链、Git 路径匹配与跨 Shell 脚本陷阱

1. **Git pathspec `:(top)*.md` 会跨子目录匹配**：
   - **现象**：`git ls-files -- ':(top)*.md'` 中的 `*` 会匹配 `/` 路径分隔符，返回仓库内任意深度的 `.md` 文件而非仅根目录。
   - **不变量**：校验根目录文件白名单时必须显式过滤 `!line.includes('/')`，确保与 `fs.readdirSync(ROOT)` 语义完全一致（参见 `tests/tools/repo-invariants.test.ts`）。
2. **CI Shell 解析配置文件必须剥离 CRLF**：
   - **现象**：Windows runner 在 `core.autocrlf=true` 下检出文本文件可能带 `\r\n`，直接用 `sed` 提取变量写入 `$GITHUB_OUTPUT` 会残留尾部 `\r`，导致下游 CLI（如 `rustup`）解析版本失败。
   - **不变量**：CI 中从文本文件解析配置值时统一串联 `tr -d '\r'`；并优先将多步命令拆分为独立单命令 step，避免 `bash` 与 PowerShell 的 `&&` / `$LASTEXITCODE` 行为差异。
