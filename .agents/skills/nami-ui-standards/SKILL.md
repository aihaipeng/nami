---
name: nami-ui-standards
description: Nami UI 设计 token、CSS 级联、键鼠悬停互斥与真实 CSS 验收规范；修改前端界面、样式表、弹窗、浮层或 i18n 文案时触发。
disable-model-invocation: false
---

# Nami UI 设计规范

## 1. CSS 选择器与级联纪律

1. 禁止在容器上定义未排他的宽泛后代标签样式（如 `.clipboard-delete-confirm strong`、`.clipboard-delete-confirm p`）。历史规则须用 `:not(.specific-class)` 排除语义子类，或为子类显式声明不低于祖先的权重（如 `.clipboard-delete-confirm strong.bookmark-dialog-title`）。
2. 新增或复用组件类名时，自底向上排查祖先元素中同标签选择器（`strong`、`p`、`button`、`span`、`input`、`textarea`）的级联冲突。
3. 修改 `src/styles.css` 公共类（如 `.language-options button`）或共享 i18n 键前，用 `rg` 核对剪贴板、翻译、设置三端引用与契约测试。

## 2. 视觉尺寸与语义规范

1. **弹窗尺寸与卡片结构**：
   - 宽度阶梯：紧凑选择器（`BookmarkPickerDialog`）`268px`；标准表单/确认（`BookmarkGroupDialog`、`BookmarkDeleteDialog`、`ClipboardDeleteConfirm`、`ClipboardEditor` 二次确认）`312px`；备注编辑器（`ClipboardEditor`）`340px`；三操作确认与设置窗模态框（`ClipboardClearDialog`、`SettingsDialog`）`368px`。
   - 表面与排版：统一 `padding: 14px 16px`、`border-radius: 10px`、毛玻璃表面；标题为 `15px` 语义图标 + `7px` 间距 + `13px / 600` 文本；描述 `12px / 1.45`；表单标签 `12px / 500`；列表区 `margin-inline: -8px` 对齐 `16px` 基准线。
   - 动效与边距：`160ms` 入场 + `140ms` 遮罩淡入、`calc(100vw - 32px)` 视口安全边距、底部操作区顶距 `12px`。
2. **浮层菜单规格**：
   - 语种/引擎/设置下拉（`.language-options button`）、筛选菜单（`.history-filter-popover`）、行右键菜单（`.record-context-menu button`）、书签选择器（`.bookmark-picker-option`）统一 `min-height: 29px`、`font-size: 12px`，入场 `120ms`（含 `.settings-popover`）、退场 `100ms`，支持 `ArrowDown` / `ArrowUp` 首尾循环。
   - 快捷键卡片（`ShortcutsPopover`）标题统一 `15px` 键盘图标 + `13px / 600`，支持 `Tab` 退出并恢复焦点。
3. **圆角与按钮高度阶梯**：
   - 圆角：外层卡片与封面 `10px` → 中层代码块/表格 `8px` → 内嵌智能卡片区（`.clipboard-smart-code`）`6px` + `1px` 细边框。
   - 次级功能按钮：`min-height: 26px`、`border-radius: 7px`、`font-size: 12px`、`line-height: 1`。
   - 弹窗操作栏按钮：`height: 25px`、`border-radius: 8px`、`font-size: 12px`、`line-height: 1`。
4. **跨平台细线、字体与滚动条**（平台实现见 `.agents/skills/nami-cross-platform/SKILL.md`）：
   - 细描边与内高光一律使用 `var(--hairline)`（1x DPI `1px`，2dppx+ `0.5px`），禁止硬编码 `0.5px`。
   - 正文/快捷键/符号字体栈须在 macOS 字体后保留 Windows 回退字体（`'Segoe UI Variable'`、`'Segoe UI'`、`'Segoe UI Symbol'`、`'Cascadia Mono'`、`Consolas`）。
   - 修改 `clipboard.css` 弹窗或可滚动容器时，同步维护 `html[data-platform=windows]` 的 6px 细滚动条与 `--list-viewport-*` 居中边界；修改 `settings.css` 滚动区域时，保留 Windows 隐藏原生占位滚动条与 `SettingsOverlayScrollbar` 零占位浮层方案。
5. **图标、隐藏项与文案**：
   - 全部删除确认弹窗标题使用红色垃圾桶图标（`.clipboard-dialog-title-danger` + `<HistoryIcon name="trash" />`），确认按钮使用 `.clipboard-delete-confirm-action`。
   - 书签选择器多选模式下，「确定」按钮始终提交当前勾选，不随「清除全部标签」高亮切换危险态，文案固定为「确定 / Confirm」。
   - 无快捷键的右键菜单项不渲染 `—` `<kbd>` 占位；图片/文件备注不渲染不可编辑的 `Content` 框；翻译详情空字数占位统一为 `—`。
   - 英文弹窗标题与菜单项使用 Title Case；空状态说明不加末尾句号；修改 `src/shared/i18n.ts` 时同步维护 `en` 与 `zh-CN`。
6. **四向留白与图标光学对齐**：
   - **盒模型四向留白**：调整工具栏/底栏按钮位置或新增高亮悬停按钮时，同步核算水平防碰撞与垂直盒模型（如 `.history-viewport` 的 `inset` 底边与 `.history-footer` 的 `bottom + height`），悬停底色块与相邻内容保持对称呼吸间距，禁止 `0px` 贴边。
   - **混用图标光学对齐**：同一按钮组混用预渲染图标（`HistoryIcon`）与实时 SVG（`lucide-react`）时，按画布占空比与视觉面积做光学缩放（如满框齿轮收窄至 `13px`），不按标称像素直接对齐。

## 3. 悬停态与键鼠互斥（WKWebView / WebView2）

1. 按钮悬停高亮由 `src/shared/windowMoveGuard.ts` 的单目标 `data-hovered="true"` 驱动，禁止依赖裸 `:hover` 或给操作按钮添加 `background-color` hover 过渡。
2. 按下非修饰键（`↓`/`↑`/`Tab`/`Escape` 等）、窗口移动、失焦、切后台或弹层开闭时，立即清除 `data-hovered="true"`。
3. 模态卡片统一支持左键点遮罩取消（配 `OutsideInteractionSwallower` 防穿透）与底部按钮 `←`/`→` 切焦；弹窗内按钮键盘聚焦使用背景高亮，不加粗外描边轮廓。
4. 菜单行按钮显式屏蔽默认 hover 背景（`background: transparent`），仅跟随键盘焦点或激活状态高亮。

## 4. 预览与验收

1. **真实 CSS 预览**：生成改前/改后对比 HTML 时，直接加载或完整内联项目真实 `src/styles.css` 与目标样式表，禁止用简化内联样式替代。
2. **级联计算样式回归测试**：修改覆盖关系敏感的样式后，在 Vitest 中注入真实 CSS 并用 `window.getComputedStyle` 校验关键属性（`display`、`alignItems`、`gap`、`fontSize`、`marginTop`、`lineHeight`）。
3. **真机目视验收**：jsdom 的 `cssstyle` 不解析 CSS Color 4 空格语法的 `hsl(var(--...))`；构建安装后在浅色与深色模式下真机核对：
   - 图标与中文标题垂直居中、图文间距（`7px`）及红色警告/错误文案清晰度；
   - 键鼠切换无双高亮残留；
   - 工具栏与底栏悬停底色块四向留白对称（无 `0px` 贴边），混用图标视觉重心一致。
