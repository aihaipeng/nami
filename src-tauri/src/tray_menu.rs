use crate::{platform, AppState};
use nami::shortcuts::{KeyBinding, ShortcutAction};
use std::sync::atomic::Ordering;
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    AppHandle, Emitter, Manager,
};

pub(crate) const TRAY_ID: &str = "nami-tray";
const MENU_BAR_RECENT_COPY_MAX_WIDTH: usize = 20;

fn is_invisible_format_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
    )
}

fn char_display_width(ch: char) -> usize {
    let code = ch as u32;
    match code {
        // Combining marks and variation selectors
        0x0300..=0x036F
        | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF
        | 0x20D0..=0x20FF
        | 0xFE00..=0xFE0F
        | 0xFE20..=0xFE2F
        | 0xE0100..=0xE01EF => 0,
        // CJK, Hangul, Hiragana, Katakana, fullwidth forms, and common emoji blocks
        0x1100..=0x115F
        | 0x231A..=0x231B
        | 0x23E9..=0x23EC
        | 0x23F0
        | 0x23F3
        | 0x25FD..=0x25FE
        | 0x2614..=0x2615
        | 0x2648..=0x2653
        | 0x267F
        | 0x2693
        | 0x26A1
        | 0x26AA..=0x26AB
        | 0x26BD..=0x26BE
        | 0x26C4..=0x26C5
        | 0x26CE
        | 0x26D4
        | 0x26EA
        | 0x26F2..=0x26F3
        | 0x26F5
        | 0x26FA
        | 0x26FD
        | 0x2705
        | 0x270A..=0x270B
        | 0x2728
        | 0x274C
        | 0x274E
        | 0x2753..=0x2755
        | 0x2757
        | 0x2795..=0x2797
        | 0x27B0
        | 0x27BF
        | 0x2B1B..=0x2B1C
        | 0x2B50
        | 0x2B55
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE10..=0xFE19
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F000..=0x1FAFF
        | 0x20000..=0x2FFFD
        | 0x30000..=0x3FFFD => 2,
        _ => 1,
    }
}

pub(crate) fn format_recent_copy_title(summary: &str) -> Option<String> {
    let mut out = String::new();
    let mut used_width = 0usize;
    let mut pending_space = false;
    let mut truncated = false;

    for ch in summary.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if ch.is_control() || is_invisible_format_char(ch) {
            continue;
        }
        let width = char_display_width(ch);
        let needed = width + usize::from(pending_space);
        if used_width + needed > MENU_BAR_RECENT_COPY_MAX_WIDTH {
            truncated = true;
            break;
        }
        if pending_space {
            out.push(' ');
            used_width += 1;
            pending_space = false;
        }
        out.push(ch);
        used_width += width;
    }

    if out.is_empty() {
        return None;
    }
    if truncated {
        while out.ends_with([' ', '\u{200D}']) {
            out.pop();
        }
        out.push('…');
    }
    Some(out)
}

pub(crate) fn format_recent_copy_title_for_payload(
    payload: &platform::ClipboardPayload,
) -> Option<String> {
    match payload {
        platform::ClipboardPayload::Text(text)
        | platform::ClipboardPayload::RichText { text, .. } => format_recent_copy_title(text),
        platform::ClipboardPayload::Files(paths)
        | platform::ClipboardPayload::FilesImage {
            paths,
            image_fallback: false,
            ..
        } => {
            let names: Vec<&str> = paths
                .iter()
                .map(|path| {
                    std::path::Path::new(path)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .filter(|name| !name.is_empty())
                        .unwrap_or(path.as_str())
                })
                .collect();
            format_recent_copy_title(&names.join(" "))
        }
        platform::ClipboardPayload::Image { .. }
        | platform::ClipboardPayload::FilesImage {
            image_fallback: true,
            ..
        } => None,
    }
}

#[derive(Clone)]
pub(crate) struct TrayMenu {
    has_shortcut_errors: bool,
    shortcut_conflict: Option<MenuItem<tauri::Wry>>,
    clipboard: MenuItem<tauri::Wry>,
    quick_translate: MenuItem<tauri::Wry>,
    screenshot_translate: Option<MenuItem<tauri::Wry>>,
    settings: MenuItem<tauri::Wry>,
    shortcuts: MenuItem<tauri::Wry>,
    recording: Option<MenuItem<tauri::Wry>>,
    quit: MenuItem<tauri::Wry>,
}

pub(crate) fn shortcut_conflict_label(is_zh: bool) -> &'static str {
    if is_zh {
        "⚠ 快捷键冲突（点击修复）"
    } else {
        "⚠ Shortcut Conflict — Fix in Settings"
    }
}

pub(crate) fn tray_tooltip(has_shortcut_errors: bool, is_zh: bool) -> &'static str {
    match (has_shortcut_errors, is_zh) {
        (true, true) => "Nami — 快捷键冲突（点击修复）",
        (true, false) => "Nami — Shortcut conflict (click to fix)",
        (false, _) => "Nami",
    }
}

pub(crate) fn is_zh_locale(locale: &str) -> bool {
    locale == "zh-CN"
}

pub(crate) fn recording_label(enabled: bool, is_zh: bool) -> &'static str {
    match (enabled, is_zh) {
        (true, true) => "暂停记录",
        (false, true) => "恢复记录",
        (true, false) => "Pause Recording",
        (false, false) => "Resume Recording",
    }
}

pub(crate) fn shortcuts_label(disabled: bool, is_zh: bool) -> &'static str {
    match (disabled, is_zh) {
        (false, true) => "禁用快捷键",
        (true, true) => "启用快捷键",
        (false, false) => "Disable Shortcuts",
        (true, false) => "Enable Shortcuts",
    }
}

pub(crate) fn binding_accelerator(binding: &KeyBinding) -> Option<String> {
    if binding.code.is_empty() || is_modifier_only_code(&binding.code) {
        return None;
    }
    let mut parts = Vec::with_capacity(binding.modifiers.len() + 1);
    for (name, token) in [
        ("control", "Control"),
        ("alt", "Alt"),
        ("shift", "Shift"),
        ("meta", "Super"),
    ] {
        if binding.modifiers.iter().any(|item| item == name) {
            parts.push(token);
        }
    }
    parts.push(binding.code.as_str());
    let candidate = parts.join("+");
    candidate
        .parse::<tauri_plugin_global_shortcut::Shortcut>()
        .ok()
        .map(|_| candidate)
}

fn is_modifier_only_code(code: &str) -> bool {
    matches!(
        code,
        "MetaLeft"
            | "MetaRight"
            | "ControlLeft"
            | "ControlRight"
            | "AltLeft"
            | "AltRight"
            | "ShiftLeft"
            | "ShiftRight"
    )
}

fn quit_accelerator() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("Super+KeyQ")
    } else {
        None
    }
}

struct TraySnapshot {
    is_zh: bool,
    shortcuts_disabled: bool,
    has_shortcut_errors: bool,
    clipboard_acc: Option<String>,
    quick_translate_acc: Option<String>,
    quick_translate_enabled: bool,
    screenshot_translate_acc: Option<String>,
    screenshot_translate_enabled: bool,
    settings_acc: Option<String>,
    recording_enabled: bool,
    storage_available: bool,
}

fn snapshot(state: &AppState) -> TraySnapshot {
    let is_zh = is_zh_locale(&nami::lock_or_recover(&state.locale));
    let shortcuts_disabled = state.shortcuts_disabled.load(Ordering::SeqCst);
    let clipboard_acc = if shortcuts_disabled {
        None
    } else {
        let shortcut = nami::lock_or_recover(&state.clipboard_shortcut);
        shortcut
            .enabled
            .then_some(shortcut.binding.as_ref())
            .flatten()
            .and_then(binding_accelerator)
    };
    let (
        quick_translate_enabled,
        quick_translate_acc,
        screenshot_translate_enabled,
        screenshot_translate_acc,
        settings_acc,
    ) = {
        let prefs = nami::lock_or_recover(&state.translation_preferences);
        let screenshot_active = prefs.screenshot_translate_active();
        let enabled_binding = |action: ShortcutAction| -> Option<String> {
            if shortcuts_disabled {
                return None;
            }
            let enabled = match action {
                ShortcutAction::OpenTranslation => prefs.quick_translate_enabled,
                ShortcutAction::ScreenshotTranslation => screenshot_active,
                _ => !prefs.disabled_shortcuts.contains(&action),
            };
            if !enabled {
                return None;
            }
            prefs.shortcuts.get(action).and_then(binding_accelerator)
        };
        (
            prefs.quick_translate_enabled,
            enabled_binding(ShortcutAction::OpenTranslation),
            screenshot_active,
            enabled_binding(ShortcutAction::ScreenshotTranslation),
            enabled_binding(ShortcutAction::OpenSettings),
        )
    };
    let recording_enabled = state.clipboard_enabled.load(Ordering::SeqCst);
    let storage_available = nami::lock_or_recover(&state.storage_error).is_none();
    let has_shortcut_errors =
        !shortcuts_disabled && !nami::lock_or_recover(&state.shortcut_errors).is_empty();
    TraySnapshot {
        is_zh,
        shortcuts_disabled,
        has_shortcut_errors,
        clipboard_acc,
        quick_translate_acc,
        quick_translate_enabled,
        screenshot_translate_acc,
        screenshot_translate_enabled,
        settings_acc,
        recording_enabled,
        storage_available,
    }
}

pub(crate) fn build(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let snap = snapshot(&state);
    let (clipboard_text, quick_translate_text, screenshot_translate_text, settings_text, quit_text) =
        if snap.is_zh {
            ("剪贴板历史", "快速翻译", "截图翻译", "设置", "退出 Nami")
        } else {
            (
                "Clipboard History",
                "Quick Translate",
                "Screenshot Translate",
                "Settings",
                "Quit Nami",
            )
        };

    let shortcut_conflict = if snap.has_shortcut_errors {
        Some(MenuItem::with_id(
            app,
            "shortcut_conflict",
            shortcut_conflict_label(snap.is_zh),
            true,
            None::<&str>,
        )?)
    } else {
        None
    };
    let sep_conflict = if snap.has_shortcut_errors {
        Some(PredefinedMenuItem::separator(app)?)
    } else {
        None
    };
    let clipboard = MenuItem::with_id(
        app,
        "clipboard",
        clipboard_text,
        true,
        snap.clipboard_acc.as_deref(),
    )?;
    let quick_translate = MenuItem::with_id(
        app,
        "quick_translate",
        quick_translate_text,
        snap.quick_translate_enabled,
        snap.quick_translate_acc.as_deref(),
    )?;
    let screenshot_translate = if platform::capabilities().screenshot_translation {
        Some(MenuItem::with_id(
            app,
            "screenshot_translate",
            screenshot_translate_text,
            snap.screenshot_translate_enabled,
            snap.screenshot_translate_acc.as_deref(),
        )?)
    } else {
        None
    };
    let sep_primary = PredefinedMenuItem::separator(app)?;
    let settings = MenuItem::with_id(
        app,
        "settings",
        settings_text,
        true,
        snap.settings_acc.as_deref(),
    )?;
    let shortcuts = MenuItem::with_id(
        app,
        "shortcuts_toggle",
        shortcuts_label(snap.shortcuts_disabled, snap.is_zh),
        true,
        None::<&str>,
    )?;
    let recording = if platform::capabilities().clipboard_write {
        let item = MenuItem::with_id(
            app,
            "clipboard_recording",
            recording_label(snap.recording_enabled, snap.is_zh),
            snap.storage_available,
            None::<&str>,
        )?;
        *nami::lock_or_recover(&state.clipboard_recording_menu) = Some(item.clone());
        Some(item)
    } else {
        None
    };
    let sep_quit = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", quit_text, true, quit_accelerator())?;

    let menu = Menu::new(app)?;
    if let Some(conflict_item) = &shortcut_conflict {
        menu.append(conflict_item)?;
    }
    if let Some(conflict_sep) = &sep_conflict {
        menu.append(conflict_sep)?;
    }
    menu.append_items(&[&clipboard, &quick_translate])?;
    if let Some(screenshot_item) = &screenshot_translate {
        menu.append(screenshot_item)?;
    }
    menu.append_items(&[&sep_primary, &settings, &shortcuts])?;
    if let Some(recording_item) = &recording {
        menu.append(recording_item)?;
    }
    menu.append_items(&[&sep_quit, &quit])?;

    *nami::lock_or_recover(&state.tray_menu) = Some(TrayMenu {
        has_shortcut_errors: snap.has_shortcut_errors,
        shortcut_conflict,
        clipboard,
        quick_translate,
        screenshot_translate,
        settings,
        shortcuts,
        recording,
        quit,
    });
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tray_tooltip(snap.has_shortcut_errors, snap.is_zh)));
    }
    Ok(menu)
}

pub(crate) fn sync(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Some(menu) = nami::lock_or_recover(&state.tray_menu).clone() else {
        return;
    };
    let snap = snapshot(&state);
    if menu.has_shortcut_errors != snap.has_shortcut_errors {
        if let Ok(rebuilt) = build(app) {
            if let Some(tray) = app.tray_by_id(TRAY_ID) {
                let _ = tray.set_menu(Some(rebuilt));
            }
        }
        return;
    }
    if let Some(conflict_item) = &menu.shortcut_conflict {
        let _ = conflict_item.set_text(shortcut_conflict_label(snap.is_zh));
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tray_tooltip(snap.has_shortcut_errors, snap.is_zh)));
    }
    let (clipboard_text, quick_translate_text, screenshot_translate_text, settings_text, quit_text) =
        if snap.is_zh {
            ("剪贴板历史", "快速翻译", "截图翻译", "设置", "退出 Nami")
        } else {
            (
                "Clipboard History",
                "Quick Translate",
                "Screenshot Translate",
                "Settings",
                "Quit Nami",
            )
        };
    let _ = menu.clipboard.set_text(clipboard_text);
    let _ = menu
        .clipboard
        .set_accelerator(snap.clipboard_acc.as_deref());
    let _ = menu.quick_translate.set_text(quick_translate_text);
    let _ = menu
        .quick_translate
        .set_enabled(snap.quick_translate_enabled);
    let _ = menu
        .quick_translate
        .set_accelerator(snap.quick_translate_acc.as_deref());
    if let Some(screenshot_translate) = &menu.screenshot_translate {
        let _ = screenshot_translate.set_text(screenshot_translate_text);
        let _ = screenshot_translate.set_enabled(snap.screenshot_translate_enabled);
        let _ = screenshot_translate.set_accelerator(snap.screenshot_translate_acc.as_deref());
    }
    let _ = menu.settings.set_text(settings_text);
    let _ = menu.settings.set_accelerator(snap.settings_acc.as_deref());
    let _ = menu
        .shortcuts
        .set_text(shortcuts_label(snap.shortcuts_disabled, snap.is_zh));
    if let Some(recording) = &menu.recording {
        let _ = recording.set_text(recording_label(snap.recording_enabled, snap.is_zh));
        let _ = recording.set_enabled(snap.storage_available);
    }
    let _ = menu.quit.set_text(quit_text);
    let _ = menu.quit.set_accelerator(quit_accelerator());
}

#[cfg(target_os = "macos")]
pub(crate) fn icon_image() -> tauri::image::Image<'static> {
    tauri::include_image!("icons/tray-icon.png")
}

// Cross-platform: Windows native renders a DPI-exact boxed small icon sized to
// `SM_CXSMICON`; `portable-ui` falls back to `default_window_icon`.
#[cfg(target_os = "windows")]
pub(crate) fn windows_tray_icon(app: &AppHandle) -> Option<(tauri::image::Image<'static>, u32)> {
    #[cfg(not(feature = "portable-ui"))]
    {
        platform::windows_tray_icon_image(app.default_window_icon())
    }
    #[cfg(feature = "portable-ui")]
    {
        app.default_window_icon().map(|icon| {
            let width = icon.width();
            (
                tauri::image::Image::new_owned(icon.rgba().to_vec(), width, icon.height()),
                width,
            )
        })
    }
}

// Cross-platform: tracks the last applied Windows tray `SM_CXSMICON` size so display/DPI
// updates skip redundant `Shell_NotifyIconW(NIM_MODIFY)` calls when the metric is unchanged.
#[cfg(target_os = "windows")]
pub(crate) fn record_windows_tray_icon_size(size: u32) {
    #[cfg(not(feature = "portable-ui"))]
    platform::record_applied_tray_icon_size(size);
    #[cfg(feature = "portable-ui")]
    let _ = size;
}

// Cross-platform: refreshes the Windows tray icon on DPI/display changes or `TaskbarCreated`.
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
pub(crate) fn refresh_windows_tray_icon(app: &AppHandle, force: bool) {
    if !app
        .state::<AppState>()
        .show_in_menu_bar
        .load(Ordering::SeqCst)
    {
        return;
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Some((icon, size)) =
            platform::windows_tray_icon_for_refresh(app.default_window_icon(), force)
        {
            if tray.set_icon(Some(icon)).is_ok() {
                platform::record_applied_tray_icon_size(size);
            }
        }
    }
}

pub(crate) fn apply_icon_mode(
    app: &AppHandle,
    icon: nami::model::MenuBarIcon,
) -> Result<(), String> {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let visible = icon.is_visible();
        tray.set_visible(visible)
            .map_err(|_| "tray_visibility_failed".to_owned())?;
        if visible {
            #[cfg(target_os = "macos")]
            {
                tray.set_icon(Some(icon_image()))
                    .map_err(|_| "tray_icon_failed".to_owned())?;
                tray.set_icon_as_template(true)
                    .map_err(|_| "tray_icon_failed".to_owned())?;
            }
            // Cross-platform: Windows keeps the boxed app icon at exact taskbar `SM_CXSMICON`.
            #[cfg(target_os = "windows")]
            {
                if let Some((tray_icon, size)) = windows_tray_icon(app) {
                    tray.set_icon(Some(tray_icon))
                        .map_err(|_| "tray_icon_failed".to_owned())?;
                    record_windows_tray_icon_size(size);
                }
            }
            sync(app);
        }
    }
    Ok(())
}

pub(crate) fn apply_recent_copy_title(app: &AppHandle, title: Option<&str>) -> Result<(), String> {
    if !platform::capabilities().menu_bar_recent_copy {
        return Ok(());
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        tray.set_title(title)
            .map_err(|_| "tray_title_failed".to_owned())?;
    }
    Ok(())
}

pub(crate) fn apply_live_recent_copy_title_on_main(app: &AppHandle, title: Option<&str>) {
    if !platform::capabilities().menu_bar_recent_copy {
        return;
    }
    let state = app.state::<AppState>();
    state.tray_title_generation.fetch_add(1, Ordering::SeqCst);
    if state.show_in_menu_bar.load(Ordering::SeqCst)
        && state.show_recent_copy_in_menu_bar.load(Ordering::SeqCst)
    {
        let _ = apply_recent_copy_title(app, title);
    }
}

pub(crate) fn sync_live_recent_copy_title(app: &AppHandle, title: Option<String>) {
    if !platform::capabilities().menu_bar_recent_copy {
        return;
    }
    let state = app.state::<AppState>();
    if !state.show_in_menu_bar.load(Ordering::SeqCst)
        || !state.show_recent_copy_in_menu_bar.load(Ordering::SeqCst)
    {
        return;
    }
    let generation = state.tray_title_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let owned = app.clone();
    let _ = app.run_on_main_thread(move || {
        let state = owned.state::<AppState>();
        if state.tray_title_generation.load(Ordering::SeqCst) == generation
            && state.show_in_menu_bar.load(Ordering::SeqCst)
            && state.show_recent_copy_in_menu_bar.load(Ordering::SeqCst)
        {
            let _ = apply_recent_copy_title(&owned, title.as_deref());
        }
    });
}

pub(crate) fn sync_recent_copy_title_on_clipboard_change(app: &AppHandle) {
    if !platform::capabilities().menu_bar_recent_copy {
        return;
    }
    let state = app.state::<AppState>();
    if !state.show_in_menu_bar.load(Ordering::SeqCst)
        || !state.show_recent_copy_in_menu_bar.load(Ordering::SeqCst)
    {
        return;
    }
    refresh_recent_copy_title_async(app);
}

pub(crate) fn refresh_recent_copy_title_async(app: &AppHandle) {
    let generation = app
        .state::<AppState>()
        .tray_title_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let title = match crate::clipboard_runtime::database_read(&app, |db| {
            db.clipboard_latest_unpinned_text_summary()
        })
        .await
        {
            Ok(summary) => summary.as_deref().and_then(format_recent_copy_title),
            Err(_) => return,
        };
        let _ = crate::commands::on_main(&app, move |app| {
            let state = app.state::<AppState>();
            if state.tray_title_generation.load(Ordering::SeqCst) == generation
                && state.show_in_menu_bar.load(Ordering::SeqCst)
                && state.show_recent_copy_in_menu_bar.load(Ordering::SeqCst)
            {
                let _ = apply_recent_copy_title(&app, title.as_deref());
            }
        })
        .await;
    });
}

#[allow(dead_code)]
pub(crate) fn open_storage_settings(app: &AppHandle) -> Result<(), String> {
    *nami::lock_or_recover(&app.state::<AppState>().pending_settings_page) =
        Some("storage".to_owned());
    if crate::records_runtime::defer_navigation(app, "settings")? {
        return Ok(());
    }
    finish_open_storage_settings(app)
}

pub(crate) fn finish_open_storage_settings(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let already_open = !state.settings_destroying.load(Ordering::SeqCst)
        && app
            .get_window("settings")
            .is_some_and(|window| window.is_visible().is_ok());
    if already_open {
        *nami::lock_or_recover(&state.pending_settings_page) = None;
    } else {
        *nami::lock_or_recover(&state.pending_settings_page) = Some("storage".to_owned());
    }
    crate::windows::resume_navigation(app, "settings")?;
    if already_open {
        if let Some(view) = app.get_webview("settings") {
            let _ = view.emit("settings_page_requested", "storage");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_supported_bindings_to_valid_menu_accelerators() {
        assert_eq!(
            binding_accelerator(&KeyBinding::new("Backquote", &["control"])).as_deref(),
            Some("Control+Backquote")
        );
        assert_eq!(
            binding_accelerator(&KeyBinding::new("KeyC", &["alt"])).as_deref(),
            Some("Alt+KeyC")
        );
        assert_eq!(
            binding_accelerator(&KeyBinding::new("KeyT", &["alt"])).as_deref(),
            Some("Alt+KeyT")
        );
        assert_eq!(
            binding_accelerator(&KeyBinding::new("KeyA", &["alt"])).as_deref(),
            Some("Alt+KeyA")
        );
        assert_eq!(
            binding_accelerator(&KeyBinding::new("KeyT", &["meta"])).as_deref(),
            Some("Super+KeyT")
        );
        assert_eq!(
            binding_accelerator(&KeyBinding::new("Comma", &["meta"])).as_deref(),
            Some("Super+Comma")
        );
        assert_eq!(
            binding_accelerator(&KeyBinding::new("KeyO", &["shift", "meta"])).as_deref(),
            Some("Shift+Super+KeyO")
        );
        assert_eq!(binding_accelerator(&KeyBinding::new("MetaLeft", &[])), None);
        if cfg!(target_os = "macos") {
            assert!(quit_accelerator()
                .expect("macOS quit accelerator")
                .parse::<tauri_plugin_global_shortcut::Shortcut>()
                .is_ok());
        } else {
            assert_eq!(quit_accelerator(), None);
        }
    }

    #[test]
    fn formats_localized_recording_labels() {
        assert_eq!(recording_label(true, true), "暂停记录");
        assert_eq!(recording_label(false, true), "恢复记录");
        assert_eq!(recording_label(true, false), "Pause Recording");
        assert_eq!(recording_label(false, false), "Resume Recording");
        assert_eq!(shortcuts_label(false, true), "禁用快捷键");
        assert_eq!(shortcuts_label(true, true), "启用快捷键");
        assert_eq!(shortcuts_label(false, false), "Disable Shortcuts");
        assert_eq!(shortcuts_label(true, false), "Enable Shortcuts");
        assert!(is_zh_locale("zh-CN"));
        assert!(!is_zh_locale("en"));
        assert!(!is_zh_locale("system"));
        assert!(!is_zh_locale(""));
    }

    #[test]
    fn formats_recent_copy_titles_with_single_line_normalization_and_display_width() {
        // Empty, whitespace-only, and control/invisible-only return None
        assert_eq!(format_recent_copy_title(""), None);
        assert_eq!(format_recent_copy_title("   \n\t\r\u{2028}  "), None);
        assert_eq!(
            format_recent_copy_title("\u{0007}\u{200B}\u{FEFF}\u{202E}"),
            None
        );

        // Short ASCII stays intact
        assert_eq!(format_recent_copy_title("hello"), Some("hello".into()));
        assert_eq!(
            format_recent_copy_title("12345678901234567890"),
            Some("12345678901234567890".into())
        );

        // >20 ASCII truncates with ellipsis
        assert_eq!(
            format_recent_copy_title("123456789012345678901"),
            Some("12345678901234567890…".into())
        );

        // Short CJK (<=10 chars = 20 width) stays intact; >10 truncates
        assert_eq!(
            format_recent_copy_title("一二三四五六七八九十"),
            Some("一二三四五六七八九十".into())
        );
        assert_eq!(
            format_recent_copy_title("一二三四五六七八九十一"),
            Some("一二三四五六七八九十…".into())
        );

        // Mixed CJK and ASCII
        assert_eq!(
            format_recent_copy_title("你好world12345678901"),
            Some("你好world12345678901".into())
        );
        assert_eq!(
            format_recent_copy_title("你好world123456789012"),
            Some("你好world12345678901…".into())
        );

        // Multiline, tabs, and repeated spaces collapse cleanly; no trailing space before ellipsis
        assert_eq!(
            format_recent_copy_title("  hello\n\t  world  "),
            Some("hello world".into())
        );
        assert_eq!(
            format_recent_copy_title("1234567890123456789   tail"),
            Some("1234567890123456789…".into())
        );

        // Invisible bidi/format chars and control chars are stripped
        assert_eq!(
            format_recent_copy_title("a\u{200B}b\u{0000}c\u{FEFF}d"),
            Some("abcd".into())
        );

        // Emoji counts as width 2
        assert_eq!(
            format_recent_copy_title("😀😀😀😀😀😀😀😀😀😀"),
            Some("😀😀😀😀😀😀😀😀😀😀".into())
        );
        assert_eq!(
            format_recent_copy_title("😀😀😀😀😀😀😀😀😀😀😀"),
            Some("😀😀😀😀😀😀😀😀😀😀…".into())
        );
    }

    #[test]
    fn formats_recent_copy_titles_for_clipboard_payloads() {
        use crate::platform::ClipboardPayload;

        assert_eq!(
            format_recent_copy_title_for_payload(&ClipboardPayload::Text("  hello\nworld ".into())),
            Some("hello world".into())
        );
        assert_eq!(
            format_recent_copy_title_for_payload(&ClipboardPayload::RichText {
                text: "rich copy".into(),
                formatting: nami::clipboard::ClipboardTextFormatting {
                    html: Some(b"<b>rich</b>".to_vec()),
                    rtf: None,
                },
            }),
            Some("rich copy".into())
        );
        assert_eq!(
            format_recent_copy_title_for_payload(&ClipboardPayload::Files(vec![
                "/Users/test/Desktop/report.pdf".into(),
            ])),
            Some("report.pdf".into())
        );
        assert_eq!(
            format_recent_copy_title_for_payload(&ClipboardPayload::Files(vec![
                "/tmp/dawn.css".into(),
                "/tmp/dawn.json".into(),
            ])),
            Some("dawn.css dawn.json".into())
        );
        assert_eq!(
            format_recent_copy_title_for_payload(&ClipboardPayload::FilesImage {
                paths: vec!["/tmp/shot.png".into()],
                bytes: vec![1, 2, 3],
                extension: "png".into(),
                image_fallback: false,
            }),
            Some("shot.png".into())
        );
        assert_eq!(
            format_recent_copy_title_for_payload(&ClipboardPayload::FilesImage {
                paths: vec!["/tmp/shot.png".into()],
                bytes: vec![1, 2, 3],
                extension: "png".into(),
                image_fallback: true,
            }),
            None
        );
        assert_eq!(
            format_recent_copy_title_for_payload(&ClipboardPayload::Image {
                bytes: vec![1, 2, 3],
                extension: "png".into(),
            }),
            None
        );
    }

    #[test]
    fn shortcut_conflict_tray_labels_and_tooltips_reflect_error_and_locale() {
        assert_eq!(shortcut_conflict_label(true), "⚠ 快捷键冲突（点击修复）");
        assert_eq!(
            shortcut_conflict_label(false),
            "⚠ Shortcut Conflict — Fix in Settings"
        );
        assert_eq!(tray_tooltip(false, true), "Nami");
        assert_eq!(tray_tooltip(false, false), "Nami");
        assert_eq!(tray_tooltip(true, true), "Nami — 快捷键冲突（点击修复）");
        assert_eq!(
            tray_tooltip(true, false),
            "Nami — Shortcut conflict (click to fix)"
        );
    }
}
