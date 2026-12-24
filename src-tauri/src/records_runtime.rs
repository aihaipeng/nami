use crate::{windows, AppState};
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager};

pub(crate) struct PendingNavigation {
    action: String,
    // None leaves the current paste target alone; Some(None) clears it on confirmation.
    paste_target: Option<Option<crate::platform::Target>>,
}

pub(crate) fn defer_navigation(app: &AppHandle, target: &str) -> Result<bool, String> {
    defer_navigation_with_target(app, target, None)
}

pub(crate) fn defer_navigation_with_target(
    app: &AppHandle,
    target: &str,
    paste_target: Option<Option<crate::platform::Target>>,
) -> Result<bool, String> {
    let state = app.state::<AppState>();
    if target == "translation" || !state.records_dirty.load(Ordering::SeqCst) {
        return Ok(false);
    }
    *nami::lock_or_recover(&state.records_navigation) = Some(PendingNavigation {
        action: target.to_owned(),
        paste_target,
    });
    let preferred_view = nami::lock_or_recover(&state.records_editor_view).clone();
    let view = preferred_view
        .as_deref()
        .and_then(|label| app.get_webview(label))
        .or_else(|| app.get_webview("clipboard"))
        .or_else(|| app.get_webview("clipboard-detail"))
        .ok_or("window_unavailable")?;
    view.emit("records_navigation_requested", ())
        .map_err(|_| "event_emit")?;
    windows::focus_records_view(app, preferred_view.as_deref())?;
    Ok(true)
}

pub(crate) fn normalize_settings_page(page: Option<&str>) -> Option<String> {
    match page {
        Some(
            value @ ("general" | "appearance" | "clipboard" | "interaction" | "translation"
            | "data" | "about" | "smartViews" | "capture" | "storage" | "shortcuts"
            | "advanced" | "hotkey" | "ignore" | "privacy" | "system" | "network"
            | "permissions"),
        ) => Some(value.to_owned()),
        _ => None,
    }
}

pub(crate) fn open_settings_window(app: &AppHandle) -> Result<(), String> {
    open_settings_page(app, None)
}

pub(crate) fn open_settings_page(app: &AppHandle, page: Option<&str>) -> Result<(), String> {
    let requested = normalize_settings_page(page);
    *nami::lock_or_recover(&app.state::<AppState>().pending_settings_page) = requested.clone();
    if defer_navigation(app, "settings")? {
        return Ok(());
    }
    finish_open_settings_page(app, requested.as_deref())
}

pub(crate) fn finish_open_settings_page(app: &AppHandle, page: Option<&str>) -> Result<(), String> {
    let state = app.state::<AppState>();
    let already_ready = !state.settings_destroying.load(Ordering::SeqCst)
        && state.settings_ready.load(Ordering::SeqCst)
        && app
            .get_window("settings")
            .is_some_and(|window| window.is_visible().is_ok());
    if already_ready {
        *nami::lock_or_recover(&state.pending_settings_page) = None;
    } else {
        *nami::lock_or_recover(&state.pending_settings_page) = page.map(str::to_owned);
    }
    windows::resume_navigation(app, "settings")?;
    if let Some(page) = page {
        if let Some(view) = app.get_webview("settings") {
            let _ = view.emit("settings_page_requested", page);
        }
    }
    Ok(())
}

pub(crate) fn dismiss_records_window(app: &AppHandle, region: &str) -> Result<(), String> {
    if region == "translation" {
        return windows::hide(app, "translation");
    }
    if defer_navigation(app, "close:records")? {
        return Ok(());
    }
    let state = app.state::<AppState>();
    state.image_text_operation.fetch_add(1, Ordering::SeqCst);
    state.operation.fetch_add(1, Ordering::SeqCst);
    windows::hide(app, region)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClipboardShortcutAction {
    Show,
    Dismiss,
    Ignore,
}

fn clipboard_shortcut_action(
    clipboard_visible: bool,
    window_visible: bool,
    dragging: bool,
) -> ClipboardShortcutAction {
    if dragging {
        return ClipboardShortcutAction::Ignore;
    }
    if clipboard_visible && window_visible {
        ClipboardShortcutAction::Dismiss
    } else {
        ClipboardShortcutAction::Show
    }
}

pub(crate) fn toggle_clipboard_window(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let clipboard_visible = nami::lock_or_recover(&state.windows).clipboard_visible;
    let dragging = state.clipboard_dragging.load(Ordering::SeqCst);
    let window_visible = app
        .get_window("clipboard")
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false);
    match clipboard_shortcut_action(clipboard_visible, window_visible, dragging) {
        ClipboardShortcutAction::Show => {
            state.capture_pending_window_anchor(app, nami::model::WindowKind::Clipboard, true);
            windows::show(app, "clipboard")
        }
        ClipboardShortcutAction::Dismiss => dismiss_records_window(app, "clipboard"),
        ClipboardShortcutAction::Ignore => Ok(()),
    }
}

pub(crate) fn resolve_navigation(app: &AppHandle, proceed: bool) -> Result<(), String> {
    let state = app.state::<AppState>();
    let pending = nami::lock_or_recover(&state.records_navigation).take();
    let action = pending.as_ref().map(|pending| pending.action.as_str());
    if !proceed {
        if action == Some("translation") {
            nami::lock_or_recover(&state.selection).take();
            nami::lock_or_recover(&state.selection_presentation).take();
            nami::lock_or_recover(&state.selection_target).take();
        } else if action == Some("settings") {
            nami::lock_or_recover(&state.pending_settings_page).take();
        }
        return Ok(());
    }
    state.records_dirty.store(false, Ordering::SeqCst);
    let paste_target = pending.as_ref().and_then(|pending| pending.paste_target);
    if let Some(target) = paste_target {
        *nami::lock_or_recover(&state.target) = target;
        state.operation.fetch_add(1, Ordering::SeqCst);
    }
    match action {
        Some("close:records") => dismiss_records_window(app, "clipboard"),
        Some("settings") => {
            let requested = nami::lock_or_recover(&state.pending_settings_page).clone();
            if requested.as_deref() == Some("storage") {
                crate::tray_menu::finish_open_storage_settings(app)
            } else {
                finish_open_settings_page(app, requested.as_deref())
            }
        }
        Some(target) => {
            if target == "translation" && paste_target.is_none() {
                if nami::lock_or_recover(&state.selection).is_some() {
                    return crate::selection::dispatch(app);
                }
                let presentation = *nami::lock_or_recover(&state.selection_presentation);
                if let Some(id) = presentation {
                    return crate::selection::present(app, id);
                }
            }
            windows::resume_navigation(app, target)
        }
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::{clipboard_shortcut_action, normalize_settings_page, ClipboardShortcutAction};

    #[test]
    fn normalizes_known_settings_pages_and_rejects_unknown_values() {
        for valid in [
            "general",
            "appearance",
            "clipboard",
            "interaction",
            "translation",
            "data",
            "about",
            "smartViews",
            "capture",
            "storage",
            "shortcuts",
            "advanced",
            "hotkey",
            "ignore",
            "privacy",
            "system",
            "network",
            "permissions",
        ] {
            assert_eq!(normalize_settings_page(Some(valid)).as_deref(), Some(valid));
        }
        assert_eq!(normalize_settings_page(None), None);
        assert_eq!(normalize_settings_page(Some("")), None);
        assert_eq!(normalize_settings_page(Some("unknown")), None);
        assert_eq!(normalize_settings_page(Some("PRIVACY")), None);
    }

    #[test]
    fn clipboard_shortcut_toggles_visibility_and_ignores_active_drag() {
        assert_eq!(
            clipboard_shortcut_action(false, false, false),
            ClipboardShortcutAction::Show
        );
        assert_eq!(
            clipboard_shortcut_action(true, true, false),
            ClipboardShortcutAction::Dismiss
        );
        assert_eq!(
            clipboard_shortcut_action(true, false, false),
            ClipboardShortcutAction::Show
        );
        assert_eq!(
            clipboard_shortcut_action(false, true, false),
            ClipboardShortcutAction::Show
        );
        assert_eq!(
            clipboard_shortcut_action(true, true, true),
            ClipboardShortcutAction::Ignore
        );
        assert_eq!(
            clipboard_shortcut_action(false, false, true),
            ClipboardShortcutAction::Ignore
        );
    }
}
