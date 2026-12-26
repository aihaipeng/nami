---
name: nami-ship
description: >-
  Commit batching, remote sync, prior dual-OS CI verification, review-completeness
  guard, documentation sync, strict pre-push validation, and non-blocking push SOP
  for Nami. Use whenever the user asks to commit, organize commits, or push changes
  to origin/main.
---

# Nami 提交与推送交付 SOP

本规范专注于**开发验收完成后的安全交付闭环**（远端同步、上次 CI 回查、审查兜底检查、文档终检、分批提交与非阻塞推送）。

> **职责边界**：仅在用户明确要求提交或推送时执行；严禁未经授权执行 `git commit`、`git push` 或修改 Git 配置。若本批改动在编码收尾时已完成 `nami-code-review` 且未再修改业务代码，**禁止重复跑第二遍多子 Agent 代码审查**。

## 1. 远端对齐与上次双端 CI 回查（~1 秒）

1. 执行单条快速同步检查，确认另一端近期提交及上一次双端 CI 状态：
   ```bash
   git fetch origin && git log --oneline -n 10 --stat origin/main && gh run list --branch main --limit 3
   ```
2. **上次 CI 失败优先修复**：若发现上一次 `main` 推送在 macOS 或 Windows CI 失败，先执行 `gh run view <run-id> --log-failed` 定位根因，并优先纳入本轮统一修复（修复后按需补测试与沉淀教训）。
3. **远端领先对齐**：若 `origin/main` 已前移且与本地存在重叠，在不破坏无关未提交改动的前提下先对齐基线（`git pull --rebase origin main` 或先暂存再 rebase）。

## 2. 审查完备性兜底（防漏审、禁重审）

核查本次待交付的改动集合：
- **已审过且无新增实质代码修改**：直接进入阶段 3，**绝不重复触发多子 Agent 审查**；
- **尚未审查且达到全量审查阈值**（改动 ≥ 4 个源码文件、跨模块/前后端、或触及核心高风险链路）：先调用 `.agents/skills/nami-code-review/SKILL.md` 完成核验、P0/P1 修复与复测，确认收敛后再回到本流程；
- **小改动未审查**：主 Agent 对待提交 `git diff` 做一次轻量自查（无遗留调试日志、无误删 `// Cross-platform:` 兼容逻辑、符合命名与格式化要求）。

## 3. 文档同步与经验终检

1. **项目文档同步检查**：若改动影响了对外可见功能、快捷键、设置项、目录架构或构建/验收命令，确认已同步更新 `README.md`、`README.zh-CN.md`、`AGENTS.md` 或对应工具说明。
2. **经验沉淀终检**：确认本轮修复的跨端缺陷、性能坑位或工具链陷阱已优先补进自动化测试，或按领域记入 `nami-ui-standards` / `nami-cross-platform` / `nami-lessons`，不遗漏可复用的双端经验。

## 4. 精确暂存与按功能分批提交

1. 核对 `git status -u` 与 `git diff`，仅暂存当前任务相关文件；**严禁使用 `git add -A` 把无关未提交改动或敏感本地文件混入提交**。
2. 按清晰的功能边界分批提交，不将不相关的修复、重构与文档揉进同一个大 commit。
3. **提交信息规范**：
   - 使用简洁英文标题，仅描述项目变更；
   - 若改动共享层且需另一端关注或联动验收，在正文附注：
     - `Shared impact:` 受影响的共享契约、CSS token、状态或存储结构
     - `Other-OS verify:` 另一平台拉取后需确认的检查点
4. 保持 `.githooks/pre-commit`（18 项 `repo-invariants` 与 `rustfmt`）正常执行，严禁绕过。

## 5. 严格 `pre-push` 推送与非阻塞收尾

1. 执行 `git push origin main`（如远端刚有新提交被拒绝，先 `git fetch origin && git rebase origin/main` 解冲突后再推）。
2. 由 `.githooks/pre-push` 自动执行脏工作区校验及对应域的全量本机门禁（前端 `npm run build && npm test`；Rust / `src/themes/` 双模式 Clippy `-D warnings` 与全量 `cargo test`；纯文档跑 `tooling` 项目）。严禁随意使用 `--no-verify` 跳过门禁；若被拦截，先在本地彻底修复后重新推送。
3. **非阻塞 CI 策略（禁止推后干等）**：
   - 推送成功后**立即结束交付并交还控制权**，默认不运行 `gh run watch` 阻塞等待 CI（仅在修复 CI 流水线本身或用户显式要求盯跑时例外）；
   - `.github/workflows/check.yml` 在后台异步验证 macOS 与 Windows 双端，结果留待下次开工或下次 `nami-ship` 阶段一自动回查。
4. **交付简报**：向用户简洁列出本次提交哈希、分批内容、通过的本地门禁结果，以及另一端 OS 拉取后需注意的一次性同步或真机验证项。
