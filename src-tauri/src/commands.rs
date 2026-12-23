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

#[tauri::command]
pub async fn menu_bar_icon_set(
    window: Webview,
    app: AppHandle,
    icon: nami::model::MenuBarIcon,
) -> Result<nami::model::MenuBarIcon, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().menu_bar_toggle {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let previous = *nami::lock_or_recover(&state.menu_bar_icon);
    let stored = icon.as_str().to_owned();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("show_in_menu_bar", &stored)
    })
    .await?;
    let visible = icon.is_visible();
    *nami::lock_or_recover(&state.menu_bar_icon) = icon;
    state.show_in_menu_bar.store(visible, Ordering::SeqCst);
    state.tray_title_generation.fetch_add(1, Ordering::SeqCst);
    let recent_title = if visible && state.show_recent_copy_in_menu_bar.load(Ordering::SeqCst) {
        crate::clipboard_runtime::database_read(&app, |db| {
            db.clipboard_latest_unpinned_text_summary()
        })
        .await
        .ok()
        .flatten()
        .as_deref()
        .and_then(crate::tray_menu::format_recent_copy_title)
    } else {
        None
    };
    let applied = on_main(&app, move |app| {
        crate::tray_menu::apply_icon_mode(&app, icon)?;
        if visible {
            crate::tray_menu::apply_recent_copy_title(&app, recent_title.as_deref())?;
        }
        Ok(())
    })
    .await
    .and_then(|result| result);
    if let Err(error) = applied {
        *nami::lock_or_recover(&state.menu_bar_icon) = previous;
        state
            .show_in_menu_bar
            .store(previous.is_visible(), Ordering::SeqCst);
        let rollback = previous.as_str().to_owned();
        let _ = crate::clipboard_runtime::database(&app, move |database| {
            database.preference_set("show_in_menu_bar", &rollback)
        })
        .await;
        return Err(error);
    }
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("menu_bar_icon_changed", icon)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(icon)
}

#[tauri::command]
pub async fn show_recent_copy_in_menu_bar_set(
    window: Webview,
    app: AppHandle,
    enabled: bool,
) -> Result<bool, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().menu_bar_toggle {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let previous = state.show_recent_copy_in_menu_bar.load(Ordering::SeqCst);
    let stored = enabled.to_string();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("show_recent_copy_in_menu_bar", &stored)
    })
    .await?;
    state
        .show_recent_copy_in_menu_bar
        .store(enabled, Ordering::SeqCst);
    state.tray_title_generation.fetch_add(1, Ordering::SeqCst);
    let title = if enabled && state.show_in_menu_bar.load(Ordering::SeqCst) {
        crate::clipboard_runtime::database_read(&app, |db| {
            db.clipboard_latest_unpinned_text_summary()
        })
        .await?
        .as_deref()
        .and_then(crate::tray_menu::format_recent_copy_title)
    } else {
        None
    };
    let applied = on_main(&app, move |app| {
        crate::tray_menu::apply_recent_copy_title(&app, title.as_deref())
    })
    .await
    .and_then(|result| result);
    if let Err(error) = applied {
        state
            .show_recent_copy_in_menu_bar
            .store(previous, Ordering::SeqCst);
        let rollback = previous.to_string();
        let _ = crate::clipboard_runtime::database(&app, move |database| {
            database.preference_set("show_recent_copy_in_menu_bar", &rollback)
        })
        .await;
        return Err(error);
    }
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("show_recent_copy_in_menu_bar_changed", enabled)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(enabled)
}

#[tauri::command]
pub async fn launch_at_login_set(
    window: Webview,
    app: AppHandle,
    enabled: bool,
) -> Result<bool, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().launch_at_login {
        return Err("platform_unavailable".into());
    }
    let actual = on_main(&app, move |_| platform::set_launch_at_login(enabled)).await??;
    let _ = crate::clipboard_runtime::database(&app, |database| {
        database.preference_set("launch_at_login_initialized", "true")
    })
    .await;
    let _ = app.emit("launch_at_login_changed", actual);
    Ok(actual)
}

#[tauri::command]
pub fn window_show(
    window: Webview,
    app: AppHandle,
    target: String,
    page: Option<String>,
) -> Result<(), String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    if target == "settings" {
        return crate::records_runtime::open_settings_page(&app, page.as_deref());
    }
    windows::show(&app, &target)
}

#[tauri::command]
pub fn window_hide(window: Webview, app: AppHandle, region: String) -> Result<(), String> {
    if region == "settings" {
        authorize(&window, &["settings"])?;
        return windows::request_settings_close(&app);
    } else if region == "translation" {
        authorize(&window, &["translation"])?;
    } else if region == "clipboard" {
        authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    } else {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    if region == "clipboard" {
        state.image_text_operation.fetch_add(1, Ordering::SeqCst);
        state.operation.fetch_add(1, Ordering::SeqCst);
    }
    windows::hide(&app, &region)
}

#[tauri::command]
pub fn settings_ready(window: Webview, app: AppHandle, height: Option<f64>) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    windows::mark_settings_ready(&app, height)
}

#[tauri::command]
pub fn settings_resize_height(window: Webview, app: AppHandle, height: f64) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    windows::resize_settings_height(&app, height)
}

#[tauri::command]
pub fn clipboard_ready(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    windows::mark_clipboard_ready(&app)
}

#[tauri::command]
pub fn settings_close_complete(
    window: Webview,
    app: AppHandle,
    allow_close: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let was_closing = state.settings_closing.swap(false, Ordering::SeqCst);
    state
        .settings_close_generation
        .fetch_add(1, Ordering::SeqCst);
    if allow_close && was_closing {
        windows::hide(&app, "settings")?;
    }
    Ok(())
}

#[tauri::command]
pub async fn translation_copy(
    window: Webview,
    app: AppHandle,
    scope: nami::model::TranslationScope,
    part: String,
    source_text: Option<String>,
) -> Result<(), String> {
    authorize(&window, &["translation"])?;
    if scope != nami::model::TranslationScope::Standalone {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let text = on_main(&app, move |app| {
        let state = app.state::<AppState>();
        let slot = state.translation_slot(scope);
        let text = if part == "source" {
            if let Some(text) = source_text.filter(|value| !value.is_empty()) {
                nami::translation::validate_text(&text)?;
                text
            } else {
                let pending = nami::lock_or_recover(&slot.pending);
                let completed = nami::lock_or_recover(&slot.completed);
                pending
                    .as_ref()
                    .map(|draft| draft.output.text.clone())
                    .or_else(|| completed.as_ref().map(|item| item.text.clone()))
                    .ok_or("invalid_argument")?
            }
        } else {
            let pending = nami::lock_or_recover(&slot.pending);
            if let Some(pending) = pending.as_ref() {
                if pending.revision != slot.revision() {
                    return Err("invalid_argument".into());
                }
                pending
                    .copy_part(&part)
                    .ok_or("invalid_argument")?
                    .to_owned()
            } else {
                let completed = nami::lock_or_recover(&slot.completed);
                let output = completed.as_ref().ok_or("invalid_argument")?;
                translation_copy_part(output, &part)
                    .ok_or("invalid_argument")?
                    .to_owned()
            }
        };
        let version = platform::write_text(&text).map_err(|(code, _)| code.to_owned())?;
        state.clipboard_version.store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(
            &app,
            crate::tray_menu::format_recent_copy_title(&text).as_deref(),
        );
        Ok::<_, String>(text)
    })
    .await??;
    let state = app.state::<AppState>();
    if crate::clipboard_runtime::should_persist_internal_text_copy(&state, &text) {
        match crate::clipboard_runtime::database(&app, move |db| {
            db.clipboard_insert_translation_copy(text)
        })
        .await
        {
            Ok(()) => {
                crate::clipboard_preferences::enforce_history_live_capture_locked(&app).await;
                let _ = crate::clipboard_runtime::changed_without_tray_sync(&app);
            }
            Err(error) => eprintln!("Nami clipboard history after translation copy: {error}"),
        }
    }
    Ok(())
}

fn translation_copy_part<'a>(
    record: &'a nami::model::TranslationOutput,
    part: &str,
) -> Option<&'a str> {
    match part {
        "source" => Some(record.text.as_str()),
        "primary" => record.translations.first().map(String::as_str),
        "secondary" => record
            .translations
            .get(1)
            .filter(|text| !text.is_empty())
            .or_else(|| record.translations.first())
            .map(String::as_str),
        _ => None,
    }
}

#[tauri::command]
pub fn window_start_drag(window: Webview) -> Result<(), String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    windows::start_window_drag(&window.window())
}

#[tauri::command]
pub fn window_pin(
    window: Webview,
    app: AppHandle,
    region: String,
    pinned: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    match region.as_str() {
        "translation" => {
            authorize(&window, &["translation"])?;
            nami::lock_or_recover(&state.windows).translation_pinned = pinned;
            windows::update_translation_level(&app)
        }
        "clipboard" => {
            authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
            nami::lock_or_recover(&state.windows).clipboard_pinned = pinned;
            windows::update_translation_level(&app)
        }
        _ => Err("invalid_argument".into()),
    }
}

pub(crate) fn restore_record_focus(
    app: &AppHandle,
    record_id: Option<String>,
) -> Result<(), String> {
    let view = app
        .get_webview("clipboard")
        .or_else(|| app.get_webview("clipboard-detail"))
        .ok_or("window_unavailable")?;
    windows::focus_records(app)?;
    view.emit("clipboard_focus_requested", record_id)
        .map_err(|_| "event_emit".into())
}

#[tauri::command]
pub fn records_details_toggle(
    window: Webview,
    app: AppHandle,
    record_id: Option<String>,
    return_focus: Option<bool>,
    from_hover: Option<bool>,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if record_id
        .as_ref()
        .is_some_and(|id| id.is_empty() || id.len() > 160)
    {
        return Err("invalid_argument".into());
    }
    if from_hover == Some(true) && !windows::pointer_inside_clipboard_list(&app) {
        return Ok(());
    }
    windows::toggle_record_details(&app, record_id)?;
    let detail_visible =
        nami::lock_or_recover(&app.state::<AppState>().windows).clipboard_detail_visible;
    if !detail_visible {
        app.state::<AppState>().link_preview.cancel_detail();
    }
    if return_focus == Some(true) {
        let target = {
            let regions = app.state::<AppState>();
            let regions = nami::lock_or_recover(&regions.windows);
            (regions.clipboard_visible && !regions.clipboard_detail_visible)
                .then(|| regions.clipboard_detail_id.clone())
        };
        if let Some(target) = target {
            return restore_record_focus(&app, target);
        }
    }
    Ok(())
}

#[tauri::command]
pub fn clipboard_details_select(
    window: Webview,
    app: AppHandle,
    record_id: Option<String>,
    browsing: Option<bool>,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if record_id
        .as_ref()
        .is_some_and(|id| id.is_empty() || id.len() > 160)
    {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let (changed, state_changed) = {
        let mut regions = nami::lock_or_recover(&state.windows);
        if !regions.clipboard_visible
            || regions.records_editor_open
            || state.records_dirty.load(Ordering::SeqCst)
        {
            return Err("cancelled".into());
        }
        let prev_browsing = regions.records_browsing;
        if let Some(browsing) = browsing {
            regions.records_browsing = browsing;
        } else if !regions.records_browsing {
            return Ok(());
        }
        let changed = regions.clipboard_detail_id != record_id;
        regions.select_clipboard_detail(record_id);
        let state_changed = changed || regions.records_browsing != prev_browsing;
        (changed, state_changed)
    };
    if changed {
        state.link_preview.cancel_detail();
        state
            .enlarged_preview_operation
            .fetch_add(1, Ordering::SeqCst);
        if platform::enlarged_qr_visible() {
            let _ = app.run_on_main_thread(platform::hide_enlarged_qr);
        }
    }
    if state_changed {
        windows::emit_state(&app)
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForwardedClipboardKey {
    pub event_type: String,
    pub key: String,
    pub code: String,
    pub meta_key: bool,
    pub ctrl_key: bool,
    pub alt_key: bool,
    pub shift_key: bool,
    pub repeat: bool,
    pub focus_clipboard: bool,
}

#[tauri::command]
pub fn clipboard_key_forward(
    window: Webview,
    app: AppHandle,
    event: ForwardedClipboardKey,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !matches!(event.event_type.as_str(), "keydown" | "keyup")
        || event.key.is_empty()
        || event.key.len() > 32
        || event.code.len() > 32
    {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    {
        let regions = nami::lock_or_recover(&state.windows);
        let is_modifier_release = event.event_type == "keyup"
            && matches!(event.key.as_str(), "Meta" | "Control" | "Alt" | "Shift");
        if !regions.clipboard_visible || (regions.records_editor_open && !is_modifier_release) {
            return Ok(());
        }
    }
    let Some(view) = app.get_webview("clipboard") else {
        return Ok(());
    };
    if event.focus_clipboard {
        windows::focus_records(&app)?;
    }
    view.emit("clipboard_key_forwarded", &event)
        .map_err(|_| "event_emit".into())
}

#[tauri::command]
pub fn clipboard_note_open(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    {
        let regions = nami::lock_or_recover(&state.windows);
        if !regions.clipboard_visible
            || regions.records_editor_open
            || state.records_dirty.load(Ordering::SeqCst)
        {
            return Err("cancelled".into());
        }
    }
    let view = app
        .get_webview("clipboard")
        .or_else(|| app.get_webview("clipboard-detail"))
        .ok_or("window_unavailable")?;
    view.emit("clipboard_note_requested", record_id)
        .map_err(|_| "event_emit")?;
    windows::focus_records(&app)
}

#[tauri::command]
pub fn records_editor_set(
    window: Webview,
    app: AppHandle,
    dirty: bool,
    open: Option<bool>,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    state.records_dirty.store(dirty, Ordering::SeqCst);
    if let Some(open) = open {
        if open {
            state
                .enlarged_preview_operation
                .fetch_add(1, Ordering::SeqCst);
            if platform::enlarged_qr_visible() {
                let _ = app.run_on_main_thread(platform::hide_enlarged_qr);
            }
        }
        *nami::lock_or_recover(&state.records_editor_view) = if open {
            Some(window.label().to_owned())
        } else {
            None
        };
        let mut regions = nami::lock_or_recover(&state.windows);
        if regions.records_editor_open != open {
            regions.records_editor_open = open;
            drop(regions);
            windows::emit_state(&app)?;
        }
    }
    Ok(())
}

#[tauri::command]
pub fn records_navigation_resolve(
    window: Webview,
    app: AppHandle,
    proceed: bool,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    crate::records_runtime::resolve_navigation(&app, proceed)
}

#[tauri::command]
pub fn records_editor_escape(window: Webview, app: AppHandle) -> Result<bool, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    if !nami::lock_or_recover(&state.windows).records_editor_open {
        return Ok(false);
    }
    let preferred_view = nami::lock_or_recover(&state.records_editor_view).clone();
    let view = preferred_view
        .as_deref()
        .and_then(|label| app.get_webview(label))
        .or_else(|| app.get_webview("clipboard"))
        .or_else(|| app.get_webview("clipboard-detail"))
        .ok_or("window_unavailable")?;
    view.emit("records_escape_requested", ())
        .map_err(|_| "event_emit")?;
    windows::focus_records_view(&app, preferred_view.as_deref())?;
    Ok(true)
}

#[tauri::command]
pub fn clipboard_detail_mode_exit(window: Webview, app: AppHandle) -> Result<bool, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let exited_translate = {
        let mut regions = nami::lock_or_recover(&state.windows);
        if regions.records_editor_open
            || state.records_dirty.load(Ordering::SeqCst)
            || !regions.has_clipboard_detail_mode()
        {
            return Ok(false);
        }
        regions.clear_clipboard_detail_modes()
    };
    state.image_text_operation.fetch_add(1, Ordering::SeqCst);
    if exited_translate {
        state.clipboard_side_translation.clear();
        nami::lock_or_recover(&state.clipboard_translation).take();
    }
    windows::emit_state(&app)?;
    Ok(true)
}

#[tauri::command]
pub fn clipboard_detail_view_cycle(window: Webview, app: AppHandle) -> Result<bool, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let can_cycle = {
        let regions = nami::lock_or_recover(&state.windows);
        regions.clipboard_visible
            && regions.clipboard_detail_visible
            && !regions.records_editor_open
    };
    if !can_cycle {
        return Ok(false);
    }
    let Some(view) = app.get_webview("clipboard-detail") else {
        return Ok(false);
    };
    view.emit("clipboard_detail_view_cycle", ())
        .map_err(|_| "event_emit".to_owned())?;
    Ok(true)
}

#[tauri::command]
pub fn clipboard_detail_derived_set(
    window: Webview,
    app: AppHandle,
    active: bool,
) -> Result<bool, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let changed = {
        let mut regions = nami::lock_or_recover(&state.windows);
        regions.set_clipboard_detail_derived(active)
    };
    if changed {
        windows::emit_state(&app)?;
    }
    Ok(changed)
}

#[tauri::command]
pub fn clipboard_detail_action_trigger(
    window: Webview,
    app: AppHandle,
    action: String,
) -> Result<bool, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !matches!(action.as_str(), "copy" | "paste" | "pageUp" | "pageDown") {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let can_trigger = {
        let regions = nami::lock_or_recover(&state.windows);
        regions.clipboard_visible
            && regions.clipboard_detail_visible
            && !regions.records_editor_open
    };
    if !can_trigger {
        return Ok(false);
    }
    let Some(view) = app.get_webview("clipboard-detail") else {
        return Ok(false);
    };
    view.emit("clipboard_detail_action", action)
        .map_err(|_| "event_emit".to_owned())?;
    Ok(true)
}

#[tauri::command]
pub fn clipboard_feedback_emit(
    window: Webview,
    app: AppHandle,
    kind: String,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    const ALLOWED: &[&str] = &[
        "copied",
        "pasted",
        "copiedOcr",
        "pastedOcr",
        "copiedFileContent",
        "pastedFileContent",
        "copiedPreviewImage",
        "pastedPreviewImage",
        "copiedTranslation",
        "pastedTranslation",
        "copiedSource",
        "pastedSource",
        "copiedJsonPretty",
        "pastedJsonPretty",
        "copiedJsonMinified",
        "pastedJsonMinified",
        "copiedXmlPretty",
        "pastedXmlPretty",
        "copiedXmlMinified",
        "pastedXmlMinified",
        "copiedDecoded",
        "pastedDecoded",
        "copiedPlainText",
        "pastedPlainText",
        "copyFileMissing",
        "copyFileDenied",
        "copyFileTooLarge",
        "copyImageMissing",
        "copyNoText",
        "previewUnavailable",
        "copyFailed",
        "pasteNoText",
        "pasteFailed",
        "actionFailed",
    ];
    if !ALLOWED.contains(&kind.as_str()) {
        return Err("invalid_argument".into());
    }
    emit_clipboard_feedback(&app, &window, &kind);
    Ok(())
}

#[tauri::command]
pub fn clipboard_detail_mode_forget(
    window: Webview,
    app: AppHandle,
    record_ids: Vec<String>,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if record_ids.len() > 64 || record_ids.iter().any(|id| id.is_empty() || id.len() > 160) {
        return Err("invalid_argument".into());
    }
    if record_ids.is_empty() {
        return Ok(());
    }
    let state = app.state::<AppState>();
    let (changed, exited_translate) = {
        let mut regions = nami::lock_or_recover(&state.windows);
        regions.forget_clipboard_detail_translate_modes(&record_ids)
    };
    if exited_translate {
        state.clipboard_side_translation.clear();
    }
    {
        let mut pending = nami::lock_or_recover(&state.clipboard_translation);
        if pending
            .as_ref()
            .is_some_and(|context| record_ids.iter().any(|id| id == &context.record_id))
        {
            pending.take();
        }
    }
    if changed {
        windows::emit_state(&app)?;
    }
    Ok(())
}

#[tauri::command]
pub fn clipboard_width_set(
    window: Webview,
    app: AppHandle,
    width: f64,
    initialize: bool,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    windows::resize_clipboard(&app, width, initialize)
}

#[tauri::command]
pub async fn locale_set(window: Webview, app: AppHandle, locale: String) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !["zh-CN", "en"].contains(&locale.as_str()) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let stored = locale.clone();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("ui_locale", &stored)
    })
    .await?;
    *nami::lock_or_recover(&state.locale) = locale.clone();
    on_main(&app, |app| {
        crate::tray_menu::sync(&app);
        windows::sync_settings_title(&app);
    })
    .await?;
    for label in crate::ALL_WEBVIEWS {
        if let Some(window) = app.get_webview(label) {
            window
                .emit("locale_changed", &locale)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn appearance_set(
    window: Webview,
    app: AppHandle,
    mode: nami::model::AppearanceMode,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let stored = mode.as_str().to_owned();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("appearance", &stored)
    })
    .await?;
    *nami::lock_or_recover(&state.appearance) = mode;
    on_main(&app, move |app| {
        platform::apply_app_appearance(mode);
        windows::sync_settings_background(&app);
    })
    .await?;
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("appearance_changed", mode)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

fn emit_wallpaper_state_to(
    app: &AppHandle,
    state: &AppState,
    labels: &[&str],
) -> Result<(), String> {
    let payload = crate::wallpaper::WallpaperStatePayload {
        wallpapers: nami::lock_or_recover(&state.wallpapers).clone(),
        active_wallpaper_id: nami::lock_or_recover(&state.active_wallpaper_id).clone(),
    };
    for label in labels {
        if let Some(view) = app.get_webview(label) {
            view.emit("wallpaper_state_changed", &payload)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

fn emit_wallpaper_state(app: &AppHandle, state: &AppState) -> Result<(), String> {
    emit_wallpaper_state_to(app, state, crate::ALL_WEBVIEWS)
}

async fn activate_builtin_theme(
    app: &AppHandle,
    state: &AppState,
    theme: nami::theme::ThemeId,
) -> Result<(), String> {
    let next_opacity = {
        let map = nami::lock_or_recover(&state.theme_opacities);
        nami::theme::opacity_for_builtin(&map, theme)
    };
    let stored = theme.as_str().to_owned();
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&[
            ("theme", stored),
            ("active_wallpaper", String::new()),
            ("window_opacity", next_opacity.to_string()),
        ])
    })
    .await?;
    *nami::lock_or_recover(&state.theme) = theme;
    *nami::lock_or_recover(&state.active_wallpaper_id) = None;
    state.window_opacity.store(next_opacity, Ordering::SeqCst);
    crate::wallpaper::set_active_wallpaper_path(None);
    nami::theme::set_active_window_opacity(next_opacity);
    let sync_app = app.clone();
    on_main(app, move |_| {
        platform::apply_app_theme(theme);
        crate::windows::sync_theme(&sync_app);
    })
    .await?;
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("theme_changed", theme)
                .map_err(|_| "event_emit")?;
            view.emit("window_opacity_changed", next_opacity)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

async fn activate_wallpaper_runtime(
    app: &AppHandle,
    state: &AppState,
    id: String,
    opacity: u8,
    full_path: std::path::PathBuf,
) -> Result<(), String> {
    *nami::lock_or_recover(&state.active_wallpaper_id) = Some(id);
    state.window_opacity.store(opacity, Ordering::SeqCst);
    nami::theme::set_active_window_opacity(opacity);
    crate::wallpaper::set_active_wallpaper_path(Some(full_path.clone()));
    let _ = tauri::async_runtime::spawn_blocking(move || {
        crate::wallpaper::preload_active_wallpaper_surface(&full_path);
    })
    .await;
    let effective_theme = nami::theme::ThemeId::default();
    let sync_app = app.clone();
    on_main(app, move |_| {
        platform::apply_app_theme(effective_theme);
        crate::windows::sync_theme(&sync_app);
    })
    .await?;
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("window_opacity_changed", opacity)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

async fn stage_wallpaper_file(
    state: &AppState,
    file_path: std::path::PathBuf,
) -> Result<crate::wallpaper::StagedWallpaperPreview, String> {
    let generation = state
        .wallpaper_drop_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let (staged, preview) = tauri::async_runtime::spawn_blocking(move || {
        crate::wallpaper::stage_wallpaper_from_path(&file_path)
    })
    .await
    .map_err(|_| "wallpaper_decode_failed".to_owned())??;
    if state.wallpaper_drop_generation.load(Ordering::SeqCst) == generation {
        *nami::lock_or_recover(&state.staged_wallpaper) = Some(staged);
    }
    Ok(preview)
}

#[tauri::command]
pub async fn theme_set(
    window: Webview,
    app: AppHandle,
    theme: nami::theme::ThemeId,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let was_builtin = *nami::lock_or_recover(&state.theme);
    let had_wallpaper = nami::lock_or_recover(&state.active_wallpaper_id).is_some();
    if was_builtin == theme && !had_wallpaper {
        return Ok(());
    }
    activate_builtin_theme(&app, &state, theme).await?;
    if had_wallpaper {
        emit_wallpaper_state(&app, &state)?;
    }
    Ok(())
}

async fn apply_window_opacity_live(app: &AppHandle, opacity: u8) -> Result<(), String> {
    nami::theme::set_active_window_opacity(opacity);
    if platform::capabilities().native_material {
        let sync_app = app.clone();
        on_main(app, move |_| {
            crate::windows::sync_window_opacity(&sync_app);
        })
        .await?;
    } else {
        for label in ["clipboard", "translation"] {
            if let Some(view) = app.get_webview(label) {
                view.emit("window_opacity_changed", opacity)
                    .map_err(|_| "event_emit")?;
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn window_opacity_preview(
    window: Webview,
    app: AppHandle,
    opacity: u8,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if opacity > nami::theme::MAX_WINDOW_OPACITY {
        return Err("invalid_argument".into());
    }
    apply_window_opacity_live(&app, opacity).await
}

#[tauri::command]
pub async fn window_opacity_set(
    window: Webview,
    app: AppHandle,
    opacity: u8,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if opacity > nami::theme::MAX_WINDOW_OPACITY {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let previous = state.window_opacity.load(Ordering::SeqCst);
    let active_wp_id = nami::lock_or_recover(&state.active_wallpaper_id).clone();

    let is_wallpaper = active_wp_id.is_some();
    if let Some(wp_id) = active_wp_id {
        let updated_manifest = {
            let mut items = nami::lock_or_recover(&state.wallpapers);
            let Some(item) = items.iter_mut().find(|item| item.id == wp_id) else {
                return Err("not_found".into());
            };
            if item.opacity == opacity && previous == opacity {
                None
            } else {
                item.opacity = opacity;
                Some(items.clone())
            }
        };
        let Some(updated_manifest) = updated_manifest else {
            apply_window_opacity_live(&app, opacity).await?;
            return Ok(());
        };
        let wp_dir = crate::wallpaper::wallpaper_dir(&app)?;
        let save_result = tauri::async_runtime::spawn_blocking(move || {
            crate::wallpaper::save_manifest(&wp_dir, &updated_manifest)
        })
        .await
        .map_err(|_| "wallpaper_io_failed".to_owned())
        .and_then(|res| res);
        if let Err(err) = save_result {
            {
                let mut items = nami::lock_or_recover(&state.wallpapers);
                if let Some(item) = items.iter_mut().find(|item| item.id == wp_id) {
                    item.opacity = previous;
                }
            }
            let _ = apply_window_opacity_live(&app, previous).await;
            return Err(err);
        }
    } else {
        let active_builtin = *nami::lock_or_recover(&state.theme);
        let next_map_json = {
            let mut map = nami::lock_or_recover(&state.theme_opacities).clone();
            map.insert(active_builtin.as_str().to_owned(), opacity);
            nami::theme::serialize_theme_opacities(&map)
        };
        let stored = opacity.to_string();
        if let Err(error) = crate::clipboard_runtime::database(&app, move |database| {
            database.preferences_set_batch(&[
                ("theme_opacities", next_map_json),
                ("window_opacity", stored),
            ])
        })
        .await
        {
            let _ = apply_window_opacity_live(&app, previous).await;
            return Err(error);
        }
        nami::lock_or_recover(&state.theme_opacities)
            .insert(active_builtin.as_str().to_owned(), opacity);
    }

    state.window_opacity.store(opacity, Ordering::SeqCst);
    nami::theme::set_active_window_opacity(opacity);
    let native_material = platform::capabilities().native_material;
    if native_material {
        let sync_app = app.clone();
        on_main(&app, move |_| {
            crate::windows::sync_window_opacity(&sync_app);
        })
        .await?;
    }
    let targets: &[&str] = if native_material {
        &["settings"]
    } else {
        crate::ALL_WEBVIEWS
    };
    for label in targets {
        if let Some(view) = app.get_webview(label) {
            view.emit("window_opacity_changed", opacity)
                .map_err(|_| "event_emit")?;
        }
    }
    if is_wallpaper {
        emit_wallpaper_state_to(&app, &state, targets)?;
    }
    Ok(())
}

#[cfg_attr(
    any(not(target_os = "macos"), feature = "portable-ui"),
    allow(dead_code)
)]
pub(crate) fn emit_wallpaper_drop_event<T: serde::Serialize + Clone>(
    app: &AppHandle,
    event: &str,
    payload: T,
) {
    if let Some(view) = app.get_webview("settings") {
        let _ = view.emit(event, payload);
    }
}

#[cfg_attr(
    any(not(target_os = "macos"), feature = "portable-ui"),
    allow(dead_code)
)]
pub(crate) fn finish_native_wallpaper_drop(
    app: AppHandle,
    generation: u64,
    path: std::path::PathBuf,
    owned_temp_dir: Option<std::path::PathBuf>,
) {
    tauri::async_runtime::spawn(async move {
        let cleanup = |dir: Option<std::path::PathBuf>| {
            if let Some(dir) = dir {
                let _ = std::fs::remove_dir_all(dir);
            }
        };
        let state = app.state::<AppState>();
        let is_current = || {
            state.settings_wallpaper_drop_active.load(Ordering::SeqCst)
                && state.wallpaper_drop_generation.load(Ordering::SeqCst) == generation
        };
        if !is_current() {
            cleanup(owned_temp_dir);
            return;
        }
        if nami::lock_or_recover(&state.wallpapers).len() >= crate::wallpaper::MAX_WALLPAPERS {
            cleanup(owned_temp_dir);
            emit_wallpaper_drop_event(&app, "wallpaper_drop_error", "wallpaper_limit");
            return;
        }
        let temp_for_err = owned_temp_dir.clone();
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            crate::wallpaper::stage_wallpaper_from_path_with_temp(&path, owned_temp_dir)
        })
        .await;
        match outcome {
            Ok(Ok((staged, preview))) => {
                if !is_current() {
                    drop(staged);
                    return;
                }
                *nami::lock_or_recover(&state.staged_wallpaper) = Some(staged);
                emit_wallpaper_drop_event(&app, "wallpaper_drop_staged", preview);
            }
            Ok(Err(code)) => {
                if is_current() {
                    emit_wallpaper_drop_event(&app, "wallpaper_drop_error", code);
                }
            }
            Err(_) => {
                cleanup(temp_for_err);
                if is_current() {
                    emit_wallpaper_drop_event(
                        &app,
                        "wallpaper_drop_error",
                        "wallpaper_decode_failed",
                    );
                }
            }
        }
    });
}

#[tauri::command]
pub async fn wallpaper_drop_active_set(
    window: Webview,
    app: AppHandle,
    active: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    state
        .settings_wallpaper_drop_active
        .store(active, Ordering::SeqCst);
    if !active {
        state
            .wallpaper_drop_generation
            .fetch_add(1, Ordering::SeqCst);
        *nami::lock_or_recover(&state.staged_wallpaper) = None;
        platform::release_allocator_memory();
    }
    Ok(())
}

#[tauri::command]
pub async fn wallpaper_pick(
    window: Webview,
    app: AppHandle,
) -> Result<Option<crate::wallpaper::StagedWallpaperPreview>, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    if nami::lock_or_recover(&state.wallpapers).len() >= crate::wallpaper::MAX_WALLPAPERS {
        return Err("wallpaper_limit".into());
    }
    let zh = nami::lock_or_recover(&state.locale).starts_with("zh");
    let parent = window.window();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    on_main(&app, move |_| {
        platform::pick_wallpaper_open_path(&parent, zh, move |result| {
            let _ = sender.send(result);
        })
    })
    .await??;
    let Some(selected) = receiver.await.map_err(|_| "wallpaper_dialog_failed")?? else {
        return Ok(None);
    };
    Ok(Some(stage_wallpaper_file(&state, selected).await?))
}

#[tauri::command]
pub async fn wallpaper_stage_path(
    window: Webview,
    app: AppHandle,
    path: String,
) -> Result<crate::wallpaper::StagedWallpaperPreview, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    if nami::lock_or_recover(&state.wallpapers).len() >= crate::wallpaper::MAX_WALLPAPERS {
        return Err("wallpaper_limit".into());
    }
    stage_wallpaper_file(&state, std::path::PathBuf::from(path)).await
}

#[tauri::command]
pub async fn wallpaper_stage_clear(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    state
        .wallpaper_drop_generation
        .fetch_add(1, Ordering::SeqCst);
    *nami::lock_or_recover(&state.staged_wallpaper) = None;
    platform::release_allocator_memory();
    Ok(())
}

#[tauri::command]
pub async fn wallpaper_commit(
    window: Webview,
    app: AppHandle,
    token: String,
    crop: Option<crate::wallpaper::WallpaperCropRect>,
) -> Result<crate::wallpaper::WallpaperItem, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    if nami::lock_or_recover(&state.wallpapers).len() >= crate::wallpaper::MAX_WALLPAPERS {
        return Err("wallpaper_limit".into());
    }
    state
        .wallpaper_drop_generation
        .fetch_add(1, Ordering::SeqCst);
    let staged = {
        let mut slot = nami::lock_or_recover(&state.staged_wallpaper);
        if slot.as_ref().is_none_or(|item| item.token != token) {
            return Err("wallpaper_stage_missing".into());
        }
        slot.take().unwrap()
    };
    let wp_dir = crate::wallpaper::wallpaper_dir(&app)?;
    let existing = nami::lock_or_recover(&state.wallpapers).clone();
    let wp_dir_for_write = wp_dir.clone();
    let (new_item, next_list, full_path) = tauri::async_runtime::spawn_blocking(move || {
        let item = crate::wallpaper::commit_staged_wallpaper(&wp_dir_for_write, &staged, crop)?;
        let mut list = existing;
        list.push(item.clone());
        if let Err(err) = crate::wallpaper::save_manifest(&wp_dir_for_write, &list) {
            crate::wallpaper::delete_wallpaper_files(&wp_dir_for_write, &item.id);
            return Err(err);
        }
        let full_path = crate::wallpaper::wallpaper_full_path(&wp_dir_for_write, &item.id);
        Ok((item, list, full_path))
    })
    .await
    .map_err(|_| "wallpaper_io_failed".to_owned())??;

    let active_id = new_item.id.clone();
    let next_opacity = new_item.opacity;
    if let Err(err) = crate::clipboard_runtime::database(&app, move |database| {
        database.preferences_set_batch(&[
            ("active_wallpaper", active_id),
            ("window_opacity", next_opacity.to_string()),
        ])
    })
    .await
    {
        let cleanup_dir = wp_dir;
        let cleanup_id = new_item.id.clone();
        let prev_list = nami::lock_or_recover(&state.wallpapers).clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            crate::wallpaper::delete_wallpaper_files(&cleanup_dir, &cleanup_id);
            let _ = crate::wallpaper::save_manifest(&cleanup_dir, &prev_list);
        })
        .await;
        return Err(err);
    }

    *nami::lock_or_recover(&state.wallpapers) = next_list;
    activate_wallpaper_runtime(&app, &state, new_item.id.clone(), next_opacity, full_path).await?;
    emit_wallpaper_state(&app, &state)?;
    platform::release_allocator_memory();
    Ok(new_item)
}

#[tauri::command]
pub async fn wallpaper_select(window: Webview, app: AppHandle, id: String) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !crate::wallpaper::is_valid_wallpaper_id(&id) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let target = nami::lock_or_recover(&state.wallpapers)
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or("not_found")?;
    if nami::lock_or_recover(&state.active_wallpaper_id).as_deref() == Some(id.as_str()) {
        return Ok(());
    }
    let wp_dir = crate::wallpaper::wallpaper_dir(&app)?;
    let full_path = crate::wallpaper::wallpaper_full_path(&wp_dir, &id);
    if !full_path.is_file() {
        return Err("not_found".into());
    }
    let next_opacity = target.opacity;
    let stored_id = id.clone();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preferences_set_batch(&[
            ("active_wallpaper", stored_id),
            ("window_opacity", next_opacity.to_string()),
        ])
    })
    .await?;
    activate_wallpaper_runtime(&app, &state, id, next_opacity, full_path).await?;
    emit_wallpaper_state(&app, &state)?;
    platform::release_allocator_memory();
    Ok(())
}

#[tauri::command]
pub async fn wallpaper_delete(window: Webview, app: AppHandle, id: String) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !crate::wallpaper::is_valid_wallpaper_id(&id) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let (removed_index, next_list) = {
        let items = nami::lock_or_recover(&state.wallpapers);
        let Some(index) = items.iter().position(|item| item.id == id) else {
            return Err("not_found".into());
        };
        let remaining = items
            .iter()
            .filter(|item| item.id != id)
            .cloned()
            .collect::<Vec<_>>();
        (index, remaining)
    };
    let was_active =
        nami::lock_or_recover(&state.active_wallpaper_id).as_deref() == Some(id.as_str());
    let wp_dir = crate::wallpaper::wallpaper_dir(&app)?;
    let list_for_save = next_list.clone();
    let id_for_delete = id.clone();
    let fallback_wallpaper = tauri::async_runtime::spawn_blocking(move || {
        crate::wallpaper::save_manifest(&wp_dir, &list_for_save)?;
        crate::wallpaper::delete_wallpaper_files(&wp_dir, &id_for_delete);
        let fallback = if was_active {
            crate::wallpaper::fallback_wallpaper_after_delete(&list_for_save, removed_index)
                .and_then(|candidate| {
                    let full_path = crate::wallpaper::wallpaper_full_path(&wp_dir, &candidate.id);
                    full_path.is_file().then_some((candidate, full_path))
                })
        } else {
            None
        };
        Ok::<Option<(crate::wallpaper::WallpaperItem, std::path::PathBuf)>, String>(fallback)
    })
    .await
    .map_err(|_| "wallpaper_io_failed".to_owned())??;

    *nami::lock_or_recover(&state.wallpapers) = next_list;
    if was_active {
        if let Some((next_wp, full_path)) = fallback_wallpaper {
            let next_id = next_wp.id.clone();
            let next_opacity = next_wp.opacity;
            let stored_id = next_id.clone();
            crate::clipboard_runtime::database(&app, move |database| {
                database.preferences_set_batch(&[
                    ("active_wallpaper", stored_id),
                    ("window_opacity", next_opacity.to_string()),
                ])
            })
            .await?;
            activate_wallpaper_runtime(&app, &state, next_id, next_opacity, full_path).await?;
        } else {
            activate_builtin_theme(&app, &state, nami::theme::ThemeId::default()).await?;
        }
    }
    emit_wallpaper_state(&app, &state)?;
    platform::release_allocator_memory();
    Ok(())
}

#[tauri::command]
pub async fn window_position_mode_set(
    window: Webview,
    app: AppHandle,
    mode: nami::model::WindowPositionMode,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let stored = mode.as_str().to_owned();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("window_position_mode", &stored)
    })
    .await?;
    *nami::lock_or_recover(&state.window_position_mode) = mode;
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("window_position_mode_changed", mode)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsSectionId {
    ClipboardPasteActions,
    ClipboardDisplayPreview,
    ClipboardWindowSearch,
    StorageRetention,
}

fn is_valid_cleanup_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

async fn reset_clipboard_paste_actions(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let _write = state.shortcut_writes.lock().await;
    let caps = platform::capabilities();
    let entries = crate::clipboard_preferences::paste_actions_reset_entries(caps.clipboard_write);
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&entries)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).apply_paste_actions_reset(caps.clipboard_write);
    crate::clipboard_preferences::publish_controls(app, state);
    Ok(())
}

async fn reset_clipboard_display_preview(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let _write = state.shortcut_writes.lock().await;
    let entries = crate::clipboard_preferences::display_preview_reset_entries();
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&entries)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).apply_display_preview_reset();
    crate::clipboard_preferences::publish_controls(app, state);
    Ok(())
}

async fn reset_clipboard_window_search(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let _write = state.shortcut_writes.lock().await;
    let entries = crate::clipboard_preferences::window_search_reset_entries();
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&entries)
    })
    .await?;
    let default_window_position = nami::model::WindowPositionMode::Mouse;
    *nami::lock_or_recover(&state.window_position_mode) = default_window_position;
    nami::lock_or_recover(&state.clipboard_options).apply_window_search_reset();
    crate::clipboard_preferences::publish_controls(app, state);
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit("window_position_mode_changed", default_window_position);
        }
    }
    Ok(())
}

fn reset_storage_retention_to_policy_without_token_db(
    database: &mut nami::database::HistoryDatabase,
    options: &mut crate::clipboard_preferences::ClipboardOptions,
    target_policy: nami::clipboard::HistoryPolicy,
    image_root: Option<&std::path::Path>,
) -> Result<(), String> {
    if options.history_policy != target_policy {
        let preview =
            database.records_cleanup_preview_with_media(Some(target_policy), image_root)?;
        if preview.count > 0 {
            return Err("clipboard_cleanup_changed".into());
        }
        database.clipboard_cleanup_with_media_info(
            Some(target_policy),
            0,
            Some(&preview.token),
            image_root,
        )?;
    }
    database.preference_set("clipboard_clear_on_quit", "false")?;
    options.apply_storage_retention_reset();
    Ok(())
}

fn reset_storage_retention_without_token_db(
    database: &mut nami::database::HistoryDatabase,
    options: &mut crate::clipboard_preferences::ClipboardOptions,
    image_root: Option<&std::path::Path>,
) -> Result<(), String> {
    reset_storage_retention_to_policy_without_token_db(
        database,
        options,
        nami::clipboard::HistoryPolicy::default(),
        image_root,
    )
}

async fn reset_storage_retention(
    app: &AppHandle,
    state: &AppState,
    cleanup_token: Option<String>,
) -> Result<(), String> {
    let default_policy = nami::clipboard::HistoryPolicy::default();
    let _task_guard = crate::StorageTaskGuard::new(app);
    let _clipboard_write = state.clipboard_writes.lock().await;
    let _shortcut_write = state.shortcut_writes.lock().await;
    if let Some(token) = cleanup_token {
        crate::clipboard_preferences::cleanup_locked(
            app,
            Some(default_policy),
            0,
            false,
            Some(token),
            true,
        )
        .await?;
        crate::clipboard_runtime::database(app, |database| {
            database.preference_set("clipboard_clear_on_quit", "false")
        })
        .await?;
        nami::lock_or_recover(&state.clipboard_options).apply_storage_retention_reset();
    } else {
        let root = crate::clipboard_runtime::image_root(app).ok();
        let mut next_options = nami::lock_or_recover(&state.clipboard_options).clone();
        next_options = crate::clipboard_runtime::database(app, move |database| {
            reset_storage_retention_without_token_db(database, &mut next_options, root.as_deref())?;
            Ok(next_options)
        })
        .await?;
        *nami::lock_or_recover(&state.clipboard_options) = next_options;
    }
    *nami::lock_or_recover(&state.last_heavy_retention_sweep) = None;
    crate::clipboard_preferences::publish_controls(app, state);
    Ok(())
}

#[tauri::command]
pub async fn settings_section_reset(
    window: Webview,
    app: AppHandle,
    section: SettingsSectionId,
    cleanup_token: Option<String>,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if cleanup_token.is_some() && section != SettingsSectionId::StorageRetention {
        return Err("invalid_argument".into());
    }
    if let Some(ref token) = cleanup_token {
        if !is_valid_cleanup_token(token) {
            return Err("invalid_argument".into());
        }
    }
    let state = app.state::<AppState>();
    match section {
        SettingsSectionId::ClipboardPasteActions => {
            reset_clipboard_paste_actions(&app, &state).await
        }
        SettingsSectionId::ClipboardDisplayPreview => {
            reset_clipboard_display_preview(&app, &state).await
        }
        SettingsSectionId::ClipboardWindowSearch => {
            reset_clipboard_window_search(&app, &state).await
        }
        SettingsSectionId::StorageRetention => {
            reset_storage_retention(&app, &state, cleanup_token).await
        }
    }
}

#[tauri::command]
pub fn permission_request(window: Webview, permission: Option<String>) -> Result<bool, String> {
    authorize(&window, &["settings"])?;
    let caps = platform::capabilities();
    match permission.as_deref().unwrap_or("accessibility") {
        "accessibility" => {
            if !caps.accessibility_permission {
                return Err("platform_unavailable".into());
            }
            Ok(platform::request_accessibility())
        }
        "screenRecording" => {
            if !caps.screen_recording_permission {
                return Err("platform_unavailable".into());
            }
            Ok(platform::request_screen_recording(true))
        }
        "fullDiskAccess" => {
            if !caps.full_disk_access_permission {
                return Err("platform_unavailable".into());
            }
            Ok(platform::request_full_disk_access())
        }
        _ => Err("invalid_argument".into()),
    }
}

const PROJECT_GITHUB_URL: &str = "https://github.com/aihaipeng/nami";
const PROJECT_SUPPORT_EMAIL_URL: &str = "mailto:aihaipeng2023@gmail.com";

#[tauri::command]
pub async fn settings_open_github(window: Webview, app: AppHandle) -> Result<(), String> {
    use nami::clipboard::open_target::OpenExecution;
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_open_target {
        return Err("platform_unavailable".into());
    }
    let url = reqwest::Url::parse(PROJECT_GITHUB_URL).map_err(|_| "invalid_argument".to_owned())?;
    on_main(&app, move |_| {
        platform::open_clipboard_target(OpenExecution::Link(url))
    })
    .await?
}

#[tauri::command]
pub async fn settings_open_support_email(window: Webview, app: AppHandle) -> Result<(), String> {
    use nami::clipboard::open_target::OpenExecution;
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_open_target {
        return Err("platform_unavailable".into());
    }
    let url = reqwest::Url::parse(PROJECT_SUPPORT_EMAIL_URL)
        .map_err(|_| "invalid_argument".to_owned())?;
    on_main(&app, move |_| {
        platform::open_clipboard_target(OpenExecution::Email(url))
    })
    .await?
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

#[tauri::command]
pub async fn clipboard_record_use(
    window: Webview,
    app: AppHandle,
    record_id: String,
    action: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    use crate::clipboard_runtime::PayloadMode;
    let mode = match action.as_str() {
        "paste" | "activate" => PayloadMode::Restore {
            plain_text: nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
                .paste_as_plain_text,
        },
        "pastePlain" => PayloadMode::PlainText,
        "pastePaths" => PayloadMode::FilePaths,
        _ => return Err("invalid_argument".into()),
    };
    let operation = on_main(&app, |app| {
        let state = app.state::<AppState>();
        let operation = state.operation.fetch_add(1, Ordering::SeqCst) + 1;
        state.image_text_operation.fetch_add(1, Ordering::SeqCst);
        operation
    })
    .await?;
    let state = app.state::<AppState>();
    let used_id = record_id.clone();
    let write = state.clipboard_writes.lock().await;
    let (payload, skipped_missing) =
        match crate::clipboard_runtime::payload_for_delivery(&app, record_id, mode).await {
            Ok(resolved) => resolved,
            Err(code) if code == "clipboard_file_missing" => {
                emit_clipboard_file_status_changed(&app, Some(&window), &used_id);
                emit_clipboard_feedback(&app, &window, "copyFileMissing");
                return Ok(OperationResult::failed("clipboard_file_missing", None, 0));
            }
            Err(code) if code == "clipboard_file_denied" => {
                emit_clipboard_file_status_changed(&app, Some(&window), &used_id);
                emit_clipboard_feedback(&app, &window, "copyFileDenied");
                return Ok(OperationResult::failed("clipboard_file_denied", None, 0));
            }
            Err(code) if code == "clipboard_image_missing" => {
                emit_clipboard_feedback(&app, &window, "copyImageMissing");
                return Ok(OperationResult::failed("clipboard_image_missing", None, 0));
            }
            Err(error) => {
                emit_clipboard_feedback(&app, &window, "pasteFailed");
                return Err(error);
            }
        };
    if skipped_missing {
        emit_clipboard_file_status_changed(&app, None, &used_id);
    }
    // Transcode TIFF before taking the main thread. PNG bytes are left unchanged.
    let payload =
        tauri::async_runtime::spawn_blocking(move || platform::prepare_image_paste(payload))
            .await
            .map_err(|_| "storage_worker".to_string())?;
    let image_paste = image_history_paste(&payload);
    let feedback_window = window.clone();
    let initial = on_main(&app, move |app| {
        let state = app.state::<AppState>();
        let cancelled = state.operation.load(Ordering::SeqCst) != operation;
        if cancelled {
            return Err((
                OperationResult::failed("cancelled", None, platform::clipboard_version()),
                false,
            ));
        }
        // Fail silently without modifying the clipboard, hiding the window, or promoting
        // the record whenever auto-paste cannot be delivered to a live target.
        let Some(target) = *nami::lock_or_recover(&state.target) else {
            return Err((
                OperationResult::failed("target_unavailable", None, platform::clipboard_version()),
                false,
            ));
        };
        if !platform::accessibility() {
            return Err((
                OperationResult::failed("permission_required", None, platform::clipboard_version()),
                false,
            ));
        }
        if !platform::target_alive(target) {
            return Err((
                OperationResult::failed("target_unavailable", None, platform::clipboard_version()),
                false,
            ));
        }
        let version = match platform::write_clipboard_preverified(&payload) {
            Ok(version) => version,
            Err((code, version)) => {
                return Err((
                    OperationResult::failed(code, version, platform::clipboard_version()),
                    false,
                ))
            }
        };
        state.clipboard_version.store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(
            &app,
            crate::tray_menu::format_recent_copy_title_for_payload(&payload).as_deref(),
        );
        let written_at = std::time::Instant::now();
        let return_session = if platform::capabilities().native_history
            && window.window().is_focused().unwrap_or(false)
        {
            pinned_paste_session_for(
                &nami::lock_or_recover(&state.windows),
                nami::model::WindowKind::Clipboard,
            )
        } else {
            None
        };
        let hid_window = if !nami::lock_or_recover(&state.windows).clipboard_pinned {
            let _ = windows::hide_after_clipboard_use(&app);
            true
        } else {
            false
        };
        if !platform::activate(target) {
            return Err((
                OperationResult::failed(
                    "target_unavailable",
                    Some(version),
                    platform::clipboard_version(),
                ),
                hid_window,
            ));
        }
        Ok((target, version, written_at, return_session, hid_window))
    })
    .await?;
    let should_promote = nami::lock_or_recover(&state.clipboard_options).promote_on_paste;
    let result = finalize_clipboard_use(
        initial,
        write,
        should_promote,
        || promote_pasted_record(&app, used_id),
        |(target, version, written_at, return_session)| {
            deliver_pasted_keys(
                &app,
                target,
                version,
                written_at,
                image_paste,
                operation,
                return_session,
            )
        },
        |result, reveal_window| {
            let app = app.clone();
            async move { reveal_failure(&app, operation, &result, reveal_window).await }
        },
    )
    .await?;
    emit_paste_feedback(&app, &state, &feedback_window, &result);
    Ok(result)
}

fn emit_clipboard_feedback(app: &AppHandle, source_window: &Webview, kind: &str) {
    if source_window.label() == "clipboard" {
        return;
    }
    if let Some(view) = app.get_webview("clipboard") {
        let _ = view.emit("clipboard_feedback", kind);
    }
}

fn emit_clipboard_file_status_changed(
    app: &AppHandle,
    exclude_window: Option<&Webview>,
    record_id: &str,
) {
    let excluded = exclude_window.map(Webview::label);
    for label in crate::CLIPBOARD_WEBVIEWS {
        if excluded == Some(*label) {
            continue;
        }
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit("clipboard_file_status_changed", record_id);
        }
    }
}

fn emit_paste_feedback_with_success(
    app: &AppHandle,
    state: &AppState,
    source_window: &Webview,
    result: &OperationResult,
    success_kind: &'static str,
) {
    let allow_success = nami::lock_or_recover(&state.windows).clipboard_pinned;
    let kind = if result.status == "dispatched" {
        allow_success.then_some(success_kind)
    } else {
        paste_feedback_kind(result, false)
    };
    if let Some(kind) = kind {
        emit_clipboard_feedback(app, source_window, kind);
    }
}

fn emit_paste_feedback(
    app: &AppHandle,
    state: &AppState,
    source_window: &Webview,
    result: &OperationResult,
) {
    emit_paste_feedback_with_success(app, state, source_window, result, "pasted");
}

fn copy_feedback_kind(result: &OperationResult) -> Option<&'static str> {
    if result.copy_status == "current" {
        return Some("copied");
    }
    match result.code {
        Some("cancelled") => None,
        Some("clipboard_file_missing") => Some("copyFileMissing"),
        Some("clipboard_file_denied") => Some("copyFileDenied"),
        Some("clipboard_image_missing") => Some("copyImageMissing"),
        _ => Some("copyFailed"),
    }
}

fn paste_feedback_kind(result: &OperationResult, allow_success: bool) -> Option<&'static str> {
    if result.status == "dispatched" {
        return allow_success.then_some("pasted");
    }
    match result.code {
        Some("cancelled") => None,
        Some("clipboard_file_missing") => Some("copyFileMissing"),
        Some("clipboard_file_denied") => Some("copyFileDenied"),
        Some("clipboard_image_missing") => Some("copyImageMissing"),
        Some("ocr_no_text") => Some("pasteNoText"),
        _ => Some("pasteFailed"),
    }
}

async fn clipboard_record_copy_inner(
    app: &AppHandle,
    record_id: String,
) -> Result<OperationResult, String> {
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    use crate::clipboard_runtime::PayloadMode;
    let operation = on_main(app, |app| {
        let state = app.state::<AppState>();
        let operation = state.operation.fetch_add(1, Ordering::SeqCst) + 1;
        state.image_text_operation.fetch_add(1, Ordering::SeqCst);
        operation
    })
    .await?;
    let state = app.state::<AppState>();
    let write = state.clipboard_writes.lock().await;
    let status_record_id = record_id.clone();
    let (payload, skipped_missing) = match crate::clipboard_runtime::payload_for_delivery(
        app,
        record_id,
        PayloadMode::Restore { plain_text: false },
    )
    .await
    {
        Ok(resolved) => resolved,
        Err(code) if code == "clipboard_file_missing" => {
            return Ok(OperationResult::failed("clipboard_file_missing", None, 0))
        }
        Err(code) if code == "clipboard_file_denied" => {
            return Ok(OperationResult::failed("clipboard_file_denied", None, 0))
        }
        Err(code) if code == "clipboard_image_missing" => {
            return Ok(OperationResult::failed("clipboard_image_missing", None, 0))
        }
        Err(error) => return Err(error),
    };
    if skipped_missing {
        emit_clipboard_file_status_changed(app, None, &status_record_id);
    }
    let payload =
        tauri::async_runtime::spawn_blocking(move || platform::prepare_image_paste(payload))
            .await
            .map_err(|_| "storage_worker".to_string())?;
    let written = on_main(app, move |app| {
        let state = app.state::<AppState>();
        if state.operation.load(Ordering::SeqCst) != operation {
            return Err(OperationResult::failed(
                "cancelled",
                None,
                platform::clipboard_version(),
            ));
        }
        let version = match platform::write_clipboard_preverified(&payload) {
            Ok(version) => version,
            Err((code, version)) => {
                return Err(OperationResult::failed(
                    code,
                    version,
                    platform::clipboard_version(),
                ))
            }
        };
        state.clipboard_version.store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(
            &app,
            crate::tray_menu::format_recent_copy_title_for_payload(&payload).as_deref(),
        );
        Ok(())
    })
    .await?;
    let result = match written {
        Ok(()) => OperationResult {
            status: "dispatched",
            copy_status: "current",
            code: None,
        },
        Err(result) => result,
    };
    drop(write);
    Ok(result)
}

#[tauri::command]
pub async fn clipboard_record_copy(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let missing_record_id = record_id.clone();
    match clipboard_record_copy_inner(&app, record_id).await {
        Ok(result) => {
            if matches!(
                result.code,
                Some("clipboard_file_missing" | "clipboard_file_denied")
            ) {
                emit_clipboard_file_status_changed(&app, Some(&window), &missing_record_id);
            }
            if let Some(kind) = copy_feedback_kind(&result) {
                emit_clipboard_feedback(&app, &window, kind);
            }
            Ok(result)
        }
        Err(error) => {
            emit_clipboard_feedback(&app, &window, "copyFailed");
            Err(error)
        }
    }
}

type PreparedClipboardUse<T> = (T, i64, std::time::Instant, Option<PinnedPasteSession>, bool);

async fn finalize_clipboard_use<
    T,
    PromoteFut: std::future::Future<Output = Result<(), String>>,
    DeliverFut: std::future::Future<Output = Result<OperationResult, String>>,
    RevealFut: std::future::Future<Output = Result<(), String>>,
>(
    initial: Result<PreparedClipboardUse<T>, (OperationResult, bool)>,
    write: tokio::sync::MutexGuard<'_, ()>,
    should_promote: bool,
    promote: impl FnOnce() -> PromoteFut,
    deliver: impl FnOnce((T, i64, std::time::Instant, Option<PinnedPasteSession>)) -> DeliverFut,
    mut reveal: impl FnMut(OperationResult, bool) -> RevealFut,
) -> Result<OperationResult, String> {
    let (target, version, written_at, return_session, hid_window) = match initial {
        Ok(values) => {
            if should_promote {
                if let Err(error) = promote().await {
                    eprintln!("promote_pasted_record failed: {error}");
                }
            }
            values
        }
        Err((result, hid_window)) => {
            if should_promote && result.copy_status == "current" {
                if let Err(error) = promote().await {
                    eprintln!("promote_pasted_record failed: {error}");
                }
            }
            drop(write);
            if !matches!(
                result.code,
                Some(
                    "clipboard_file_missing"
                        | "clipboard_file_denied"
                        | "clipboard_image_missing"
                        | "ocr_no_text"
                )
            ) {
                let reveal_window = !(hid_window && result.copy_status == "current");
                reveal(result.clone(), reveal_window).await?;
            }
            return Ok(result);
        }
    };
    drop(write);
    let result = deliver((target, version, written_at, return_session)).await?;
    let reveal_window = !(hid_window && result.copy_status == "current");
    reveal(result.clone(), reveal_window).await?;
    Ok(result)
}

async fn deliver_pasted_keys(
    app: &AppHandle,
    target: platform::Target,
    version: i64,
    written_at: std::time::Instant,
    image_paste: bool,
    operation: u64,
    return_session: Option<PinnedPasteSession>,
) -> Result<OperationResult, String> {
    let mut activation = None;
    for _ in 0..30 {
        let attempt = on_main(app, move |app| {
            let state = app.state::<AppState>();
            let current = platform::clipboard_version();
            let code = if state.operation.load(Ordering::SeqCst) != operation {
                Some("cancelled")
            } else if current != version {
                Some("clipboard_changed")
            } else if !platform::target_alive(target) {
                Some("target_unavailable")
            } else {
                None
            };
            if let Some(code) = code {
                return Some(Err(OperationResult::failed(code, Some(version), current)));
            }
            if !platform::target_focused(target) {
                return None;
            }
            // Chromium drops an image paste that arrives while its clipboard
            // notice is still in flight. The remainder waits off the main thread.
            let settle = remaining_image_settle(image_paste, written_at.elapsed());
            if !settle.is_zero() {
                return Some(Ok(PasteAttempt::Wait(settle)));
            }
            Some(match platform::paste_keys_down(target, version) {
                Ok(()) => Ok(PasteAttempt::Posted(platform::activation_epoch())),
                Err(code) => Err(OperationResult::failed(
                    code,
                    Some(version),
                    platform::clipboard_version(),
                )),
            })
        })
        .await?;
        match attempt {
            None => tokio::time::sleep(Duration::from_millis(10)).await,
            Some(Err(result)) => return Ok(result),
            Some(Ok(PasteAttempt::Wait(delay))) => tokio::time::sleep(delay).await,
            Some(Ok(PasteAttempt::Posted(epoch))) => {
                activation = Some(epoch);
                break;
            }
        }
    }
    let Some(activation) = activation else {
        return on_main(app, move |_| {
            OperationResult::failed(
                "focus_timeout",
                Some(version),
                platform::clipboard_version(),
            )
        })
        .await;
    };
    // The gap stays off the main thread. Keyup runs even if focus or the
    // clipboard changed while it was waiting.
    tokio::time::sleep(PASTE_KEY_GAP).await;
    let (released, focused, current) = on_main(app, move |_| {
        (
            platform::paste_keys_up(),
            platform::target_focused(target),
            platform::clipboard_version(),
        )
    })
    .await?;
    let result = if let Err(code) = released {
        OperationResult::failed(code, Some(version), current)
    } else {
        match paste_release_result(focused, current == version) {
            Ok(()) => OperationResult {
                status: "dispatched",
                copy_status: "current",
                code: None,
            },
            Err(code) => OperationResult::failed(code, Some(version), current),
        }
    };
    if let Some(session) = return_session.filter(|_| result.status == "dispatched") {
        let handoff = PasteFocusReturn {
            session,
            operation,
            activation,
        };
        // Let the target app consume Cmd+V before reclaiming pinned panel focus.
        tokio::time::sleep(PASTE_FOCUS_RETURN_DELAY).await;
        on_main(app, move |app| {
            let state = app.state::<AppState>();
            let owns_focus = handoff.still_owned(
                &nami::lock_or_recover(&state.windows),
                state.operation.load(Ordering::SeqCst),
                platform::activation_epoch(),
            );
            if owns_focus
                && platform::target_focused(target)
                && platform::clipboard_version() == version
            {
                let result = match session {
                    PinnedPasteSession::Clipboard(_) => windows::focus_records(&app),
                    PinnedPasteSession::StandaloneTranslation(_) => {
                        windows::focus_translation(&app)
                    }
                };
                let _ = result.inspect_err(|error| eprintln!("Nami paste focus return: {error}"));
            }
        })
        .await?;
    }
    Ok(result)
}

async fn promote_pasted_record(app: &AppHandle, id: String) -> Result<(), String> {
    crate::clipboard_runtime::database(app, move |database| database.clipboard_promote(&id))
        .await?;
    crate::clipboard_runtime::changed_without_tray_sync(app)
}

async fn reveal_failure(
    app: &AppHandle,
    operation: u64,
    result: &OperationResult,
    reveal_window: bool,
) -> Result<(), String> {
    if result.status != "failed" || result.code == Some("cancelled") {
        return Ok(());
    }
    let failure = serde_json::json!({ "status": result.status, "copyStatus": result.copy_status, "code": result.code });
    on_main(app, move |app| {
        if app.state::<AppState>().operation.load(Ordering::SeqCst) == operation {
            if reveal_window {
                // Restore the list without recapturing the target or cancelling this operation.
                windows::reveal_clipboard_failure(&app)?;
            }
            if let Some(view) = app
                .get_webview("clipboard")
                .or_else(|| app.get_webview("clipboard-detail"))
            {
                view.emit("clipboard_use_failed", &failure)
                    .map_err(|_| "event_emit")?;
            }
        }
        Ok::<_, String>(())
    })
    .await?
}

#[tauri::command]
pub fn selection_take(
    window: Webview,
    app: AppHandle,
) -> Result<Option<crate::selection::SelectionContext>, String> {
    authorize(&window, &["translation"])?;
    let state = app.state::<AppState>();
    let context = nami::lock_or_recover(&state.selection).take();
    Ok(context)
}

#[tauri::command]
pub fn selection_present(
    window: Webview,
    app: AppHandle,
    presentation_id: u64,
) -> Result<(), String> {
    authorize(&window, &["translation"])?;
    crate::selection::present(&app, presentation_id)
}

#[tauri::command]
pub fn translation_cancel(
    window: Webview,
    app: AppHandle,
    scope: Option<nami::model::TranslationScope>,
    clear_session: Option<bool>,
    lane: Option<nami::model::TranslationLane>,
) -> Result<(), String> {
    authorize(&window, crate::FLOATING_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let scope = scope.unwrap_or(nami::model::TranslationScope::Standalone);
    let slot = state.translation_slot(scope);
    if clear_session.unwrap_or(false) {
        slot.clear();
    } else {
        slot.bump_lane(lane.unwrap_or_default());
    }
    Ok(())
}

async fn store_preferences(
    app: &AppHandle,
    preferences: crate::translation::Preferences,
) -> Result<(), String> {
    let entries = preferences.entries();
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&entries)
    })
    .await
}

fn publish_preferences(
    app: &AppHandle,
    preferences: &crate::translation::Preferences,
) -> Result<(), String> {
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("translation_preferences_changed", preferences)
                .map_err(|_| "event_emit")?;
            view.emit("translation_engine_changed", &preferences.engine)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

// Keep the active key registered until macOS accepts the replacement and storage succeeds.
async fn stage_global_shortcuts(
    app: &AppHandle,
    next: impl IntoIterator<Item = tauri_plugin_global_shortcut::Shortcut>,
) -> Result<Vec<tauri_plugin_global_shortcut::Shortcut>, String> {
    let next: Vec<_> = next.into_iter().collect();
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    on_main(app, move |app| {
        let mut staged = Vec::new();
        for shortcut in next {
            if app.global_shortcut().is_registered(shortcut) {
                continue;
            }
            if app.global_shortcut().register(shortcut).is_err() {
                for shortcut in staged {
                    let _ = app.global_shortcut().unregister(shortcut);
                }
                return Err("shortcut_registration".into());
            }
            staged.push(shortcut);
        }
        Ok(staged)
    })
    .await?
}

fn emit_clipboard_binding_changed(app: &AppHandle) {
    let state = app.state::<AppState>();
    let clipboard = nami::lock_or_recover(&state.clipboard_shortcut).clone();
    let _ = app.emit(
        "clipboard_binding_changed",
        serde_json::json!({
            "binding": clipboard.binding,
            "enabled": clipboard.enabled,
            "shortcutErrors": nami::lock_or_recover(&state.shortcut_errors).clone(),
        }),
    );
}

async fn commit_preferences(
    app: &AppHandle,
    preferences: crate::translation::Preferences,
    engine_changed: bool,
    sync_shortcuts: bool,
) -> Result<(), String> {
    store_preferences(app, preferences.clone()).await?;
    on_main(app, move |app| {
        let state = app.state::<AppState>();
        *nami::lock_or_recover(&state.translation_engine) = preferences.engine.clone();
        *nami::lock_or_recover(&state.translation_preferences) = preferences.clone();
        if engine_changed {
            state.standalone_translation.bump_revision();
            state.clipboard_side_translation.bump_revision();
        }
        publish_preferences(&app, &preferences)?;
        if sync_shortcuts {
            crate::sync_global_shortcuts(&app);
            emit_clipboard_binding_changed(&app);
        }
        Ok(())
    })
    .await?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn translation_preferences_set(
    window: Webview,
    app: AppHandle,
    engine: Option<String>,
    auto_fallback: Option<bool>,
    source_language: Option<String>,
    primary_language: Option<String>,
    secondary_language: Option<String>,
    quick_translate_enabled: Option<bool>,
    screenshot_translate_enabled: Option<bool>,
    autofill_selected_text: Option<bool>,
    window_position_mode: Option<nami::model::WindowPositionMode>,
    result_order: Option<Vec<crate::translation::TranslationResultItem>>,
) -> Result<(), String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    let patch = crate::translation::PreferencePatch {
        engine,
        auto_fallback,
        source_language,
        primary_language,
        secondary_language,
        quick_translate_enabled,
        screenshot_translate_enabled,
        autofill_selected_text,
        window_position_mode,
        result_order,
    };
    if window.label() != "settings" && patch.has_settings_only_fields() {
        return Err("forbidden".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let mut preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    let previous_quick_translate_enabled = preferences.quick_translate_enabled;
    let previous_screenshot_translate_enabled = preferences.screenshot_translate_enabled;
    let engine_changed = preferences.apply(patch)?;
    let sync_shortcuts = preferences.quick_translate_enabled != previous_quick_translate_enabled
        || preferences.screenshot_translate_enabled != previous_screenshot_translate_enabled;
    commit_preferences(&app, preferences, engine_changed, sync_shortcuts).await
}

#[tauri::command]
pub async fn translation_shortcut_set(
    window: Webview,
    app: AppHandle,
    action: String,
    binding: Option<crate::shortcuts::KeyBinding>,
    enabled: Option<bool>,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let mut preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    let shortcut_action = crate::shortcuts::ShortcutAction::parse(&action)?;
    if !shortcut_action.is_customizable() || enabled.is_some() {
        return Err("invalid_argument".into());
    }
    if binding.as_ref().is_some_and(|binding| {
        nami::lock_or_recover(&state.clipboard_options)
            .record_shortcuts
            .conflicts_with_translation(shortcut_action, binding)
    }) {
        return Err("shortcut_clipboard_panel".into());
    }
    let clipboard = nami::lock_or_recover(&state.clipboard_shortcut)
        .binding
        .clone();
    preferences.shortcuts = crate::shortcuts::assign_shortcut(
        &preferences.shortcuts,
        shortcut_action,
        binding,
        clipboard.as_ref(),
    )?;
    if !shortcut_action.is_global() || !platform::capabilities().selection {
        commit_preferences(&app, preferences, false, false).await?;
        return Ok(());
    }
    let next = preferences
        .global_binding(shortcut_action)
        .map(crate::binding_shortcut)
        .transpose()?;
    let staged = stage_global_shortcuts(&app, next).await?;
    if let Err(error) = store_preferences(&app, preferences.clone()).await {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let _ = on_main(&app, move |app| {
            for shortcut in staged {
                let _ = app.global_shortcut().unregister(shortcut);
            }
        })
        .await;
        return Err(error);
    }
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        nami::lock_or_recover(&state.registered_shortcuts).extend(staged);
        *nami::lock_or_recover(&state.translation_preferences) = preferences.clone();
        crate::sync_global_shortcuts(&app);
        publish_preferences(&app, &preferences)?;
        emit_clipboard_binding_changed(&app);
        Ok::<(), String>(())
    })
    .await??;
    Ok(())
}

#[tauri::command]
pub async fn translation_shortcuts_restore(
    window: Webview,
    app: AppHandle,
    general: Option<bool>,
    group: Option<nami::shortcuts::ShortcutRestoreGroup>,
) -> Result<(), String> {
    use crate::shortcuts::{
        clipboard_binding, is_general_window_action, validate_clipboard_binding,
        validate_quick_paste_reservation, ShortcutAction, ShortcutRestoreGroup,
    };
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let primary = platform::capabilities().primary_modifier;
    let current_preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    let current_records = nami::lock_or_recover(&state.clipboard_options)
        .record_shortcuts
        .clone();
    let current_clipboard = nami::lock_or_recover(&state.clipboard_shortcut).clone();

    let mut next_clipboard: Option<crate::ClipboardShortcut> = None;
    let mut sync_globals = false;
    let mut stage_bindings = Vec::new();

    let next_preferences = match group {
        Some(ShortcutRestoreGroup::Global) => {
            if !platform::capabilities().selection {
                return Err("platform_unavailable".into());
            }
            let default_clipboard = clipboard_binding();
            let mut preferences = current_preferences.clone();
            preferences.shortcuts = preferences.shortcuts.restore_actions(
                &[
                    ShortcutAction::OpenTranslation,
                    ShortcutAction::ScreenshotTranslation,
                ],
                primary,
                Some(&default_clipboard),
            )?;
            validate_clipboard_binding(default_clipboard.clone(), &preferences.shortcuts)?;
            validate_quick_paste_reservation(&default_clipboard)?;
            preferences
                .disabled_shortcuts
                .retain(|action| !action.is_global_translation());
            if preferences
                .shortcuts
                .conflicts_with_records(&current_records)
                || current_records.conflicts(&default_clipboard, None)
            {
                return Err("shortcut_clipboard_panel".into());
            }
            stage_bindings.push(crate::binding_shortcut(&default_clipboard)?);
            if let Some(binding) = preferences.global_binding(ShortcutAction::OpenTranslation) {
                stage_bindings.push(crate::binding_shortcut(binding)?);
            }
            if platform::capabilities().screenshot_translation {
                if let Some(binding) =
                    preferences.global_binding(ShortcutAction::ScreenshotTranslation)
                {
                    stage_bindings.push(crate::binding_shortcut(binding)?);
                }
            }
            next_clipboard = Some(crate::ClipboardShortcut {
                binding: Some(default_clipboard),
                enabled: true,
            });
            sync_globals = true;
            preferences
        }
        Some(ShortcutRestoreGroup::Window) | Some(ShortcutRestoreGroup::Records) => {
            // Window and clipboard record shortcuts are fixed to their defaults and always enabled.
            return Ok(());
        }
        None => {
            let general = general.unwrap_or(false);
            let mut preferences = current_preferences.clone();
            preferences.shortcuts = preferences.shortcuts.restore_group(
                general,
                primary,
                current_clipboard.binding.as_ref(),
            )?;
            preferences
                .disabled_shortcuts
                .retain(|action| is_general_window_action(*action) != general);
            if !general {
                sync_globals = true;
            }
            if preferences
                .shortcuts
                .conflicts_with_records(&current_records)
                || current_clipboard
                    .binding
                    .as_ref()
                    .is_some_and(|binding| current_records.conflicts(binding, None))
            {
                return Err("shortcut_clipboard_panel".into());
            }
            if !general && platform::capabilities().selection {
                if let Some(binding) = preferences.global_binding(ShortcutAction::OpenTranslation) {
                    stage_bindings.push(crate::binding_shortcut(binding)?);
                }
                if platform::capabilities().screenshot_translation {
                    if let Some(binding) =
                        preferences.global_binding(ShortcutAction::ScreenshotTranslation)
                    {
                        stage_bindings.push(crate::binding_shortcut(binding)?);
                    }
                }
            }
            preferences
        }
    };

    let json =
        |value: Result<String, serde_json::Error>| value.map_err(|_| "storage_record".to_owned());
    let bindings_json = json(serde_json::to_string(&next_preferences.shortcuts))?;
    let disabled_json = json(serde_json::to_string(&next_preferences.disabled_shortcuts))?;
    let clipboard_json = next_clipboard
        .as_ref()
        .map(|value| json(serde_json::to_string(&value.binding)))
        .transpose()?;

    let staged = stage_global_shortcuts(&app, stage_bindings).await?;
    let saved = crate::clipboard_runtime::database(&app, move |db| {
        db.reset_shortcut_group(&bindings_json, &disabled_json, clipboard_json.as_deref())
    })
    .await;
    let published_clipboard = next_clipboard.clone();
    on_main(&app, move |app| {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let state = app.state::<AppState>();
        if let Err(error) = saved {
            for shortcut in staged {
                let _ = app.global_shortcut().unregister(shortcut);
            }
            return Err(error);
        }
        nami::lock_or_recover(&state.registered_shortcuts).extend(staged);
        if let Some(clipboard) = next_clipboard {
            *nami::lock_or_recover(&state.clipboard_shortcut) = clipboard;
        }
        *nami::lock_or_recover(&state.translation_preferences) = next_preferences.clone();
        if sync_globals {
            crate::sync_global_shortcuts(&app);
        } else {
            crate::tray_menu::sync(&app);
        }
        publish_preferences(&app, &next_preferences)?;
        Ok(())
    })
    .await??;
    if published_clipboard.is_some() || sync_globals {
        emit_clipboard_binding_changed(&app);
    }
    Ok(())
}

#[tauri::command]
pub async fn translation_shortcut_capture(
    window: Webview,
    app: AppHandle,
    active: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    on_main(&app, move |app| {
        #[cfg(target_os = "macos")]
        crate::shortcut_capture::set_active(&app, active);
        app.state::<AppState>()
            .shortcuts_suspended
            .store(active, Ordering::SeqCst);
        crate::sync_global_shortcuts(&app);
        Ok(())
    })
    .await?
}

pub(crate) async fn set_shortcuts_disabled(
    app: &AppHandle,
    disabled: Option<bool>,
) -> Result<bool, String> {
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let next = disabled.unwrap_or_else(|| !state.shortcuts_disabled.load(Ordering::SeqCst));
    on_main(app, move |app| {
        app.state::<AppState>()
            .shortcuts_disabled
            .store(next, Ordering::SeqCst);
        crate::sync_global_shortcuts(&app);
        for label in crate::ALL_WEBVIEWS {
            if let Some(view) = app.get_webview(label) {
                let _ = view.emit("shortcuts_disabled_changed", next);
            }
        }
        Ok::<_, String>(next)
    })
    .await?
}

#[tauri::command]
pub async fn shortcuts_disabled_set(
    window: Webview,
    app: AppHandle,
    disabled: bool,
) -> Result<bool, String> {
    authorize(&window, &["settings"])?;
    set_shortcuts_disabled(&app, Some(disabled)).await
}

#[tauri::command]
pub fn translation_language_settings_open(window: Webview) -> Result<(), String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    platform::open_translation_language_settings()
}

#[tauri::command]
pub async fn translation_engine_set(
    window: Webview,
    app: AppHandle,
    engine: String,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !crate::translation::engine_available(&engine) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let mut preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    preferences.engine = engine.clone();
    store_preferences(&app, preferences.clone()).await?;
    *nami::lock_or_recover(&state.translation_preferences) = preferences;
    *nami::lock_or_recover(&state.translation_engine) = engine.clone();
    state.standalone_translation.bump_revision();
    state.clipboard_side_translation.bump_revision();
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("translation_engine_changed", &engine)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum TranslationRunOutput {
    Complete(Box<crate::model::TranslationOutput>),
    Partial { partial: PartialTranslationView },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartialTranslationView {
    id: String,
    translations: Vec<String>,
    source_language: String,
    errors: Vec<Option<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    target_engines: Vec<String>,
}

const MAX_TRANSLATION_SESSION_CACHE_ENTRIES: usize = 12;
const MAX_TRANSLATION_SESSION_CACHE_BYTES: usize = 256 * 1024;
const TRANSLATION_CACHE_ENTRY_OVERHEAD: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TranslationCacheKey {
    engine: String,
    requested_source: String,
    target: String,
    strategy_version: u32,
    table_format: Option<crate::translation::TableFormat>,
    text: String,
}

#[derive(Clone, Debug)]
struct CachedTargetTranslation {
    translated_text: String,
    actual_engine: String,
    resolved_source: String,
    detections: Vec<nami::model::LanguageDetection>,
}

fn estimate_cache_entry_bytes(key: &TranslationCacheKey, value: &CachedTargetTranslation) -> usize {
    let detections_bytes: usize = value
        .detections
        .iter()
        .map(|item| 32 + item.raw_language.len() + item.language.len())
        .sum();
    TRANSLATION_CACHE_ENTRY_OVERHEAD
        + key.engine.len()
        + key.requested_source.len()
        + key.target.len()
        + key.text.len()
        + value.translated_text.len()
        + value.actual_engine.len()
        + value.resolved_source.len()
        + detections_bytes
}

#[derive(Default)]
pub(crate) struct TranslationSessionCache {
    entries: std::collections::VecDeque<(TranslationCacheKey, CachedTargetTranslation, usize)>,
    total_bytes: usize,
}

impl TranslationSessionCache {
    fn get(&mut self, key: &TranslationCacheKey) -> Option<CachedTargetTranslation> {
        let pos = self
            .entries
            .iter()
            .position(|(existing, _, _)| existing == key)?;
        let entry = self.entries.remove(pos)?;
        let value = entry.1.clone();
        self.entries.push_back(entry);
        Some(value)
    }

    fn insert(&mut self, key: TranslationCacheKey, value: CachedTargetTranslation) {
        let bytes = estimate_cache_entry_bytes(&key, &value);
        if bytes > MAX_TRANSLATION_SESSION_CACHE_BYTES {
            return;
        }
        if let Some(pos) = self
            .entries
            .iter()
            .position(|(existing, _, _)| existing == &key)
        {
            if let Some((_, _, old_bytes)) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
            }
        }
        while self.entries.len() >= MAX_TRANSLATION_SESSION_CACHE_ENTRIES
            || self.total_bytes.saturating_add(bytes) > MAX_TRANSLATION_SESSION_CACHE_BYTES
        {
            let Some((_, _, evicted_bytes)) = self.entries.pop_front() else {
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(evicted_bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.push_back((key, value, bytes));
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

fn cache_target_translation(
    cache: &mut TranslationSessionCache,
    requested_source: &str,
    target: &str,
    table_format: Option<crate::translation::TableFormat>,
    text: &str,
    entry: CachedTargetTranslation,
) {
    let make_key = |source: &str| TranslationCacheKey {
        engine: entry.actual_engine.clone(),
        requested_source: source.to_owned(),
        target: target.to_owned(),
        strategy_version: crate::translation::STRATEGY_VERSION,
        table_format,
        text: text.to_owned(),
    };
    let concrete_source = (requested_source == "auto"
        && !matches!(entry.resolved_source.as_str(), "" | "auto" | "und" | "mul"))
    .then(|| entry.resolved_source.clone());

    cache.insert(make_key(requested_source), entry.clone());
    if let Some(resolved) = concrete_source.as_deref() {
        cache.insert(make_key(resolved), entry);
    }
}

fn lookup_cached_target(
    cache: &mut TranslationSessionCache,
    engine: &str,
    source: &str,
    target: &str,
    table_format: Option<crate::translation::TableFormat>,
    text: &str,
    effective_auto_fallback: bool,
) -> Option<CachedTargetTranslation> {
    let target_owned = target.to_owned();
    let make_key = |candidate: &str| TranslationCacheKey {
        engine: candidate.to_owned(),
        requested_source: source.to_owned(),
        target: target_owned.clone(),
        strategy_version: crate::translation::STRATEGY_VERSION,
        table_format,
        text: text.to_owned(),
    };
    if let Some(hit) = cache.get(&make_key(engine)) {
        return Some(hit);
    }
    if !effective_auto_fallback {
        return None;
    }
    if crate::translation::validate_options(engine, source, std::slice::from_ref(&target_owned))
        .is_ok()
    {
        return None;
    }
    let primary = crate::translation::EngineId::parse(engine)?;
    let fallback = primary.fallback_chain().into_iter().find(|candidate| {
        let code = candidate.as_str();
        code != engine
            && crate::translation::validate_options(
                code,
                source,
                std::slice::from_ref(&target_owned),
            )
            .is_ok()
    })?;
    cache.get(&make_key(fallback.as_str()))
}

fn record_output_in_cache(
    cache: &mut TranslationSessionCache,
    output: &crate::model::TranslationOutput,
    errors: &[Option<String>],
    table_format: Option<crate::translation::TableFormat>,
) {
    for (index, target) in output.target_languages.iter().enumerate() {
        if errors.get(index).is_some_and(Option::is_some) {
            continue;
        }
        let Some(translated_text) = output
            .translations
            .get(index)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        let actual_engine = output
            .translation
            .target_engines
            .get(index)
            .unwrap_or(&output.translation.engine)
            .clone();
        cache_target_translation(
            cache,
            &output.translation.requested_source,
            target,
            table_format,
            &output.text,
            CachedTargetTranslation {
                translated_text: translated_text.clone(),
                actual_engine,
                resolved_source: output.source_language.clone(),
                detections: output.translation.detections.clone(),
            },
        );
    }
}

#[derive(Clone)]
pub(crate) struct PendingTranslation {
    pub(crate) output: crate::model::TranslationOutput,
    errors: Vec<Option<String>>,
    revision: u64,
    pub(crate) retrying: bool,
}

impl PendingTranslation {
    fn copy_part(&self, part: &str) -> Option<&str> {
        let index = match part {
            "primary" => 0,
            "secondary" => 1,
            _ => return None,
        };
        if self.errors.get(index)?.is_some() {
            return None;
        }
        self.output
            .translations
            .get(index)
            .map(String::as_str)
            .filter(|text| !text.is_empty())
    }
}

fn validate_table_translation_request(
    scope: nami::model::TranslationScope,
    reuse_target_index: Option<usize>,
    retry_id: Option<&str>,
    has_table: bool,
) -> Result<(), String> {
    if has_table
        && (scope != nami::model::TranslationScope::Clipboard
            || retry_id.is_some()
            || reuse_target_index.is_some())
    {
        return Err("invalid_argument".into());
    }
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn translation_run(
    window: Webview,
    app: AppHandle,
    text: String,
    source: String,
    targets: Vec<String>,
    scope: Option<nami::model::TranslationScope>,
    reuse_target_index: Option<usize>,
    retry_id: Option<String>,
    retry_engine: Option<String>,
    allow_fallback: Option<bool>,
    lane: Option<nami::model::TranslationLane>,
    skip_cache: Option<bool>,
    table: Option<crate::translation::TableTranslationInput>,
) -> Result<TranslationRunOutput, String> {
    authorize(&window, crate::FLOATING_WEBVIEWS)?;
    let lane = lane.unwrap_or_default();
    if retry_id.is_some()
        && (reuse_target_index.is_some() || lane != nami::model::TranslationLane::All)
    {
        return Err("invalid_argument".into());
    }
    let scope = scope.unwrap_or(nami::model::TranslationScope::Standalone);
    validate_table_translation_request(
        scope,
        reuse_target_index,
        retry_id.as_deref(),
        table.is_some(),
    )?;
    match scope {
        nami::model::TranslationScope::Standalone => authorize(&window, &["translation"])?,
        nami::model::TranslationScope::Clipboard => authorize(&window, crate::CLIPBOARD_WEBVIEWS)?,
    }
    run_translation(
        app,
        scope,
        text,
        source,
        targets,
        reuse_target_index,
        retry_id,
        retry_engine,
        allow_fallback,
        lane,
        skip_cache.unwrap_or(false),
        table,
    )
    .await
}

#[cfg(test)]
fn reserve_translation(
    counter: &std::sync::atomic::AtomicU64,
    expected: Option<u64>,
) -> Result<u64, String> {
    match expected {
        Some(revision) => counter
            .compare_exchange(revision, revision + 1, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| revision + 1)
            .map_err(|_| "cancelled".into()),
        None => Ok(counter.fetch_add(1, Ordering::SeqCst) + 1),
    }
}

struct RetryDraftGuard<'a> {
    slot: &'a crate::TranslationSlot,
    revision: u64,
    armed: bool,
}

impl<'a> RetryDraftGuard<'a> {
    fn new(slot: &'a crate::TranslationSlot, revision: u64) -> Self {
        Self {
            slot,
            revision,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RetryDraftGuard<'_> {
    fn drop(&mut self) {
        if !self.armed || self.slot.revision() != self.revision {
            return;
        }
        let mut pending = nami::lock_or_recover(&self.slot.pending);
        if self.slot.revision() == self.revision {
            if let Some(draft) = pending
                .as_mut()
                .filter(|draft| draft.revision == self.revision)
            {
                draft.retrying = false;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_translation(
    app: AppHandle,
    scope: nami::model::TranslationScope,
    text: String,
    source: String,
    targets: Vec<String>,
    reuse_target_index: Option<usize>,
    retry_id: Option<String>,
    retry_engine: Option<String>,
    allow_fallback: Option<bool>,
    lane: nami::model::TranslationLane,
    skip_cache: bool,
    table: Option<crate::translation::TableTranslationInput>,
) -> Result<TranslationRunOutput, String> {
    crate::translation::validate_text(&text)?;
    let table_format = table
        .as_ref()
        .map(crate::translation::validate_table_input)
        .transpose()?
        .map(|layout| layout.format);
    let table = table.map(std::sync::Arc::new);
    #[cfg(feature = "ui-tests")]
    let local_fixture = if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
        if app.config().identifier != "dev.local.nami.ui-tests" {
            return Err("translation_network_disabled_in_tests".into());
        }
        match std::env::var("NAMI_UI_TEST_CASE").as_deref() {
            Ok(
                "translation-controls"
                | "translation-partial"
                | "clipboard-translate-shortcut"
                | "clipboard-translate",
            ) => true,
            // Only the explicit on-device engine may run outside the synthetic fixture.
            Ok("apple-translate") if retry_engine.as_deref() == Some("apple") => false,
            _ => return Err("translation_network_disabled_in_tests".into()),
        }
    } else {
        false
    };
    let state = app.state::<AppState>();
    let slot = state.translation_slot(scope);
    let preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    let effective_auto_fallback = allow_fallback.unwrap_or(preferences.auto_fallback);
    run_translation_with_slot(
        slot,
        &preferences,
        text,
        source,
        targets,
        reuse_target_index,
        retry_id,
        retry_engine,
        allow_fallback,
        lane,
        skip_cache,
        table_format,
        |run_engine, run_targets, is_fallback, text_owned, source_owned, batch_deadline| {
            let table_owned = table.clone();
            async move {
                #[cfg(feature = "ui-tests")]
                if local_fixture {
                    if is_fallback {
                        return Err("Synthetic service unavailable".into());
                    }
                    return partial_translation_fixture(&run_engine, &text_owned, &run_targets)
                        .await;
                }
                #[cfg(not(feature = "ui-tests"))]
                let _ = is_fallback;
                let retry_limit = if effective_auto_fallback {
                    0
                } else {
                    crate::translation::TRANSLATION_RETRY_LIMIT
                };
                crate::translation::translate_with_policy_and_table(
                    &run_engine,
                    &text_owned,
                    &source_owned,
                    &run_targets,
                    batch_deadline,
                    retry_limit,
                    table_owned.as_deref(),
                )
                .await
            }
        },
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_translation_with_slot<F, Fut>(
    slot: &crate::TranslationSlot,
    preferences: &crate::translation::Preferences,
    text: String,
    source: String,
    targets: Vec<String>,
    reuse_target_index: Option<usize>,
    retry_id: Option<String>,
    retry_engine: Option<String>,
    allow_fallback: Option<bool>,
    lane: nami::model::TranslationLane,
    skip_cache: bool,
    table_format: Option<crate::translation::TableFormat>,
    mut translate_batch: F,
) -> Result<TranslationRunOutput, String>
where
    F: FnMut(String, Vec<String>, bool, String, String, tokio::time::Instant) -> Fut,
    Fut: std::future::Future<Output = Result<crate::translation::TranslationResult, String>>,
{
    let effective_auto_fallback = allow_fallback.unwrap_or(preferences.auto_fallback);
    let (engine, ticket, retried, previous_completed) = {
        let mut pending = nami::lock_or_recover(&slot.pending);
        let completed = nami::lock_or_recover(&slot.completed).clone();
        let (engine, ticket, draft) = if let Some(id) = retry_id.as_deref() {
            if lane != nami::model::TranslationLane::All {
                return Err("invalid_argument".into());
            }
            let draft = pending
                .as_mut()
                .filter(|draft| {
                    let record = &draft.output;
                    !draft.retrying
                        && record.id == id
                        && record.text == text
                        && record.target_languages == targets
                        && record.translation.requested_source == source
                })
                .ok_or("invalid_argument")?;
            let engine = retry_engine.unwrap_or_else(|| draft.output.translation.engine.clone());
            let missing = targets
                .iter()
                .zip(&draft.errors)
                .filter_map(|(target, error)| error.as_ref().map(|_| target.clone()))
                .collect::<Vec<_>>();
            crate::translation::validate_options_with_fallback(
                &engine,
                &source,
                &missing,
                effective_auto_fallback,
            )?;
            let ticket = slot.reserve_lane(lane, Some(draft.revision))?;
            draft.revision = ticket.epoch;
            draft.retrying = true;
            (engine, ticket, Some(draft.clone()))
        } else {
            let engine = retry_engine.unwrap_or_else(|| preferences.engine.clone());
            crate::translation::validate_options_with_fallback(
                &engine,
                &source,
                &targets,
                effective_auto_fallback,
            )?;
            let ticket = slot.reserve_lane(lane, None)?;
            if lane == nami::model::TranslationLane::All {
                pending.take();
            }
            (engine, ticket, None)
        };
        (engine, ticket, draft, completed)
    };
    let mut retry_guard = retried
        .as_ref()
        .map(|_| RetryDraftGuard::new(slot, ticket.epoch));
    let previous = retried
        .as_ref()
        .map(|draft| &draft.output)
        .or(previous_completed.as_ref());
    let retained: Vec<Option<CachedTargetTranslation>> = if let Some(draft) = &retried {
        draft
            .output
            .translations
            .iter()
            .enumerate()
            .zip(&draft.errors)
            .map(|((index, translated_text), error)| {
                error.is_none().then(|| CachedTargetTranslation {
                    translated_text: translated_text.clone(),
                    actual_engine: draft
                        .output
                        .translation
                        .target_engines
                        .get(index)
                        .unwrap_or(&draft.output.translation.engine)
                        .clone(),
                    resolved_source: draft.output.source_language.clone(),
                    detections: draft.output.translation.detections.clone(),
                })
            })
            .collect()
    } else if skip_cache {
        vec![None; targets.len()]
    } else {
        let fallback_reusable =
            if lane == nami::model::TranslationLane::All && table_format.is_none() {
                crate::translation::reusable_results(
                    &engine,
                    &text,
                    &source,
                    &targets,
                    previous,
                    reuse_target_index,
                )
            } else {
                vec![None; targets.len()]
            };
        let mut cache = nami::lock_or_recover(&slot.cache);
        targets
            .iter()
            .enumerate()
            .zip(fallback_reusable)
            .map(|((index, target), direct)| {
                if let Some(hit) = lookup_cached_target(
                    &mut cache,
                    &engine,
                    &source,
                    target,
                    table_format,
                    &text,
                    effective_auto_fallback,
                ) {
                    return Some(hit);
                }
                direct.map(|translated_text| {
                    let metadata = previous.map(|record| &record.translation);
                    CachedTargetTranslation {
                        translated_text,
                        actual_engine: metadata
                            .and_then(|meta| meta.target_engines.get(index).or(Some(&meta.engine)))
                            .cloned()
                            .unwrap_or_else(|| engine.clone()),
                        resolved_source: previous
                            .map(|record| record.source_language.clone())
                            .unwrap_or_else(|| source.clone()),
                        detections: metadata
                            .map(|meta| meta.detections.clone())
                            .unwrap_or_default(),
                    }
                })
            })
            .collect()
    };
    let missing: Vec<String> = targets
        .iter()
        .zip(&retained)
        .filter(|(_, result)| result.is_none())
        .map(|(target, _)| target.clone())
        .collect();
    let batch = if missing.is_empty() {
        crate::translation::ResolvedTranslationBatch {
            translations: Vec::new(),
            errors: Vec::new(),
            engines: Vec::new(),
            source_language: source.clone(),
            detections: Vec::new(),
        }
    } else {
        let text_ref = &text;
        let source_ref = &source;
        let primary_engine = engine.as_str();
        crate::translation::translate_with_fallback(
            primary_engine,
            source_ref,
            &missing,
            effective_auto_fallback,
            |run_engine, run_targets| {
                let run_engine = run_engine.to_string();
                let is_fallback = run_engine != primary_engine;
                let run_targets = run_targets.to_vec();
                let text_owned = text_ref.clone();
                let source_owned = source_ref.clone();
                let engine_deadline = tokio::time::Instant::now()
                    + crate::translation::budget_for_engine(&run_engine);
                let request = translate_batch(
                    run_engine,
                    run_targets,
                    is_fallback,
                    text_owned,
                    source_owned,
                    engine_deadline,
                );
                async move {
                    tokio::pin!(request);
                    loop {
                        let notified = slot.revision_notify.notified();
                        tokio::pin!(notified);
                        notified.as_mut().enable();
                        if !slot.is_active(ticket) {
                            return Err("cancelled".into());
                        }
                        tokio::select! {
                            biased;
                            _ = &mut notified => {
                                if !slot.is_active(ticket) {
                                    return Err("cancelled".into());
                                }
                            }
                            result = &mut request => break result,
                        }
                    }
                }
            },
        )
        .await?
    };
    let retained_detection = retained.first().and_then(Option::as_ref).or_else(|| {
        (missing.is_empty() || batch.errors.iter().all(Option::is_some))
            .then(|| retained.iter().flatten().next())
            .flatten()
    });
    let detections = if let Some(hit) = retained_detection {
        hit.detections.clone()
    } else {
        batch.detections
    };
    let resolved_source = if let Some(hit) = retained_detection {
        hit.resolved_source.clone()
    } else {
        batch.source_language
    };
    let mut fresh_engines = batch.engines.into_iter();
    let mut target_engines = retained
        .iter()
        .map(|result| {
            if let Some(hit) = result {
                hit.actual_engine.clone()
            } else {
                fresh_engines.next().unwrap_or_else(|| engine.clone())
            }
        })
        .collect::<Vec<_>>();
    let partial_target_engines = target_engines.clone();
    let effective_engine = if let Some(first) = target_engines.first() {
        if target_engines
            .iter()
            .all(|target_engine| target_engine == first)
        {
            let uniform = first.clone();
            target_engines.clear();
            uniform
        } else {
            engine.clone()
        }
    } else {
        engine.clone()
    };
    let mut fresh = batch.translations.into_iter().zip(batch.errors);
    let (translated, errors): (Vec<String>, Vec<Option<String>>) = retained
        .into_iter()
        .map(|cached| {
            if let Some(hit) = cached {
                Ok((hit.translated_text, None))
            } else {
                fresh.next().ok_or("translation_result")
            }
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .unzip();
    let output = crate::model::TranslationOutput {
        id: uuid::Uuid::new_v4().to_string(),
        text,
        source_language: resolved_source,
        translation: crate::model::TranslationMetadata {
            requested_source: source,
            engine: effective_engine,
            target_engines,
            strategy_version: crate::translation::STRATEGY_VERSION,
            detections,
        },
        target_languages: targets,
        translations: translated,
    };
    if let Some(error) = errors.iter().flatten().next() {
        if errors.iter().all(Option::is_some) {
            return Err(error.clone());
        }
        if !slot.is_active(ticket) {
            return Err("cancelled".into());
        }
        {
            let mut cache = nami::lock_or_recover(&slot.cache);
            record_output_in_cache(&mut cache, &output, &errors, table_format);
        }
        let partial = PartialTranslationView {
            id: output.id.clone(),
            translations: output.translations.clone(),
            source_language: output.source_language.clone(),
            errors: errors.clone(),
            target_engines: partial_target_engines,
        };
        if lane == nami::model::TranslationLane::All && table_format.is_none() {
            let mut pending = nami::lock_or_recover(&slot.pending);
            if !slot.is_active(ticket) {
                return Err("cancelled".into());
            }
            *pending = Some(PendingTranslation {
                output,
                errors,
                revision: ticket.epoch,
                retrying: false,
            });
        }
        if let Some(mut guard) = retry_guard.take() {
            guard.disarm();
        }
        return Ok(TranslationRunOutput::Partial { partial });
    }
    if lane == nami::model::TranslationLane::All {
        let mut pending = nami::lock_or_recover(&slot.pending);
        if !slot.is_active(ticket) {
            return Err("cancelled".into());
        }
        pending.take();
        if table_format.is_none() {
            *nami::lock_or_recover(&slot.completed) = Some(output.clone());
        } else {
            nami::lock_or_recover(&slot.completed).take();
        }
        {
            let mut cache = nami::lock_or_recover(&slot.cache);
            record_output_in_cache(&mut cache, &output, &errors, table_format);
        }
        if let Some(mut guard) = retry_guard.take() {
            guard.disarm();
        }
    } else {
        if !slot.is_active(ticket) {
            return Err("cancelled".into());
        }
        let mut cache = nami::lock_or_recover(&slot.cache);
        record_output_in_cache(&mut cache, &output, &errors, table_format);
    }
    Ok(TranslationRunOutput::Complete(Box::new(output)))
}

#[cfg(feature = "ui-tests")]
async fn partial_translation_fixture(
    engine: &str,
    text: &str,
    targets: &[String],
) -> Result<crate::translation::TranslationResult, String> {
    let failed = match text {
        "Synthetic split primary" | "Synthetic held retry" => Some("ja"),
        "Synthetic split secondary" => Some("en"),
        "Synthetic split total failure" | "Synthetic clipboard Command-T" => None,
        _ => return Err("unexpected_fixture_request".into()),
    };
    if targets.len() == 1 && failed.is_some() {
        if failed != targets.first().map(String::as_str) {
            return Err("retry_requested_wrong_column".into());
        }
        if text == "Synthetic held retry" {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    let (translations, errors) = targets
        .iter()
        .map(|target| {
            if engine == "edge"
                && (text == "Synthetic split total failure"
                    || (targets.len() == 2 && Some(target.as_str()) == failed))
            {
                (String::new(), Some("Synthetic service unavailable".into()))
            } else {
                (
                    format!(
                        "Synthetic {}translation {target}",
                        if engine == "google" { "Google " } else { "" }
                    ),
                    None,
                )
            }
        })
        .unzip();
    Ok(crate::translation::TranslationResult {
        translations,
        errors,
        source_language: "en".into(),
        detections: Vec::new(),
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn clipboard_query(
    window: Webview,
    app: AppHandle,
    query: String,
    favorites_only: bool,
    bookmark_id: Option<String>,
    kind: Option<String>,
    cursor: Option<nami::clipboard::ClipboardCursor>,
    direction: Option<nami::clipboard::ClipboardPageDirection>,
    ordinary_offset: Option<usize>,
) -> Result<nami::clipboard::ClipboardQueryResult<nami::clipboard::ClipboardKeysetPage>, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let search = nami::lock_or_recover(&app.state::<AppState>().clipboard_options).search;
    crate::clipboard_runtime::database_read(&app, move |database| {
        let source_hooks = nami::database::SourceAppMetaHooks {
            lookup: &crate::media::lookup_cached_source_app_meta,
            store: &crate::media::cache_rewritten_source_app_meta,
        };
        let page = database.clipboard_keyset_page_with_source_cache(
            &query,
            favorites_only,
            bookmark_id.as_deref(),
            kind.as_deref(),
            cursor.as_ref(),
            crate::database::PAGE_SIZE,
            search,
            direction.unwrap_or_default(),
            ordinary_offset,
            Some(&source_hooks),
        )?;
        Ok(nami::clipboard::ClipboardQueryResult {
            page,
            alternate: None,
        })
    })
    .await
}

static DETAIL_FS_SEMAPHORE: std::sync::OnceLock<tokio::sync::Semaphore> =
    std::sync::OnceLock::new();

fn detail_fs_semaphore() -> &'static tokio::sync::Semaphore {
    DETAIL_FS_SEMAPHORE.get_or_init(|| tokio::sync::Semaphore::new(4))
}

fn is_detail_record_request_stale(windows: &nami::model::WindowState, record_id: &str) -> bool {
    windows.clipboard_visible
        && windows.clipboard_detail_visible
        && !windows.records_editor_open
        && windows
            .clipboard_detail_id
            .as_deref()
            .is_some_and(|active| active != record_id)
}

#[tauri::command]
pub async fn clipboard_record_detail(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<nami::clipboard::ClipboardDetail, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let should_check_stale = cfg!(any(not(target_os = "macos"), feature = "portable-ui"))
        || window.label() == "clipboard-detail";
    let check_stale = |app: &AppHandle, record_id: &str| -> bool {
        should_check_stale
            && is_detail_record_request_stale(
                &nami::lock_or_recover(&app.state::<AppState>().windows),
                record_id,
            )
    };
    if check_stale(&app, &record_id) {
        return Err("preview_stale".into());
    }
    let record_id_for_db = record_id.clone();
    let record_id_for_backfill = record_id.clone();
    let (
        mut detail,
        source_app_id,
        needs_image_index_status,
        measure_files,
        image_file_paths,
        directory_paths,
    ) = crate::clipboard_runtime::database_read(&app, move |database| {
        let (mut detail, source_app_id) =
            database.clipboard_detail_with_source_id(&record_id_for_db)?;
        let directory_paths = if detail.kind == "files" {
            database.clipboard_directory_paths(&record_id_for_db)?
        } else {
            Vec::new()
        };
        let is_ocr_target = detail.kind == "image"
            || (detail.kind == "files"
                && detail.is_image_file
                && nami::clipboard::single_raster_image_file_path_with_dirs(
                    &detail.text,
                    &directory_paths,
                )
                .is_some());
        let mut needs_image_index_status = false;
        if is_ocr_target && platform::capabilities().image_ocr {
            match database.clipboard_ocr_text(&record_id_for_db)? {
                Some(text) if text.trim().is_empty() => {
                    detail.image_index_status = Some("empty");
                }
                Some(text) => {
                    detail.image_index_status = Some("indexed");
                    detail.ocr_text = Some(text);
                }
                None => {
                    needs_image_index_status = true;
                }
            }
        }
        let representation = if detail.kind != "text" {
            database.clipboard_file_representation_for_fields(
                &record_id_for_db,
                &detail.kind,
                &detail.text,
                detail.image_path.as_deref(),
            )?
        } else {
            None
        };
        let measure_files = representation.is_none();
        let image_file_paths = (detail.kind == "image")
            .then(|| representation.map(|value| value.paths))
            .flatten();
        Ok((
            detail,
            source_app_id,
            needs_image_index_status,
            measure_files,
            image_file_paths,
            directory_paths,
        ))
    })
    .await?;
    if check_stale(&app, &record_id) {
        return Err("preview_stale".into());
    }
    if needs_image_index_status {
        let state = app.state::<AppState>();
        let jobs = nami::lock_or_recover(&state.image_index_jobs);
        detail.image_index_status = Some(jobs.status(&record_id));
    }
    let root = crate::clipboard_runtime::image_root(&app)?;
    let state = app.state::<AppState>();
    let verified_cache = state.verified_image_cache.clone();
    let (image_file_preview, file_preview) = {
        let options = nami::lock_or_recover(&state.clipboard_options);
        (
            options.effective_image_file_preview_enabled(),
            options.effective_file_preview_enabled(),
        )
    };
    let resolve_open_target = platform::capabilities().clipboard_open_target;
    let (detail, updated_dirs) = {
        let _fs_permit = detail_fs_semaphore()
            .acquire()
            .await
            .map_err(|_| "storage_worker".to_owned())?;
        if check_stale(&app, &record_id) {
            return Err("preview_stale".into());
        }
        tauri::async_runtime::spawn_blocking(move || {
            let (mut detail, file_metas) =
                crate::clipboard_detail::enrich_with_preview_options_and_meta(
                    detail,
                    &root,
                    measure_files,
                    image_file_paths,
                    &directory_paths,
                    Some(&verified_cache),
                    resolve_open_target,
                    crate::clipboard_detail::DetailPreviewOptions {
                        image_file_preview,
                        file_preview,
                    },
                )?;
            let updated_dirs = if detail.kind == "files" {
                nami::clipboard::merge_observed_directory_paths(&directory_paths, &detail.files)
            } else {
                None
            };
            if !detail.files.is_empty() {
                attach_file_entry_icons(&mut detail.files, &file_metas, 0, image_file_preview);
            }
            if let (Some(id), Some(source)) = (source_app_id, detail.source_app.as_mut()) {
                crate::media::rewrite_source_app_icon(id, source);
            }
            if let Some(source) = detail.source_app.as_mut().and_then(|v| v.as_object_mut()) {
                let missing_icon = source
                    .get("iconDataUrl")
                    .and_then(|v| v.as_str())
                    .is_none_or(|url| url.trim().is_empty());
                if missing_icon {
                    if let Some(bundle_id) = source
                        .get("bundleId")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|id| !id.is_empty() && *id != "dev.local.nami")
                        .map(str::to_owned)
                    {
                        if let Some(icon) = platform::application_icon_data_url(&bundle_id) {
                            source.insert("iconDataUrl".into(), serde_json::Value::String(icon));
                        }
                    }
                }
            }
            Ok::<_, String>((detail, updated_dirs))
        })
        .await
        .map_err(|_| "storage_worker")??
    };
    if let Some(updated_dirs) = updated_dirs {
        let _ = crate::clipboard_runtime::database(&app, move |database| {
            database.clipboard_set_directory_paths(&record_id_for_backfill, &updated_dirs)
        })
        .await;
    }
    Ok(detail)
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
fn resolve_file_icon_ext_url(ext: &str) -> (Option<String>, bool) {
    if let Some(url) = crate::media::file_icon_ext_media_url(ext) {
        return (Some(url), false);
    }
    let normalized = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let key = {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(b"file-ext\0");
        hasher.update(normalized.as_bytes());
        format!("{:x}", hasher.finalize())
    };
    if crate::media::has_file_icon_png(&key) {
        return (Some(crate::media::file_icon_item_media_url(&key)), false);
    }
    match platform::file_icon_png_for_extension(&normalized, false) {
        Some(png) => {
            crate::media::store_file_icon_png(key.clone(), png);
            (Some(crate::media::file_icon_item_media_url(&key)), true)
        }
        None => (None, false),
    }
}

fn resolve_file_icon_url(
    path: &str,
    exists: bool,
    is_dir: bool,
    metadata: Option<&std::fs::Metadata>,
    extension_only: bool,
) -> (Option<String>, bool) {
    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    {
        if extension_only {
            if is_dir {
                return (Some(crate::media::file_icon_dir_media_url()), false);
            }
            let ext = std::path::Path::new(path)
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            return resolve_file_icon_ext_url(ext);
        }
        if let Some(route) = platform::file_icon_ext_route(path, exists, is_dir, metadata) {
            return match route {
                None => (Some(crate::media::file_icon_dir_media_url()), false),
                Some(ext) => resolve_file_icon_ext_url(&ext),
            };
        }
        let key = crate::media::file_icon_media_key(path, exists, is_dir, metadata);
        if crate::media::has_file_icon_png(&key) {
            return (Some(crate::media::file_icon_item_media_url(&key)), false);
        }
        match platform::file_icon_png_with_metadata(path, exists, is_dir, metadata) {
            Some(png) => {
                crate::media::store_file_icon_png(key.clone(), png);
                (Some(crate::media::file_icon_item_media_url(&key)), true)
            }
            None => (None, false),
        }
    }
    #[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
    {
        let _ = (path, exists, is_dir, metadata, extension_only);
        (None, false)
    }
}

fn attach_file_entry_icons(
    entries: &mut [nami::clipboard::FileEntry],
    metas: &[Option<std::fs::Metadata>],
    base_index: usize,
    image_file_preview: bool,
) {
    const PER_FILE_ICON_LIMIT: usize = 48;
    let mut rendered_any = false;
    for (offset, entry) in entries.iter_mut().enumerate() {
        let index = base_index.saturating_add(offset);
        let extension_only = index >= PER_FILE_ICON_LIMIT
            || (!image_file_preview && entry.is_image && !entry.is_dir);
        let meta = metas.get(offset).and_then(Option::as_ref);
        let (url, rendered) = resolve_file_icon_url(
            &entry.path,
            entry.exists,
            entry.is_dir,
            meta,
            extension_only,
        );
        entry.icon_data_url = url;
        rendered_any |= rendered;
    }
    if rendered_any {
        platform::release_allocator_memory();
    }
}

#[tauri::command]
pub async fn clipboard_record_files_page(
    window: Webview,
    app: AppHandle,
    record_id: String,
    offset: usize,
    limit: Option<usize>,
) -> Result<nami::clipboard::FileEntriesPage, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let bounded_limit = limit
        .unwrap_or(nami::clipboard::DETAIL_FILES_PAGE_SIZE)
        .clamp(1, nami::clipboard::DETAIL_FILES_MAX_PAGE_SIZE);
    let record_id_for_db = record_id.clone();
    let record_id_for_backfill = record_id;
    let (kind, paths, directory_paths) =
        crate::clipboard_runtime::database_read(&app, move |database| {
            let (kind, text) = database.clipboard_kind_and_text(&record_id_for_db)?;
            match kind.as_str() {
                "files" => {
                    let paths = nami::clipboard::parse_file_paths(&text)?;
                    let directory_paths = database.clipboard_directory_paths(&record_id_for_db)?;
                    Ok((kind, paths, directory_paths))
                }
                "image" => {
                    let paths = database
                        .clipboard_file_representation(&record_id_for_db)?
                        .map(|value| value.paths)
                        .unwrap_or_default();
                    Ok((kind, paths, Vec::new()))
                }
                _ => Err("invalid_argument".into()),
            }
        })
        .await?;
    if paths.is_empty() {
        return Ok(nami::clipboard::FileEntriesPage {
            entries: Vec::new(),
            total_count: 0,
            has_more: false,
        });
    }
    let image_file_preview = nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_image_file_preview_enabled();
    let (page, updated_dirs) = {
        let _fs_permit = detail_fs_semaphore()
            .acquire()
            .await
            .map_err(|_| "storage_worker".to_owned())?;
        tauri::async_runtime::spawn_blocking(move || {
            let (mut page, file_metas) = nami::clipboard::file_entries_page_from_paths_with_meta(
                &paths,
                offset,
                bounded_limit,
                &directory_paths,
            )?;
            let updated_dirs = if kind == "files" && !page.entries.is_empty() {
                nami::clipboard::merge_observed_directory_paths(&directory_paths, &page.entries)
            } else {
                None
            };
            if !page.entries.is_empty() {
                attach_file_entry_icons(&mut page.entries, &file_metas, offset, image_file_preview);
            }
            Ok::<_, String>((page, updated_dirs))
        })
        .await
        .map_err(|_| "storage_worker")??
    };
    if let Some(updated_dirs) = updated_dirs {
        let _ = crate::clipboard_runtime::database(&app, move |database| {
            database.clipboard_set_directory_paths(&record_id_for_backfill, &updated_dirs)
        })
        .await;
    }
    Ok(page)
}

async fn resolve_single_text_file_path(
    app: &AppHandle,
    record_id: String,
) -> Result<String, String> {
    let (kind, text) = crate::clipboard_runtime::database_read(app, move |database| {
        database.clipboard_kind_and_text(&record_id)
    })
    .await?;
    if kind != "files" {
        return Err("invalid_argument".into());
    }
    let paths: Vec<String> =
        serde_json::from_str(&text).map_err(|_| "storage_corrupt".to_owned())?;
    let [path]: [String; 1] = paths
        .try_into()
        .map_err(|_| "clipboard_file_unpreviewable".to_owned())?;
    if path.contains('\0') || !std::path::Path::new(&path).is_absolute() {
        return Err("storage_corrupt".into());
    }
    Ok(path)
}

#[tauri::command]
pub async fn clipboard_file_text_preview(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<nami::clipboard::FileTextPreview, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_file_preview_enabled()
    {
        return Err("clipboard_file_unpreviewable".into());
    }
    let path = resolve_single_text_file_path(&app, record_id).await?;
    let _fs_permit = detail_fs_semaphore()
        .acquire()
        .await
        .map_err(|_| "storage_worker".to_owned())?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::clipboard_detail::read_single_file_text_preview(std::path::Path::new(&path))
    })
    .await
    .map_err(|_| "storage_worker".to_owned())?
}

async fn load_single_file_text_for_action(
    window: &Webview,
    app: &AppHandle,
    record_id: &str,
    fallback_feedback: &'static str,
) -> Result<Result<String, OperationResult>, String> {
    let path = match resolve_single_text_file_path(app, record_id.to_owned()).await {
        Ok(path) => path,
        Err(_) => {
            emit_clipboard_feedback(app, window, fallback_feedback);
            return Ok(Err(OperationResult::failed(
                "clipboard_file_unpreviewable",
                None,
                platform::clipboard_version(),
            )));
        }
    };
    match tauri::async_runtime::spawn_blocking(move || {
        crate::clipboard_detail::read_single_file_text_full(std::path::Path::new(&path))
    })
    .await
    .map_err(|_| "storage_worker".to_owned())?
    {
        Ok(text) => Ok(Ok(text)),
        Err(code) => {
            let (feedback, static_code) = match code.as_str() {
                "clipboard_file_missing" => {
                    emit_clipboard_file_status_changed(app, Some(window), record_id);
                    ("copyFileMissing", "clipboard_file_missing")
                }
                "clipboard_file_denied" => {
                    emit_clipboard_file_status_changed(app, Some(window), record_id);
                    ("copyFileDenied", "clipboard_file_denied")
                }
                "clipboard_file_too_large" => ("copyFileTooLarge", "clipboard_file_too_large"),
                _ => (fallback_feedback, "clipboard_file_unpreviewable"),
            };
            emit_clipboard_feedback(app, window, feedback);
            Ok(Err(OperationResult::failed(
                static_code,
                None,
                platform::clipboard_version(),
            )))
        }
    }
}

#[tauri::command]
pub async fn clipboard_file_text_copy(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    let text =
        match load_single_file_text_for_action(&window, &app, &record_id, "copyFailed").await? {
            Ok(text) => text,
            Err(failed) => return Ok(failed),
        };
    match clipboard_text_copy_inner(&app, text, Some(record_id)).await {
        Ok(()) => {
            emit_clipboard_feedback(&app, &window, "copiedFileContent");
            Ok(OperationResult {
                status: "dispatched",
                copy_status: "current",
                code: None,
            })
        }
        Err(_) => {
            emit_clipboard_feedback(&app, &window, "copyFailed");
            Ok(OperationResult::failed(
                "copy_failed",
                None,
                platform::clipboard_version(),
            ))
        }
    }
}

#[tauri::command]
pub async fn clipboard_file_text_paste(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let caps = platform::capabilities();
    if !caps.auto_paste || !caps.clipboard_write {
        return Err("platform_unavailable".into());
    }
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    let text =
        match load_single_file_text_for_action(&window, &app, &record_id, "pasteFailed").await? {
            Ok(text) => text,
            Err(failed) => return Ok(failed),
        };
    clipboard_payload_paste_inner(
        &window,
        &app,
        platform::ClipboardPayload::Text(text),
        Some(record_id),
        nami::model::WindowKind::Clipboard,
        "pastedFileContent",
    )
    .await
}

#[tauri::command]
pub async fn clipboard_record_drag(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_drag {
        return Err("platform_unavailable".into());
    }
    app.state::<AppState>()
        .operation
        .fetch_add(1, Ordering::SeqCst);
    let drag_record_id = record_id.clone();
    let (item, skipped_missing) =
        match crate::clipboard_runtime::prepare_drag_item(&app, record_id).await {
            Ok(resolved) => resolved,
            Err(error) => {
                if error == "clipboard_file_missing" {
                    emit_clipboard_file_status_changed(&app, Some(&window), &drag_record_id);
                    emit_clipboard_feedback(&app, &window, "copyFileMissing");
                } else if error == "clipboard_file_denied" {
                    emit_clipboard_file_status_changed(&app, Some(&window), &drag_record_id);
                    emit_clipboard_feedback(&app, &window, "copyFileDenied");
                }
                return Err(error);
            }
        };
    if skipped_missing {
        emit_clipboard_file_status_changed(&app, None, &drag_record_id);
    }
    let drag_view = window.clone();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let dispatched = on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if state.clipboard_dragging.swap(true, Ordering::SeqCst) {
            return Err("cancelled".into());
        }
        let end_app = app.clone();
        let fail_app = app.clone();
        let result = platform::start_clipboard_drag(
            &drag_view,
            item,
            move || {
                let state = end_app.state::<AppState>();
                state.clipboard_dragging.store(false, Ordering::SeqCst);
                if !platform::app_is_active() {
                    let _ = windows::blur_unpinned_windows(&end_app);
                }
            },
            move |outcome| {
                if outcome.is_err() {
                    fail_app
                        .state::<AppState>()
                        .clipboard_dragging
                        .store(false, Ordering::SeqCst);
                }
                let _ = sender.send(outcome);
            },
        );
        if result.is_err() {
            state.clipboard_dragging.store(false, Ordering::SeqCst);
        }
        result
    })
    .await?;
    dispatched?;
    receiver.await.map_err(|_| "clipboard_drag_failed")?
}

#[tauri::command]
pub async fn clipboard_image_qr_codes(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<Vec<String>, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().image_ocr
        || !nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
            .effective_image_qr_enabled()
    {
        return Ok(Vec::new());
    }
    crate::clipboard_text::detail_qr_codes(&app, record_id).await
}

#[tauri::command]
pub async fn clipboard_image_text_extract(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<String, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    crate::clipboard_text::extract_for_detail(&app, record_id).await
}

const ENLARGED_IMAGE_MAX_PIXELS: u32 = 3840;

async fn resolve_enlarged_decode_budget(
    app: &AppHandle,
    host_window: tauri::Window,
) -> platform::EnlargedDecodeBudget {
    on_main(app, move |_| {
        platform::enlarged_preview_decode_budget(Some(&host_window), ENLARGED_IMAGE_MAX_PIXELS)
    })
    .await
    .unwrap_or_else(|_| platform::EnlargedDecodeBudget::edge_only(ENLARGED_IMAGE_MAX_PIXELS))
}

#[derive(Clone, Debug)]
struct EnlargedPreviewTicket {
    op: u64,
    session: u64,
    record_id: Option<String>,
}

fn begin_enlarged_preview_ticket(
    app: &AppHandle,
    expected_record_id: Option<&str>,
) -> Option<EnlargedPreviewTicket> {
    let state = app.state::<AppState>();
    let op = state
        .enlarged_preview_operation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let regions = nami::lock_or_recover(&state.windows);
    if !regions.clipboard_visible
        || !regions.clipboard_detail_visible
        || regions.records_editor_open
        || regions.clipboard_detail_translate
    {
        return None;
    }
    if let Some(expected) = expected_record_id {
        if regions.clipboard_detail_id.as_deref() != Some(expected) {
            return None;
        }
    }
    Some(EnlargedPreviewTicket {
        op,
        session: regions.records_session,
        record_id: expected_record_id
            .map(str::to_owned)
            .or_else(|| regions.clipboard_detail_id.clone()),
    })
}

fn is_enlarged_preview_ticket_current(app: &AppHandle, ticket: &EnlargedPreviewTicket) -> bool {
    let state = app.state::<AppState>();
    if state.enlarged_preview_operation.load(Ordering::SeqCst) != ticket.op {
        return false;
    }
    let regions = nami::lock_or_recover(&state.windows);
    regions.clipboard_visible
        && regions.clipboard_detail_visible
        && !regions.records_editor_open
        && !regions.clipboard_detail_translate
        && regions.records_session == ticket.session
        && regions.clipboard_detail_id == ticket.record_id
}

fn should_blur_host_on_enlarged_dismiss(
    clicked_outside: bool,
    pinned: bool,
    host_is_key: bool,
) -> bool {
    clicked_outside && !pinned && !host_is_key
}

const ENLARGED_PREVIEW_HOST_CLIPBOARD: u8 = 1;
const ENLARGED_PREVIEW_HOST_TRANSLATION: u8 = 2;

pub(crate) fn dismiss_translation_enlarged_preview(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.enlarged_preview_host.load(Ordering::SeqCst) != ENLARGED_PREVIEW_HOST_TRANSLATION {
        return;
    }
    state
        .enlarged_preview_operation
        .fetch_add(1, Ordering::SeqCst);
    state.enlarged_preview_host.store(0, Ordering::SeqCst);
    if platform::enlarged_qr_visible() {
        let _ = app.run_on_main_thread(platform::hide_enlarged_qr);
    }
}

fn translation_enlarged_preview_dismiss_callback(
    app: AppHandle,
) -> impl Fn(bool) + Send + Sync + 'static {
    move |clicked_outside| {
        let state = app.state::<AppState>();
        let _ = state.enlarged_preview_host.compare_exchange(
            ENLARGED_PREVIEW_HOST_TRANSLATION,
            0,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        if !clicked_outside {
            if let Some(win) = app.get_window("translation") {
                let _ = win.set_focus();
            }
            if let Some(view) = app.get_webview("translation") {
                let _ = view.set_focus();
            }
            return;
        }
        let app_for_main = app.clone();
        platform::defer_on_main(move || {
            if platform::enlarged_qr_visible() {
                return;
            }
            let state = app_for_main.state::<AppState>();
            let pinned = nami::lock_or_recover(&state.windows).translation_pinned;
            let app_active = platform::app_is_active();
            if should_blur_host_on_enlarged_dismiss(true, pinned, app_active) {
                let _ = windows::blur_unpinned_windows(&app_for_main);
            }
        });
    }
}

fn enlarged_preview_dismiss_callback(app: AppHandle) -> impl Fn(bool) + Send + Sync + 'static {
    move |clicked_outside| {
        let state = app.state::<AppState>();
        let _ = state.enlarged_preview_host.compare_exchange(
            ENLARGED_PREVIEW_HOST_CLIPBOARD,
            0,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        if !clicked_outside {
            if let Some(win) = app.get_window("clipboard") {
                let _ = win.set_focus();
            }
            if let Some(view) = app
                .get_webview("clipboard-detail")
                .or_else(|| app.get_webview("clipboard"))
            {
                let _ = view.set_focus();
            }
            return;
        }
        let app_for_main = app.clone();
        // Defer strictly to the next main-queue turn so AppKit finishes transitioning
        // key window (resignKeyWindow -> becomeKeyWindow / applicationDidResignActive)
        // before we inspect whether Nami remained active.
        platform::defer_on_main(move || {
            if platform::enlarged_qr_visible() {
                return;
            }
            let state = app_for_main.state::<AppState>();
            let pinned = nami::lock_or_recover(&state.windows).clipboard_pinned;
            let app_active = platform::app_is_active();
            if should_blur_host_on_enlarged_dismiss(true, pinned, app_active) {
                let _ = windows::blur_unpinned_windows(&app_for_main);
            }
        });
    }
}

#[tauri::command]
pub async fn clipboard_image_enlarge(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().native_chrome {
        return Err("platform_unavailable".into());
    }
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    let Some(ticket) = begin_enlarged_preview_ticket(&app, Some(&record_id)) else {
        return Ok(());
    };
    let host_window = window.window();
    let budget = resolve_enlarged_decode_budget(&app, host_window.clone()).await;
    let decoded = crate::media::load_enlarged_image(&app, record_id, budget).await?;
    let options = platform::EnlargedImageOptions {
        natural_width: f64::from(decoded.pixel_width),
        natural_height: f64::from(decoded.pixel_height),
        vector: false,
        backdrop: if decoded.has_transparency {
            platform::EnlargedPreviewBackdrop::Checkerboard
        } else {
            platform::EnlargedPreviewBackdrop::AdaptiveNeutral
        },
    };
    let dismiss = enlarged_preview_dismiss_callback(app.clone());
    on_main(&app, move |app| {
        if !is_enlarged_preview_ticket_current(&app, &ticket) {
            return Ok(());
        }
        app.state::<AppState>()
            .enlarged_preview_host
            .store(ENLARGED_PREVIEW_HOST_CLIPBOARD, Ordering::SeqCst);
        platform::show_enlarged_image(&decoded.image, options, Some(&host_window), dismiss)
    })
    .await?
}

#[tauri::command]
pub async fn clipboard_data_image_enlarge(
    window: Webview,
    app: AppHandle,
    image_base64: String,
    natural_width: Option<u32>,
    natural_height: Option<u32>,
    vector: bool,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().native_chrome {
        return Err("platform_unavailable".into());
    }
    if image_base64.is_empty() {
        return Err("invalid_argument".into());
    }
    let Some(ticket) = begin_enlarged_preview_ticket(&app, None) else {
        return Ok(());
    };
    let host_window = window.window();
    let budget = resolve_enlarged_decode_budget(&app, host_window.clone()).await;
    let decoded = tauri::async_runtime::spawn_blocking(move || {
        let bytes =
            crate::media::decode_base64_bounded(&image_base64, nami::clipboard::MAX_IMAGE_BYTES)
                .ok_or("invalid_argument")?;
        if bytes.is_empty() {
            return Err("invalid_argument".to_owned());
        }
        platform::clipboard_image_enlarge_from_bytes(&bytes, budget).map_err(str::to_owned)
    })
    .await
    .map_err(|_| "image_enlarge_failed")??;
    let (logical_w, logical_h) = match (vector, natural_width, natural_height) {
        (true, Some(w), Some(h)) if w > 0 && h > 0 => (f64::from(w), f64::from(h)),
        _ => (
            f64::from(decoded.pixel_width),
            f64::from(decoded.pixel_height),
        ),
    };
    let options = platform::EnlargedImageOptions {
        natural_width: logical_w,
        natural_height: logical_h,
        vector,
        backdrop: if decoded.has_transparency {
            platform::EnlargedPreviewBackdrop::Checkerboard
        } else {
            platform::EnlargedPreviewBackdrop::AdaptiveNeutral
        },
    };
    let dismiss = enlarged_preview_dismiss_callback(app.clone());
    on_main(&app, move |app| {
        if !is_enlarged_preview_ticket_current(&app, &ticket) {
            return Ok(());
        }
        app.state::<AppState>()
            .enlarged_preview_host
            .store(ENLARGED_PREVIEW_HOST_CLIPBOARD, Ordering::SeqCst);
        platform::show_enlarged_image(&decoded.image, options, Some(&host_window), dismiss)
    })
    .await?
}

#[tauri::command]
pub async fn translation_screenshot_clear(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["translation"])?;
    crate::selection::clear_screenshot_session(&app);
    Ok(())
}

#[tauri::command]
pub async fn translation_screenshot_enlarge(
    window: Webview,
    app: AppHandle,
    screenshot_id: String,
) -> Result<(), String> {
    authorize(&window, &["translation"])?;
    if !platform::capabilities().native_chrome {
        return Err("platform_unavailable".into());
    }
    if screenshot_id.is_empty() || screenshot_id.len() > 64 {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let op = state
        .enlarged_preview_operation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let bytes = {
        let windows = nami::lock_or_recover(&state.windows);
        if !windows.standalone_translation_visible {
            return Ok(());
        }
        let guard = nami::lock_or_recover(&state.translation_screenshot);
        guard
            .as_ref()
            .filter(|session| session.id == screenshot_id)
            .map(|session| std::sync::Arc::clone(&session.bytes))
    };
    let Some(bytes) = bytes else {
        return Err("not_found".into());
    };
    let host_window = window.window();
    let budget = resolve_enlarged_decode_budget(&app, host_window.clone()).await;
    let decoded = tauri::async_runtime::spawn_blocking(move || {
        platform::clipboard_image_enlarge_from_bytes(&bytes, budget).map_err(str::to_owned)
    })
    .await
    .map_err(|_| "image_enlarge_failed")??;
    let options = platform::EnlargedImageOptions {
        natural_width: f64::from(decoded.pixel_width),
        natural_height: f64::from(decoded.pixel_height),
        vector: false,
        backdrop: if decoded.has_transparency {
            platform::EnlargedPreviewBackdrop::Checkerboard
        } else {
            platform::EnlargedPreviewBackdrop::AdaptiveNeutral
        },
    };
    let dismiss = translation_enlarged_preview_dismiss_callback(app.clone());
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if state.enlarged_preview_operation.load(Ordering::SeqCst) != op {
            return Ok(());
        }
        let visible = nami::lock_or_recover(&state.windows).standalone_translation_visible;
        let current = nami::lock_or_recover(&state.translation_screenshot)
            .as_ref()
            .is_some_and(|session| session.id == screenshot_id);
        if !visible || !current {
            return Ok(());
        }
        state
            .enlarged_preview_host
            .store(ENLARGED_PREVIEW_HOST_TRANSLATION, Ordering::SeqCst);
        platform::show_enlarged_image(&decoded.image, options, Some(&host_window), dismiss)
    })
    .await?
}

#[tauri::command]
pub async fn translation_screenshot_copy(
    window: Webview,
    app: AppHandle,
    screenshot_id: String,
) -> Result<(), String> {
    authorize(&window, &["translation"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    if screenshot_id.is_empty() || screenshot_id.len() > 64 {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let (bytes, ocr_text) = {
        let guard = nami::lock_or_recover(&state.translation_screenshot);
        let Some(session) = guard.as_ref().filter(|item| item.id == screenshot_id) else {
            return Err("not_found".into());
        };
        (session.bytes.as_ref().clone(), session.ocr_text.clone())
    };
    let payload_bytes = bytes.clone();
    on_main(&app, move |app| {
        let version = platform::write_clipboard(&platform::ClipboardPayload::Image {
            bytes: payload_bytes,
            extension: "png".into(),
        })
        .map_err(|(code, _)| code.to_owned())?;
        app.state::<AppState>()
            .clipboard_version
            .store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(&app, None);
        Ok::<_, String>(())
    })
    .await??;
    if let Err(error) =
        crate::clipboard_runtime::persist_screenshot_image_copy(&app, bytes, ocr_text).await
    {
        eprintln!("Nami clipboard history after screenshot copy: {error}");
    }
    Ok(())
}

#[tauri::command]
pub async fn translation_screenshot_paste(
    window: Webview,
    app: AppHandle,
    screenshot_id: String,
) -> Result<OperationResult, String> {
    authorize(&window, &["translation"])?;
    let caps = platform::capabilities();
    if !caps.auto_paste || !caps.clipboard_write {
        return Err("platform_unavailable".into());
    }
    if screenshot_id.is_empty() || screenshot_id.len() > 64 {
        return Err("invalid_argument".into());
    }
    let operation = on_main(&app, |app| {
        let state = app.state::<AppState>();
        let operation = state.operation.fetch_add(1, Ordering::SeqCst) + 1;
        state.image_text_operation.fetch_add(1, Ordering::SeqCst);
        operation
    })
    .await?;
    let state = app.state::<AppState>();
    let write = state.clipboard_writes.lock().await;
    let bytes = {
        let guard = nami::lock_or_recover(&state.translation_screenshot);
        let Some(session) = guard.as_ref().filter(|item| item.id == screenshot_id) else {
            return Err("not_found".into());
        };
        session.bytes.as_ref().clone()
    };
    let payload = platform::prepare_image_paste(platform::ClipboardPayload::Image {
        bytes,
        extension: "png".into(),
    });
    let initial = on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if state.operation.load(Ordering::SeqCst) != operation {
            return Err(OperationResult::failed(
                "cancelled",
                None,
                platform::clipboard_version(),
            ));
        }
        let Some(target) = *nami::lock_or_recover(&state.target) else {
            return Err(OperationResult::failed(
                "target_unavailable",
                None,
                platform::clipboard_version(),
            ));
        };
        if !platform::accessibility() {
            return Err(OperationResult::failed(
                "permission_required",
                None,
                platform::clipboard_version(),
            ));
        }
        if !platform::target_alive(target) {
            return Err(OperationResult::failed(
                "target_unavailable",
                None,
                platform::clipboard_version(),
            ));
        }
        let version = match platform::write_clipboard(&payload) {
            Ok(version) => version,
            Err((code, version)) => {
                return Err(OperationResult::failed(
                    code,
                    version,
                    platform::clipboard_version(),
                ));
            }
        };
        state.clipboard_version.store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(
            &app,
            crate::tray_menu::format_recent_copy_title_for_payload(&payload).as_deref(),
        );
        let written_at = std::time::Instant::now();
        let return_session = if platform::capabilities().native_history
            && window.window().is_focused().unwrap_or(false)
        {
            pinned_paste_session_for(
                &nami::lock_or_recover(&state.windows),
                nami::model::WindowKind::Translation,
            )
        } else {
            None
        };
        let pinned = nami::lock_or_recover(&state.windows).translation_pinned;
        if !pinned {
            let _ = windows::hide_after_translation_use(&app);
        }
        if !platform::activate(target) {
            return Err(OperationResult::failed(
                "target_unavailable",
                Some(version),
                platform::clipboard_version(),
            ));
        }
        Ok((target, version, written_at, return_session))
    })
    .await?;
    let (target, version, written_at, return_session) = match initial {
        Ok(values) => values,
        Err(result) => {
            drop(write);
            return Ok(result);
        }
    };
    drop(write);
    let result = deliver_pasted_keys(
        &app,
        target,
        version,
        written_at,
        false,
        operation,
        return_session,
    )
    .await?;
    Ok(result)
}

async fn clipboard_text_copy_inner(
    app: &AppHandle,
    text: String,
    source_record_id: Option<String>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let copied = text.clone();
    on_main(app, move |app| {
        let live_title = crate::tray_menu::format_recent_copy_title(&copied);
        let version = platform::write_clipboard(&platform::ClipboardPayload::Text(copied))
            .map_err(|(code, _)| code.to_owned())?;
        app.state::<AppState>()
            .clipboard_version
            .store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(&app, live_title.as_deref());
        Ok::<_, String>(())
    })
    .await??;
    if crate::clipboard_runtime::should_persist_internal_text_copy(&state, &text) {
        match crate::clipboard_runtime::database(app, move |database| {
            let inherited_source = source_record_id
                .as_deref()
                .and_then(|id| database.clipboard_record(id).ok())
                .and_then(|record| record.source_app);
            database
                .clipboard_insert_text_copy_with_source(text, inherited_source)
                .map(|_| ())
        })
        .await
        {
            Ok(()) => {
                crate::clipboard_preferences::enforce_history_live_capture_locked(app).await;
                let _ = crate::clipboard_runtime::changed_without_tray_sync(app);
            }
            Err(error) => eprintln!("Nami clipboard history after detail copy: {error}"),
        }
    }
    Ok(())
}

async fn clipboard_payload_paste_inner(
    window: &Webview,
    app: &AppHandle,
    payload: platform::ClipboardPayload,
    source_record_id: Option<String>,
    caller_kind: nami::model::WindowKind,
    success_feedback_kind: &'static str,
) -> Result<OperationResult, String> {
    let operation = on_main(app, |app| {
        let state = app.state::<AppState>();
        let operation = state.operation.fetch_add(1, Ordering::SeqCst) + 1;
        state.image_text_operation.fetch_add(1, Ordering::SeqCst);
        operation
    })
    .await?;
    let state = app.state::<AppState>();
    let write = state.clipboard_writes.lock().await;
    let feedback_window = window.clone();
    let window_for_main = window.clone();
    let initial = on_main(app, move |app| {
        let state = app.state::<AppState>();
        if state.operation.load(Ordering::SeqCst) != operation {
            return Err(OperationResult::failed(
                "cancelled",
                None,
                platform::clipboard_version(),
            ));
        }
        // Fail silently without modifying the clipboard, hiding the window, or promoting
        // the source record whenever auto-paste cannot be delivered to a live target.
        let Some(target) = *nami::lock_or_recover(&state.target) else {
            return Err(OperationResult::failed(
                "target_unavailable",
                None,
                platform::clipboard_version(),
            ));
        };
        if !platform::accessibility() {
            return Err(OperationResult::failed(
                "permission_required",
                None,
                platform::clipboard_version(),
            ));
        }
        if !platform::target_alive(target) {
            return Err(OperationResult::failed(
                "target_unavailable",
                None,
                platform::clipboard_version(),
            ));
        }
        let version = match platform::write_clipboard(&payload) {
            Ok(version) => version,
            Err((code, version)) => {
                return Err(OperationResult::failed(
                    code,
                    version,
                    platform::clipboard_version(),
                ));
            }
        };
        state.clipboard_version.store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(
            &app,
            crate::tray_menu::format_recent_copy_title_for_payload(&payload).as_deref(),
        );
        let written_at = std::time::Instant::now();
        let return_session = if platform::capabilities().native_history
            && window_for_main.window().is_focused().unwrap_or(false)
        {
            pinned_paste_session_for(&nami::lock_or_recover(&state.windows), caller_kind)
        } else {
            None
        };
        let pinned = {
            let windows = nami::lock_or_recover(&state.windows);
            match caller_kind {
                nami::model::WindowKind::Translation => windows.translation_pinned,
                nami::model::WindowKind::Clipboard => windows.clipboard_pinned,
            }
        };
        if !pinned {
            match caller_kind {
                nami::model::WindowKind::Translation => {
                    let _ = windows::hide_after_translation_use(&app);
                }
                nami::model::WindowKind::Clipboard => {
                    let _ = windows::hide_after_clipboard_use(&app);
                }
            }
        }
        if !platform::activate(target) {
            return Err(OperationResult::failed(
                "target_unavailable",
                Some(version),
                platform::clipboard_version(),
            ));
        }
        Ok((target, version, written_at, return_session))
    })
    .await?;
    let promote_record_id = source_record_id
        .filter(|_| nami::lock_or_recover(&state.clipboard_options).promote_on_paste);
    let (target, version, written_at, return_session) = match initial {
        Ok(values) => {
            if let Some(record_id) = promote_record_id {
                let _ = promote_pasted_record(app, record_id).await;
            }
            values
        }
        Err(result) => {
            if result.copy_status == "current" {
                if let Some(record_id) = promote_record_id {
                    let _ = promote_pasted_record(app, record_id).await;
                }
            }
            drop(write);
            if caller_kind == nami::model::WindowKind::Clipboard {
                emit_paste_feedback_with_success(
                    app,
                    &state,
                    &feedback_window,
                    &result,
                    success_feedback_kind,
                );
            }
            return Ok(result);
        }
    };
    drop(write);
    let result = deliver_pasted_keys(
        app,
        target,
        version,
        written_at,
        false,
        operation,
        return_session,
    )
    .await?;
    if caller_kind == nami::model::WindowKind::Clipboard {
        emit_paste_feedback_with_success(
            app,
            &state,
            &feedback_window,
            &result,
            success_feedback_kind,
        );
    }
    Ok(result)
}

#[tauri::command]
pub async fn clipboard_text_copy(
    window: Webview,
    app: AppHandle,
    text: String,
    source_record_id: Option<String>,
) -> Result<(), String> {
    authorize(&window, crate::FLOATING_WEBVIEWS)?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    if text.is_empty() || text.contains('\0') || text.len() > nami::clipboard::MAX_TEXT_BYTES {
        return Err("invalid_argument".into());
    }
    if source_record_id
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.len() > 160)
    {
        return Err("invalid_argument".into());
    }
    clipboard_text_copy_inner(&app, text, source_record_id).await
}

#[tauri::command]
pub async fn clipboard_text_paste(
    window: Webview,
    app: AppHandle,
    text: String,
    source_record_id: Option<String>,
) -> Result<OperationResult, String> {
    authorize(&window, crate::FLOATING_WEBVIEWS)?;
    let caller_kind = if window.label() == "translation" {
        nami::model::WindowKind::Translation
    } else {
        nami::model::WindowKind::Clipboard
    };
    let caps = platform::capabilities();
    if !caps.auto_paste || !caps.clipboard_write {
        return Err("platform_unavailable".into());
    }
    if text.is_empty() || text.contains('\0') || text.len() > nami::clipboard::MAX_TEXT_BYTES {
        return Err("invalid_argument".into());
    }
    if source_record_id
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.len() > 160)
    {
        return Err("invalid_argument".into());
    }
    clipboard_payload_paste_inner(
        &window,
        &app,
        platform::ClipboardPayload::Text(text),
        source_record_id,
        caller_kind,
        "pasted",
    )
    .await
}

async fn decode_validated_png_base64(image_base64: String) -> Result<Vec<u8>, String> {
    if image_base64.is_empty() {
        return Err("invalid_argument".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let bytes =
            crate::media::decode_base64_bounded(&image_base64, nami::clipboard::MAX_IMAGE_BYTES)
                .ok_or("invalid_argument")?;
        if bytes.is_empty() {
            return Err("invalid_argument".to_owned());
        }
        platform::clipboard_image_preview(&bytes, ENLARGED_IMAGE_MAX_PIXELS).map_err(str::to_owned)
    })
    .await
    .map_err(|_| "image_decode_failed".to_owned())?
}

#[tauri::command]
pub async fn clipboard_data_image_copy(
    window: Webview,
    app: AppHandle,
    image_base64: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let png_bytes = match decode_validated_png_base64(image_base64).await {
        Ok(bytes) => bytes,
        Err(_) => {
            emit_clipboard_feedback(&app, &window, "copyFailed");
            return Ok(OperationResult::failed(
                "invalid_argument",
                None,
                platform::clipboard_version(),
            ));
        }
    };
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let payload_bytes = png_bytes.clone();
    let written = on_main(&app, move |app| {
        let version = platform::write_clipboard(&platform::ClipboardPayload::Image {
            bytes: payload_bytes,
            extension: "png".into(),
        })
        .map_err(|(code, _)| code.to_owned())?;
        app.state::<AppState>()
            .clipboard_version
            .store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(&app, None);
        Ok::<_, String>(())
    })
    .await?;
    if written.is_err() {
        emit_clipboard_feedback(&app, &window, "copyFailed");
        return Ok(OperationResult::failed(
            "copy_failed",
            None,
            platform::clipboard_version(),
        ));
    }
    if let Err(error) =
        crate::clipboard_runtime::persist_screenshot_image_copy(&app, png_bytes, None).await
    {
        eprintln!("Nami clipboard history after preview image copy: {error}");
    }
    emit_clipboard_feedback(&app, &window, "copiedPreviewImage");
    Ok(OperationResult {
        status: "dispatched",
        copy_status: "current",
        code: None,
    })
}

#[tauri::command]
pub async fn clipboard_data_image_paste(
    window: Webview,
    app: AppHandle,
    image_base64: String,
    source_record_id: Option<String>,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let caps = platform::capabilities();
    if !caps.auto_paste || !caps.clipboard_write {
        return Err("platform_unavailable".into());
    }
    if source_record_id
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.len() > 160)
    {
        return Err("invalid_argument".into());
    }
    let png_bytes = match decode_validated_png_base64(image_base64).await {
        Ok(bytes) => bytes,
        Err(_) => {
            emit_clipboard_feedback(&app, &window, "pasteFailed");
            return Ok(OperationResult::failed(
                "invalid_argument",
                None,
                platform::clipboard_version(),
            ));
        }
    };
    let payload = platform::prepare_image_paste(platform::ClipboardPayload::Image {
        bytes: png_bytes,
        extension: "png".into(),
    });
    clipboard_payload_paste_inner(
        &window,
        &app,
        payload,
        source_record_id,
        nami::model::WindowKind::Clipboard,
        "pastedPreviewImage",
    )
    .await
}

#[tauri::command]
pub async fn clipboard_open_url(
    window: Webview,
    app: AppHandle,
    url: String,
) -> Result<(), String> {
    use nami::clipboard::open_target;
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_open_target {
        return Err("platform_unavailable".into());
    }
    let execution = match open_target::resolve_url_execution(&url) {
        Ok(execution) => execution,
        Err(error) => {
            emit_clipboard_feedback(&app, &window, "actionFailed");
            return Err(error);
        }
    };
    let result = on_main(&app, move |_| platform::open_clipboard_target(execution)).await?;
    match result {
        Ok(()) => {
            emit_clipboard_feedback(&app, &window, "opened");
            Ok(())
        }
        Err(error) => {
            emit_clipboard_feedback(&app, &window, "actionFailed");
            Err(error)
        }
    }
}

#[tauri::command]
pub async fn clipboard_open_target(
    window: Webview,
    app: AppHandle,
    record_id: String,
    file_index: Option<usize>,
    execute: bool,
) -> Result<Option<&'static str>, String> {
    use nami::clipboard::open_target::{self, OpenExecution};
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_open_target {
        return Err("platform_unavailable".into());
    }
    let missing_record_id = record_id.clone();
    let (record, image_paths) = crate::clipboard_runtime::database_read(&app, move |database| {
        let record = database.clipboard_record(&record_id)?;
        let image_paths = if record.kind == "image" {
            database
                .clipboard_file_representation_for_record(&record)?
                .map(|value| value.paths)
        } else {
            None
        };
        Ok((record, image_paths))
    })
    .await?;
    let (execution, skipped_missing) = match tauri::async_runtime::spawn_blocking(
        move || -> Result<(Option<OpenExecution>, bool), String> {
            let target = match (&record.kind[..], image_paths.as_deref()) {
                ("image", Some(paths)) => open_target::resolve_paths(paths, file_index)?,
                _ => open_target::resolve(&record.kind, &record.text, file_index)?,
            };
            let Some(target) = target else {
                return Ok((None, false));
            };
            let total_files = match &target {
                open_target::OpenTarget::Files(paths) => paths.len(),
                _ => 0,
            };
            let execution = open_target::resolve_execution(target, &record.kind, execute)?;
            let skipped = execute
                && total_files > 1
                && matches!(
                    &execution,
                    Some(OpenExecution::RevealFiles(existing)) if existing.len() < total_files
                );
            Ok((execution, skipped))
        },
    )
    .await
    .map_err(|_| "storage_worker")?
    {
        Ok(resolved) => resolved,
        Err(error) => {
            if execute {
                if error == "clipboard_file_missing" {
                    emit_clipboard_file_status_changed(&app, Some(&window), &missing_record_id);
                    emit_clipboard_feedback(&app, &window, "copyFileMissing");
                } else if error == "clipboard_file_denied" {
                    emit_clipboard_file_status_changed(&app, Some(&window), &missing_record_id);
                    emit_clipboard_feedback(&app, &window, "copyFileDenied");
                } else {
                    emit_clipboard_feedback(&app, &window, "actionFailed");
                }
            }
            return Err(error);
        }
    };
    let Some(execution) = execution else {
        return Ok(None);
    };
    let kind = execution.ui_kind();
    if execute {
        if skipped_missing {
            emit_clipboard_file_status_changed(&app, None, &missing_record_id);
        }
        let open_result = if matches!(
            execution,
            OpenExecution::OpenFile(_) | OpenExecution::RevealFiles(_)
        ) {
            // Opening or revealing via NSWorkspace can trigger AppKit event loops, which
            // must not run inside a tao window event handler callback. The platform queues
            // it to the main queue; the command returns before the target app/Finder answers.
            platform::open_clipboard_target(execution)
        } else {
            on_main(&app, |_| platform::open_clipboard_target(execution)).await?
        };
        match open_result {
            Ok(()) => emit_clipboard_feedback(&app, &window, "opened"),
            Err(error) => {
                emit_clipboard_feedback(&app, &window, "actionFailed");
                return Err(error);
            }
        }
    }
    Ok(Some(kind))
}

#[tauri::command]
pub async fn clipboard_record_has_text(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<bool, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    crate::clipboard_text::has_text(&app, record_id).await
}

#[tauri::command]
pub async fn clipboard_record_process(
    window: Webview,
    app: AppHandle,
    record_id: String,
    action: String,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    app.state::<AppState>()
        .operation
        .fetch_add(1, Ordering::SeqCst);
    if action == "translate" {
        app.state::<AppState>()
            .enlarged_preview_operation
            .fetch_add(1, Ordering::SeqCst);
        if platform::enlarged_qr_visible() {
            let _ = app.run_on_main_thread(platform::hide_enlarged_qr);
        }
    }
    crate::clipboard_text::process(&app, record_id, action).await
}

#[tauri::command]
pub fn clipboard_translation_take(
    window: Webview,
    app: AppHandle,
) -> Result<Option<crate::ClipboardTranslationContext>, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let context = nami::lock_or_recover(&state.clipboard_translation).take();
    Ok(context)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardRecordUpdateResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_pinned: Option<bool>,
}

#[derive(Default)]
struct ClipboardRecordUpdateOutcome {
    invalidated_id: Option<String>,
    deleted_kind: Option<String>,
    deleted_unreferenced_image_path: Option<String>,
    deleted_file_paths: Vec<std::path::PathBuf>,
    removed_link_text: Option<String>,
    unreferenced_blobs: Vec<String>,
    is_pinned: Option<bool>,
    feedback: Option<&'static str>,
}

async fn clipboard_record_update_inner(
    app: &AppHandle,
    record_id: String,
    action: String,
    title: Option<String>,
    text: Option<String>,
    bookmark_id: Option<String>,
    bookmark_ids: Option<Vec<String>>,
) -> Result<(ClipboardRecordUpdateResult, Option<&'static str>), String> {
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let root = crate::clipboard_runtime::image_root(app)?;
    let deleting = action == "delete";
    let outcome = crate::clipboard_runtime::database(app, move |database| {
        if action == "edit" {
            if bookmark_id.is_some() || bookmark_ids.is_some() {
                return Err("invalid_argument".into());
            }
            let edit = database.clipboard_edit_with_outcome(
                &record_id,
                title.as_deref().ok_or("invalid_argument")?,
                text.as_deref(),
            )?;
            return Ok(ClipboardRecordUpdateOutcome {
                invalidated_id: edit.text_changed.then_some(record_id),
                removed_link_text: edit.removed_link_text,
                unreferenced_blobs: edit.unreferenced_blobs,
                feedback: Some("saved"),
                ..Default::default()
            });
        }
        if action == "bookmark" {
            if title.is_some()
                || text.is_some()
                || (bookmark_id.is_some() && bookmark_ids.is_some())
            {
                return Err("invalid_argument".into());
            }
            let bookmarked = if let Some(ref ids) = bookmark_ids {
                database.clipboard_set_bookmarks(&record_id, ids)?;
                !ids.is_empty()
            } else {
                database.clipboard_set_bookmark(&record_id, bookmark_id.as_deref())?;
                bookmark_id.is_some()
            };
            return Ok(ClipboardRecordUpdateOutcome {
                feedback: Some(if bookmarked {
                    "bookmarked"
                } else {
                    "unbookmarked"
                }),
                ..Default::default()
            });
        }
        if title.is_some() || text.is_some() || bookmark_id.is_some() || bookmark_ids.is_some() {
            return Err("invalid_argument".into());
        }
        // Read lightweight metadata first so pin/favorite/delete never hydrate multi-MiB external blobs.
        let existing_meta = matches!(action.as_str(), "delete" | "pin" | "favorite")
            .then(|| database.clipboard_record_meta(&record_id).ok())
            .flatten();
        let (
            deleted_kind,
            deleted_image_path,
            deleted_file_paths,
            removed_link_text,
            is_pinned,
            feedback,
        ) = match action.as_str() {
            "delete" => {
                let kind = existing_meta.as_ref().map(|r| r.kind.clone());
                let image_path = existing_meta
                    .as_ref()
                    .filter(|r| r.kind == "image")
                    .and_then(|r| r.image_path.clone());
                let file_paths = if kind.as_deref() == Some("files") {
                    database
                        .clipboard_file_representation(&record_id)
                        .ok()
                        .flatten()
                        .map(|rep| rep.paths)
                        .or_else(|| {
                            database
                                .clipboard_record(&record_id)
                                .ok()
                                .and_then(|r| nami::clipboard::parse_file_paths(&r.text).ok())
                        })
                        .unwrap_or_default()
                        .into_iter()
                        .map(std::path::PathBuf::from)
                        .collect()
                } else {
                    Vec::new()
                };
                let text = existing_meta
                    .as_ref()
                    .filter(|r| r.kind == "text" && r.text_subtype.as_deref() == Some("link"))
                    .and_then(|_| database.clipboard_record(&record_id).ok())
                    .map(|r| r.text);
                (kind, image_path, file_paths, text, None, Some("deleted"))
            }
            "pin" => {
                let next = existing_meta.map(|r| !r.is_pinned);
                let kind = next.map(|pinned| if pinned { "pinned" } else { "unpinned" });
                (None, None, Vec::new(), None, next, kind)
            }
            "favorite" => {
                let kind = existing_meta.map(|r| {
                    if !r.is_favorite {
                        "bookmarked"
                    } else {
                        "unbookmarked"
                    }
                });
                (None, None, Vec::new(), None, None, kind)
            }
            _ => (None, None, Vec::new(), None, None, None),
        };
        let candidate_blobs = if action == "delete" {
            database.clipboard_record_blobs(&record_id)?
        } else {
            Vec::new()
        };
        database.clipboard_update(&record_id, &action)?;
        let deleted_unreferenced_image_path = deleted_image_path
            .filter(|rel| !database.clipboard_image_referenced(rel).unwrap_or(true));
        let unreferenced_blobs = if candidate_blobs.is_empty() {
            Vec::new()
        } else {
            database.filter_unreferenced_blobs(candidate_blobs)?
        };
        Ok(ClipboardRecordUpdateOutcome {
            invalidated_id: (action == "delete").then_some(record_id),
            deleted_kind,
            deleted_unreferenced_image_path,
            deleted_file_paths,
            removed_link_text,
            unreferenced_blobs,
            is_pinned,
            feedback,
        })
    })
    .await?;
    if let Some(old_text) = outcome.removed_link_text {
        crate::link_preview::purge_deleted_link_caches(app, vec![old_text], false).await;
    }
    if let Some(invalidated_id) = outcome.invalidated_id {
        crate::media::invalidate_preview_source(&invalidated_id);
        let (active_changed, exited_translate) = {
            let mut regions = nami::lock_or_recover(&state.windows);
            regions.forget_clipboard_detail_mode(&invalidated_id)
        };
        if exited_translate {
            state.clipboard_side_translation.clear();
            nami::lock_or_recover(&state.clipboard_translation).take();
        } else {
            let mut pending = nami::lock_or_recover(&state.clipboard_translation);
            if pending
                .as_ref()
                .is_some_and(|context| context.record_id == invalidated_id)
            {
                pending.take();
            }
        }
        if active_changed {
            let _ = on_main(app, |app| windows::emit_state(&app)).await;
        }
    }
    crate::clipboard_runtime::changed_immediate(app)?;
    if !outcome.unreferenced_blobs.is_empty() {
        crate::clipboard_preferences::unlink_blobs_locked(app, outcome.unreferenced_blobs).await;
    }
    if deleting {
        match outcome.deleted_kind.as_deref() {
            Some("text") => {
                // Deleting a text record cannot affect image verification, OCR/QR, or file thumbnails.
            }
            Some("image") => {
                if let Some(rel) = outcome.deleted_unreferenced_image_path.as_deref() {
                    state.verified_image_cache.remove(&root, rel);
                    if let Some(filename) = rel.rsplit('/').next() {
                        if let Some(fingerprint) = filename.split('.').next() {
                            crate::clipboard_text::remove_image_text_cache_key(fingerprint);
                        }
                    }
                }
                if crate::clipboard_preferences::retry_image_deletions_locked(app, root).await? {
                    return Err("clipboard_cleanup_failed".into());
                }
            }
            Some("files") => {
                state
                    .verified_image_cache
                    .remove_local_probes_for_paths(&outcome.deleted_file_paths);
                crate::media::remove_file_thumbs_for_paths(app, outcome.deleted_file_paths);
            }
            _ => {}
        }
    }
    Ok((
        ClipboardRecordUpdateResult {
            is_pinned: outcome.is_pinned,
        },
        outcome.feedback,
    ))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn clipboard_record_update(
    window: Webview,
    app: AppHandle,
    record_id: String,
    action: String,
    title: Option<String>,
    text: Option<String>,
    bookmark_id: Option<String>,
    bookmark_ids: Option<Vec<String>>,
) -> Result<ClipboardRecordUpdateResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let emit_error = action != "edit";
    match clipboard_record_update_inner(
        &app,
        record_id,
        action,
        title,
        text,
        bookmark_id,
        bookmark_ids,
    )
    .await
    {
        Ok((result, feedback)) => {
            if let Some(kind) = feedback {
                emit_clipboard_feedback(&app, &window, kind);
            }
            Ok(result)
        }
        Err(error) => {
            if emit_error {
                emit_clipboard_feedback(&app, &window, "actionFailed");
            }
            Err(error)
        }
    }
}

#[tauri::command]
pub async fn clipboard_record_reorder(
    window: Webview,
    app: AppHandle,
    scope: String,
    record_id: String,
    before_id: Option<String>,
    after_id: Option<String>,
    bookmark_id: Option<String>,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let parsed_scope = nami::clipboard::ClipboardReorderScope::parse(&scope)?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    crate::clipboard_runtime::database(&app, move |database| {
        database.clipboard_reorder_in_bookmark(
            parsed_scope,
            &record_id,
            before_id.as_deref(),
            after_id.as_deref(),
            bookmark_id.as_deref(),
        )
    })
    .await?;
    crate::clipboard_runtime::changed_immediate(&app)?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkGroupDeleteResult {
    pub removed: usize,
}

#[tauri::command]
pub async fn bookmark_group_create(
    window: Webview,
    app: AppHandle,
    name: String,
    color: String,
) -> Result<nami::clipboard::BookmarkGroup, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let (group, groups) = crate::clipboard_runtime::database(&app, move |database| {
        let group = database.bookmark_group_create(&name, &color)?;
        let groups = database.bookmark_groups()?;
        Ok((group, groups))
    })
    .await?;
    crate::clipboard_runtime::sync_bookmark_groups(&app, groups)?;
    Ok(group)
}

#[tauri::command]
pub async fn bookmark_group_update(
    window: Webview,
    app: AppHandle,
    id: String,
    name: String,
    color: String,
) -> Result<nami::clipboard::BookmarkGroup, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let (group, groups) = crate::clipboard_runtime::database(&app, move |database| {
        let group = database.bookmark_group_update(&id, &name, &color)?;
        let groups = database.bookmark_groups()?;
        Ok((group, groups))
    })
    .await?;
    crate::clipboard_runtime::sync_bookmark_groups(&app, groups)?;
    Ok(group)
}

#[tauri::command]
pub async fn bookmark_group_record_count(
    window: Webview,
    app: AppHandle,
    id: String,
) -> Result<usize, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    crate::clipboard_runtime::database_read(&app, move |database| {
        database.bookmark_group_record_count(&id)
    })
    .await
}

#[tauri::command]
pub async fn bookmark_group_delete(
    window: Webview,
    app: AppHandle,
    id: String,
    delete_records: bool,
) -> Result<BookmarkGroupDeleteResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let root = crate::clipboard_runtime::image_root(&app)?;
    let active_detail_id = nami::lock_or_recover(&state.windows)
        .clipboard_detail_id
        .clone();
    let (removed, had_files, active_detail_deleted, removed_link_texts, unreferenced_blobs, groups) =
        crate::clipboard_runtime::database(&app, move |database| {
            let candidate_blobs = if delete_records {
                database.bookmark_group_blobs(&id)?
            } else {
                Vec::new()
            };
            let (removed, had_files, active_detail_deleted, removed_link_texts) =
                database.bookmark_group_delete(&id, delete_records, active_detail_id.as_deref())?;
            let unreferenced_blobs = if candidate_blobs.is_empty() {
                Vec::new()
            } else {
                database.filter_unreferenced_blobs(candidate_blobs)?
            };
            let groups = database.bookmark_groups()?;
            Ok((
                removed,
                had_files,
                active_detail_deleted,
                removed_link_texts,
                unreferenced_blobs,
                groups,
            ))
        })
        .await?;
    if !removed_link_texts.is_empty() {
        crate::link_preview::purge_deleted_link_caches(&app, removed_link_texts, false).await;
    }
    if active_detail_deleted {
        let detail_id = {
            nami::lock_or_recover(&state.windows)
                .clipboard_detail_id
                .clone()
        };
        if let Some(detail_id) = detail_id {
            let (active_changed, exited_translate) = {
                let mut regions = nami::lock_or_recover(&state.windows);
                regions.forget_clipboard_detail_mode(&detail_id)
            };
            if exited_translate {
                state.clipboard_side_translation.clear();
                nami::lock_or_recover(&state.clipboard_translation).take();
            } else {
                let mut pending = nami::lock_or_recover(&state.clipboard_translation);
                if pending
                    .as_ref()
                    .is_some_and(|context| context.record_id == detail_id)
                {
                    pending.take();
                }
            }
            if active_changed {
                let _ = on_main(&app, |app| windows::emit_state(&app)).await;
            }
        }
    }
    crate::clipboard_runtime::sync_bookmark_groups(&app, groups)?;
    crate::clipboard_runtime::changed_immediate(&app)?;
    if delete_records && removed > 0 {
        crate::clipboard_preferences::unlink_blobs_locked(&app, unreferenced_blobs).await;
        state.verified_image_cache.clear();
        crate::media::clear_runtime_media_caches();
        crate::clipboard_text::clear_image_text_cache();
        if had_files {
            crate::media::remove_file_thumbs(&app);
        }
        if crate::clipboard_preferences::retry_image_deletions_locked(&app, root).await? {
            return Err("clipboard_cleanup_failed".into());
        }
    }
    Ok(BookmarkGroupDeleteResult { removed })
}

#[tauri::command]
pub async fn clipboard_link_favicons_prefetch(
    window: Webview,
    app: AppHandle,
    hosts: Vec<String>,
) -> Result<crate::link_preview::FaviconPrefetchResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::link_preview::prefetch_favicons(&app, hosts)
    })
    .await
    .map_err(|_| "storage_worker".to_owned())
}

#[tauri::command]
pub async fn clipboard_link_preview_get(
    window: Webview,
    app: AppHandle,
    record_id: String,
    request_id: Option<u64>,
) -> Result<crate::link_preview::LinkPreviewResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    if !nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_link_preview_enabled()
    {
        return Ok(crate::link_preview::LinkPreviewResult::default());
    }
    let request = app
        .state::<AppState>()
        .link_preview
        .begin_request(request_id);
    let id = record_id.clone();
    let Some(text) = crate::clipboard_runtime::database_read(&app, move |database| {
        database.clipboard_preview_link(&id)
    })
    .await?
    else {
        return Ok(crate::link_preview::LinkPreviewResult::default());
    };
    Ok(crate::link_preview::load_detail_preview(&app, record_id, text, request).await)
}

#[tauri::command]
pub fn clipboard_link_preview_cancel(
    window: Webview,
    app: AppHandle,
    request_id: Option<u64>,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    app.state::<AppState>()
        .link_preview
        .cancel_request(request_id);
    Ok(())
}

const RECORDING_TYPES_TARGETS: [&str; 4] =
    ["translation", "clipboard", "clipboard-detail", "settings"];

#[tauri::command]
pub async fn clipboard_recording_type_set(
    window: Webview,
    app: AppHandle,
    kind: nami::clipboard::RecordingKind,
    enabled: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut types = *nami::lock_or_recover(&state.clipboard_recording_types);
    let was_recording_any_type = types.any();
    types.set(kind, enabled);
    let value = serde_json::to_string(&types).map_err(|_| "storage_record")?;
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("clipboard_recording_types", &value)
    })
    .await?;
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if !was_recording_any_type && types.any() {
            state
                .clipboard_version
                .store(platform::clipboard_version(), Ordering::SeqCst);
        }
        *nami::lock_or_recover(&state.clipboard_recording_types) = types;
    })
    .await?;
    for label in RECORDING_TYPES_TARGETS {
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit("clipboard_recording_types_changed", types);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn clipboard_shortcut_set(
    window: Webview,
    app: AppHandle,
    binding: Option<crate::shortcuts::KeyBinding>,
    enabled: Option<bool>,
    restore: Option<bool>,
) -> Result<(), String> {
    use crate::shortcuts::{clipboard_binding, validate_clipboard_binding};
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    authorize(&window, &["settings"])?;
    if !platform::capabilities().selection {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let mut shortcut = nami::lock_or_recover(&state.clipboard_shortcut).clone();
    let defaults = if restore.unwrap_or(false) {
        Some(
            nami::lock_or_recover(&state.clipboard_options)
                .record_shortcuts
                .restore_clipboard()?,
        )
    } else {
        None
    };
    if enabled.is_some() || (defaults.is_some() && binding.is_some()) {
        return Err("invalid_argument".into());
    }
    let value = {
        let preferences = nami::lock_or_recover(&state.translation_preferences);
        let options = nami::lock_or_recover(&state.clipboard_options);
        shortcut.binding = defaults
            .as_ref()
            .map(|_| clipboard_binding())
            .or(binding)
            .map(|binding| {
                let binding = validate_clipboard_binding(binding, &preferences.shortcuts)?;
                crate::shortcuts::validate_quick_paste_reservation(&binding)?;
                Ok::<_, String>(binding)
            })
            .transpose()?;
        let records = defaults.as_ref().unwrap_or(&options.record_shortcuts);
        if shortcut
            .binding
            .as_ref()
            .is_some_and(|binding| records.conflicts(binding, None))
            || defaults.is_some() && preferences.shortcuts.conflicts_with_records(records)
        {
            return Err("shortcut_clipboard_panel".into());
        }
        shortcut.enabled = true;
        serde_json::to_string(&shortcut.binding).map_err(|_| "storage_record")?
    };
    let next = shortcut
        .binding
        .as_ref()
        .map(crate::binding_shortcut)
        .transpose()?;
    let defaults_json = defaults
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| "storage_record")?;
    let staged = stage_global_shortcuts(&app, next).await?;
    let saved = crate::clipboard_runtime::database(&app, move |database| {
        if let Some(records) = defaults_json {
            database.reset_clipboard_shortcuts(&value, &records)
        } else {
            database.preference_set("clipboard_shortcut", &value)?;
            database.preference_set("clipboard_shortcut_enabled", "true")
        }
    })
    .await;
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if let Err(error) = saved {
            for shortcut in staged {
                let _ = app.global_shortcut().unregister(shortcut);
            }
            return Err(error);
        }
        nami::lock_or_recover(&state.registered_shortcuts).extend(staged);
        *nami::lock_or_recover(&state.clipboard_shortcut) = shortcut;
        if let Some(defaults) = defaults {
            nami::lock_or_recover(&state.clipboard_options).record_shortcuts = defaults;
            crate::clipboard_preferences::publish_controls(&app, &state);
        }
        crate::sync_global_shortcuts(&app);
        Ok(())
    })
    .await??;
    emit_clipboard_binding_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn clipboard_files(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<nami::clipboard::FilesPreviewSummary, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let record_id_for_backfill = record_id.clone();
    let (record, directory_paths) =
        crate::clipboard_runtime::database_read(&app, move |database| {
            let record = database.clipboard_record(&record_id)?;
            let directory_paths = if record.kind == "files" {
                database.clipboard_directory_paths(&record_id)?
            } else {
                Vec::new()
            };
            Ok((record, directory_paths))
        })
        .await?;
    if record.kind != "files" {
        return Err("invalid_argument".into());
    }
    let image_file_preview = nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_image_file_preview_enabled();
    let (summary, updated_dirs) = {
        let _fs_permit = detail_fs_semaphore()
            .acquire()
            .await
            .map_err(|_| "storage_worker".to_owned())?;
        tauri::async_runtime::spawn_blocking(move || {
            let (mut summary, targets, single_meta) =
                nami::clipboard::file_preview_summary_with_options_and_meta(
                    &record.text,
                    &directory_paths,
                    image_file_preview,
                )?;
            let updated_dirs =
                nami::clipboard::merge_observed_directory_paths(&directory_paths, &summary.entries);
            let mut rendered_any = false;
            summary.stack_icons = targets
                .into_iter()
                .map(|target| {
                    let (icon_data_url, rendered) = resolve_file_icon_url(
                        &target.path,
                        target.exists,
                        target.is_dir,
                        single_meta.as_ref(),
                        target.extension_only,
                    );
                    rendered_any |= rendered;
                    nami::clipboard::FilesPreviewIcon {
                        is_dir: target.is_dir,
                        exists: target.exists,
                        icon_data_url,
                    }
                })
                .collect();
            if rendered_any {
                platform::release_allocator_memory();
            }
            Ok::<_, String>((summary, updated_dirs))
        })
        .await
        .map_err(|_| "storage_worker")??
    };
    if let Some(updated_dirs) = updated_dirs {
        let _ = crate::clipboard_runtime::database(&app, move |database| {
            database.clipboard_set_directory_paths(&record_id_for_backfill, &updated_dirs)
        })
        .await;
    }
    Ok(summary)
}

#[tauri::command]
pub async fn clipboard_image(
    window: Webview,
    app: AppHandle,
    record_id: String,
    max_pixels: Option<u32>,
) -> Result<tauri::ipc::Response, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let max_pixels = max_pixels.unwrap_or(1024);
    let bytes = crate::media::load_image_preview(&app, record_id, max_pixels, None).await?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::{
        image_history_paste, paste_release_result, remaining_image_settle, PasteFocusReturn,
        PinnedPasteSession, WindowState, PASTE_FOCUS_RETURN_DELAY, PASTE_KEY_GAP,
    };
    use crate::platform::ClipboardPayload;
    use std::time::Duration;

    #[test]
    fn secondary_copy_falls_back_to_the_saved_primary_without_using_source() {
        let mut record: nami::model::TranslationOutput = serde_json::from_value(serde_json::json!({
            "id":"copy-test", "text":"source", "sourceLanguage":"auto", "targetLanguages":["en"],
            "translations":["primary"],
            "translation":{"requestedSource":"auto","engine":"edge","strategyVersion":1,"detections":[]}
        })).unwrap();
        assert_eq!(
            super::translation_copy_part(&record, "secondary"),
            Some("primary")
        );
        record.translations.push("secondary".into());
        assert_eq!(
            super::translation_copy_part(&record, "secondary"),
            Some("secondary")
        );
        assert_eq!(
            super::translation_copy_part(&record, "primary"),
            Some("primary")
        );
        record.translations.clear();
        assert_eq!(super::translation_copy_part(&record, "secondary"), None);
    }

    #[test]
    fn late_ocr_cannot_reserve_a_translation_after_a_newer_request() {
        let revision = std::sync::atomic::AtomicU64::new(7);
        assert_eq!(super::reserve_translation(&revision, Some(7)), Ok(8));
        assert_eq!(super::reserve_translation(&revision, None), Ok(9));
        assert_eq!(
            super::reserve_translation(&revision, Some(8)),
            Err("cancelled".into())
        );
        assert_eq!(revision.load(std::sync::atomic::Ordering::SeqCst), 9);
        assert_eq!(super::reserve_translation(&revision, Some(9)), Ok(10));
    }

    #[test]
    fn image_click_waits_out_the_clipboard_notice_off_the_main_thread() {
        let image = ClipboardPayload::Image {
            bytes: vec![1],
            extension: "png".into(),
        };
        let snapshot = ClipboardPayload::FilesImage {
            paths: vec!["/tmp/nami-snapshot.png".into()],
            bytes: vec![1],
            extension: "png".into(),
            image_fallback: true,
        };
        let text = ClipboardPayload::Text("hello".into());
        let file = ClipboardPayload::Files(vec!["/tmp/nami-note.txt".into()]);
        let attached = ClipboardPayload::FilesImage {
            paths: vec!["/tmp/nami-photo.png".into()],
            bytes: vec![1],
            extension: "png".into(),
            image_fallback: false,
        };
        assert!(image_history_paste(&image));
        assert!(image_history_paste(&snapshot));
        assert!(!image_history_paste(&text));
        assert!(!image_history_paste(&file));
        assert!(!image_history_paste(&attached));
        assert_eq!(
            remaining_image_settle(true, Duration::ZERO),
            Duration::from_millis(200)
        );
        assert_eq!(
            remaining_image_settle(true, Duration::from_millis(199)),
            Duration::from_millis(1)
        );
        assert_eq!(
            remaining_image_settle(true, Duration::from_millis(200)),
            Duration::ZERO
        );
        assert_eq!(
            remaining_image_settle(true, Duration::from_millis(500)),
            Duration::ZERO
        );
        assert_eq!(
            remaining_image_settle(false, Duration::ZERO),
            Duration::ZERO
        );
        assert_eq!(PASTE_KEY_GAP, Duration::from_millis(15));
        assert_eq!(PASTE_FOCUS_RETURN_DELAY, Duration::from_millis(60));
    }

    #[test]
    fn paste_focus_return_requires_the_original_pinned_clipboard_session() {
        let window = WindowState {
            clipboard_visible: true,
            clipboard_pinned: true,
            records_session: 3,
            ..WindowState::default()
        };
        let handoff = PasteFocusReturn {
            session: PinnedPasteSession::Clipboard(3),
            operation: 7,
            activation: 9,
        };
        assert!(handoff.still_owned(&window, 7, 9));
        assert!(!handoff.still_owned(&window, 8, 9));
        assert!(!handoff.still_owned(&window, 7, 10));
        for changed in [
            WindowState {
                clipboard_visible: false,
                ..window.clone()
            },
            WindowState {
                clipboard_pinned: false,
                ..window.clone()
            },
            WindowState {
                records_editor_open: true,
                ..window.clone()
            },
            WindowState {
                records_session: 4,
                ..window
            },
        ] {
            assert!(!handoff.still_owned(&changed, 7, 9));
        }

        let standalone = WindowState {
            standalone_translation_visible: true,
            translation_pinned: true,
            standalone_focus: 5,
            ..WindowState::default()
        };
        let standalone_handoff = PasteFocusReturn {
            session: PinnedPasteSession::StandaloneTranslation(5),
            operation: 11,
            activation: 12,
        };
        assert!(standalone_handoff.still_owned(&standalone, 11, 12));
        assert!(!standalone_handoff.still_owned(
            &WindowState {
                translation_pinned: false,
                ..standalone.clone()
            },
            11,
            12
        ));
        assert!(!standalone_handoff.still_owned(
            &WindowState {
                standalone_focus: 6,
                ..standalone
            },
            11,
            12
        ));
    }

    #[test]
    fn paste_release_keeps_a_changed_clipboard_ahead_of_a_lost_focus() {
        assert_eq!(paste_release_result(true, true), Ok(()));
        assert_eq!(paste_release_result(true, false), Err("clipboard_changed"));
        assert_eq!(paste_release_result(false, false), Err("clipboard_changed"));
        assert_eq!(paste_release_result(false, true), Err("target_unavailable"));
    }

    #[test]
    fn auto_fallback_disabled_keeps_primary_only_and_enabled_falls_back_from_apple() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut disabled_calls = Vec::new();
        let batch = runtime
            .block_on(crate::translation::translate_with_fallback(
                "apple",
                "en",
                &["en".into(), "ja".into()],
                false,
                |engine, _| {
                    disabled_calls.push(engine.to_owned());
                    async {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["Synthetic result".into(), String::new()],
                            errors: vec![
                                None,
                                Some("Apple Translate language pack is not downloaded.".into()),
                            ],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            ))
            .unwrap();
        assert_eq!(disabled_calls, ["apple"]);
        assert_eq!(batch.translations[0], "Synthetic result");
        assert!(batch.errors[1].is_some());
        assert_eq!(batch.engines, ["apple", "apple"]);

        // When auto_fallback is enabled, Apple falls back to Edge -> Google.
        let mut enabled_calls = Vec::new();
        let batch = runtime
            .block_on(crate::translation::translate_with_fallback(
                "apple",
                "en",
                &["ja".into()],
                true,
                |engine, targets| {
                    enabled_calls.push((engine.to_string(), targets.to_vec()));
                    let engine = engine.to_string();
                    let targets = targets.to_vec();
                    async move {
                        if engine == "edge" {
                            Ok(crate::translation::TranslationResult {
                                translations: targets
                                    .iter()
                                    .map(|target| format!("edge:{target}"))
                                    .collect(),
                                errors: vec![None; targets.len()],
                                source_language: "en".into(),
                                detections: Vec::new(),
                            })
                        } else {
                            Err("Apple Translate language pack is not downloaded.".into())
                        }
                    }
                },
            ))
            .unwrap();
        let mut expected = Vec::new();
        if crate::translation::apple_available() {
            expected.push(("apple".into(), vec!["ja".into()]));
        }
        expected.push(("edge".into(), vec!["ja".into()]));
        assert_eq!(enabled_calls, expected);
        assert_eq!(batch.translations, vec!["edge:ja"]);
        assert_eq!(batch.errors, vec![None]);
        assert_eq!(batch.engines, vec!["edge"]);
    }

    #[test]
    fn google_total_failure_falls_back_to_edge_automatically() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut called = Vec::new();
        let batch = runtime
            .block_on(crate::translation::translate_with_fallback(
                "google",
                "auto",
                &["en".into(), "zh-CN".into()],
                true,
                |engine, targets| {
                    called.push((engine.to_string(), targets.to_vec()));
                    let engine = engine.to_string();
                    let targets = targets.to_vec();
                    async move {
                        if engine == "google" {
                            Err("Google Translate is unreachable".into())
                        } else {
                            Ok(crate::translation::TranslationResult {
                                translations: targets
                                    .iter()
                                    .map(|target| format!("edge:{target}"))
                                    .collect(),
                                errors: vec![None; targets.len()],
                                source_language: "en".into(),
                                detections: Vec::new(),
                            })
                        }
                    }
                },
            ))
            .unwrap();
        assert_eq!(
            called,
            vec![
                ("google".into(), vec!["en".into(), "zh-CN".into()]),
                ("edge".into(), vec!["en".into(), "zh-CN".into()]),
            ]
        );
        assert_eq!(batch.translations, vec!["edge:en", "edge:zh-CN"]);
        assert_eq!(batch.errors, vec![None, None]);
        assert_eq!(batch.engines, vec!["edge", "edge"]);
        assert_eq!(batch.source_language, "en");
    }

    #[test]
    fn google_partial_failure_falls_back_failed_target_only_to_edge() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut called = Vec::new();
        let batch = runtime
            .block_on(crate::translation::translate_with_fallback(
                "google",
                "auto",
                &["en".into(), "zh-CN".into()],
                true,
                |engine, targets| {
                    called.push((engine.to_string(), targets.to_vec()));
                    let engine = engine.to_string();
                    let targets = targets.to_vec();
                    async move {
                        if engine == "google" {
                            Ok(crate::translation::TranslationResult {
                                translations: vec!["google:en".into(), String::new()],
                                errors: vec![None, Some("rate_limited".into())],
                                source_language: "ja".into(),
                                detections: Vec::new(),
                            })
                        } else {
                            Ok(crate::translation::TranslationResult {
                                translations: targets
                                    .iter()
                                    .map(|target| format!("edge:{target}"))
                                    .collect(),
                                errors: vec![None; targets.len()],
                                source_language: "ja".into(),
                                detections: Vec::new(),
                            })
                        }
                    }
                },
            ))
            .unwrap();
        assert_eq!(
            called,
            vec![
                ("google".into(), vec!["en".into(), "zh-CN".into()]),
                ("edge".into(), vec!["zh-CN".into()]),
            ]
        );
        assert_eq!(batch.translations, vec!["google:en", "edge:zh-CN"]);
        assert_eq!(batch.errors, vec![None, None]);
        assert_eq!(batch.engines, vec!["google", "edge"]);
        assert_eq!(batch.source_language, "ja");
    }

    #[test]
    fn google_fallback_skips_edge_when_target_is_unsupported_by_edge() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut called = Vec::new();
        let batch = runtime
            .block_on(crate::translation::translate_with_fallback(
                "google",
                "auto",
                &["ab".into()],
                true,
                |engine, targets| {
                    called.push((engine.to_string(), targets.to_vec()));
                    async move { Err("google_down".into()) }
                },
            ))
            .unwrap();
        assert_eq!(called, vec![("google".into(), vec!["ab".into()])]);
        assert_eq!(
            batch.errors,
            vec![Some(crate::translation::ALL_ENGINES_FAILED.into())]
        );
        assert_eq!(batch.engines, vec!["google"]);
    }

    #[test]
    fn google_fallback_skips_unsupported_target_and_falls_back_supported_target_to_edge() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut called = Vec::new();
        let batch = runtime
            .block_on(crate::translation::translate_with_fallback(
                "google",
                "auto",
                &["zh-CN".into(), "ab".into()],
                true,
                |engine, targets| {
                    called.push((engine.to_string(), targets.to_vec()));
                    let engine = engine.to_string();
                    let targets = targets.to_vec();
                    async move {
                        if engine == "google" {
                            Err("google_down".into())
                        } else {
                            Ok(crate::translation::TranslationResult {
                                translations: targets
                                    .iter()
                                    .map(|target| format!("edge:{target}"))
                                    .collect(),
                                errors: vec![None; targets.len()],
                                source_language: "en".into(),
                                detections: Vec::new(),
                            })
                        }
                    }
                },
            ))
            .unwrap();
        assert_eq!(
            called,
            vec![
                ("google".into(), vec!["zh-CN".into(), "ab".into()]),
                ("edge".into(), vec!["zh-CN".into()]),
            ]
        );
        assert_eq!(batch.translations, vec!["edge:zh-CN", ""]);
        assert_eq!(
            batch.errors,
            vec![None, Some(crate::translation::ALL_ENGINES_FAILED.into())]
        );
        assert_eq!(batch.engines, vec!["edge", "google"]);
    }

    #[test]
    fn edge_failure_falls_back_supported_targets_to_google() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut called = Vec::new();
        let batch = runtime
            .block_on(crate::translation::translate_with_fallback(
                "edge",
                "auto",
                &["en".into(), "lzh".into()],
                true,
                |engine, targets| {
                    called.push((engine.to_string(), targets.to_vec()));
                    let engine = engine.to_string();
                    let targets = targets.to_vec();
                    async move {
                        if engine == "edge" {
                            Err("edge_down".into())
                        } else {
                            Ok(crate::translation::TranslationResult {
                                translations: targets
                                    .iter()
                                    .map(|target| format!("google:{target}"))
                                    .collect(),
                                errors: vec![None; targets.len()],
                                source_language: "zh-CN".into(),
                                detections: Vec::new(),
                            })
                        }
                    }
                },
            ))
            .unwrap();
        assert_eq!(
            called,
            vec![
                ("edge".into(), vec!["en".into(), "lzh".into()]),
                ("google".into(), vec!["en".into()]),
            ]
        );
        assert_eq!(batch.translations, vec!["google:en", ""]);
        assert_eq!(
            batch.errors,
            vec![None, Some(crate::translation::ALL_ENGINES_FAILED.into())]
        );
        assert_eq!(batch.engines, vec!["google", "edge"]);
        assert_eq!(batch.source_language, "zh-CN");
    }

    #[test]
    fn enlarged_preview_dismiss_only_blurs_when_outside_unpinned_and_host_not_key() {
        assert!(!super::should_blur_host_on_enlarged_dismiss(
            false, false, false
        ));
        assert!(!super::should_blur_host_on_enlarged_dismiss(
            true, true, false
        ));
        assert!(!super::should_blur_host_on_enlarged_dismiss(
            true, false, true
        ));
        assert!(super::should_blur_host_on_enlarged_dismiss(
            true, false, false
        ));
    }

    #[test]
    fn on_main_helper_returns_value_handles_closed_channel_and_times_out() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (tx, rx) = tokio::sync::oneshot::channel::<u32>();
            tx.send(42).unwrap();
            assert_eq!(
                super::await_main_thread(rx, Duration::from_millis(50)).await,
                Ok(42)
            );

            let (tx, rx) = tokio::sync::oneshot::channel::<u32>();
            drop(tx);
            assert_eq!(
                super::await_main_thread(rx, Duration::from_millis(50)).await,
                Err("main_thread_unavailable".into())
            );

            let (_tx, rx) = tokio::sync::oneshot::channel::<u32>();
            assert_eq!(
                super::await_main_thread(rx, Duration::from_millis(10)).await,
                Err("main_thread_timeout".into())
            );
        });
    }

    #[test]
    fn retry_resets_retrying_flag_after_total_failure_so_next_retry_succeeds() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let slot = crate::TranslationSlot::default();
            let preferences = crate::translation::Preferences::defaults("meta");
            let targets = vec!["en".to_string(), "lzh".to_string()];

            // 1. Initial translation returns partial failure ("en" succeeds, "lzh" fails).
            let first = super::run_translation_with_slot(
                &slot,
                &preferences,
                "hello".into(),
                "auto".into(),
                targets.clone(),
                None,
                None,
                Some("edge".into()),
                None,
                nami::model::TranslationLane::All,
                false,
                None,
                |_engine, run_targets, _fallback, _text, _source, _deadline| async move {
                    assert_eq!(run_targets, vec!["en".to_string(), "lzh".to_string()]);
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["Hello".into(), String::new()],
                        errors: vec![None, Some("edge_down".into())],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                },
            )
            .await
            .unwrap();

            let retry_id = match first {
                super::TranslationRunOutput::Partial { partial } => partial.id,
                super::TranslationRunOutput::Complete(_) => panic!("expected partial translation"),
            };

            // 2. Retry fails via early Err (e.g. incomplete response before pending update);
            //    retrying flag must reset so the same retry_id can be retried again.
            let mut no_fallback = preferences.clone();
            no_fallback.auto_fallback = false;
            let second = super::run_translation_with_slot(
                &slot,
                &no_fallback,
                "hello".into(),
                "auto".into(),
                targets.clone(),
                None,
                Some(retry_id.clone()),
                Some("edge".into()),
                None,
                nami::model::TranslationLane::All,
                false,
                None,
                |_engine, run_targets, _fallback, _text, _source, _deadline| async move {
                    assert_eq!(run_targets, vec!["lzh".to_string()]);
                    Ok(crate::translation::TranslationResult {
                        translations: Vec::new(),
                        errors: Vec::new(),
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                },
            )
            .await;
            assert!(matches!(second, Err(ref err) if err == "translation_result"));
            assert!(
                !nami::lock_or_recover(&slot.pending)
                    .as_ref()
                    .expect("pending draft should remain")
                    .retrying
            );

            // 3. Second retry with the same retry_id must succeed instead of invalid_argument.
            let third = super::run_translation_with_slot(
                &slot,
                &preferences,
                "hello".into(),
                "auto".into(),
                targets,
                None,
                Some(retry_id),
                Some("edge".into()),
                None,
                nami::model::TranslationLane::All,
                false,
                None,
                |_engine, run_targets, _fallback, _text, _source, _deadline| async move {
                    assert_eq!(run_targets, vec!["lzh".to_string()]);
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["安好".into()],
                        errors: vec![None],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                },
            )
            .await
            .unwrap();
            match third {
                super::TranslationRunOutput::Complete(output) => {
                    assert_eq!(output.translations, vec!["Hello", "安好"]);
                }
                super::TranslationRunOutput::Partial { .. } => {
                    panic!("expected completed translation on second retry")
                }
            }
            assert!(nami::lock_or_recover(&slot.pending).is_none());
        });
    }

    #[test]
    fn retry_resets_retrying_flag_when_errors_all_some_branch_is_hit() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let slot = crate::TranslationSlot::default();
            let preferences = crate::translation::Preferences::defaults("meta");
            let output = crate::model::TranslationOutput {
                id: "retry-all-failed".into(),
                text: "hello".into(),
                source_language: "en".into(),
                translation: crate::model::TranslationMetadata {
                    requested_source: "auto".into(),
                    engine: "edge".into(),
                    target_engines: Vec::new(),
                    strategy_version: crate::translation::STRATEGY_VERSION,
                    detections: Vec::new(),
                },
                target_languages: vec!["lzh".into()],
                translations: vec![String::new()],
            };
            *nami::lock_or_recover(&slot.pending) = Some(super::PendingTranslation {
                output,
                errors: vec![Some("prev_err".into())],
                revision: 0,
                retrying: false,
            });

            let err = super::run_translation_with_slot(
                &slot,
                &preferences,
                "hello".into(),
                "auto".into(),
                vec!["lzh".into()],
                None,
                Some("retry-all-failed".into()),
                Some("edge".into()),
                None,
                nami::model::TranslationLane::All,
                false,
                None,
                |_engine, _targets, _fallback, _text, _source, _deadline| async move {
                    Ok(crate::translation::TranslationResult {
                        translations: vec![String::new()],
                        errors: vec![Some("still_failing".into())],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                },
            )
            .await;
            assert!(matches!(err, Err(ref code) if code == crate::translation::ALL_ENGINES_FAILED));
            assert!(
                !nami::lock_or_recover(&slot.pending)
                    .as_ref()
                    .expect("pending draft should remain")
                    .retrying
            );

            let recovered = super::run_translation_with_slot(
                &slot,
                &preferences,
                "hello".into(),
                "auto".into(),
                vec!["lzh".into()],
                None,
                Some("retry-all-failed".into()),
                Some("edge".into()),
                None,
                nami::model::TranslationLane::All,
                false,
                None,
                |_engine, _targets, _fallback, _text, _source, _deadline| async move {
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["安好".into()],
                        errors: vec![None],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                },
            )
            .await
            .unwrap();
            match recovered {
                super::TranslationRunOutput::Complete(output) => {
                    assert_eq!(output.translations, vec!["安好"]);
                }
                super::TranslationRunOutput::Partial { .. } => {
                    panic!("expected completed translation on follow-up retry")
                }
            }
        });
    }

    #[test]
    fn clipboard_use_still_delivers_paste_when_promote_fails() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let write_mutex = tokio::sync::Mutex::new(());
            let write_guard = write_mutex.lock().await;
            let mut delivered = false;
            let mut revealed = false;

            let result = super::finalize_clipboard_use(
                Ok((42_u32, 99_i64, std::time::Instant::now(), None, true)),
                write_guard,
                true,
                || async { Err("storage_unavailable".into()) },
                |(target, version, _, _)| {
                    delivered = true;
                    assert_eq!(target, 42);
                    assert_eq!(version, 99);
                    async {
                        Ok(super::OperationResult {
                            status: "dispatched",
                            copy_status: "current",
                            code: None,
                        })
                    }
                },
                |_, _| {
                    revealed = true;
                    async { Ok(()) }
                },
            )
            .await
            .unwrap();

            assert!(delivered);
            assert!(revealed);
            assert_eq!(result.status, "dispatched");
            assert_eq!(result.copy_status, "current");

            // Also verify Err((result_with_current, true)) still reveals failure when promote fails.
            let write_guard = write_mutex.lock().await;
            let mut revealed_err = None;
            let err_result = super::finalize_clipboard_use(
                Err((
                    super::OperationResult::failed("target_unavailable", Some(99), 99),
                    true,
                )),
                write_guard,
                true,
                || async { Err("storage_unavailable".into()) },
                |_: (u32, i64, std::time::Instant, Option<PinnedPasteSession>)| async {
                    unreachable!("deliver must not run on initial error");
                },
                |result, reveal_window| {
                    revealed_err = Some((result.code, reveal_window));
                    async { Ok(()) }
                },
            )
            .await
            .unwrap();

            assert_eq!(err_result.code, Some("target_unavailable"));
            assert_eq!(revealed_err, Some((Some("target_unavailable"), false)));
        });
    }

    #[test]
    fn clipboard_use_skips_promote_when_promote_on_paste_is_disabled() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let write_mutex = tokio::sync::Mutex::new(());

            // Success path with promote_on_paste = false: delivers paste without promoting.
            let write_guard = write_mutex.lock().await;
            let mut promoted = false;
            let mut delivered = false;
            let ok_result = super::finalize_clipboard_use(
                Ok((7_u32, 100_i64, std::time::Instant::now(), None, true)),
                write_guard,
                false,
                || {
                    promoted = true;
                    async { Ok(()) }
                },
                |_| {
                    delivered = true;
                    async {
                        Ok(super::OperationResult {
                            status: "dispatched",
                            copy_status: "current",
                            code: None,
                        })
                    }
                },
                |_, _| async { Ok(()) },
            )
            .await
            .unwrap();
            assert!(!promoted);
            assert!(delivered);
            assert_eq!(ok_result.status, "dispatched");

            // Failure path with copy_status == "current" and promote_on_paste = false: does not promote.
            let write_guard = write_mutex.lock().await;
            let mut promoted_on_err = false;
            let err_result = super::finalize_clipboard_use(
                Err((
                    super::OperationResult::failed("target_unavailable", Some(100), 100),
                    true,
                )),
                write_guard,
                false,
                || {
                    promoted_on_err = true;
                    async { Ok(()) }
                },
                |_: (u32, i64, std::time::Instant, Option<PinnedPasteSession>)| async {
                    unreachable!("deliver must not run on initial error");
                },
                |_, _| async { Ok(()) },
            )
            .await
            .unwrap();
            assert!(!promoted_on_err);
            assert_eq!(err_result.code, Some("target_unavailable"));

            // Success path with promote_on_paste = true: promotes once before delivery.
            let write_guard = write_mutex.lock().await;
            let mut promoted_when_enabled = false;
            let enabled_result = super::finalize_clipboard_use(
                Ok((7_u32, 101_i64, std::time::Instant::now(), None, false)),
                write_guard,
                true,
                || {
                    promoted_when_enabled = true;
                    async { Ok(()) }
                },
                |_| async {
                    Ok(super::OperationResult {
                        status: "dispatched",
                        copy_status: "current",
                        code: None,
                    })
                },
                |_, _| async { Ok(()) },
            )
            .await
            .unwrap();
            assert!(promoted_when_enabled);
            assert_eq!(enabled_result.status, "dispatched");
        });
    }

    #[test]
    fn copy_feedback_kind_maps_copy_outcomes() {
        let ok = super::OperationResult {
            status: "dispatched",
            copy_status: "current",
            code: None,
        };
        assert_eq!(super::copy_feedback_kind(&ok), Some("copied"));
        assert_eq!(
            super::copy_feedback_kind(&super::OperationResult::failed("cancelled", None, 0)),
            None
        );
        assert_eq!(
            super::copy_feedback_kind(&super::OperationResult::failed(
                "clipboard_file_missing",
                None,
                0
            )),
            Some("copyFileMissing")
        );
        assert_eq!(
            super::copy_feedback_kind(&super::OperationResult::failed(
                "clipboard_image_missing",
                None,
                0
            )),
            Some("copyImageMissing")
        );
        assert_eq!(
            super::copy_feedback_kind(&super::OperationResult::failed("clipboard_write", None, 0)),
            Some("copyFailed")
        );
    }

    #[test]
    fn recording_types_broadcast_targets_all_webviews() {
        assert_eq!(super::RECORDING_TYPES_TARGETS, crate::ALL_WEBVIEWS);
    }

    #[test]
    fn translation_cancellation_wakes_immediately_via_notify() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let slot = std::sync::Arc::new(crate::TranslationSlot::default());
            let preferences = crate::translation::Preferences::defaults("meta");
            let started = std::sync::Arc::new(tokio::sync::Notify::new());
            let started_for_task = std::sync::Arc::clone(&started);
            let slot_for_task = std::sync::Arc::clone(&slot);

            let task = tokio::spawn(async move {
                super::run_translation_with_slot(
                    &slot_for_task,
                    &preferences,
                    "hello".into(),
                    "auto".into(),
                    vec!["en".into()],
                    None,
                    None,
                    Some("edge".into()),
                    None,
                    nami::model::TranslationLane::All,
                    false,
                    None,
                    move |_engine, _targets, _fallback, _text, _source, _deadline| {
                        let started_inner = std::sync::Arc::clone(&started_for_task);
                        async move {
                            started_inner.notify_one();
                            std::future::pending::<
                                Result<crate::translation::TranslationResult, String>,
                            >()
                            .await
                        }
                    },
                )
                .await
            });

            started.notified().await;
            tokio::task::yield_now().await;
            assert!(!task.is_finished());

            slot.bump_revision();
            tokio::task::yield_now().await;
            assert!(
                task.is_finished(),
                "cancellation should wake and finish immediately via Notify without waiting for timers"
            );

            let result = task.await.expect("translation task should not panic");
            assert!(matches!(result, Err(ref err) if err == "cancelled"));
        });
    }

    #[test]
    fn settings_section_id_serializes_and_deserializes_in_camel_case() {
        for (variant, wire) in [
            (
                super::SettingsSectionId::ClipboardPasteActions,
                "\"clipboardPasteActions\"",
            ),
            (
                super::SettingsSectionId::ClipboardDisplayPreview,
                "\"clipboardDisplayPreview\"",
            ),
            (
                super::SettingsSectionId::ClipboardWindowSearch,
                "\"clipboardWindowSearch\"",
            ),
            (
                super::SettingsSectionId::StorageRetention,
                "\"storageRetention\"",
            ),
        ] {
            assert_eq!(serde_json::to_string(&variant).unwrap(), wire);
            assert_eq!(
                serde_json::from_str::<super::SettingsSectionId>(wire).unwrap(),
                variant
            );
        }
        for rejected in [
            "\"generalApp\"",
            "\"generalAppearance\"",
            "\"clipboardCapture\"",
            "\"clipboardBehavior\"",
            "\"translationLanguages\"",
            "\"shortcuts\"",
            "\"privacy\"",
            "\"network\"",
        ] {
            assert!(serde_json::from_str::<super::SettingsSectionId>(rejected).is_err());
        }
    }

    #[test]
    fn cleanup_token_validation_requires_64_hex_chars() {
        assert!(super::is_valid_cleanup_token(&"a".repeat(64)));
        assert!(!super::is_valid_cleanup_token("short"));
        assert!(!super::is_valid_cleanup_token(&"g".repeat(64)));
    }

    #[test]
    fn storage_retention_reset_without_token_aborts_atomically_when_eviction_preview_nonzero() {
        let mut db =
            nami::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let custom_policy = nami::clipboard::HistoryPolicy {
            limit: 1000,
            max_age_days: None,
            max_storage_mb: None,
        };
        let preview = db
            .records_cleanup_preview_with_media(Some(custom_policy), None)
            .unwrap();
        db.clipboard_cleanup_with_media_info(Some(custom_policy), 0, Some(&preview.token), None)
            .unwrap();
        db.preferences_set_batch(&[("clipboard_clear_on_quit", "true".into())])
            .unwrap();

        // Insert 501 unprotected records so resetting to a tighter limit (500) requires eviction.
        for idx in 0..501 {
            let text = format!("record-{idx}");
            db.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: format!("id-{idx}"),
                kind: "text".into(),
                text: text.clone(),
                date: "2026-12-06T10:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: nami::clipboard::fingerprint("text", text.as_bytes()),
            })
            .unwrap();
        }

        let mut options = crate::clipboard_preferences::ClipboardOptions::load(&db).unwrap();
        assert_eq!(options.history_policy, custom_policy);
        assert!(!options.clear_on_quit);

        let tighter_policy = nami::clipboard::HistoryPolicy {
            limit: 500,
            max_age_days: None,
            max_storage_mb: None,
        };
        let err = super::reset_storage_retention_to_policy_without_token_db(
            &mut db,
            &mut options,
            tighter_policy,
            None,
        )
        .unwrap_err();
        assert_eq!(err, "clipboard_cleanup_changed");

        // history_policy remains untouched in memory and DB while clear_on_quit stays disabled.
        assert_eq!(options.history_policy, custom_policy);
        assert!(!options.clear_on_quit);
        assert_eq!(db.clipboard_history_policy().unwrap(), custom_policy);
        assert_eq!(
            db.preference("clipboard_clear_on_quit").unwrap().as_deref(),
            Some("true")
        );
        assert_eq!(db.clipboard_unprotected_count().unwrap(), 501);

        // Resetting to the default unlimited policy (limit: 0) succeeds without evicting records.
        super::reset_storage_retention_without_token_db(&mut db, &mut options, None).unwrap();
        assert_eq!(
            options.history_policy,
            nami::clipboard::HistoryPolicy::default()
        );
        assert_eq!(options.history_policy.limit, 0);
        assert_eq!(
            db.clipboard_history_policy().unwrap(),
            nami::clipboard::HistoryPolicy::default()
        );
        assert_eq!(
            db.preference("clipboard_clear_on_quit").unwrap().as_deref(),
            Some("false")
        );
        assert_eq!(db.clipboard_unprotected_count().unwrap(), 501);
    }

    #[test]
    fn translation_session_cache_reuses_targets_swaps_engines_and_respects_clear_and_bounds() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let slot = crate::TranslationSlot::default();
            let preferences = crate::translation::Preferences::defaults("meta");
            let requests =
                std::sync::Arc::new(std::sync::Mutex::new(
                    Vec::<(String, String, Vec<String>)>::new(),
                ));

            let run = |engine: &str, source: &str, targets: Vec<&str>, reuse: Option<usize>| {
                let reqs = std::sync::Arc::clone(&requests);
                let slot_ref = &slot;
                let prefs_ref = &preferences;
                let engine_owned = engine.to_string();
                let source_owned = source.to_string();
                let targets_owned: Vec<String> = targets.into_iter().map(str::to_string).collect();
                async move {
                    super::run_translation_with_slot(
                        slot_ref,
                        prefs_ref,
                        "Hello world".into(),
                        source_owned,
                        targets_owned,
                        reuse,
                        None,
                        Some(engine_owned),
                        None,
                        nami::model::TranslationLane::All,
                        false,
                        None,
                        move |run_engine, run_targets, _fallback, _text, run_source, _| {
                            reqs.lock().unwrap().push((
                                run_engine.clone(),
                                run_source,
                                run_targets.clone(),
                            ));
                            async move {
                                let translations = run_targets
                                    .iter()
                                    .map(|target| format!("{run_engine}:{target}"))
                                    .collect();
                                let errors = vec![None; run_targets.len()];
                                Ok(crate::translation::TranslationResult {
                                    translations,
                                    errors,
                                    source_language: "en".into(),
                                    detections: vec![nami::model::LanguageDetection {
                                        raw_language: "en".into(),
                                        language: "en".into(),
                                        score: Some(0.99),
                                    }],
                                })
                            }
                        },
                    )
                    .await
                    .unwrap()
                }
            };

            // 1. Initial run requests both targets.
            let first = run("edge", "auto", vec!["zh-CN", "ja"], None).await;
            let super::TranslationRunOutput::Complete(first_out) = first else {
                panic!("expected complete output");
            };
            assert_eq!(first_out.translations, vec!["edge:zh-CN", "edge:ja"]);
            assert_eq!(requests.lock().unwrap().len(), 1);

            // 2. Single-side switch (ja -> fr) only requests ["fr"] and reuses zh-CN.
            let second = run("edge", "auto", vec!["zh-CN", "fr"], Some(1)).await;
            let super::TranslationRunOutput::Complete(second_out) = second else {
                panic!("expected complete output");
            };
            assert_eq!(second_out.translations, vec!["edge:zh-CN", "edge:fr"]);
            assert_eq!(requests.lock().unwrap().len(), 2);
            assert_eq!(requests.lock().unwrap()[1].2, vec!["fr"]);

            // 3. Switching back to ja hits cache: zero provider calls.
            let back = run("edge", "auto", vec!["zh-CN", "ja"], Some(1)).await;
            let super::TranslationRunOutput::Complete(back_out) = back else {
                panic!("expected complete output");
            };
            assert_eq!(back_out.translations, vec!["edge:zh-CN", "edge:ja"]);
            assert_eq!(requests.lock().unwrap().len(), 2);

            // 4. Swapping primary & secondary hits cache: zero provider calls and slot.completed updates order.
            let swapped = run("edge", "auto", vec!["ja", "zh-CN"], None).await;
            let super::TranslationRunOutput::Complete(swapped_out) = swapped else {
                panic!("expected complete output");
            };
            assert_eq!(swapped_out.translations, vec!["edge:ja", "edge:zh-CN"]);
            assert_eq!(requests.lock().unwrap().len(), 2);
            assert_eq!(
                nami::lock_or_recover(&slot.completed)
                    .as_ref()
                    .unwrap()
                    .translations,
                vec!["edge:ja", "edge:zh-CN"]
            );

            // 5. Explicitly switching source from auto -> detected "en" hits cache: zero provider calls.
            let concrete = run("edge", "en", vec!["ja", "zh-CN"], None).await;
            let super::TranslationRunOutput::Complete(concrete_out) = concrete else {
                panic!("expected complete output");
            };
            assert_eq!(concrete_out.translations, vec!["edge:ja", "edge:zh-CN"]);
            assert_eq!(requests.lock().unwrap().len(), 2);

            // 6. Switching engine to google requests google; switching back to edge hits cache with zero calls.
            let google = run("google", "auto", vec!["ja", "zh-CN"], None).await;
            let super::TranslationRunOutput::Complete(google_out) = google else {
                panic!("expected complete output");
            };
            assert_eq!(google_out.translations, vec!["google:ja", "google:zh-CN"]);
            assert_eq!(requests.lock().unwrap().len(), 3);
            let edge_again = run("edge", "auto", vec!["ja", "zh-CN"], None).await;
            let super::TranslationRunOutput::Complete(edge_again_out) = edge_again else {
                panic!("expected complete output");
            };
            assert_eq!(edge_again_out.translations, vec!["edge:ja", "edge:zh-CN"]);
            assert_eq!(requests.lock().unwrap().len(), 3);

            // 7. Clearing the slot evicts the session cache completely.
            slot.clear();
            let after_clear = run("edge", "auto", vec!["ja", "zh-CN"], None).await;
            let super::TranslationRunOutput::Complete(_) = after_clear else {
                panic!("expected complete output");
            };
            assert_eq!(requests.lock().unwrap().len(), 4);
        });

        // 8. Verify LRU eviction respects MAX_TRANSLATION_SESSION_CACHE_ENTRIES bound.
        let mut cache = super::TranslationSessionCache::default();
        for idx in 0..(super::MAX_TRANSLATION_SESSION_CACHE_ENTRIES + 5) {
            cache.insert(
                super::TranslationCacheKey {
                    engine: "edge".into(),
                    requested_source: "auto".into(),
                    target: "zh-CN".into(),
                    strategy_version: crate::translation::STRATEGY_VERSION,
                    table_format: None,
                    text: format!("text-{idx}"),
                },
                super::CachedTargetTranslation {
                    translated_text: format!("tr-{idx}"),
                    actual_engine: "edge".into(),
                    resolved_source: "en".into(),
                    detections: Vec::new(),
                },
            );
        }
        assert_eq!(
            cache.entries.len(),
            super::MAX_TRANSLATION_SESSION_CACHE_ENTRIES
        );
        assert!(cache
            .get(&super::TranslationCacheKey {
                engine: "edge".into(),
                requested_source: "auto".into(),
                target: "zh-CN".into(),
                strategy_version: crate::translation::STRATEGY_VERSION,
                table_format: None,
                text: "text-0".into(),
            })
            .is_none());
        assert!(cache
            .get(&super::TranslationCacheKey {
                engine: "edge".into(),
                requested_source: "auto".into(),
                target: "zh-CN".into(),
                strategy_version: crate::translation::STRATEGY_VERSION,
                table_format: None,
                text: format!("text-{}", super::MAX_TRANSLATION_SESSION_CACHE_ENTRIES + 4),
            })
            .is_some());

        // 9. Verify byte-cap eviction and oversize skip.
        let mut byte_cache = super::TranslationSessionCache::default();
        let big = "a".repeat(super::MAX_TRANSLATION_SESSION_CACHE_BYTES + 1);
        byte_cache.insert(
            super::TranslationCacheKey {
                engine: "edge".into(),
                requested_source: "auto".into(),
                target: "zh-CN".into(),
                strategy_version: crate::translation::STRATEGY_VERSION,
                table_format: None,
                text: "tiny".into(),
            },
            super::CachedTargetTranslation {
                translated_text: big,
                actual_engine: "edge".into(),
                resolved_source: "en".into(),
                detections: Vec::new(),
            },
        );
        assert_eq!(byte_cache.entries.len(), 0);
        assert_eq!(byte_cache.total_bytes, 0);

        let medium = "b".repeat(400_000);
        for idx in 0..4 {
            byte_cache.insert(
                super::TranslationCacheKey {
                    engine: "edge".into(),
                    requested_source: "auto".into(),
                    target: "zh-CN".into(),
                    strategy_version: crate::translation::STRATEGY_VERSION,
                    table_format: None,
                    text: format!("chunk-{idx}"),
                },
                super::CachedTargetTranslation {
                    translated_text: medium.clone(),
                    actual_engine: "edge".into(),
                    resolved_source: "en".into(),
                    detections: Vec::new(),
                },
            );
        }
        assert!(byte_cache.total_bytes <= super::MAX_TRANSLATION_SESSION_CACHE_BYTES);
        assert!(byte_cache.entries.len() <= 2);
    }

    #[test]
    fn manual_allow_fallback_false_disables_fallback_and_lanes_stay_isolated() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let slot = std::sync::Arc::new(crate::TranslationSlot::default());
            let mut preferences = crate::translation::Preferences::defaults("meta");
            preferences.auto_fallback = true;

            // 1. Explicit allow_fallback = Some(false) must NOT fall back to google even though preferences.auto_fallback is true.
            let called = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let called_ref = std::sync::Arc::clone(&called);
            let manual_err = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Hello".into(),
                "auto".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |run_engine, _targets, _fallback, _text, _source, _| {
                    called_ref.lock().unwrap().push(run_engine);
                    async move { Err("edge_down".into()) }
                },
            )
            .await;
            assert!(matches!(manual_err, Err(ref msg) if msg == "edge_down"));
            assert_eq!(*called.lock().unwrap(), vec!["edge".to_string()]);

            // 2. Auto fallback success caches strictly under actual_engine ("google"), never under failed "edge".
            let fallback_out = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Hello".into(),
                "auto".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(true),
                nami::model::TranslationLane::All,
                false,
                None,
                move |run_engine, _targets, _fallback, _text, _source, _| async move {
                    if run_engine == "edge" {
                        Err("edge_down".into())
                    } else {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["你好".into()],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            let super::TranslationRunOutput::Complete(out) = fallback_out else {
                panic!("expected complete output");
            };
            assert_eq!(out.translation.engine, "google");
            {
                let mut cache = nami::lock_or_recover(&slot.cache);
                assert!(cache
                    .get(&super::TranslationCacheKey {
                        engine: "edge".into(),
                        requested_source: "auto".into(),
                        target: "zh-CN".into(),
                        strategy_version: crate::translation::STRATEGY_VERSION,
                        table_format: None,
                        text: "Hello".into(),
                    })
                    .is_none());
                assert!(cache
                    .get(&super::TranslationCacheKey {
                        engine: "google".into(),
                        requested_source: "auto".into(),
                        target: "zh-CN".into(),
                        strategy_version: crate::translation::STRATEGY_VERSION,
                        table_format: None,
                        text: "Hello".into(),
                    })
                    .is_some());
            }

            // 3. Primary and Secondary lanes run concurrently without cancelling each other.
            let primary_started = std::sync::Arc::new(tokio::sync::Notify::new());
            let release_primary = std::sync::Arc::new(tokio::sync::Notify::new());
            let p_started = std::sync::Arc::clone(&primary_started);
            let p_release = std::sync::Arc::clone(&release_primary);
            let slot_p = std::sync::Arc::clone(&slot);
            let prefs_p = preferences.clone();
            let primary_task = tokio::spawn(async move {
                super::run_translation_with_slot(
                    &slot_p,
                    &prefs_p,
                    "Concurrent".into(),
                    "en".into(),
                    vec!["zh-CN".into()],
                    None,
                    None,
                    Some("edge".into()),
                    Some(false),
                    nami::model::TranslationLane::Primary,
                    false,
                    None,
                    move |_engine, _targets, _fallback, _text, _source, _| {
                        let started = std::sync::Arc::clone(&p_started);
                        let release = std::sync::Arc::clone(&p_release);
                        async move {
                            started.notify_one();
                            release.notified().await;
                            Ok(crate::translation::TranslationResult {
                                translations: vec!["并发".into()],
                                errors: vec![None],
                                source_language: "en".into(),
                                detections: Vec::new(),
                            })
                        }
                    },
                )
                .await
            });

            primary_started.notified().await;
            let secondary_result = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Concurrent".into(),
                "en".into(),
                vec!["ja".into()],
                None,
                None,
                Some("google".into()),
                Some(false),
                nami::model::TranslationLane::Secondary,
                false,
                None,
                move |_engine, _targets, _fallback, _text, _source, _| async move {
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["並行".into()],
                        errors: vec![None],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                },
            )
            .await
            .unwrap();
            assert!(matches!(secondary_result, super::TranslationRunOutput::Complete(out) if out.translations == vec!["並行"]));
            assert!(!primary_task.is_finished());

            release_primary.notify_one();
            let primary_result = primary_task.await.unwrap().unwrap();
            assert!(matches!(primary_result, super::TranslationRunOutput::Complete(out) if out.translations == vec!["并发"]));
        });
    }

    #[test]
    fn manual_retry_skip_cache_bypasses_backend_session_cache() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let slot = crate::TranslationSlot::default();
            let preferences = crate::translation::Preferences::defaults("meta");
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

            let calls_ref = std::sync::Arc::clone(&calls);
            let first = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Retry me".into(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |_engine, _targets, _fallback, _text, _source, _| {
                    let count = calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec![format!("译文-{count}")],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            assert!(matches!(first, super::TranslationRunOutput::Complete(out) if out.translations == vec!["译文-1"]));
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

            // Without skip_cache, backend cache hits and provider is not called again.
            let calls_ref = std::sync::Arc::clone(&calls);
            let cached = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Retry me".into(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |_engine, _targets, _fallback, _text, _source, _| {
                    calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    async move { panic!("should have hit backend session cache") }
                },
            )
            .await
            .unwrap();
            assert!(matches!(cached, super::TranslationRunOutput::Complete(out) if out.translations == vec!["译文-1"]));
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

            // With skip_cache = true (manual Retry), provider is re-invoked and cache refreshes.
            let calls_ref = std::sync::Arc::clone(&calls);
            let retried = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Retry me".into(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::Primary,
                true,
                None,
                move |_engine, _targets, _fallback, _text, _source, _| {
                    let count = calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec![format!("译文-{count}")],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            assert!(matches!(retried, super::TranslationRunOutput::Complete(out) if out.translations == vec!["译文-2"]));
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        });
    }

    #[test]
    fn fallback_cache_lookup_reuses_first_supported_engine_only_when_primary_unsupported() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let slot = crate::TranslationSlot::default();
            let mut preferences = crate::translation::Preferences::defaults("meta");
            preferences.auto_fallback = true;
            let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));

            // Edge does not support Esperanto ("eo"), so edge -> google fallback runs and caches under "google".
            let calls_ref = std::sync::Arc::clone(&calls);
            let first = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Hello".into(),
                "en".into(),
                vec!["eo".into()],
                None,
                None,
                Some("edge".into()),
                Some(true),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |run_engine, _targets, _fallback, _text, _source, _| {
                    calls_ref.lock().unwrap().push(run_engine);
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["Saluton".into()],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            let super::TranslationRunOutput::Complete(out) = first else {
                panic!("expected complete output");
            };
            assert_eq!(out.translation.engine, "google");
            assert_eq!(*calls.lock().unwrap(), vec!["google".to_string()]);

            // Subsequent auto-fallback request for ("edge", "en", "eo") hits cached "google" result without re-calling provider.
            let calls_ref = std::sync::Arc::clone(&calls);
            let second = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Hello".into(),
                "en".into(),
                vec!["eo".into()],
                None,
                None,
                Some("edge".into()),
                Some(true),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |run_engine, _targets, _fallback, _text, _source, _| {
                    calls_ref.lock().unwrap().push(run_engine);
                    async move { panic!("should have hit fallback cache under google") }
                },
            )
            .await
            .unwrap();
            let super::TranslationRunOutput::Complete(out2) = second else {
                panic!("expected complete output");
            };
            assert_eq!(out2.translations, vec!["Saluton"]);
            assert_eq!(out2.translation.engine, "google");

            // Conversely, when primary ("edge") DOES support ("en" -> "zh-CN"), cached "google" entry must NOT pollute "edge".
            let calls_ref = std::sync::Arc::clone(&calls);
            let _ = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Hello".into(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("google".into()),
                Some(false),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |run_engine, _targets, _fallback, _text, _source, _| {
                    calls_ref.lock().unwrap().push(run_engine);
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["谷歌你好".into()],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();

            let calls_ref = std::sync::Arc::clone(&calls);
            let edge_out = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Hello".into(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(true),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |run_engine, _targets, _fallback, _text, _source, _| {
                    calls_ref.lock().unwrap().push(run_engine);
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["微软你好".into()],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            let super::TranslationRunOutput::Complete(edge_out) = edge_out else {
                panic!("expected complete output");
            };
            assert_eq!(edge_out.translations, vec!["微软你好"]);
            assert_eq!(edge_out.translation.engine, "edge");
        });
    }

    #[test]
    fn table_translation_isolates_cache_pending_completed_and_standalone_scope() {
        assert_eq!(
            super::validate_table_translation_request(
                nami::model::TranslationScope::Standalone,
                None,
                None,
                true,
            )
            .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            super::validate_table_translation_request(
                nami::model::TranslationScope::Clipboard,
                Some(0),
                None,
                true,
            )
            .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            super::validate_table_translation_request(
                nami::model::TranslationScope::Clipboard,
                None,
                Some("retry-1"),
                true,
            )
            .unwrap_err(),
            "invalid_argument"
        );
        assert!(super::validate_table_translation_request(
            nami::model::TranslationScope::Clipboard,
            None,
            None,
            true,
        )
        .is_ok());

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let slot = crate::TranslationSlot::default();
            let preferences = crate::translation::Preferences::defaults("meta");
            let same_text = "A,B,C\n1,2,3".to_string();

            // 1. Seed a plain completed translation first, then run a CSV table translation on identical text.
            let plain_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let plain_calls_ref = std::sync::Arc::clone(&plain_calls);
            let plain_out = super::run_translation_with_slot(
                &slot,
                &preferences,
                same_text.clone(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::All,
                false,
                None,
                move |_, _, _, _, _, _| {
                    plain_calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["plain-tr".into()],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            assert!(matches!(plain_out, super::TranslationRunOutput::Complete(out) if out.translations == vec!["plain-tr"]));
            assert!(nami::lock_or_recover(&slot.completed).is_some());

            // Table run must not hit the non-table cache entry and must clear slot.completed on success.
            let csv_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let csv_calls_ref = std::sync::Arc::clone(&csv_calls);
            let csv_out = super::run_translation_with_slot(
                &slot,
                &preferences,
                same_text.clone(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::All,
                false,
                Some(crate::translation::TableFormat::Csv),
                move |_, _, _, _, _, _| {
                    csv_calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["csv-tr".into()],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            assert!(matches!(csv_out, super::TranslationRunOutput::Complete(out) if out.translations == vec!["csv-tr"]));
            assert_eq!(csv_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            assert!(nami::lock_or_recover(&slot.completed).is_none());

            // Partial table translation must not populate slot.pending.
            let partial_table = super::run_translation_with_slot(
                &slot,
                &preferences,
                same_text.clone(),
                "en".into(),
                vec!["fr".into(), "ja".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::All,
                false,
                Some(crate::translation::TableFormat::Csv),
                move |_, run_targets, _, _, _, _| async move {
                    assert_eq!(run_targets, vec!["fr".to_string(), "ja".to_string()]);
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["csv-tr-fr".into(), String::new()],
                        errors: vec![None, Some("edge_down".into())],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                },
            )
            .await
            .unwrap();
            assert!(matches!(partial_table, super::TranslationRunOutput::Partial { .. }));
            assert!(nami::lock_or_recover(&slot.pending).is_none());

            // Re-running non-table text still hits plain cache, never the CSV entry.
            let plain_again = super::run_translation_with_slot(
                &slot,
                &preferences,
                same_text,
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::All,
                false,
                None,
                move |_, _, _, _, _, _| async move {
                    panic!("should reuse non-table cache")
                },
            )
            .await
            .unwrap();
            assert!(matches!(plain_again, super::TranslationRunOutput::Complete(out) if out.translations == vec!["plain-tr"]));
            assert_eq!(plain_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn detail_fs_semaphore_is_bounded_to_4() {
        let sem = super::detail_fs_semaphore();
        let mut permits = Vec::new();
        for _ in 0..4 {
            permits.push(sem.try_acquire().expect("should acquire up to 4 permits"));
        }
        assert!(
            sem.try_acquire().is_err(),
            "5th concurrent detail FS task must wait for a permit"
        );
        drop(permits);
        assert!(sem.try_acquire().is_ok());
    }

    #[test]
    fn detail_record_request_stale_requires_visible_mismatched_active_detail() {
        let mut state = nami::model::WindowState::default();
        assert!(!super::is_detail_record_request_stale(&state, "rec-1"));

        state.clipboard_visible = true;
        state.clipboard_detail_visible = true;
        // `clipboard_detail_id == None` must remain unaffected for tests.
        assert!(!super::is_detail_record_request_stale(&state, "rec-1"));

        state.clipboard_detail_id = Some("rec-2".into());
        assert!(super::is_detail_record_request_stale(&state, "rec-1"));
        assert!(!super::is_detail_record_request_stale(&state, "rec-2"));

        state.records_editor_open = true;
        assert!(!super::is_detail_record_request_stale(&state, "rec-1"));

        state.records_editor_open = false;
        state.clipboard_detail_visible = false;
        assert!(!super::is_detail_record_request_stale(&state, "rec-1"));
    }
}
