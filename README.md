<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/readme-assets/brand-logo-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/readme-assets/brand-logo-light.svg" />
  <img alt="Nami" src="docs/readme-assets/brand-logo-light.svg" width="260" height="119" />
</picture>

A lightweight, local-first clipboard manager and instant translator.

English | [简体中文](./README.zh-CN.md)

</div>

## Overview

- Built with Tauri 2, Rust, and React. Supports **macOS 13.0+ (Apple Silicon)** and **Windows 10+ (x64)**.
- Provides clipboard history, offline OCR, 18 smart content previews, and instant translation.
- Local-first with no account required and no telemetry.

<img src="docs/readme-assets/hero-en.png" alt="Nami clipboard history with colored tags, Markdown preview, and macOS menu bar" width="840" height="619" />

## Features

- **Capture** — Automatically saves copied text, images, and files, and can be paused anytime.
- **Preview** — Automatically recognizes 18 content types (Markdown, JSON/XML, cURL, JWT, Cron, colors, QR codes, links, files, and more) in a clean detail view.
- **Search** — Search copied text, file names, notes, and text recognized from images, with filters for content type and tags.
- **Organize** — Edit text entries, add notes, pin frequent items, group records with up to 5 colored tags, and drag to reorder pinned or tagged items.
- **Reuse** — Paste as-is or as plain text, open links and files quickly, or drag items into other apps.
- **Translation** — Translate selected text, text from screenshots, or items in your clipboard history with Microsoft Edge, Google, or on-device Apple Translate (macOS 15+).
- **Ignore** — Skip sensitive copies automatically using rules by source app, clipboard type, or regular expression.

## Download & Install

Download the latest installer from [GitHub Releases](https://github.com/aihaipeng/nami/releases/latest) or [namipaste.com](https://namipaste.com).

### macOS (13.0+, Apple Silicon)

1. Download the `.dmg` installer and drag **Nami.app** into **Applications**.
2. Open **Nami** and follow the quick first-run setup to grant permissions as needed:
   - **Accessibility** — Required for auto-paste and capturing selected text.
   - **Screen Recording** — Required only for Screenshot Translate.
   - **Full Disk Access** *(optional)* — Only needed to preview files inside protected folders (such as Mail or Messages attachments).

<details>
<summary>First-launch & upgrade tips on macOS</summary>

Because the macOS build is not notarized with a paid Apple Developer ID yet, macOS Gatekeeper on Apple Silicon may show **“Nami” is damaged and can’t be opened** (or a developer verification prompt) after downloading from a browser. The app is not corrupted—clear the browser quarantine flag in Terminal and open it again:

```bash
xattr -dr com.apple.quarantine /Applications/Nami.app
```

After updating to a new version, if Accessibility or Screen Recording stops working while still toggled on, remove the old **Nami** entry in **System Settings → Privacy & Security** (or run `tccutil reset Accessibility com.namipaste.nami`) and grant permission again.

</details>

### Windows (10+, x64)

1. Download and run `Nami_*_x64-setup.exe`.
2. Open **Nami** from the Start menu or system tray.

<details>
<summary>First-launch tip on Windows</summary>

If Microsoft Defender SmartScreen displays a warning when running the installer, click **More info → Run anyway**.

</details>

> **Note:** Due to Windows UIPI isolation, non-elevated apps cannot auto-paste into Administrator windows.

## Build from Source

Requires **Node.js 24+**, **Rust** (pinned in `rust-toolchain.toml`), and **macOS 13.0+ (Apple Silicon)** or **Windows 10+ (x64)**.

```bash
# Install frontend dependencies
npm install

# (Windows only) Download and SHA-256 verify offline PP-OCRv5 models before packaging
npm run prepare:ocr-models -- --release

# Run in development mode
npm run tauri -- dev

# Build a release package for the current platform
npm run tauri -- build
```

On macOS, to build and install to `/Applications/Nami.app` with a stable local signing identity (so system permissions persist across local rebuilds):

```bash
npm run signing:setup        # First time only
npm run build:app && npm run install:app
```

## Shortcuts

| Action | macOS | Windows |
| --- | --- | --- |
| Open clipboard | <kbd>⌥</kbd> <kbd>C</kbd> | <kbd>Alt</kbd> <kbd>C</kbd> |
| Quick translate | <kbd>⌥</kbd> <kbd>T</kbd> | <kbd>Alt</kbd> <kbd>T</kbd> |
| Screenshot translate | <kbd>⌥</kbd> <kbd>A</kbd> | <kbd>Alt</kbd> <kbd>A</kbd> |
| Paste / Paste as plain text | <kbd>↵</kbd> / <kbd>⌘</kbd> <kbd>↵</kbd> | <kbd>Enter</kbd> / <kbd>Ctrl</kbd> <kbd>Enter</kbd> |
| Quick paste (top 9) | <kbd>⌘</kbd> <kbd>1</kbd>–<kbd>9</kbd> | <kbd>Ctrl</kbd> <kbd>1</kbd>–<kbd>9</kbd> |
| Preview detail | <kbd>Space</kbd> | <kbd>Space</kbd> |
| Translate item | <kbd>⌘</kbd> <kbd>T</kbd> | <kbd>Ctrl</kbd> <kbd>T</kbd> |
| Pin / Tag / Note | <kbd>⌘</kbd> <kbd>P</kbd> / <kbd>D</kbd> / <kbd>N</kbd> | <kbd>Ctrl</kbd> <kbd>P</kbd> / <kbd>D</kbd> / <kbd>N</kbd> |
| Open target / Delete | <kbd>⌘</kbd> <kbd>O</kbd> / <kbd>⌘</kbd> <kbd>⌫</kbd> | <kbd>Ctrl</kbd> <kbd>O</kbd> / <kbd>Ctrl</kbd> <kbd>Backspace</kbd> |
| Settings / All shortcuts | <kbd>⌘</kbd> <kbd>,</kbd> / <kbd>⌘</kbd> <kbd>K</kbd> | <kbd>Ctrl</kbd> <kbd>,</kbd> / <kbd>Ctrl</kbd> <kbd>K</kbd> |

Open clipboard, Quick translate, and Screenshot translate shortcuts can be customized in Settings.

## Documentation & Policies

- [Privacy Policy](./docs/PRIVACY.md)
- [Security Policy](./docs/SECURITY.md)
- [Changelog](./docs/CHANGELOG.md)
- [Third-Party Notices](./docs/THIRD_PARTY_NOTICES.md)

## License

[MIT](./LICENSE)
