# Changelog

All notable changes to Nami are documented in this file.

## [1.0.0] - 2026-12-31

First public stable release of Nami for **macOS 13.0+ (Apple Silicon)** and **Windows 10+ (x64)**.

### Highlights
- **Clipboard History**: Local SQLite persistence with FTS search, category filters, pinned items, up to 5 colored tags with drag-and-drop reordering, inline editing and notes, quick paste (`⌘/Ctrl+1–9`), plain-text/path paste, native drag-out, and accelerated hold-to-delete.
- **18 Smart Detail Views**: Markdown, TSV tables, single-file code/text preview, timestamps, online link previews (with SSRF/privacy guards), URL params, images/SVG/Base64, QR detection, color palettes & inspector, JSON/XML formatter, cURL, JWT, Cron, Number Base/Unix permissions, UUID/ULID/ObjectId, and IP/CIDR calculator.
- **Instant Translation & Offline OCR**: Quick Translate with selected-text autofill, Screenshot Translate with region capture, inline clipboard translation, dual target languages, configurable fallback chain (Microsoft Edge, Google, and on-device Apple Translate on macOS 15+), macOS Vision OCR, and Windows offline PP-OCRv5 ONNX OCR with WinRT fallback.
- **Privacy & Ignore Rules**: Source app exclusion (macOS `.app` picker & Windows AppsFolder searchable modal), macOS pasteboard type exclusions, regex rules, and OS password/concealed clipboard protection.
- **Themes, Wallpapers & Settings**: 4 built-in themes with Light/Dark/System modes, custom wallpaper import with crop & per-surface opacity, first-run onboarding guide, database backup-and-reset recovery, and in-app update checking (auto-install on signed Windows releases, GitHub Releases download on macOS).
