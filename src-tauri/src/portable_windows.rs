#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
use crate::model::PanelFrame;
use crate::{
    model::{
        compute_clipboard_detail_side, ClipboardDetailSide, ScreenRect, WindowState,
        CLIPBOARD_MAX_WIDTH, CLIPBOARD_MIN_HEIGHT, CLIPBOARD_MIN_WIDTH,
        STANDALONE_TRANSLATION_MIN_HEIGHT, STANDALONE_TRANSLATION_MIN_WIDTH,
    },
    platform, AppState,
};
use std::sync::atomic::Ordering;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
use std::sync::{
    atomic::{AtomicBool, AtomicU64},
    Mutex, OnceLock,
};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder,
    Window, WindowEvent,
};

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
static CLIPBOARD_MOTION_REV: AtomicU64 = AtomicU64::new(0);
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
static CLIPBOARD_ANIMATING: AtomicBool = AtomicBool::new(false);
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
static CLIPBOARD_MOTION_STATE: OnceLock<Mutex<Option<(PanelFrame, PanelFrame)>>> = OnceLock::new();

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn clipboard_motion_state() -> &'static Mutex<Option<(PanelFrame, PanelFrame)>> {
    CLIPBOARD_MOTION_STATE.get_or_init(|| Mutex::new(None))
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn cancel_clipboard_motion() {
    CLIPBOARD_MOTION_REV.fetch_add(1, Ordering::SeqCst);
    CLIPBOARD_ANIMATING.store(false, Ordering::SeqCst);
    *nami::lock_or_recover(clipboard_motion_state()) = None;
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
pub fn install_windows_startup(app: &AppHandle) {
    let reopen_app = app.clone();
    platform::set_reopen_observer(move || {
        let main_app = reopen_app.clone();
        let _ = reopen_app.run_on_main_thread(move || {
            if let Err(code) = show(&main_app, "clipboard") {
                eprintln!("Nami reopen clipboard: {code}");
            }
        });
    });
    let start_hidden = std::env::args().any(|arg| arg == "--background");
    if !start_hidden {
        let startup_app = app.clone();
        tauri::async_runtime::spawn(async move {
            let main_app = startup_app.clone();
            let _ = startup_app.run_on_main_thread(move || {
                if let Err(code) = show(&main_app, "clipboard") {
                    eprintln!("Nami startup show clipboard: {code}");
                }
            });
        });
    }
}

#[allow(dead_code)]
pub fn prewarm_records(app: &AppHandle) -> Result<(), String> {
    create(app, "clipboard")?;
    create(app, "translation")?;
    Ok(())
}

pub fn ensure_translation_window(app: &AppHandle) -> Result<bool, String> {
    crate::translation::warm_runtime_capabilities();
    create(app, "translation")?;
    Ok(true)
}

pub(crate) use crate::windows_common::settings_title;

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

pub fn sync_settings_background(app: &AppHandle) {
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        let mode = *nami::lock_or_recover(&app.state::<AppState>().appearance);
        for label in ["clipboard", "translation"] {
            if let Some(window) = app.get_window(label) {
                platform::apply_floating_window_chrome(&window, mode);
            }
        }
        if let Some(window) = app.get_window("settings") {
            platform::apply_settings_window_chrome(&window, mode);
        }
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = app;
}

pub fn sync_theme(_app: &AppHandle) {}

pub fn sync_window_opacity(_app: &AppHandle) {}

use crate::windows_common::settings_initial_height_for_page;

fn any_nami_window_focused(app: &AppHandle) -> bool {
    ["clipboard", "translation", "settings"]
        .into_iter()
        .filter_map(|label| app.get_window(label))
        .any(|window| window.is_focused().ok() == Some(true))
}

pub fn blur_unpinned_windows(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.clipboard_dragging.load(Ordering::SeqCst)
        || state.selection_copy_busy.load(Ordering::SeqCst)
    {
        return Ok(());
    }
    let (left_standalone, left_clipboard) = {
        let mut regions = nami::lock_or_recover(&state.windows);
        let was_standalone = regions.standalone_translation_visible;
        let was_clipboard = regions.clipboard_visible;
        regions.blur();
        (
            was_standalone && !regions.standalone_translation_visible,
            was_clipboard && !regions.clipboard_visible,
        )
    };
    if left_standalone {
        state.standalone_translation.clear();
        crate::selection::clear_screenshot_session(app);
        layout_standalone_translation(app)?;
    }
    if left_clipboard {
        layout_clipboard(app, true)?;
    }
    Ok(())
}

fn create(app: &AppHandle, label: &str) -> Result<Window, String> {
    if let Some(window) = app.get_window(label) {
        return Ok(window);
    }
    let (width, height, min_w, min_h) = match label {
        "clipboard" => {
            let state = app.state::<AppState>();
            let windows = nami::lock_or_recover(&state.windows);
            (
                windows.clipboard_width,
                windows.clipboard_target_height(),
                CLIPBOARD_MIN_WIDTH,
                CLIPBOARD_MIN_HEIGHT,
            )
        }
        "translation" => {
            let state = app.state::<AppState>();
            let windows = nami::lock_or_recover(&state.windows);
            (
                windows.translation_width,
                windows.translation_target_height(),
                STANDALONE_TRANSLATION_MIN_WIDTH,
                STANDALONE_TRANSLATION_MIN_HEIGHT,
            )
        }
        "settings" => {
            let initial_settings_page =
                nami::lock_or_recover(&app.state::<AppState>().pending_settings_page).clone();
            let desired_height = settings_initial_height_for_page(initial_settings_page.as_deref());
            let visible = app
                .primary_monitor()
                .ok()
                .flatten()
                .map(|m| m.work_area().size.to_logical::<f64>(m.scale_factor()));
            let width = match visible.map(|s| s.width) {
                Some(w) if w.is_finite() && w > 0.0 => (w - 40.0).clamp(540.0, 580.0).floor(),
                _ => 580.0,
            };
            let max_h = match visible.map(|s| s.height) {
                Some(h) if h.is_finite() && h > 0.0 => (h - 40.0).max(460.0).floor(),
                _ => 840.0,
            };
            let height = desired_height.ceil().clamp(460.0, max_h);
            (width, height, 540.0, 460.0)
        }
        _ => return Err("invalid_argument".into()),
    };
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    let frameless_floating = label != "settings";
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let frameless_floating = false;

    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .on_navigation(crate::is_allowed_app_navigation)
        .title(if label == "settings" {
            settings_title(app)
        } else {
            "Nami"
        })
        .inner_size(width, height)
        .min_inner_size(min_w, min_h)
        .decorations(!frameless_floating)
        .transparent(frameless_floating)
        .shadow(true)
        .skip_taskbar(frameless_floating)
        .visible(false)
        .focused(false)
        .center();
    let builder = if label == "settings" {
        builder.resizable(false).maximizable(false)
    } else {
        builder
    };
    let window = builder.build().map_err(|_| "window_create")?;
    let window = window.as_ref().window();
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        let mode = *nami::lock_or_recover(&app.state::<AppState>().appearance);
        if frameless_floating {
            platform::apply_floating_window_chrome(&window, mode);
        } else {
            platform::apply_settings_window_chrome(&window, mode);
        }
    }
    if label == "settings" {
        app.state::<AppState>()
            .settings_ready
            .store(false, Ordering::SeqCst);
    } else if label == "clipboard" {
        app.state::<AppState>().reset_clipboard_presentation();
    }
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
                state.reset_settings_presentation();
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
            WindowEvent::Resized(size) if label == "clipboard" => {
                #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
                if CLIPBOARD_ANIMATING.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(window) = handle.get_window("clipboard") {
                    let scale = window.scale_factor().unwrap_or(1.0);
                    let logical = size.to_logical::<f64>(scale);
                    let state = handle.state::<AppState>();
                    let (saved_w, saved_detail, saved_h) = {
                        let mut windows = nami::lock_or_recover(&state.windows);
                        windows.resize_clipboard_width(logical.width);
                        windows.resize_clipboard_height(logical.height);
                        (
                            windows.clipboard_width,
                            windows
                                .right_visible()
                                .then_some(windows.clipboard_detail_width),
                            windows.clipboard_target_height(),
                        )
                    };
                    platform::save_history_width(saved_w);
                    if let Some(detail_w) = saved_detail {
                        platform::save_clipboard_detail_width(detail_w);
                    }
                    platform::save_clipboard_height(saved_h);
                    emit_state(&handle)
                } else {
                    Ok(())
                }
            }
            WindowEvent::Resized(size) if label == "translation" => {
                if let Some(window) = handle.get_window("translation") {
                    let scale = window.scale_factor().unwrap_or(1.0);
                    let logical = size.to_logical::<f64>(scale);
                    let state = handle.state::<AppState>();
                    let saved = {
                        let mut windows = nami::lock_or_recover(&state.windows);
                        if windows.standalone_translation_visible {
                            windows.resize_translation_size(logical.width, logical.height);
                            Some((
                                windows.translation_width,
                                windows.translation_target_height(),
                            ))
                        } else {
                            None
                        }
                    };
                    if let Some((w, h)) = saved {
                        platform::save_translation_width(w);
                        platform::save_translation_height(h);
                    }
                    emit_state(&handle)
                } else {
                    Ok(())
                }
            }
            WindowEvent::Focused(false) if label == "clipboard" || label == "translation" => {
                let blur_app = handle.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                    let check_app = blur_app.clone();
                    let _ = blur_app.run_on_main_thread(move || {
                        if !any_nami_window_focused(&check_app) {
                            let _ = blur_unpinned_windows(&check_app);
                        }
                    });
                });
                Ok(())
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
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("window_state", &state)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

fn visible_clipboard_width(state: &WindowState) -> f64 {
    if state.clipboard_visible {
        state.clipboard_width + state.right_target_width()
    } else {
        0.0
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
#[allow(clippy::too_many_arguments)]
fn start_windows_clipboard_spring(
    app: &AppHandle,
    window: &Window,
    start_frame: PanelFrame,
    start_velocity: PanelFrame,
    target_frame: PanelFrame,
    left_detail: bool,
    closing: bool,
    origin_y_phys: i32,
    height_logical: f64,
    extra_w_phys: i32,
    extra_h_phys: i32,
    scale: f64,
    final_min_width: f64,
    final_min_height: f64,
    final_max_width: Option<f64>,
) -> Result<(), String> {
    window
        .set_min_size(Some(LogicalSize::new(
            CLIPBOARD_MIN_WIDTH,
            final_min_height,
        )))
        .map_err(|_| "window_geometry")?;
    window
        .set_max_size::<LogicalSize<f64>>(None)
        .map_err(|_| "window_geometry")?;

    let rev = CLIPBOARD_MOTION_REV.fetch_add(1, Ordering::SeqCst) + 1;
    CLIPBOARD_ANIMATING.store(true, Ordering::SeqCst);
    *nami::lock_or_recover(clipboard_motion_state()) = Some((start_frame, start_velocity));

    let app_handle = app.clone();
    std::thread::Builder::new()
        .name("nami-clipboard-spring".into())
        .spawn(move || {
            let began = std::time::Instant::now();
            loop {
                platform::wait_vsync_frame();
                if CLIPBOARD_MOTION_REV.load(Ordering::SeqCst) != rev {
                    return;
                }
                let elapsed = began.elapsed().as_secs_f64();
                let (sample, speed) =
                    start_frame.spring_for_side(target_frame, start_velocity, elapsed, left_detail);
                let settled = sample.settled(target_frame, speed) || elapsed >= 0.45;
                let frame = if settled { target_frame } else { sample };
                *nami::lock_or_recover(clipboard_motion_state()) =
                    if settled { None } else { Some((frame, speed)) };

                let phys_x = (frame.left * scale).round() as i32;
                let phys_w =
                    ((frame.clipboard + frame.right) * scale).round() as i32 + extra_w_phys;
                let phys_h = (height_logical * scale).round() as i32 + extra_h_phys;

                let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel::<()>(1);
                let main_app = app_handle.clone();
                if app_handle
                    .run_on_main_thread(move || {
                        if CLIPBOARD_MOTION_REV.load(Ordering::SeqCst) == rev {
                            if let Some(win) = main_app.get_window("clipboard") {
                                platform::set_window_frame_atomic(
                                    &win,
                                    phys_x,
                                    origin_y_phys,
                                    phys_w,
                                    phys_h,
                                );
                                if settled {
                                    let _ = win.set_min_size(Some(LogicalSize::new(
                                        final_min_width,
                                        final_min_height,
                                    )));
                                    let _ = win.set_max_size(
                                        final_max_width
                                            .map(|max_w| LogicalSize::new(max_w, 100_000.0)),
                                    );
                                }
                            }
                            if settled {
                                CLIPBOARD_ANIMATING.store(false, Ordering::SeqCst);
                                if closing {
                                    let state = main_app.state::<AppState>();
                                    nami::lock_or_recover(&state.windows).right_extent = 0.0;
                                    let _ = emit_state(&main_app);
                                }
                            }
                        }
                        let _ = ack_tx.send(());
                    })
                    .is_err()
                {
                    if CLIPBOARD_MOTION_REV.load(Ordering::SeqCst) == rev {
                        CLIPBOARD_ANIMATING.store(false, Ordering::SeqCst);
                        *nami::lock_or_recover(clipboard_motion_state()) = None;
                    }
                    return;
                }
                let _ = ack_rx.recv_timeout(std::time::Duration::from_millis(120));
                if settled {
                    return;
                }
            }
        })
        .map_err(|_| "window_geometry".to_owned())?;
    Ok(())
}

fn layout_clipboard(app: &AppHandle, anchor_right: bool) -> Result<(), String> {
    let Some(window) = app.get_window("clipboard") else {
        return emit_state(app);
    };
    let scale = window.scale_factor().map_err(|_| "window_geometry")?;
    let outer_pos_phys = window.outer_position().ok();
    let position = outer_pos_phys.map(|pos| pos.to_logical::<f64>(scale));
    let inner_size_phys = window.inner_size().map_err(|_| "window_geometry")?;
    let outer_size_phys = window.outer_size().unwrap_or(inner_size_phys);
    let size = inner_size_phys.to_logical::<f64>(scale);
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
    let was_visible = window.is_visible().ok() == Some(true);
    let (state, anchor_right, prev_right_extent, left_detail) = {
        let state = app.state::<AppState>();
        let mut state = nami::lock_or_recover(&state.windows);
        let prev_right_extent = state.right_extent;
        if let Some(work) = work_rect {
            state.clamp_clipboard_detail_to_available(work.width);
            if let Some(pos) = position {
                if state.clipboard_visible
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
        let left_detail = state.clipboard_detail_side == ClipboardDetailSide::Left;
        let anchor_right = keep_right_anchor(&state, anchor_right)
            || (left_detail && ((state.right_extent > 0.0) != state.right_visible()));
        state.clipboard_extent = if state.clipboard_visible {
            state.clipboard_width
        } else {
            0.0
        };
        state.right_extent = state.right_target_width();
        if let (Some(pos), Some(work)) = (position, work_rect) {
            let next_width = visible_clipboard_width(&state);
            let list_left = if anchor_right {
                pos.x + size.width - next_width
            } else {
                pos.x
            };
            state.update_predicted_detail_side(list_left, work);
        }
        (state.clone(), anchor_right, prev_right_extent, left_detail)
    };
    if !state.clipboard_visible {
        #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
        cancel_clipboard_motion();
        if was_visible {
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            if let Some(pos_phys) = outer_pos_phys {
                let app_state = app.state::<AppState>();
                nami::lock_or_recover(&app_state.window_position_memory).record_origin(
                    nami::model::WindowKind::Clipboard,
                    nami::model::ScreenPoint {
                        x: f64::from(pos_phys.x),
                        y: f64::from(pos_phys.y),
                    },
                );
            }
            #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
            if let Some(pos) = position {
                let app_state = app.state::<AppState>();
                nami::lock_or_recover(&app_state.window_position_memory).record_origin(
                    nami::model::WindowKind::Clipboard,
                    nami::model::ScreenPoint { x: pos.x, y: pos.y },
                );
            }
            window.hide().map_err(|_| "window_hide")?;
        }
        return emit_state(app);
    }
    let width = visible_clipboard_width(&state);
    let height = state.clipboard_target_height();
    let min_height = state.clipboard_min_height();
    let right_visible = state.right_visible();
    let minimum = if right_visible {
        state.clipboard_width + state.right_min_width()
    } else {
        CLIPBOARD_MIN_WIDTH
    };

    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        let detail_toggled = (prev_right_extent > 0.5) != right_visible
            || CLIPBOARD_ANIMATING.load(Ordering::SeqCst);
        if was_visible && detail_toggled && (size.width - width).abs() > 0.5 {
            if let (Some(pos), Some(pos_phys)) = (position, outer_pos_phys) {
                let (start_frame, start_velocity) = nami::lock_or_recover(clipboard_motion_state())
                    .unwrap_or_else(|| {
                        (
                            PanelFrame {
                                left: pos.x,
                                clipboard: state.clipboard_width,
                                right: (size.width - state.clipboard_width).max(0.0),
                            },
                            PanelFrame::default(),
                        )
                    });
                let target_right = state.right_target_width();
                let mut target_left = if left_detail {
                    (start_frame.left + start_frame.right) - target_right
                } else {
                    start_frame.left
                };
                if let Some(work) = work_rect {
                    let max_left =
                        (work.x + work.width - (state.clipboard_width + target_right)).max(work.x);
                    target_left = target_left.clamp(work.x, max_left);
                }
                let target_frame = PanelFrame {
                    left: target_left,
                    clipboard: state.clipboard_width,
                    right: target_right,
                };
                let closing = !right_visible;
                if closing {
                    // Keep right pane mounted until the shrink animation settles.
                    let app_state = app.state::<AppState>();
                    nami::lock_or_recover(&app_state.windows).right_extent =
                        start_frame.right.max(1.0);
                }
                window
                    .set_always_on_top(state.clipboard_pinned)
                    .map_err(|_| "window_pin")?;
                emit_state(app)?;
                let extra_w = outer_size_phys.width as i32 - inner_size_phys.width as i32;
                let extra_h = outer_size_phys.height as i32 - inner_size_phys.height as i32;
                return start_windows_clipboard_spring(
                    app,
                    &window,
                    start_frame,
                    start_velocity,
                    target_frame,
                    left_detail,
                    closing,
                    pos_phys.y,
                    height,
                    extra_w,
                    extra_h,
                    scale,
                    minimum,
                    min_height,
                    (!right_visible).then_some(CLIPBOARD_MAX_WIDTH),
                );
            }
        }
        cancel_clipboard_motion();
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = (
        prev_right_extent,
        left_detail,
        outer_pos_phys,
        outer_size_phys,
    );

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
    window
        .set_always_on_top(state.clipboard_pinned)
        .map_err(|_| "window_pin")?;
    window.show().map_err(|_| "window_show")?;
    emit_state(app)
}

fn layout_standalone_translation(app: &AppHandle) -> Result<(), String> {
    let Some(window) = app.get_window("translation") else {
        return emit_state(app);
    };
    let scale = window.scale_factor().map_err(|_| "window_geometry")?;
    let outer_pos_phys = window.outer_position().ok();
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let position = outer_pos_phys.map(|pos| pos.to_logical::<f64>(scale));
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
    let state = {
        let state = app.state::<AppState>();
        let mut windows = nami::lock_or_recover(&state.windows);
        if let Some(work) = work_rect {
            windows.clamp_standalone_translation_to_available(work.width);
        }
        windows.clone()
    };
    if !state.standalone_translation_visible {
        if window.is_visible().ok() == Some(true) {
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            if let Some(pos_phys) = outer_pos_phys {
                let app_state = app.state::<AppState>();
                nami::lock_or_recover(&app_state.window_position_memory).record_origin(
                    nami::model::WindowKind::Translation,
                    nami::model::ScreenPoint {
                        x: f64::from(pos_phys.x),
                        y: f64::from(pos_phys.y),
                    },
                );
            }
            #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
            if let Some(pos) = position {
                let app_state = app.state::<AppState>();
                nami::lock_or_recover(&app_state.window_position_memory).record_origin(
                    nami::model::WindowKind::Translation,
                    nami::model::ScreenPoint { x: pos.x, y: pos.y },
                );
            }
            window.hide().map_err(|_| "window_hide")?;
        }
        return emit_state(app);
    }
    let width = state.translation_width;
    let height = state.translation_target_height();
    window
        .set_min_size(Some(LogicalSize::new(
            state.standalone_translation_min_width(),
            state.translation_min_height(),
        )))
        .map_err(|_| "window_geometry")?;
    window
        .set_max_size::<LogicalSize<f64>>(None)
        .map_err(|_| "window_geometry")?;
    if (size.width - width).abs() > 0.5 || (size.height - height).abs() > 0.5 {
        window
            .set_size(LogicalSize::new(width, height))
            .map_err(|_| "window_geometry")?;
    }
    window
        .set_always_on_top(state.translation_pinned)
        .map_err(|_| "window_pin")?;
    window.show().map_err(|_| "window_show")?;
    emit_state(app)
}

fn keep_right_anchor(state: &WindowState, requested: bool) -> bool {
    requested && ((state.right_extent > 0.0) == state.right_visible())
}

pub fn apply_clipboard(app: &AppHandle) -> Result<(), String> {
    layout_clipboard(app, true)
}

#[allow(dead_code)]
pub fn apply_translation(app: &AppHandle) -> Result<(), String> {
    layout_clipboard(app, true)?;
    layout_standalone_translation(app)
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
    layout_clipboard(app, false)
}

pub fn update_translation_level(app: &AppHandle) -> Result<(), String> {
    let state = nami::lock_or_recover(&app.state::<AppState>().windows).clone();
    if let Some(window) = app.get_window("clipboard") {
        window
            .set_always_on_top(state.clipboard_visible && state.clipboard_pinned)
            .map_err(|_| "window_pin")?;
    }
    if let Some(window) = app.get_window("translation") {
        window
            .set_always_on_top(state.standalone_translation_visible && state.translation_pinned)
            .map_err(|_| "window_pin")?;
    }
    emit_state(app)
}

pub fn pointer_inside_clipboard_list(_app: &AppHandle) -> bool {
    true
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
    apply_clipboard(app)
}

pub fn open_clipboard_translation(app: &AppHandle, record_id: String) -> Result<(), String> {
    nami::lock_or_recover(&app.state::<AppState>().windows).open_clipboard_translation(record_id);
    apply_clipboard(app)
}

pub fn show(app: &AppHandle, target: &str) -> Result<(), String> {
    show_entry(app, target, true)
}

const SETTINGS_READY_FALLBACK_MS: u64 = 450;

fn present_settings_window(app: &AppHandle, window: &Window) -> Result<(), String> {
    let _ = blur_unpinned_windows(app);
    window.show().map_err(|_| "window_show")?;
    #[cfg(feature = "ui-tests")]
    if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
        return emit_state(app);
    }
    window.set_focus().map_err(|_| "window_focus")?;
    if let Some(view) = app.get_webview("settings") {
        view.set_focus().map_err(|_| "window_focus")?;
    }
    emit_state(app)
}

fn present_settings_on_main(app: &AppHandle) -> Result<(), String> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if !handle.state::<AppState>().settings_can_present() {
            return;
        }
        if let Some(window) = handle.get_window("settings") {
            let _ = present_settings_window(&handle, &window);
        }
    })
    .map_err(|_| "window_show".to_owned())
}

fn schedule_settings_presentation(
    app: &AppHandle,
    window: &Window,
    existed: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let already_ready = existed
        && (state.settings_ready.load(Ordering::SeqCst) || window.is_visible().unwrap_or(false));
    if already_ready {
        state.settings_pending_show.store(false, Ordering::SeqCst);
        state
            .settings_show_generation
            .fetch_add(1, Ordering::SeqCst);
        return present_settings_window(app, window);
    }
    state.settings_pending_show.store(true, Ordering::SeqCst);
    let generation = state
        .settings_show_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    if state.settings_ready.load(Ordering::SeqCst)
        && state.settings_pending_show.swap(false, Ordering::SeqCst)
    {
        state
            .settings_show_generation
            .fetch_add(1, Ordering::SeqCst);
        return present_settings_window(app, window);
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(SETTINGS_READY_FALLBACK_MS)).await;
        let state = handle.state::<AppState>();
        if state.settings_show_generation.load(Ordering::SeqCst) != generation
            || !state.settings_can_present()
            || !state.settings_pending_show.swap(false, Ordering::SeqCst)
        {
            return;
        }
        let _ = present_settings_on_main(&handle);
    });
    Ok(())
}

fn apply_portable_settings_height(app: &AppHandle, height: f64, center_if_hidden: bool) {
    let Some(window) = app.get_window("settings") else {
        return;
    };
    let visible = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.work_area().size.to_logical::<f64>(m.scale_factor()));
    let width = match visible.map(|s| s.width) {
        Some(w) if w.is_finite() && w > 0.0 => (w - 40.0).clamp(540.0, 580.0).floor(),
        _ => 580.0,
    };
    let max_h = match visible.map(|s| s.height) {
        Some(h) if h.is_finite() && h > 0.0 => (h - 40.0).max(460.0).floor(),
        _ => 840.0,
    };
    let clamped = height.ceil().clamp(460.0, max_h);
    let _ = window.set_size(LogicalSize::new(width, clamped));
    if center_if_hidden && !window.is_visible().unwrap_or(false) {
        let _ = window.center();
    }
}

pub fn resize_settings_height(app: &AppHandle, height: f64) -> Result<(), String> {
    if !height.is_finite() || height <= 0.0 {
        return Err("invalid_argument".into());
    }
    if !app.state::<AppState>().settings_can_present() {
        return Ok(());
    }
    let handle = app.clone();
    app.run_on_main_thread(move || {
        apply_portable_settings_height(&handle, height, false);
    })
    .map_err(|_| "window_resize".to_owned())
}

pub fn mark_settings_ready(app: &AppHandle, height: Option<f64>) -> Result<(), String> {
    let state = app.state::<AppState>();
    if !state.settings_can_present() {
        return Ok(());
    }
    let valid_height = height.filter(|v| v.is_finite() && *v > 0.0);
    state.settings_ready.store(true, Ordering::SeqCst);
    if !state.settings_pending_show.swap(false, Ordering::SeqCst) {
        if let Some(h) = valid_height {
            return resize_settings_height(app, h);
        }
        return Ok(());
    }
    state
        .settings_show_generation
        .fetch_add(1, Ordering::SeqCst);
    if let Some(h) = valid_height {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            apply_portable_settings_height(&handle, h, true);
        });
    }
    present_settings_on_main(app)
}

pub fn mark_clipboard_ready(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if !state.clipboard_can_present() {
        return Ok(());
    }
    state.clipboard_ready.store(true, Ordering::SeqCst);
    state.cancel_clipboard_pending_show();
    Ok(())
}

pub fn resume_navigation(app: &AppHandle, target: &str) -> Result<(), String> {
    show_entry(app, target, false)
}

fn show_entry(app: &AppHandle, target: &str, capture: bool) -> Result<(), String> {
    if !["translation", "clipboard", "settings"].contains(&target) {
        return Err("invalid_argument".into());
    }
    let paste_target = (capture && target != "settings").then(platform::capture_target);
    if target == "clipboard"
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
    let settings_existed = target == "settings" && app.get_window("settings").is_some();
    let window = create(app, target)?;
    if target == "settings" {
        return schedule_settings_presentation(app, &window, settings_existed);
    }
    let was_hidden = window.is_visible().ok() != Some(true);
    let target_kind = if target == "translation" {
        nami::model::WindowKind::Translation
    } else {
        nami::model::WindowKind::Clipboard
    };
    let app_state = app.state::<AppState>();
    let (target_logical_w, target_logical_h) = {
        let mut regions = nami::lock_or_recover(&app_state.windows);
        if target == "translation" {
            regions.summon_standalone_translation();
            (
                regions.translation_width,
                regions.translation_target_height(),
            )
        } else {
            regions.show_clipboard();
            regions.records_focus += 1;
            (
                visible_clipboard_width(&regions),
                regions.clipboard_target_height(),
            )
        }
    };
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if was_hidden {
        let mode = app_state.window_position_mode_for(target_kind);
        let pending_anchor =
            nami::lock_or_recover(&app_state.pending_window_anchor).take(target_kind, mode);
        let saved = nami::lock_or_recover(&app_state.window_position_memory).origin(target_kind);
        let saved_frame = saved.and_then(platform::visible_frame_for_point);
        let anchor = pending_anchor.or_else(|| platform::capture_window_anchor(mode));
        let scale = window.scale_factor().unwrap_or(1.0);
        let width_phys = (target_logical_w * scale).round();
        let height_phys = (target_logical_h * scale).round();
        if let Some(origin) = platform::compute_windows_top_left_origin(
            mode,
            width_phys,
            height_phys,
            scale,
            anchor,
            saved,
            saved_frame,
        ) {
            let _ = window.set_position(tauri::PhysicalPosition::new(
                origin.x.round() as i32,
                origin.y.round() as i32,
            ));
        } else {
            let _ = window.center();
        }
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = (target_logical_w, target_logical_h);

    if target == "translation" {
        layout_standalone_translation(app)?;
    } else {
        layout_clipboard(app, true)?;
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    if was_hidden {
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
    window.show().map_err(|_| "window_show")?;
    #[cfg(feature = "ui-tests")]
    if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
        return Ok(());
    }
    window.set_focus().map_err(|_| "window_focus")?;
    if let Some(view) = app.get_webview(target) {
        view.set_focus().map_err(|_| "window_focus")?;
    }
    Ok(())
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
        .ok_or("window_unavailable")?;
    view.window().set_focus().map_err(|_| "window_focus")?;
    view.set_focus().map_err(|_| "window_focus".into())
}

pub fn focus_translation(app: &AppHandle) -> Result<(), String> {
    let view = app.get_webview("translation").ok_or("window_unavailable")?;
    view.window().set_focus().map_err(|_| "window_focus")?;
    view.set_focus().map_err(|_| "window_focus".into())
}

pub fn reveal_clipboard_failure(app: &AppHandle) -> Result<(), String> {
    nami::lock_or_recover(&app.state::<AppState>().windows).show_clipboard();
    layout_clipboard(app, true)?;
    if let Some(window) = app.get_window("clipboard") {
        reveal_without_focus(&window)?;
    }
    Ok(())
}

pub fn hide_after_clipboard_use(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    nami::lock_or_recover(&state.windows).hide_clipboard();
    layout_clipboard(app, true)
}

pub fn hide_after_translation_use(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    state.standalone_translation.clear();
    crate::selection::clear_screenshot_session(app);
    nami::lock_or_recover(&state.windows).hide_standalone_translation();
    layout_standalone_translation(app)
}

pub fn start_window_drag(window: &Window) -> Result<(), String> {
    window
        .start_dragging()
        .map_err(|_| "window_geometry".into())
}

pub fn reveal_without_focus(window: &Window) -> Result<(), String> {
    window.show().map_err(|_| "window_show".into())
}

pub fn hide(app: &AppHandle, region: &str) -> Result<(), String> {
    match region {
        "translation" => {
            let state = app.state::<AppState>();
            state.standalone_translation.clear();
            crate::selection::clear_screenshot_session(app);
            let clipboard_still_visible = {
                let mut windows = nami::lock_or_recover(&state.windows);
                windows.hide_standalone_translation();
                windows.clipboard_visible
            };
            layout_standalone_translation(app)?;
            if clipboard_still_visible {
                let _ = focus_records(app);
            }
            Ok(())
        }
        "clipboard" => {
            let state = app.state::<AppState>();
            state.operation.fetch_add(1, Ordering::SeqCst);
            state.link_preview.on_clipboard_hidden();
            let translation_still_visible = {
                let mut windows = nami::lock_or_recover(&state.windows);
                windows.hide_clipboard();
                windows.standalone_translation_visible
            };
            layout_clipboard(app, true)?;
            if translation_still_visible {
                let _ = focus_translation(app);
            }
            Ok(())
        }
        "settings" => {
            let state = app.state::<AppState>();
            state.reset_settings_presentation();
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
    use crate::model::{
        CLIPBOARD_DEFAULT_HEIGHT, CLIPBOARD_DEFAULT_WIDTH, CLIPBOARD_DETAIL_DEFAULT_WIDTH,
        STANDALONE_TRANSLATION_DEFAULT_HEIGHT, STANDALONE_TRANSLATION_DEFAULT_WIDTH,
    };
    #[test]
    fn portable_clipboard_and_translation_windows_measure_independently() {
        let mut state = WindowState::default();
        assert_eq!(visible_clipboard_width(&state), 0.0);
        state.summon_standalone_translation();
        assert_eq!(visible_clipboard_width(&state), 0.0);
        assert_eq!(
            state.translation_width,
            STANDALONE_TRANSLATION_DEFAULT_WIDTH
        );
        assert_eq!(
            state.translation_target_height(),
            STANDALONE_TRANSLATION_DEFAULT_HEIGHT
        );
        state.show_clipboard();
        assert!(state.standalone_translation_visible && state.clipboard_visible);
        assert_eq!(visible_clipboard_width(&state), CLIPBOARD_DEFAULT_WIDTH);
        assert_eq!(state.clipboard_target_height(), CLIPBOARD_DEFAULT_HEIGHT);
        state.toggle_clipboard_details();
        assert_eq!(
            visible_clipboard_width(&state),
            CLIPBOARD_DEFAULT_WIDTH + CLIPBOARD_DETAIL_DEFAULT_WIDTH
        );
        state.open_clipboard_translation("rec-1".into());
        assert_eq!(
            visible_clipboard_width(&state),
            CLIPBOARD_DEFAULT_WIDTH + CLIPBOARD_DETAIL_DEFAULT_WIDTH
        );
        state.toggle_clipboard_details();
        assert_eq!(visible_clipboard_width(&state), CLIPBOARD_DEFAULT_WIDTH);
        state.hide_clipboard();
        assert_eq!(visible_clipboard_width(&state), 0.0);
        assert!(state.standalone_translation_visible);
    }

    #[test]
    fn portable_navigation_guard_permits_only_app_origins() {
        assert!(crate::is_allowed_app_navigation(
            &tauri::Url::parse("https://tauri.localhost/index.html").unwrap()
        ));
        assert!(!crate::is_allowed_app_navigation(
            &tauri::Url::parse("file:///etc/passwd").unwrap()
        ));
    }
}
