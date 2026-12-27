use crate::{
    model::{OperationResult, WindowState},
    platform, windows, AppState,
};
use serde::{Deserialize, Serialize};
use std::{sync::atomic::Ordering, time::Duration};
use tauri::{AppHandle, Emitter, Manager, Webview};

const IMAGE_PASTE_SETTLE: Duration = Duration::from_millis(200);
const PASTE_KEY_GAP: Duration = Duration::from_millis(15);
const PASTE_FOCUS_RETURN_DELAY: Duration = Duration::from_millis(60);

fn image_history_paste(payload: &platform::ClipboardPayload) -> bool {
    matches!(
        payload,
        platform::ClipboardPayload::Image { .. }
            | platform::ClipboardPayload::FilesImage {
                image_fallback: true,
                ..
            }
    )
}

fn remaining_image_settle(image: bool, elapsed: Duration) -> Duration {
    if image {
        IMAGE_PASTE_SETTLE.saturating_sub(elapsed)
    } else {
        Duration::ZERO
    }
}

// Keyup has already been posted. A changed clipboard wins over a lost focus so
// the caller does not report the paste as delivered.
fn paste_release_result(focused: bool, version_matches: bool) -> Result<(), &'static str> {
    if !version_matches {
        Err("clipboard_changed")
    } else if !focused {
        Err("target_unavailable")
    } else {
        Ok(())
    }
}

enum PasteAttempt {
    Wait(Duration),
    Posted(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinnedPasteSession {
    Clipboard(u64),
    StandaloneTranslation(u64),
}

fn pinned_paste_session_for(
    window: &WindowState,
    kind: nami::model::WindowKind,
) -> Option<PinnedPasteSession> {
    match kind {
        nami::model::WindowKind::Clipboard => {
            if window.clipboard_visible && window.clipboard_pinned && !window.records_editor_open {
                Some(PinnedPasteSession::Clipboard(window.records_session))
            } else {
                None
            }
        }
        nami::model::WindowKind::Translation => {
            if window.standalone_translation_visible && window.translation_pinned {
                Some(PinnedPasteSession::StandaloneTranslation(
                    window.standalone_focus,
                ))
            } else {
                None
            }
        }
    }
}

pub(super) fn window_focused_for_paste(window: &tauri::Window) -> bool {
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        platform::is_window_foreground(window)
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    {
        platform::capabilities().native_history && window.is_focused().unwrap_or(false)
    }
}

#[derive(Clone, Copy)]
struct PasteFocusReturn {
    session: PinnedPasteSession,
    operation: u64,
    activation: u64,
}

impl PasteFocusReturn {
    fn still_owned(self, window: &WindowState, operation: u64, activation: u64) -> bool {
        let kind = match self.session {
            PinnedPasteSession::Clipboard(_) => nami::model::WindowKind::Clipboard,
            PinnedPasteSession::StandaloneTranslation(_) => nami::model::WindowKind::Translation,
        };
        pinned_paste_session_for(window, kind) == Some(self.session)
            && self.operation == operation
            && self.activation == activation
    }
}

pub(crate) fn authorize(window: &Webview, labels: &[&str]) -> Result<(), String> {
    if labels.contains(&window.label()) {
        Ok(())
    } else {
        Err("permission_denied".into())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    capabilities: platform::Capabilities,
    locale: String,
    appearance: nami::model::AppearanceMode,
    theme: nami::theme::ThemeId,
    wallpapers: Vec<crate::wallpaper::WallpaperItem>,
    active_wallpaper_id: Option<String>,
    window_opacity: u8,
    window_position_mode: nami::model::WindowPositionMode,
    launch_at_login: bool,
    show_in_menu_bar: bool,
    menu_bar_icon: nami::model::MenuBarIcon,
    show_recent_copy_in_menu_bar: bool,
    onboarding_completed: bool,
    accessibility: bool,
    screen_recording: bool,
    full_disk_access: bool,
    shortcut_errors: Vec<String>,
    shortcuts_disabled: bool,
    translation_engine: String,
    translation_preferences: crate::translation::Preferences,
    #[serde(skip_serializing_if = "Option::is_none")]
    apple_languages: Option<&'static [crate::translation::Language]>,
    storage_error: Option<String>,
    clipboard_capture_enabled: bool,
    clipboard_recording_types: nami::clipboard::RecordingTypes,
    clipboard_binding: Option<crate::shortcuts::KeyBinding>,
    clipboard_shortcut_enabled: bool,
    clipboard_controls: crate::clipboard_preferences::ClipboardControls,
    bookmark_groups: Vec<nami::clipboard::BookmarkGroup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    initial_settings_page: Option<String>,
    window: WindowState,
}

#[tauri::command]
pub fn app_snapshot(window: Webview, app: AppHandle) -> Result<Snapshot, String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let clipboard_shortcut = nami::lock_or_recover(&state.clipboard_shortcut).clone();
    let is_settings = window.label() == "settings";
    let initial_settings_page = if is_settings {
        nami::lock_or_recover(&state.pending_settings_page).take()
    } else {
        None
    };
    let capabilities = platform::capabilities();
    // Skip probing Apple Translation languages for the standalone macOS clipboard list view;
    // translation/settings/detail views trigger lazy warmup on demand.
    let needs_apple_languages = capabilities.apple_translation
        && !(capabilities.native_history && window.label() == "clipboard");
    let apple_languages = needs_apple_languages.then(|| crate::translation::languages("apple"));
    let snapshot = Snapshot {
        capabilities,
        locale: nami::lock_or_recover(&state.locale).clone(),
        appearance: *nami::lock_or_recover(&state.appearance),
        theme: *nami::lock_or_recover(&state.theme),
        wallpapers: nami::lock_or_recover(&state.wallpapers).clone(),
        active_wallpaper_id: nami::lock_or_recover(&state.active_wallpaper_id).clone(),
        window_opacity: state.window_opacity.load(Ordering::SeqCst),
        window_position_mode: *nami::lock_or_recover(&state.window_position_mode),
        launch_at_login: if is_settings {
            platform::launch_at_login_enabled()
        } else {
            false
        },
        show_in_menu_bar: state.show_in_menu_bar.load(Ordering::SeqCst),
        menu_bar_icon: *nami::lock_or_recover(&state.menu_bar_icon),
        show_recent_copy_in_menu_bar: state.show_recent_copy_in_menu_bar.load(Ordering::SeqCst),
        onboarding_completed: state.onboarding_completed.load(Ordering::SeqCst),
        accessibility: is_settings && platform::accessibility(),
        screen_recording: is_settings && platform::screen_recording(),
        full_disk_access: is_settings && platform::full_disk_access(),
        shortcut_errors: nami::lock_or_recover(&state.shortcut_errors).clone(),
        shortcuts_disabled: state.shortcuts_disabled.load(Ordering::SeqCst),
        translation_engine: nami::lock_or_recover(&state.translation_engine).clone(),
        translation_preferences: nami::lock_or_recover(&state.translation_preferences).clone(),
        apple_languages,
        storage_error: nami::lock_or_recover(&state.storage_error).clone(),
        clipboard_capture_enabled: state.clipboard_enabled.load(Ordering::SeqCst),
        clipboard_recording_types: *nami::lock_or_recover(&state.clipboard_recording_types),
        clipboard_binding: clipboard_shortcut.binding,
        clipboard_shortcut_enabled: clipboard_shortcut.enabled,
        clipboard_controls: nami::lock_or_recover(&state.clipboard_options).controls(),
        bookmark_groups: nami::lock_or_recover(&state.bookmark_groups).clone(),
        initial_settings_page,
        window: nami::lock_or_recover(&state.windows).clone(),
    };
    Ok(snapshot)
}

const ON_MAIN_TIMEOUT: Duration = Duration::from_secs(5);

async fn await_main_thread<T>(
    receiver: tokio::sync::oneshot::Receiver<T>,
    timeout: Duration,
) -> Result<T, String> {
    match tokio::time::timeout(timeout, receiver).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(_)) => Err("main_thread_unavailable".into()),
        Err(_) => Err("main_thread_timeout".into()),
    }
}

pub(crate) async fn on_main<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce(AppHandle) -> T + Send + 'static,
) -> Result<T, String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let owned = app.clone();
    app.run_on_main_thread(move || {
        let _ = sender.send(f(owned));
    })
    .map_err(|_| "main_thread_unavailable")?;
    await_main_thread(receiver, ON_MAIN_TIMEOUT).await
}

mod clipboard_delivery;
mod clipboard_detail;
mod clipboard_records;
mod settings;
mod translation;
mod window;

pub use clipboard_delivery::*;
pub use clipboard_detail::*;
pub use clipboard_records::*;
pub use settings::*;
pub use translation::*;
pub use window::*;

#[cfg(test)]
mod tests;
