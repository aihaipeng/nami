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

- Built with Tauri 2, Rust, and React. Supports macOS 13.0+ and Windows 10+.
- Provides clipboard history, OCR, and instant translation.
- All data stays local, with no account required and no telemetry.

<img src="docs/readme-assets/hero-en.png" alt="Nami clipboard history with colored bookmark tags, Markdown preview, and macOS menu bar" width="840" height="619" />

## Features

- **Capture** — Automatically saves copied text, images, and files, and can be paused anytime.
- **Preview** — Automatically recognizes what you copy and presents it in a clearer, more intuitive view.
- **Search** — Search copied text, file names, notes, and text recognized from images, with filters for content type and bookmarks.
- **Organize** — Edit text entries, add notes, pin frequent items, group records with colored bookmarks, and drag to reorder pinned or bookmarked items.
- **Reuse** — Paste as-is or as plain text, open links and files quickly, or drag items into other apps.
- **Translation** — Translate selected text, text from screenshots, or items in your clipboard history.
- **Ignore** — Skip sensitive copies automatically using rules by source app, clipboard type, or regular expression.
- **Backup** — Export local data as an encrypted backup and restore it by merging or replacing.

## Build & Install

Requires **Node.js**, **Rust**, and **macOS 13.0+** (Apple Translate requires **macOS 15+**) or **Windows 10+**.

```bash
# Install frontend dependencies
npm install

# Run in development mode
npm run tauri -- dev

# Build a release package for the current platform
npm run tauri -- build
```

On macOS, to build and install to `/Applications/Nami.app` with a stable local signing identity (so system permissions persist across rebuilds):

```bash
npm run signing:setup        # First time only
npm run build:app && npm run install:app
```

**macOS Permissions:**

- **Accessibility** — Required for auto-paste and capturing selected text.
- **Screen Recording** — Required only for Screenshot Translate.

## Project Structure

```text
Nami/
├── src/                        # React + TypeScript UI
│   ├── clipboard/              # Clipboard history, list, and preview cards
│   ├── translation/            # Instant translation window
│   ├── settings/               # Settings (shortcuts, ignore rules, backup, themes)
│   ├── shared/                 # Shared contracts, i18n, and utilities
│   └── themes/                 # Built-in appearance themes
├── src-tauri/                  # Tauri 2 + Rust backend
│   └── src/
│       ├── clipboard/          # Content classification and target opening
│       ├── database/           # SQLite storage, search, retention, and encrypted backup
│       ├── translation/        # Translation engines and preferences
│       ├── link_preview/       # Webpage metadata fetching and caching
│       └── platform/           # OS integration (clipboard, OCR, selected text)
├── tools/                      # Local signing, build, and benchmark scripts
└── tests/                      # Frontend, native, and tooling tests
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
| Pin / Bookmark / Note | <kbd>⌘</kbd> <kbd>P</kbd> / <kbd>D</kbd> / <kbd>N</kbd> | <kbd>Ctrl</kbd> <kbd>P</kbd> / <kbd>D</kbd> / <kbd>N</kbd> |
| Open target / Delete | <kbd>⌘</kbd> <kbd>O</kbd> / <kbd>⌘</kbd> <kbd>⌫</kbd> | <kbd>Ctrl</kbd> <kbd>O</kbd> / <kbd>Ctrl</kbd> <kbd>Backspace</kbd> |
| Settings / All shortcuts | <kbd>⌘</kbd> <kbd>,</kbd> / <kbd>⌘</kbd> <kbd>K</kbd> | <kbd>Ctrl</kbd> <kbd>,</kbd> / <kbd>Ctrl</kbd> <kbd>K</kbd> |

Open clipboard, Quick translate, and Screenshot translate shortcuts can be customized in Settings.

## License

[MIT](./LICENSE)

