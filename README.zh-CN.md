<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/readme-assets/brand-logo-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/readme-assets/brand-logo-light.svg" />
  <img alt="Nami" src="docs/readme-assets/brand-logo-light.svg" width="260" height="119" />
</picture>

轻量、本地优先的剪贴板管理与即时翻译工具。

[English](./README.md) | 简体中文

</div>

## 总览

- 基于 Tauri 2、Rust 与 React 构建，支持 macOS 13.0+ 与 Windows 10+。
- 提供剪贴板历史、OCR 与即时翻译。
- 所有数据保存在本地，无需账号登录，没有遥测。

<img src="docs/readme-assets/hero-zh.png" alt="Nami 剪贴板历史、彩色书签标签、Markdown 预览与 macOS 菜单栏" width="840" height="619" />

## 功能

- **记录** —— 自动保存复制的文本、图片和文件，需要时可随时暂停。
- **预览** —— 自动识别复制的内容，并以更清晰、直观的方式呈现。
- **检索** —— 可搜索文本、文件名、备注，以及图片中的文字，并按内容类型或书签筛选。
- **整理** —— 支持编辑文本内容、添加备注、置顶常用记录，通过彩色书签分组管理，并可拖拽调整置顶与书签项的顺序。
- **复用** —— 支持原样或纯文本粘贴，快速打开链接和文件，也可拖放到其他应用。
- **翻译** —— 支持划词翻译、截图文字翻译，以及剪贴板记录翻译。
- **忽略** —— 按来源应用、剪贴板类型或正则表达式设置规则，自动跳过敏感内容。
- **备份** —— 将本地数据加密导出为备份文件，支持以合并或替换方式导入还原。

## 安装与构建

需要 **Node.js**、**Rust** 工具链，以及 **macOS 13.0+**（Apple Translate 需要 **macOS 15+**）或 **Windows 10+**。

```bash
# 安装前端依赖
npm install

# 开发模式运行
npm run tauri -- dev

# 构建当前平台的发布包
npm run tauri -- build
```

在 macOS 上，若希望使用稳定的本地签名证书构建并安装到 `/Applications/Nami.app`（避免重新构建后系统权限失效）：

```bash
npm run signing:setup        # 仅首次需要
npm run build:app && npm run install:app
```

**macOS 权限说明：**

- **辅助功能** —— 用于自动粘贴与获取选中文本。
- **屏幕录制** —— 仅用于截图翻译。

## 项目结构

```text
Nami/
├── src/                        # React + TypeScript 前端界面
│   ├── clipboard/              # 剪贴板历史、列表与智能预览卡片
│   ├── translation/            # 即时翻译窗口
│   ├── settings/               # 设置窗口（快捷键、忽略规则、备份、主题）
│   ├── shared/                 # 共享契约、国际化与工具函数
│   └── themes/                 # 内置外观主题
├── src-tauri/                  # Tauri 2 + Rust 后端
│   └── src/
│       ├── clipboard/          # 内容分类与目标打开
│       ├── database/           # SQLite 存储、检索、保留与加密备份
│       ├── translation/        # 翻译引擎与配置管理
│       ├── link_preview/       # 网页元数据抓取与缓存
│       └── platform/           # 系统平台集成（剪贴板、OCR、划词）
├── tools/                      # 本地签名、构建与性能基准脚本
└── tests/                      # 前端、原生与工具链测试
```

## 快捷键

| 操作 | macOS | Windows |
| --- | --- | --- |
| 打开剪贴板 | <kbd>⌥</kbd> <kbd>C</kbd> | <kbd>Alt</kbd> <kbd>C</kbd> |
| 快速翻译 | <kbd>⌥</kbd> <kbd>T</kbd> | <kbd>Alt</kbd> <kbd>T</kbd> |
| 截图翻译 | <kbd>⌥</kbd> <kbd>A</kbd> | <kbd>Alt</kbd> <kbd>A</kbd> |
| 粘贴 / 纯文本粘贴 | <kbd>↵</kbd> / <kbd>⌘</kbd> <kbd>↵</kbd> | <kbd>Enter</kbd> / <kbd>Ctrl</kbd> <kbd>Enter</kbd> |
| 快速粘贴前 9 项 | <kbd>⌘</kbd> <kbd>1</kbd>–<kbd>9</kbd> | <kbd>Ctrl</kbd> <kbd>1</kbd>–<kbd>9</kbd> |
| 预览详情 | <kbd>Space</kbd> | <kbd>Space</kbd> |
| 翻译记录 | <kbd>⌘</kbd> <kbd>T</kbd> | <kbd>Ctrl</kbd> <kbd>T</kbd> |
| 置顶 / 书签 / 备注 | <kbd>⌘</kbd> <kbd>P</kbd> / <kbd>D</kbd> / <kbd>N</kbd> | <kbd>Ctrl</kbd> <kbd>P</kbd> / <kbd>D</kbd> / <kbd>N</kbd> |
| 打开目标 / 删除 | <kbd>⌘</kbd> <kbd>O</kbd> / <kbd>⌘</kbd> <kbd>⌫</kbd> | <kbd>Ctrl</kbd> <kbd>O</kbd> / <kbd>Ctrl</kbd> <kbd>Backspace</kbd> |
| 设置 / 查看全部快捷键 | <kbd>⌘</kbd> <kbd>,</kbd> / <kbd>⌘</kbd> <kbd>K</kbd> | <kbd>Ctrl</kbd> <kbd>,</kbd> / <kbd>Ctrl</kbd> <kbd>K</kbd> |

打开剪贴板、快速翻译与截图翻译快捷键可在设置中自定义。

## 许可证

[MIT](./LICENSE)

