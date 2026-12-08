use crate::{
    model::{
        compute_clipboard_detail_side, ClipboardDetailSide, ScreenRect, WindowState,
        CLIPBOARD_DEFAULT_HEIGHT, CLIPBOARD_MAX_WIDTH, CLIPBOARD_MIN_WIDTH,
        STANDALONE_TRANSLATION_DEFAULT_WIDTH, STANDALONE_TRANSLATION_MIN_HEIGHT,
    },
    platform, AppState,
};
use std::sync::atomic::Ordering;
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder,
    Window, WindowEvent,
};

pub fn prewarm_records(app: &AppHandle) -> Result<(), String> {
    create(app, "translation").map(|_| ())
}

pub(crate) fn settings_title(app: &AppHandle) -> &'static str {
    let locale = nami::lock_or_recover(&app.state::<AppState>().locale).clone();
    if crate::tray_menu::is_zh_locale(&locale) {
        "Nami · 设置"
    } else {
        "Nami · Settings"
    }
}

pub fn sync_settings_title(app: &AppHandle) {
    if !app
        .state::<AppState>()
        .settings_destroying
        .load(Ordering::SeqCst)
    {
        if let Some(window) = app.get_window("settings") {
            let _ = window.set_title(settings_title(app));
        }
    }
}

pub fn sync_theme(_app: &AppHandle) {}

fn create(app: &AppHandle, label: &str) -> Result<Window, String> {
    if label == "clipboard" {
        return create(app, "translation");
    }
    if let Some(window) = app.get_window(label) {
        return Ok(window);
    }
    let (width, height) = match label {
        "translation" => (
            STANDALONE_TRANSLATION_DEFAULT_WIDTH,
            CLIPBOARD_DEFAULT_HEIGHT,
        ),
        "settings" => (840.0, 640.0),
        _ => return Err("invalid_argument".into()),
    };
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title(if label == "settings" {
            settings_title(app)
        } else {
            "Nami"
        })
        .inner_size(width, height)
        .min_inner_size(340.0, STANDALONE_TRANSLATION_MIN_HEIGHT)
        .decorations(true)
        .transparent(false)
        .visible(false)
        .focused(false)
        .center()
        .build()
        .map_err(|_| "window_create")?;
    let window = window.as_ref().window();
    let handle = app.clone();
    let label = label.to_owned();
    window.on_window_event(move |event| {
        let result = match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                if label != "settings" {
                    hide(&handle, &label)
                } else {
                    request_settings_close(&handle)
                }
            }
            WindowEvent::Destroyed if label == "settings" => {
                let state = handle.state::<AppState>();
                state.settings_destroying.store(false, Ordering::SeqCst);
                state
                    .settings_close_generation
                    .fetch_add(1, Ordering::SeqCst);
                state.settings_closing.store(false, Ordering::SeqCst);
                if state.shortcuts_suspended.swap(false, Ordering::SeqCst) {
                    crate::sync_global_shortcuts(&handle);
                }
                if state.settings_reopen_pending.swap(false, Ordering::SeqCst) {
                    let reopen_app = handle.clone();
                    tauri::async_runtime::spawn(async move {
                        let target_app = reopen_app.clone();
                        let _ = reopen_app.run_on_main_thread(move || {
                            let _ = resume_navigation(&target_app, "settings");
                        });
                    });
                }
                Ok(())
            }
            WindowEvent::Resized(size) if label == "translation" => {
                if let Some(window) = handle.get_window("translation") {
                    let scale = window.scale_factor().unwrap_or(1.0);
                    let logical = size.to_logical::<f64>(scale);
                    let state = handle.state::<AppState>();
                    let mut windows = nami::lock_or_recover(&state.windows);
                    windows.resize_visible_width(logical.width);
                    windows.resize_visible_height(logical.height);
                    drop(windows);
                    emit_state(&handle)
                } else {
                    Ok(())
                }
            }
            WindowEvent::Focused(false) if label == "translation" => {
                nami::lock_or_recover(&handle.state::<AppState>().windows).blur();
                apply_translation(&handle)
            }
            _ => Ok(()),
        };
        if let Err(code) = result {
            let _ = handle.emit("layout_error", code);
        }
    });
    Ok(window)
}

pub fn emit_state(app: &AppHandle) -> Result<(), String> {
    let (state, ended) = {
        let state = app.state::<AppState>();
        let mut regions = nami::lock_or_recover(&state.windows);
        let ended = regions.sync_records_session();
        (regions.clone(), ended)
    };
    if ended {
        let app_state = app.state::<AppState>();
        app_state.clipboard_side_translation.clear();
        nami::lock_or_recover(&app_state.clipboard_translation).take();
        crate::clipboard_runtime::visibility(app, false)?;
        app_state.records_dirty.store(false, Ordering::SeqCst);
        nami::lock_or_recover(&app_state.records_navigation).take();
    }
    for label in ["translation", "clipboard", "settings"] {
        if let Some(view) = app.get_webview(label) {
            view.emit("window_state", &state)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

fn visible_width(state: &WindowState) -> f64 {
    (if state.clipboard_visible {
        state.clipboard_width
    } else {
        0.0
    }) + state.right_target_width()
}

fn layout(app: &AppHandle, anchor_right: bool) -> Result<(), String> {
    let window = app.get_window("translation").ok_or("window_unavailable")?;
    let scale = window.scale_factor().map_err(|_| "window_geometry")?;
    let position = window
        .outer_position()
        .ok()
        .map(|pos| pos.to_logical::<f64>(scale));
    let size = window
        .inner_size()
        .map_err(|_| "window_geometry")?
        .to_logical::<f64>(scale);
    let work_rect = window.current_monitor().ok().flatten().map(|monitor| {
        let work = monitor.work_area();
        let origin = work.position.to_logical::<f64>(scale);
        let size = work.size.to_logical::<f64>(scale);
        ScreenRect {
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
        }
    });
    let (state, anchor_right) = {
        let state = app.state::<AppState>();
        let mut state = nami::lock_or_recover(&state.windows);
        if let Some(work) = work_rect {
            state.clamp_right_panes_to_available(work.width);
            if let Some(pos) = position {
                if state.clipboard_visible
                    && !state.standalone_translation_visible
                    && state.clipboard_detail_visible
                    && state.right_extent <= 0.5
                {
                    state.clipboard_detail_side = compute_clipboard_detail_side(
                        pos.x,
                        state.clipboard_width,
                        state.desired_clipboard_detail_width(),
                        work,
                    );
                }
            }
        }
        let left_detail = !state.standalone_translation_visible
            && state.clipboard_detail_side == ClipboardDetailSide::Left;
        let anchor_right = keep_right_anchor(&state, anchor_right)
            || (left_detail && ((state.right_extent > 0.0) != state.right_visible()));
        state.clipboard_extent = if state.clipboard_visible {
            state.clipboard_width
        } else {
            0.0
        };
        state.right_extent = state.right_target_width();
        if let (Some(pos), Some(work)) = (position, work_rect) {
            let next_width = visible_width(&state);
            let list_left = if anchor_right {
                pos.x + size.width - next_width
            } else {
                pos.x
            };
            state.update_predicted_detail_side(list_left, work);
        }
        (state.clone(), anchor_right)
    };
    if !state.any_visible() {
        let app_state = app.state::<AppState>();
        let mut memory = nami::lock_or_recover(&app_state.window_position_memory);
        if let Some(prev) = memory.active_kind.take() {
            if let Some(pos) = position {
                memory.record_origin(prev, nami::model::ScreenPoint { x: pos.x, y: pos.y });
            }
        }
        drop(memory);
        window.hide().map_err(|_| "window_hide")?;
        return emit_state(app);
    }
    let width = visible_width(&state);
    let height = state.active_target_height();
    let min_height = state.active_min_height();
    let right_visible = state.right_visible();
    let minimum = if right_visible {
        state.right_min_width()
            + if state.clipboard_visible {
                state.clipboard_width
            } else {
                0.0
            }
    } else {
        CLIPBOARD_MIN_WIDTH
    };
    window
        .set_min_size(Some(LogicalSize::new(minimum, min_height)))
        .map_err(|_| "window_geometry")?;
    window
        .set_max_size(if right_visible {
            None
        } else {
            Some(LogicalSize::new(CLIPBOARD_MAX_WIDTH, 100_000.0))
        })
        .map_err(|_| "window_geometry")?;
    if (size.width - width).abs() > 0.5 || (size.height - height).abs() > 0.5 {
        let position = window
            .outer_position()
            .map_err(|_| "window_geometry")?
            .to_logical::<f64>(scale);
        window
            .set_size(LogicalSize::new(width, height))
            .map_err(|_| "window_geometry")?;
        if anchor_right {
            window
                .set_position(LogicalPosition::new(
                    position.x + size.width - width,
                    position.y,
                ))
                .map_err(|_| "window_geometry")?;
        }
    }
    let pinned = (state.standalone_translation_visible && state.translation_pinned)
        || (state.clipboard_visible && state.clipboard_pinned);
    window.set_always_on_top(pinned).map_err(|_| "window_pin")?;
    window.show().map_err(|_| "window_show")?;
    emit_state(app)
}

fn keep_right_anchor(state: &WindowState, requested: bool) -> bool {
    requested && ((state.right_extent > 0.0) == state.right_visible())
}

pub fn apply_translation(app: &AppHandle) -> Result<(), String> {
    layout(app, true)
}

pub fn resize_clipboard(app: &AppHandle, width: f64, initialize: bool) -> Result<(), String> {
    if !width.is_finite() {
        return Err("invalid_argument".into());
    }
    let (saved_list, saved_detail) = {
        let state = app.state::<AppState>();
        let mut state = nami::lock_or_recover(&state.windows);
        if initialize && state.clipboard_width_initialized {
            return Ok(());
        }
        if !initialize && state.clipboard_visible && state.clipboard_detail_visible {
            state.split_clipboard_width(width);
            state.clipboard_width_initialized = true;
            (state.clipboard_width, Some(state.clipboard_detail_width))
        } else {
            state.clipboard_width = width.clamp(CLIPBOARD_MIN_WIDTH, CLIPBOARD_MAX_WIDTH);
            state.clipboard_width_initialized = true;
            (state.clipboard_width, None)
        }
    };
    platform::save_history_width(saved_list);
    if let Some(detail) = saved_detail {
        platform::save_clipboard_detail_width(detail);
    }
    layout(app, false)
}

pub fn update_translation_level(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_window("translation") {
        let state = nami::lock_or_recover(&app.state::<AppState>().windows).clone();
        let pinned = (state.standalone_translation_visible && state.translation_pinned)
            || (state.clipboard_visible && state.clipboard_pinned);
        window.set_always_on_top(pinned).map_err(|_| "window_pin")?;
    }
    emit_state(app)
}

pub fn toggle_record_details(app: &AppHandle, record_id: Option<String>) -> Result<(), String> {
    let changed = {
        let state = app.state::<AppState>();
        let mut regions = nami::lock_or_recover(&state.windows);
        let before = (
            regions.clipboard_detail_visible,
            regions.clipboard_detail_id.clone(),
        );
        if let Some(record_id) = record_id {
            if !regions.clipboard_visible
                || regions.records_editor_open
                || state.records_dirty.load(Ordering::SeqCst)
            {
                return Err("cancelled".into());
            }
            regions.preview_clipboard_record(record_id);
        } else {
            regions.toggle_clipboard_details();
        }
        before
            != (
                regions.clipboard_detail_visible,
                regions.clipboard_detail_id.clone(),
            )
    };
    if changed {
        app.state::<AppState>()
            .enlarged_preview_operation
            .fetch_add(1, Ordering::SeqCst);
        let _ = app.run_on_main_thread(platform::hide_enlarged_qr);
    }
    apply_translation(app)
}

pub fn open_clipboard_translation(app: &AppHandle, record_id: String) -> Result<(), String> {
    nami::lock_or_recover(&app.state::<AppState>().windows).open_clipboard_translation(record_id);
    apply_translation(app)
}

pub fn show(app: &AppHandle, target: &str) -> Result<(), String> {
    show_entry(app, target, true)
}

pub fn resume_navigation(app: &AppHandle, target: &str) -> Result<(), String> {
    show_entry(app, target, false)
}

fn show_entry(app: &AppHandle, target: &str, capture: bool) -> Result<(), String> {
    if !["translation", "clipboard", "settings"].contains(&target) {
        return Err("invalid_argument".into());
    }
    let paste_target = (capture && target != "settings").then(platform::capture_target);
    if target != "settings"
        && crate::records_runtime::defer_navigation_with_target(app, target, paste_target)?
    {
        return Ok(());
    }
    if let Some(paste_target) = paste_target {
        let state = app.state::<AppState>();
        state.operation.fetch_add(1, Ordering::SeqCst);
        *nami::lock_or_recover(&state.target) = paste_target;
    }
    if target == "settings" {
        let state = app.state::<AppState>();
        if let Some(existing) = app.get_window("settings") {
            if state.settings_destroying.load(Ordering::SeqCst) || existing.is_visible().is_err() {
                state.settings_reopen_pending.store(true, Ordering::SeqCst);
                return Ok(());
            }
            state
                .settings_close_generation
                .fetch_add(1, Ordering::SeqCst);
            state.settings_closing.store(false, Ordering::SeqCst);
        } else {
            state.settings_destroying.store(false, Ordering::SeqCst);
        }
        state.settings_reopen_pending.store(false, Ordering::SeqCst);
    }
    let window = create(app, target)?;
    let was_hidden = window.is_visible().ok() != Some(true);
    if target != "settings" {
        let target_kind = if target == "translation" {
            nami::model::WindowKind::Translation
        } else {
            nami::model::WindowKind::Clipboard
        };
        let app_state = app.state::<AppState>();
        let prev_kind = nami::lock_or_recover(&app_state.window_position_memory).active_kind;
        if !was_hidden {
            if let Some(prev) = prev_kind.filter(|prev| *prev != target_kind) {
                if let (Ok(scale), Ok(pos)) = (window.scale_factor(), window.outer_position()) {
                    let logical = pos.to_logical::<f64>(scale);
                    nami::lock_or_recover(&app_state.window_position_memory).record_origin(
                        prev,
                        nami::model::ScreenPoint {
                            x: logical.x,
                            y: logical.y,
                        },
                    );
                }
            }
        }
        let left_standalone = {
            let mut regions = nami::lock_or_recover(&app_state.windows);
            let was_standalone = regions.standalone_translation_visible;
            if target == "translation" {
                regions.summon_standalone_translation();
            } else {
                regions.show_clipboard();
                regions.records_focus += 1;
            }
            was_standalone && !regions.standalone_translation_visible
        };
        if left_standalone {
            app_state.standalone_translation.bump_revision();
        }
        apply_translation(app)?;
        if was_hidden || prev_kind != Some(target_kind) {
            let mode = app_state.window_position_mode_for(target_kind);
            if mode == nami::model::WindowPositionMode::LastPosition {
                let saved =
                    nami::lock_or_recover(&app_state.window_position_memory).origin(target_kind);
                if let Some(origin) = saved {
                    let _ = window.set_position(tauri::LogicalPosition::new(origin.x, origin.y));
                } else {
                    let _ = window.center();
                }
            } else {
                let _ = window.center();
            }
        }
        nami::lock_or_recover(&app_state.window_position_memory).active_kind = Some(target_kind);
    }
    window.show().map_err(|_| "window_show")?;
    #[cfg(feature = "ui-tests")]
    if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
        return if target == "settings" {
            emit_state(app)
        } else {
            Ok(())
        };
    }
    window.set_focus().map_err(|_| "window_focus")?;
    if let Some(view) = app.get_webview(if target == "clipboard" {
        "translation"
    } else {
        target
    }) {
        view.set_focus().map_err(|_| "window_focus")?;
    }
    if target == "settings" {
        emit_state(app)
    } else {
        Ok(())
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardFocusPane {
    List,
    DetailPane,
}

#[allow(dead_code)]
pub fn clipboard_workspace_focus(_app: &AppHandle) -> Option<ClipboardFocusPane> {
    None
}

#[allow(dead_code)]
pub fn clipboard_has_focus(_app: &AppHandle) -> bool {
    false
}

pub fn focus_records(app: &AppHandle) -> Result<(), String> {
    focus_records_view(app, None)
}

pub fn focus_records_view(app: &AppHandle, preferred: Option<&str>) -> Result<(), String> {
    let view = preferred
        .and_then(|label| app.get_webview(label))
        .or_else(|| app.get_webview("clipboard"))
        .or_else(|| app.get_webview("translation"))
        .ok_or("window_unavailable")?;
    view.window().set_focus().map_err(|_| "window_focus")?;
    view.set_focus().map_err(|_| "window_focus".into())
}

pub fn reveal_clipboard_failure(app: &AppHandle) -> Result<(), String> {
    nami::lock_or_recover(&app.state::<AppState>().windows).show_clipboard();
    apply_translation(app)?;
    if let Some(window) = app.get_window("translation") {
        reveal_without_focus(&window)?;
    }
    Ok(())
}

pub fn hide_after_clipboard_use(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    state.standalone_translation.bump_revision();
    nami::lock_or_recover(&state.windows).dismiss();
    apply_translation(app)
}

pub fn reveal_without_focus(window: &Window) -> Result<(), String> {
    window.show().map_err(|_| "window_show".into())
}

pub fn hide(app: &AppHandle, region: &str) -> Result<(), String> {
    match region {
        "translation" | "clipboard" => {
            let state = app.state::<AppState>();
            state.standalone_translation.bump_revision();
            if region == "clipboard" {
                state.operation.fetch_add(1, Ordering::SeqCst);
                state.link_preview.on_clipboard_hidden();
            }
            nami::lock_or_recover(&state.windows).dismiss();
            apply_translation(app)
        }
        "settings" => {
            let state = app.state::<AppState>();
            state
                .settings_close_generation
                .fetch_add(1, Ordering::SeqCst);
            state.settings_closing.store(false, Ordering::SeqCst);
            if state.shortcuts_suspended.swap(false, Ordering::SeqCst) {
                crate::sync_global_shortcuts(app);
            }
            if let Some(window) = app.get_window("settings") {
                if state.settings_destroying.swap(true, Ordering::SeqCst) {
                    return Ok(());
                }
                state.settings_reopen_pending.store(false, Ordering::SeqCst);
                if window.is_visible().is_ok() && window.destroy().is_err() {
                    state.settings_destroying.store(false, Ordering::SeqCst);
                    return Err("window_hide".into());
                }
            } else {
                state.settings_destroying.store(false, Ordering::SeqCst);
                state.settings_reopen_pending.store(false, Ordering::SeqCst);
            }
            Ok(())
        }
        _ => Err("invalid_argument".into()),
    }
}

pub fn request_settings_close(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if app.get_window("settings").is_none() || state.settings_destroying.load(Ordering::SeqCst) {
        return Ok(());
    }
    if state.settings_closing.swap(true, Ordering::SeqCst) {
        if state.storage_task_active.load(Ordering::SeqCst) > 0 {
            return Ok(());
        }
        return hide(app, "settings");
    }
    let generation = state
        .settings_close_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let Some(view) = app.get_webview("settings") else {
        return hide(app, "settings");
    };
    if view.emit("settings_before_close", ()).is_err() {
        return hide(app, "settings");
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut idle_since: Option<std::time::Instant> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let state = handle.state::<AppState>();
            if state.settings_close_generation.load(Ordering::SeqCst) != generation
                || !state.settings_closing.load(Ordering::SeqCst)
            {
                return;
            }
            if state.storage_task_active.load(Ordering::SeqCst) > 0
                && std::time::Instant::now() < deadline
            {
                idle_since = None;
                continue;
            }
            let started = *idle_since.get_or_insert_with(std::time::Instant::now);
            if started.elapsed() >= std::time::Duration::from_millis(1200)
                || std::time::Instant::now() >= deadline
            {
                if state.settings_close_generation.load(Ordering::SeqCst) == generation
                    && state.settings_closing.swap(false, Ordering::SeqCst)
                {
                    let close_app = handle.clone();
                    let _ = handle.run_on_main_thread(move || {
                        let _ = hide(&close_app, "settings");
                    });
                }
                return;
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::STANDALONE_TRANSLATION_DEFAULT_HEIGHT;
    #[test]
    fn shared_host_width_only_includes_visible_regions() {
        let mut state = WindowState::default();
        assert_eq!(visible_width(&state), 0.0);
        state.summon_standalone_translation();
        assert_eq!(visible_width(&state), STANDALONE_TRANSLATION_DEFAULT_WIDTH);
        assert_eq!(
            state.active_target_height(),
            STANDALONE_TRANSLATION_DEFAULT_HEIGHT
        );
        state.show_clipboard();
        assert_eq!(visible_width(&state), 360.0);
        assert_eq!(state.active_target_height(), CLIPBOARD_DEFAULT_HEIGHT);
        state.toggle_clipboard_details();
        assert_eq!(visible_width(&state), 840.0);
        state.open_clipboard_translation("rec-1".into());
        assert_eq!(visible_width(&state), 840.0);
        state.toggle_clipboard_details();
        assert_eq!(visible_width(&state), 360.0);
        state.dismiss();
        assert_eq!(visible_width(&state), 0.0);
    }
}
