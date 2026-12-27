#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
use crate::model::{
    NativeResizePane, PanelFrame, TranslationResizePane, CLIPBOARD_DETAIL_MIN_WIDTH,
    STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH, STANDALONE_TRANSLATION_LIST_MAX_WIDTH,
    STANDALONE_TRANSLATION_LIST_MIN_WIDTH,
};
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
static SETTINGS_HEIGHT_ANIM_REV: AtomicU64 = AtomicU64::new(0);
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
static SETTINGS_HEIGHT_ANIMATING: AtomicBool = AtomicBool::new(false);

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const SETTINGS_HEIGHT_ANIM_DURATION: f64 = 0.24;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const SPRING_MIN_STEP_SECS: f64 = 1.0 / 60.0;
// 12.0ms threshold keeps 60Hz/120Hz at 60fps while letting 144Hz (2 ticks = 13.89ms),
// 165Hz (2 ticks = 12.12ms), and 240Hz (3 ticks = 12.50ms) step smoothly >= 60fps
// instead of downgrading 144Hz displays to 48fps.
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const SPRING_STEP_THRESHOLD_SECS: f64 = SPRING_MIN_STEP_SECS * 0.72;

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn should_step_windows_motion(elapsed: f64, max_duration: f64, since_last_step: f64) -> bool {
    elapsed >= max_duration || since_last_step >= SPRING_STEP_THRESHOLD_SECS
}
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const WMSZ_LEFT: u32 = 1;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const WMSZ_RIGHT: u32 = 2;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const WMSZ_TOPLEFT: u32 = 4;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const WMSZ_TOPRIGHT: u32 = 5;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const WMSZ_BOTTOMLEFT: u32 = 7;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const WMSZ_BOTTOMRIGHT: u32 = 8;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const CLIPBOARD_READY_FALLBACK_MS: u64 = 300;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const TRANSLATION_IDLE_DESTROY_SECS: u64 = 10;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const WARM_RECLAIM_DELAY_SECS: u64 = 10;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
const DEEP_SLEEP_TOTAL_DELAY_SECS: u64 = 60;

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn clipboard_motion_state() -> &'static Mutex<Option<(PanelFrame, PanelFrame)>> {
    CLIPBOARD_MOTION_STATE.get_or_init(|| Mutex::new(None))
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn cancel_clipboard_motion(app: Option<&AppHandle>) {
    CLIPBOARD_MOTION_REV.fetch_add(1, Ordering::SeqCst);
    CLIPBOARD_ANIMATING.store(false, Ordering::SeqCst);
    *nami::lock_or_recover(clipboard_motion_state()) = None;
    if let Some(win) = app.and_then(|a| a.get_window("clipboard")) {
        platform::set_host_left_motion(&win, false, None);
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn cancel_settings_height_animation() -> u64 {
    SETTINGS_HEIGHT_ANIMATING.store(false, Ordering::SeqCst);
    SETTINGS_HEIGHT_ANIM_REV
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1)
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn windows_use_acrylic(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let has_wallpaper = nami::lock_or_recover(&state.active_wallpaper_id).is_some();
    let opacity = nami::theme::active_window_opacity();
    platform::should_use_acrylic_backdrop(has_wallpaper, opacity)
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn reset_webview_hover(app: &AppHandle, label: &str) {
    if let Some(view) = app.get_webview(label) {
        let _ = view.eval("window.dispatchEvent(new Event('nami:hover-reset'))");
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn notify_window_moving(app: &AppHandle, label: &str) {
    if let Some(view) = app.get_webview(label) {
        let _ = view.eval("window.dispatchEvent(new Event('nami:window-moving'))");
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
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

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn post_to_main_thread(app: &AppHandle, work: impl FnOnce(AppHandle) + Send + 'static) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let main_app = handle.clone();
        let _ = handle.run_on_main_thread(move || work(main_app));
    });
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn set_webview_visible_only(app: &AppHandle, label: &str, visible: bool) {
    if let Some(view) = app.get_webview(label) {
        let _ = view.with_webview(move |wv| {
            let controller = wv.controller();
            platform::set_webview_visible(&controller, visible);
            platform::set_webview_low_memory(&controller, true);
        });
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn set_webview_suspended(app: &AppHandle, label: &str, suspend: bool) {
    if let Some(view) = app.get_webview(label) {
        let _ = view.with_webview(move |wv| {
            let controller = wv.controller();
            platform::suspend_webview(&controller, suspend);
            platform::set_webview_low_memory(&controller, true);
        });
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn configure_windows_webview(app: &AppHandle, webview: &tauri::Webview, label: &'static str) {
    let crash_app = app.clone();
    let _ = webview.with_webview(move |wv| {
        let controller = wv.controller();
        platform::set_webview_low_memory(&controller, true);
        platform::configure_native_webview_settings(&controller);
        platform::install_webview_process_failed_recovery(&controller, move || {
            let state = crash_app.state::<AppState>();
            match label {
                "clipboard" => state.clipboard_destroying.load(Ordering::SeqCst),
                "translation" => state.translation_destroying.load(Ordering::SeqCst),
                "settings" => state.settings_destroying.load(Ordering::SeqCst),
                _ => false,
            }
        });
    });
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn sync_clipboard_wallpaper(app: &AppHandle, window: &Window) {
    let path = crate::wallpaper::active_wallpaper_path();
    let Some(path) = path else {
        platform::clear_host_wallpaper_surface(window);
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let (full_w_phys, client_w_phys, client_h_phys) = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        let full_w = ((windows.clipboard_width + windows.clipboard_detail_width) * scale)
            .round()
            .max(1.0) as u32;
        let (cw, ch) = window
            .inner_size()
            .map(|s| (s.width.max(1), s.height.max(1)))
            .unwrap_or_else(|_| {
                (
                    (visible_clipboard_width(&windows) * scale).round().max(1.0) as u32,
                    (windows.clipboard_target_height() * scale).round().max(1.0) as u32,
                )
            });
        (full_w, cw, ch)
    };
    platform::sync_host_wallpaper_surface(
        window,
        Some(&path),
        full_w_phys,
        client_w_phys,
        client_h_phys,
    );
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn cancel_windows_idle_reclaim(app: &AppHandle) -> u64 {
    let state = app.state::<AppState>();
    let generation = state.hide_reclaim.cancel();
    state.deep_sleep.cancel();
    generation
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn cancel_windows_translation_idle(app: &AppHandle) -> u64 {
    app.state::<AppState>().translation_idle.cancel()
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn can_destroy_windows_translation(state: &AppState) -> bool {
    let windows = nami::lock_or_recover(&state.windows);
    !windows.standalone_translation_visible
        && !state.selection_busy.load(Ordering::SeqCst)
        && !state.screenshot_busy.load(Ordering::SeqCst)
        && nami::lock_or_recover(&state.selection).is_none()
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn can_enter_windows_deep_sleep(app: &AppHandle, state: &AppState) -> bool {
    !nami::lock_or_recover(&state.windows).any_visible()
        && app.get_window("settings").is_none()
        && !state.records_dirty.load(Ordering::SeqCst)
        && !state.clipboard_dragging.load(Ordering::SeqCst)
        && !state.selection_busy.load(Ordering::SeqCst)
        && !state.screenshot_busy.load(Ordering::SeqCst)
        && nami::lock_or_recover(&state.selection).is_none()
        && state.storage_task_active.load(Ordering::SeqCst) == 0
        && !platform::enlarged_qr_visible()
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn trim_windows_warm_memory(state: &AppState) {
    nami::translation::clear_idle_clients();
    crate::link_preview::clear_http_clients();
    platform::trim_icon_caches_idle();
    crate::clipboard_text::prune_expired_image_text_cache();
    state.link_preview.prune_expired_memory_status();
    if let Some(db) = nami::lock_or_recover(&state.database).as_ref() {
        db.shrink_memory();
    }
    if let Some(ro) = nami::lock_or_recover(&state.read_database).as_ref() {
        ro.shrink_memory();
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn trim_windows_deep_memory(state: &AppState) {
    nami::translation::clear_idle_clients();
    crate::link_preview::clear_http_clients();
    platform::clear_icon_caches();
    crate::media::clear_runtime_media_caches();
    state.verified_image_cache.clear();
    state.storage_usage_cache.clear();
    nami::lock_or_recover(&state.clipboard_side_translation.cache).clear();
    nami::lock_or_recover(&state.standalone_translation.cache).clear();
    let translation_visible = nami::lock_or_recover(&state.windows).standalone_translation_visible;
    let handoff_pending = nami::lock_or_recover(&state.selection).is_some()
        || state.screenshot_busy.load(Ordering::SeqCst);
    if !translation_visible && !handoff_pending {
        nami::lock_or_recover(&state.translation_screenshot).take();
    }
    state.link_preview.clear_memory_status();
    crate::clipboard_text::prune_expired_image_text_cache();
    if let Some(db) = nami::lock_or_recover(&state.database).as_ref() {
        db.shrink_memory();
    }
    if let Some(ro) = nami::lock_or_recover(&state.read_database).as_ref() {
        ro.shrink_memory();
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn destroy_windows_floating_window(app: &AppHandle, label: &str) {
    let state = app.state::<AppState>();
    let (destroying_flag, reopen_flag) = match label {
        "clipboard" => (&state.clipboard_destroying, &state.clipboard_reopen_pending),
        "translation" => (
            &state.translation_destroying,
            &state.translation_reopen_pending,
        ),
        _ => return,
    };
    let Some(window) = app.get_window(label) else {
        destroying_flag.store(false, Ordering::SeqCst);
        return;
    };
    if destroying_flag.swap(true, Ordering::SeqCst) {
        return;
    }
    reopen_flag.store(false, Ordering::SeqCst);
    if label == "clipboard" {
        cancel_clipboard_motion(Some(app));
        state.reset_clipboard_presentation();
        platform::clear_host_wallpaper_surface(&window);
        let mut windows = nami::lock_or_recover(&state.windows);
        windows.clipboard_extent = 0.0;
        windows.right_extent = 0.0;
    }
    let _ = window.hide();
    if window.destroy().is_err() {
        destroying_flag.store(false, Ordering::SeqCst);
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn schedule_windows_translation_idle_destroy(app: &AppHandle) {
    if app.get_window("translation").is_none() {
        return;
    }
    let generation = cancel_windows_translation_idle(app);
    let task_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(
            TRANSLATION_IDLE_DESTROY_SECS,
        ))
        .await;
        {
            let state = task_app.state::<AppState>();
            if !state.translation_idle.is_current(generation)
                || !can_destroy_windows_translation(&state)
            {
                return;
            }
        }
        let destroy_app = task_app.clone();
        let _ = task_app.run_on_main_thread(move || {
            let state = destroy_app.state::<AppState>();
            if state.translation_idle.is_current(generation)
                && can_destroy_windows_translation(&state)
            {
                destroy_windows_floating_window(&destroy_app, "translation");
            }
        });
    });
    app.state::<AppState>()
        .translation_idle
        .install(generation, handle);
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn schedule_windows_deep_sleep(app: &AppHandle) {
    let state = app.state::<AppState>();
    let generation = state.deep_sleep.cancel();
    let wait = std::time::Duration::from_secs(
        DEEP_SLEEP_TOTAL_DELAY_SECS.saturating_sub(WARM_RECLAIM_DELAY_SECS),
    );
    let task_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        {
            let state = task_app.state::<AppState>();
            if !state.deep_sleep.is_current(generation)
                || !can_enter_windows_deep_sleep(&task_app, &state)
            {
                return;
            }
        }
        let sleep_app = task_app.clone();
        let _ = task_app.run_on_main_thread(move || {
            let state = sleep_app.state::<AppState>();
            if !state.deep_sleep.is_current(generation)
                || !can_enter_windows_deep_sleep(&sleep_app, &state)
            {
                return;
            }
            if sleep_app.get_window("translation").is_some() {
                destroy_windows_floating_window(&sleep_app, "translation");
            }
            if sleep_app.get_window("clipboard").is_some() {
                destroy_windows_floating_window(&sleep_app, "clipboard");
            }
            platform::close_enlarged_qr_if_hidden();
        });
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let state = task_app.state::<AppState>();
            if state.deep_sleep.is_current(generation) {
                trim_windows_deep_memory(&state);
            }
        })
        .await;
    });
    app.state::<AppState>()
        .deep_sleep
        .install(generation, handle);
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn schedule_windows_idle_reclaim(app: &AppHandle) {
    let generation = cancel_windows_idle_reclaim(app);
    let task_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        let shrink_app = task_app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let state = shrink_app.state::<AppState>();
            if let Some(db) = nami::lock_or_recover(&state.database).as_ref() {
                db.shrink_memory();
            };
        })
        .await;

        if task_app.get_window("clipboard").is_none()
            && task_app.get_window("translation").is_none()
        {
            return;
        }

        tokio::time::sleep(std::time::Duration::from_secs(WARM_RECLAIM_DELAY_SECS)).await;
        let is_still_hidden = move |app: &AppHandle| {
            let state = app.state::<AppState>();
            state.hide_reclaim.is_current(generation)
                && !nami::lock_or_recover(&state.windows).any_visible()
                && app.get_window("settings").is_none()
        };
        if !is_still_hidden(&task_app) {
            return;
        }
        let purge_app = task_app.clone();
        let _ = task_app.run_on_main_thread(move || {
            if !is_still_hidden(&purge_app) {
                return;
            }
            let state = purge_app.state::<AppState>();
            if purge_app.get_window("translation").is_some()
                && can_destroy_windows_translation(&state)
            {
                destroy_windows_floating_window(&purge_app, "translation");
            }
            if let Some(win) = purge_app.get_window("clipboard") {
                platform::clear_host_wallpaper_surface(&win);
                // Only suspend Chromium renderer after 10s warm idle when ALL windows
                // (clipboard, translation, settings) are hidden, preventing single-renderer
                // stalls and preserving instant warm wakes within the 10s hot window.
                set_webview_suspended(&purge_app, "clipboard", true);
            }
        });
        let trim_app = task_app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let state = trim_app.state::<AppState>();
            if state.hide_reclaim.is_current(generation) {
                trim_windows_warm_memory(&state);
            }
        })
        .await;
        if is_still_hidden(&task_app) {
            schedule_windows_deep_sleep(&task_app);
        }
    });
    app.state::<AppState>()
        .hide_reclaim
        .install(generation, handle);
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
pub(crate) fn trim_display_sleep_runtime_memory(app: &AppHandle) {
    let task_app = app.clone();
    drop(tauri::async_runtime::spawn_blocking(move || {
        let state = task_app.state::<AppState>();
        trim_windows_warm_memory(&state);
    }));
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
pub(crate) fn purge_memory_pressure(app: &AppHandle) {
    let state = app.state::<AppState>();
    crate::clipboard_text::clear_image_text_cache();
    trim_windows_deep_memory(&state);
    let main_app = app.clone();
    let _ = main_app.run_on_main_thread(|| {
        platform::close_enlarged_qr_if_hidden();
    });
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn update_clipboard_size_limits(app: &AppHandle, window: &Window) {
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
    let _ = window.set_min_size(Some(LogicalSize::new(minimum, min_height)));
    let _ = window.set_max_size(maximum.map(|max_w| LogicalSize::new(max_w, 100_000.0)));
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn update_standalone_translation_size_limits(app: &AppHandle, window: &Window) {
    let (minimum, maximum, min_height) = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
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
    };
    let _ = window.set_min_size(Some(LogicalSize::new(minimum, min_height)));
    let _ = window.set_max_size(maximum.map(|max_w| LogicalSize::new(max_w, 100_000.0)));
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn attach_clipboard_host_subclass(app: &AppHandle, window: &Window, webview: &tauri::Webview) {
    let win = window.clone();
    let app_enter = app.clone();
    let app_sizing = app.clone();
    let app_exit = app.clone();
    let app_leave = app.clone();
    let app_deactivate = app.clone();
    let app_dpi = app.clone();
    let _ = webview.with_webview(move |wv| {
        let move_controller = wv.controller();
        let focus_controller = wv.controller();
        platform::attach_window_host_subclass(
            &win,
            platform::HostSubclassHooks {
                on_move: Some(Box::new(move || unsafe {
                    let _ = move_controller.NotifyParentWindowPositionChanged();
                })),
                on_focus: Some(Box::new(move || unsafe {
                    let _ = focus_controller.MoveFocus(Default::default());
                })),
                on_enter_size_move: Some(Box::new(move || {
                    notify_window_moving(&app_enter, "clipboard");
                    let cancelled_pending = app_enter
                        .state::<AppState>()
                        .cancel_clipboard_detail_pending_reveal();
                    cancel_clipboard_motion(Some(&app_enter));
                    if cancelled_pending {
                        // Complete any deferred detail reveal synchronously before Win32
                        // enters its modal drag/resize loop (aligns with macOS resize.rs).
                        let _ = layout_clipboard_core(&app_enter, false, false, false, false);
                    }
                })),
                on_sizing_edge: Some(Box::new(move |edge| {
                    let Some(w) = app_sizing.get_window("clipboard") else {
                        return;
                    };
                    let left_edge = matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT);
                    let right_edge = matches!(edge, WMSZ_RIGHT | WMSZ_TOPRIGHT | WMSZ_BOTTOMRIGHT);
                    {
                        let state = app_sizing.state::<AppState>();
                        let mut windows = nami::lock_or_recover(&state.windows);
                        let pane = if !windows.clipboard_detail_visible {
                            NativeResizePane::Clipboard
                        } else {
                            let left_detail =
                                windows.clipboard_detail_side == ClipboardDetailSide::Left;
                            if left_edge {
                                if left_detail {
                                    NativeResizePane::Detail
                                } else {
                                    NativeResizePane::Clipboard
                                }
                            } else if right_edge {
                                if left_detail {
                                    NativeResizePane::Clipboard
                                } else {
                                    NativeResizePane::Detail
                                }
                            } else {
                                NativeResizePane::Detail
                            }
                        };
                        windows.native_resizing = true;
                        windows.native_resize_pane = pane;
                    }
                    update_clipboard_size_limits(&app_sizing, &w);
                })),
                on_exit_size_move: Some(Box::new(move || {
                    let (was_resizing, saved_w, saved_detail, saved_h) = {
                        let state = app_exit.state::<AppState>();
                        let mut windows = nami::lock_or_recover(&state.windows);
                        let was = windows.native_resizing;
                        windows.native_resizing = false;
                        windows.native_resize_pane = NativeResizePane::Detail;
                        (
                            was,
                            windows.clipboard_width,
                            windows
                                .right_visible()
                                .then_some(windows.clipboard_detail_width),
                            windows.clipboard_target_height(),
                        )
                    };
                    if let Some(w) = app_exit.get_window("clipboard") {
                        if was_resizing {
                            update_clipboard_size_limits(&app_exit, &w);
                            platform::save_history_width(saved_w);
                            if let Some(detail_w) = saved_detail {
                                platform::save_clipboard_detail_width(detail_w);
                            }
                            platform::save_clipboard_height(saved_h);
                            sync_clipboard_stage_webview(&app_exit, &w);
                            sync_clipboard_wallpaper(&app_exit, &w);
                            let _ = emit_state(&app_exit);
                        } else if !CLIPBOARD_ANIMATING.load(Ordering::SeqCst) {
                            // Update predicted detail side once drag finishes (never mid-drag),
                            // keeping wallpaper & stage stationary during dragging.
                            if let (Ok(scale), Ok(pos_phys), Ok(Some(monitor))) =
                                (w.scale_factor(), w.outer_position(), w.current_monitor())
                            {
                                let pos = pos_phys.to_logical::<f64>(scale);
                                let work = monitor.work_area();
                                let work_origin = work.position.to_logical::<f64>(scale);
                                let work_size = work.size.to_logical::<f64>(scale);
                                let work_rect = ScreenRect {
                                    x: work_origin.x,
                                    y: work_origin.y,
                                    width: work_size.width,
                                    height: work_size.height,
                                };
                                let side_changed = {
                                    let state = app_exit.state::<AppState>();
                                    let mut windows = nami::lock_or_recover(&state.windows);
                                    windows.clipboard_visible
                                        && !windows.clipboard_detail_visible
                                        && windows.right_extent <= 0.5
                                        && windows.update_predicted_detail_side(pos.x, work_rect)
                                };
                                if side_changed {
                                    let _ = emit_state(&app_exit);
                                    sync_clipboard_stage_webview(&app_exit, &w);
                                }
                            }
                        }
                    }
                })),
                on_mouse_leave: Some(Box::new(move || {
                    reset_webview_hover(&app_leave, "clipboard");
                })),
                on_app_deactivate: Some(Box::new(move || {
                    reset_webview_hover(&app_deactivate, "clipboard");
                    post_to_main_thread(&app_deactivate, |app| {
                        if !any_nami_window_focused(&app) {
                            let _ = blur_unpinned_windows(&app);
                        }
                    });
                })),
                on_dpi_changed: Some(Box::new(move |_scale| {
                    post_to_main_thread(&app_dpi, |app| {
                        if !CLIPBOARD_ANIMATING.load(Ordering::SeqCst) {
                            if let Some(w) = app.get_window("clipboard") {
                                sync_clipboard_stage_webview(&app, &w);
                                sync_clipboard_wallpaper(&app, &w);
                            }
                        }
                    });
                })),
            },
        );
    });
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn attach_translation_host_subclass(app: &AppHandle, window: &Window) {
    let app_enter = app.clone();
    let app_sizing = app.clone();
    let app_exit = app.clone();
    let app_leave = app.clone();
    let app_deactivate = app.clone();
    platform::attach_window_host_subclass(
        window,
        platform::HostSubclassHooks {
            on_move: None,
            on_focus: None,
            on_enter_size_move: Some(Box::new(move || {
                notify_window_moving(&app_enter, "translation");
            })),
            on_sizing_edge: Some(Box::new(move |edge| {
                let Some(w) = app_sizing.get_window("translation") else {
                    return;
                };
                let left_edge = matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT);
                let pane = if left_edge {
                    TranslationResizePane::List
                } else {
                    TranslationResizePane::Detail
                };
                {
                    let state = app_sizing.state::<AppState>();
                    let mut windows = nami::lock_or_recover(&state.windows);
                    windows.translation_resizing = true;
                    windows.translation_resize_pane = pane;
                }
                sync_translation_resize_pane_attr(&app_sizing, Some(pane));
                update_standalone_translation_size_limits(&app_sizing, &w);
                let _ = emit_state(&app_sizing);
            })),
            on_exit_size_move: Some(Box::new(move || {
                let (was_resizing, saved) = {
                    let state = app_exit.state::<AppState>();
                    let mut windows = nami::lock_or_recover(&state.windows);
                    let was = windows.translation_resizing;
                    windows.translation_resizing = false;
                    windows.translation_resize_pane = TranslationResizePane::Detail;
                    (
                        was,
                        (
                            windows.translation_width,
                            windows.translation_list_width,
                            windows.translation_detail_width,
                            windows.translation_target_height(),
                        ),
                    )
                };
                if was_resizing {
                    sync_translation_resize_pane_attr(&app_exit, None);
                    if let Some(w) = app_exit.get_window("translation") {
                        update_standalone_translation_size_limits(&app_exit, &w);
                    }
                    let (w, list_w, detail_w, h) = saved;
                    platform::save_translation_width(w);
                    platform::save_translation_list_width(list_w);
                    platform::save_translation_detail_width(detail_w);
                    platform::save_translation_height(h);
                    let _ = emit_state(&app_exit);
                }
            })),
            on_mouse_leave: Some(Box::new(move || {
                reset_webview_hover(&app_leave, "translation");
            })),
            on_app_deactivate: Some(Box::new(move || {
                reset_webview_hover(&app_deactivate, "translation");
                post_to_main_thread(&app_deactivate, |app| {
                    if !any_nami_window_focused(&app) {
                        let _ = blur_unpinned_windows(&app);
                    }
                });
            })),
            on_dpi_changed: None,
        },
    );
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn attach_settings_host_subclass(app: &AppHandle, window: &Window, webview: &tauri::Webview) {
    let win = window.clone();
    let app_dpi = app.clone();
    let _ = webview.with_webview(move |wv| {
        let move_controller = wv.controller();
        let focus_controller = wv.controller();
        platform::attach_window_host_subclass(
            &win,
            platform::HostSubclassHooks {
                on_move: Some(Box::new(move || unsafe {
                    let _ = move_controller.NotifyParentWindowPositionChanged();
                })),
                on_focus: Some(Box::new(move || unsafe {
                    let _ = focus_controller.MoveFocus(Default::default());
                })),
                on_enter_size_move: None,
                on_sizing_edge: None,
                on_exit_size_move: None,
                on_mouse_leave: None,
                on_app_deactivate: None,
                on_dpi_changed: Some(Box::new(move |_scale| {
                    post_to_main_thread(&app_dpi, |app| {
                        if app
                            .state::<AppState>()
                            .settings_destroying
                            .load(Ordering::SeqCst)
                        {
                            return;
                        }
                        if let Some(w) = app.get_window("settings") {
                            platform::apply_settings_window_icons(&w);
                            if !SETTINGS_HEIGHT_ANIMATING.load(Ordering::SeqCst) {
                                sync_settings_child_webview(&app, &w, None);
                            }
                        }
                    });
                })),
            },
        );
    });
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn notify_webview_parent_moved(app: &AppHandle, label: &str) {
    if let Some(view) = app.get_webview(label) {
        let _ = view.with_webview(|wv| unsafe {
            let _ = wv.controller().NotifyParentWindowPositionChanged();
        });
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn sync_clipboard_stage_webview(app: &AppHandle, window: &Window) {
    let Some(webview) = app.get_webview("clipboard") else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let inner_h = window
        .inner_size()
        .map(|s| s.height as i32)
        .unwrap_or_else(|_| {
            let state = app.state::<AppState>();
            let h = nami::lock_or_recover(&state.windows).clipboard_target_height();
            (h * scale).round() as i32
        });
    let (child_x, full_w, h) = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        crate::windows_common::compute_clipboard_stage_bounds(&windows, scale, inner_h)
    };
    let _ = webview.with_webview(move |wv| {
        platform::set_webview_controller_size(&wv.controller(), full_w, h);
    });
    if let Some(child_hwnd) = platform::find_child_webview_hwnd(window) {
        platform::set_child_stage_bounds_sync(child_hwnd, child_x, 0, full_w, h);
    } else {
        let _ = webview.set_bounds(tauri::Rect {
            position: tauri::PhysicalPosition::new(child_x, 0).into(),
            size: tauri::PhysicalSize::new(full_w, h).into(),
        });
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn sync_settings_child_webview(
    app: &AppHandle,
    window: &Window,
    override_height_phys: Option<i32>,
) {
    let Some(webview) = app.get_webview("settings") else {
        return;
    };
    let Ok(inner) = window.inner_size() else {
        return;
    };
    let w = (inner.width as i32).max(1);
    let h = override_height_phys.unwrap_or(inner.height as i32).max(1);
    let _ = webview.set_bounds(tauri::Rect {
        position: tauri::PhysicalPosition::new(0, 0).into(),
        size: tauri::PhysicalSize::new(w, h).into(),
    });
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
pub fn sync_settings_wallpaper_drop(app: &AppHandle) {
    if !app
        .state::<AppState>()
        .settings_destroying
        .load(Ordering::SeqCst)
    {
        if let Some(window) = app.get_window("settings") {
            platform::install_settings_drop_targets(app, &window);
        }
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
pub fn install_windows_startup(app: &AppHandle) {
    platform::set_main_app_handle(app.clone());
    let theme_app = app.clone();
    platform::set_system_theme_observer(move || {
        let main_app = theme_app.clone();
        let _ = theme_app.run_on_main_thread(move || {
            platform::clear_floating_chrome_cache();
            sync_settings_background(&main_app);
        });
    });
    let display_app = app.clone();
    platform::set_display_dpi_observer(move |force_tray_refresh| {
        let main_app = display_app.clone();
        let _ = display_app.run_on_main_thread(move || {
            crate::tray_menu::refresh_windows_tray_icon(&main_app, force_tray_refresh);
            if !main_app
                .state::<AppState>()
                .settings_destroying
                .load(Ordering::SeqCst)
            {
                if let Some(window) = main_app.get_window("settings") {
                    platform::apply_settings_window_icons(&window);
                }
            }
        });
    });
    let reopen_app = app.clone();
    platform::set_reopen_observer(move || {
        let main_app = reopen_app.clone();
        let _ = reopen_app.run_on_main_thread(move || {
            let show_tray = main_app
                .state::<AppState>()
                .show_in_menu_bar
                .load(Ordering::SeqCst);
            if !show_tray {
                if let Err(code) = crate::records_runtime::open_settings_window(&main_app) {
                    eprintln!("Nami reopen settings: {code}");
                }
            } else if let Err(code) = show(&main_app, "clipboard") {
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
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        // Match macOS `windows::lifecycle::ensure_translation_window`: cancel idle reclaim
        // timers and defer reopen if an async destroy is currently in flight.
        cancel_windows_translation_idle(app);
        cancel_windows_idle_reclaim(app);
        let state = app.state::<AppState>();
        if defer_windows_reopen_if_destroying(
            app,
            "translation",
            &state.translation_destroying,
            &state.translation_reopen_pending,
        ) {
            return Ok(false);
        }
    }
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
        sync_theme(app);
        if !app
            .state::<AppState>()
            .settings_destroying
            .load(Ordering::SeqCst)
        {
            let mode = *nami::lock_or_recover(&app.state::<AppState>().appearance);
            if let Some(window) = app.get_window("settings") {
                platform::apply_settings_window_chrome(&window, mode);
            }
        }
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = app;
}

pub fn sync_theme(app: &AppHandle) {
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        let mode = *nami::lock_or_recover(&app.state::<AppState>().appearance);
        platform::refresh_enlarged_preview_theme(platform::resolve_dark_appearance(mode));
        let use_acrylic = windows_use_acrylic(app);
        for label in ["clipboard", "translation"] {
            if let Some(window) = app.get_window(label) {
                if label == "clipboard" && use_acrylic {
                    // Destroy the dedicated DirectComposition wallpaper child HWND cleanly
                    // before re-enabling SWCA Acrylic backdrop on the host window.
                    platform::clear_host_wallpaper_surface(&window);
                }
                platform::apply_floating_window_chrome(&window, mode, use_acrylic);
                if label == "clipboard" && !use_acrylic {
                    sync_clipboard_wallpaper(app, &window);
                }
            }
        }
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = app;
}

pub fn sync_window_opacity(app: &AppHandle) {
    sync_theme(app);
}

use crate::windows_common::settings_initial_height_for_page;

fn any_nami_window_focused(app: &AppHandle) -> bool {
    ["clipboard", "translation", "settings"]
        .into_iter()
        .filter_map(|label| app.get_window(label))
        .any(|window| {
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            {
                platform::is_window_foreground(&window)
            }
            #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
            {
                window.is_focused().ok() == Some(true)
            }
        })
}

pub fn blur_unpinned_windows(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.clipboard_dragging.load(Ordering::SeqCst)
        || state.selection_copy_busy.load(Ordering::SeqCst)
        || platform::enlarged_qr_visible()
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
        state.clipboard_side_translation.clear();
        #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
        platform::note_clipboard_blur_hide();
        layout_clipboard_inner(app, true, true)?;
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
    let window = if label == "clipboard" {
        // Use a child WebView2 with auto-resize disabled so the single WebView2 stays at full
        // dual-pane canvas width (`clipboard_width + clipboard_detail_width`) and never reflows
        // or rebuilds its DirectComposition swapchain during 60fps expand/collapse animation.
        let full_w = {
            let state = app.state::<AppState>();
            let windows = nami::lock_or_recover(&state.windows);
            windows.clipboard_width + windows.clipboard_detail_width
        };
        let win = tauri::window::WindowBuilder::new(app, "clipboard")
            .title("Nami")
            .inner_size(width, height)
            .min_inner_size(min_w, min_h)
            .decorations(false)
            .transparent(true)
            .shadow(true)
            .skip_taskbar(true)
            .visible(false)
            .focused(false)
            .center()
            .build()
            .map_err(|_| "window_create")?;
        let webview_builder =
            tauri::webview::WebviewBuilder::new("clipboard", WebviewUrl::App("index.html".into()))
                .transparent(true)
                .focused(false)
                .on_navigation(crate::is_allowed_app_navigation);
        let child = win
            .add_child(
                webview_builder,
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(full_w, height),
            )
            .map_err(|_| "window_create")?;
        let _ = child.set_auto_resize(false);
        configure_windows_webview(app, &child, "clipboard");
        attach_clipboard_host_subclass(app, &win, &child);
        let mode = *nami::lock_or_recover(&app.state::<AppState>().appearance);
        platform::apply_floating_window_chrome(&win, mode, windows_use_acrylic(app));
        sync_clipboard_wallpaper(app, &win);
        win
    } else if label == "settings" {
        // Use a child WebView2 with auto-resize disabled and wry's drag-drop handler disabled:
        // - Keeps WebView2 height pinned during 240ms smooth tab height transitions.
        // - Lets our native COM `IDropTarget` accept Explorer & bitmap drops reliably once
        //   WebView2's `Chrome_RenderWidgetHostHWND` is created.
        let win = tauri::window::WindowBuilder::new(app, "settings")
            .title(settings_title(app))
            .inner_size(width, height)
            .min_inner_size(min_w, min_h)
            .decorations(true)
            .transparent(false)
            .shadow(true)
            .skip_taskbar(false)
            .resizable(false)
            .maximizable(false)
            .visible(false)
            .focused(false)
            .center()
            .build()
            .map_err(|_| "window_create")?;
        let webview_builder =
            tauri::webview::WebviewBuilder::new("settings", WebviewUrl::App("index.html".into()))
                .disable_drag_drop_handler()
                .focused(false)
                .on_navigation(crate::is_allowed_app_navigation);
        let child = win
            .add_child(
                webview_builder,
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(width, height),
            )
            .map_err(|_| "window_create")?;
        let _ = child.set_auto_resize(false);
        configure_windows_webview(app, &child, "settings");
        attach_settings_host_subclass(app, &win, &child);
        let mode = *nami::lock_or_recover(&app.state::<AppState>().appearance);
        platform::apply_settings_window_chrome(&win, mode);
        win
    } else {
        let webview_win =
            WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
                .on_navigation(crate::is_allowed_app_navigation)
                .title("Nami")
                .inner_size(width, height)
                .min_inner_size(min_w, min_h)
                .decorations(false)
                .transparent(true)
                .shadow(true)
                .skip_taskbar(true)
                .visible(false)
                .focused(false)
                .center()
                .build()
                .map_err(|_| "window_create")?;
        if let Some(view) = app.get_webview(label) {
            configure_windows_webview(app, &view, "translation");
        }
        let win = webview_win.as_ref().window();
        attach_translation_host_subclass(app, &win);
        let mode = *nami::lock_or_recover(&app.state::<AppState>().appearance);
        platform::apply_floating_window_chrome(&win, mode, windows_use_acrylic(app));
        win
    };

    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let window = {
        let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
            .on_navigation(crate::is_allowed_app_navigation)
            .title(if label == "settings" {
                settings_title(app)
            } else {
                "Nami"
            })
            .inner_size(width, height)
            .min_inner_size(min_w, min_h)
            .decorations(true)
            .transparent(false)
            .shadow(true)
            .skip_taskbar(false)
            .visible(false)
            .focused(false)
            .center();
        let builder = if label == "settings" {
            builder.resizable(false).maximizable(false)
        } else {
            builder
        };
        let webview_win = builder.build().map_err(|_| "window_create")?;
        webview_win.as_ref().window()
    };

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
                #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
                {
                    let _ = cancel_settings_height_animation();
                    platform::clear_settings_drop_targets();
                }
                let state = handle.state::<AppState>();
                state.settings_destroying.store(false, Ordering::SeqCst);
                state.reset_settings_presentation();
                state
                    .settings_close_generation
                    .fetch_add(1, Ordering::SeqCst);
                state.settings_closing.store(false, Ordering::SeqCst);
                state
                    .settings_wallpaper_drop_active
                    .store(false, Ordering::SeqCst);
                state
                    .wallpaper_drop_generation
                    .fetch_add(1, Ordering::SeqCst);
                *nami::lock_or_recover(&state.staged_wallpaper) = None;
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
                } else {
                    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
                    if !nami::lock_or_recover(&state.windows).any_visible() {
                        schedule_windows_idle_reclaim(&handle);
                    }
                }
                Ok(())
            }
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            WindowEvent::Destroyed if label == "clipboard" => {
                cancel_clipboard_motion(None);
                let state = handle.state::<AppState>();
                state.clipboard_destroying.store(false, Ordering::SeqCst);
                state.reset_clipboard_presentation();
                if state.clipboard_reopen_pending.swap(false, Ordering::SeqCst) {
                    post_to_main_thread(&handle, |app| {
                        let _ = resume_navigation(&app, "clipboard");
                    });
                }
                Ok(())
            }
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            WindowEvent::Destroyed if label == "translation" => {
                let state = handle.state::<AppState>();
                state.translation_destroying.store(false, Ordering::SeqCst);
                if state
                    .translation_reopen_pending
                    .swap(false, Ordering::SeqCst)
                {
                    post_to_main_thread(&handle, |app| {
                        // Match macOS: when a pending selection/screenshot is waiting to be
                        // consumed, recreate the hidden window so React mounts and presents it.
                        if nami::lock_or_recover(&app.state::<AppState>().selection).is_some() {
                            let _ = create(&app, "translation");
                        } else {
                            let _ = resume_navigation(&app, "translation");
                        }
                    });
                }
                Ok(())
            }
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            WindowEvent::Moved(pos_phys) if label == "translation" => {
                if platform::enlarged_qr_visible() {
                    platform::hide_enlarged_qr();
                }
                let state = handle.state::<AppState>();
                let visible = nami::lock_or_recover(&state.windows).standalone_translation_visible;
                if visible {
                    nami::lock_or_recover(&state.window_position_memory).record_origin(
                        nami::model::WindowKind::Translation,
                        nami::model::ScreenPoint {
                            x: f64::from(pos_phys.x),
                            y: f64::from(pos_phys.y),
                        },
                    );
                }
                Ok(())
            }
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            WindowEvent::Moved(pos_phys) if label == "clipboard" => {
                if platform::enlarged_qr_visible() {
                    platform::hide_enlarged_qr();
                }
                if !CLIPBOARD_ANIMATING.load(Ordering::SeqCst) {
                    if let Some(window) = handle.get_window("clipboard") {
                        let scale = window.scale_factor().unwrap_or(1.0);
                        let state = handle.state::<AppState>();
                        let record_shift = {
                            let windows = nami::lock_or_recover(&state.windows);
                            if windows.clipboard_visible && !windows.native_resizing {
                                let shift = if windows.clipboard_detail_side
                                    == ClipboardDetailSide::Left
                                    && windows.right_extent > 0.5
                                {
                                    (windows.right_extent * scale).round() as i32
                                } else {
                                    0
                                };
                                Some(shift)
                            } else {
                                None
                            }
                        };
                        if let Some(left_shift_phys) = record_shift {
                            nami::lock_or_recover(&state.window_position_memory).record_origin(
                                nami::model::WindowKind::Clipboard,
                                nami::model::ScreenPoint {
                                    x: f64::from(pos_phys.x + left_shift_phys),
                                    y: f64::from(pos_phys.y),
                                },
                            );
                        }
                    }
                }
                Ok(())
            }
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            WindowEvent::ScaleFactorChanged { .. } if label == "clipboard" => {
                post_to_main_thread(&handle, |app| {
                    if !CLIPBOARD_ANIMATING.load(Ordering::SeqCst) {
                        if let Some(win) = app.get_window("clipboard") {
                            sync_clipboard_stage_webview(&app, &win);
                            sync_clipboard_wallpaper(&app, &win);
                        }
                    }
                });
                Ok(())
            }
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            WindowEvent::ScaleFactorChanged { .. } if label == "settings" => {
                post_to_main_thread(&handle, |app| {
                    if !SETTINGS_HEIGHT_ANIMATING.load(Ordering::SeqCst) {
                        if let Some(win) = app.get_window("settings") {
                            sync_settings_child_webview(&app, &win, None);
                        }
                    }
                });
                Ok(())
            }
            WindowEvent::Resized(size) if label == "clipboard" => {
                #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
                if CLIPBOARD_ANIMATING.load(Ordering::SeqCst) {
                    return;
                }
                if handle
                    .state::<AppState>()
                    .clipboard_detail_pending_reveal_rev
                    .load(Ordering::SeqCst)
                    != 0
                {
                    return;
                }
                if let Some(window) = handle.get_window("clipboard") {
                    let scale = window.scale_factor().unwrap_or(1.0);
                    let logical = size.to_logical::<f64>(scale);
                    let state = handle.state::<AppState>();
                    let (live_drag, saved_w, saved_detail, saved_h) = {
                        let mut windows = nami::lock_or_recover(&state.windows);
                        windows.resize_clipboard_width(logical.width);
                        windows.resize_clipboard_height(logical.height);
                        (
                            windows.native_resizing,
                            windows.clipboard_width,
                            windows
                                .right_visible()
                                .then_some(windows.clipboard_detail_width),
                            windows.clipboard_target_height(),
                        )
                    };
                    if !live_drag {
                        platform::save_history_width(saved_w);
                        if let Some(detail_w) = saved_detail {
                            platform::save_clipboard_detail_width(detail_w);
                        }
                        platform::save_clipboard_height(saved_h);
                    }
                    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
                    {
                        sync_clipboard_stage_webview(&handle, &window);
                        // DirectComposition updates only the 2D GPU cover transform (~0.01ms,
                        // zero re-decode), keeping wallpaper crisp during live drag-resize
                        // (matching macOS `WallpaperSurface::setFrameSize:`).
                        sync_clipboard_wallpaper(&handle, &window);
                    }
                    emit_state(&handle)
                } else {
                    Ok(())
                }
            }
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            WindowEvent::Resized(_) if label == "settings" => {
                if !SETTINGS_HEIGHT_ANIMATING.load(Ordering::SeqCst) {
                    post_to_main_thread(&handle, |app| {
                        if !SETTINGS_HEIGHT_ANIMATING.load(Ordering::SeqCst) {
                            if let Some(win) = app.get_window("settings") {
                                sync_settings_child_webview(&app, &win, None);
                            }
                        }
                    });
                }
                Ok(())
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
                            (!windows.translation_resizing).then_some((
                                windows.translation_width,
                                windows.translation_list_width,
                                windows.translation_detail_width,
                                windows.translation_target_height(),
                            ))
                        } else {
                            None
                        }
                    };
                    if let Some((w, list_w, detail_w, h)) = saved {
                        platform::save_translation_width(w);
                        platform::save_translation_list_width(list_w);
                        platform::save_translation_detail_width(detail_w);
                        platform::save_translation_height(h);
                    }
                    emit_state(&handle)
                } else {
                    Ok(())
                }
            }
            WindowEvent::Focused(false) if label == "clipboard" || label == "translation" => {
                #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
                reset_webview_hover(&handle, &label);
                #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
                {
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
                }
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
        app_state
            .enlarged_preview_operation
            .fetch_add(1, Ordering::SeqCst);
        let _ = app.run_on_main_thread(platform::hide_enlarged_qr);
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
#[derive(Clone, Copy)]
struct ClipboardSpringConfig {
    start_frame: PanelFrame,
    start_velocity: PanelFrame,
    target_frame: PanelFrame,
    left_detail: bool,
    closing: bool,
    origin_y_phys: i32,
    height_logical: f64,
    extra_w_phys: i32,
    extra_h_phys: i32,
    list_phys: i32,
    full_detail_phys: i32,
    anchor_right_phys: Option<i32>,
    anchor_left_phys: Option<i32>,
    scale: f64,
    final_min_width: f64,
    final_min_height: f64,
    final_max_width: Option<f64>,
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn compute_spring_physical_geometry(
    cfg: &ClipboardSpringConfig,
    frame: PanelFrame,
) -> (i32, i32, i32, Option<i32>) {
    let detail_phys = (frame.right * cfg.scale)
        .round()
        .clamp(0.0, f64::from(cfg.full_detail_phys)) as i32;
    let phys_w = cfg.list_phys + detail_phys + cfg.extra_w_phys;
    let phys_h = (cfg.height_logical * cfg.scale).round() as i32 + cfg.extra_h_phys;
    let phys_x = if cfg.left_detail {
        if let Some(anchor_right) = cfg.anchor_right_phys {
            anchor_right - phys_w
        } else {
            (frame.left * cfg.scale).round() as i32
        }
    } else if let Some(anchor_left) = cfg.anchor_left_phys {
        anchor_left
    } else {
        (frame.left * cfg.scale).round() as i32
    };
    let child_x = cfg
        .left_detail
        .then_some(detail_phys - cfg.full_detail_phys);
    (phys_x, phys_w, phys_h, child_x)
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn clamp_windows_spring_sample(
    mut frame: PanelFrame,
    mut speed: PanelFrame,
    start: PanelFrame,
    target: PanelFrame,
    left_detail: bool,
    clipboard_width: f64,
) -> (PanelFrame, PanelFrame) {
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
    (frame, speed)
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn start_windows_clipboard_spring(
    app: &AppHandle,
    window: &Window,
    cfg: ClipboardSpringConfig,
) -> Result<(), String> {
    window
        .set_min_size(Some(LogicalSize::new(
            CLIPBOARD_MIN_WIDTH,
            cfg.final_min_height,
        )))
        .map_err(|_| "window_geometry")?;
    window
        .set_max_size::<LogicalSize<f64>>(None)
        .map_err(|_| "window_geometry")?;

    let child_hwnd = platform::find_child_webview_hwnd(window);
    let rev = CLIPBOARD_MOTION_REV.fetch_add(1, Ordering::SeqCst) + 1;
    CLIPBOARD_ANIMATING.store(true, Ordering::SeqCst);
    notify_window_moving(app, "clipboard");
    platform::set_host_left_motion(window, cfg.left_detail, child_hwnd);
    *nami::lock_or_recover(clipboard_motion_state()) = Some((cfg.start_frame, cfg.start_velocity));

    // Apply an immediate first step before waiting on the next VSync so expand/collapse
    // responds on the very first frame (matching macOS `advance_motion_sample`).
    let initial_elapsed = SPRING_MIN_STEP_SECS * 0.5;
    let (raw_first, raw_first_speed) = cfg.start_frame.spring_for_side(
        cfg.target_frame,
        cfg.start_velocity,
        initial_elapsed,
        cfg.left_detail,
    );
    let (first_frame, first_speed) = clamp_windows_spring_sample(
        raw_first,
        raw_first_speed,
        cfg.start_frame,
        cfg.target_frame,
        cfg.left_detail,
        cfg.start_frame.clipboard,
    );
    if !first_frame.settled(cfg.target_frame, first_speed) {
        let (phys_x, phys_w, phys_h, child_x) = compute_spring_physical_geometry(&cfg, first_frame);
        platform::set_window_and_child_stage_pos(
            window,
            child_hwnd,
            phys_x,
            cfg.origin_y_phys,
            phys_w,
            phys_h,
            child_x,
        );
        *nami::lock_or_recover(clipboard_motion_state()) = Some((first_frame, first_speed));
    }

    let app_handle = app.clone();
    std::thread::Builder::new()
        .name("nami-clipboard-spring".into())
        .spawn(move || {
            let began = std::time::Instant::now()
                .checked_sub(std::time::Duration::from_secs_f64(initial_elapsed))
                .unwrap_or_else(std::time::Instant::now);
            let mut last_step = std::time::Instant::now();
            loop {
                platform::wait_vsync_frame();
                if CLIPBOARD_MOTION_REV.load(Ordering::SeqCst) != rev {
                    return;
                }
                let elapsed = began.elapsed().as_secs_f64();
                if !should_step_windows_motion(elapsed, 0.40, last_step.elapsed().as_secs_f64()) {
                    continue;
                }
                last_step = std::time::Instant::now();
                let (raw_sample, raw_speed) = cfg.start_frame.spring_for_side(
                    cfg.target_frame,
                    cfg.start_velocity,
                    elapsed,
                    cfg.left_detail,
                );
                let (sample, speed) = clamp_windows_spring_sample(
                    raw_sample,
                    raw_speed,
                    cfg.start_frame,
                    cfg.target_frame,
                    cfg.left_detail,
                    cfg.start_frame.clipboard,
                );
                let settled = sample.settled(cfg.target_frame, speed) || elapsed >= 0.40;
                let frame = if settled { cfg.target_frame } else { sample };
                *nami::lock_or_recover(clipboard_motion_state()) =
                    if settled { None } else { Some((frame, speed)) };

                let (phys_x, phys_w, phys_h, child_x) =
                    compute_spring_physical_geometry(&cfg, frame);

                let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel::<()>(1);
                let main_app = app_handle.clone();
                if app_handle
                    .run_on_main_thread(move || {
                        if CLIPBOARD_MOTION_REV.load(Ordering::SeqCst) == rev {
                            if let Some(win) = main_app.get_window("clipboard") {
                                platform::set_window_and_child_stage_pos(
                                    &win,
                                    child_hwnd,
                                    phys_x,
                                    cfg.origin_y_phys,
                                    phys_w,
                                    phys_h,
                                    child_x,
                                );
                                if settled {
                                    platform::set_host_left_motion(&win, false, child_hwnd);
                                    let _ = win.set_min_size(Some(LogicalSize::new(
                                        cfg.final_min_width,
                                        cfg.final_min_height,
                                    )));
                                    let _ = win.set_max_size(
                                        cfg.final_max_width
                                            .map(|max_w| LogicalSize::new(max_w, 100_000.0)),
                                    );
                                }
                            }
                            if settled {
                                CLIPBOARD_ANIMATING.store(false, Ordering::SeqCst);
                                if cfg.closing {
                                    let work_rect =
                                        main_app.get_window("clipboard").and_then(|win| {
                                            let scale = win.scale_factor().ok()?;
                                            let mon = win.current_monitor().ok().flatten()?;
                                            let work = mon.work_area();
                                            let origin = work.position.to_logical::<f64>(scale);
                                            let size = work.size.to_logical::<f64>(scale);
                                            Some((
                                                f64::from(phys_x) / scale,
                                                ScreenRect {
                                                    x: origin.x,
                                                    y: origin.y,
                                                    width: size.width,
                                                    height: size.height,
                                                },
                                            ))
                                        });
                                    {
                                        let state = main_app.state::<AppState>();
                                        let mut windows = nami::lock_or_recover(&state.windows);
                                        windows.right_extent = 0.0;
                                        if let Some((list_left, work)) = work_rect {
                                            windows.update_predicted_detail_side(list_left, work);
                                        }
                                    }
                                    let _ = emit_state(&main_app);
                                    if let Some(win) = main_app.get_window("clipboard") {
                                        // Keeps child_x aligned with `clipboard_detail_side`
                                        // (`-full_detail_phys` on left, `0` on right) — zero jump.
                                        sync_clipboard_stage_webview(&main_app, &win);
                                    }
                                }
                                notify_webview_parent_moved(&main_app, "clipboard");
                                reset_webview_hover(&main_app, "clipboard");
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

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn resume_deferred_detail_reveal(app: &AppHandle, revision: u64) -> Result<(), String> {
    let should_start = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        crate::windows_common::can_resume_deferred_detail_reveal(
            &windows,
            revision,
            CLIPBOARD_ANIMATING.load(Ordering::SeqCst),
        )
    };
    if should_start {
        layout_clipboard_core(app, false, false, false, true)?;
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
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        let handle = app.clone();
        app.run_on_main_thread(move || {
            let _ = resume_deferred_detail_reveal(&handle, revision);
        })
        .map_err(|_| "window_geometry".to_owned())?;
    }
    Ok(())
}

fn layout_clipboard(app: &AppHandle, anchor_right: bool) -> Result<(), String> {
    layout_clipboard_inner(app, anchor_right, true)
}

fn layout_clipboard_inner(
    app: &AppHandle,
    anchor_right: bool,
    present_if_hidden: bool,
) -> Result<(), String> {
    layout_clipboard_core(app, anchor_right, present_if_hidden, true, true)
}

fn layout_clipboard_core(
    app: &AppHandle,
    anchor_right: bool,
    present_if_hidden: bool,
    allow_defer_detail_reveal: bool,
    allow_animate: bool,
) -> Result<(), String> {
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
    let (state, anchor_right, prev_right_extent, left_detail, deferred_reveal_rev) = {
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
        let detail_toggling = (prev_right_extent > 0.5) != state.right_visible();
        let anchor_right = keep_right_anchor(&state, anchor_right)
            || (left_detail && ((state.right_extent > 0.0) != state.right_visible()));
        state.clipboard_extent = if state.clipboard_visible {
            state.clipboard_width
        } else {
            0.0
        };
        #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
        let defer_detail_reveal = allow_defer_detail_reveal
            && was_visible
            && state.clipboard_visible
            && state.clipboard_detail_visible
            && prev_right_extent <= 0.5
            && !CLIPBOARD_ANIMATING.load(Ordering::SeqCst)
            && !platform::reduce_motion()
            && (state.clipboard_detail_id.is_some() || state.clipboard_detail_translate)
            && (size.width - (state.clipboard_width + state.clipboard_detail_width)).abs() > 0.5;
        #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
        let defer_detail_reveal = {
            let _ = allow_defer_detail_reveal;
            false
        };
        let deferred_reveal_rev = if defer_detail_reveal {
            state.right_extent = 0.0;
            let next_rev =
                crate::windows_common::next_detail_reveal_revision(state.detail_reveal_revision);
            state.detail_reveal_revision = next_rev;
            Some(next_rev)
        } else {
            state.right_extent = state.right_target_width();
            None
        };
        // Never mutate `clipboard_detail_side` while a detail toggle/collapse animation
        // is about to run — otherwise React flips side while the spring still animates
        // the previous side (causing blank list). Predicted side updates after settle.
        if !detail_toggling && !state.right_visible() && state.right_extent <= 0.5 {
            if let (Some(pos), Some(work)) = (position, work_rect) {
                let next_width = visible_clipboard_width(&state);
                let list_left = if anchor_right {
                    pos.x + size.width - next_width
                } else {
                    pos.x
                };
                state.update_predicted_detail_side(list_left, work);
            }
        }
        (
            state.clone(),
            anchor_right,
            prev_right_extent,
            left_detail,
            deferred_reveal_rev,
        )
    };
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if let Some(reveal_rev) = deferred_reveal_rev {
        let app_state = app.state::<AppState>();
        let fallback_ms = crate::windows_common::detail_ready_fallback_ms(
            app_state.clipboard_detail_ready_seen.load(Ordering::SeqCst),
        );
        app_state
            .clipboard_detail_pending_reveal_rev
            .store(reveal_rev, Ordering::SeqCst);
        sync_clipboard_stage_webview(app, &window);
        window
            .set_always_on_top(state.clipboard_pinned)
            .map_err(|_| "window_pin")?;
        emit_state(app)?;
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
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = (deferred_reveal_rev, allow_animate);
    app.state::<AppState>()
        .cancel_clipboard_detail_pending_reveal();
    if !state.clipboard_visible {
        #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
        {
            cancel_clipboard_motion(Some(app));
            app.state::<AppState>().cancel_clipboard_pending_show();
        }
        if was_visible {
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            {
                let left_shift_phys = if left_detail && prev_right_extent > 0.5 {
                    (prev_right_extent * scale).round() as i32
                } else {
                    0
                };
                if let Some(pos_phys) = outer_pos_phys {
                    let app_state = app.state::<AppState>();
                    nami::lock_or_recover(&app_state.window_position_memory).record_origin(
                        nami::model::WindowKind::Clipboard,
                        nami::model::ScreenPoint {
                            x: f64::from(pos_phys.x + left_shift_phys),
                            y: f64::from(pos_phys.y),
                        },
                    );
                }
                reset_webview_hover(app, "clipboard");
                window.hide().map_err(|_| "window_hide")?;
                if left_shift_phys > 0 {
                    if let Some(pos_phys) = outer_pos_phys {
                        let extra_w = outer_size_phys.width as i32 - inner_size_phys.width as i32;
                        let extra_h = outer_size_phys.height as i32 - inner_size_phys.height as i32;
                        let list_w_phys = (state.clipboard_width * scale).round() as i32 + extra_w;
                        let h_phys =
                            (state.clipboard_target_height() * scale).round() as i32 + extra_h;
                        platform::set_window_frame_atomic(
                            &window,
                            pos_phys.x + left_shift_phys,
                            pos_phys.y,
                            list_w_phys,
                            h_phys,
                        );
                        sync_clipboard_stage_webview(app, &window);
                    }
                }
                // Hide without immediate `TrySuspend` so warm wakes within 10s render
                // instantly and sibling windows under `--renderer-process-limit=1` never stall.
                // `TrySuspend` runs during the 10s warm reclaim when all windows are hidden.
                set_webview_visible_only(app, "clipboard", false);
                if !nami::lock_or_recover(&app.state::<AppState>().windows).any_visible() {
                    schedule_windows_idle_reclaim(app);
                }
            }
            #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
            {
                if let Some(pos) = position {
                    let app_state = app.state::<AppState>();
                    nami::lock_or_recover(&app_state.window_position_memory).record_origin(
                        nami::model::WindowKind::Clipboard,
                        nami::model::ScreenPoint { x: pos.x, y: pos.y },
                    );
                }
                window.hide().map_err(|_| "window_hide")?;
            }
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
        if allow_animate
            && was_visible
            && detail_toggled
            && !platform::reduce_motion()
            && (size.width - width).abs() > 0.5
        {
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
                let unclamped_left = if left_detail {
                    (start_frame.left + start_frame.right) - target_right
                } else {
                    start_frame.left
                };
                let target_left = if let Some(work) = work_rect {
                    let max_left =
                        (work.x + work.width - (state.clipboard_width + target_right)).max(work.x);
                    unclamped_left.clamp(work.x, max_left)
                } else {
                    unclamped_left
                };
                let clamped = (target_left - unclamped_left).abs() > 0.5;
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
                let list_phys = (state.clipboard_width * scale).round() as i32;
                let full_detail_phys = (state.clipboard_detail_width * scale).round() as i32;
                let extra_w = outer_size_phys.width as i32 - inner_size_phys.width as i32;
                let extra_h = outer_size_phys.height as i32 - inner_size_phys.height as i32;
                let anchor_right_phys =
                    (left_detail && !clamped).then_some(pos_phys.x + outer_size_phys.width as i32);
                let anchor_left_phys = (!left_detail && !clamped).then_some(pos_phys.x);

                // Ensure the full-canvas child WebView2 matches the exact start geometry
                // synchronously (never using wry's SWP_ASYNCWINDOWPOS) before the 60fps loop.
                let start_detail_phys = (start_frame.right * scale)
                    .round()
                    .clamp(0.0, f64::from(full_detail_phys))
                    as i32;
                let start_child_x = if left_detail {
                    start_detail_phys - full_detail_phys
                } else {
                    0
                };
                let full_w_phys = (list_phys + full_detail_phys).max(1);
                let h_phys = (inner_size_phys.height as i32).max(1);
                if let Some(webview) = app.get_webview("clipboard") {
                    let _ = webview.with_webview(move |wv| {
                        platform::set_webview_controller_size(
                            &wv.controller(),
                            full_w_phys,
                            h_phys,
                        );
                    });
                }
                if let Some(child_hwnd) = platform::find_child_webview_hwnd(&window) {
                    platform::set_child_stage_bounds_sync(
                        child_hwnd,
                        start_child_x,
                        0,
                        full_w_phys,
                        h_phys,
                    );
                }

                window
                    .set_always_on_top(state.clipboard_pinned)
                    .map_err(|_| "window_pin")?;
                emit_state(app)?;
                return start_windows_clipboard_spring(
                    app,
                    &window,
                    ClipboardSpringConfig {
                        start_frame,
                        start_velocity,
                        target_frame,
                        left_detail,
                        closing,
                        origin_y_phys: pos_phys.y,
                        height_logical: height,
                        extra_w_phys: extra_w,
                        extra_h_phys: extra_h,
                        list_phys,
                        full_detail_phys,
                        anchor_right_phys,
                        anchor_left_phys,
                        scale,
                        final_min_width: minimum,
                        final_min_height: min_height,
                        final_max_width: (!right_visible).then_some(CLIPBOARD_MAX_WIDTH),
                    },
                );
            }
        }
        cancel_clipboard_motion(Some(app));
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
        #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
        {
            if let Some(pos_phys) = outer_pos_phys {
                let extra_w = outer_size_phys.width as i32 - inner_size_phys.width as i32;
                let extra_h = outer_size_phys.height as i32 - inner_size_phys.height as i32;
                let target_w_phys = (width * scale).round() as i32 + extra_w;
                let target_h_phys = (height * scale).round() as i32 + extra_h;
                let unclamped_x_phys = if anchor_right {
                    pos_phys.x + outer_size_phys.width as i32 - target_w_phys
                } else {
                    pos_phys.x
                };
                let target_x_phys = if let Some(work) = work_rect {
                    let min_x = (work.x * scale).round() as i32;
                    let max_x = ((work.x + work.width) * scale).round() as i32 - target_w_phys;
                    unclamped_x_phys.clamp(min_x, max_x.max(min_x))
                } else {
                    unclamped_x_phys
                };
                platform::set_window_frame_atomic(
                    &window,
                    target_x_phys,
                    pos_phys.y,
                    target_w_phys,
                    target_h_phys,
                );
            } else {
                window
                    .set_size(LogicalSize::new(width, height))
                    .map_err(|_| "window_geometry")?;
            }
        }
        #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
        {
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
    }
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    sync_clipboard_stage_webview(app, &window);

    window
        .set_always_on_top(state.clipboard_pinned)
        .map_err(|_| "window_pin")?;
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        // On cold startup or when `show_entry` is about to call `schedule_clipboard_presentation`,
        // avoid duplicating `resume_windows_clipboard_surface` + `window.show()`.
        if present_if_hidden
            && !was_visible
            && app
                .state::<AppState>()
                .clipboard_ready
                .load(Ordering::SeqCst)
        {
            resume_windows_clipboard_surface(app, &window);
            window.show().map_err(|_| "window_show")?;
        }
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    {
        let _ = present_if_hidden;
        window.show().map_err(|_| "window_show")?;
    }
    emit_state(app)
}

fn layout_standalone_translation(app: &AppHandle) -> Result<(), String> {
    layout_standalone_translation_inner(app, true)
}

fn layout_standalone_translation_inner(app: &AppHandle, present: bool) -> Result<(), String> {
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
            {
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
                reset_webview_hover(app, "translation");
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
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            {
                // Match macOS: keep hidden translation JS alive for instant `selection_ready`
                // handoffs until the idle destroy timer tears down the window cleanly.
                schedule_windows_translation_idle_destroy(app);
                if !nami::lock_or_recover(&app.state::<AppState>().windows).any_visible() {
                    schedule_windows_idle_reclaim(app);
                }
            }
        }
        return emit_state(app);
    }
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        cancel_windows_translation_idle(app);
        cancel_windows_idle_reclaim(app);
    }
    let width = state.translation_width;
    let height = work_rect
        .map(|w| {
            state
                .translation_target_height()
                .min(w.height)
                .max(state.translation_min_height())
        })
        .unwrap_or_else(|| state.translation_target_height());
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
    if present {
        window.show().map_err(|_| "window_show")?;
    }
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

pub fn pointer_inside_clipboard_list(app: &AppHandle) -> bool {
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        let Some(window) = app.get_window("clipboard") else {
            return false;
        };
        if window.is_visible().ok() != Some(true) {
            return false;
        }
        let scale = window.scale_factor().unwrap_or(1.0);
        let (list_x_phys, list_w_phys) = {
            let state = app.state::<AppState>();
            let windows = nami::lock_or_recover(&state.windows);
            let list_w = (windows.clipboard_width * scale).round() as i32;
            let list_x = if windows.clipboard_detail_side == ClipboardDetailSide::Left
                && windows.right_extent > 0.5
            {
                (windows.right_extent * scale).round() as i32
            } else {
                0
            };
            (list_x, list_w)
        };
        platform::cursor_inside_window_subrect(&window, list_x_phys, list_w_phys)
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    {
        let _ = app;
        true
    }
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
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        sync_settings_child_webview(app, window, None);
        platform::install_settings_drop_targets(app, window);
    }
    window.show().map_err(|_| "window_show")?;
    #[cfg(feature = "ui-tests")]
    if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
        return emit_state(app);
    }
    window.set_focus().map_err(|_| "window_focus")?;
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    platform::activate_window_foreground(window);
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

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn compute_windows_top_anchored_y(
    current_y: i32,
    target_outer_h: i32,
    work_top: i32,
    work_bottom: i32,
    margin_phys: i32,
) -> i32 {
    let min_y = work_top + margin_phys;
    let max_bottom = work_bottom - margin_phys;
    let mut next_y = current_y;
    if next_y + target_outer_h > max_bottom {
        next_y = (max_bottom - target_outer_h).max(min_y);
    }
    if next_y < min_y {
        next_y = min_y;
    }
    next_y
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn apply_windows_settings_height(
    app: &AppHandle,
    height: f64,
    center_if_hidden: bool,
    animated: bool,
) {
    let revision = cancel_settings_height_animation();
    let Some(window) = app.get_window("settings") else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten());
    let visible_logical = monitor
        .as_ref()
        .map(|m| m.work_area().size.to_logical::<f64>(scale));
    let width = match visible_logical.map(|s| s.width) {
        Some(w) if w.is_finite() && w > 0.0 => (w - 40.0).clamp(540.0, 580.0).floor(),
        _ => 580.0,
    };
    let max_h = match visible_logical.map(|s| s.height) {
        Some(h) if h.is_finite() && h > 0.0 => (h - 40.0).max(460.0).floor(),
        _ => 840.0,
    };
    let clamped_h = height.ceil().clamp(460.0, max_h);
    let visible = window.is_visible().unwrap_or(false);
    if !animated || !visible || platform::reduce_motion() {
        let _ = window.set_size(LogicalSize::new(width, clamped_h));
        sync_settings_child_webview(app, &window, None);
        if center_if_hidden && !visible {
            let _ = window.center();
        }
        return;
    }

    let (Ok(pos_phys), Ok(inner_phys), Ok(outer_phys)) = (
        window.outer_position(),
        window.inner_size(),
        window.outer_size(),
    ) else {
        let _ = window.set_size(LogicalSize::new(width, clamped_h));
        sync_settings_child_webview(app, &window, None);
        return;
    };

    let extra_h = outer_phys.height as i32 - inner_phys.height as i32;
    let start_outer_h = outer_phys.height as i32;
    let target_inner_h = (clamped_h * scale).round() as i32;
    let target_outer_h = target_inner_h + extra_h;
    let start_y = pos_phys.y;
    let target_y = if let Some(mon) = monitor.as_ref() {
        let work = mon.work_area();
        let margin = (8.0 * scale).round() as i32;
        compute_windows_top_anchored_y(
            start_y,
            target_outer_h,
            work.position.y,
            work.position.y + work.size.height as i32,
            margin,
        )
    } else {
        start_y
    };

    if (target_outer_h - start_outer_h).abs() <= 1 && (target_y - start_y).abs() <= 1 {
        sync_settings_child_webview(app, &window, None);
        return;
    }

    // Anchor child WebView2 directly to `target_inner_h` at frame 0 (matching macOS
    // `windows/presentation.rs:565`): growing pages paint full height immediately, while
    // shrinking pages (e.g. centered About) lay out at final height immediately without
    // jumping on the final frame; the host HWND `--s-page-bg` brush fills the shrinking tail.
    sync_settings_child_webview(app, &window, Some(target_inner_h));
    SETTINGS_HEIGHT_ANIMATING.store(true, Ordering::SeqCst);

    let outer_w = outer_phys.width as i32;
    let x = pos_phys.x;
    let app_handle = app.clone();
    let _ = std::thread::Builder::new()
        .name("nami-settings-height".into())
        .spawn(move || {
            let began = std::time::Instant::now();
            let mut last_step = std::time::Instant::now();
            loop {
                platform::wait_vsync_frame();
                if SETTINGS_HEIGHT_ANIM_REV.load(Ordering::SeqCst) != revision {
                    return;
                }
                let elapsed = began.elapsed().as_secs_f64();
                if !should_step_windows_motion(
                    elapsed,
                    SETTINGS_HEIGHT_ANIM_DURATION,
                    last_step.elapsed().as_secs_f64(),
                ) {
                    continue;
                }
                last_step = std::time::Instant::now();
                let t = (elapsed / SETTINGS_HEIGHT_ANIM_DURATION).clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - t).powi(4);
                let cur_h = (f64::from(start_outer_h)
                    + f64::from(target_outer_h - start_outer_h) * ease)
                    .round() as i32;
                let cur_y =
                    (f64::from(start_y) + f64::from(target_y - start_y) * ease).round() as i32;
                let finished = t >= 1.0
                    || ((cur_h - target_outer_h).abs() <= 1 && (cur_y - target_y).abs() <= 1);
                let apply_h = if finished { target_outer_h } else { cur_h };
                let apply_y = if finished { target_y } else { cur_y };

                let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel::<()>(1);
                let main_app = app_handle.clone();
                if app_handle
                    .run_on_main_thread(move || {
                        if SETTINGS_HEIGHT_ANIM_REV.load(Ordering::SeqCst) == revision {
                            if let Some(win) = main_app.get_window("settings") {
                                if win.is_visible().unwrap_or(false) {
                                    platform::set_window_frame_atomic(
                                        &win, x, apply_y, outer_w, apply_h,
                                    );
                                }
                                if finished {
                                    SETTINGS_HEIGHT_ANIMATING.store(false, Ordering::SeqCst);
                                    sync_settings_child_webview(&main_app, &win, None);
                                }
                            } else if finished {
                                SETTINGS_HEIGHT_ANIMATING.store(false, Ordering::SeqCst);
                            }
                        }
                        let _ = ack_tx.send(());
                    })
                    .is_err()
                {
                    if SETTINGS_HEIGHT_ANIM_REV.load(Ordering::SeqCst) == revision {
                        SETTINGS_HEIGHT_ANIMATING.store(false, Ordering::SeqCst);
                    }
                    return;
                }
                let _ = ack_rx.recv_timeout(std::time::Duration::from_millis(120));
                if finished {
                    return;
                }
            }
        });
}

#[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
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
        #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
        apply_windows_settings_height(&handle, height, false, true);
        #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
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
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            apply_windows_settings_height(&handle, h, true, false);
            #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
            apply_portable_settings_height(&handle, h, true);
        });
    }
    present_settings_on_main(app)
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn resume_windows_clipboard_surface(app: &AppHandle, window: &Window) {
    cancel_windows_idle_reclaim(app);
    set_webview_suspended(app, "clipboard", false);
    sync_clipboard_stage_webview(app, window);
    sync_clipboard_wallpaper(app, window);
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn present_clipboard_window(app: &AppHandle, window: &Window) -> Result<(), String> {
    resume_windows_clipboard_surface(app, window);
    window.show().map_err(|_| "window_show")?;
    #[cfg(feature = "ui-tests")]
    if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
        return Ok(());
    }
    window.set_focus().map_err(|_| "window_focus")?;
    platform::activate_window_foreground(window);
    if let Some(view) = app.get_webview("clipboard") {
        view.set_focus().map_err(|_| "window_focus")?;
    }
    Ok(())
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn present_clipboard_on_main(app: &AppHandle) -> Result<(), String> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if !handle.state::<AppState>().clipboard_can_present() {
            return;
        }
        if let Some(window) = handle.get_window("clipboard") {
            let _ = present_clipboard_window(&handle, &window);
        }
    })
    .map_err(|_| "window_show".to_owned())
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn schedule_clipboard_presentation(app: &AppHandle, window: &Window) -> Result<(), String> {
    let state = app.state::<AppState>();
    let already_ready =
        state.clipboard_ready.load(Ordering::SeqCst) || window.is_visible().unwrap_or(false);
    if already_ready {
        state.clipboard_pending_show.store(false, Ordering::SeqCst);
        state
            .clipboard_show_generation
            .fetch_add(1, Ordering::SeqCst);
        return present_clipboard_window(app, window);
    }
    state.clipboard_pending_show.store(true, Ordering::SeqCst);
    let generation = state
        .clipboard_show_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    if state.clipboard_ready.load(Ordering::SeqCst)
        && state.clipboard_pending_show.swap(false, Ordering::SeqCst)
    {
        state
            .clipboard_show_generation
            .fetch_add(1, Ordering::SeqCst);
        return present_clipboard_window(app, window);
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(
            CLIPBOARD_READY_FALLBACK_MS,
        ))
        .await;
        let state = handle.state::<AppState>();
        if state.clipboard_show_generation.load(Ordering::SeqCst) != generation
            || !state.clipboard_can_present()
            || !state.clipboard_pending_show.swap(false, Ordering::SeqCst)
        {
            return;
        }
        let _ = present_clipboard_on_main(&handle);
    });
    Ok(())
}

pub fn mark_clipboard_ready(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if !state.clipboard_can_present() {
        return Ok(());
    }
    state.clipboard_ready.store(true, Ordering::SeqCst);
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        if !state.clipboard_pending_show.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        state
            .clipboard_show_generation
            .fetch_add(1, Ordering::SeqCst);
        present_clipboard_on_main(app)
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    {
        state.cancel_clipboard_pending_show();
        Ok(())
    }
}

pub fn resume_navigation(app: &AppHandle, target: &str) -> Result<(), String> {
    show_entry(app, target, false)
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
fn defer_windows_reopen_if_destroying(
    app: &AppHandle,
    label: &str,
    destroying: &AtomicBool,
    reopen_pending: &AtomicBool,
) -> bool {
    if let Some(existing) = app.get_window(label) {
        if destroying.load(Ordering::SeqCst) || existing.is_visible().is_err() {
            reopen_pending.store(true, Ordering::SeqCst);
            return true;
        }
    } else {
        destroying.store(false, Ordering::SeqCst);
    }
    reopen_pending.store(false, Ordering::SeqCst);
    false
}

fn show_entry(app: &AppHandle, target: &str, capture: bool) -> Result<(), String> {
    if !["translation", "clipboard", "settings"].contains(&target) {
        return Err("invalid_argument".into());
    }
    app.state::<AppState>().capture_suspend.resume();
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
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if target == "clipboard" || target == "translation" {
        let target_kind = if target == "translation" {
            nami::model::WindowKind::Translation
        } else {
            nami::model::WindowKind::Clipboard
        };
        let state = app.state::<AppState>();
        // Capture placement anchor BEFORE creating/revealing any new window so caret/mouse
        // queries always observe the user's current foreground application (matching macOS).
        state.capture_pending_window_anchor(app, target_kind, false);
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
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        cancel_windows_idle_reclaim(app);
        if target == "translation" {
            cancel_windows_translation_idle(app);
        }
        let state = app.state::<AppState>();
        if target == "clipboard"
            && defer_windows_reopen_if_destroying(
                app,
                "clipboard",
                &state.clipboard_destroying,
                &state.clipboard_reopen_pending,
            )
        {
            return Ok(());
        }
        if target == "translation"
            && defer_windows_reopen_if_destroying(
                app,
                "translation",
                &state.translation_destroying,
                &state.translation_reopen_pending,
            )
        {
            return Ok(());
        }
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
    if target == "clipboard" {
        app_state.capture_suspend.request_poll();
    }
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
        let mut target_logical_w = target_logical_w;
        let mut target_logical_h = target_logical_h;
        let mode = app_state.window_position_mode_for(target_kind);
        let pending_anchor =
            nami::lock_or_recover(&app_state.pending_window_anchor).take(target_kind, mode);
        let saved = nami::lock_or_recover(&app_state.window_position_memory).origin(target_kind);
        let fallback_scale = window.scale_factor().unwrap_or(1.0);
        // Resolve target monitor from saved window CENTER (matching macOS) or anchor reference,
        // then query THAT monitor's true DPI via `GetDpiForMonitor` (instead of old monitor DPI).
        let saved_center = saved.map(|origin| nami::model::ScreenPoint {
            x: origin.x + (target_logical_w * fallback_scale) * 0.5,
            y: origin.y + (target_logical_h * fallback_scale) * 0.5,
        });
        let saved_frame = saved_center.and_then(platform::visible_frame_for_point);
        let anchor = pending_anchor.or_else(|| platform::capture_window_anchor(mode));
        let target_monitor_pt = if mode == nami::model::WindowPositionMode::LastPosition {
            saved_center.or_else(|| {
                anchor.map(|a| nami::model::ScreenPoint {
                    x: a.visible_frame.x + a.visible_frame.width * 0.5,
                    y: a.visible_frame.y + a.visible_frame.height * 0.5,
                })
            })
        } else {
            anchor.map(|a| {
                a.caret
                    .map(|c| nami::model::ScreenPoint { x: c.x, y: c.y })
                    .or(a.mouse)
                    .unwrap_or(nami::model::ScreenPoint {
                        x: a.visible_frame.x + a.visible_frame.width * 0.5,
                        y: a.visible_frame.y + a.visible_frame.height * 0.5,
                    })
            })
        };
        let scale = target_monitor_pt
            .and_then(platform::monitor_scale_for_point)
            .unwrap_or(fallback_scale);
        let target_work_phys = saved_frame
            .filter(|_| mode == nami::model::WindowPositionMode::LastPosition)
            .or_else(|| anchor.map(|a| a.visible_frame));
        if let Some(work_phys) = target_work_phys {
            let work_logical = ScreenRect {
                x: work_phys.x / scale,
                y: work_phys.y / scale,
                width: work_phys.width / scale,
                height: work_phys.height / scale,
            };
            let mut regions = nami::lock_or_recover(&app_state.windows);
            if target == "translation" {
                regions.clamp_standalone_translation_to_available(work_logical.width);
                target_logical_w = regions.translation_width;
                target_logical_h = regions
                    .translation_target_height()
                    .min(work_logical.height)
                    .max(regions.translation_min_height());
            } else {
                regions.clamp_clipboard_detail_to_available(work_logical.width);
                target_logical_w = visible_clipboard_width(&regions);
                target_logical_h = regions.clipboard_target_height();
            }
        }
        let width_phys = (target_logical_w * scale).round();
        let height_phys = (target_logical_h * scale).round();
        let (extra_w, extra_h) = match (window.outer_size(), window.inner_size()) {
            (Ok(outer), Ok(inner)) => (
                outer.width as i32 - inner.width as i32,
                outer.height as i32 - inner.height as i32,
            ),
            _ => (0, 0),
        };
        if let Some(origin) = platform::compute_windows_top_left_origin(
            mode,
            width_phys,
            height_phys,
            scale,
            anchor,
            saved,
            saved_frame,
        ) {
            if target == "clipboard" {
                if let Some(work_phys) = target_work_phys {
                    let work_logical = ScreenRect {
                        x: work_phys.x / scale,
                        y: work_phys.y / scale,
                        width: work_phys.width / scale,
                        height: work_phys.height / scale,
                    };
                    let mut regions = nami::lock_or_recover(&app_state.windows);
                    if !regions.clipboard_detail_visible && regions.right_extent <= 0.5 {
                        regions.update_predicted_detail_side(origin.x / scale, work_logical);
                    }
                }
            }
            platform::set_window_frame_atomic(
                &window,
                origin.x.round() as i32,
                origin.y.round() as i32,
                width_phys as i32 + extra_w,
                height_phys as i32 + extra_h,
            );
        } else {
            let _ = window.center();
        }
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = (target_logical_w, target_logical_h);

    if target == "translation" {
        layout_standalone_translation_inner(app, false)?;
    } else {
        layout_clipboard_inner(app, true, false)?;
    }
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if target == "clipboard" {
        return schedule_clipboard_presentation(app, &window);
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
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    platform::activate_window_foreground(&window);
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
    let win = view.window();
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    platform::activate_window_foreground(&win);
    win.set_focus().map_err(|_| "window_focus")?;
    view.set_focus().map_err(|_| "window_focus".into())
}

pub fn focus_translation(app: &AppHandle) -> Result<(), String> {
    let view = app.get_webview("translation").ok_or("window_unavailable")?;
    let win = view.window();
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    platform::activate_window_foreground(&win);
    win.set_focus().map_err(|_| "window_focus")?;
    view.set_focus().map_err(|_| "window_focus".into())
}

pub fn reveal_clipboard_failure(app: &AppHandle) -> Result<(), String> {
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        cancel_windows_idle_reclaim(app);
        let state = app.state::<AppState>();
        if defer_windows_reopen_if_destroying(
            app,
            "clipboard",
            &state.clipboard_destroying,
            &state.clipboard_reopen_pending,
        ) {
            return Ok(());
        }
        let _ = create(app, "clipboard")?;
    }
    nami::lock_or_recover(&app.state::<AppState>().windows).show_clipboard();
    layout_clipboard_inner(app, true, false)?;
    if let Some(window) = app.get_window("clipboard") {
        #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
        resume_windows_clipboard_surface(app, &window);
        reveal_without_focus(&window)?;
    }
    Ok(())
}

pub fn hide_after_clipboard_use(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    state.clipboard_side_translation.clear();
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
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        if window.is_visible().ok() != Some(true) || !platform::primary_mouse_button_down() {
            return Ok(());
        }
        notify_window_moving(window.app_handle(), window.label());
    }
    window
        .start_dragging()
        .map_err(|_| "window_geometry".into())
}

pub fn reveal_without_focus(window: &Window) -> Result<(), String> {
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        if platform::show_window_no_activate(window) {
            return Ok(());
        }
    }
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
            if clipboard_still_visible && platform::app_is_active() {
                let _ = focus_records(app);
            }
            Ok(())
        }
        "clipboard" => {
            let state = app.state::<AppState>();
            state.operation.fetch_add(1, Ordering::SeqCst);
            state.cancel_clipboard_pending_show();
            state.clipboard_side_translation.clear();
            state.link_preview.on_clipboard_hidden();
            let translation_still_visible = {
                let mut windows = nami::lock_or_recover(&state.windows);
                windows.hide_clipboard();
                windows.standalone_translation_visible
            };
            layout_clipboard(app, true)?;
            if translation_still_visible && platform::app_is_active() {
                let _ = focus_translation(app);
            }
            Ok(())
        }
        "settings" => {
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            let _ = cancel_settings_height_animation();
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
                let _ = window.hide();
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

    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    #[test]
    fn windows_left_detail_spring_keeps_screen_origin_of_child_stage_invariant() {
        let cfg = ClipboardSpringConfig {
            start_frame: PanelFrame {
                left: 1000.0,
                clipboard: 380.0,
                right: 0.0,
            },
            start_velocity: PanelFrame::default(),
            target_frame: PanelFrame {
                left: 500.0,
                clipboard: 380.0,
                right: 500.0,
            },
            left_detail: true,
            closing: false,
            origin_y_phys: 100,
            height_logical: 640.0,
            extra_w_phys: 0,
            extra_h_phys: 0,
            list_phys: 475,        // 380 * 1.25
            full_detail_phys: 625, // 500 * 1.25
            anchor_right_phys: Some(1725),
            anchor_left_phys: None,
            scale: 1.25,
            final_min_width: 780.0,
            final_min_height: 480.0,
            final_max_width: None,
        };
        let mut expected_screen_child_x: Option<i32> = None;
        for step in 0..=20 {
            let right = f64::from(step) * 25.0;
            let frame = PanelFrame {
                left: 1000.0 - right,
                clipboard: 380.0,
                right,
            };
            let (phys_x, phys_w, _phys_h, child_x) = compute_spring_physical_geometry(&cfg, frame);
            let child_x = child_x.expect("left detail shifts child stage");
            // Right edge of top-level window stays pinned to exact physical pixel 1725.
            assert_eq!(phys_x + phys_w, 1725);
            // Screen X of child WebView2 stays invariant to the exact physical pixel.
            let screen_child_x = phys_x + child_x;
            match expected_screen_child_x {
                None => expected_screen_child_x = Some(screen_child_x),
                Some(expected) => assert_eq!(screen_child_x, expected),
            }
        }
    }

    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    #[test]
    fn windows_motion_cadence_never_downgrades_high_refresh_displays_below_60fps() {
        // 60Hz (16.67ms): steps every tick.
        assert!(should_step_windows_motion(0.05, 0.45, 1.0 / 60.0));
        // 120Hz (8.33ms): skips odd ticks, steps on 2 ticks (16.67ms = 60fps).
        assert!(!should_step_windows_motion(0.05, 0.45, 1.0 / 120.0));
        assert!(should_step_windows_motion(0.05, 0.45, 2.0 / 120.0));
        // 144Hz (6.94ms): skips 1 tick, steps on 2 ticks (13.89ms = 72fps, NOT 48fps).
        assert!(!should_step_windows_motion(0.05, 0.45, 1.0 / 144.0));
        assert!(should_step_windows_motion(0.05, 0.45, 2.0 / 144.0));
        // 165Hz (6.06ms): skips 1 tick, steps on 2 ticks (12.12ms = 82.5fps).
        assert!(!should_step_windows_motion(0.05, 0.45, 1.0 / 165.0));
        assert!(should_step_windows_motion(0.05, 0.45, 2.0 / 165.0));
        // 240Hz (4.17ms): skips 1-2 ticks, steps on 3 ticks (12.50ms = 80fps).
        assert!(!should_step_windows_motion(0.05, 0.45, 2.0 / 240.0));
        assert!(should_step_windows_motion(0.05, 0.45, 3.0 / 240.0));
        // Final settle frame always steps immediately.
        assert!(should_step_windows_motion(0.45, 0.45, 0.001));
    }

    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    #[test]
    fn windows_settings_top_anchored_y_clamps_above_taskbar() {
        assert_eq!(compute_windows_top_anchored_y(120, 600, 0, 1040, 10), 120);
        // Tall Appearance page expanding near bottom nudges up to fit inside work area.
        assert_eq!(compute_windows_top_anchored_y(400, 800, 0, 1040, 10), 230);
        // Taller than work area clamps to top margin.
        assert_eq!(compute_windows_top_anchored_y(400, 1100, 0, 1040, 10), 10);
    }
}
