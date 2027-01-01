#[allow(unused_imports)]
use super::*;

pub fn update_translation_level(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_window("clipboard") {
        sync_clipboard_level(app, &window)?;
    }
    if let Some(window) = app.get_window("translation") {
        sync_standalone_translation_level(app, &window)?;
    }
    emit_state(app)
}

fn any_floating_window_has_sheet(app: &AppHandle) -> bool {
    ["clipboard", "translation"].into_iter().any(|label| {
        app.get_window(label)
            .and_then(|window| window.ns_window().ok())
            .is_some_and(|native| unsafe {
                let sheet: *mut objc2::runtime::AnyObject =
                    objc2::msg_send![native.cast::<objc2::runtime::AnyObject>(), attachedSheet];
                !sheet.is_null()
            })
    })
}

pub fn blur_unpinned_windows(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.clipboard_dragging.load(Ordering::SeqCst)
        || state.selection_copy_busy.load(Ordering::SeqCst)
        || platform::enlarged_qr_visible()
        || any_floating_window_has_sheet(app)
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
        layout_clipboard(app, false)?;
    }
    Ok(())
}

pub(super) fn point_in_rect(point: NSPoint, rect: NSRect) -> bool {
    point.x.is_finite()
        && point.y.is_finite()
        && rect.origin.x.is_finite()
        && rect.origin.y.is_finite()
        && rect.size.width.is_finite()
        && rect.size.height.is_finite()
        && rect.size.width > 0.0
        && rect.size.height > 0.0
        && point.x >= rect.origin.x
        && point.x <= rect.origin.x + rect.size.width
        && point.y >= rect.origin.y
        && point.y <= rect.origin.y + rect.size.height
}

fn pointer_inside_clipboard_list_on_main(app: &AppHandle) -> bool {
    let Some(window) = app.get_window("clipboard") else {
        return false;
    };
    if !window.is_visible().unwrap_or(false) {
        return false;
    }
    let (Ok(native), Ok(stage)) = (window.ns_window(), clipboard_stage(&window)) else {
        return false;
    };
    let clipboard_view = stage.ivars().clipboard_view.get() as *mut AnyObject;
    if clipboard_view.is_null() {
        return false;
    }
    unsafe {
        let bounds: NSRect = objc2::msg_send![clipboard_view, bounds];
        let window_rect: NSRect = objc2::msg_send![
            clipboard_view,
            convertRect: bounds,
            toView: std::ptr::null::<AnyObject>()
        ];
        let screen_rect: NSRect =
            objc2::msg_send![native.cast::<AnyObject>(), convertRectToScreen: window_rect];
        let mouse: NSPoint = objc2::msg_send![objc2::class!(NSEvent), mouseLocation];
        point_in_rect(mouse, screen_rect)
    }
}

pub fn pointer_inside_clipboard_list(app: &AppHandle) -> bool {
    if objc2::MainThreadMarker::new().is_some() {
        return pointer_inside_clipboard_list_on_main(app);
    }
    let handle = app.clone();
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    if app
        .run_on_main_thread(move || {
            let _ = send.send(pointer_inside_clipboard_list_on_main(&handle));
        })
        .is_err()
    {
        return false;
    }
    receive.recv().unwrap_or(false)
}

pub fn toggle_record_details(app: &AppHandle, record_id: Option<String>) -> Result<(), String> {
    let invalidate_preview = {
        let state = app.state::<AppState>();
        let mut regions = nami::lock_or_recover(&state.windows);
        let before_visible = regions.clipboard_detail_visible;
        let before_id = regions.clipboard_detail_id.clone();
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
        !regions.clipboard_detail_visible
            || before_visible != regions.clipboard_detail_visible
            || before_id != regions.clipboard_detail_id
    };
    if invalidate_preview {
        app.state::<AppState>()
            .enlarged_preview_operation
            .fetch_add(1, Ordering::SeqCst);
        if platform::enlarged_qr_visible() {
            let _ = app.run_on_main_thread(platform::hide_enlarged_qr);
        }
    }
    apply_clipboard(app)
}

pub fn open_clipboard_translation(app: &AppHandle, record_id: String) -> Result<(), String> {
    nami::lock_or_recover(&app.state::<AppState>().windows).open_clipboard_translation(record_id);
    apply_clipboard(app)
}

#[cfg(feature = "ui-tests")]
pub fn close_clipboard_translation(app: &AppHandle) -> Result<(), String> {
    nami::lock_or_recover(&app.state::<AppState>().windows).close_clipboard_translation();
    emit_state(app)
}

pub fn show(app: &AppHandle, target: &str) -> Result<(), String> {
    app.state::<AppState>().capture_suspend.resume();
    show_entry(app, target, true)
}

#[cfg(not(feature = "ui-tests"))]
static SETTINGS_REGULAR_POLICY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(super) fn sync_settings_activation_policy(app: &AppHandle, regular: bool) {
    #[cfg(not(feature = "ui-tests"))]
    if SETTINGS_REGULAR_POLICY.load(Ordering::SeqCst) != regular {
        let policy = if regular {
            tauri::ActivationPolicy::Regular
        } else {
            tauri::ActivationPolicy::Accessory
        };
        if app.set_activation_policy(policy).is_ok() {
            SETTINGS_REGULAR_POLICY.store(regular, Ordering::SeqCst);
        }
    }
    #[cfg(feature = "ui-tests")]
    let _ = (app, regular);
}

fn present_settings_window(app: &AppHandle, window: &Window) -> Result<(), String> {
    let _ = blur_unpinned_windows(app);
    // Switch to Regular activation policy while Settings is open (matching EcoPaste / native
    // macOS menu-bar apps) so closing System Settings or TCC alerts hands focus directly back
    // to Nami's Settings window without flashing behind unrelated apps.
    sync_settings_activation_policy(app, true);
    if window.show().is_err() {
        sync_settings_activation_policy(app, false);
        return Err("window_show".into());
    }
    window.set_focus().map_err(|_| "window_focus")?;
    activate_application();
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

pub(super) const SETTINGS_HEIGHT_ANIM_DURATION: f64 = 0.24;
const SETTINGS_HEIGHT_ANIM_MAX_FPS: f64 = 120.0;

static SETTINGS_HEIGHT_ANIM_REV: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

thread_local! {
    static SETTINGS_HEIGHT_LINK: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

pub(super) fn cancel_settings_height_animation() -> u64 {
    let rev = SETTINGS_HEIGHT_ANIM_REV
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1);
    if objc2::MainThreadMarker::new().is_some() {
        if let Some(link) = SETTINGS_HEIGHT_LINK.with(|slot| slot.borrow_mut().take()) {
            unsafe {
                let _: () = objc2::msg_send![&*link, invalidate];
            }
        }
    }
    rev
}

fn clear_settings_height_link(link: *mut AnyObject) {
    SETTINGS_HEIGHT_LINK.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard
            .as_ref()
            .is_some_and(|existing| Retained::as_ptr(existing) == link.cast_const())
        {
            *guard = None;
        }
    });
}

pub(super) fn interpolate_settings_frame(
    start: NSRect,
    target: NSRect,
    elapsed: f64,
) -> (NSRect, bool) {
    if elapsed >= SETTINGS_HEIGHT_ANIM_DURATION
        || ((target.size.height - start.size.height).abs() < 0.5
            && (target.origin.y - start.origin.y).abs() < 0.5)
    {
        return (target, true);
    }
    let t = (elapsed / SETTINGS_HEIGHT_ANIM_DURATION).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(4);
    let height = (start.size.height + (target.size.height - start.size.height) * ease).round();
    let start_top = start.origin.y + start.size.height;
    let target_top = target.origin.y + target.size.height;
    let top = (start_top + (target_top - start_top) * ease).round();
    let y = top - height;
    if (height - target.size.height).abs() < 0.5 && (y - target.origin.y).abs() < 0.5 {
        return (target, true);
    }
    (
        NSRect::new(
            NSPoint::new(target.origin.x, y),
            NSSize::new(target.size.width, height),
        ),
        false,
    )
}

pub(super) const NS_VIEW_WIDTH_SIZABLE: usize = 1 << 1;
pub(super) const NS_VIEW_MIN_Y_MARGIN: usize = 1 << 3;
const NS_VIEW_HEIGHT_SIZABLE: usize = 1 << 4;
pub(super) const NS_VIEW_MAX_Y_MARGIN: usize = 1 << 5;
const NS_VIEW_FULL_SIZABLE_MASK: usize = NS_VIEW_WIDTH_SIZABLE | NS_VIEW_HEIGHT_SIZABLE;

pub(super) fn top_pinned_webview_autoresizing_mask(flipped: bool) -> usize {
    if flipped {
        NS_VIEW_WIDTH_SIZABLE | NS_VIEW_MAX_Y_MARGIN
    } else {
        NS_VIEW_WIDTH_SIZABLE | NS_VIEW_MIN_Y_MARGIN
    }
}

pub(super) fn compute_top_pinned_webview_frame(
    super_bounds: NSRect,
    target_content_height: f64,
    flipped: bool,
) -> NSRect {
    let height = target_content_height.max(1.0);
    let y = if flipped {
        super_bounds.origin.y
    } else {
        super_bounds.origin.y + super_bounds.size.height - height
    };
    NSRect::new(
        NSPoint::new(super_bounds.origin.x, y),
        NSSize::new(super_bounds.size.width, height),
    )
}

fn settings_webview_for_height_animation(
    app: &AppHandle,
) -> Option<(*mut AnyObject, *mut AnyObject)> {
    let state = app.state::<AppState>();
    if state.settings_destroying.load(Ordering::SeqCst) {
        return None;
    }
    let wk = state.settings_wk_view.load(Ordering::SeqCst) as *mut AnyObject;
    if wk.is_null() {
        return None;
    }
    let superview: *mut AnyObject = unsafe { objc2::msg_send![wk, superview] };
    if superview.is_null() {
        return None;
    }
    Some((wk, superview))
}

fn prepare_settings_webview_for_height_animation(app: &AppHandle, target_content_height: f64) {
    let Some((wk, superview)) = settings_webview_for_height_animation(app) else {
        return;
    };
    unsafe {
        without_ca_actions(|| {
            let super_bounds: NSRect = objc2::msg_send![superview, bounds];
            let flipped: bool = objc2::msg_send![superview, isFlipped];
            let _: () = objc2::msg_send![wk, setAutoresizingMask: top_pinned_webview_autoresizing_mask(flipped)];
            let pinned =
                compute_top_pinned_webview_frame(super_bounds, target_content_height, flipped);
            let current: NSRect = objc2::msg_send![wk, frame];
            if current != pinned {
                let _: () = objc2::msg_send![wk, setFrame: pinned];
            }
        });
    }
}

fn restore_settings_webview_after_height_animation(app: &AppHandle) {
    let Some((wk, superview)) = settings_webview_for_height_animation(app) else {
        return;
    };
    unsafe {
        without_ca_actions(|| {
            let _: () = objc2::msg_send![wk, setAutoresizingMask: NS_VIEW_FULL_SIZABLE_MASK];
            let super_bounds: NSRect = objc2::msg_send![superview, bounds];
            let current: NSRect = objc2::msg_send![wk, frame];
            if (current.origin.x - super_bounds.origin.x).abs() >= 0.5
                || (current.origin.y - super_bounds.origin.y).abs() >= 0.5
                || (current.size.width - super_bounds.size.width).abs() >= 0.5
                || (current.size.height - super_bounds.size.height).abs() >= 0.5
            {
                let _: () = objc2::msg_send![wk, setFrame: super_bounds];
            }
        });
    }
}

fn apply_settings_frame_rect(window: &Window, rect: NSRect, finished: bool) {
    let Ok(native) = window.ns_window() else {
        return;
    };
    unsafe {
        without_ca_actions(|| {
            let native = native.cast::<AnyObject>();
            let current: NSRect = objc2::msg_send![native, frame];
            if current != rect {
                // Always pass `display: false` to avoid TaoView drawRect / HANDLER.callback deadlocks.
                let _: () = objc2::msg_send![native, setFrame: rect, display: false];
            }
        });
    }
    if finished {
        invalidate_shadow(window);
    }
}

fn step_settings_height_animation(
    app: &AppHandle,
    window: &Window,
    start: NSRect,
    target: NSRect,
    revision: u64,
    elapsed: f64,
) -> bool {
    if SETTINGS_HEIGHT_ANIM_REV.load(Ordering::SeqCst) != revision
        || !app.state::<AppState>().settings_can_present()
    {
        return false;
    }
    if !window.is_visible().unwrap_or(false) {
        restore_settings_webview_after_height_animation(app);
        return false;
    }
    let (rect, finished) = interpolate_settings_frame(start, target, elapsed);
    apply_settings_frame_rect(window, rect, finished);
    if finished {
        restore_settings_webview_after_height_animation(app);
    }
    !finished
}

struct SettingsHeightDriverState {
    app: AppHandle,
    window: Window,
    start: NSRect,
    target: NSRect,
    revision: u64,
    began: std::time::Instant,
}

objc2::define_class!(
    #[unsafe(super = objc2_foundation::NSObject)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = SettingsHeightDriverState]
    struct SettingsHeightDisplayLinkTarget;

    impl SettingsHeightDisplayLinkTarget {
        #[unsafe(method(step:))]
        fn step(&self, link: *mut AnyObject) {
            let driver = self.ivars();
            let elapsed = driver.began.elapsed().as_secs_f64();
            if !step_settings_height_animation(
                &driver.app,
                &driver.window,
                driver.start,
                driver.target,
                driver.revision,
                elapsed,
            ) {
                clear_settings_height_link(link);
                unsafe {
                    let _: () = objc2::msg_send![link, invalidate];
                }
            }
        }
    }
);

fn start_settings_height_display_link(
    native: *mut std::ffi::c_void,
    state: SettingsHeightDriverState,
) -> bool {
    let Some(marker) = objc2::MainThreadMarker::new() else {
        return false;
    };
    let native_obj = native.cast::<AnyObject>();
    let supported: bool = unsafe {
        objc2::msg_send![native_obj, respondsToSelector: objc2::sel!(displayLinkWithTarget:selector:)]
    };
    if !supported {
        return false;
    }
    let driver = SettingsHeightDisplayLinkTarget::alloc(marker).set_ivars(state);
    let driver: Retained<SettingsHeightDisplayLinkTarget> =
        unsafe { objc2::msg_send![super(driver), init] };
    let link: Option<Retained<AnyObject>> = unsafe {
        objc2::msg_send![native_obj, displayLinkWithTarget: &*driver, selector: objc2::sel!(step:)]
    };
    let Some(link) = link else {
        return false;
    };
    unsafe {
        if objc2::msg_send![&*link, respondsToSelector: objc2::sel!(setPreferredFrameRateRange:)] {
            let range = CAFrameRateRange {
                minimum: 30.0,
                maximum: SETTINGS_HEIGHT_ANIM_MAX_FPS as f32,
                preferred: SETTINGS_HEIGHT_ANIM_MAX_FPS as f32,
            };
            let _: () = objc2::msg_send![&*link, setPreferredFrameRateRange: range];
        }
        let run_loop: *mut AnyObject = objc2::msg_send![objc2::class!(NSRunLoop), mainRunLoop];
        let _: () = objc2::msg_send![
            &*link,
            addToRunLoop: run_loop,
            forMode: NSRunLoopCommonModes
        ];
    }
    SETTINGS_HEIGHT_LINK.with(|slot| {
        if let Some(old) = slot.borrow_mut().replace(link) {
            unsafe {
                let _: () = objc2::msg_send![&*old, invalidate];
            }
        }
    });
    true
}

fn apply_settings_height_on_main(
    app: &AppHandle,
    height: f64,
    center_if_hidden: bool,
    animated: bool,
) -> Result<(), String> {
    if !height.is_finite() || height <= 0.0 {
        return Err("invalid_argument".into());
    }
    if !app.state::<AppState>().settings_can_present() {
        return Ok(());
    }
    let revision = cancel_settings_height_animation();
    let Some(window) = app.get_window("settings") else {
        return Ok(());
    };
    let visible_height = platform::window_screen_visible_frame(&window)
        .map(|f| f.height)
        .or_else(|| primary_monitor_visible_size(app).map(|(_, h)| h));
    let clamped = resolve_settings_target_height(height, visible_height);
    let visible = window.is_visible().unwrap_or(false);
    if let Ok(native) = window.ns_window() {
        let (current, next, chrome_h, refresh_rate) = unsafe {
            let native = native.cast::<AnyObject>();
            let current: NSRect = objc2::msg_send![native, frame];
            let content_rect: NSRect = objc2::msg_send![native, contentRectForFrameRect: current];
            let chrome_h = (current.size.height - content_rect.size.height).max(0.0);
            let target_frame_h = clamped + chrome_h;
            let screen: *mut AnyObject = objc2::msg_send![native, screen];
            let visible_ns: Option<NSRect> =
                (!screen.is_null()).then(|| objc2::msg_send![screen, visibleFrame]);
            let fps = if screen.is_null() {
                60.0
            } else {
                let raw: isize = objc2::msg_send![screen, maximumFramesPerSecond];
                if raw > 0 {
                    (raw as f64).clamp(30.0, SETTINGS_HEIGHT_ANIM_MAX_FPS)
                } else {
                    60.0
                }
            };
            let next = compute_top_anchored_frame(current, target_frame_h, visible_ns);
            (current, next, chrome_h, fps)
        };
        if let Some(target) = next {
            if !animated || !visible {
                restore_settings_webview_after_height_animation(app);
                apply_settings_frame_rect(&window, target, true);
                restore_settings_webview_after_height_animation(app);
            } else {
                let target_content_h = (target.size.height - chrome_h).max(1.0);
                prepare_settings_webview_for_height_animation(app, target_content_h);
                let period = std::time::Duration::from_secs_f64(
                    1.0 / refresh_rate.min(SETTINGS_HEIGHT_ANIM_MAX_FPS),
                );
                let began = std::time::Instant::now() - period;
                if step_settings_height_animation(
                    app,
                    &window,
                    current,
                    target,
                    revision,
                    period.as_secs_f64(),
                ) {
                    let started_display_link = start_settings_height_display_link(
                        native,
                        SettingsHeightDriverState {
                            app: app.clone(),
                            window: window.clone(),
                            start: current,
                            target,
                            revision,
                            began,
                        },
                    );
                    if !started_display_link {
                        let owned = app.clone();
                        let owned_window = window.clone();
                        let next_tick = std::time::Instant::now() + period;
                        tauri::async_runtime::spawn(async move {
                            let mut ticks = tokio::time::interval_at(next_tick.into(), period);
                            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                            loop {
                                ticks.tick().await;
                                if SETTINGS_HEIGHT_ANIM_REV.load(Ordering::SeqCst) != revision {
                                    break;
                                }
                                let step_app = owned.clone();
                                let step_window = owned_window.clone();
                                let (send, receive) = tokio::sync::oneshot::channel();
                                if owned
                                    .run_on_main_thread(move || {
                                        let _ = send.send(step_settings_height_animation(
                                            &step_app,
                                            &step_window,
                                            current,
                                            target,
                                            revision,
                                            began.elapsed().as_secs_f64(),
                                        ));
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                                if !matches!(receive.await, Ok(true)) {
                                    break;
                                }
                            }
                        });
                    }
                }
            }
        } else {
            restore_settings_webview_after_height_animation(app);
        }
    }
    if center_if_hidden && !visible {
        let _ = window.center();
    }
    Ok(())
}

pub fn resize_settings_height(app: &AppHandle, height: f64) -> Result<(), String> {
    if !height.is_finite() || height <= 0.0 {
        return Err("invalid_argument".into());
    }
    if !app.state::<AppState>().settings_can_present() {
        return Ok(());
    }
    if objc2::MainThreadMarker::new().is_some() {
        return apply_settings_height_on_main(app, height, false, true);
    }
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = apply_settings_height_on_main(&handle, height, false, true);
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
    if objc2::MainThreadMarker::new().is_some() {
        if let Some(h) = valid_height {
            let _ = apply_settings_height_on_main(app, h, true, false);
        }
        if let Some(window) = app.get_window("settings") {
            return present_settings_window(app, &window);
        }
        return Ok(());
    }
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if !handle.state::<AppState>().settings_can_present() {
            return;
        }
        if let Some(h) = valid_height {
            let _ = apply_settings_height_on_main(&handle, h, true, false);
        }
        if let Some(window) = handle.get_window("settings") {
            let _ = present_settings_window(&handle, &window);
        }
    })
    .map_err(|_| "window_show".to_owned())
}

fn present_clipboard_window(app: &AppHandle, window: &Window) -> Result<(), String> {
    ensure_wallpaper_surface_loaded(window);
    window.show().map_err(|_| "window_show")?;
    window.set_focus().map_err(|_| "window_focus")?;
    activate_application();
    sync_deferred_unhide_clipboard(app)?;
    if let Some(view) = app.get_webview("clipboard") {
        view.set_focus().map_err(|_| "window_focus")?;
    }
    Ok(())
}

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

fn schedule_clipboard_presentation(
    app: &AppHandle,
    window: &Window,
    existed: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let already_ready = existed
        && (state.clipboard_ready.load(Ordering::SeqCst) || window.is_visible().unwrap_or(false));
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
    if !state.clipboard_pending_show.swap(false, Ordering::SeqCst) {
        return Ok(());
    }
    state
        .clipboard_show_generation
        .fetch_add(1, Ordering::SeqCst);
    if objc2::MainThreadMarker::new().is_some() {
        if let Some(window) = app.get_window("clipboard") {
            return present_clipboard_window(app, &window);
        }
        return Ok(());
    }
    present_clipboard_on_main(app)
}

pub fn resume_navigation(app: &AppHandle, target: &str) -> Result<(), String> {
    show_entry(app, target, false)
}

fn show_entry(app: &AppHandle, target: &str, capture: bool) -> Result<(), String> {
    if !["translation", "clipboard", "settings"].contains(&target) {
        return Err("invalid_argument".into());
    }
    if target != "settings" {
        let target_kind = if target == "translation" {
            nami::model::WindowKind::Translation
        } else {
            nami::model::WindowKind::Clipboard
        };
        app.state::<AppState>()
            .capture_pending_window_anchor(app, target_kind, false);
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
    let _ = cancel_idle_memory_reclaim(app);
    let state = app.state::<AppState>();
    if target == "settings" {
        if defer_reopen_if_destroying(
            app,
            "settings",
            &state.settings_destroying,
            &state.settings_reopen_pending,
        ) {
            return Ok(());
        }
        if app.get_window("settings").is_some() {
            // Cancel any in-flight graceful close request before bringing Settings to front.
            state
                .settings_close_generation
                .fetch_add(1, Ordering::SeqCst);
            state.settings_closing.store(false, Ordering::SeqCst);
        }
    } else if target == "clipboard" {
        if defer_reopen_if_destroying(
            app,
            "clipboard",
            &state.clipboard_destroying,
            &state.clipboard_reopen_pending,
        ) {
            return Ok(());
        }
    } else if target == "translation" {
        let _ = cancel_translation_idle_destroy(app);
        if defer_reopen_if_destroying(
            app,
            "translation",
            &state.translation_destroying,
            &state.translation_reopen_pending,
        ) {
            return Ok(());
        }
    }
    if target == "clipboard" && state.clipboard_enabled.load(Ordering::SeqCst) {
        state.capture_suspend.request_poll();
    }
    let settings_existed = target == "settings" && app.get_window("settings").is_some();
    let clipboard_existed = target == "clipboard" && app.get_window("clipboard").is_some();
    let window = create(app, target)?;
    if target == "settings" {
        return schedule_settings_presentation(app, &window, settings_existed);
    }
    let defer_unhide = !window.is_visible().map_err(|_| "window_geometry")?;
    if target == "clipboard" {
        {
            let mut regions = nami::lock_or_recover(&state.windows);
            regions.show_clipboard();
            regions.records_focus += 1;
        }
        let clipboard_already_ready =
            clipboard_existed && (state.clipboard_ready.load(Ordering::SeqCst) || !defer_unhide);
        if !clipboard_already_ready {
            // Position the hidden NSWindow and unhide the WKWebView offscreen so WebKit
            // finishes initial layout and first paint before the window is ordered front.
            layout_clipboard_with_visibility(app, false, true)?;
            return schedule_clipboard_presentation(app, &window, clipboard_existed);
        }
        // Defer unhiding child WKWebViews until after NSWindow is ordered front so WebKit's
        // viewDidUnhide observes a visible window and reliably resumes document visibility / rAF.
        layout_clipboard_with_visibility(app, !defer_unhide, !defer_unhide)?;
    } else if target == "translation" {
        nami::lock_or_recover(&state.windows).summon_standalone_translation();
        layout_standalone_translation_with_visibility(app, !defer_unhide)?;
    }
    if target == "clipboard" || target == "translation" {
        ensure_wallpaper_surface_loaded(&window);
    }
    window.show().map_err(|_| "window_show")?;
    window.set_focus().map_err(|_| "window_focus")?;
    activate_application();
    if defer_unhide {
        if target == "clipboard" {
            sync_deferred_unhide_clipboard(app)?;
        } else if target == "translation" {
            sync_deferred_unhide_translation(app)?;
        }
    }
    if let Some(view) = app.get_webview(target) {
        view.set_focus().map_err(|_| "window_focus")?;
    }
    Ok(())
}

#[cfg_attr(not(feature = "ui-tests"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardFocusPane {
    List,
    DetailPane,
}

#[cfg_attr(not(feature = "ui-tests"), allow(dead_code))]
pub fn clipboard_workspace_focus(app: &AppHandle) -> Option<ClipboardFocusPane> {
    let state = app.state::<AppState>();
    let regions = nami::lock_or_recover(&state.windows);
    if !regions.clipboard_visible {
        return None;
    }
    let right_pane_visible = regions.clipboard_detail_visible;
    drop(regions);
    let window = app.get_window("clipboard")?;
    let (Ok(native), Ok(stage)) = (window.ns_window(), clipboard_stage(&window)) else {
        return None;
    };
    let clipboard_view = stage.ivars().clipboard_view.get() as *mut AnyObject;
    let detail_view = stage.ivars().detail_view.get() as *mut AnyObject;
    unsafe {
        let native = native.cast::<AnyObject>();
        let application: *mut AnyObject =
            objc2::msg_send![objc2::class!(NSApplication), sharedApplication];
        let active: bool = objc2::msg_send![application, isActive];
        let key: bool = objc2::msg_send![native, isKeyWindow];
        if !active || !key {
            return None;
        }
        let responder: *mut AnyObject = objc2::msg_send![native, firstResponder];
        let is_view: bool = objc2::msg_send![responder, isKindOfClass: objc2::class!(NSView)];
        if !is_view {
            return None;
        }
        if !clipboard_view.is_null() && objc2::msg_send![responder, isDescendantOf: clipboard_view]
        {
            return Some(ClipboardFocusPane::List);
        }
        if right_pane_visible
            && !detail_view.is_null()
            && objc2::msg_send![responder, isDescendantOf: detail_view]
        {
            return Some(ClipboardFocusPane::DetailPane);
        }
        None
    }
}

#[cfg_attr(not(feature = "ui-tests"), allow(dead_code))]
pub fn clipboard_has_focus(app: &AppHandle) -> bool {
    matches!(
        clipboard_workspace_focus(app),
        Some(ClipboardFocusPane::List)
    )
}

pub fn focus_records(app: &AppHandle) -> Result<(), String> {
    focus_records_view(app, None)
}

pub fn focus_records_view(app: &AppHandle, preferred: Option<&str>) -> Result<(), String> {
    let view = preferred
        .and_then(|label| app.get_webview(label))
        .or_else(|| app.get_webview("clipboard"))
        .or_else(|| app.get_webview("clipboard-detail"))
        .ok_or("window_unavailable")?;
    view.window().set_focus().map_err(|_| "window_focus")?;
    activate_application();
    view.set_focus().map_err(|_| "window_focus".into())
}

pub fn focus_translation(app: &AppHandle) -> Result<(), String> {
    let view = app.get_webview("translation").ok_or("window_unavailable")?;
    view.window().set_focus().map_err(|_| "window_focus")?;
    activate_application();
    view.set_focus().map_err(|_| "window_focus".into())
}

pub fn reveal_clipboard_failure(app: &AppHandle) -> Result<(), String> {
    let _ = cancel_idle_memory_reclaim(app);
    let state = app.state::<AppState>();
    if defer_reopen_if_destroying(
        app,
        "clipboard",
        &state.clipboard_destroying,
        &state.clipboard_reopen_pending,
    ) {
        return Ok(());
    }
    let _ = create(app, "clipboard")?;
    nami::lock_or_recover(&app.state::<AppState>().windows).show_clipboard();
    let defer_unhide = app
        .get_window("clipboard")
        .is_some_and(|window| !window.is_visible().unwrap_or(true));
    layout_clipboard_with_visibility(app, !defer_unhide, !defer_unhide)?;
    if let Some(window) = app.get_window("clipboard") {
        reveal_without_focus(&window)?;
    }
    if defer_unhide {
        sync_deferred_unhide_clipboard(app)?;
    }
    Ok(())
}

pub fn hide_after_clipboard_use(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    state.clipboard_side_translation.clear();
    nami::lock_or_recover(&state.windows).hide_clipboard();
    layout_clipboard(app, false)
}

pub fn hide_after_translation_use(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    state.standalone_translation.clear();
    crate::selection::clear_screenshot_session(app);
    nami::lock_or_recover(&state.windows).hide_standalone_translation();
    layout_standalone_translation(app)
}

pub(super) fn activate_application() {
    unsafe {
        let application: *mut AnyObject =
            objc2::msg_send![objc2::class!(NSApplication), sharedApplication];
        let _: () = objc2::msg_send![application, activateIgnoringOtherApps: true];
    }
}

pub(super) fn screen_point_to_window_local(screen: NSPoint, window_frame: NSRect) -> NSPoint {
    NSPoint::new(
        screen.x - window_frame.origin.x,
        screen.y - window_frame.origin.y,
    )
}

fn start_window_drag_on_main(window: &Window) -> Result<(), String> {
    if !window.is_visible().unwrap_or(false) {
        return Ok(());
    }
    if (objc2_app_kit::NSEvent::pressedMouseButtons() & 1) == 0 {
        return Ok(());
    }
    let native = window
        .ns_window()
        .map_err(|_| "window_geometry")?
        .cast::<AnyObject>();
    unsafe {
        let frame: NSRect = objc2::msg_send![native, frame];
        let window_number: isize = objc2::msg_send![native, windowNumber];
        let screen_pt = objc2_app_kit::NSEvent::mouseLocation();
        let local_pt = screen_point_to_window_local(screen_pt, frame);
        let modifiers = objc2_app_kit::NSEvent::modifierFlags_class();
        let process_info: *mut AnyObject =
            objc2::msg_send![objc2::class!(NSProcessInfo), processInfo];
        let timestamp: f64 = objc2::msg_send![process_info, systemUptime];
        if let Some(event) = objc2_app_kit::NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            objc2_app_kit::NSEventType::LeftMouseDown,
            local_pt,
            modifiers,
            timestamp,
            window_number,
            None,
            0,
            1,
            1.0_f32,
        ) {
            let _: () = objc2::msg_send![native, performWindowDragWithEvent: &*event];
        }
    }
    Ok(())
}

/// Starts a native window drag using the live cursor position converted into
/// window-local coordinates, avoiding `tao::Window::drag_window`'s stale
/// `currentEvent` / `0x15` screen-coordinate mismatch on inactive windows.
pub fn start_window_drag(window: &Window) -> Result<(), String> {
    if objc2::MainThreadMarker::new().is_some() {
        return start_window_drag_on_main(window);
    }
    let owned_window = window.clone();
    window
        .app_handle()
        .run_on_main_thread(move || {
            let _ = start_window_drag_on_main(&owned_window);
        })
        .map_err(|_| "window_geometry".to_owned())
}

pub fn reveal_without_focus(window: &Window) -> Result<(), String> {
    ensure_wallpaper_surface_loaded(window);
    let native = window.ns_window().map_err(|_| "window_show")?;
    unsafe {
        let native = native.cast::<objc2::runtime::AnyObject>();
        let _: () =
            objc2::msg_send![native, orderFront: std::ptr::null::<objc2::runtime::AnyObject>()];
    }
    Ok(())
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
            state.cancel_clipboard_pending_show();
            state.operation.fetch_add(1, Ordering::SeqCst);
            state.clipboard_side_translation.clear();
            state.link_preview.on_clipboard_hidden();
            let translation_still_visible = {
                let mut windows = nami::lock_or_recover(&state.windows);
                windows.hide_clipboard();
                windows.standalone_translation_visible
            };
            layout_clipboard(app, false)?;
            if translation_still_visible && platform::app_is_active() {
                let _ = focus_translation(app);
            }
            Ok(())
        }
        "settings" => {
            let _ = cancel_settings_height_animation();
            let state = app.state::<AppState>();
            state.reset_settings_presentation();
            state
                .settings_close_generation
                .fetch_add(1, Ordering::SeqCst);
            state.settings_closing.store(false, Ordering::SeqCst);
            crate::shortcut_capture::set_active(app, false);
            if state.shortcuts_suspended.swap(false, Ordering::SeqCst) {
                crate::sync_global_shortcuts(app);
                crate::commands::emit_clipboard_binding_changed(app);
            }
            if let Some(window) = app.get_window("settings") {
                if state.settings_destroying.swap(true, Ordering::SeqCst) {
                    return Ok(());
                }
                state.settings_wk_view.store(0, Ordering::SeqCst);
                state.settings_reopen_pending.store(false, Ordering::SeqCst);
                let other_window_alive = other_webview_window_alive(app, "settings");
                if let Some(view) = app.get_webview("settings") {
                    teardown_wkwebview_before_destroy(&view, false, !other_window_alive);
                }
                if !hide_and_destroy_window(&window, &state.settings_destroying) {
                    sync_settings_activation_policy(app, false);
                    return Err("window_hide".into());
                }
                sync_settings_activation_policy(app, false);
                if !other_window_alive {
                    platform::clear_url_cache();
                    platform::release_allocator_memory();
                } else {
                    purge_surviving_webviews_memory_cache(app, "settings");
                }
            } else {
                state.settings_destroying.store(false, Ordering::SeqCst);
                state.settings_reopen_pending.store(false, Ordering::SeqCst);
                sync_settings_activation_policy(app, false);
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
    tauri::async_runtime::spawn(async move {
        // Never force-destroy the Settings window mid-flight while a heavy storage/preview task is running.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut idle_since: Option<tokio::time::Instant> = None;
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let state = handle.state::<AppState>();
            if state.settings_close_generation.load(Ordering::SeqCst) != generation
                || !state.settings_closing.load(Ordering::SeqCst)
            {
                return;
            }
            if state.storage_task_active.load(Ordering::SeqCst) > 0
                && tokio::time::Instant::now() < deadline
            {
                idle_since = None;
                continue;
            }
            let started = *idle_since.get_or_insert_with(tokio::time::Instant::now);
            if started.elapsed() >= std::time::Duration::from_millis(1200)
                || tokio::time::Instant::now() >= deadline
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
