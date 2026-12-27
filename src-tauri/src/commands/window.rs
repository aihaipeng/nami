#[allow(unused_imports)]
use super::*;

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
    let recent_title = if visible
        && platform::capabilities().menu_bar_recent_copy
        && state.show_recent_copy_in_menu_bar.load(Ordering::SeqCst)
    {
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
    if !platform::capabilities().menu_bar_recent_copy {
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
pub async fn window_show(
    window: Webview,
    app: AppHandle,
    target: String,
    page: Option<String>,
) -> Result<(), String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    on_main(&app, move |app| {
        if target == "settings" {
            return crate::records_runtime::open_settings_page(&app, page.as_deref());
        }
        windows::show(&app, &target)
    })
    .await?
}

#[tauri::command]
pub async fn window_hide(window: Webview, app: AppHandle, region: String) -> Result<(), String> {
    if region == "settings" {
        authorize(&window, &["settings"])?;
        return on_main(&app, move |app| windows::request_settings_close(&app)).await?;
    } else if region == "translation" {
        authorize(&window, &["translation"])?;
    } else if region == "clipboard" {
        authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    } else {
        return Err("invalid_argument".into());
    }
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if region == "clipboard" {
            state.image_text_operation.fetch_add(1, Ordering::SeqCst);
            state.operation.fetch_add(1, Ordering::SeqCst);
        }
        windows::hide(&app, &region)
    })
    .await?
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
pub fn clipboard_detail_ready(
    window: Webview,
    app: AppHandle,
    revision: u64,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if revision == 0 {
        return Err("invalid_argument".into());
    }
    windows::mark_clipboard_detail_ready(&app, revision)
}

#[tauri::command]
pub async fn settings_close_complete(
    window: Webview,
    app: AppHandle,
    allow_close: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        let was_closing = state.settings_closing.swap(false, Ordering::SeqCst);
        state
            .settings_close_generation
            .fetch_add(1, Ordering::SeqCst);
        if allow_close && was_closing {
            windows::hide(&app, "settings")?;
        }
        Ok(())
    })
    .await?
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

pub(super) fn translation_copy_part<'a>(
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
pub async fn window_start_drag(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    let target_window = window.window();
    on_main(&app, move |_| windows::start_window_drag(&target_window)).await?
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
pub async fn records_navigation_resolve(
    window: Webview,
    app: AppHandle,
    proceed: bool,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    on_main(&app, move |app| {
        crate::records_runtime::resolve_navigation(&app, proceed)
    })
    .await?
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
