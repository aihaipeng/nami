---
name: nami-cross-platform
description: >-
  Cross-platform engineering conventions, macOS/Windows capability matrix, verified
  platform pitfalls, and single-main collaboration rules for Nami. Use whenever modifying
  shared frontend/CSS/Rust modules, platform backends (`src-tauri/src/platform/`),
  window hosts (`windows/` or `portable_windows.rs`), DWM/wallpaper/animations, shortcuts,
  OCR/selection handoff, SQLite migrations, or cross-platform tests.
---

# Nami 跨平台工程规范与经验库

本规范用于统一 macOS 与 Windows 并行开发时的架构边界、同步节奏与已验证的平台约束，防止双端在共享层相互覆盖或回退已修复的平台问题。

## 1. 单 `main` 并行协同与防冲突纪律

1. **开工前同步与上次 CI 回查**：改动共享层（`src/`、`src-tauri/src/commands/`、`src-tauri/src/database/`、`src-tauri/src/platform/mod.rs`、`src-tauri/src/shortcuts.rs`、`src-tauri/src/portable_windows.rs`）前，先检查远端近期跨端提交与上一次双端 CI 状态：
   ```bash
   git fetch origin && git log --oneline -n 10 --stat origin/main && gh run list --branch main --limit 3
   ```
   确认另一端刚刚调整过的契约、CSS token、能力字段或生命周期状态，且若上次双端 CI 存在失败则先拉取日志优先补修；如工作区与近期改动重叠，先对齐再编码。推送后不阻塞等待 CI，统一留待下次开工或提交前快速回查。
2. **并行安全区与共享协调区**：
   - **自由并行区**：`src-tauri/src/platform/macos/` 与 `src-tauri/src/platform/windows/`，纯 OS 实现可独立并行演进。
   - **共享协调区**：`src/`、共享 Rust 业务及 `platform/mod.rs`。共享区改动须小步快合，优先通过 `app_snapshot.capabilities`、`platform::*` 接口或 `html[data-platform=...]` 选择器隔离平台差异。
   - 仅在跨天重构或明确与另一端同时修改同一批共享文件时临时拉出短分支，合并后立即删除。
3. **跨平台兼容代码防误删**：凡为特定 OS 保留的兼容分支、竞态保护、能力守卫或 CSS 覆盖，须附简洁注释 `// Cross-platform: <reason>`（CSS 使用 `/* Cross-platform: <reason> */`）。代码清理或重构时，不得因逻辑在当前 OS 上看似冗余而删除其他平台的兼容实现。
4. **交接尾注（改动共享层时按需补充）**：Commit 正文可用两行简明标注跨端影响：
   - `Shared impact:` 涉及的共享接口、样式 token 或状态契约
   - `Other-OS verify:` 另一平台拉取后需要真机确认的检查项
5. **经验沉淀漏斗**：任一端解决具有跨平台影响的缺陷后，按优先级固化：
   1. **优先写成自动化回归测试**：补充到 Vitest、`cargo test` 或 `tests/tools/repo-invariants.test.ts`；
   2. **沉淀为规范条目**：无法纯自动化覆盖的平台约束，提炼为「现象 / 根因 / 双端不变量」追加到本 Skill 或 `nami-ui-standards`，随同一次提交合入 `main`。

## 2. 双端能力矩阵与架构对照

前端与共享业务层必须通过 `app_snapshot.capabilities`（定义于 `src-tauri/src/platform/mod.rs`）判断能力，严禁以 `isTauri()` 或平台字符串猜测替代细粒度能力字段。Nami 仅支持 macOS 13.0+ 与 Windows 10+；`portable-ui` 仅作为内部非原生 UI 测试与解耦编译特性保留，不代表 Linux 平台支持。

| 维度 | macOS 原生 | Windows 原生 | 内部测试特性（`--features portable-ui`） |
| --- | --- | --- | --- |
| 窗口宿主 | `src-tauri/src/windows/`（NSPanel / 分栏原生宿主） | `src-tauri/src/portable_windows.rs` + `platform/windows/dwm.rs` | `portable_windows.rs` |
| 原生外观能力 | `native_history / native_chrome / native_material = true` | 三者均为 `false`（DWM + Acrylic/自绘背景 + `data-platform="windows"` 布局） | 三者均为 `false` |
| 主修饰键（`primary_modifier`） | `"meta"`（`⌘`） | `"control"`（`Ctrl`） | `"control"` |
| 桌面集成能力 | 剪贴板、投递、拖拽、划词、OCR、截图翻译、放大预览、开机自启、托盘开关均为 `true` | 同左（含 WIC 成像 + PP-OCRv5/WinRT OCR + OLE 拖拽） | 均为 `false` |
| 平台专有能力 | `apple_translation`、`menu_bar_recent_copy`、TCC 三项权限（辅助功能/录屏/完全磁盘访问） | 上述均为 `false`；高权限目标窗口受 UIPI 拦截（`target_blocked_by_uipi` -> `permission_required`） | 均为 `false` |
| 本地安装产物 | `/Applications/Nami.app`（需固定本地签名证书） | `%LOCALAPPDATA%\Programs\Nami\Nami.exe`（同步 ONNX DLL 与 `models/ocr`） | `npm run tauri -- build --no-bundle` |
| 运行时数据目录 | `~/Library/Application Support/dev.local.nami/` | `%APPDATA%\dev.local.nami\`（窗口尺寸位于 `%LOCALAPPDATA%\dev.local.nami\window-sizes.json`） | Tauri `app_data_dir()` |

## 3. 已验证的跨平台教训与不变量

### 3.1 UI、DPI 与 WebView 引擎（WKWebView vs WebView2）

1. **禁止硬编码 `0.5px` 细线，统一使用 `var(--hairline)`**：`src/styles.css` 在 1x DPI 下默认 `--hairline: 1px`，仅在 `2dppx` 及以上屏幕降为 `.5px`。Windows 100% 缩放屏下硬编码 `0.5px` 描边或内高光会发虚甚至消失，新增样式一律使用 `var(--hairline)`。
2. **字体栈必须同时覆盖双端正文与符号字体**：正文、快捷键标签与不可见字符（如 `↵`）在 Apple 系统字体之后须保留 `'Segoe UI Variable'`、`'Segoe UI'`、`'Segoe UI Symbol'`；等宽字体须保留 `'Cascadia Mono'` 与 `Consolas`，避免 Windows 缺字形或行高抖动。
3. **保留 Windows 非原生分栏布局与滚动条覆盖**：`html[data-platform=windows]:not([data-native-history=true])` 下的 `clipboard.css` 规则负责定制 6px 细滚动条、单窗口双栏对齐及基于 `--list-viewport-left` / `--list-viewport-width` 的 `<dialog>` 居中边界；Windows 设置窗则在 `html[data-platform=windows] .settings-content` 下隐藏原生占位滚动条（`scrollbar-width: none`）并挂载零占位浮层滚动条（`SettingsOverlayScrollbar`），确保切换任意 Tab 或内容动态溢出时页面宽度 0px 变化且与 macOS 叠加滚动条体验一致。新增可滚动容器或顶层弹窗时须同步纳入对应选择器，且不得误删已有平台覆盖。
4. **窗口透明度与减弱透明语义**：窗口透明度支持 `0–100%`（`resolveWindowTintAlpha` 仅在无壁纸且无原生背景时保留 `0.3` 下限）；`@media (prefers-reduced-transparency: reduce)` 须同时覆写 `--glass-surface`、`--window-tint-gradient` 与 `--popover-glass`。
5. **设置窗保持同步渲染**：`src/settings/` 内禁止使用 `lazy()`、`Suspense` 或动态 `import()`（已由 `tests/tools/repo-invariants.test.ts` 拦截），防止切页闪烁。
6. **默认右键菜单抑制边界**：Windows WebView2 在普通界面区域抑制浏览器默认右键菜单（`src/App.tsx`），但必须放行 `input`、`textarea`、`[contenteditable="true"]` 以及已有文本选区，避免破坏常规复制粘贴。

### 3.2 快捷键、托盘与焦点管理

1. **主修饰键与保留键规则必须平台无关**：关闭窗口（`primary + KeyW`）与快速粘贴（`primary + Digit1..9`）的保留校验及其单元测试统一通过 `primary_modifier` 派生，禁止将通用逻辑或回归测试限死在 `#[cfg(target_os = "macos")]` 或硬编码 `"meta"`。
2. **非 macOS 键帽映射**：`keycapLabels` 在非 macOS 平台上将 `meta` 渲染为 `Win` 而非 `Ctrl`，防止与 `control` 混淆。
3. **失焦后按键重复保护**：跨窗口切换或失焦场景下使用 `createBlurRepeatGuard()`（`src/shared/shortcuts.ts`）过滤脏 `KeyboardEvent.repeat` 状态。
4. **托盘退出快捷键**：仅 macOS 为托盘退出项绑定 `Super+KeyQ` accelerator，Windows 侧保持 `None` 以免干扰前台应用快捷键。

### 3.3 窗口生命周期与截图 OCR 竞态

1. **双端浮动窗口生命周期对齐**：改动翻译窗、剪贴板窗的显示、隐藏、闲置销毁或 pending `selection` 消费逻辑时，必须同时检查 `src-tauri/src/windows/`（macOS）与 `src-tauri/src/portable_windows.rs`（Windows）：
   - 唤起翻译窗前取消闲置销毁与回收计时器；若窗口正处于异步销毁中，须设置重开标记延迟重建。
   - 存在待消费的 `selection` 上下文时禁止进入深度休眠；异步销毁完成后若仍有 pending `selection`，须重新创建并挂载窗口。
   - 翻译窗隐藏态保持 WebView JS 存活，确保下一次 `selection_ready` 即时响应。
2. **截图 OCR 预填与事件竞态幂等**：截图翻译窗口挂载前后台 OCR 可能已完成，`take_selection` 返回的 `screenshot.ocrStatus` 可能已是 `ready` / `empty` / `failed`。前端必须直接消费预填文本/终态，并通过 settled ID（`screenshotOcrSettledIdRef`）对迟到的 OCR 事件去重，避免重复发起翻译。

### 3.4 SQLite、文件系统与可移植测试约束

1. **Schema 迁移与启动自愈**：新增表列或关键查询索引时，除编写版本迁移外，须在打开数据库时检查关键索引完整性并自愈缺失索引，同时保证只读数据库安全降级（参见 `src-tauri/src/database.rs` 的 `has_all_filter_indexes` / `ensure_filter_indexes` 模式）。
2. **Windows 文件锁与路径可移植性**（核心规则已由 `tests/tools/repo-invariants.test.ts` 自动检查）：
   - Rust 测试禁止向 `/tmp/` 或 `/synthetic/` 写入路径，统一使用 `std::env::temp_dir()` 与 `Path::join`；
   - 清理落盘 SQLite 临时目录前必须显式 `drop(db)`，避免 Windows 文件锁导致 `remove_dir_all` 报错；
   - 前端测试禁止在 `fs` 调用中硬编码本机用户目录；`tools/` 下所有 Node 文本写入必须显式声明 `'utf8'`；
   - 工具链测试禁止依赖 `process.getuid` 等 POSIX 专有 API；
   - Rust `async fn` 禁止调用 `std::thread::sleep`；带 `sleep` 的 Mock TCP 测试服务禁止无退出条件的固定次数 `listener.accept()` 循环，避免超时死锁。
3. **Windows OCR 资源目录占位与 CI 兼容**：`src-tauri/tauri.windows.conf.json` 通过 `"resources/ocr-models/*": "models/ocr/"` 打包离线模型。仓库必须保留并追踪 `src-tauri/resources/ocr-models/.gitkeep`（其余权重文件保持 gitignore），确保干净检出与 Windows CI 运行 `tauri-build` 时不会因 glob 为空而 panic；`tools/local-app.ts` 同步模型时必须跳过点文件。
4. **本地验证与双端 CI 工具链锁定**：两平台均通过 `npm run build:app && npm run install:app` 完成本地打包与安装验证；根目录 `rust-toolchain.toml` 统一锁定 macOS、Windows 与 `.github/workflows/check.yml` 的 Rust/Clippy 版本，避免单端工具链漂移导致本地绿而 CI 红。升级 Rust 时统一修改 `rust-toolchain.toml` 一处。
5. **Windows Git Hooks 行尾与环境变量键名**：`.gitattributes` 强制 `.githooks/*`、`*.sh`、工作流 YAML 与 `rust-toolchain.toml` 保持 `eol=lf`，防止 Windows `core.autocrlf=true` 注入 `\r` 导致 Git Bash hook 失效；Node 工具脚本展开 `process.env` 修改 `PATH` 时必须大小写不敏感匹配现有 `Path` 键（参见 `tools/git-hooks.ts` 的 `hookEnv`），避免在 Windows 上生成重复 `PATH` 覆盖原系统 `Path`。

### 3.5 Windows 原生壁纸、材质与动效不变量

1. **以 macOS 源码为语义基线，禁止静默走偏**：修改 Windows 浮动窗口、自定义壁纸或展开/收起动效前，须先核对 `src-tauri/src/windows/` 的几何与层叠不变量（如 `WallpaperSurface` 始终锚定窗口局部 `origin = (0, 0)`、宽度 `max(client_w, full_canvas_w)`，严禁依赖 `clipboard_detail_side` 或屏幕坐标），不得为迁就 Win32/GDI 限制擅自篡改展示或交互语义。
2. **DirectComposition 子窗口隔离与禁 GDI 动画重绘**：`tao` 顶层窗口带 `CS_HREDRAW | CS_VREDRAW`，动画期间在父窗口使用 GDI `WM_PAINT`/`BitBlt` 或 `WM_NCCALCSIZE(WVR_ALIGNRIGHT)` 会与子 `WRY_WEBVIEW` 失步产生拖影；且 Win11 Build 22621+ 直接对顶层 `HWND` 调用 `CreateTargetForHwnd` 会永久破坏 `SWCA` Acrylic（切回主题变白底）。壁纸须通过 DirectComposition 隔离在可销毁的底层子窗口（`NAMI_WALLPAPER`、`HWND_BOTTOM`），单次上传纹理后仅更新 2D GPU 变换；清除壁纸时须先 `SetRoot(None)` + `Commit()` 再 `DestroyWindow`，动画位移附加 `SWP_NOCOPYBITS`。
3. **高刷屏节拍与动态真机验收**：`DwmFlush` 跳帧阈值须同时兼容 60/120/144/165/240Hz（避免 144Hz 跌至 48fps）；改动壁纸、材质或展开/收起动效后，除单测外必须在 Windows 真机覆验「跨屏拖动/位置切换壁纸不变性 + 左右双向展开/收起中段帧 + 实时拖拽缩放 + 壁纸↔Acrylic 0% 不透明度往返」（Win32 屏幕截屏校验须用 `Format24bppRgb` 避免 `CopyFromScreen` 将纯黑像素误记透明）。
