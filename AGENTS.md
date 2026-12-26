# Nami 工程规范

Nami 是基于 Tauri 2、Rust 与 React/TypeScript 构建的本地优先跨平台剪贴板与即时翻译工具，面向 macOS 13.0+ 与 Windows 10+。本文件定义项目的通用架构边界、工程红线、跨平台协同规则与验收标准。

## 1. 架构与模块边界

- **前端层（`src/`）**：React + TypeScript 界面，分为剪贴板（`clipboard/`）、翻译（`translation/`）、设置（`settings/`）、共享契约与国际化（`shared/`）及主题（`themes/`）。
- **后端业务层（`src-tauri/src/`）**：剪贴板分类与打开（`clipboard/`）、SQLite 存储与检索（`database/`）、翻译引擎（`translation/`）、网页预览（`link_preview/`）、IPC 命令（`commands/`）与窗口调度。
- **平台抽象层（`src-tauri/src/platform/`）**：所有 OS 原生调用严格收口于 `platform/macos/` 与 `platform/windows/`，对外通过 `platform/mod.rs` 暴露统一契约。
- **能力驱动分支**：前端与共享业务层必须依据 `app_snapshot.capabilities` 判定运行时能力，禁止仅以 `isTauri()` 或平台猜测决定功能行为。

## 2. 产品与工程红线

- **变更克制与识别精度**：仅当能实质改善展示或减少用户操作步骤时才引入新分类、解析逻辑或交互；内容识别准确优先于覆盖率，无法可靠判定时降级为普通文本。
- **本地优先与隐私**：默认本地处理，减少非必要网络请求与数据落盘；翻译结果仅驻留内存，不持久化写入数据库。
- **翻译回退纪律**：仅在启用自动回退时按配置链切换引擎，否则仅在当前所选引擎内重试。
- **性能与资源上限**：列表读取与查询必须分页或流式处理，禁止全量载入；缓存、队列、并发数与重试次数须具备显式上限；Rust `async fn` 禁止阻塞式 `std::thread::sleep`。
- **剪贴板与投递不变量**：不降低缩略图清晰度，不虚拟化置顶区；遇到文件缺失、图片无文本或无法自动投递（含权限不足/UIPI 拦截）时，不得覆写剪贴板、不得隐藏窗口、不得置顶对应记录。
- **界面、国际化与样式**：默认语言为英文，修改文案须同步维护 `en` 与 `zh-CN`。状态反馈优先使用按钮完成态；浮层反馈严格限定于主列表顶部记录操作气泡（拷贝、置顶、备注、书签、删除）、未固定独立翻译窗 `↵` 拷贝原生提示（macOS HUD）与设置窗顶部气泡栈。样式修改须遵循 [UI 设计规范](.agents/skills/nami-ui-standards/SKILL.md)（单目标 `data-hovered="true"`、禁用裸 `:hover` 与悬停背景色过渡、细线使用 `var(--hairline)`）。

## 3. 跨平台协同与知识沉淀

项目领域知识按职责收口于 `.agents/skills/` 下的四项共享 Skill（随 Git 同步至 macOS 与 Windows）：
- [UI 设计规范](.agents/skills/nami-ui-standards/SKILL.md)：CSS 级联、尺寸与视觉 token、键鼠悬停互斥与真实 CSS 验收。
- [跨平台工程规范](.agents/skills/nami-cross-platform/SKILL.md)：macOS / Windows 能力矩阵、平台缺陷防回归约束与单 `main` 协同纪律。
- [通用工程经验库](.agents/skills/nami-lessons/SKILL.md)：通用架构、并发、SQLite、性能、测试与工具链反模式。
- [代码审查与交付规范](.agents/skills/nami-code-review/SKILL.md)：多子 Agent 并行审查、核验去噪、分级修复复测、文档/经验沉淀与双端 CI 闭环。

- **单 `main` 同步纪律**：macOS 与 Windows 共享单一 `main` 主干开发。改动共享层（`src/`、`src-tauri/src/commands/`、`src-tauri/src/database/`、`src-tauri/src/platform/mod.rs`、`src-tauri/src/shortcuts.rs`、`src-tauri/src/portable_windows.rs`）前，先执行 `git fetch origin && git log --oneline -n 10 --stat origin/main` 确认另一端近期变更，小步提交并由 `.github/workflows/check.yml` 双端 CI 兜底；仅在跨天重构或双端需同时修改同一共享模块时临时使用短生命周期分支。
- **平台领地与兼容保护**：纯平台代码分别收口于 `platform/macos/` 与 `platform/windows/`；共享层中的跨平台兼容逻辑、能力守卫与 `html[data-platform=...]` 规则须保留 `// Cross-platform:` 注释说明，代码重构或清理时不得以单平台视角误删。
- **问题沉淀机制**：任一平台定位并修复缺陷或完成性能优化后，优先补充自动化回归测试或仓库不变量测试（`tests/tools/repo-invariants.test.ts`）；无法纯自动化拦截的约束，按领域分流沉淀至上述对应 Skill 随同提交。

## 4. 开发流程与验收标准

1. **根因优先**：修复缺陷或变更逻辑前，须沿界面、IPC 契约到 Rust 与平台层完成根因分析，说明影响范围、跨平台风险及验证方案；除非已明确指示直接实施，否则先对齐方案再修改代码。
2. **最小改动与止损**：优先通过测试或脚本复现问题再做最小修复，不得通过削弱断言、放宽类型检查、忽略 Clippy 告警或绕过仓库不变量来通过检查。同一问题连续两次尝试失败须重新审视假设，第三次失败立即停止、保留现场并汇报阻塞点。
3. **自动化验证**：按改动范围实跑对应命令：
   - 前端单测与类型构建：`npm test`、`npm run build`
   - 工具链与仓库不变量：`npm run test:tooling`
   - Rust 格式与静态分析：`npm run check:rust`
   - Rust 单元测试：`cargo test --manifest-path src-tauri/Cargo.toml --lib <module>`（全量跨端基础校验：`npm run verify:portable`）
   - 本地应用构建与安装（应用代码改动后，跨 macOS / Windows 通用）：`npm run build:app && npm run install:app`（macOS 首次需执行 `npm run signing:setup`）
4. **真机与视觉验证边界**：
   - 样式优先级或浮层布局改动须基于真实 CSS 预览，并在 Vitest 中注入真实样式表验证 `getComputedStyle`。
   - 原生窗口交互、DPI 对齐、材质与透明度、快捷键、剪贴板投递及系统权限必须在对应目标 OS 真机验收，不得以 jsdom、`portable-ui` 或纯几何测试替代。
   - 如需离线检查或操作本地数据库 `nami.sqlite3`（macOS `~/Library/Application Support/dev.local.nami/`、Windows `%APPDATA%\dev.local.nami\`），必须先退出运行中的应用，写入后通过 `PRAGMA quick_check` 校验完整性再重启。

## 5. 仓库卫生与交付规范

- **工作区与数据保护**：严禁覆盖、回退或清理无关的未提交改动与用户数据；未经明确要求，不执行 `git commit`、`git push` 或修改 Git 配置。
- **审查与提交管理**：大规模、跨模块或核心链路改动收尾，以及提交推送前，必须按 [代码审查与交付规范](.agents/skills/nami-code-review/SKILL.md) 执行分级多视角代码审查、主 Agent 核验去噪、P0/P1 修复与复测、文档与经验沉淀、全量本机验收及双端 CI 闭环；仅纳入当前任务相关改动并按功能边界分批提交；提交信息使用简洁英文，仅描述项目变更；涉及共享层且需另一端联动验证时，可在正文附注 `Shared impact:` 与 `Other-OS verify:`。
- **变更汇报**：默认使用中文沟通（代码、命令、日志与标识符保留原文）。交付结果须清晰列出：变更摘要、实际执行的验证命令与结果、未执行或受限项及原因、以及需人工真机确认的检查点。
