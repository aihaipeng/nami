//! Windows platform backend reservation layer.
//!
//! Keeps the Windows OS integration surface cleanly separated from `unsupported.rs` so
//! each Win32 / WinRT capability can be implemented incrementally and enabled in
//! `platform::capabilities()` without touching business logic:
//!
//! - Clipboard monitoring & read/write: `AddClipboardFormatListener`, `GetClipboardSequenceNumber`,
//!   `OpenClipboard`/`GetClipboardData`/`SetClipboardData` (reusing `super::clipboard_common`).
//! - Foreground target & auto-paste: `GetForegroundWindow`, `SetForegroundWindow`, `SendInput` (`Ctrl+V`).
//! - Open target / Reveal in Explorer: `ShellExecuteW` / `SHOpenFolderAndSelectItems`.
//! - Launch at login: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` or StartupTask.
//! - File & app icons: `SHGetFileInfoW` / `IExtractIconW`.
//! - Image decoding & thumbnails: Windows Imaging Component (WIC), reusing `super::clipboard_common`.
//! - OCR: `platform::ocr::windows` (WinRT `Windows.Media.Ocr.OcrEngine`).
//! - Window sizes persistence: JSON/registry store under `%LOCALAPPDATA%\dev.local.nami`.

pub use super::unsupported::*;

/// Returns the capability matrix for a native Windows build.
/// Flip individual flags to `true` here as each Windows backend module lands.
#[allow(dead_code)]
pub(crate) fn windows_capabilities() -> super::Capabilities {
    super::Capabilities {
        platform: "windows",
        native_history: false,
        native_chrome: false,
        native_material: false,
        selection: false,
        image_ocr: false,
        screenshot_translation: false,
        apple_translation: false,
        clipboard_write: false,
        auto_paste: false,
        clipboard_open_target: false,
        clipboard_drag: false,
        launch_at_login: false,
        menu_bar_toggle: false,
        accessibility_permission: false,
        screen_recording_permission: false,
        full_disk_access_permission: false,
        primary_modifier: "control",
    }
}
