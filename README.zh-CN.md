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

- 基于 Tauri 2、Rust 与 React 构建，支持 **macOS 13.0+（Apple Silicon）** 与 **Windows 10+（x64）**。
- 提供剪贴板历史、离线 OCR、18 种智能内容预览与即时翻译。
- 本地优先，无需账号登录，没有任何遥测。

<img src="docs/readme-assets/hero-zh.png" alt="Nami 剪贴板历史、彩色标签、Markdown 预览与 macOS 菜单栏" width="840" height="619" />

## 功能

- **记录** —— 自动保存复制的文本、图片和文件，需要时可随时暂停。
- **预览** —— 自动识别 18 种内容类型（Markdown、JSON/XML、cURL、JWT、Cron、色值、二维码、链接、单文件等）并以清晰卡片呈现。
- **检索** —— 可搜索文本、文件名、备注以及图片中的文字，并按内容类型或标签筛选。
- **整理** —— 支持编辑文本内容、添加备注、置顶常用记录，通过最多 5 个彩色标签分组管理，并可拖拽调整置顶与标签项顺序。
- **复用** —— 支持原样或纯文本粘贴，快速打开链接和文件，也可拖放到其他应用。
- **翻译** —— 支持划词翻译、截图文字翻译以及剪贴板记录翻译，内置 Microsoft Edge、Google 与 macOS 15+ 离线 Apple Translate。
- **忽略** —— 按来源应用、剪贴板类型或正则表达式设置规则，自动跳过敏感内容。

## 下载与安装

前往 [GitHub Releases](https://github.com/atheboron/nami/releases/latest) 或 [namipaste.com](https://namipaste.com) 下载最新安装包。

### macOS (13.0+, Apple Silicon)

1. 下载 `.dmg` 安装镜像，将 **Nami.app** 拖入 **应用程序（Applications）**。
2. 打开 **Nami**，按需在 **设置** 中授予权限即可使用：
   - **辅助功能** —— 用于自动粘贴与获取选中文本。
   - **屏幕录制** —— 仅用于截图翻译。
   - **完全磁盘访问** *（可选）* —— 仅在需要预览受保护目录（如邮件/信息附件）中的文件时使用。

<details>
<summary>macOS 首次打开与升级提示</summary>

由于当前 macOS 安装包尚未使用付费 Apple Developer ID 公证，从浏览器下载后在 Apple Silicon Mac 上首次打开时，系统可能会提示 **“Nami”已损坏，无法打开**（或开发者验证提示）。这并非安装包损坏，只需在终端移除浏览器的隔离标记（quarantine）即可正常打开：

```bash
xattr -dr com.apple.quarantine /Applications/Nami.app
```

覆盖升级到新版本后，如果辅助功能或屏幕录制显示已开启但实际未生效，请在 **系统设置 → 隐私与安全性** 中先移除旧的 **Nami** 条目再重新授权（或在终端执行 `tccutil reset Accessibility com.namipaste.nami`）。

</details>

### Windows (10+, x64)

1. 下载并运行 `Nami_*_x64-setup.exe` 安装程序。
2. 安装完成后从开始菜单或系统托盘打开即可使用。

<details>
<summary>Windows 首次运行提示</summary>

如果运行安装程序时弹出 Microsoft Defender SmartScreen 提示，点击 **更多信息 → 仍要运行** 即可。

</details>

> **说明：** 受 Windows 系统 UIPI 安全机制限制，普通权限运行的 Nami 无法向管理员权限窗口自动粘贴。

## 从源码构建

需要 **Node.js 24+**、**Rust**（版本锁定在 `rust-toolchain.toml`），以及 **macOS 13.0+（Apple Silicon）** 或 **Windows 10+（x64）**。

```bash
# 安装前端依赖
npm install

#（仅 Windows）打包前下载并做 SHA-256 校验的离线 PP-OCRv5 模型
npm run prepare:ocr-models -- --release

# 开发模式运行
npm run tauri -- dev

# 构建当前平台的发布包
npm run tauri -- build
```

在 macOS 上，若希望使用稳定的本地签名证书构建并安装到 `/Applications/Nami.app`（避免本地重编后系统权限失效）：

```bash
npm run signing:setup        # 仅首次需要
npm run build:app && npm run install:app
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
| 置顶 / 标签 / 备注 | <kbd>⌘</kbd> <kbd>P</kbd> / <kbd>D</kbd> / <kbd>N</kbd> | <kbd>Ctrl</kbd> <kbd>P</kbd> / <kbd>D</kbd> / <kbd>N</kbd> |
| 打开目标 / 删除 | <kbd>⌘</kbd> <kbd>O</kbd> / <kbd>⌘</kbd> <kbd>⌫</kbd> | <kbd>Ctrl</kbd> <kbd>O</kbd> / <kbd>Ctrl</kbd> <kbd>Backspace</kbd> |
| 设置 / 查看全部快捷键 | <kbd>⌘</kbd> <kbd>,</kbd> / <kbd>⌘</kbd> <kbd>K</kbd> | <kbd>Ctrl</kbd> <kbd>,</kbd> / <kbd>Ctrl</kbd> <kbd>K</kbd> |

打开剪贴板、快速翻译与截图翻译快捷键可在设置中自定义。

## 文档与政策

- [隐私政策](./docs/PRIVACY.md)
- [安全政策](./docs/SECURITY.md)
- [更新日志](./docs/CHANGELOG.md)
- [第三方开源许可声明](./docs/THIRD_PARTY_NOTICES.md)

## 许可证

[MIT](./LICENSE)
