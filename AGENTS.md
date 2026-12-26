# Nami 工程规范

Nami 是基于 Tauri 2、Rust 与 React/TypeScript 构建的本地优先跨平台剪贴板与即时翻译工具，面向 macOS 13.0+ 与 Windows 10+。本文件定义项目的通用架构边界、工程红线、跨平台协同规则与验收标准。

## 1. 架构与模块边界

```text
Nami/
├── src/                           # React + TypeScript 前端界面
│   ├── clipboard/                 # 剪贴板列表、详情预览、编辑器与书签交互
│   ├── translation/               # 独立翻译窗与划词/截图翻译交互
│   ├── settings/                  # 设置窗（同步渲染，禁止内部 lazy/Suspense）
│   ├── shared/                    # 共享契约、能力类型、快捷键、i18n 与基础组件
│   └── themes/                    # 内置主题 JSON（同时供 Vite 与 Rust build.rs 编译）
├── src-tauri/                     # Tauri 2 + Rust 后端
│   └── src/
│       ├── commands/              # IPC 命令入口（须同步注册 manifest 与 Webview ACL）
│       ├── clipboard/             # 内容分类、文本识别与目标打开
│       ├── database/              # SQLite 持久化、FTS 检索、迁移自愈与容量策略
│       ├── translation/           # 翻译引擎、偏好配置与受控回退链
│       ├── link_preview/          # 网页元数据抓取、安全校验与有界缓存
│       ├── windows/               # macOS 原生窗口与分栏宿主
│       ├── portable_windows.rs    # Windows 窗口宿主与 DWM 生命周期协调
│       └── platform/              # OS 抽象层（mod.rs 为唯一对外契约）
│           ├── macos/             # macOS 原生实现（AppKit / Vision / TCC）
│           └── windows/           # Windows 原生实现（Win32 / DWM / WIC / OCR / UIPI）
├── .agents/skills/                # 跨端共享项目规范、审查 SOP 与经验库
├── .githooks/                     # 本地提交前（pre-commit）与推送前（pre-push）门禁
├── tools/                         # 本地签名、双端构建安装、OCR 模型同步与基准脚本
└── tests/                         # 前端、原生与工具链/仓库不变量测试
```

- **OS 调用收口**：所有平台原生调用必须严格收敛于 `platform/macos/` 与 `platform/windows/`，通过 `platform/mod.rs` 暴露统一契约，禁止业务层直接依赖 OS 原生 API。
- **能力驱动分支**：前端与共享业务层必须依据 `app_snapshot.capabilities` 判定运行时能力，禁止仅以 `isTauri()` 或平台猜测决定功能行为。
- **跨层契约一致**：新增或变更 IPC 命令须同步维护 `commands/`、`src-tauri/build.rs`、`permissions/p0.toml` 与 `capabilities/*.json`；修改浮动窗口显示、隐藏或回收逻辑须同步核对 `windows/`（macOS）与 `portable_windows.rs`（Windows）。

## 2. 产品与工程红线

- **变更克制与识别精度**：仅当能实质改善展示或减少用户操作步骤时才引入新分类、解析逻辑或交互；内容识别准确优先于覆盖率，无法可靠判定时降级为普通文本。
- **本地优先与隐私**：默认本地处理，减少非必要网络请求与数据落盘；翻译结果仅驻留内存，不持久化写入数据库。
- **翻译回退纪律**：仅在启用自动回退时按配置链切换引擎，否则仅在当前所选引擎内重试。
- **性能与资源上限**：列表读取与查询必须分页或流式处理，禁止全量载入；缓存、队列、并发数与重试次数须具备显式上限；Rust `async fn` 禁止阻塞式 `std::thread::sleep`。
- **剪贴板与投递不变量**：不降低缩略图清晰度，不虚拟化置顶区；遇到文件缺失、图片无文本或无法自动投递（含权限不足/UIPI 拦截）时，不得覆写剪贴板、不得隐藏窗口、不得置顶对应记录。
- **界面、国际化与样式**：默认语言为英文，修改文案须同步维护 `en` 与 `zh-CN`。状态反馈优先使用按钮完成态；浮层反馈严格限定于主列表顶部记录操作气泡（拷贝、置顶、备注、书签、删除）、未固定独立翻译窗 `↵` 拷贝原生提示（macOS HUD）与设置窗顶部气泡栈。样式修改须遵循 [UI 设计规范](.agents/skills/nami-ui-standards/SKILL.md)（单目标 `data-hovered="true"`、禁用裸 `:hover` 与悬停背景色过渡、细线使用 `var(--hairline)`）。

## 3. 跨平台协同与知识沉淀

项目领域知识与工程流程按单一职责收口于 `.agents/skills/` 下的五项共享 Skill（随 Git 同步至 macOS 与 Windows）：
- **知识规范（编码时按领域加载）**：
  - [UI 设计规范](.agents/skills/nami-ui-standards/SKILL.md)：CSS 级联、尺寸与视觉 token、键鼠悬停互斥与真实 CSS 验收。
  - [跨平台工程规范](.agents/skills/nami-cross-platform/SKILL.md)：macOS / Windows 能力矩阵、平台缺陷防回归约束与单 `main` 协同纪律。
  - [通用工程经验库](.agents/skills/nami-lessons/SKILL.md)：通用架构、并发、SQLite、性能、测试与工具链反模式。
- **工程流程（按阶段先后触发，职责解耦）**：
  - [代码质量审查规范](.agents/skills/nami-code-review/SKILL.md)：改完代码、准备最终真机验收与提交前触发；负责分级多子 Agent 并行审查、主 Agent 核验去噪、P0/P1 修复复测与经验沉淀，不触碰 Git 提交推送。
  - [提交与推送交付规范](.agents/skills/nami-ship/SKILL.md)：准备提交推送时触发；负责远端同步与上次双端 CI 回查、漏审兜底（已审不重跑）、文档终检、分批提交与非阻塞推送。

- **单 `main` 同步与异步 CI 纪律**：macOS 与 Windows 共享单一 `main` 主干开发。改动共享层（`src/`、`src-tauri/src/commands/`、`src-tauri/src/database/`、`src-tauri/src/platform/mod.rs`、`src-tauri/src/shortcuts.rs`、`src-tauri/src/portable_windows.rs`）或准备提交前，先执行 `git fetch origin && git log --oneline -n 10 --stat origin/main && gh run list --branch main --limit 3` 确认另一端近期变更与上次双端 CI 状态（若上次 CI 失败则拉取日志优先修复）；推送后不阻塞等待 CI，直接继续后续开发，由 `.github/workflows/check.yml` 异步验证并在下次同步/提交前统一闭环；仅在跨天重构或双端需同时修改同一共享模块时临时使用短生命周期分支。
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
5. **量化指标实测对照**：涉及耗时、内存、CPU、磁盘 I/O、查询性能或包体大小等可量化指标的改动，须在同环境、同口径下采集改前基线与改后实测数据并给出真实对比（附测量命令与样本规模），优先复用项目既有基准工具（`npm run test:dfx:performance`、`tools/resource-benchmark.ts`、`tools/benchmark-disk.ts`）；禁止以理论估算替代实测，受限无法测量时须如实说明。

## 5. 仓库卫生与交付规范

- **工作区与数据保护**：严禁覆盖、回退或清理无关的未提交改动与用户数据；未经明确要求，不执行 `git commit`、`git push` 或修改 Git 配置。
- **代码质量审查**：大规模、跨模块或核心链路改动在完成实现与核心测试后（最终 `build:app && install:app` 真机验收与 `git commit` 之前），须按 [代码质量审查规范](.agents/skills/nami-code-review/SKILL.md) 执行分级多视角审查、核验去噪、P0/P1 修复复测与经验沉淀。
- **提交与推送交付**：获明确授权准备提交或推送时，须按 [提交与推送交付规范](.agents/skills/nami-ship/SKILL.md) 执行远端对齐与上次双端 CI 回查、审查兜底（已审过且未再改代码时不重复审查）、文档同步终检、按功能分批英文提交（共享层附注 `Shared impact:` 与 `Other-OS verify:`）及严格 `pre-push` 推送；推送后不阻塞等待 CI，留待下次同步或提交前自动回查。
- **变更汇报**：默认使用中文沟通（代码、命令、日志与标识符保留原文）。交付结果须清晰列出：变更摘要、实际执行的验证命令与结果、未执行或受限项及原因、以及需人工真机确认的检查点。
