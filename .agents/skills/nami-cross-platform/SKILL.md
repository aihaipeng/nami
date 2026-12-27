---
name: nami-cross-platform
description: Nami macOS/Windows 能力矩阵、平台约束与单 main 协同规范；修改共享层、platform/ 后端、窗口宿主、快捷键、OCR 或跨端测试时触发。
disable-model-invocation: false
---

# Nami 跨平台工程规范

## 1. 单 `main` 协同纪律

1. **共享层开工同步**：修改共享层（`src/`、`src-tauri/src/commands/`、`src-tauri/src/database/`、`src-tauri/src/platform/mod.rs`、`src-tauri/src/shortcuts.rs`、`src-tauri/src/portable_windows.rs`）前执行：
   ```bash
   git fetch origin && git log --oneline -n 10 --stat origin/main && gh run list --branch main --limit 3
   ```
   上次 CI 失败时拉取日志优先修复；本地与近期改动重叠时先对齐基线再编码。
2. **模块领地与隔离**：
   - 独立并行区：`src-tauri/src/platform/macos/`、`src-tauri/src/platform/windows/`。
   - 共享协调区：`src/`、共享 Rust 业务与 `platform/mod.rs`，小步提交，优先通过 `app_snapshot.capabilities`、`platform::*` 或 `html[data-platform=...]` 隔离平台差异（CSS 兼容块使用 `/* Cross-platform: <reason> */`）。

## 2. 平台能力矩阵

`portable-ui` 仅为内部非原生测试与解耦编译特性，不代表 Linux 支持；各能力字段定义见 `src-tauri/src/platform/mod.rs`：

| 维度 | macOS 原生 | Windows 原生 | 内部测试特性（`--features portable-ui`） |
| --- | --- | --- | --- |
| 窗口宿主 | `src-tauri/src/windows/`（NSPanel / 原生分栏） | `src-tauri/src/portable_windows.rs` + `platform/windows/dwm.rs` | `portable_windows.rs` |
| 原生外观能力 | `native_history / native_chrome / native_material = true` | 均为 `false`（DWM + Acrylic/自绘背景 + `data-platform="windows"`） | 均为 `false` |
| 主修饰键（`primary_modifier`） | `"meta"`（`⌘`） | `"control"`（`Ctrl`） | `"control"` |
| 桌面集成能力 | 剪贴板、投递、拖拽、划词、OCR、截图翻译、放大预览、开机自启、托盘开关均为 `true` | 同左（WIC 成像 + PP-OCRv5/WinRT OCR + OLE 拖拽） | 均为 `false` |
| 平台专有能力 | `apple_translation`、`menu_bar_recent_copy`、`ignored_pasteboard_types`、TCC 权限（辅助功能/录屏/完全磁盘访问） | 上述均为 `false`；启用 `excluded_app_candidates`（`FOLDERID_AppsFolder` + 30s 短 TTL 目录缓存 + 视口按需图标水合 + 零依赖模糊搜索 + `GetApplicationUserModelId` MSIX 匹配 + Squirrel `.lnk` 解析 + Owner 代理回退）；高权限目标受 UIPI 拦截（`target_blocked_by_uipi` → `permission_required`） | 均为 `false` |
| 本地安装产物 | `/Applications/Nami.app`（固定本地签名证书） | `%LOCALAPPDATA%\Programs\Nami\Nami.exe`（同步 ONNX DLL 与 `models/ocr`） | `npm run tauri -- build --no-bundle` |
| 运行时数据目录 | `~/Library/Application Support/com.namipaste.nami/` | `%APPDATA%\com.namipaste.nami\`（窗口尺寸位于 `%LOCALAPPDATA%\com.namipaste.nami\window-sizes.json`） | Tauri `app_data_dir()` |

## 3. 平台约束与已验证不变量

### 3.1 WebView 引擎行为差异（WKWebView / WebView2）

1. **DPI 细线、双端字体与 Windows 滚动条/弹窗边界**：遵循 `.agents/skills/nami-ui-standards/SKILL.md` 第 2.4 节；紧凑选择器列表（如 `.bookmark-picker-list`、`.ignore-app-picker-list`）须用 `scrollbar-width: none` + `::-webkit-scrollbar { display: none; }`，禁止写 `scrollbar-width: thin`（Chromium 121+ WebView2 会优先画出带上下箭头的传统 Windows 滚动条）。
2. **窗口透明度与减弱透明**：窗口透明度范围 `0–100%`（`resolveWindowTintAlpha` 仅在无壁纸且无原生背景时保留 `0.3` 下限）；`@media (prefers-reduced-transparency: reduce)` 须同步覆写 `--glass-surface`、`--window-tint-gradient` 与 `--popover-glass`。
3. **设置窗同步渲染**：`src/settings/` 内禁止 `lazy()`、`Suspense` 或动态 `import()`（由 `tests/tools/repo-invariants.test.ts` 拦截）。
4. **默认右键菜单抑制边界**：Windows WebView2 在普通界面抑制浏览器默认右键菜单（`src/App.tsx`），放行 `input`、`textarea`、`[contenteditable="true"]` 与已有文本选区。

### 3.2 快捷键、托盘与焦点

1. **主修饰键与保留键平台无关**：关闭窗口（`primary + KeyW`）与快速粘贴（`primary + Digit1..9`）的保留校验及单测统一基于 `primary_modifier` 派生，禁止硬编码 `#[cfg(target_os = "macos")]` 或 `"meta"`。
2. **非 macOS 键帽映射**：`keycapLabels` 在非 macOS 平台将 `meta` 渲染为 `Win` 而非 `Ctrl`。
3. **失焦按键重复保护**：切窗或失焦场景使用 `createBlurRepeatGuard()`（`src/shared/shortcuts.ts`）过滤脏 `KeyboardEvent.repeat`。
4. **托盘退出快捷键**：仅 macOS 为托盘退出绑定 `Super+KeyQ` accelerator，Windows 保持 `None`。

### 3.3 窗口生命周期与截图 OCR 竞态

1. **双端浮动窗生命周期对齐**：修改翻译窗或剪贴板窗的显示、隐藏、闲置销毁或 pending `selection` 消费逻辑时，同步核对 `src-tauri/src/windows/`（macOS）与 `src-tauri/src/portable_windows.rs`（Windows）：
   - 唤起翻译窗前取消闲置销毁与回收计时器；异步销毁进行中须置重开标记延迟重建。
   - 存在待消费 `selection` 时禁止深度休眠；异步销毁完成后若仍有 pending `selection`，重新创建并挂载窗口。
   - 翻译窗隐藏态保持 WebView JS 存活，确保下次 `selection_ready` 即时响应。
2. **截图 OCR 预填幂等**：窗口挂载前后台 OCR 可能已完成，`take_selection` 的 `screenshot.ocrStatus` 可能已是 `ready` / `empty` / `failed`。前端直接消费预填状态，并通过 settled ID（`screenshotOcrSettledIdRef`）对迟到事件去重。

### 3.4 SQLite、文件系统、工具链与 CI

1. **Schema 迁移与启动自愈**：新增表列或关键索引时，除版本迁移外须在启动打开数据库时自愈缺失索引，并保证只读数据库安全降级（见 `src-tauri/src/database.rs` 的 `has_all_filter_indexes` / `ensure_filter_indexes`）。
2. **Windows 路径与文件锁可移植性**（由 `tests/tools/repo-invariants.test.ts` 检查）：
   - Rust 测试禁止向 `/tmp/` 或 `/synthetic/` 写文件，统一用 `std::env::temp_dir()` 与 `Path::join`；
   - 清理落盘 SQLite 临时目录前必须显式 `drop(db)`；
   - 前端测试禁止硬编码本机用户目录；`tools/` 下 Node 文本写入显式传 `'utf8'`；工具链测试禁用 `process.getuid` 等 POSIX 专有 API。
3. **Windows OCR 资源占位**：`src-tauri/tauri.windows.conf.json` 通过 `"resources/ocr-models/*": "models/ocr/"` 打包离线模型。仓库须持续追踪 `src-tauri/resources/ocr-models/.gitkeep`（其余模型权重 gitignore），避免干净检出或 Windows CI 运行 `tauri-build` 时因空 glob 而 panic；`tools/local-app.ts` 同步模型时跳过点文件。
4. **工具链版本锁定**：根目录 `rust-toolchain.toml` 统一锁定 macOS、Windows 与 `.github/workflows/check.yml` 的 Rust/Clippy 版本，升级时仅修改此文件。
5. **Windows Git Hooks 行尾与环境变量键名**：`.gitattributes` 强制 `.githooks/*`、`*.sh`、工作流 YAML 与 `rust-toolchain.toml` 保持 `eol=lf`；Node 脚本展开 `process.env` 修改 `PATH` 时须大小写不敏感匹配现有 `Path` 键（见 `tools/git-hooks.ts` 的 `hookEnv`），避免生成重复 `PATH` 覆盖系统 `Path`。

### 3.5 Windows 原生壁纸、材质与动效

1. **以 macOS 源码为语义基线**：修改 Windows 浮动窗、自定义壁纸或展开/收起动效前，须核对 `src-tauri/src/windows/` 的几何与层叠不变量（`WallpaperSurface` 始终锚定窗口局部 `origin = (0, 0)`、宽度 `max(client_w, full_canvas_w)`，不依赖 `clipboard_detail_side` 或屏幕坐标），禁止为迁就 Win32/GDI 限制篡改语义。
2. **DirectComposition 子窗口隔离与禁 GDI 动画重绘**：`tao` 顶层窗口含 `CS_HREDRAW | CS_VREDRAW`，动画期在父窗口用 GDI `WM_PAINT`/`BitBlt` 或 `WM_NCCALCSIZE(WVR_ALIGNRIGHT)` 会与子 `WRY_WEBVIEW` 失步拖影；Win11 Build 22621+ 对顶层 `HWND` 调用 `CreateTargetForHwnd` 会永久破坏 `SWCA` Acrylic。壁纸须通过 DirectComposition 隔离在可销毁的底层子窗口（`NAMI_WALLPAPER`、`HWND_BOTTOM`），单次上传纹理后仅更新 2D GPU 变换；清除壁纸须先 `SetRoot(None)` + `Commit()` 再 `DestroyWindow`，动画位移附加 `SWP_NOCOPYBITS`。
3. **高刷屏节拍与动态真机验收**：`DwmFlush` 跳帧阈值须兼容 60/120/144/165/240Hz（避免 144Hz 跌至 48fps）。壁纸、材质或动效改动须在 Windows 真机覆验：跨屏拖动/位置切换壁纸不变性、左右双向展开/收起中段帧、实时拖拽缩放、壁纸↔Acrylic 0% 不透明度往返（Win32 截屏校验须用 `Format24bppRgb`，避免 `CopyFromScreen` 将纯黑误记为透明）。
