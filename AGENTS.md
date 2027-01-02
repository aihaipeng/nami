# Nami 工程规范

Nami 是基于 Tauri 2、Rust 与 React/TypeScript 的本地优先跨平台剪贴板与即时翻译工具，仅支持 macOS 13.0+ 与 Windows 10+。本文件定义架构边界、工程红线、开发验收流程与交付规范。

## 1. 架构与模块边界

```text
Nami/
├── src/                           # React + TypeScript 前端
│   ├── clipboard/                 # 剪贴板列表、详情预览、编辑器与书签
│   ├── translation/               # 独立翻译窗与划词/截图翻译
│   ├── settings/                  # 设置窗（同步渲染，禁止内部 lazy/Suspense）
│   ├── shared/                    # 共享契约、能力类型、快捷键、i18n 与基础组件
│   └── themes/                    # 内置主题 JSON（供 Vite 与 Rust build.rs 编译）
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
├── .agents/skills/                # 跨端共享工程规范与交付流程 Skill
├── .githooks/                     # 本地 pre-commit 与 pre-push 门禁
├── tools/                         # 签名、双端构建安装、OCR 模型同步与基准脚本
└── tests/                         # 前端、原生与工具链/仓库不变量测试
```

- **OS 调用收口**：原生系统调用严格收敛于 `platform/macos/` 与 `platform/windows/`，经 `platform/mod.rs` 暴露统一契约，禁止业务层直接依赖 OS API。
- **能力驱动与兼容保护**：前端与共享业务层一律依据 `app_snapshot.capabilities` 判定运行时能力，禁止仅靠 `isTauri()` 或平台猜测分支；共享层的跨平台分支、能力守卫与 `html[data-platform=...]` 规则须保留 `// Cross-platform:` 注释，清理或重构时不得误删。
- **跨层契约一致**：新增或变更 IPC 命令须同步更新 `commands/`、`src-tauri/build.rs`、`permissions/app.toml` 与 `capabilities/*.json`；修改浮动窗口显示、隐藏或回收逻辑须同步核对 `windows/`（macOS）与 `portable_windows.rs`（Windows）。

## 2. 产品与工程红线

- **变更克制与识别精度**：仅在能实质改善展示或减少操作步骤时引入新分类、解析逻辑或交互。识别准确优先于覆盖率，无法可靠判定时降级为普通文本。
- **本地优先与隐私**：默认本地处理，严格控制网络请求与数据落盘；翻译结果仅驻留内存，不写入数据库。
- **翻译回退纪律**：仅开启自动回退时按配置链切换引擎，否则仅在当前所选引擎内重试。
- **性能与资源上限**：列表读取与查询必须分页或流式处理，禁止全量载入；缓存、队列、并发数与重试次数须设显式上限；Rust `async fn` 禁止阻塞式 `std::thread::sleep`。
- **剪贴板与投递不变量**：不降低缩略图清晰度，不虚拟化置顶区。遇文件缺失、图片无文本或无法自动投递（含权限不足 / UIPI 拦截）时，不得覆写剪贴板、隐藏窗口或置顶记录。
- **界面、国际化与样式**：默认语言为英文，修改文案须同步维护 `en` 与 `zh-CN`。状态反馈优先使用按钮完成态；浮层反馈严格限定于主列表顶部记录操作气泡（拷贝、置顶、备注、书签、删除）、未固定独立翻译窗 `↵` 拷贝原生提示（macOS HUD）与设置窗顶部气泡栈。样式变更须遵循 [UI 设计规范](.agents/skills/nami-ui-standards/SKILL.md)（单目标 `data-hovered="true"`、禁用裸 `:hover` 与悬停背景色过渡、细线使用 `var(--hairline)`）。

## 3. 开发流程与验收标准

1. **单 `main` 协同与开工同步**：双端共享 `main` 主干，仅在跨天重构或预期并发修改同一共享模块时临时使用短分支；修改共享层前须核对远端近期变更与上次双端 CI 状态（失败优先修复）。
2. **根因优先**：修复缺陷或变更行为前，沿前端界面、IPC 契约到 Rust 与平台层定位根因，说明影响范围、跨平台风险与验证方案；未获直接实施指示前先对齐方案。
3. **最小改动与止损**：优先通过测试或脚本复现再做最小修复，不得削弱断言、放宽类型检查、忽略 Clippy 告警或绕过仓库不变量。同一问题连续两次失败须重新审视假设，第三次失败立即停止、保留现场并报告阻塞点。
4. **自动化验证**：按改动范围实跑对应命令：
   - 前端单测与类型构建：`npm test`、`npm run build`
   - 工具链与仓库不变量：`npm run test:tooling`
   - Rust 格式与静态分析：`npm run check:rust`
   - Rust 单元测试：`cargo test --manifest-path src-tauri/Cargo.toml --lib <module>`（全量跨端基础校验：`npm run verify:portable`）
   - 本地构建与安装（应用代码改动后，双端通用）：`npm run build:app && npm run install:app`（macOS 首次须执行 `npm run signing:setup`）
5. **真机与视觉验证边界**：
   - 样式优先级或浮层布局改动须基于真实 CSS 预览，并在 Vitest 中注入真实样式表校验 `getComputedStyle`。
   - 原生窗口交互、DPI 对齐、材质透明度、快捷键、剪贴板投递与系统权限必须在目标 OS 真机验收，不得以 jsdom、`portable-ui` 或纯几何测试替代。
   - 离线检查或修改本地 `nami.sqlite3`（macOS `~/Library/Application Support/com.namipaste.nami/`、Windows `%APPDATA%\com.namipaste.nami\`）前必须退出运行中的应用，写入后通过 `PRAGMA quick_check` 校验完整性再重启。
6. **量化指标实测对照**：涉及耗时、内存、CPU、磁盘 I/O、查询性能或包体大小等可量化指标的改动，须在同环境、同口径下采集改前基线与改后实测数据并给出真实对比（附测量命令与样本规模），优先复用项目既有基准工具（`npm run test:dfx:performance`、`tools/resource-benchmark.ts`、`tools/benchmark-disk.ts`）；禁止以理论估算替代实测，受限无法测量时如实说明。
7. **经验沉淀闭环**：修复缺陷或完成性能优化后，优先补充自动化回归测试或 `tests/tools/repo-invariants.test.ts`；可复用且无法纯自动化拦截的规律按领域沉淀至对应规范（遵循 [通用工程经验库](.agents/skills/nami-lessons/SKILL.md) 收录与核验约束）。

## 4. 交付

- **工作区与提交保护**：严禁覆盖、回退或清理无关的未提交改动与用户数据；未经明确要求不执行 `git commit`、`git push` 或修改 Git 配置。获授权提交或推送时按 [提交与推送规范](.agents/skills/nami-ship/SKILL.md) 执行；推送后不阻塞等待 CI，由 `.github/workflows/check.yml` 异步验证并在下次同步或提交前回查闭环。
- **汇报**：客观列出变更摘要（涉及量化对比或经验沉淀时一并附出）、实测命令与结果、未执行或受限项及原因、需人工真机确认的检查点。
