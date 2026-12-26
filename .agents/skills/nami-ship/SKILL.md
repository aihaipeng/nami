---
name: nami-ship
description: Nami 代码提交与推送流程（远端同步、CI 回查、diff 检查、分批提交与推送）；用户要求提交或推送时触发。
disable-model-invocation: false
---

# Nami 提交与推送规范

## 1. 远端对齐与上次 CI 回查

1. 检查远端近期提交与上一次双端 CI 状态：
   ```bash
   git fetch origin && git log --oneline -n 10 --stat origin/main && gh run list --branch main --limit 3
   ```
2. **CI 失败优先处置**：若上次 `main` 推送在 macOS 或 Windows CI 失败，执行 `gh run view <run-id> --log-failed` 定位根因并告知用户；确认修复后将 CI 修复拆为**独立前置 commit**，并补测试或沉淀教训。
3. **基线对齐**：若 `origin/main` 已前移且存在文件交集，在不破坏无关本地未提交改动的前提下先对齐基线（`git pull --rebase origin main` 或先暂存再 rebase）。

## 2. Diff 检查

检查本次待提交的 `git diff`：
- 无调试日志、死代码或计划外改动；
- 未删除 `// Cross-platform:` 兼容分支、`capabilities` 守卫或 `html[data-platform=...]` 覆盖；
- 命名、格式与改动范围符合规范。

## 3. 文档同步与经验沉淀

1. **文档同步**：改动涉及对外功能、快捷键、配置项、目录架构或构建/验证命令时，确认已同步更新 `README.md`、`README.zh-CN.md`、`AGENTS.md` 或相关工具说明。
2. **经验沉淀**：确认可复用的跨端缺陷、性能坑位或工具链陷阱已补入自动化测试或对应领域规范。

## 4. 精确暂存与分批提交

1. 核对 `git status -u` 与 `git diff`，仅暂存当前任务文件；严禁 `git add -A` 混入无关脏文件或本地敏感文件。
2. 按功能边界分批提交，不将不相关的修复、重构与文档混入同一 commit。
3. **提交信息**：
   - 使用简洁英文标题，仅描述项目变更；
   - 改动共享层且需另一平台关注或验证时，正文附注：
     - `Shared impact:` 受影响的共享契约、CSS token、状态或存储结构
     - `Other-OS verify:` 另一平台拉取后需确认的检查点
4. 保持 `.githooks/pre-commit` 正常执行，禁止绕过。

## 5. 推送与 CI 异步验证

1. 执行 `git push origin main`（若远端领先被拒，先 `git fetch origin && git rebase origin/main` 处理冲突后再推）。
2. 由 `.githooks/pre-push` 自动执行脏工作区拦截及对应域的全量本机门禁，禁止随意 `--no-verify` 绕过；被拦截时先本地修复再重推。
3. **不等待 CI**：推送成功后即结束流程，不执行 `gh run watch` 阻塞等待（修复 CI 配置本身或用户明确要求时除外）；本次 CI 结果在下次同步或提交前回查。
4. **交付汇报**：列出提交哈希、分批摘要、本地门禁结果及另一平台需关注的同步或真机验证项。
