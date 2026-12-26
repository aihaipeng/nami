---
name: nami-lessons
description: Nami 通用架构、并发、SQLite、性能与测试反模式经验库；设计复杂逻辑、定位疑难 Bug、做性能优化或沉淀通用教训时触发。
disable-model-invocation: false
---

# Nami 通用工程经验库

## 1. 收录与复用约束

1. **准入与格式**：仅收录跨任务可复用、且无法仅靠单测、Clippy 或 `tests/tools/repo-invariants.test.ts` 完全覆盖的工程规律；一次性偶发修复或已由静态门禁/红线直接拦截的细节禁止入库。每条保持「根因 → 不变量」（2–3 行），并附当前代码/配置锚点。
2. **合并同类项**：新增前须先比对现有条目；同根因或同类反模式直接归并改写原条目，禁止平行堆砌相似规则。
3. **复用前核验现状**：套用任何条目指导设计或修复前，须核对锚点路径与运行前提在当前 Nami 中是否仍然成立；禁止机械沿用已不适配现状的旧经验。
4. **过时即清理**：架构重构、依赖升级或根因已消除导致条目失效时，同步删除或改写失效条目，保持经验库与当前代码一致。

## 2. 前端异步状态与集成测试

1. **异步 IPC 状态回流与 DOM 就绪竞态**：
   - **根因**：由异步 IPC 驱动的界面切换存在渲染滞后——模态框卸载经 `records_editor_set(open: false)` 解除 `inert` 后才恢复焦点，切换选中记录经 `clipboard_record_detail` 异步加载并挂载详情标签页（`Content`、`Preview` 等）。
   - **不变量**：UI 集成测试在执行焦点断言或发送依赖新视图的交互键（如 `Tab`）前，须用 `await waitFor(...)` 或 `findBy*` 确认目标状态与 DOM 已就绪，禁止同步断言或抢发按键（锚点：`src/clipboard/Clipboard.tsx`、`src/clipboard/ClipboardDetail.tsx`）。

## 3. Rust、SQLite 与并发

1. **禁止持 SQLite 写锁执行慢磁盘 I/O**：
   - **根因**：在 `BEGIN IMMEDIATE` 事务内计算大文本 SHA-256、落盘外部 blob 或 `fsync` 会延长写锁占用，引发采集/查询阻塞或 `SQLITE_BUSY`。
   - **不变量**：外部文件准备、哈希与落盘须在写事务开始前完成；事务提交失败时清理新建孤儿文件（锚点：`src-tauri/src/database/clipboard/records.rs`）。
2. **Mock TCP 测试服务防超时死锁**：
   - **根因**：固定次数的阻塞 `listener.accept()` 在客户端提前超时或异常断开时会导致服务线程永久挂起、`server.join()` 死锁。
   - **不变量**：带超时/失败路径的 Mock TCP 测试服务须具备显式退出条件或非阻塞轮询，禁止无退出的固定次数阻塞 `accept()`（锚点：`src-tauri/src/link_preview/mod.rs`）。

## 4. 工具链与跨平台 CI 脚本

1. **Git pathspec `:(top)*.md` 跨目录匹配**：
   - **根因**：`git ls-files -- ':(top)*.md'` 中的 `*` 会匹配 `/` 分隔符，返回任意深度的 `.md` 而非仅仓库根目录。
   - **不变量**：校验根目录文件白名单须显式过滤 `!line.includes('/')`，与 `fs.readdirSync` 语义保持一致（锚点：`tests/tools/repo-invariants.test.ts`）。
2. **双端 CI 脚本隔离 CRLF 与 Shell 语义差异**：
   - **根因**：Windows runner 检出文本可能含 `\r\n`，写入 `$GITHUB_OUTPUT` 残留 `\r` 会破坏下游 CLI（如 `rustup`）；且 `bash` 与 PowerShell 的 `&&` / `$LASTEXITCODE` 语义不一致。
   - **不变量**：CI 提取文本配置值一律串联 `tr -d '\r'`；多步校验拆为独立单命令 step（锚点：`.github/workflows/check.yml`）。
