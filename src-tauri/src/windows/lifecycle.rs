#[allow(unused_imports)]
use super::*;

const SECONDARY_VIEW_IDLE_DESTROY_SECS: u64 = 3;
const DETAIL_VISIBLE_IDLE_DESTROY_SECS: u64 = 60;
const TRANSLATION_IDLE_DESTROY_SECS: u64 = 10;
const DEEP_SLEEP_TOTAL_DELAY_SECS: u64 = 60;

fn deep_sleep_remaining_delay() -> std::time::Duration {
    #[cfg(feature = "ui-tests")]
    if let Ok(raw) = std::env::var("NAMI_IDLE_SLEEP_SECS") {
        if let Ok(total) = raw.trim().parse::<u64>() {
            return std::time::Duration::from_secs(total.saturating_sub(WARM_RECLAIM_DELAY_SECS));
        }
    }
    std::time::Duration::from_secs(
        DEEP_SLEEP_TOTAL_DELAY_SECS.saturating_sub(WARM_RECLAIM_DELAY_SECS),
    )
}

pub(super) fn teardown_wkwebview_before_destroy(
    view: &tauri::Webview,
    remove_from_superview: bool,
    terminate_pool_processes: bool,
) {
    // Wry's InnerWebView::drop retains the WKWebView on macOS, which would keep
    // its WebContent process alive forever unless we explicitly close the page first.
    let _ = view.with_webview(move |webview| unsafe {
        let wk = webview.inner().cast::<AnyObject>();
        let config: *mut AnyObject = objc2::msg_send![wk, configuration];
        let (pool, controller, data_store): (*mut AnyObject, *mut AnyObject, *mut AnyObject) =
            if config.is_null() {
                (
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            } else {
                (
                    objc2::msg_send![config, processPool],
                    objc2::msg_send![config, userContentController],
                    objc2::msg_send![config, websiteDataStore],
                )
            };
        if !controller.is_null() {
            let _: () = objc2::msg_send![controller, removeAllUserScripts];
            if objc2::msg_send![
                controller,
                respondsToSelector: objc2::sel!(removeAllScriptMessageHandlers)
            ] {
                let _: () = objc2::msg_send![controller, removeAllScriptMessageHandlers];
            }
        }
        let _: () = objc2::msg_send![wk, stopLoading];
        if objc2::msg_send![wk, respondsToSelector: objc2::sel!(setNavigationDelegate:)] {
            let _: () = objc2::msg_send![
                wk,
                setNavigationDelegate: std::ptr::null::<AnyObject>()
            ];
        }
        if objc2::msg_send![wk, respondsToSelector: objc2::sel!(setUIDelegate:)] {
            let _: () = objc2::msg_send![wk, setUIDelegate: std::ptr::null::<AnyObject>()];
        }
        let close_sel = objc2::sel!(_close);
        let supports_close: bool = objc2::msg_send![wk, respondsToSelector: close_sel];
        if supports_close {
            let _: () = objc2::msg_send![wk, _close];
        } else {
            let empty = objc2_foundation::ns_string!("");
            let _: *mut AnyObject = objc2::msg_send![
                wk,
                loadHTMLString: empty,
                baseURL: std::ptr::null::<AnyObject>()
            ];
        }
        if remove_from_superview {
            let _: () = objc2::msg_send![wk, removeFromSuperview];
        }
        if !pool.is_null() {
            if objc2::msg_send![pool, respondsToSelector: objc2::sel!(_clearWebProcessCache)] {
                let _: () = objc2::msg_send![pool, _clearWebProcessCache];
            }
            if terminate_pool_processes
                && objc2::msg_send![
                    pool,
                    respondsToSelector: objc2::sel!(_terminateAllWebContentProcesses)
                ]
            {
                let _: () = objc2::msg_send![pool, _terminateAllWebContentProcesses];
            }
        }
        if terminate_pool_processes
            && !data_store.is_null()
            && objc2::msg_send![
                data_store,
                respondsToSelector: objc2::sel!(_terminateNetworkProcess)
            ]
        {
            let _: () = objc2::msg_send![data_store, _terminateNetworkProcess];
        }
    });
}

pub(super) fn cancel_idle_memory_reclaim(app: &AppHandle) -> u64 {
    let state = app.state::<AppState>();
    let generation = state.hide_reclaim.cancel();
    state.deep_sleep.cancel();
    generation
}

fn cancel_deep_sleep(app: &AppHandle) -> u64 {
    app.state::<AppState>().deep_sleep.cancel()
}

pub(super) fn cancel_detail_idle_destroy(app: &AppHandle) -> u64 {
    app.state::<AppState>().detail_idle.cancel()
}

pub(super) fn cancel_translation_idle_destroy(app: &AppHandle) -> u64 {
    app.state::<AppState>().translation_idle.cancel()
}

fn can_destroy_translation(state: &AppState) -> bool {
    let windows = nami::lock_or_recover(&state.windows);
    !windows.standalone_translation_visible
        && !state.selection_busy.load(Ordering::SeqCst)
        && !state.screenshot_busy.load(Ordering::SeqCst)
        && nami::lock_or_recover(&state.selection).is_none()
}

fn can_enter_deep_sleep(app: &AppHandle, state: &AppState) -> bool {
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

fn trim_warm_idle_runtime_memory(state: &AppState) {
    nami::translation::clear_idle_clients();
    crate::link_preview::clear_http_clients();
    platform::trim_icon_caches_idle();
    // Only mark the cached IOSurface volatile once layers have dropped their contents
    // (10s warm idle). If called from display sleep while a pinned window is visible,
    // drop our cache ref instead so a live CALayer is never marked purgeable.
    if !nami::lock_or_recover(&state.windows).any_visible() {
        crate::wallpaper::mark_cached_surface_volatile();
    } else {
        crate::wallpaper::release_cached_surface();
    }
    crate::clipboard_text::prune_expired_image_text_cache();
    state.link_preview.prune_expired_memory_status();
    if let Some(db) = nami::lock_or_recover(&state.database).as_ref() {
        db.shrink_memory();
    }
    if let Some(ro) = nami::lock_or_recover(&state.read_database).as_ref() {
        ro.shrink_memory();
    }
    platform::release_allocator_memory();
}

pub(crate) fn trim_display_sleep_runtime_memory(app: &AppHandle) {
    let task_app = app.clone();
    drop(tauri::async_runtime::spawn_blocking(move || {
        let state = task_app.state::<AppState>();
        trim_warm_idle_runtime_memory(&state);
        platform::shutdown_vision_worker();
    }));
}

pub(super) fn trim_deep_sleep_runtime_memory(state: &AppState) {
    nami::translation::clear_idle_clients();
    crate::link_preview::clear_http_clients();
    platform::clear_icon_caches();
    crate::media::clear_runtime_media_caches();
    crate::wallpaper::release_cached_surface();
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
    platform::release_allocator_memory();
}

pub(crate) fn purge_memory_pressure(app: &AppHandle) {
    let state = app.state::<AppState>();
    crate::clipboard_text::clear_image_text_cache();
    trim_deep_sleep_runtime_memory(&state);
    let main_app = app.clone();
    let _ = main_app.run_on_main_thread(|| {
        platform::close_enlarged_qr_if_hidden();
    });
}

pub(super) fn other_webview_window_alive(app: &AppHandle, excluding: &str) -> bool {
    ["clipboard", "translation", "settings"]
        .into_iter()
        .any(|candidate| candidate != excluding && app.get_window(candidate).is_some())
}

pub(super) fn hide_and_destroy_window(
    window: &Window,
    destroying_flag: &std::sync::atomic::AtomicBool,
) -> bool {
    let Ok(native) = window.ns_window() else {
        destroying_flag.store(false, Ordering::SeqCst);
        return true;
    };
    // Hide the NSWindow and its TaoView before tao's async close so an immediate
    // NSApp appearance change or display pass cannot invoke -[TaoView drawRect:]
    // after UnownedWindow drops its strong NSWindow reference.
    let _ = window.hide();
    unsafe {
        let content: *mut AnyObject = objc2::msg_send![native.cast::<AnyObject>(), contentView];
        if !content.is_null() {
            let _: () = objc2::msg_send![content, setHidden: true];
        }
    }
    if window.destroy().is_err() {
        destroying_flag.store(false, Ordering::SeqCst);
        return false;
    }
    true
}

pub(super) fn defer_reopen_if_destroying(
    app: &AppHandle,
    label: &str,
    destroying: &std::sync::atomic::AtomicBool,
    reopen_pending: &std::sync::atomic::AtomicBool,
) -> bool {
    if let Some(existing) = app.get_window(label) {
        if destroying.load(Ordering::SeqCst) || existing.ns_window().is_err() {
            reopen_pending.store(true, Ordering::SeqCst);
            return true;
        }
    } else {
        destroying.store(false, Ordering::SeqCst);
    }
    reopen_pending.store(false, Ordering::SeqCst);
    false
}

fn schedule_main_thread_reopen(app: &AppHandle, action: impl FnOnce(AppHandle) + Send + 'static) {
    // Hop off the main thread before posting back via run_on_main_thread so the
    // reopen executes on a subsequent event-loop turn, strictly after Tauri's
    // WindowEvent::Destroyed cleanup (including remove_window_listeners) completes.
    let reopen_app = app.clone();
    tauri::async_runtime::spawn(async move {
        let target_app = reopen_app.clone();
        let _ = reopen_app.run_on_main_thread(move || action(target_app));
    });
}

pub(super) fn purge_surviving_webviews_memory_cache(app: &AppHandle, excluding: &str) {
    for label in ["clipboard", "translation", "settings"] {
        if label == excluding {
            continue;
        }
        if let Some(view) = app.get_webview(label) {
            let _ = view.with_webview(|webview| unsafe {
                platform::purge_webview_memory_cache(webview.inner().cast::<AnyObject>());
            });
            break;
        }
    }
    platform::clear_url_cache();
    platform::release_allocator_memory();
}

fn destroy_clipboard_detail_webview(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (still_closed, pending_reveal, transiently_busy) = {
        let windows = nami::lock_or_recover(&state.windows);
        let closed = !windows.clipboard_visible || !windows.clipboard_detail_visible;
        let pending = state
            .clipboard_detail_pending_reveal_rev
            .load(Ordering::SeqCst)
            != 0;
        let busy = windows.native_resizing
            || windows.motion_anchor.is_some()
            || state.records_dirty.load(Ordering::SeqCst)
            || state.clipboard_dragging.load(Ordering::SeqCst);
        (closed, pending, busy)
    };
    if !still_closed || pending_reveal {
        return;
    }
    if transiently_busy {
        // Retry idle destruction after the transient resize/drag/edit completes so a
        // hidden detail WKWebView never leaks indefinitely in a pinned clipboard window.
        schedule_detail_idle_destroy(app);
        return;
    }
    let Some(view) = app.get_webview("clipboard-detail") else {
        return;
    };
    if state
        .clipboard_detail_destroying
        .swap(true, Ordering::SeqCst)
    {
        return;
    }
    state.reset_clipboard_detail_presentation();
    if let Some(window) = app.get_window("clipboard") {
        if let Ok(stage) = clipboard_stage(&window) {
            stage.ivars().detail_view.set(0);
        }
    }
    teardown_wkwebview_before_destroy(&view, true, false);
    let _ = view.close();
    // Keep clipboard_detail_destroying armed until the view is recreated or the
    // clipboard window is destroyed, so an async WebKit termination callback for
    // this closed child view is never mistaken for an unexpected crash.
    purge_surviving_webviews_memory_cache(app, "clipboard-detail");
}

fn destroy_floating_window(app: &AppHandle, label: &str) {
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
        state.reset_clipboard_presentation();
        if let Ok(stage) = clipboard_stage(&window) {
            stage.stop_motion();
            if let Some(area) = stage.ivars().tracking_area.borrow_mut().take() {
                unsafe {
                    let _: () = objc2::msg_send![&*stage, removeTrackingArea: &*area];
                }
            }
            stage.ivars().app.borrow_mut().take();
            stage.ivars().detail_view.set(0);
            stage.ivars().clipboard_view.set(0);
        }
        if let Some(detail) = app.get_webview("clipboard-detail") {
            state
                .clipboard_detail_destroying
                .store(true, Ordering::SeqCst);
            teardown_wkwebview_before_destroy(&detail, true, false);
            let _ = detail.close();
        }
        let mut windows = nami::lock_or_recover(&state.windows);
        windows.clipboard_extent = 0.0;
        windows.right_extent = 0.0;
        windows.motion_anchor = None;
        windows.motion_velocity = PanelFrame::default();
    } else if label == "translation" {
        if let Ok(stage) = standalone_translation_stage(&window) {
            stage.ivars().translation_view.set(0);
        }
    }
    let other_window_alive = other_webview_window_alive(app, label);
    if let Some(view) = app.get_webview(label) {
        teardown_wkwebview_before_destroy(&view, false, !other_window_alive);
    }
    let _ = hide_and_destroy_window(&window, destroying_flag);
}

pub(super) fn schedule_detail_idle_destroy(app: &AppHandle) {
    if app.get_webview("clipboard-detail").is_none() {
        return;
    }
    let delay_secs = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        if windows.clipboard_visible {
            DETAIL_VISIBLE_IDLE_DESTROY_SECS
        } else {
            SECONDARY_VIEW_IDLE_DESTROY_SECS
        }
    };
    let generation = cancel_detail_idle_destroy(app);
    let task_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(delay_secs)).await;
        let still_closed = {
            let state = task_app.state::<AppState>();
            let windows = nami::lock_or_recover(&state.windows);
            state.detail_idle.is_current(generation)
                && (!windows.clipboard_visible || !windows.clipboard_detail_visible)
        };
        if !still_closed {
            return;
        }
        let destroy_app = task_app.clone();
        let _ = task_app.run_on_main_thread(move || {
            if destroy_app
                .state::<AppState>()
                .detail_idle
                .is_current(generation)
            {
                destroy_clipboard_detail_webview(&destroy_app);
            }
        });
    });
    app.state::<AppState>()
        .detail_idle
        .install(generation, handle);
}

pub(super) fn schedule_translation_idle_destroy(app: &AppHandle) {
    if app.get_window("translation").is_none() {
        return;
    }
    let generation = cancel_translation_idle_destroy(app);
    let task_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(
            TRANSLATION_IDLE_DESTROY_SECS,
        ))
        .await;
        {
            let state = task_app.state::<AppState>();
            if !state.translation_idle.is_current(generation) || !can_destroy_translation(&state) {
                return;
            }
        }
        let destroy_app = task_app.clone();
        let _ = task_app.run_on_main_thread(move || {
            let state = destroy_app.state::<AppState>();
            if state.translation_idle.is_current(generation) && can_destroy_translation(&state) {
                destroy_floating_window(&destroy_app, "translation");
            }
        });
    });
    app.state::<AppState>()
        .translation_idle
        .install(generation, handle);
}

fn schedule_deep_sleep(app: &AppHandle) {
    let generation = cancel_deep_sleep(app);
    let wait = deep_sleep_remaining_delay();
    let task_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        {
            let state = task_app.state::<AppState>();
            if !state.deep_sleep.is_current(generation) || !can_enter_deep_sleep(&task_app, &state)
            {
                return;
            }
        }
        let sleep_app = task_app.clone();
        let _ = task_app.run_on_main_thread(move || {
            let state = sleep_app.state::<AppState>();
            if !state.deep_sleep.is_current(generation) || !can_enter_deep_sleep(&sleep_app, &state)
            {
                return;
            }
            if sleep_app.get_window("translation").is_some() {
                destroy_floating_window(&sleep_app, "translation");
            }
            if sleep_app.get_window("clipboard").is_some() {
                destroy_floating_window(&sleep_app, "clipboard");
            }
            platform::close_enlarged_qr_if_hidden();
            platform::clear_url_cache();
        });
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let state = task_app.state::<AppState>();
            if state.deep_sleep.is_current(generation) {
                trim_deep_sleep_runtime_memory(&state);
            }
        })
        .await;
    });
    app.state::<AppState>()
        .deep_sleep
        .install(generation, handle);
}

pub(super) fn schedule_idle_memory_reclaim(app: &AppHandle) {
    let generation = cancel_idle_memory_reclaim(app);
    let task_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        let shrink_app = task_app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let state = shrink_app.state::<AppState>();
            if let Some(db) = nami::lock_or_recover(&state.database).as_ref() {
                db.shrink_memory();
            }
            platform::shutdown_vision_worker();
            platform::release_allocator_memory();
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
            // Stage 1: tear down secondary views (translation & clipboard-detail) while
            // keeping the primary clipboard view warm for instant summon.
            if purge_app.get_window("translation").is_some() && can_destroy_translation(&state) {
                destroy_floating_window(&purge_app, "translation");
            }
            destroy_clipboard_detail_webview(&purge_app);
            for label in ["clipboard", "translation"] {
                if let Some(window) = purge_app.get_window(label) {
                    if let Ok(ns_window) = window.ns_window() {
                        unsafe {
                            clear_wallpaper_surfaces(ns_window.cast::<AnyObject>());
                        }
                    }
                }
            }
            if let Some(view) = purge_app.get_webview("clipboard") {
                let _ = view.with_webview(|webview| unsafe {
                    platform::purge_webview_memory_cache(webview.inner().cast::<AnyObject>());
                });
            }
            platform::clear_url_cache();
        });
        let trim_app = task_app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let state = trim_app.state::<AppState>();
            if state.hide_reclaim.is_current(generation) {
                trim_warm_idle_runtime_memory(&state);
            }
        })
        .await;
        // Stage 2: arm deep sleep to tear down the remaining warm clipboard WebView after long idle.
        if is_still_hidden(&task_app) {
            schedule_deep_sleep(&task_app);
        }
    });
    app.state::<AppState>()
        .hide_reclaim
        .install(generation, handle);
}

unsafe fn install_glass_surface(
    content: *mut AnyObject,
    marker: objc2::MainThreadMarker,
    full_canvas_width: f64,
) {
    let bounds: objc2_foundation::NSRect = objc2::msg_send![content, bounds];
    let wallpaper = WallpaperSurface::alloc(marker).set_ivars(WallpaperSurfaceState::default());
    let wallpaper: Retained<WallpaperSurface> =
        objc2::msg_send![super(wallpaper), initWithFrame: bounds];
    wallpaper.setup_hosting_layers(full_canvas_width);
    let _: () = objc2::msg_send![&*wallpaper, setAutoresizingMask: 18usize];
    let _: () = objc2::msg_send![content, addSubview: &*wallpaper];
    wallpaper.refresh_layer();

    let surface = TranslationSurface::alloc(marker).set_ivars(());
    let surface: Retained<TranslationSurface> =
        objc2::msg_send![super(surface), initWithFrame: bounds];
    let _: () = objc2::msg_send![&*surface, setWantsLayer: true];
    let _: () = objc2::msg_send![&*surface, setLayerContentsRedrawPolicy: 0isize];
    let _: () = objc2::msg_send![&*surface, setAutoresizingMask: 18usize];
    let workspace: *mut AnyObject = objc2::msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
    let center: *mut AnyObject = objc2::msg_send![workspace, notificationCenter];
    let _: () = objc2::msg_send![center, addObserver: &*surface, selector: objc2::sel!(accessibilityChanged:), name: objc2_foundation::ns_string!("NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification"), object: std::ptr::null::<AnyObject>()];
    let _: () = objc2::msg_send![content, addSubview: &*surface];
    surface.refresh_layer();
}

pub(super) fn ensure_clipboard_detail_webview(
    app: &AppHandle,
    window: &Window,
) -> Result<(), String> {
    if app.get_webview("clipboard-detail").is_some() {
        return Ok(());
    }
    app.state::<AppState>()
        .clipboard_detail_destroying
        .store(false, Ordering::SeqCst);
    let marker = objc2::MainThreadMarker::new().ok_or("window_geometry")?;
    let stage = clipboard_stage(window)?;
    let stage_pointer = Retained::as_ptr(&stage) as usize;
    let (initial_detail_width, initial_clipboard_height) = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        (windows.clipboard_detail_width, windows.clipboard_height)
    };
    let shared_config = unsafe {
        build_tuned_webview_config(
            marker,
            Some(stage.ivars().clipboard_view.get() as *mut AnyObject),
        )
    };
    let detail_builder = tauri::webview::WebviewBuilder::new(
        "clipboard-detail",
        WebviewUrl::App("index.html".into()),
    )
    .transparent(true)
    .focused(false)
    .on_navigation(crate::is_allowed_app_navigation)
    .with_webview_configuration(shared_config);
    let detail = window
        .add_child(
            detail_builder,
            tauri::LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(initial_detail_width, initial_clipboard_height),
        )
        .map_err(|_| "window_create")?;
    detail.set_auto_resize(false).map_err(|_| "window_create")?;
    detail
        .with_webview(move |webview| unsafe {
            let view = webview.inner().cast::<AnyObject>();
            platform::tune_webview_instance(view);
            let _: () = objc2::msg_send![view, setAutoresizingMask: 0usize];
            let _: () = objc2::msg_send![view, setFocusRingType: 1usize];
            let stage = stage_pointer as *mut TranslationStage;
            let _: () = objc2::msg_send![stage, addSubview: view];
            let _: () = objc2::msg_send![stage, setStageView: view, forTag: STAGE_DETAIL_TAG];
            let _: () = objc2::msg_send![view, setHidden: true];
        })
        .map_err(|_| "window_geometry")?;
    stage.finish_layout();
    Ok(())
}

fn install_clipboard_surface(window: &Window) -> Result<(), String> {
    let marker = objc2::MainThreadMarker::new().ok_or("window_geometry")?;
    let native = window
        .ns_window()
        .map_err(|_| "window_geometry")?
        .cast::<AnyObject>();
    let full_canvas_width = {
        let state = window.app_handle().state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        windows.clipboard_width + windows.clipboard_detail_width
    };
    let stage = unsafe {
        let content: *mut AnyObject = objc2::msg_send![native, contentView];
        let bounds: objc2_foundation::NSRect = objc2::msg_send![content, bounds];
        install_glass_surface(content, marker, full_canvas_width);

        let stage = TranslationStage::alloc(marker).set_ivars(StageState::default());
        let stage: Retained<TranslationStage> =
            objc2::msg_send![super(stage), initWithFrame: bounds];
        *stage.ivars().app.borrow_mut() = Some(window.app_handle().clone());
        let _: () = objc2::msg_send![&*stage, setAutoresizingMask: 18usize];
        let _: () = objc2::msg_send![content, addSubview: &*stage];
        let alloc: *mut AnyObject = objc2::msg_send![objc2::class!(NSTrackingArea), alloc];
        // NSTrackingMouseEnteredAndExited (0x01) | NSTrackingActiveAlways (0x80) | NSTrackingInVisibleRect (0x200)
        let area: *mut AnyObject = objc2::msg_send![
            alloc,
            initWithRect: NSRect::ZERO,
            options: 0x01usize | 0x80usize | 0x200usize,
            owner: &*stage,
            userInfo: std::ptr::null::<AnyObject>()
        ];
        if let Some(area) = Retained::from_raw(area) {
            let _: () = objc2::msg_send![&*stage, addTrackingArea: &*area];
            *stage.ivars().tracking_area.borrow_mut() = Some(area);
        }
        objc_setAssociatedObject(
            native,
            &STAGE_KEY,
            Retained::as_ptr(&stage).cast_mut().cast(),
            1,
        );
        stage
    };

    let stage_pointer = Retained::as_ptr(&stage) as usize;
    {
        let view = window
            .app_handle()
            .get_webview("clipboard")
            .ok_or("window_geometry")?;
        view.with_webview(move |webview| unsafe {
            let view = webview.inner().cast::<AnyObject>();
            platform::tune_webview_instance(view);
            // The stage is the only frame owner; AppKit must not autoresize
            // either WebView behind its back.
            let _: () = objc2::msg_send![view, setAutoresizingMask: 0usize];
            let stage = stage_pointer as *mut TranslationStage;
            let _: () = objc2::msg_send![stage, addSubview: view, positioned: 1isize, relativeTo: std::ptr::null::<AnyObject>()];
            let _: () = objc2::msg_send![stage, setStageView: view, forTag: STAGE_CLIPBOARD_TAG];
            let _: () = objc2::msg_send![view, setHidden: true];
        })
        .map_err(|_| "window_geometry")?;
    }

    let detail_initially_needed = {
        let state = window.app_handle().state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        windows.clipboard_detail_visible
    };
    if detail_initially_needed {
        ensure_clipboard_detail_webview(window.app_handle(), window)?;
    }

    unsafe {
        let divider: Retained<RecordsDivider> =
            objc2::msg_send![RecordsDivider::alloc(marker), initWithFrame: NSRect::ZERO];
        let _: () = objc2::msg_send![&*divider, setWantsLayer: true];
        let _: () = objc2::msg_send![&*divider, setLayerContentsRedrawPolicy: 1isize];
        let _: () = objc2::msg_send![&*divider, setAccessibilityElement: false];
        stage
            .ivars()
            .divider_view
            .set(Retained::as_ptr(&divider) as usize);
        let _: () = objc2::msg_send![&*stage, addSubview: &*divider];
    }
    native_resize::install(
        window.app_handle(),
        Retained::as_ptr(&stage).cast_mut().cast(),
        native_resize::ResizeHost::Clipboard,
    )?;
    let geometry = {
        let state = window.app_handle().state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        StageGeometry::explicit(
            &windows,
            windows.clipboard_extent,
            windows.right_extent,
            windows.right_target_width().max(windows.right_extent),
        )
    };
    stage.configure(geometry);
    stage.finish_layout();
    Ok(())
}

fn install_standalone_translation_surface(window: &Window) -> Result<(), String> {
    let marker = objc2::MainThreadMarker::new().ok_or("window_geometry")?;
    let native = window
        .ns_window()
        .map_err(|_| "window_geometry")?
        .cast::<AnyObject>();
    let stage = unsafe {
        let content: *mut AnyObject = objc2::msg_send![native, contentView];
        let bounds: objc2_foundation::NSRect = objc2::msg_send![content, bounds];
        install_glass_surface(content, marker, 0.0);

        let stage =
            StandaloneTranslationStage::alloc(marker).set_ivars(StandaloneStageState::default());
        let stage: Retained<StandaloneTranslationStage> =
            objc2::msg_send![super(stage), initWithFrame: bounds];
        let _: () = objc2::msg_send![&*stage, setAutoresizingMask: 18usize];
        let _: () = objc2::msg_send![content, addSubview: &*stage];
        objc_setAssociatedObject(
            native,
            &STANDALONE_STAGE_KEY,
            Retained::as_ptr(&stage).cast_mut().cast(),
            1,
        );
        stage
    };

    let stage_pointer = Retained::as_ptr(&stage) as usize;
    let view = window
        .app_handle()
        .get_webview("translation")
        .ok_or("window_geometry")?;
    view.with_webview(move |webview| unsafe {
        let view = webview.inner().cast::<AnyObject>();
        platform::tune_webview_instance(view);
        let _: () = objc2::msg_send![view, setAutoresizingMask: 0usize];
        let stage = &*(stage_pointer as *const StandaloneTranslationStage);
        stage.ivars().translation_view.set(view as usize);
        let _: () = objc2::msg_send![stage, addSubview: view];
        let _: () = objc2::msg_send![view, setHidden: true];
    })
    .map_err(|_| "window_geometry")?;

    native_resize::install(
        window.app_handle(),
        Retained::as_ptr(&stage).cast_mut().cast(),
        native_resize::ResizeHost::Translation,
    )?;
    stage.finish_layout();
    Ok(())
}

pub(super) fn notify_window_moving(app: &AppHandle, host: &str) {
    let labels: &[&str] = match host {
        "clipboard" => crate::CLIPBOARD_WEBVIEWS,
        "translation" => &["translation"],
        _ => crate::FLOATING_WEBVIEWS,
    };
    for label in labels {
        if let Some(view) = app.get_webview(label) {
            let _ = view.eval("window.dispatchEvent(new Event('nami:window-moving'))");
        }
    }
}

pub(super) fn sync_predicted_detail_side(app: &AppHandle) {
    let Some(window) = app.get_window("clipboard") else {
        return;
    };
    let should_check = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        windows.clipboard_visible
            && !windows.clipboard_detail_visible
            && !windows.native_resizing
            && windows.motion_anchor.is_none()
    };
    if !should_check {
        return;
    }
    let (Ok(frame), Some(vf)) = (
        native_window_frame(&window),
        window_visible_screen_rect(&window),
    ) else {
        return;
    };
    let changed = {
        let state = app.state::<AppState>();
        let mut windows = nami::lock_or_recover(&state.windows);
        !windows.native_resizing
            && windows.motion_anchor.is_none()
            && windows.update_predicted_detail_side(frame.origin.x, vf)
    };
    if changed {
        let _ = emit_state(app);
    }
}

objc2::define_class!(
    #[unsafe(super = objc2_foundation::NSObject)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = AppHandle]
    struct TranslationResizeObserver;

    impl TranslationResizeObserver {
        #[unsafe(method(willMove:))]
        fn will_move(&self, _: *mut AnyObject) {
            let app = self.ivars();
            notify_window_moving(app, "clipboard");
            if app.state::<AppState>().cancel_clipboard_detail_pending_reveal() {
                let _ = layout_clipboard(app, false);
            }
        }

        #[unsafe(method(didMove:))]
        fn did_move(&self, _: *mut AnyObject) {
            sync_predicted_detail_side(self.ivars());
        }

        #[unsafe(method(beginResize:))]
        fn begin_resize(&self, _: *mut AnyObject) {
            if let Err(code) = begin_clipboard_resize(self.ivars()) {
                let _ = self.ivars().emit("layout_error", code);
            }
        }

        #[unsafe(method(endResize:))]
        fn end_resize(&self, _: *mut AnyObject) {
            let app = self.ivars();
            if let Some(window) = app.get_window("clipboard") {
                if let Err(code) = end_clipboard_resize(app, &window) {
                    let _ = window.emit("layout_error", code);
                }
            }
        }

        #[unsafe(method(didResignKey:))]
        fn did_resign_key(&self, _: *mut AnyObject) {
            reset_host_webviews_hover(self.ivars(), "clipboard");
        }
    }
);

objc2::define_class!(
    #[unsafe(super = objc2_foundation::NSObject)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = AppHandle]
    struct StandaloneTranslationObserver;

    impl StandaloneTranslationObserver {
        #[unsafe(method(willMove:))]
        fn will_move(&self, _: *mut AnyObject) {
            notify_window_moving(self.ivars(), "translation");
        }

        #[unsafe(method(beginResize:))]
        fn begin_resize(&self, _: *mut AnyObject) {
            if let Err(code) = begin_standalone_translation_resize(self.ivars()) {
                let _ = self.ivars().emit("layout_error", code);
            }
        }

        #[unsafe(method(endResize:))]
        fn end_resize(&self, _: *mut AnyObject) {
            let app = self.ivars();
            if let Some(window) = app.get_window("translation") {
                if let Err(code) = end_standalone_translation_resize(app, &window) {
                    let _ = window.emit("layout_error", code);
                }
            }
        }

        #[unsafe(method(didResignKey:))]
        fn did_resign_key(&self, _: *mut AnyObject) {
            reset_host_webviews_hover(self.ivars(), "translation");
        }
    }
);

fn observe_clipboard_resize(app: &AppHandle, window: &Window) -> Result<(), String> {
    static OBSERVER_KEY: u8 = 0;
    let marker = objc2::MainThreadMarker::new().ok_or("window_geometry")?;
    let observer = TranslationResizeObserver::alloc(marker).set_ivars(app.clone());
    let observer: Retained<TranslationResizeObserver> =
        unsafe { objc2::msg_send![super(observer), init] };
    let native = window
        .ns_window()
        .map_err(|_| "window_geometry")?
        .cast::<AnyObject>();
    unsafe {
        let center: *mut AnyObject =
            objc2::msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
        let _: () = objc2::msg_send![center, addObserver: &*observer, selector: objc2::sel!(willMove:), name: objc2_foundation::ns_string!("NSWindowWillMoveNotification"), object: native];
        let _: () = objc2::msg_send![center, addObserver: &*observer, selector: objc2::sel!(didMove:), name: objc2_foundation::ns_string!("NSWindowDidMoveNotification"), object: native];
        let _: () = objc2::msg_send![center, addObserver: &*observer, selector: objc2::sel!(beginResize:), name: objc2_foundation::ns_string!("NSWindowWillStartLiveResizeNotification"), object: native];
        let _: () = objc2::msg_send![center, addObserver: &*observer, selector: objc2::sel!(endResize:), name: objc2_foundation::ns_string!("NSWindowDidEndLiveResizeNotification"), object: native];
        let _: () = objc2::msg_send![center, addObserver: &*observer, selector: objc2::sel!(didResignKey:), name: objc2_foundation::ns_string!("NSWindowDidResignKeyNotification"), object: native];
        // The window owns its observer for exactly the native window's lifetime.
        objc_setAssociatedObject(
            native,
            &OBSERVER_KEY,
            Retained::as_ptr(&observer).cast_mut().cast(),
            1,
        );
    }
    Ok(())
}

fn observe_standalone_translation_resize(app: &AppHandle, window: &Window) -> Result<(), String> {
    static OBSERVER_KEY: u8 = 0;
    let marker = objc2::MainThreadMarker::new().ok_or("window_geometry")?;
    let observer = StandaloneTranslationObserver::alloc(marker).set_ivars(app.clone());
    let observer: Retained<StandaloneTranslationObserver> =
        unsafe { objc2::msg_send![super(observer), init] };
    let native = window
        .ns_window()
        .map_err(|_| "window_geometry")?
        .cast::<AnyObject>();
    unsafe {
        let center: *mut AnyObject =
            objc2::msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
        let _: () = objc2::msg_send![center, addObserver: &*observer, selector: objc2::sel!(willMove:), name: objc2_foundation::ns_string!("NSWindowWillMoveNotification"), object: native];
        let _: () = objc2::msg_send![center, addObserver: &*observer, selector: objc2::sel!(beginResize:), name: objc2_foundation::ns_string!("NSWindowWillStartLiveResizeNotification"), object: native];
        let _: () = objc2::msg_send![center, addObserver: &*observer, selector: objc2::sel!(endResize:), name: objc2_foundation::ns_string!("NSWindowDidEndLiveResizeNotification"), object: native];
        let _: () = objc2::msg_send![center, addObserver: &*observer, selector: objc2::sel!(didResignKey:), name: objc2_foundation::ns_string!("NSWindowDidResignKeyNotification"), object: native];
        objc_setAssociatedObject(
            native,
            &OBSERVER_KEY,
            Retained::as_ptr(&observer).cast_mut().cast(),
            1,
        );
    }
    Ok(())
}

#[cfg_attr(not(feature = "ui-tests"), allow(dead_code))]
pub fn prewarm_records(app: &AppHandle) -> Result<(), String> {
    create(app, "clipboard")?;
    create(app, "translation")?;
    Ok(())
}

pub fn ensure_translation_window(app: &AppHandle) -> Result<bool, String> {
    let _ = cancel_translation_idle_destroy(app);
    let _ = cancel_idle_memory_reclaim(app);
    let state = app.state::<AppState>();
    if state.translation_destroying.load(Ordering::SeqCst) {
        state
            .translation_reopen_pending
            .store(true, Ordering::SeqCst);
        return Ok(false);
    }
    create(app, "translation")?;
    Ok(true)
}

pub(crate) use crate::windows_common::settings_title;

pub(super) const SETTINGS_READY_FALLBACK_MS: u64 = 450;
pub(super) const CLIPBOARD_READY_FALLBACK_MS: u64 = 300;

pub(super) fn settings_window_background_rgba(dark: bool) -> [f64; 4] {
    if dark {
        // Matches --s-page-bg (#161617)
        [22.0 / 255.0, 22.0 / 255.0, 23.0 / 255.0, 1.0]
    } else {
        // Matches --s-page-bg (#f4f4f6)
        [244.0 / 255.0, 244.0 / 255.0, 246.0 / 255.0, 1.0]
    }
}

fn apply_settings_window_background(app: &AppHandle, window: &Window) {
    let Ok(native) = window.ns_window() else {
        return;
    };
    let mode = *nami::lock_or_recover(&app.state::<AppState>().appearance);
    let rgba = unsafe {
        let native = native.cast::<AnyObject>();
        let content: *mut AnyObject = objc2::msg_send![native, contentView];
        let dark = match mode {
            nami::model::AppearanceMode::Dark => true,
            nami::model::AppearanceMode::Light => false,
            nami::model::AppearanceMode::System => !content.is_null() && view_is_dark(content),
        };
        let rgba = settings_window_background_rgba(dark);
        let color = srgb_ns_color(rgba);
        let _: () = objc2::msg_send![native, setOpaque: true];
        let _: () = objc2::msg_send![native, setBackgroundColor: &*color];
        if !content.is_null() {
            let layer: *mut AnyObject = objc2::msg_send![content, layer];
            if !layer.is_null() {
                let cg_color: *mut std::ffi::c_void = objc2::msg_send![&*color, CGColor];
                let _: () = objc2::msg_send![layer, setBackgroundColor: cg_color];
            }
        }
        rgba
    };
    if let Some(view) = app.get_webview("settings") {
        let _ = view.with_webview(move |webview| unsafe {
            let wk = webview.inner().cast::<AnyObject>();
            if objc2::msg_send![wk, respondsToSelector: objc2::sel!(setUnderPageBackgroundColor:)] {
                let wk_color = srgb_ns_color(rgba);
                let _: () = objc2::msg_send![wk, setUnderPageBackgroundColor: &*wk_color];
            }
        });
    }
}

pub fn sync_settings_background(app: &AppHandle) {
    if !app
        .state::<AppState>()
        .settings_destroying
        .load(Ordering::SeqCst)
    {
        if let Some(window) = app.get_window("settings") {
            apply_settings_window_background(app, &window);
        }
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

unsafe fn refresh_translation_surfaces(ns_window: *mut AnyObject) {
    let content: *mut AnyObject = objc2::msg_send![ns_window, contentView];
    if content.is_null() {
        return;
    }
    let subviews: *mut AnyObject = objc2::msg_send![content, subviews];
    if subviews.is_null() {
        return;
    }
    let count: usize = objc2::msg_send![subviews, count];
    let surface_cls = <TranslationSurface as objc2::ClassType>::class();
    for idx in 0..count {
        let view: *mut AnyObject = objc2::msg_send![subviews, objectAtIndex: idx];
        if view.is_null() {
            continue;
        }
        let is_surface: bool = objc2::msg_send![view, isKindOfClass: surface_cls];
        if is_surface {
            let surface = &*view.cast::<TranslationSurface>();
            surface.refresh_layer();
        }
    }
    sync_backdrop_vibrancy_occlusion(content);
}

pub fn sync_window_opacity(app: &AppHandle) {
    for label in ["clipboard", "translation"] {
        if let Some(window) = app.get_window(label) {
            if let Ok(ns_window) = window.ns_window() {
                unsafe {
                    refresh_translation_surfaces(ns_window.cast::<AnyObject>());
                }
            }
        }
    }
}

pub(super) unsafe fn without_ca_actions(f: impl FnOnce()) {
    let tx_cls = objc2::runtime::AnyClass::get(c"CATransaction");
    if let Some(tx) = tx_cls {
        let _: () = objc2::msg_send![tx, begin];
        let _: () = objc2::msg_send![tx, setDisableActions: true];
    }
    f();
    if let Some(tx) = tx_cls {
        let _: () = objc2::msg_send![tx, commit];
    }
}

unsafe fn for_each_wallpaper_surface(
    ns_window: *mut AnyObject,
    mut f: impl FnMut(&WallpaperSurface),
) {
    let content: *mut AnyObject = objc2::msg_send![ns_window, contentView];
    if content.is_null() {
        return;
    }
    let subviews: *mut AnyObject = objc2::msg_send![content, subviews];
    if subviews.is_null() {
        return;
    }
    let count: usize = objc2::msg_send![subviews, count];
    let wallpaper_cls = <WallpaperSurface as objc2::ClassType>::class();
    for idx in 0..count {
        let view: *mut AnyObject = objc2::msg_send![subviews, objectAtIndex: idx];
        if view.is_null() {
            continue;
        }
        let is_wallpaper: bool = objc2::msg_send![view, isKindOfClass: wallpaper_cls];
        if is_wallpaper {
            let wallpaper = &*view.cast::<WallpaperSurface>();
            f(wallpaper);
        }
    }
}

pub(super) unsafe fn sync_wallpaper_canvas_width(
    ns_window: *mut AnyObject,
    full_canvas_width: f64,
) {
    for_each_wallpaper_surface(ns_window, |wallpaper| {
        wallpaper.set_full_canvas_width(full_canvas_width);
    });
}

unsafe fn clear_wallpaper_surfaces(ns_window: *mut AnyObject) {
    for_each_wallpaper_surface(ns_window, |wallpaper| {
        wallpaper.clear_surface();
    });
}

pub(super) fn ensure_wallpaper_surface_loaded(window: &Window) {
    let Ok(ns_window) = window.ns_window() else {
        return;
    };
    unsafe {
        for_each_wallpaper_surface(ns_window.cast::<AnyObject>(), |wallpaper| {
            wallpaper.ensure_surface_loaded();
        });
    }
}

unsafe fn refresh_wallpaper_surfaces(ns_window: *mut AnyObject) {
    for_each_wallpaper_surface(ns_window, |wallpaper| {
        wallpaper.refresh_layer();
    });
}

pub fn sync_theme(app: &AppHandle) {
    let clipboard_full_width = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        windows.clipboard_width + windows.clipboard_detail_width
    };
    for label in ["clipboard", "translation"] {
        if let Some(window) = app.get_window(label) {
            if let Ok(ns_window) = window.ns_window() {
                unsafe {
                    if label == "clipboard" {
                        sync_wallpaper_canvas_width(
                            ns_window.cast::<AnyObject>(),
                            clipboard_full_width,
                        );
                    }
                    refresh_wallpaper_surfaces(ns_window.cast::<AnyObject>());
                    refresh_translation_surfaces(ns_window.cast::<AnyObject>());
                }
            }
        }
    }
    if let Some(window) = app.get_window("clipboard") {
        if let Ok(stage) = clipboard_stage(&window) {
            unsafe {
                let divider: *mut AnyObject = objc2::msg_send![&*stage, viewWithTag: 206isize];
                if !divider.is_null() {
                    let _: () = objc2::msg_send![divider, setNeedsDisplay: true];
                }
            }
        }
    }
}

fn any_existing_related_wk(app: &AppHandle) -> Option<*mut AnyObject> {
    if let Some(window) = app.get_window("clipboard") {
        if let Ok(stage) = clipboard_stage(&window) {
            let ptr = stage.ivars().clipboard_view.get() as *mut AnyObject;
            if !ptr.is_null() {
                return Some(ptr);
            }
        }
    }
    if let Some(window) = app.get_window("translation") {
        if let Ok(stage) = standalone_translation_stage(&window) {
            let ptr = stage.ivars().translation_view.get() as *mut AnyObject;
            if !ptr.is_null() {
                return Some(ptr);
            }
        }
    }
    if app.get_window("settings").is_some() {
        let state = app.state::<AppState>();
        if !state.settings_destroying.load(Ordering::SeqCst) {
            let ptr = state.settings_wk_view.load(Ordering::SeqCst) as *mut AnyObject;
            if !ptr.is_null() {
                return Some(ptr);
            }
        }
    }
    None
}

pub(super) fn create(app: &AppHandle, label: &str) -> Result<Window, String> {
    if let Some(window) = app.get_window(label) {
        return Ok(window);
    }
    if let Some(marker) = objc2::MainThreadMarker::new() {
        return create_on_main(app, label, marker);
    }
    let handle = app.clone();
    let owned_label = label.to_owned();
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let result = match objc2::MainThreadMarker::new() {
            Some(marker) => create_on_main(&handle, &owned_label, marker),
            None => Err("window_create".into()),
        };
        let _ = send.send(result);
    })
    .map_err(|_| "window_create".to_owned())?;
    receive.recv().map_err(|_| "window_create".to_owned())?
}

fn create_on_main(
    app: &AppHandle,
    label: &str,
    marker: objc2::MainThreadMarker,
) -> Result<Window, String> {
    if let Some(window) = app.get_window(label) {
        return Ok(window);
    }
    if label == "translation" || label == "settings" {
        nami::translation::warm_runtime_capabilities();
    }
    if label != "settings" {
        ensure_app_blur_observer(app, marker);
    }
    let initial_settings_page = if label == "settings" {
        nami::lock_or_recover(&app.state::<AppState>().pending_settings_page).clone()
    } else {
        None
    };
    let target_settings_height = settings_initial_height_for_page(initial_settings_page.as_deref());
    let (width, height) = match label {
        "translation" => {
            let state = app.state::<AppState>();
            let windows = nami::lock_or_recover(&state.windows);
            (
                windows.translation_width,
                windows.translation_target_height(),
            )
        }
        "clipboard" => {
            let state = app.state::<AppState>();
            let windows = nami::lock_or_recover(&state.windows);
            (windows.clipboard_width, windows.clipboard_target_height())
        }
        "settings" => {
            let visible = primary_monitor_visible_size(app);
            (
                resolve_settings_default_width(visible.map(|(w, _)| w)),
                resolve_settings_target_height(target_settings_height, visible.map(|(_, h)| h)),
            )
        }
        _ => return Err("invalid_argument".into()),
    };
    let related_wk = any_existing_related_wk(app);
    let config = unsafe { build_tuned_webview_config(marker, related_wk) };
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .on_navigation(crate::is_allowed_app_navigation)
        .title(if label == "settings" {
            settings_title(app)
        } else {
            "Nami"
        })
        .inner_size(width, height)
        .min_inner_size(
            if label == "settings" {
                SETTINGS_MIN_WIDTH
            } else if label == "clipboard" {
                CLIPBOARD_MIN_WIDTH
            } else {
                STANDALONE_TRANSLATION_MIN_WIDTH
            },
            if label == "clipboard" {
                CLIPBOARD_MIN_HEIGHT
            } else if label == "settings" {
                SETTINGS_MIN_HEIGHT
            } else {
                STANDALONE_TRANSLATION_MIN_HEIGHT
            },
        )
        .decorations(label == "settings")
        .transparent(label != "settings")
        .accept_first_mouse(true)
        .visible(false)
        .focused(false)
        .with_webview_configuration(config);
    let builder = if label == "settings" {
        builder
            .center()
            .resizable(false)
            .maximizable(false)
            .disable_drag_drop_handler()
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .traffic_light_position(tauri::LogicalPosition::new(14.0, 26.0))
    } else {
        builder.effects(
            EffectsBuilder::new()
                .effect(Effect::LiquidGlassRegular)
                .effect(Effect::Popover)
                .state(EffectState::Active)
                .radius(20.0)
                .build(),
        )
    };
    let window = builder.build().map_err(|_| "window_create")?;
    let window = window.as_ref().window();
    if label == "settings" {
        app.state::<AppState>()
            .settings_ready
            .store(false, Ordering::SeqCst);
        if let Ok(native) = window.ns_window() {
            unsafe {
                let native = native.cast::<AnyObject>();
                // Disable fullscreen (clear Primary/Auxiliary, set FullScreenNone = 1 << 9).
                let behavior: usize = objc2::msg_send![native, collectionBehavior];
                let cleared = behavior & !((1usize << 7) | (1usize << 8));
                let _: () =
                    objc2::msg_send![native, setCollectionBehavior: cleared | (1usize << 9)];
                // Ensure the green zoom traffic-light button is visibly disabled.
                let zoom_button: *mut AnyObject =
                    objc2::msg_send![native, standardWindowButton: 2usize];
                if !zoom_button.is_null() {
                    let _: () = objc2::msg_send![zoom_button, setEnabled: false];
                }
            }
        }
        if let Some(frame) = platform::window_screen_visible_frame(&window) {
            let clamped_width = resolve_settings_default_width(Some(frame.width));
            let clamped_height =
                resolve_settings_target_height(target_settings_height, Some(frame.height));
            if (clamped_width - width).abs() >= 1.0 || (clamped_height - height).abs() >= 1.0 {
                let _ = window.set_size(LogicalSize::new(clamped_width, clamped_height));
                let _ = window.center();
            }
        }
        apply_settings_window_background(app, &window);
        if let Some(view) = app.get_webview("settings") {
            let track_app = app.clone();
            let track_window = window.clone();
            let _ = view.with_webview(move |webview| unsafe {
                let wk = webview.inner().cast::<AnyObject>();
                track_app
                    .state::<AppState>()
                    .settings_wk_view
                    .store(wk as usize, Ordering::SeqCst);
                install_settings_drop_host(&track_app, &track_window, wk);
                platform::tune_webview_instance(wk);
                let _: () = objc2::msg_send![wk, setFocusRingType: 1usize];
                let no: Retained<AnyObject> =
                    objc2::msg_send![objc2::class!(NSNumber), numberWithBool: false];
                let _: () = objc2::msg_send![
                    wk,
                    setValue: &*no,
                    forKey: objc2_foundation::ns_string!("drawsBackground")
                ];
            });
        }
    }
    if label != "settings" {
        let native = window.ns_window().map_err(|_| "window_create")?;
        unsafe {
            let native = native.cast::<objc2::runtime::AnyObject>();
            let content: *mut objc2::runtime::AnyObject = objc2::msg_send![native, contentView];
            let _: () = objc2::msg_send![content, setWantsLayer: true];
            // Frameless floating windows have no traffic lights and do not subscribe to
            // `RedrawRequested`; prevent AppKit from invoking `-[TaoView drawRect:]`
            // synchronously or allocating a blank CABackingStore on resize.
            let _: () = objc2::msg_send![content, setLayerContentsRedrawPolicy: 0isize];
            let layer: *mut objc2::runtime::AnyObject = objc2::msg_send![content, layer];
            // Match FinderX's outer clip around the glass, not just the glass radius.
            let _: () = objc2::msg_send![layer, setCornerRadius: 20.0_f64];
            let _: () = objc2::msg_send![layer, setMasksToBounds: true];
            let _: () = objc2::msg_send![native, invalidateShadow];
        }
        let view = app.get_webview(label).ok_or("window_create")?;
        view.set_auto_resize(false).map_err(|_| "window_create")?;
        view.with_webview(|webview| unsafe {
            let wk = webview.inner().cast::<objc2::runtime::AnyObject>();
            // Internal WebViews use the controls' CSS focus indicators, not viewport outlines.
            let _: () = objc2::msg_send![wk, setFocusRingType: 1usize];
        })
        .map_err(|_| "window_create")?;
    }
    if label == "clipboard" {
        app.state::<AppState>().reset_clipboard_presentation();
        install_clipboard_surface(&window)?;
        sync_clipboard_views(app, &window)?;
        observe_clipboard_resize(app, &window)?;
    } else if label == "translation" {
        install_standalone_translation_surface(&window)?;
        observe_standalone_translation_resize(app, &window)?;
    }
    let handle = app.clone();
    let owned_label = label.to_string();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            if owned_label != "settings" {
                let _ = hide(&handle, &owned_label);
            } else {
                let _ = request_settings_close(&handle);
            }
        }
        WindowEvent::Destroyed if owned_label == "settings" => {
            let _ = cancel_settings_height_animation();
            let state = handle.state::<AppState>();
            state.settings_wk_view.store(0, Ordering::SeqCst);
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
            crate::shortcut_capture::set_active(&handle, false);
            if state.shortcuts_suspended.swap(false, Ordering::SeqCst) {
                crate::sync_global_shortcuts(&handle);
                crate::commands::emit_clipboard_binding_changed(&handle);
            }
            platform::clear_url_cache();
            platform::release_allocator_memory();
            if state.settings_reopen_pending.swap(false, Ordering::SeqCst) {
                schedule_main_thread_reopen(&handle, |target_app| {
                    let _ = resume_navigation(&target_app, "settings");
                });
            } else {
                sync_settings_activation_policy(&handle, false);
                maybe_reclaim_when_all_hidden(&handle);
            }
        }
        WindowEvent::Destroyed if owned_label == "clipboard" => {
            let state = handle.state::<AppState>();
            state.clipboard_destroying.store(false, Ordering::SeqCst);
            state
                .clipboard_detail_destroying
                .store(false, Ordering::SeqCst);
            state.reset_clipboard_presentation();
            platform::clear_url_cache();
            platform::release_allocator_memory();
            if state.clipboard_reopen_pending.swap(false, Ordering::SeqCst) {
                schedule_main_thread_reopen(&handle, |target_app| {
                    let _ = resume_navigation(&target_app, "clipboard");
                });
            }
        }
        WindowEvent::Destroyed if owned_label == "translation" => {
            let state = handle.state::<AppState>();
            state.translation_destroying.store(false, Ordering::SeqCst);
            platform::clear_url_cache();
            platform::release_allocator_memory();
            if state
                .translation_reopen_pending
                .swap(false, Ordering::SeqCst)
            {
                schedule_main_thread_reopen(&handle, |target_app| {
                    if nami::lock_or_recover(&target_app.state::<AppState>().selection).is_some() {
                        let _ = create(&target_app, "translation");
                    } else {
                        let _ = resume_navigation(&target_app, "translation");
                    }
                });
            }
        }
        WindowEvent::Resized(_) if owned_label == "clipboard" => {
            // Native live resize is laid out by the stage's own layout pass, and
            // animated transitions drive state directly from the motion driver.
            // React/native state is synchronized once, when the drag or motion ends.
            let skip = {
                let state = handle.state::<AppState>();
                let windows = nami::lock_or_recover(&state.windows);
                windows.native_resizing
                    || windows.motion_anchor.is_some()
                    || state
                        .clipboard_detail_pending_reveal_rev
                        .load(Ordering::SeqCst)
                        != 0
                    || !windows.clipboard_visible
            };
            if !skip {
                if let Some(window) = handle.get_window("clipboard") {
                    let _ = track_clipboard_resize(&handle, &window);
                }
            }
        }
        WindowEvent::Resized(_) if owned_label == "translation" => {
            if let Some(window) = handle.get_window("translation") {
                let resizing = standalone_translation_stage(&window)
                    .map(|stage| stage.ivars().resizing.get())
                    .unwrap_or(false);
                let visible = nami::lock_or_recover(&handle.state::<AppState>().windows)
                    .standalone_translation_visible;
                if !resizing && visible {
                    let _ = track_standalone_translation_resize(&handle, &window);
                }
            }
        }
        WindowEvent::Moved(_) if owned_label == "clipboard" => {
            let state = handle.state::<AppState>();
            let left_shift = {
                let windows = nami::lock_or_recover(&state.windows);
                if windows.native_resizing
                    || windows.motion_anchor.is_some()
                    || !windows.clipboard_visible
                {
                    None
                } else {
                    Some(clipboard_left_detail_shift(&windows))
                }
            };
            if let Some(left_shift) = left_shift {
                if let Some(window) = handle.get_window("clipboard") {
                    if let Ok(frame) = native_window_frame(&window) {
                        nami::lock_or_recover(&state.window_position_memory).record_origin(
                            nami::model::WindowKind::Clipboard,
                            nami::model::ScreenPoint {
                                x: frame.origin.x + left_shift,
                                y: frame.origin.y,
                            },
                        );
                    }
                }
            }
        }
        WindowEvent::Moved(_) if owned_label == "translation" => {
            let state = handle.state::<AppState>();
            let visible = nami::lock_or_recover(&state.windows).standalone_translation_visible;
            if visible {
                if let Some(window) = handle.get_window("translation") {
                    let resizing = standalone_translation_stage(&window)
                        .map(|stage| stage.ivars().resizing.get())
                        .unwrap_or(false);
                    if !resizing {
                        if let Ok(frame) = native_window_frame(&window) {
                            nami::lock_or_recover(&state.window_position_memory).record_origin(
                                nami::model::WindowKind::Translation,
                                nami::model::ScreenPoint {
                                    x: frame.origin.x,
                                    y: frame.origin.y,
                                },
                            );
                        }
                    }
                }
            }
        }
        _ => {}
    });
    Ok(window)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PanelLayoutSnapshot {
    pub(super) clipboard_extent: f64,
    pub(super) right_extent: f64,
    pub(super) clipboard_width: f64,
    pub(super) clipboard_detail_width: f64,
    pub(super) clipboard_visible: bool,
    pub(super) clipboard_detail_visible: bool,
    pub(super) standalone_translation_visible: bool,
    pub(super) clipboard_detail_side: ClipboardDetailSide,
    pub(super) native_resizing: bool,
    pub(super) native_resize_pane: NativeResizePane,
}

impl PanelLayoutSnapshot {
    pub(super) fn from_window_state(state: &WindowState) -> Self {
        Self {
            clipboard_extent: state.clipboard_extent,
            right_extent: state.right_extent,
            clipboard_width: state.clipboard_width,
            clipboard_detail_width: state.clipboard_detail_width,
            clipboard_visible: state.clipboard_visible,
            clipboard_detail_visible: state.clipboard_detail_visible,
            standalone_translation_visible: state.standalone_translation_visible,
            clipboard_detail_side: state.clipboard_detail_side,
            native_resizing: state.native_resizing,
            native_resize_pane: state.native_resize_pane,
        }
    }

    fn right_visible(self) -> bool {
        self.clipboard_visible && self.clipboard_detail_visible
    }

    fn right_target_width(self) -> f64 {
        if self.clipboard_visible && self.clipboard_detail_visible {
            self.clipboard_detail_width
        } else {
            0.0
        }
    }

    pub(super) fn stage_geometry(self, frame: Option<PanelFrame>) -> StageGeometry {
        let clipboard_extent = frame.map(|f| f.clipboard).unwrap_or(self.clipboard_extent);
        let detail_extent = frame.map(|f| f.right).unwrap_or(self.right_extent);
        let right_visible = self.right_visible();
        let right_width = if right_visible {
            self.right_target_width()
        } else {
            detail_extent.max(self.clipboard_detail_width)
        };
        StageGeometry {
            mode: if self.native_resizing {
                StageMode::NativeResize
            } else {
                StageMode::Explicit
            },
            clipboard_extent,
            detail_extent,
            clipboard_width: self.clipboard_width,
            right_width,
            clipboard_visible: self.clipboard_visible,
            right_visible,
            detail_side: self.clipboard_detail_side,
            resize_pane: self.native_resize_pane,
        }
    }
}

fn sync_clipboard_webviews(app: &AppHandle, layout: PanelLayoutSnapshot) -> Result<(), String> {
    for (label, visible, extent) in [
        (
            "clipboard",
            layout.clipboard_visible,
            layout.clipboard_extent,
        ),
        (
            "clipboard-detail",
            layout.right_visible(),
            layout.right_extent,
        ),
    ] {
        if let Some(view) = app.get_webview(label) {
            let hidden = !layout.clipboard_visible || (!visible && extent <= 0.0);
            view.with_webview(move |webview| unsafe {
                set_webview_hidden(webview.inner().cast::<AnyObject>(), hidden);
            })
            .map_err(|_| "window_geometry")?;
        }
    }
    Ok(())
}

fn sync_standalone_translation_webview(app: &AppHandle, visible: bool) -> Result<(), String> {
    if let Some(view) = app.get_webview("translation") {
        let hidden = !visible;
        view.with_webview(move |webview| unsafe {
            set_webview_hidden(webview.inner().cast::<AnyObject>(), hidden);
        })
        .map_err(|_| "window_geometry")?;
    }
    Ok(())
}

pub(super) fn sync_deferred_unhide_clipboard(app: &AppHandle) -> Result<(), String> {
    let layout = PanelLayoutSnapshot::from_window_state(&nami::lock_or_recover(
        &app.state::<AppState>().windows,
    ));
    sync_clipboard_webviews(app, layout)
}

pub(super) fn sync_deferred_unhide_translation(app: &AppHandle) -> Result<(), String> {
    let visible =
        nami::lock_or_recover(&app.state::<AppState>().windows).standalone_translation_visible;
    sync_standalone_translation_webview(app, visible)
}

pub fn emit_state(app: &AppHandle) -> Result<(), String> {
    emit_state_with_visibility(app, true, true)
}

pub(super) fn emit_state_with_visibility(
    app: &AppHandle,
    sync_clipboard: bool,
    sync_translation: bool,
) -> Result<(), String> {
    let (state, layout, ended) = {
        let state = app.state::<AppState>();
        let mut regions = nami::lock_or_recover(&state.windows);
        let ended = regions.sync_records_session();
        let layout = PanelLayoutSnapshot::from_window_state(&regions);
        (regions.clone(), layout, ended)
    };
    if ended {
        let app_state = app.state::<AppState>();
        app_state
            .enlarged_preview_operation
            .fetch_add(1, Ordering::SeqCst);
        platform::hide_enlarged_qr();
        app_state.clipboard_side_translation.clear();
        nami::lock_or_recover(&app_state.clipboard_translation).take();
        app_state.records_dirty.store(false, Ordering::SeqCst);
        nami::lock_or_recover(&app_state.records_navigation).take();
        crate::clipboard_runtime::visibility(app, false)?;
    }
    if sync_clipboard {
        sync_clipboard_webviews(app, layout)?;
    }
    if sync_translation {
        sync_standalone_translation_webview(app, layout.standalone_translation_visible)?;
    }
    for label in crate::ALL_WEBVIEWS {
        if let Some(window) = app.get_webview(label) {
            window
                .emit("window_state", &state)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}
