#[allow(unused_imports)]
use super::*;

pub(super) fn window_visible_screen_rect(window: &Window) -> Option<ScreenRect> {
    platform::window_screen_visible_frame(window).map(|rect| ScreenRect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    })
}

pub(super) fn update_clipboard_size_limits(app: &AppHandle, window: &Window) -> Result<(), String> {
    let (minimum, maximum, min_height) = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        let right_visible = windows.right_visible();
        let (minimum, maximum) = if !right_visible {
            (CLIPBOARD_MIN_WIDTH, Some(CLIPBOARD_MAX_WIDTH))
        } else if windows.native_resizing
            && windows.native_resize_pane == NativeResizePane::Clipboard
        {
            (
                CLIPBOARD_MIN_WIDTH + windows.clipboard_detail_width,
                Some(CLIPBOARD_MAX_WIDTH + windows.clipboard_detail_width),
            )
        } else {
            (windows.clipboard_width + CLIPBOARD_DETAIL_MIN_WIDTH, None)
        };
        (minimum, maximum, windows.clipboard_min_height())
    };
    window
        .set_min_size(Some(LogicalSize::new(minimum, min_height)))
        .map_err(|_| "window_geometry")?;
    window
        .set_max_size(maximum.map(|max_w| LogicalSize::new(max_w, 100_000.0)))
        .map_err(|_| "window_geometry".into())
}

pub(super) fn standalone_translation_size_limits_for_state(
    windows: &WindowState,
) -> (f64, Option<f64>, f64) {
    let (minimum, maximum) = if windows.translation_resizing
        && windows.translation_resize_pane == TranslationResizePane::List
    {
        (
            STANDALONE_TRANSLATION_LIST_MIN_WIDTH + windows.translation_detail_width,
            Some(STANDALONE_TRANSLATION_LIST_MAX_WIDTH + windows.translation_detail_width),
        )
    } else {
        (
            windows.translation_list_width + STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH,
            None,
        )
    };
    (minimum, maximum, windows.translation_min_height())
}

fn update_standalone_translation_size_limits(
    app: &AppHandle,
    window: &Window,
) -> Result<(), String> {
    let (minimum, maximum, min_height) = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        standalone_translation_size_limits_for_state(&windows)
    };
    window
        .set_min_size(Some(LogicalSize::new(minimum, min_height)))
        .map_err(|_| "window_geometry")?;
    window
        .set_max_size(maximum.map(|max_w| LogicalSize::new(max_w, 100_000.0)))
        .map_err(|_| "window_geometry".into())
}

fn window_content_size(window: &Window) -> Result<LogicalSize<f64>, String> {
    let native = window.ns_window().map_err(|_| "window_geometry")?;
    unsafe {
        let native = native.cast::<AnyObject>();
        let content: *mut AnyObject = objc2::msg_send![native, contentView];
        let bounds: objc2_foundation::NSRect = objc2::msg_send![content, bounds];
        // Child WebView sizes are independent of the visible native window.
        Ok(LogicalSize::new(bounds.size.width, bounds.size.height))
    }
}

pub(super) fn native_window_frame(window: &Window) -> Result<objc2_foundation::NSRect, String> {
    let native = window.ns_window().map_err(|_| "window_geometry")?;
    unsafe { Ok(objc2::msg_send![native.cast::<AnyObject>(), frame]) }
}

fn resolve_native_resize_pane(
    window: &Window,
    state: &WindowState,
    direction: Option<u32>,
) -> NativeResizePane {
    if !state.clipboard_visible || !state.clipboard_detail_visible {
        return NativeResizePane::Clipboard;
    }
    let left_detail = state.clipboard_detail_side == ClipboardDetailSide::Left;
    if let Some(dir) = direction {
        if dir & native_resize::LEFT != 0 {
            return if left_detail {
                NativeResizePane::Detail
            } else {
                NativeResizePane::Clipboard
            };
        }
        if dir & native_resize::RIGHT != 0 {
            return if left_detail {
                NativeResizePane::Clipboard
            } else {
                NativeResizePane::Detail
            };
        }
        return NativeResizePane::Detail;
    }
    if let Ok(frame) = native_window_frame(window) {
        let mouse: NSPoint = unsafe { objc2::msg_send![objc2::class!(NSEvent), mouseLocation] };
        let local_x = mouse.x - frame.origin.x;
        let seam = if left_detail {
            state.clipboard_detail_width
        } else {
            state.clipboard_width
        };
        let on_left_side = local_x < seam;
        return if on_left_side == left_detail {
            NativeResizePane::Detail
        } else {
            NativeResizePane::Clipboard
        };
    }
    NativeResizePane::Detail
}

pub(super) fn begin_clipboard_resize(app: &AppHandle) -> Result<(), String> {
    begin_clipboard_resize_for_direction(app, None)
}

pub(super) fn begin_clipboard_resize_for_direction(
    app: &AppHandle,
    direction: Option<u32>,
) -> Result<(), String> {
    notify_window_moving(app, "clipboard");
    // Complete any interrupted extension before the native drag establishes its limits.
    let cancelled_pending = app
        .state::<AppState>()
        .cancel_clipboard_detail_pending_reveal();
    let animating = cancelled_pending
        || nami::lock_or_recover(&app.state::<AppState>().windows)
            .motion_anchor
            .is_some();
    if animating {
        layout_clipboard(app, false)?;
    }
    let window = app.get_window("clipboard").ok_or("window_unavailable")?;
    let geometry = {
        let state = app.state::<AppState>();
        let mut state = nami::lock_or_recover(&state.windows);
        let pane = resolve_native_resize_pane(&window, &state, direction);
        state.native_resizing = true;
        state.native_resize_pane = pane;
        StageGeometry {
            mode: StageMode::NativeResize,
            clipboard_extent: state.clipboard_extent,
            detail_extent: state.right_extent,
            clipboard_width: state.clipboard_width,
            right_width: state.right_target_width(),
            clipboard_visible: state.clipboard_visible,
            right_visible: state.right_visible(),
            detail_side: state.clipboard_detail_side,
            resize_pane: pane,
        }
    };
    // AppKit owns the window frame and the stage keeps both WebViews glued to
    // the correct edges for every frame of the live drag.
    update_clipboard_stage(&window, geometry)?;
    update_clipboard_size_limits(app, &window)
}

pub(super) fn resolve_translation_resize_pane_for_direction(
    direction: Option<u32>,
) -> Option<TranslationResizePane> {
    direction.map(|dir| {
        if dir & native_resize::LEFT != 0 {
            TranslationResizePane::List
        } else {
            TranslationResizePane::Detail
        }
    })
}

fn resolve_translation_resize_pane(
    window: &Window,
    state: &WindowState,
    direction: Option<u32>,
) -> TranslationResizePane {
    if let Some(pane) = resolve_translation_resize_pane_for_direction(direction) {
        return pane;
    }
    if let Ok(frame) = native_window_frame(window) {
        let mouse: NSPoint = unsafe { objc2::msg_send![objc2::class!(NSEvent), mouseLocation] };
        let local_x = mouse.x - frame.origin.x;
        return if local_x < state.translation_list_width {
            TranslationResizePane::List
        } else {
            TranslationResizePane::Detail
        };
    }
    TranslationResizePane::Detail
}

fn sync_translation_resize_pane_attr(app: &AppHandle, pane: Option<TranslationResizePane>) {
    if let Some(webview) = app.get_webview("translation") {
        let script = match pane {
            Some(TranslationResizePane::List) => {
                "document.documentElement.dataset.translationResizePane = 'list';"
            }
            Some(TranslationResizePane::Detail) => {
                "document.documentElement.dataset.translationResizePane = 'detail';"
            }
            None => "delete document.documentElement.dataset.translationResizePane;",
        };
        let _ = webview.eval(script);
    }
}

pub(super) fn begin_standalone_translation_resize(app: &AppHandle) -> Result<(), String> {
    begin_standalone_translation_resize_for_direction(app, None)
}

pub(super) fn begin_standalone_translation_resize_for_direction(
    app: &AppHandle,
    direction: Option<u32>,
) -> Result<(), String> {
    notify_window_moving(app, "translation");
    let window = app.get_window("translation").ok_or("window_unavailable")?;
    let pane = {
        let state = app.state::<AppState>();
        let mut windows = nami::lock_or_recover(&state.windows);
        let pane = resolve_translation_resize_pane(&window, &windows, direction);
        windows.translation_resizing = true;
        windows.translation_resize_pane = pane;
        pane
    };
    if let Ok(stage) = standalone_translation_stage(&window) {
        stage.ivars().resizing.set(true);
    }
    sync_translation_resize_pane_attr(app, Some(pane));
    update_standalone_translation_size_limits(app, &window)?;
    emit_state(app)
}

#[derive(Default)]
struct WindowSizePersistPlan {
    clipboard_width: Option<f64>,
    clipboard_detail_width: Option<f64>,
    clipboard_height: Option<f64>,
    translation_width: Option<f64>,
    translation_list_width: Option<f64>,
    translation_detail_width: Option<f64>,
    translation_height: Option<f64>,
}

impl WindowSizePersistPlan {
    fn commit(self) {
        if let Some(width) = self.clipboard_width {
            platform::save_history_width(width);
        }
        if let Some(width) = self.clipboard_detail_width {
            platform::save_clipboard_detail_width(width);
        }
        if let Some(height) = self.clipboard_height {
            platform::save_clipboard_height(height);
        }
        if let Some(width) = self.translation_width {
            platform::save_translation_width(width);
        }
        if let Some(width) = self.translation_list_width {
            platform::save_translation_list_width(width);
        }
        if let Some(width) = self.translation_detail_width {
            platform::save_translation_detail_width(width);
        }
        if let Some(height) = self.translation_height {
            platform::save_translation_height(height);
        }
    }
}

fn apply_clipboard_resized_dimensions(
    state: &mut WindowState,
    size: LogicalSize<f64>,
) -> WindowSizePersistPlan {
    let pane = state.native_resize_pane;
    state.resize_clipboard_width_for_pane(size.width, pane);
    state.resize_clipboard_height(size.height);
    if state.clipboard_visible && !state.clipboard_detail_visible {
        WindowSizePersistPlan {
            clipboard_width: Some(state.clipboard_width),
            clipboard_height: Some(state.clipboard_height),
            ..Default::default()
        }
    } else if state.clipboard_visible && state.clipboard_detail_visible {
        match pane {
            NativeResizePane::Clipboard => WindowSizePersistPlan {
                clipboard_width: Some(state.clipboard_width),
                clipboard_height: Some(state.clipboard_height),
                ..Default::default()
            },
            NativeResizePane::Detail => WindowSizePersistPlan {
                clipboard_detail_width: Some(state.clipboard_detail_width),
                clipboard_height: Some(state.clipboard_height),
                ..Default::default()
            },
        }
    } else {
        WindowSizePersistPlan::default()
    }
}

pub(super) fn end_clipboard_resize(app: &AppHandle, window: &Window) -> Result<(), String> {
    let size = window_content_size(window)?;
    let frame_x = native_window_frame(window).ok().map(|f| f.origin.x);
    let visible_frame = window_visible_screen_rect(window);
    let persist = {
        let state = app.state::<AppState>();
        let mut state = nami::lock_or_recover(&state.windows);
        if state.motion_anchor.is_some() || !state.clipboard_visible {
            state.native_resizing = false;
            state.native_resize_pane = NativeResizePane::Detail;
            return Ok(());
        }
        let persist = apply_clipboard_resized_dimensions(&mut state, size);
        state.native_resizing = false;
        state.native_resize_pane = NativeResizePane::Detail;
        if let (Some(list_left), Some(vf)) = (frame_x, visible_frame) {
            state.update_predicted_detail_side(list_left, vf);
        }
        persist
    };
    persist.commit();
    sync_clipboard_views(app, window)?;
    update_clipboard_size_limits(app, window)?;
    invalidate_shadow(window);
    reset_host_webviews_hover(app, "clipboard");
    emit_state(app)
}

pub(super) fn end_standalone_translation_resize(
    app: &AppHandle,
    window: &Window,
) -> Result<(), String> {
    if let Ok(stage) = standalone_translation_stage(window) {
        stage.ivars().resizing.set(false);
        stage.finish_layout();
        stage.invalidate_resize_cursors();
    }
    let size = window_content_size(window)?;
    let persist = {
        let state = app.state::<AppState>();
        let mut windows = nami::lock_or_recover(&state.windows);
        if !windows.standalone_translation_visible {
            windows.translation_resizing = false;
            windows.translation_resize_pane = TranslationResizePane::Detail;
            return Ok(());
        }
        windows.resize_translation_size(size.width, size.height);
        windows.translation_resizing = false;
        windows.translation_resize_pane = TranslationResizePane::Detail;
        WindowSizePersistPlan {
            translation_width: Some(windows.translation_width),
            translation_list_width: Some(windows.translation_list_width),
            translation_detail_width: Some(windows.translation_detail_width),
            translation_height: Some(windows.translation_height),
            ..Default::default()
        }
    };
    sync_translation_resize_pane_attr(app, None);
    persist.commit();
    update_standalone_translation_size_limits(app, window)?;
    invalidate_shadow(window);
    emit_state(app)
}

pub(super) fn invalidate_shadow(window: &Window) {
    if let Ok(native) = window.ns_window() {
        unsafe {
            let _: () = objc2::msg_send![native.cast::<AnyObject>(), invalidateShadow];
        }
    }
}

pub(super) fn track_clipboard_resize(app: &AppHandle, window: &Window) -> Result<(), String> {
    let size = window_content_size(window)?;
    let persist = {
        let state = app.state::<AppState>();
        let mut state = nami::lock_or_recover(&state.windows);
        if state.motion_anchor.is_some() || !state.clipboard_visible {
            return Ok(());
        }
        apply_clipboard_resized_dimensions(&mut state, size)
    };
    persist.commit();
    sync_clipboard_views(app, window)?;
    emit_state(app)
}

pub(super) fn track_standalone_translation_resize(
    app: &AppHandle,
    window: &Window,
) -> Result<(), String> {
    let size = window_content_size(window)?;
    let persist = {
        let state = app.state::<AppState>();
        let mut windows = nami::lock_or_recover(&state.windows);
        if !windows.standalone_translation_visible {
            return Ok(());
        }
        windows.resize_translation_size(size.width, size.height);
        WindowSizePersistPlan {
            translation_width: Some(windows.translation_width),
            translation_list_width: Some(windows.translation_list_width),
            translation_detail_width: Some(windows.translation_detail_width),
            translation_height: Some(windows.translation_height),
            ..Default::default()
        }
    };
    persist.commit();
    if let Ok(stage) = standalone_translation_stage(window) {
        stage.finish_layout();
    }
    emit_state(app)
}

pub fn apply_clipboard(app: &AppHandle) -> Result<(), String> {
    layout_clipboard(app, true)
}

#[cfg_attr(not(feature = "ui-tests"), allow(dead_code))]
pub fn apply_translation(app: &AppHandle) -> Result<(), String> {
    layout_clipboard(app, true)?;
    layout_standalone_translation(app)
}

pub fn resize_clipboard(app: &AppHandle, width: f64, initialize: bool) -> Result<(), String> {
    resize_clipboard_inner(app, width, initialize, true)
}

fn split_clipboard_divider(app: &AppHandle, width: f64, finished: bool) -> Result<(), String> {
    if !width.is_finite() {
        return Err("invalid_argument".into());
    }
    let Some(window) = app.get_window("clipboard") else {
        return Err("window_unavailable".into());
    };
    let (layout, persist) = {
        let state = app.state::<AppState>();
        let mut windows = nami::lock_or_recover(&state.windows);
        if windows.motion_anchor.is_some()
            || state
                .clipboard_detail_pending_reveal_rev
                .load(Ordering::SeqCst)
                != 0
            || windows.right_extent <= 0.5
            || !windows.clipboard_visible
            || !windows.clipboard_detail_visible
        {
            return Ok(());
        }
        windows.split_clipboard_width(width);
        windows.clipboard_width_initialized = true;
        let persist = if finished {
            WindowSizePersistPlan {
                clipboard_width: Some(windows.clipboard_width),
                clipboard_detail_width: Some(windows.clipboard_detail_width),
                ..Default::default()
            }
        } else {
            WindowSizePersistPlan::default()
        };
        (PanelLayoutSnapshot::from_window_state(&windows), persist)
    };
    let height = window_content_size(&window)?.height;
    set_native_frame(&window, None, layout, height, false)?;
    if finished {
        persist.commit();
        update_clipboard_size_limits(app, &window)?;
        emit_state(app)?;
    }
    Ok(())
}

fn resize_clipboard_inner(
    app: &AppHandle,
    width: f64,
    initialize: bool,
    finished: bool,
) -> Result<(), String> {
    if !width.is_finite() {
        return Err("invalid_argument".into());
    }
    let two_pane_split = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        !initialize && windows.clipboard_visible && windows.clipboard_detail_visible
    };
    if two_pane_split {
        return split_clipboard_divider(app, width, finished);
    }
    let Some(window) = app.get_window("clipboard") else {
        return Err("window_unavailable".into());
    };
    let scale = window.scale_factor().map_err(|_| "window_geometry")?;
    let left = native_window_frame(&window)?.origin.x;
    let visible_frame = window_visible_screen_rect(&window);
    let mut width = width.clamp(CLIPBOARD_MIN_WIDTH, CLIPBOARD_MAX_WIDTH);
    let (frame, revision) = {
        let state = app.state::<AppState>();
        let mut state = nami::lock_or_recover(&state.windows);
        if (initialize && state.clipboard_width_initialized)
            || (!initialize && state.motion_anchor.is_some())
        {
            return Ok(());
        }
        let right_width = state.right_target_width();
        if state.clipboard_visible {
            if let Some(vf) = visible_frame {
                let right = vf.x + vf.width;
                let available = right - left - right_width;
                width = width.min(available.max(CLIPBOARD_MIN_WIDTH));
            }
        }
        state.clipboard_width = width.round();
        state.clipboard_width_initialized = true;
        if let Some(vf) = visible_frame {
            state.update_predicted_detail_side(left, vf);
        }
        state.motion_revision += 1;
        state.motion_anchor = Some(
            left + if state.clipboard_visible {
                state.clipboard_width
            } else {
                0.0
            },
        );
        (
            PanelFrame {
                left,
                clipboard: if state.clipboard_visible {
                    state.clipboard_width
                } else {
                    0.0
                },
                right: right_width,
            },
            state.motion_revision,
        )
    };
    if finished {
        platform::save_history_width(width.round());
    }
    if let Ok(stage) = clipboard_stage(&window) {
        stage.stop_motion();
    }
    if finished {
        window
            .set_min_size(Some(LogicalSize::new(1.0, 440.0)))
            .map_err(|_| "window_geometry")?;
        window
            .set_max_size::<LogicalSize<f64>>(None)
            .map_err(|_| "window_geometry")?;
    }
    let top = window
        .outer_position()
        .map_err(|_| "window_geometry")?
        .to_logical::<f64>(scale)
        .y;
    let height = window_content_size(&window)?.height;
    let result = set_panel_frame(
        app,
        &window,
        revision,
        (frame, PanelFrame::default()),
        top,
        height,
        finished,
    );
    if !finished {
        nami::lock_or_recover(&app.state::<AppState>().windows).motion_anchor = None;
    }
    result?;
    Ok(())
}

pub(super) fn sync_clipboard_views(app: &AppHandle, window: &Window) -> Result<(), String> {
    let layout = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        PanelLayoutSnapshot::from_window_state(&windows)
    };
    let height = window_content_size(window)?.height;
    set_native_frame(window, None, layout, height, false)
}

fn ns_origin_y(window: &Window, top: f64, height: f64) -> Result<f64, String> {
    let current_top = window
        .outer_position()
        .map_err(|_| "window_geometry")?
        .to_logical::<f64>(window.scale_factor().map_err(|_| "window_geometry")?)
        .y;
    let current = native_window_frame(window)?;
    Ok(current.origin.y + current.size.height - height + current_top - top)
}

pub(super) fn quantize_panel_frame(frame: PanelFrame, left_detail: bool) -> PanelFrame {
    let clipboard = frame.clipboard.round().max(0.0);
    let right = frame.right.round().max(0.0);
    let left = if left_detail {
        let anchor = (frame.left + frame.right + frame.clipboard).round();
        anchor - right - clipboard
    } else {
        let anchor = (frame.left + frame.clipboard).round();
        anchor - clipboard
    };
    PanelFrame {
        left,
        clipboard,
        right,
    }
}

pub(super) fn smoothstep_y(start: f64, target: f64, elapsed: f64) -> f64 {
    let duration = crate::model::DETAIL_ANIMATION_DURATION_SECS;
    if (start - target).abs() < 0.5 || elapsed >= duration {
        return target.round();
    }
    let progress = (elapsed / duration).clamp(0.0, 1.0);
    let (eased, _) = crate::model::ease_in_out_bezier(progress);
    (start + (target - start) * eased).round()
}

fn set_native_frame(
    window: &Window,
    frame: Option<(PanelFrame, f64)>,
    layout: PanelLayoutSnapshot,
    height: f64,
    finished: bool,
) -> Result<(), String> {
    let stage = clipboard_stage(window)?;
    let tx_cls = objc2::runtime::AnyClass::get(c"CATransaction");
    if let Some(tx) = tx_cls {
        unsafe {
            let _: () = objc2::msg_send![tx, begin];
            let _: () = objc2::msg_send![tx, setDisableActions: true];
        }
    }
    stage.configure_with_motion(
        layout.stage_geometry(frame.map(|(frame, _)| frame)),
        frame.is_some() && !finished,
    );
    if let Some((frame, ns_y)) = frame {
        let native = window
            .ns_window()
            .map_err(|_| "window_geometry")?
            .cast::<AnyObject>();
        unsafe {
            let rect = objc2_foundation::NSRect::new(
                objc2_foundation::NSPoint::new(frame.left, ns_y),
                objc2_foundation::NSSize::new(frame.clipboard + frame.right, height),
            );
            let current: objc2_foundation::NSRect = objc2::msg_send![native, frame];
            if current != rect {
                // Always pass `display: false`: synchronous `setFrame:display:YES` can
                // invoke `-[TaoView drawRect:]` -> `tao::AppState::handle_redraw`, which
                // self-deadlocks `HANDLER.callback` when called inside any `UserEvent`
                // (`TrayIconEvent`, `MenuEvent`, or `run_on_main_thread` task).
                let _: () = objc2::msg_send![native, setFrame: rect, display: false];
            }
        }
    }
    if let Ok(native) = window.ns_window() {
        unsafe {
            sync_wallpaper_canvas_width(
                native.cast::<AnyObject>(),
                layout.clipboard_width + layout.clipboard_detail_width,
            );
        }
    }
    // Lay out both WebViews in the same transaction as the window frame change. The
    // stage, not AppKit autoresizing, owns the sibling pane geometry.
    stage.finish_layout();
    if let Some(tx) = tx_cls {
        unsafe {
            let _: () = objc2::msg_send![tx, commit];
        }
    }
    if finished {
        invalidate_shadow(window);
    }
    Ok(())
}

pub(super) fn set_panel_frame(
    app: &AppHandle,
    window: &Window,
    revision: u64,
    motion: (PanelFrame, PanelFrame),
    top: f64,
    height: f64,
    finished: bool,
) -> Result<bool, String> {
    let ns_y = ns_origin_y(window, top, height)?;
    set_panel_frame_ns_y_with_visibility(
        app, window, revision, motion, ns_y, height, finished, true,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_panel_frame_ns_y(
    app: &AppHandle,
    window: &Window,
    layout: PanelLayoutSnapshot,
    frame: PanelFrame,
    ns_y: f64,
    height: f64,
    finished: bool,
    sync_webviews: bool,
) -> Result<bool, String> {
    let left_detail = layout.clipboard_detail_side == ClipboardDetailSide::Left;
    let frame = quantize_panel_frame(frame, left_detail);
    set_native_frame(
        window,
        Some((frame, ns_y.round())),
        layout,
        height,
        finished,
    )?;
    if finished {
        update_clipboard_size_limits(app, window)?;
        let visible_frame = window_visible_screen_rect(window);
        {
            let state = app.state::<AppState>();
            let mut windows = nami::lock_or_recover(&state.windows);
            windows.motion_anchor = None;
            if let Some(vf) = visible_frame {
                windows.update_predicted_detail_side(frame.left, vf);
            }
        }
        if let Ok(stage) = clipboard_stage(window) {
            stage.invalidate_resize_cursors();
        }
        reset_host_webviews_hover(app, "clipboard");
        emit_state_with_visibility(app, sync_webviews, false)?;
    }
    Ok(!finished)
}

#[allow(clippy::too_many_arguments)]
fn set_panel_frame_ns_y_with_visibility(
    app: &AppHandle,
    window: &Window,
    revision: u64,
    motion: (PanelFrame, PanelFrame),
    ns_y: f64,
    height: f64,
    finished: bool,
    sync_webviews: bool,
) -> Result<bool, String> {
    let (frame, velocity) = motion;
    let layout = {
        let state = app.state::<AppState>();
        let mut windows = nami::lock_or_recover(&state.windows);
        if windows.motion_revision != revision {
            return Ok(false);
        }
        windows.clipboard_extent = frame.clipboard;
        windows.right_extent = frame.right;
        windows.motion_velocity = velocity;
        PanelLayoutSnapshot::from_window_state(&windows)
    };
    apply_panel_frame_ns_y(
        app,
        window,
        layout,
        frame,
        ns_y,
        height,
        finished,
        sync_webviews,
    )
}

pub(super) fn clamp_spring_frame(
    mut frame: PanelFrame,
    mut speed: PanelFrame,
    start: PanelFrame,
    target: PanelFrame,
    left_detail: bool,
    clipboard_width: f64,
) -> (PanelFrame, PanelFrame, bool) {
    let right_limit = target.right.max(start.right);
    if left_detail {
        let anchor = frame.left + frame.right + frame.clipboard;
        if frame.clipboard < 0.0 || frame.clipboard > clipboard_width {
            frame.clipboard = frame.clipboard.clamp(0.0, clipboard_width);
            speed.left += speed.clipboard;
            speed.clipboard = 0.0;
        }
        if frame.right < 0.0 || frame.right > right_limit {
            frame.right = frame.right.clamp(0.0, right_limit);
            speed.left += speed.right;
            speed.right = 0.0;
        }
        frame.left = anchor - frame.right - frame.clipboard;
    } else {
        let anchor = frame.left + frame.clipboard;
        if frame.clipboard < 0.0 || frame.clipboard > clipboard_width {
            frame.clipboard = frame.clipboard.clamp(0.0, clipboard_width);
            speed.left += speed.clipboard;
            speed.clipboard = 0.0;
        }
        frame.left = anchor - frame.clipboard;
        if frame.right < 0.0 || frame.right > right_limit {
            frame.right = frame.right.clamp(0.0, right_limit);
            speed.right = 0.0;
        }
    }
    let finished = frame.settled(target, speed);
    if finished {
        (target, PanelFrame::default(), true)
    } else {
        (frame, speed, false)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn advance_motion_sample(
    app: &AppHandle,
    window: &Window,
    start: PanelFrame,
    target: PanelFrame,
    raw_frame: PanelFrame,
    raw_speed: PanelFrame,
    revision: u64,
    start_ns_y: f64,
    target_ns_y: f64,
    elapsed: f64,
    height: f64,
    left_detail: bool,
) -> Result<bool, String> {
    let (frame, layout, finished) = {
        let state = app.state::<AppState>();
        let mut windows = nami::lock_or_recover(&state.windows);
        if windows.motion_revision != revision {
            return Ok(false);
        }
        let (frame, speed, finished) = clamp_spring_frame(
            raw_frame,
            raw_speed,
            start,
            target,
            left_detail,
            windows.clipboard_width,
        );
        windows.clipboard_extent = frame.clipboard;
        windows.right_extent = frame.right;
        windows.motion_velocity = speed;
        (
            frame,
            PanelLayoutSnapshot::from_window_state(&windows),
            finished,
        )
    };
    let ns_y = if finished {
        target_ns_y
    } else {
        smoothstep_y(start_ns_y, target_ns_y, elapsed)
    };
    apply_panel_frame_ns_y(app, window, layout, frame, ns_y, height, finished, true)
}

#[allow(clippy::too_many_arguments)]
fn advance_motion(
    app: &AppHandle,
    window: &Window,
    start: PanelFrame,
    target: PanelFrame,
    velocity: PanelFrame,
    revision: u64,
    start_ns_y: f64,
    target_ns_y: f64,
    height: f64,
    left_detail: bool,
    elapsed: f64,
) -> Result<bool, String> {
    let (raw_frame, raw_speed) = start.spring_for_side(target, velocity, elapsed, left_detail);
    advance_motion_sample(
        app,
        window,
        start,
        target,
        raw_frame,
        raw_speed,
        revision,
        start_ns_y,
        target_ns_y,
        elapsed,
        height,
        left_detail,
    )
}

pub(super) fn layout_clipboard(app: &AppHandle, animated: bool) -> Result<(), String> {
    layout_clipboard_with_visibility(app, animated, true)
}

pub(super) fn layout_standalone_translation(app: &AppHandle) -> Result<(), String> {
    layout_standalone_translation_with_visibility(app, true)
}

pub(super) fn clipboard_left_detail_shift(state: &WindowState) -> f64 {
    if state.clipboard_detail_side == ClipboardDetailSide::Left && state.right_extent > 0.5 {
        state.right_extent
    } else {
        0.0
    }
}

pub(super) fn maybe_reclaim_when_all_hidden(app: &AppHandle) {
    let any_visible = nami::lock_or_recover(&app.state::<AppState>().windows).any_visible();
    if !any_visible {
        platform::clear_url_cache();
        // Keep HTTP TLS pools warm across quick back-to-back translations; Stage 1
        // warm idle reclaim (10s) clears idle translation clients automatically.
        schedule_idle_memory_reclaim(app);
        platform::release_allocator_memory();
    }
}

struct PlacementContext {
    mode: Option<nami::model::WindowPositionMode>,
    anchor: Option<nami::model::PlacementAnchor>,
    saved_origin: Option<nami::model::ScreenPoint>,
    saved_visible_frame: Option<ScreenRect>,
    fallback_visible_frame: Option<ScreenRect>,
    screen_visible: Option<ScreenRect>,
}

fn resolve_placement_context(
    app_state: &AppState,
    kind: nami::model::WindowKind,
    needs_reposition: bool,
    native_visible_frame: Option<ScreenRect>,
) -> PlacementContext {
    let (mode, anchor, saved_origin, saved_visible_frame) = if needs_reposition {
        let mode = app_state.window_position_mode_for(kind);
        let pending_anchor =
            nami::lock_or_recover(&app_state.pending_window_anchor).take(kind, mode);
        if mode == nami::model::WindowPositionMode::LastPosition {
            let saved = nami::lock_or_recover(&app_state.window_position_memory).origin(kind);
            let saved_screen = saved.and_then(platform::visible_frame_for_point);
            (Some(mode), None, saved, saved_screen)
        } else {
            let anchor = pending_anchor.or_else(|| platform::capture_window_anchor(mode));
            (Some(mode), anchor, None, None)
        }
    } else {
        (None, None, None, None)
    };
    let fallback_visible_frame = native_visible_frame.or_else(|| {
        needs_reposition
            .then(|| platform::capture_window_anchor(nami::model::WindowPositionMode::Center))
            .flatten()
            .map(|anchor| anchor.visible_frame)
    });
    let screen_visible = anchor
        .map(|anchor| anchor.visible_frame)
        .or(saved_visible_frame)
        .or(fallback_visible_frame);
    PlacementContext {
        mode,
        anchor,
        saved_origin,
        saved_visible_frame,
        fallback_visible_frame,
        screen_visible,
    }
}

pub(super) fn layout_standalone_translation_with_visibility(
    app: &AppHandle,
    sync_webview: bool,
) -> Result<(), String> {
    let Some(window) = app.get_window("translation") else {
        return emit_state_with_visibility(app, false, sync_webview);
    };
    let app_state = app.state::<AppState>();
    let visible = window.is_visible().map_err(|_| "window_geometry")?;
    let current_ns = native_window_frame(&window).ok();
    let should_show = nami::lock_or_recover(&app_state.windows).standalone_translation_visible;
    if !should_show {
        if visible {
            if let Some(frame) = current_ns {
                nami::lock_or_recover(&app_state.window_position_memory).record_origin(
                    nami::model::WindowKind::Translation,
                    nami::model::ScreenPoint {
                        x: frame.origin.x,
                        y: frame.origin.y,
                    },
                );
            }
            reset_host_webviews_hover(app, "translation");
            window.hide().map_err(|_| "window_hide")?;
        }
        schedule_translation_idle_destroy(app);
        maybe_reclaim_when_all_hidden(app);
        return emit_state_with_visibility(app, false, true);
    }
    let _ = cancel_translation_idle_destroy(app);
    let native_visible_frame = window_visible_screen_rect(&window);
    let needs_reposition = !visible;
    let placement = resolve_placement_context(
        &app_state,
        nami::model::WindowKind::Translation,
        needs_reposition,
        native_visible_frame,
    );
    let (target_width, mut target_height, min_height) = {
        let mut windows = nami::lock_or_recover(&app_state.windows);
        if let Some(vf) = placement.screen_visible {
            windows.clamp_standalone_translation_to_available(vf.width);
        }
        (
            windows.translation_width.round(),
            windows.translation_target_height().round(),
            windows.translation_min_height(),
        )
    };
    let mut target_x = current_ns.map(|f| f.origin.x).unwrap_or(0.0);
    let mut target_y = current_ns.map(|f| f.origin.y).unwrap_or(0.0);
    if let Some(mode) = placement.mode {
        let refined_saved_frame = placement
            .saved_origin
            .and_then(|saved| {
                platform::visible_frame_for_point(nami::model::ScreenPoint {
                    x: saved.x + target_width / 2.0,
                    y: saved.y + target_height / 2.0,
                })
            })
            .or(placement.saved_visible_frame);
        let active_visible_frame = placement
            .anchor
            .map(|anchor| anchor.visible_frame)
            .or(refined_saved_frame)
            .or(placement.fallback_visible_frame);
        if let Some(vf) = active_visible_frame {
            target_height = target_height
                .min(vf.height)
                .max(min_height.min(vf.height))
                .round();
        }
        if let Some(origin) = nami::model::resolve_window_origin(
            mode,
            target_width,
            target_height,
            placement.anchor,
            placement.saved_origin,
            refined_saved_frame,
            placement.fallback_visible_frame,
        ) {
            target_x = origin.x;
            target_y = origin.y;
        }
    } else if let Some(vf) = placement.screen_visible {
        target_height = target_height
            .min(vf.height)
            .max(min_height.min(vf.height))
            .round();
        if let Some(origin) = nami::model::clamp_window_origin(
            nami::model::ScreenPoint {
                x: target_x,
                y: target_y,
            },
            target_width,
            target_height,
            vf,
        ) {
            target_x = origin.x;
            target_y = origin.y;
        }
    }
    target_x = target_x.round();
    target_y = target_y.round();
    if needs_reposition {
        nami::lock_or_recover(&app_state.window_position_memory).record_origin(
            nami::model::WindowKind::Translation,
            nami::model::ScreenPoint {
                x: target_x,
                y: target_y,
            },
        );
    }
    update_standalone_translation_size_limits(app, &window)?;
    sync_standalone_translation_level(app, &window)?;
    let native = window
        .ns_window()
        .map_err(|_| "window_geometry")?
        .cast::<AnyObject>();
    unsafe {
        let rect = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(target_x, target_y),
            objc2_foundation::NSSize::new(target_width, target_height),
        );
        let current: objc2_foundation::NSRect = objc2::msg_send![native, frame];
        if current != rect {
            // Never synchronously display inside tao UserEvent callbacks (see `set_native_frame`).
            let _: () = objc2::msg_send![native, setFrame: rect, display: false];
        }
    }
    if let Ok(stage) = standalone_translation_stage(&window) {
        stage.finish_layout();
        stage.invalidate_resize_cursors();
    }
    invalidate_shadow(&window);
    emit_state_with_visibility(app, false, sync_webview)
}

fn resume_deferred_detail_reveal(app: &AppHandle, revision: u64) -> Result<(), String> {
    let should_start = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        crate::windows_common::can_resume_deferred_detail_reveal(
            &windows,
            revision,
            windows.motion_anchor.is_some(),
        )
    };
    if should_start {
        layout_clipboard_core(app, true, true, false)?;
    }
    Ok(())
}

pub fn mark_clipboard_detail_ready(app: &AppHandle, revision: u64) -> Result<(), String> {
    let state = app.state::<AppState>();
    state
        .clipboard_detail_ready_seen
        .store(true, Ordering::SeqCst);
    if !crate::windows_common::consume_pending_detail_reveal(
        &state.clipboard_detail_pending_reveal_rev,
        revision,
    ) {
        return Ok(());
    }
    if objc2::MainThreadMarker::new().is_some() {
        return resume_deferred_detail_reveal(app, revision);
    }
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = resume_deferred_detail_reveal(&handle, revision);
    })
    .map_err(|_| "window_geometry".to_owned())
}

pub(super) fn layout_clipboard_with_visibility(
    app: &AppHandle,
    animated: bool,
    sync_webviews: bool,
) -> Result<(), String> {
    layout_clipboard_core(app, animated, sync_webviews, true)
}

fn layout_clipboard_core(
    app: &AppHandle,
    animated: bool,
    sync_webviews: bool,
    allow_defer_detail_reveal: bool,
) -> Result<(), String> {
    let Some(window) = app.get_window("clipboard") else {
        return emit_state_with_visibility(app, sync_webviews, false);
    };
    if let Ok(stage) = clipboard_stage(&window) {
        stage.stop_motion();
    }
    let scale = window.scale_factor().map_err(|_| "window_geometry")?;
    let position = window
        .outer_position()
        .map_err(|_| "window_geometry")?
        .to_logical::<f64>(scale);
    let size = window_content_size(&window)?;
    let monitor_work = window
        .current_monitor()
        .map_err(|_| "window_geometry")?
        .map(|monitor| {
            let work = monitor.work_area();
            (
                work.position.to_logical::<f64>(scale),
                work.size.to_logical::<f64>(scale),
            )
        });
    let native_visible_frame = window_visible_screen_rect(&window);
    let visible = window.is_visible().map_err(|_| "window_geometry")?;
    let current_ns_before = native_window_frame(&window).ok();
    let app_state = app.state::<AppState>();
    let should_show = nami::lock_or_recover(&app_state.windows).clipboard_visible;
    let needs_reposition = should_show && !visible;
    let placement = resolve_placement_context(
        &app_state,
        nami::model::WindowKind::Clipboard,
        needs_reposition,
        native_visible_frame,
    );
    let screen_visible = placement.screen_visible;
    let had_detail_webview = app.get_webview("clipboard-detail").is_some();
    let (
        start,
        velocity,
        mut target,
        target_height,
        min_height,
        revision,
        left_detail,
        detail_opening_from_closed,
        has_detail_content,
    ) = {
        let mut state = nami::lock_or_recover(&app_state.windows);
        state.motion_revision += 1;
        if !state.clipboard_visible {
            app_state.cancel_clipboard_pending_show();
            app_state.cancel_clipboard_detail_pending_reveal();
            let prev_origin = if visible {
                current_ns_before.map(|frame| {
                    let left_shift = clipboard_left_detail_shift(&state);
                    nami::model::ScreenPoint {
                        x: frame.origin.x + left_shift,
                        y: frame.origin.y,
                    }
                })
            } else {
                None
            };
            // If the clipboard window was hidden while detail was open on the left, park the
            // hidden NSWindow back at the list's origin so reopening in LastPosition mode keeps
            // the list exactly where the user left it.
            let restore_left_park = state.clipboard_detail_side == ClipboardDetailSide::Left
                && state.right_extent > 0.5;
            let park_shift = state.right_extent;
            let park_width = state.clipboard_width;
            state.motion_anchor = None;
            state.motion_velocity = PanelFrame::default();
            if restore_left_park {
                state.right_extent = 0.0;
                state.clipboard_extent = park_width;
            }
            drop(state);
            if let Some(origin) = prev_origin {
                nami::lock_or_recover(&app_state.window_position_memory)
                    .record_origin(nami::model::WindowKind::Clipboard, origin);
            }
            if visible {
                reset_host_webviews_hover(app, "clipboard");
                window.hide().map_err(|_| "window_hide")?;
            }
            if restore_left_park {
                if let (Ok(mut frame), Ok(native)) =
                    (native_window_frame(&window), window.ns_window())
                {
                    frame.origin.x += park_shift;
                    frame.size.width = park_width;
                    unsafe {
                        let _: () = objc2::msg_send![
                            native.cast::<AnyObject>(),
                            setFrame: frame,
                            display: false
                        ];
                    }
                }
            }
            schedule_detail_idle_destroy(app);
            maybe_reclaim_when_all_hidden(app);
            return emit_state_with_visibility(app, true, false);
        }
        let wants_detail = state.clipboard_visible && state.clipboard_detail_visible;
        drop(state);
        if wants_detail {
            let _ = cancel_detail_idle_destroy(app);
            ensure_clipboard_detail_webview(app, &window)?;
        } else {
            app_state.cancel_clipboard_detail_pending_reveal();
            schedule_detail_idle_destroy(app);
        }
        let mut state = nami::lock_or_recover(&app_state.windows);
        let clamp_width = screen_visible
            .map(|vf| vf.width)
            .or_else(|| monitor_work.map(|(_, available)| available.width));
        if let Some(max_width) = clamp_width {
            state.clamp_clipboard_detail_to_available(max_width);
        }
        let origin_x = native_window_frame(&window)?.origin.x;
        let detail_opening_from_closed = state.clipboard_visible
            && state.clipboard_detail_visible
            && state.right_extent <= 0.5
            && state.motion_anchor.is_none();
        let has_detail_content =
            state.clipboard_detail_id.is_some() || state.clipboard_detail_translate;
        if detail_opening_from_closed {
            if let Some(vf) = screen_visible {
                state.clipboard_detail_side = compute_clipboard_detail_side(
                    origin_x,
                    state.clipboard_width,
                    state.clipboard_detail_width,
                    vf,
                );
            }
        }
        let left_detail = state.clipboard_detail_side == ClipboardDetailSide::Left;
        let target_clipboard = state.clipboard_width;
        let target_right = state.right_target_width();
        let mode_switched = !visible || (state.clipboard_extent > 0.0) != state.clipboard_visible;
        let start = PanelFrame {
            left: origin_x,
            clipboard: state.clipboard_extent,
            right: state.right_extent,
        };
        let target = if left_detail {
            let anchor = if state.clipboard_extent <= 0.5 {
                let next = origin_x + target_clipboard;
                state.motion_anchor = Some(next);
                next
            } else {
                let initial_anchor = origin_x + state.right_extent + state.clipboard_extent;
                *state.motion_anchor.get_or_insert(initial_anchor)
            };
            PanelFrame {
                left: anchor - target_right - target_clipboard,
                clipboard: target_clipboard,
                right: target_right,
            }
        } else {
            let anchor = if mode_switched {
                let next = origin_x + target_clipboard;
                state.motion_anchor = Some(next);
                next
            } else {
                let initial_anchor = origin_x + state.clipboard_extent;
                *state.motion_anchor.get_or_insert(initial_anchor)
            };
            PanelFrame {
                left: anchor - target_clipboard,
                clipboard: target_clipboard,
                right: target_right,
            }
        };
        (
            start,
            state.motion_velocity,
            target,
            state.clipboard_target_height(),
            state.clipboard_min_height(),
            state.motion_revision,
            left_detail,
            detail_opening_from_closed,
            has_detail_content,
        )
    };
    let mut top = position.y;
    let mut height = target_height;
    let mut ns_y_override: Option<f64> = None;
    if let Some(mode) = placement.mode {
        let target_width = target.clipboard + target.right;
        let refined_saved_frame = placement
            .saved_origin
            .and_then(|saved| {
                platform::visible_frame_for_point(nami::model::ScreenPoint {
                    x: saved.x + target_width / 2.0,
                    y: saved.y + height / 2.0,
                })
            })
            .or(placement.saved_visible_frame);
        let active_visible_frame = placement
            .anchor
            .map(|anchor| anchor.visible_frame)
            .or(refined_saved_frame)
            .or(placement.fallback_visible_frame);
        if let Some(vf) = active_visible_frame {
            height = height.min(vf.height);
        }
        if let Some(origin) = nami::model::resolve_window_origin(
            mode,
            target_width,
            height,
            placement.anchor,
            placement.saved_origin,
            refined_saved_frame,
            placement.fallback_visible_frame,
        ) {
            target.left = origin.x;
            ns_y_override = Some(origin.y);
        }
    }
    let current_ns = native_window_frame(&window)?;
    let start_ns_y = current_ns.origin.y.round();
    let ns_y = if let Some(ns_y) = ns_y_override {
        ns_y
    } else {
        if let Some(vf) = screen_visible {
            target.left = target.left.clamp(
                vf.x,
                (vf.x + vf.width - target.clipboard - target.right).max(vf.x),
            );
        } else if let Some((origin, available)) = monitor_work {
            target.left = target.left.clamp(
                origin.x,
                (origin.x + available.width - target.clipboard - target.right).max(origin.x),
            );
        }
        if let Some((origin, available)) = monitor_work {
            height = height.min(available.height);
            top = top.clamp(
                origin.y,
                (origin.y + available.height - height).max(origin.y),
            );
        }
        current_ns.origin.y + current_ns.size.height - height + position.y - top
    };
    target.left = target.left.round();
    let target_ns_y = ns_y.round();
    if needs_reposition {
        let list_left = if left_detail {
            target.left + target.right
        } else {
            target.left
        };
        nami::lock_or_recover(&app_state.window_position_memory).record_origin(
            nami::model::WindowKind::Clipboard,
            nami::model::ScreenPoint {
                x: list_left,
                y: target_ns_y,
            },
        );
    }
    {
        let state = app.state::<AppState>();
        let mut windows = nami::lock_or_recover(&state.windows);
        if windows.motion_revision == revision {
            windows.motion_anchor = Some(if left_detail {
                target.left + target.right + target.clipboard
            } else {
                target.left + target.clipboard
            });
        }
    }
    window
        .set_min_size(Some(LogicalSize::new(1.0, min_height.min(height))))
        .map_err(|_| "window_geometry")?;
    window
        .set_max_size::<LogicalSize<f64>>(None)
        .map_err(|_| "window_geometry")?;
    sync_clipboard_level(app, &window)?;
    if !animated
        || !visible
        || needs_reposition
        || platform::reduce_motion()
        || (size.height - height).abs() >= 0.5
        || ((start.clipboard - target.clipboard).abs() < 0.5
            && (start.right - target.right).abs() < 0.5
            && (start.left - target.left).abs() < 0.5)
    {
        app_state.cancel_clipboard_detail_pending_reveal();
        set_panel_frame_ns_y_with_visibility(
            app,
            &window,
            revision,
            (target, PanelFrame::default()),
            target_ns_y,
            height,
            true,
            sync_webviews,
        )?;
        return Ok(());
    }
    if allow_defer_detail_reveal
        && detail_opening_from_closed
        && has_detail_content
        && (start.right - target.right).abs() >= 0.5
    {
        let reveal_rev = {
            let mut windows = nami::lock_or_recover(&app_state.windows);
            windows.motion_anchor = None;
            windows.motion_velocity = PanelFrame::default();
            windows.right_extent = 0.0;
            let next_rev =
                crate::windows_common::next_detail_reveal_revision(windows.detail_reveal_revision);
            windows.detail_reveal_revision = next_rev;
            next_rev
        };
        let fallback_ms = crate::windows_common::detail_ready_fallback_ms(
            had_detail_webview && app_state.clipboard_detail_ready_seen.load(Ordering::SeqCst),
        );
        app_state
            .clipboard_detail_pending_reveal_rev
            .store(reveal_rev, Ordering::SeqCst);
        // Position the full-width detail WKWebView immediately outside the clipped window edge
        // and unhide it offscreen so WebKit finishes layout & first paint before frame 0 opens.
        sync_clipboard_views(app, &window)?;
        emit_state_with_visibility(app, true, false)?;
        crate::windows_common::spawn_deferred_detail_reveal_fallback(
            app,
            reveal_rev,
            fallback_ms,
            |main_app, rev| {
                let _ = resume_deferred_detail_reveal(main_app, rev);
            },
        );
        return Ok(());
    }
    app_state.cancel_clipboard_detail_pending_reveal();
    let refresh_rate = unsafe {
        let native = window
            .ns_window()
            .map_err(|_| "window_geometry")?
            .cast::<AnyObject>();
        let screen: *mut AnyObject = objc2::msg_send![native, screen];
        if screen.is_null() {
            60.0
        } else {
            let fps: isize = objc2::msg_send![screen, maximumFramesPerSecond];
            if fps > 0 {
                (fps as f64).clamp(30.0, 240.0)
            } else {
                60.0
            }
        }
    };
    let period = std::time::Duration::from_secs_f64(1.0 / refresh_rate.min(SPRING_MAX_FPS));
    let now = std::time::Instant::now();
    let detail_only =
        start.clipboard == target.clipboard && (start.right - target.right).abs() >= 0.5;
    let (began, next_tick, initial_last_step) = if detail_only {
        // Present the first detail frame before publishing selection and window changes.
        if !advance_motion(
            app,
            &window,
            start,
            target,
            velocity,
            revision,
            start_ns_y,
            target_ns_y,
            height,
            left_detail,
            period.as_secs_f64(),
        )? {
            return Ok(());
        }
        (now - period, now + period, Some(period.as_secs_f64()))
    } else {
        (now, now, None)
    };
    let started_display_link = if let (Some(marker), Ok(stage), Ok(native)) = (
        objc2::MainThreadMarker::new(),
        clipboard_stage(&window),
        window.ns_window(),
    ) {
        let native = native.cast::<AnyObject>();
        let supported: bool = unsafe {
            objc2::msg_send![native, respondsToSelector: objc2::sel!(displayLinkWithTarget:selector:)]
        };
        if supported {
            let driver = MotionDisplayLinkTarget::alloc(marker).set_ivars(MotionDriverState {
                app: app.clone(),
                window: window.clone(),
                start,
                target,
                velocity,
                revision,
                start_ns_y,
                target_ns_y,
                height,
                left_detail,
                began,
                last_step_elapsed: Cell::new(initial_last_step),
            });
            let driver: Retained<MotionDisplayLinkTarget> =
                unsafe { objc2::msg_send![super(driver), init] };
            let link: Option<Retained<AnyObject>> = unsafe {
                objc2::msg_send![native, displayLinkWithTarget: &*driver, selector: objc2::sel!(step:)]
            };
            if let Some(link) = link {
                unsafe {
                    if objc2::msg_send![&*link, respondsToSelector: objc2::sel!(setPreferredFrameRateRange:)]
                    {
                        let range = CAFrameRateRange {
                            minimum: 30.0,
                            maximum: SPRING_MAX_FPS as f32,
                            preferred: SPRING_MAX_FPS as f32,
                        };
                        let _: () = objc2::msg_send![&*link, setPreferredFrameRateRange: range];
                    }
                    let run_loop: *mut AnyObject =
                        objc2::msg_send![objc2::class!(NSRunLoop), mainRunLoop];
                    let _: () = objc2::msg_send![
                        &*link,
                        addToRunLoop: run_loop,
                        forMode: NSRunLoopCommonModes
                    ];
                }
                stage.set_motion_link(link);
                true
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };
    if !started_display_link {
        let owned = app.clone();
        tauri::async_runtime::spawn(async move {
            let app = owned;
            let mut ticks = tokio::time::interval_at(next_tick.into(), period);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                let owned_app = app.clone();
                let owned_window = window.clone();
                let (send, receive) = tokio::sync::oneshot::channel();
                if app
                    .run_on_main_thread(move || {
                        let _ = send.send(advance_motion(
                            &owned_app,
                            &owned_window,
                            start,
                            target,
                            velocity,
                            revision,
                            start_ns_y,
                            target_ns_y,
                            height,
                            left_detail,
                            began.elapsed().as_secs_f64(),
                        ));
                    })
                    .is_err()
                {
                    break;
                }
                match receive.await {
                    Ok(Ok(true)) => {}
                    Ok(Err(code)) => {
                        let _ = window.emit("layout_error", code);
                        break;
                    }
                    _ => break,
                }
            }
        });
    }
    emit_state(app)
}

fn sync_window_always_on_top(window: &Window, pinned: bool) -> Result<(), String> {
    if window.is_always_on_top().map_err(|_| "window_pin")? != pinned {
        window.set_always_on_top(pinned).map_err(|_| "window_pin")?;
    }
    Ok(())
}

pub(super) fn sync_clipboard_level(app: &AppHandle, window: &Window) -> Result<(), String> {
    let pinned = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        windows.clipboard_visible && windows.clipboard_pinned
    };
    sync_window_always_on_top(window, pinned)
}

pub(super) fn sync_standalone_translation_level(
    app: &AppHandle,
    window: &Window,
) -> Result<(), String> {
    let pinned = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        windows.standalone_translation_visible && windows.translation_pinned
    };
    sync_window_always_on_top(window, pinned)
}
