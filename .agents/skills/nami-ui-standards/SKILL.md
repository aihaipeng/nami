---
name: nami-ui-standards
description: >-
  Provides Nami's concrete UI design tokens, CSS cascade guardrails, hover/keyboard
  interaction invariants, and real-CSS verification checklist. Use this skill whenever
  modifying UI components, stylesheets (`src/styles.css`, `src/clipboard/clipboard.css`,
  `src/settings/settings.css`), dialogs, popovers, smart cards, or `src/shared/i18n.ts`.
---

# Nami UI 设计规范与验收清单

## 1. CSS 选择器与级联纪律

1. 禁止在容器上定义未排他的宽泛后代标签样式（如 `.clipboard-delete-confirm strong`、`.clipboard-delete-confirm p`）。若历史规则已存在，必须使用 `:not(.specific-class)` 排除语义子类，或为子类显式声明不低于祖先规则的权重（例如 `.clipboard-delete-confirm strong.bookmark-dialog-title`）。
2. 新增或复用组件类名时，自底向上排查所有祖先元素中同标签选择器（`strong`、`p`、`button`、`span`、`input`、`textarea`）的冲突。
3. 修改 `src/styles.css` 公共类（如 `.language-options button`）或共享 i18n 键前，先用 `rg` 核对剪贴板、翻译、设置三端引用与契约测试。

## 2. 视觉尺寸与语义规范

1. **弹窗尺寸阶梯**：
   - 紧凑选择器（`BookmarkPickerDialog`）：`268px`
   - 标准表单/确认（`BookmarkGroupDialog`、`BookmarkDeleteDialog`、`ClipboardDeleteConfirm`、`ClipboardEditor` 二次确认）：`312px`
   - 备注编辑器（`ClipboardEditor`）：`340px`
   - 三操作确认与设置窗模态框（`ClipboardClearDialog`、`SettingsDialog`）：`368px`
   - 全应用模态卡片统一 `padding: 14px 16px`、`border-radius: 10px`、毛玻璃表面、`15px` 语义图标 + `7px` + `13px / 600` 标题、`12px / 1.45` 描述、表单标签 `12px / 500`、列表区 `margin-inline: -8px` 对齐 `16px` 基准线、`160ms` 入场 + `140ms` 遮罩淡入、`calc(100vw - 32px)` 视口安全边距与 `12px` 底部操作区顶距。
2. **浮层菜单规格**：
   - 语种/引擎/设置下拉（`.language-options button`）、筛选菜单（`.history-filter-popover`）、行右键菜单（`.record-context-menu button`）、书签选择器（`.bookmark-picker-option`）统一 `min-height: 29px`、`font-size: 12px`，入场动画 `120ms`（含 `.settings-popover`）、退场 `100ms`，并支持 `ArrowDown` / `ArrowUp` 首尾循环。
   - 快捷键卡片（`ShortcutsPopover`）标题同步 `15px` 键盘图标 + `13px / 600` 并支持 `Tab` 退出恢复焦点。
3. **圆角与按钮高度阶梯**：
   - 外层卡片与封面：`10px` → 中层代码块/表格：`8px` → 内嵌智能卡片区（`.clipboard-smart-code`）：`6px` + `1px` 细边框。
   - 次级功能按钮：`min-height: 26px`、`border-radius: 7px`、`font-size: 12px`、`line-height: 1`。
   - 弹窗操作栏按钮：`height: 25px`、`border-radius: 8px`、`font-size: 12px`、`line-height: 1`。
4. **跨平台细线、字体与滚动条纪律**（详见 `.agents/skills/nami-cross-platform/SKILL.md`）：
   - 细描边与内高光一律使用 `var(--hairline)`（1x DPI 下为 `1px`，2dppx+ 下为 `0.5px`），禁止硬编码 `0.5px`。
   - 正文/快捷键/符号字体栈须同时包含 macOS 字体与 Windows 兜底（`'Segoe UI Variable'`、`'Segoe UI'`、`'Segoe UI Symbol'`、`'Cascadia Mono'`、`Consolas`）。
   - 修改 `clipboard.css` / `settings.css` 的弹窗边界或新增可滚动容器时，须同步维护 `html[data-platform=windows]` 专属滚动条与 `--list-viewport-*` 居中覆盖规则。
5. **图标、隐藏项与文案**：
   - 全部删除确认弹窗标题统一红色垃圾桶图标（`.clipboard-dialog-title-danger` + `<HistoryIcon name="trash" />`），确认按钮使用 `.clipboard-delete-confirm-action`（书签选择器多选模式下「确定」按钮始终提交当前勾选，不随「清除全部标签」高亮切换红色样式，文案固定为「确定 / Confirm」）。
   - 无快捷键的右键菜单项不渲染 `—` `<kbd>` 占位；图片/文件备注不渲染不可编辑的 `Content` 框；翻译详情空字数占位统一为 `—`。
   - 英文弹窗标题与菜单项统一 Title Case；空状态说明不加末尾句号；修改 `src/shared/i18n.ts` 时同步维护 `en` 与 `zh-CN`。
6. **四向留白与图标视觉重心**：
   - **盒模型四向留白核对**：调整工具栏/底栏按钮位置或新增高亮悬停态按钮时，除水平宽度防碰撞外，必须核算垂直盒模型（如 `.history-viewport` 的 `inset` 底边与 `.history-footer` 的 `bottom + height`），确保悬停底色块与相邻内容区保持对称呼吸间距，禁止 0px 贴边。
   - **混用图标视觉重心校准**：在同一按钮组混用预渲染图标（`HistoryIcon`）与实时 SVG（`lucide-react`）时，不得仅按标称像素相等对齐；须结合画布占空比与视觉面积做光学缩放（如满框齿轮收窄至 `13px`），并纳入真机目视验收项。

## 3. 悬停态与键鼠互斥（WKWebView / WebView2）

1. 按钮悬停高亮统一通过 `src/shared/windowMoveGuard.ts` 的单目标 `data-hovered="true"` 驱动，禁止依赖裸 `:hover` 或给操作按钮增加 `background-color` hover 过渡。
2. 按下非修饰键（如 `↓`/`↑`/`Tab`/`Escape`）、窗口移动、失焦、切后台或弹层开闭时，必须立即清除 `data-hovered="true"`；所有模态卡片统一支持左键点遮罩取消（带 `OutsideInteractionSwallower` 防穿透）与底部按钮 `←`/`→` 方向键切焦；弹窗内按钮键盘聚焦统一使用背景高亮（不加粗外描边轮廓）。
3. 菜单行按钮需显式屏蔽默认 hover 背景（`background: transparent`），仅跟随键盘焦点或激活状态高亮。

## 4. 预览与验收步骤

1. **真实 CSS 对比预览**：若向用户展示改前/改后对比 HTML，改后示例必须直接加载或完整内联项目真实 `src/styles.css` 与目标样式表，不得用简化内联样式替代。
2. **级联计算样式回归测试**：修改覆盖关系敏感的样式后，在 Vitest 中向 DOM 注入真实 CSS 内容并用 `window.getComputedStyle` 校验关键属性（`display`、`alignItems`、`gap`、`fontSize`、`marginTop`、`lineHeight`）。
3. **真机目视验收清单**：注意 jsdom 的 `cssstyle` 不会计算 CSS Color 4 空格语法的 `hsl(var(--...))`，构建安装后须在真机打开对应弹窗与深浅色模式，核对图标与中文标题垂直居中、图文间距（`7px`）、红色警告/错误文案、键鼠切换无双高亮残留，以及工具栏/底栏悬停底色块四向留白对称（无 0px 贴边）与混用图标视觉大小一致。
