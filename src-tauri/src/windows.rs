use crate::{
    model::{
        compute_clipboard_detail_side, ClipboardDetailSide, NativeResizePane, PanelFrame,
        ScreenRect, TranslationResizePane, WindowState, CLIPBOARD_DETAIL_MIN_WIDTH,
        CLIPBOARD_MAX_WIDTH, CLIPBOARD_MIN_HEIGHT, CLIPBOARD_MIN_WIDTH,
        STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH, STANDALONE_TRANSLATION_LIST_MAX_WIDTH,
        STANDALONE_TRANSLATION_LIST_MIN_WIDTH, STANDALONE_TRANSLATION_MIN_HEIGHT,
        STANDALONE_TRANSLATION_MIN_WIDTH,
    },
    platform, AppState,
};
use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject, DefinedClass, MainThreadOnly};
use objc2_app_kit::{NSEvent, NSEventMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    sync::atomic::Ordering,
};
use tauri::{
    window::{Effect, EffectState, EffectsBuilder},
    AppHandle, Emitter, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder, Window,
    WindowEvent,
};

const STAGE_DETAIL_TAG: isize = 2;
const STAGE_CLIPBOARD_TAG: isize = 3;
const SETTINGS_DEFAULT_WIDTH: f64 = 580.0;
const SETTINGS_DEFAULT_HEIGHT: f64 = 840.0;
const SETTINGS_MIN_WIDTH: f64 = 540.0;
const SETTINGS_MIN_HEIGHT: f64 = 460.0;
const SETTINGS_SCREEN_MARGIN: f64 = 40.0;

fn settings_initial_height_for_page(page: Option<&str>) -> f64 {
    match page {
        Some("appearance" | "smartViews") => 832.0,
        Some("clipboard" | "capture" | "interaction") => 818.0,
        Some("ignore" | "privacy" | "ignoredTypes" | "ignoredRegex") => 560.0,
        Some("translation" | "translationPage") => 570.0,
        Some("data" | "storage") => 487.0,
        Some("about") => 500.0,
        _ => 571.0,
    }
}

fn resolve_settings_default_dimension(visible: Option<f64>, min: f64, default: f64) -> f64 {
    match visible {
        Some(value) if value.is_finite() && value > 0.0 => {
            (value - SETTINGS_SCREEN_MARGIN).clamp(min, default).floor()
        }
        _ => default,
    }
}

fn resolve_settings_default_width(visible_width: Option<f64>) -> f64 {
    resolve_settings_default_dimension(visible_width, SETTINGS_MIN_WIDTH, SETTINGS_DEFAULT_WIDTH)
}

fn resolve_settings_default_height(visible_height: Option<f64>) -> f64 {
    resolve_settings_default_dimension(visible_height, SETTINGS_MIN_HEIGHT, SETTINGS_DEFAULT_HEIGHT)
}

fn resolve_settings_target_height(desired: f64, visible_height: Option<f64>) -> f64 {
    if !desired.is_finite() || desired <= 0.0 {
        return resolve_settings_default_height(visible_height);
    }
    let max_height = match visible_height {
        Some(value) if value.is_finite() && value > 0.0 => (value - SETTINGS_SCREEN_MARGIN)
            .max(SETTINGS_MIN_HEIGHT)
            .floor(),
        _ => SETTINGS_DEFAULT_HEIGHT,
    };
    desired.ceil().clamp(SETTINGS_MIN_HEIGHT, max_height)
}

fn compute_top_anchored_frame(
    current: NSRect,
    target_frame_height: f64,
    visible: Option<NSRect>,
) -> Option<NSRect> {
    if (target_frame_height - current.size.height).abs() < 1.0 {
        return None;
    }
    let top_y = current.origin.y + current.size.height;
    let mut new_y = top_y - target_frame_height;
    if let Some(vis) = visible {
        let min_y = vis.origin.y + 8.0;
        let max_top = vis.origin.y + vis.size.height - 8.0;
        if new_y < min_y {
            new_y = min_y;
        }
        if new_y + target_frame_height > max_top {
            new_y = (max_top - target_frame_height).max(vis.origin.y);
        }
    }
    Some(NSRect::new(
        NSPoint::new(current.origin.x, new_y),
        NSSize::new(current.size.width, target_frame_height),
    ))
}

fn primary_monitor_visible_size(app: &AppHandle) -> Option<(f64, f64)> {
    let monitor = app.primary_monitor().ok()??;
    let scale = monitor.scale_factor();
    let work = monitor.work_area().size.to_logical::<f64>(scale);
    Some((work.width, work.height))
}

#[path = "windows/native_resize.rs"]
mod native_resize;

unsafe extern "C" {
    static NSRunLoopCommonModes: *const objc2_foundation::NSString;
    fn objc_getAssociatedObject(object: *mut AnyObject, key: *const u8) -> *mut AnyObject;
    fn objc_setAssociatedObject(
        object: *mut AnyObject,
        key: *const u8,
        value: *mut AnyObject,
        policy: usize,
    );
}

#[cfg(feature = "ui-tests")]
#[path = "ui_tests.rs"]
mod ui_tests;
#[cfg(feature = "ui-tests")]
pub use ui_tests::start as start_ui_regression;

unsafe fn view_is_dark(view: *const AnyObject) -> bool {
    let appearance: *mut AnyObject = objc2::msg_send![view, effectiveAppearance];
    let names = objc2_foundation::NSArray::from_slice(&[
        objc2_foundation::ns_string!("NSAppearanceNameAqua"),
        objc2_foundation::ns_string!("NSAppearanceNameDarkAqua"),
    ]);
    let name: Option<Retained<objc2_foundation::NSString>> =
        objc2::msg_send![appearance, bestMatchFromAppearancesWithNames: &*names];
    name.is_some_and(|name| name.to_string().contains("Dark"))
}

fn palette_ink_rgb(dark: bool) -> (f64, f64, f64) {
    let [r, g, b] = nami::theme::active_theme().palette(dark).ink;
    (r, g, b)
}

const VIBRANCY_BLUR_VIEW_TAG: isize = 91_376_254;
const VIBRANCY_GLASS_VIEW_TAG: isize = 96_945_937;

fn should_hide_backdrop_vibrancy(
    wallpaper_visible: bool,
    opacity: u8,
    reduce_transparency: bool,
) -> bool {
    wallpaper_visible
        || reduce_transparency
        || nami::theme::normalize_window_opacity(opacity) == nami::theme::MAX_WINDOW_OPACITY
}

unsafe fn sync_backdrop_vibrancy_occlusion(content: *mut AnyObject) {
    if content.is_null() {
        return;
    }
    let subviews: *mut AnyObject = objc2::msg_send![content, subviews];
    if subviews.is_null() {
        return;
    }
    let count: usize = objc2::msg_send![subviews, count];
    let wallpaper_cls = <WallpaperSurface as objc2::ClassType>::class();
    let mut wallpaper_visible = false;
    let mut blur_view: *mut AnyObject = std::ptr::null_mut();
    let mut glass_view: *mut AnyObject = std::ptr::null_mut();
    // Both vibrancy views and WallpaperSurface are direct subviews of contentView;
    // scanning directly avoids descending into WKWebView's subview tree via viewWithTag:.
    for idx in 0..count {
        let view: *mut AnyObject = objc2::msg_send![subviews, objectAtIndex: idx];
        if view.is_null() {
            continue;
        }
        let is_wallpaper: bool = objc2::msg_send![view, isKindOfClass: wallpaper_cls];
        if is_wallpaper {
            let wallpaper = &*view.cast::<WallpaperSurface>();
            let hidden: bool = objc2::msg_send![wallpaper, isHidden];
            if !hidden && wallpaper.ivars().surface_loaded.get() {
                wallpaper_visible = true;
            }
            continue;
        }
        let tag: isize = objc2::msg_send![view, tag];
        if tag == VIBRANCY_BLUR_VIEW_TAG {
            blur_view = view;
        } else if tag == VIBRANCY_GLASS_VIEW_TAG {
            glass_view = view;
        }
    }
    if blur_view.is_null() && glass_view.is_null() {
        return;
    }
    let workspace: *mut AnyObject = objc2::msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
    let reduced: bool = objc2::msg_send![workspace, accessibilityDisplayShouldReduceTransparency];
    let should_hide = should_hide_backdrop_vibrancy(
        wallpaper_visible,
        nami::theme::active_window_opacity(),
        reduced,
    );
    for view in [blur_view, glass_view] {
        if !view.is_null() {
            let currently_hidden: bool = objc2::msg_send![view, isHidden];
            if currently_hidden != should_hide {
                let _: () = objc2::msg_send![view, setHidden: should_hide];
            }
        }
    }
}

fn translation_surface_gradient_rgba_for_opacity(
    dark: bool,
    reduced: bool,
    opacity: u8,
) -> ([f64; 4], [f64; 4]) {
    let alpha = if reduced {
        1.0_f64
    } else {
        f64::from(nami::theme::normalize_window_opacity(opacity)) / 100.0
    };
    let palette = nami::theme::active_theme().palette(dark);
    let [tr, tg, tb] = palette.gradient_top;
    let [br, bg, bb] = palette.gradient_bottom;
    ([tr, tg, tb, alpha], [br, bg, bb, alpha])
}

fn translation_surface_gradient_rgba(dark: bool, reduced: bool) -> ([f64; 4], [f64; 4]) {
    translation_surface_gradient_rgba_for_opacity(
        dark,
        reduced,
        nami::theme::active_window_opacity(),
    )
}

unsafe fn srgb_ns_color(rgba: [f64; 4]) -> Retained<AnyObject> {
    objc2::msg_send![
        objc2::class!(NSColor),
        colorWithSRGBRed: rgba[0],
        green: rgba[1],
        blue: rgba[2],
        alpha: rgba[3]
    ]
}

unsafe fn palette_ink_color(dark: bool, alpha: f64) -> *mut AnyObject {
    let (r, g, b) = palette_ink_rgb(dark);
    objc2::msg_send![objc2::class!(NSColor), colorWithSRGBRed: r, green: g, blue: b, alpha: alpha]
}

fn compute_wallpaper_image_frame(
    bounds_width: f64,
    bounds_height: f64,
    full_canvas_width: f64,
) -> NSRect {
    let width = if full_canvas_width.is_finite() && full_canvas_width > 0.0 {
        bounds_width.max(full_canvas_width)
    } else {
        bounds_width.max(0.0)
    };
    NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(width, bounds_height.max(0.0)),
    )
}

#[derive(Default)]
struct WallpaperSurfaceState {
    image_layer: RefCell<Option<Retained<AnyObject>>>,
    full_canvas_width: Cell<f64>,
    surface_loaded: Cell<bool>,
}

#[derive(Default)]
struct SettingsDropViewState {
    app: RefCell<Option<AppHandle>>,
    promise_queue: RefCell<Option<Retained<AnyObject>>>,
}

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSView)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = SettingsDropViewState]
    struct SettingsDropView;

    impl SettingsDropView {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, _drag_info: *mut AnyObject) -> usize {
            let Some(app) = self.ivars().app.borrow().clone() else {
                return 0;
            };
            let active = app
                .state::<AppState>()
                .settings_wallpaper_drop_active
                .load(Ordering::SeqCst);
            if !active {
                return 0;
            }
            crate::commands::emit_wallpaper_drop_event(&app, "wallpaper_drop_hover", true);
            1 // NSDragOperationCopy
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, _drag_info: *mut AnyObject) -> usize {
            let Some(app) = self.ivars().app.borrow().clone() else {
                return 0;
            };
            if app
                .state::<AppState>()
                .settings_wallpaper_drop_active
                .load(Ordering::SeqCst)
            {
                1
            } else {
                0
            }
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _drag_info: *mut AnyObject) {
            if let Some(app) = self.ivars().app.borrow().clone() {
                crate::commands::emit_wallpaper_drop_event(&app, "wallpaper_drop_hover", false);
            }
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare_for_drag_operation(&self, _drag_info: *mut AnyObject) -> objc2::runtime::Bool {
            let active = self
                .ivars()
                .app
                .borrow()
                .as_ref()
                .is_some_and(|app| {
                    app.state::<AppState>()
                        .settings_wallpaper_drop_active
                        .load(Ordering::SeqCst)
                });
            objc2::runtime::Bool::new(active)
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> *mut AnyObject {
            std::ptr::null_mut()
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag_operation(&self, drag_info: *mut AnyObject) -> objc2::runtime::Bool {
            let Some(app) = self.ivars().app.borrow().clone() else {
                return objc2::runtime::Bool::NO;
            };
            crate::commands::emit_wallpaper_drop_event(&app, "wallpaper_drop_hover", false);
            let state = app.state::<AppState>();
            if !state.settings_wallpaper_drop_active.load(Ordering::SeqCst) {
                return objc2::runtime::Bool::NO;
            }
            if drag_info.is_null() {
                crate::commands::emit_wallpaper_drop_event(
                    &app,
                    "wallpaper_drop_error",
                    "wallpaper_unsupported_format",
                );
                return objc2::runtime::Bool::YES;
            }
            let generation = state
                .wallpaper_drop_generation
                .fetch_add(1, Ordering::SeqCst)
                + 1;
            let queue = self.ivars().promise_queue.borrow().clone();
            unsafe {
                handle_settings_wallpaper_drop(app, generation, drag_info, queue);
            }
            objc2::runtime::Bool::YES
        }
    }
);

unsafe fn ns_url_to_file_path(url: *mut AnyObject) -> Option<std::path::PathBuf> {
    if url.is_null() {
        return None;
    }
    let is_file: bool = objc2::msg_send![url, isFileURL];
    if !is_file {
        return None;
    }
    let file_path_url: *mut AnyObject = objc2::msg_send![url, filePathURL];
    if file_path_url.is_null() {
        return None;
    }
    let path_obj: *mut AnyObject = objc2::msg_send![file_path_url, path];
    if path_obj.is_null() {
        return None;
    }
    let utf8: *const std::ffi::c_char = objc2::msg_send![path_obj, UTF8String];
    if utf8.is_null() {
        return None;
    }
    let s = std::ffi::CStr::from_ptr(utf8)
        .to_string_lossy()
        .into_owned();
    (!s.is_empty()).then(|| std::path::PathBuf::from(s))
}

unsafe fn collect_drop_file_paths(pb: *mut AnyObject) -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    let url_cls = objc2::class!(NSURL);
    let classes: Retained<AnyObject> =
        objc2::msg_send![objc2::class!(NSArray), arrayWithObject: url_cls];
    let items: *mut AnyObject = objc2::msg_send![
        pb,
        readObjectsForClasses: &*classes,
        options: std::ptr::null::<AnyObject>()
    ];
    if !items.is_null() {
        let count: usize = objc2::msg_send![items, count];
        for i in 0..count {
            let item: *mut AnyObject = objc2::msg_send![items, objectAtIndex: i];
            if let Some(path) = ns_url_to_file_path(item) {
                paths.push(path);
            }
        }
        if !paths.is_empty() {
            return paths;
        }
    }
    let legacy_type = objc2_foundation::ns_string!("NSFilenamesPboardType");
    let types: Retained<AnyObject> =
        objc2::msg_send![objc2::class!(NSArray), arrayWithObject: legacy_type];
    let avail: *mut AnyObject = objc2::msg_send![pb, availableTypeFromArray: &*types];
    if !avail.is_null() {
        let list: *mut AnyObject = objc2::msg_send![pb, propertyListForType: legacy_type];
        if !list.is_null() {
            let is_array: bool = objc2::msg_send![list, isKindOfClass: objc2::class!(NSArray)];
            if is_array {
                let count: usize = objc2::msg_send![list, count];
                for i in 0..count {
                    let item: *mut AnyObject = objc2::msg_send![list, objectAtIndex: i];
                    if item.is_null() {
                        continue;
                    }
                    let is_str: bool =
                        objc2::msg_send![item, isKindOfClass: objc2::class!(NSString)];
                    if !is_str {
                        continue;
                    }
                    let utf8: *const std::ffi::c_char = objc2::msg_send![item, UTF8String];
                    if !utf8.is_null() {
                        let s = std::ffi::CStr::from_ptr(utf8)
                            .to_string_lossy()
                            .into_owned();
                        if !s.is_empty() {
                            paths.push(std::path::PathBuf::from(s));
                        }
                    }
                }
            }
        }
    }
    paths
}

fn emit_wallpaper_drop_error(app: &AppHandle, code: &'static str) {
    crate::commands::emit_wallpaper_drop_event(app, "wallpaper_drop_error", code);
}

unsafe fn receive_promised_wallpaper(
    app: AppHandle,
    generation: u64,
    pb: *mut AnyObject,
    queue: Option<Retained<AnyObject>>,
) -> bool {
    let Some(promise_cls) = objc2::runtime::AnyClass::get(c"NSFilePromiseReceiver") else {
        return false;
    };
    let classes: Retained<AnyObject> =
        objc2::msg_send![objc2::class!(NSArray), arrayWithObject: promise_cls];
    let receivers: *mut AnyObject = objc2::msg_send![
        pb,
        readObjectsForClasses: &*classes,
        options: std::ptr::null::<AnyObject>()
    ];
    if receivers.is_null() {
        return false;
    }
    let count: usize = objc2::msg_send![receivers, count];
    if count > 1 {
        emit_wallpaper_drop_error(&app, "wallpaper_single_only");
        return true;
    }
    if count != 1 {
        return false;
    }
    let receiver: *mut AnyObject = objc2::msg_send![receivers, objectAtIndex: 0usize];
    let file_names: *mut AnyObject = objc2::msg_send![receiver, fileNames];
    if !file_names.is_null() {
        let name_count: usize = objc2::msg_send![file_names, count];
        if name_count > 1 {
            emit_wallpaper_drop_error(&app, "wallpaper_single_only");
            return true;
        }
    }
    let Ok(temp_dir) = crate::wallpaper::create_wallpaper_drop_temp_dir() else {
        emit_wallpaper_drop_error(&app, "wallpaper_io_failed");
        return true;
    };
    let op_queue = queue.unwrap_or_else(|| {
        let q: Retained<AnyObject> = objc2::msg_send![objc2::class!(NSOperationQueue), new];
        let _: () = objc2::msg_send![&*q, setMaxConcurrentOperationCount: 1isize];
        q
    });
    let dest_ns = objc2_foundation::NSString::from_str(&temp_dir.to_string_lossy());
    let dest_url: *mut AnyObject = objc2::msg_send![
        objc2::class!(NSURL),
        fileURLWithPath: &*dest_ns,
        isDirectory: true
    ];
    if dest_url.is_null() {
        let _ = std::fs::remove_dir_all(&temp_dir);
        emit_wallpaper_drop_error(&app, "wallpaper_io_failed");
        return true;
    }
    crate::commands::emit_wallpaper_drop_event(&app, "wallpaper_drop_busy", true);
    let opts: Retained<AnyObject> = objc2::msg_send![objc2::class!(NSDictionary), dictionary];
    let handled = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let app_cb = app;
    let temp_cb = temp_dir;
    let reader = RcBlock::new(move |file_url: *mut AnyObject, error: *mut AnyObject| {
        if handled.swap(1, Ordering::SeqCst) != 0 {
            return;
        }
        if !error.is_null() {
            let _ = std::fs::remove_dir_all(&temp_cb);
            emit_wallpaper_drop_error(&app_cb, "wallpaper_read_failed");
            return;
        }
        if let Some(path) = ns_url_to_file_path(file_url) {
            crate::commands::finish_native_wallpaper_drop(
                app_cb.clone(),
                generation,
                path,
                Some(temp_cb.clone()),
            );
        } else {
            let _ = std::fs::remove_dir_all(&temp_cb);
            emit_wallpaper_drop_error(&app_cb, "wallpaper_read_failed");
        }
    });
    let _: () = objc2::msg_send![
        receiver,
        receivePromisedFilesAtDestination: dest_url,
        options: &*opts,
        operationQueue: &*op_queue,
        reader: &*reader
    ];
    true
}

unsafe fn receive_pasteboard_wallpaper_image(
    app: AppHandle,
    generation: u64,
    pb: *mut AnyObject,
) -> bool {
    for (uti, ext) in [("public.png", "png"), ("public.jpeg", "jpg")] {
        let uti_ns = objc2_foundation::NSString::from_str(uti);
        let data: *mut AnyObject = objc2::msg_send![pb, dataForType: &*uti_ns];
        if data.is_null() {
            continue;
        }
        let len: usize = objc2::msg_send![data, length];
        if len == 0 {
            continue;
        }
        if len as u64 > crate::wallpaper::MAX_WALLPAPER_SOURCE_BYTES {
            emit_wallpaper_drop_error(&app, "wallpaper_too_large");
            return true;
        }
        let bytes_ptr: *const u8 = objc2::msg_send![data, bytes];
        if bytes_ptr.is_null() {
            continue;
        }
        let bytes = std::slice::from_raw_parts(bytes_ptr, len);
        let Ok(temp_dir) = crate::wallpaper::create_wallpaper_drop_temp_dir() else {
            emit_wallpaper_drop_error(&app, "wallpaper_io_failed");
            return true;
        };
        let file_path = temp_dir.join(format!("dropped.{ext}"));
        if std::fs::write(&file_path, bytes).is_err() {
            let _ = std::fs::remove_dir_all(&temp_dir);
            emit_wallpaper_drop_error(&app, "wallpaper_io_failed");
            return true;
        }
        crate::commands::emit_wallpaper_drop_event(&app, "wallpaper_drop_busy", true);
        crate::commands::finish_native_wallpaper_drop(app, generation, file_path, Some(temp_dir));
        return true;
    }
    false
}

unsafe fn handle_settings_wallpaper_drop(
    app: AppHandle,
    generation: u64,
    drag_info: *mut AnyObject,
    queue: Option<Retained<AnyObject>>,
) {
    let pb: *mut AnyObject = objc2::msg_send![drag_info, draggingPasteboard];
    if pb.is_null() {
        emit_wallpaper_drop_error(&app, "wallpaper_unsupported_format");
        return;
    }

    // Priority 1: Direct file URLs / legacy filenames (Finder, Desktop, etc.).
    let mut paths = collect_drop_file_paths(pb);
    if paths.len() > 1 {
        emit_wallpaper_drop_error(&app, "wallpaper_single_only");
        return;
    }
    if paths.len() == 1 {
        crate::commands::emit_wallpaper_drop_event(&app, "wallpaper_drop_busy", true);
        crate::commands::finish_native_wallpaper_drop(app, generation, paths.remove(0), None);
        return;
    }

    // Priority 2: Modern file promises (Photos.app PNG/HEIC/edited/iCloud, Mail, etc.).
    if receive_promised_wallpaper(app.clone(), generation, pb, queue) {
        return;
    }

    // Priority 3: Raw pasteboard image bytes (browsers / screenshots / direct bitmap drags).
    if receive_pasteboard_wallpaper_image(app.clone(), generation, pb) {
        return;
    }

    // Priority 4: Unrecognized / unsupported drag payload.
    emit_wallpaper_drop_error(&app, "wallpaper_unsupported_format");
}

unsafe fn install_settings_drop_host(app: &AppHandle, window: &Window, wk: *mut AnyObject) {
    let Some(marker) = objc2::MainThreadMarker::new() else {
        return;
    };
    let Ok(native) = window.ns_window() else {
        return;
    };
    let native = native.cast::<AnyObject>();
    let content: *mut AnyObject = objc2::msg_send![native, contentView];
    if content.is_null() || wk.is_null() {
        return;
    }

    // Unregister WKWebView's own drag types so drags bubble to SettingsDropView.
    let _: () = objc2::msg_send![wk, unregisterDraggedTypes];
    let subviews: *mut AnyObject = objc2::msg_send![wk, subviews];
    if !subviews.is_null() {
        let count: usize = objc2::msg_send![subviews, count];
        for i in 0..count {
            let sub: *mut AnyObject = objc2::msg_send![subviews, objectAtIndex: i];
            if !sub.is_null() {
                let _: () = objc2::msg_send![sub, unregisterDraggedTypes];
            }
        }
    }

    let bounds: NSRect = objc2::msg_send![content, bounds];
    let drop_view = SettingsDropView::alloc(marker).set_ivars(SettingsDropViewState::default());
    let drop_view: Retained<SettingsDropView> =
        objc2::msg_send![super(drop_view), initWithFrame: bounds];
    let queue: Retained<AnyObject> = objc2::msg_send![objc2::class!(NSOperationQueue), new];
    let _: () = objc2::msg_send![&*queue, setMaxConcurrentOperationCount: 1isize];
    *drop_view.ivars().app.borrow_mut() = Some(app.clone());
    *drop_view.ivars().promise_queue.borrow_mut() = Some(queue);
    let _: () = objc2::msg_send![&*drop_view, setAutoresizingMask: 18usize];

    let types: Retained<AnyObject> = objc2::msg_send![objc2::class!(NSMutableArray), array];
    for uti in [
        "public.file-url",
        "NSFilenamesPboardType",
        "public.png",
        "public.jpeg",
        "public.tiff",
    ] {
        let s = objc2_foundation::NSString::from_str(uti);
        let _: () = objc2::msg_send![&*types, addObject: &*s];
    }
    if let Some(promise_cls) = objc2::runtime::AnyClass::get(c"NSFilePromiseReceiver") {
        let readable: *mut AnyObject = objc2::msg_send![promise_cls, readableDraggedTypes];
        if !readable.is_null() {
            let _: () = objc2::msg_send![&*types, addObjectsFromArray: readable];
        }
    }
    let _: () = objc2::msg_send![
        content,
        addSubview: &*drop_view,
        positioned: 1isize,
        relativeTo: wk
    ];
    let _: () = objc2::msg_send![&*drop_view, registerForDraggedTypes: &*types];
}

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSView)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = WallpaperSurfaceState]
    struct WallpaperSurface;

    impl WallpaperSurface {
        #[unsafe(method(layout))]
        fn layout(&self) {
            unsafe {
                let _: () = objc2::msg_send![super(self), layout];
            }
            self.layout_image_layer();
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: objc2_foundation::NSSize) {
            unsafe {
                let _: () = objc2::msg_send![super(self), setFrameSize: size];
            }
            self.layout_image_layer();
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: objc2_foundation::NSPoint) -> *mut AnyObject {
            std::ptr::null_mut()
        }
    }
);

impl WallpaperSurface {
    unsafe fn setup_hosting_layers(&self, full_canvas_width: f64) {
        self.ivars().full_canvas_width.set(full_canvas_width);
        let Some(cls) = objc2::runtime::AnyClass::get(c"CALayer") else {
            return;
        };
        let null: *mut AnyObject = objc2::msg_send![objc2::class!(NSNull), null];
        let actions: Retained<AnyObject> =
            objc2::msg_send![objc2::class!(NSMutableDictionary), new];
        for key in [
            objc2_foundation::ns_string!("bounds"),
            objc2_foundation::ns_string!("position"),
            objc2_foundation::ns_string!("frame"),
            objc2_foundation::ns_string!("contents"),
            objc2_foundation::ns_string!("hidden"),
            objc2_foundation::ns_string!("sublayers"),
        ] {
            let _: () = objc2::msg_send![&*actions, setObject: null, forKey: key];
        }
        let root_layer: Retained<AnyObject> = objc2::msg_send![cls, new];
        let _: () = objc2::msg_send![&*root_layer, setActions: &*actions];
        let _: () = objc2::msg_send![&*root_layer, setMasksToBounds: true];
        let _: () = objc2::msg_send![&*root_layer, setCornerRadius: 20.0_f64];
        let _: () = objc2::msg_send![
            &*root_layer,
            setCornerCurve: objc2_foundation::ns_string!("continuous")
        ];

        let image_layer: Retained<AnyObject> = objc2::msg_send![cls, new];
        let _: () = objc2::msg_send![&*image_layer, setActions: &*actions];
        let _: () = objc2::msg_send![
            &*image_layer,
            setContentsGravity: objc2_foundation::ns_string!("resizeAspectFill")
        ];
        let _: () = objc2::msg_send![&*image_layer, setMasksToBounds: true];
        let _: () = objc2::msg_send![&*root_layer, addSublayer: &*image_layer];

        // Layer-hosting order: assign setLayer: BEFORE setWantsLayer: true.
        let _: () = objc2::msg_send![self, setLayer: &*root_layer];
        let _: () = objc2::msg_send![self, setWantsLayer: true];
        let _: () = objc2::msg_send![self, setLayerContentsRedrawPolicy: 0isize];
        *self.ivars().image_layer.borrow_mut() = Some(image_layer);
        self.layout_image_layer();
    }

    fn set_full_canvas_width(&self, full_canvas_width: f64) {
        if (self.ivars().full_canvas_width.get() - full_canvas_width).abs() < 0.5 {
            return;
        }
        self.ivars().full_canvas_width.set(full_canvas_width);
        self.layout_image_layer();
    }

    fn layout_image_layer(&self) {
        let Some(image_layer) = self.ivars().image_layer.borrow().clone() else {
            return;
        };
        unsafe {
            let bounds: NSRect = objc2::msg_send![self, bounds];
            let frame = compute_wallpaper_image_frame(
                bounds.size.width,
                bounds.size.height,
                self.ivars().full_canvas_width.get(),
            );
            without_ca_actions(|| {
                let _: () = objc2::msg_send![&*image_layer, setFrame: frame];
            });
        }
    }

    fn refresh_layer(&self) {
        let Some(image_layer) = self.ivars().image_layer.borrow().clone() else {
            return;
        };
        unsafe {
            let surface = crate::wallpaper::active_wallpaper_surface();
            let root_layer: *mut AnyObject = objc2::msg_send![self, layer];
            without_ca_actions(|| {
                if let Some(surface) = surface {
                    let _: () = objc2::msg_send![self, setHidden: false];
                    let _: () = objc2::msg_send![&*image_layer, setContents: surface.as_ptr().cast::<AnyObject>()];
                    let _: () = objc2::msg_send![&*image_layer, setOpaque: true];
                    if !root_layer.is_null() {
                        let _: () = objc2::msg_send![root_layer, setOpaque: true];
                    }
                    self.ivars().surface_loaded.set(true);
                    self.layout_image_layer();
                } else {
                    let _: () =
                        objc2::msg_send![&*image_layer, setContents: std::ptr::null::<AnyObject>()];
                    let _: () = objc2::msg_send![&*image_layer, setOpaque: false];
                    if !root_layer.is_null() {
                        let _: () = objc2::msg_send![root_layer, setOpaque: false];
                    }
                    let _: () = objc2::msg_send![self, setHidden: true];
                    self.ivars().surface_loaded.set(false);
                }
            });
            let content: *mut AnyObject = objc2::msg_send![self, superview];
            if !content.is_null() {
                sync_backdrop_vibrancy_occlusion(content);
            }
        }
    }

    fn clear_surface(&self) {
        let Some(image_layer) = self.ivars().image_layer.borrow().clone() else {
            return;
        };
        unsafe {
            let root_layer: *mut AnyObject = objc2::msg_send![self, layer];
            without_ca_actions(|| {
                let _: () =
                    objc2::msg_send![&*image_layer, setContents: std::ptr::null::<AnyObject>()];
                let _: () = objc2::msg_send![&*image_layer, setOpaque: false];
                if !root_layer.is_null() {
                    let _: () = objc2::msg_send![root_layer, setOpaque: false];
                }
                self.ivars().surface_loaded.set(false);
            });
            let content: *mut AnyObject = objc2::msg_send![self, superview];
            if !content.is_null() {
                sync_backdrop_vibrancy_occlusion(content);
            }
        }
    }

    fn ensure_surface_loaded(&self) {
        if self.ivars().surface_loaded.get() || !crate::wallpaper::has_active_wallpaper_path() {
            return;
        }
        self.refresh_layer();
    }
}

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSView)]
    #[thread_kind = objc2::MainThreadOnly]
    struct TranslationSurface;

    impl TranslationSurface {
        #[unsafe(method(makeBackingLayer))]
        fn make_backing_layer(&self) -> *mut AnyObject {
            unsafe {
                if let Some(cls) = objc2::runtime::AnyClass::get(c"CAGradientLayer") {
                    let layer: *mut AnyObject = objc2::msg_send![cls, layer];
                    if !layer.is_null() {
                        let null: *mut AnyObject = objc2::msg_send![objc2::class!(NSNull), null];
                        let actions: Retained<AnyObject> =
                            objc2::msg_send![objc2::class!(NSMutableDictionary), new];
                        for key in [
                            objc2_foundation::ns_string!("bounds"),
                            objc2_foundation::ns_string!("position"),
                            objc2_foundation::ns_string!("frame"),
                            objc2_foundation::ns_string!("colors"),
                            objc2_foundation::ns_string!("locations"),
                            objc2_foundation::ns_string!("startPoint"),
                            objc2_foundation::ns_string!("endPoint"),
                            objc2_foundation::ns_string!("backgroundColor"),
                        ] {
                            let _: () = objc2::msg_send![&*actions, setObject: null, forKey: key];
                        }
                        let _: () = objc2::msg_send![layer, setActions: &*actions];
                    }
                    layer
                } else {
                    objc2::msg_send![super(self), makeBackingLayer]
                }
            }
        }

        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool { true }

        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            self.refresh_layer();
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            unsafe { let _: () = objc2::msg_send![super(self), viewDidChangeEffectiveAppearance]; }
            self.refresh_layer();
        }

        #[unsafe(method(accessibilityChanged:))]
        fn accessibility_changed(&self, _: *mut objc2::runtime::AnyObject) {
            self.refresh_layer();
            unsafe {
                let content: *mut AnyObject = objc2::msg_send![self, superview];
                if !content.is_null() {
                    sync_backdrop_vibrancy_occlusion(content);
                }
            }
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: objc2_foundation::NSPoint) -> *mut objc2::runtime::AnyObject {
            std::ptr::null_mut()
        }
    }
);

impl TranslationSurface {
    fn refresh_layer(&self) {
        unsafe {
            let dark = view_is_dark((self as *const Self).cast());
            let workspace: *mut objc2::runtime::AnyObject =
                objc2::msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
            let reduced: bool =
                objc2::msg_send![workspace, accessibilityDisplayShouldReduceTransparency];
            let (top, bottom) = translation_surface_gradient_rgba(dark, reduced);
            let top_color = srgb_ns_color(top);
            let bottom_color = srgb_ns_color(bottom);
            let layer: *mut objc2::runtime::AnyObject = objc2::msg_send![self, layer];
            if layer.is_null() {
                return;
            }
            let tx_cls = objc2::runtime::AnyClass::get(c"CATransaction");
            if let Some(tx) = tx_cls {
                let _: () = objc2::msg_send![tx, begin];
                let _: () = objc2::msg_send![tx, setDisableActions: true];
            }
            let is_gradient = objc2::runtime::AnyClass::get(c"CAGradientLayer")
                .is_some_and(|cls| objc2::msg_send![layer, isKindOfClass: cls]);
            if is_gradient {
                let top_cg_raw: *mut std::ffi::c_void = objc2::msg_send![&*top_color, CGColor];
                let bottom_cg_raw: *mut std::ffi::c_void =
                    objc2::msg_send![&*bottom_color, CGColor];
                let colors: Retained<AnyObject> =
                    objc2::msg_send![objc2::class!(NSMutableArray), arrayWithCapacity: 2usize];
                let _: () = objc2::msg_send![&*colors, addObject: top_cg_raw.cast::<AnyObject>()];
                let _: () =
                    objc2::msg_send![&*colors, addObject: bottom_cg_raw.cast::<AnyObject>()];
                let loc_start: Retained<AnyObject> =
                    objc2::msg_send![objc2::class!(NSNumber), numberWithDouble: 0.0_f64];
                let loc_end: Retained<AnyObject> =
                    objc2::msg_send![objc2::class!(NSNumber), numberWithDouble: 1.0_f64];
                let locations: Retained<AnyObject> =
                    objc2::msg_send![objc2::class!(NSMutableArray), arrayWithCapacity: 2usize];
                let _: () = objc2::msg_send![&*locations, addObject: &*loc_start];
                let _: () = objc2::msg_send![&*locations, addObject: &*loc_end];
                let flipped: bool = objc2::msg_send![layer, isGeometryFlipped];
                let (start_pt, end_pt) = if flipped {
                    (NSPoint::new(0.5, 0.0), NSPoint::new(0.5, 1.0))
                } else {
                    (NSPoint::new(0.5, 1.0), NSPoint::new(0.5, 0.0))
                };
                // Configurable theme gradient alpha over macOS native glass; 100% opaque gradient when Reduce Transparency is enabled.
                let _: () = objc2::msg_send![layer, setBackgroundColor: std::ptr::null::<std::ffi::c_void>()];
                let _: () = objc2::msg_send![layer, setColors: &*colors];
                let _: () = objc2::msg_send![layer, setLocations: &*locations];
                let _: () = objc2::msg_send![layer, setStartPoint: start_pt];
                let _: () = objc2::msg_send![layer, setEndPoint: end_pt];
            } else {
                let cg_color: *mut std::ffi::c_void = objc2::msg_send![&*top_color, CGColor];
                let _: () = objc2::msg_send![layer, setBackgroundColor: cg_color];
            }
            if let Some(tx) = tx_cls {
                let _: () = objc2::msg_send![tx, commit];
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StageMode {
    Explicit,
    NativeResize,
}

impl StageMode {
    fn raw(self) -> u32 {
        match self {
            Self::Explicit => 0,
            Self::NativeResize => 1,
        }
    }

    fn from_raw(value: u32) -> Self {
        match value {
            1 => Self::NativeResize,
            _ => Self::Explicit,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct StageGeometry {
    mode: StageMode,
    clipboard_extent: f64,
    detail_extent: f64,
    clipboard_width: f64,
    right_width: f64,
    clipboard_visible: bool,
    right_visible: bool,
    detail_side: ClipboardDetailSide,
    resize_pane: NativeResizePane,
}

impl StageGeometry {
    fn explicit(
        state: &WindowState,
        clipboard_extent: f64,
        detail_extent: f64,
        right_width: f64,
    ) -> Self {
        Self {
            mode: StageMode::Explicit,
            clipboard_extent,
            detail_extent,
            clipboard_width: state.clipboard_width,
            right_width,
            clipboard_visible: state.clipboard_visible,
            right_visible: state.right_visible(),
            detail_side: state.clipboard_detail_side,
            resize_pane: state.native_resize_pane,
        }
    }

    fn is_left_detail(self) -> bool {
        self.detail_side == ClipboardDetailSide::Left
    }

    fn frames(self, width: f64) -> StageFrames {
        let width = width.max(0.0);
        let clipboard_width = self.clipboard_width.max(0.0);
        let right_width = self.right_width.max(0.0);
        let left_detail = self.is_left_detail();
        match self.mode {
            StageMode::Explicit => {
                if left_detail {
                    let detail_extent = if self.clipboard_visible && self.clipboard_extent > 0.0 {
                        (width - self.clipboard_extent).max(0.0)
                    } else {
                        self.detail_extent.max(0.0)
                    };
                    StageFrames {
                        history: StageFrame {
                            x: detail_extent,
                            width: clipboard_width,
                        },
                        translation: StageFrame {
                            x: detail_extent - right_width,
                            width: right_width,
                        },
                    }
                } else {
                    StageFrames {
                        history: StageFrame {
                            x: self.clipboard_extent - clipboard_width,
                            width: clipboard_width,
                        },
                        translation: StageFrame {
                            x: self.clipboard_extent,
                            width: right_width,
                        },
                    }
                }
            }
            StageMode::NativeResize => {
                if !self.clipboard_visible {
                    StageFrames {
                        history: StageFrame {
                            x: -clipboard_width,
                            width: clipboard_width,
                        },
                        translation: StageFrame { x: 0.0, width },
                    }
                } else if !self.right_visible {
                    StageFrames {
                        history: StageFrame { x: 0.0, width },
                        translation: StageFrame {
                            x: if left_detail { -right_width } else { width },
                            width: right_width,
                        },
                    }
                } else {
                    let (list_w, detail_w) = match self.resize_pane {
                        NativeResizePane::Detail => {
                            (clipboard_width, (width - clipboard_width).max(0.0))
                        }
                        NativeResizePane::Clipboard => {
                            ((width - right_width).max(0.0), right_width)
                        }
                    };
                    if left_detail {
                        StageFrames {
                            history: StageFrame {
                                x: detail_w,
                                width: list_w,
                            },
                            translation: StageFrame {
                                x: 0.0,
                                width: detail_w,
                            },
                        }
                    } else {
                        StageFrames {
                            history: StageFrame {
                                x: 0.0,
                                width: list_w,
                            },
                            translation: StageFrame {
                                x: list_w,
                                width: detail_w,
                            },
                        }
                    }
                }
            }
        }
    }

    fn seam(self, width: f64) -> f64 {
        let frames = self.frames(width);
        if self.is_left_detail() {
            frames.history.x
        } else {
            frames.translation.x
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct StageFrame {
    x: f64,
    width: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct StageFrames {
    history: StageFrame,
    translation: StageFrame,
}

const DIVIDER_STROKE_WIDTH: f64 = 1.0;
const DIVIDER_GRADIENT_LOCATIONS: [f64; 9] = [0.0, 0.06, 0.16, 0.30, 0.50, 0.70, 0.84, 0.94, 1.0];
const DIVIDER_GRADIENT_WEIGHTS: [f64; 9] = [0.0, 0.12, 0.44, 0.80, 1.0, 0.80, 0.44, 0.12, 0.0];

fn divider_alpha(dark: bool) -> f64 {
    if dark {
        0.26
    } else {
        0.22
    }
}

fn normalized_backing_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale >= 1.0 {
        scale
    } else {
        1.0
    }
}

fn divider_stroke_width(scale: f64) -> f64 {
    let scale = normalized_backing_scale(scale);
    (DIVIDER_STROKE_WIDTH * scale).round() / scale
}

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSView)]
    #[thread_kind = objc2::MainThreadOnly]
    struct RecordsDivider;
    impl RecordsDivider {
        #[unsafe(method(tag))]
        fn tag(&self) -> isize { 206 }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            unsafe {
                let bounds: NSRect = objc2::msg_send![self, bounds];
                let dark = view_is_dark((self as *const Self).cast());
                let window: *mut AnyObject = objc2::msg_send![self, window];
                let raw_scale: f64 = if window.is_null() {
                    1.0
                } else {
                    objc2::msg_send![window, backingScaleFactor]
                };
                let scale = normalized_backing_scale(raw_scale);
                let stroke = divider_stroke_width(scale);
                let peak = divider_alpha(dark);
                let colors: Retained<AnyObject> = objc2::msg_send![objc2::class!(NSMutableArray), new];
                for weight in DIVIDER_GRADIENT_WEIGHTS {
                    let color = palette_ink_color(dark, peak * weight);
                    let _: () = objc2::msg_send![&*colors, addObject: color];
                }
                let space: *mut AnyObject = objc2::msg_send![objc2::class!(NSColorSpace), sRGBColorSpace];
                let gradient: *mut AnyObject = objc2::msg_send![objc2::class!(NSGradient), alloc];
                let gradient: *mut AnyObject = objc2::msg_send![gradient, initWithColors: &*colors, atLocations: DIVIDER_GRADIENT_LOCATIONS.as_ptr(), colorSpace: space];
                if let Some(gradient) = Retained::from_raw(gradient) {
                    let x = ((bounds.size.width - stroke) * scale).floor() / scale;
                    let _: () = objc2::msg_send![&*gradient, drawInRect: NSRect::new(NSPoint::new(x, 0.0), NSSize::new(stroke, bounds.size.height)), angle: 90.0_f64];
                }
            }
        }
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance(&self) { unsafe { let _: () = objc2::msg_send![super(self), viewDidChangeEffectiveAppearance]; } self.setNeedsDisplay(true); }
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> *mut AnyObject { std::ptr::null_mut() }
    }
);

fn should_lock_motion_cursor(animating: bool, detail_side: ClipboardDetailSide) -> bool {
    animating && detail_side == ClipboardDetailSide::Left
}

fn should_swallow_motion_cursor_event(event_window_ptr: usize, target_window_ptr: usize) -> bool {
    target_window_ptr != 0 && event_window_ptr == target_window_ptr
}

#[derive(Default)]
struct StageState {
    mode: Cell<u32>,
    clipboard_extent: Cell<f64>,
    detail_extent: Cell<f64>,
    clipboard_width: Cell<f64>,
    right_width: Cell<f64>,
    clipboard_visible: Cell<bool>,
    right_visible: Cell<bool>,
    detail_side: Cell<ClipboardDetailSide>,
    resize_pane: Cell<NativeResizePane>,
    animating: Cell<bool>,
    geometry_version: Cell<u64>,
    applied_version: Cell<u64>,
    detail_view: Cell<usize>,
    clipboard_view: Cell<usize>,
    divider_view: Cell<usize>,
    motion_link: RefCell<Option<Retained<AnyObject>>>,
    motion_cursor: RefCell<Option<Retained<AnyObject>>>,
    motion_event_monitor: RefCell<Option<Retained<AnyObject>>>,
    app: RefCell<Option<AppHandle>>,
    tracking_area: RefCell<Option<Retained<AnyObject>>>,
}

impl StageState {
    fn geometry(&self) -> StageGeometry {
        StageGeometry {
            mode: StageMode::from_raw(self.mode.get()),
            clipboard_extent: self.clipboard_extent.get(),
            detail_extent: self.detail_extent.get(),
            clipboard_width: self.clipboard_width.get(),
            right_width: self.right_width.get(),
            clipboard_visible: self.clipboard_visible.get(),
            right_visible: self.right_visible.get(),
            detail_side: self.detail_side.get(),
            resize_pane: self.resize_pane.get(),
        }
    }
}

const SPRING_MAX_FPS: f64 = 60.0;
// Allow 0.5 ms VSync jitter so a 60 Hz display does not drop to 30 Hz while still
// skipping intermediate 120 Hz (8.33 ms) and 240 Hz (4.17 ms) display-link ticks.
const SPRING_MIN_STEP_SECS: f64 = (1.0 / SPRING_MAX_FPS) - 0.0005;

fn should_step_spring_tick(last_step_elapsed: Option<f64>, elapsed: f64, settled: bool) -> bool {
    if settled {
        return true;
    }
    match last_step_elapsed {
        None => true,
        Some(last) => elapsed - last >= SPRING_MIN_STEP_SECS,
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CAFrameRateRange {
    minimum: f32,
    maximum: f32,
    preferred: f32,
}

unsafe impl objc2::Encode for CAFrameRateRange {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
        "CAFrameRateRange",
        &[
            <f32 as objc2::Encode>::ENCODING,
            <f32 as objc2::Encode>::ENCODING,
            <f32 as objc2::Encode>::ENCODING,
        ],
    );
}

struct MotionDriverState {
    app: AppHandle,
    window: Window,
    start: PanelFrame,
    target: PanelFrame,
    velocity: PanelFrame,
    revision: u64,
    start_ns_y: f64,
    target_ns_y: f64,
    height: f64,
    left_detail: bool,
    began: std::time::Instant,
    last_step_elapsed: Cell<Option<f64>>,
}

objc2::define_class!(
    #[unsafe(super = objc2_foundation::NSObject)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = MotionDriverState]
    struct MotionDisplayLinkTarget;

    impl MotionDisplayLinkTarget {
        #[unsafe(method(step:))]
        fn step(&self, link: *mut AnyObject) {
            let driver = self.ivars();
            let elapsed = driver.began.elapsed().as_secs_f64();
            let (raw_frame, raw_speed) = driver.start.spring_for_side(
                driver.target,
                driver.velocity,
                elapsed,
                driver.left_detail,
            );
            let raw_settled = raw_frame.settled(driver.target, raw_speed);
            if !should_step_spring_tick(driver.last_step_elapsed.get(), elapsed, raw_settled) {
                return;
            }
            driver.last_step_elapsed.set(Some(elapsed));
            match advance_motion_sample(
                &driver.app,
                &driver.window,
                driver.start,
                driver.target,
                raw_frame,
                raw_speed,
                driver.revision,
                driver.start_ns_y,
                driver.target_ns_y,
                elapsed,
                driver.height,
                driver.left_detail,
            ) {
                Ok(true) => {}
                Ok(false) => {
                    if let Ok(stage) = clipboard_stage(&driver.window) {
                        stage.clear_motion_link(link);
                    }
                    unsafe {
                        let _: () = objc2::msg_send![link, invalidate];
                    }
                }
                Err(code) => {
                    if let Ok(stage) = clipboard_stage(&driver.window) {
                        stage.clear_motion_link(link);
                    }
                    unsafe {
                        let _: () = objc2::msg_send![link, invalidate];
                    }
                    let _ = driver.window.emit("layout_error", code);
                }
            }
        }
    }
);

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSView)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = StageState]
    struct TranslationStage;

    impl TranslationStage {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: objc2_foundation::NSPoint) -> *mut AnyObject {
            unsafe {
                let edge: *mut AnyObject = objc2::msg_send![self, viewWithTag: 301isize];
                if !edge.is_null() {
                    let hit: *mut AnyObject = objc2::msg_send![edge, hitTest: point];
                    if !hit.is_null() { return hit; }
                }
                let state = self.ivars();
                let bounds: objc2_foundation::NSRect = objc2::msg_send![self, bounds];
                let seam = state.geometry().seam(bounds.size.width);
                if state.clipboard_visible.get() && state.right_visible.get()
                    && point.x >= seam - 6.0 && point.x < seam + 6.0 && point.y >= native_resize::EDGE && point.y < bounds.size.height-native_resize::EDGE {
                    let cached = state.divider_view.get() as *mut AnyObject;
                    if !cached.is_null() {
                        return cached;
                    }
                    let divider: *mut AnyObject = objc2::msg_send![self, viewWithTag: 206isize];
                    if !divider.is_null() {
                        state.divider_view.set(divider as usize);
                    }
                    return divider;
                }
                objc2::msg_send![super(self), hitTest: point]
            }
        }

        #[unsafe(method(resetCursorRects))]
        fn cursors(&self) {
            unsafe {
                let state = self.ivars();
                if let Some(cursor) = state.motion_cursor.borrow().as_ref() {
                    let bounds: objc2_foundation::NSRect = objc2::msg_send![self, bounds];
                    let _: () = objc2::msg_send![self, addCursorRect: bounds, cursor: &**cursor];
                    return;
                }
                if !state.clipboard_visible.get() || !state.right_visible.get() { return; }
                let bounds: objc2_foundation::NSRect = objc2::msg_send![self, bounds];
                let seam = state.geometry().seam(bounds.size.width);
                let area = objc2_foundation::NSRect::new(objc2_foundation::NSPoint::new(seam-6.0,native_resize::EDGE),objc2_foundation::NSSize::new(12.0,(bounds.size.height-2.0*native_resize::EDGE).max(0.0)));
                let cursor: *mut AnyObject = objc2::msg_send![objc2::class!(NSCursor), resizeLeftRightCursor];
                let _: () = objc2::msg_send![self, addCursorRect: area, cursor: cursor];
            }
        }

        #[unsafe(method(cursorUpdate:))]
        fn cursor_update(&self, event: *mut AnyObject) {
            unsafe {
                if let Some(cursor) = self.ivars().motion_cursor.borrow().as_ref() {
                    let _: () = objc2::msg_send![&**cursor, set];
                    return;
                }
                let _: () = objc2::msg_send![super(self), cursorUpdate: event];
            }
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            self.apply_frames();
            unsafe {
                let _: () = objc2::msg_send![super(self), layout];
            }
        }

        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews(&self, old_size: objc2_foundation::NSSize) {
            unsafe {
                let _: () = objc2::msg_send![super(self), resizeSubviewsWithOldSize: old_size];
            }
            self.apply_frames();
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: *mut AnyObject) {
            unsafe { handle_stage_key_down(event); }
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: *mut AnyObject) {
            if let Some(app) = self.ivars().app.borrow().as_ref() {
                reset_host_webviews_hover(app, "clipboard");
            }
        }

        #[unsafe(method(setStageView:forTag:))]
        fn set_stage_view(&self, view: *mut AnyObject, tag: isize) {
            match tag {
                STAGE_DETAIL_TAG => self.ivars().detail_view.set(view as usize),
                STAGE_CLIPBOARD_TAG => self.ivars().clipboard_view.set(view as usize),
                _ => {}
            }
        }
    }
);

impl TranslationStage {
    fn sync_motion_cursor(&self, lock: bool) {
        let state = self.ivars();
        if !lock {
            let monitor = state.motion_event_monitor.borrow_mut().take();
            let had_monitor = monitor.is_some();
            if let Some(monitor) = monitor {
                unsafe { NSEvent::removeMonitor(&monitor) };
            }
            let had_cursor = state.motion_cursor.borrow_mut().take().is_some();
            if had_monitor || had_cursor {
                unsafe {
                    let window: *mut AnyObject = objc2::msg_send![self, window];
                    if !window.is_null() {
                        let _: () = objc2::msg_send![window, invalidateCursorRectsForView: self];
                    }
                }
            }
            return;
        }
        if state.motion_cursor.borrow().is_some() && state.motion_event_monitor.borrow().is_some() {
            return;
        }
        unsafe {
            let window: *mut AnyObject = objc2::msg_send![self, window];
            if window.is_null() {
                return;
            }
            if state.motion_cursor.borrow().is_none() {
                let cursor: Option<Retained<AnyObject>> =
                    objc2::msg_send![objc2::class!(NSCursor), currentCursor];
                let Some(cursor) = cursor else {
                    return;
                };
                *state.motion_cursor.borrow_mut() = Some(cursor);
            }
            if state.motion_event_monitor.borrow().is_none() {
                let target_window_ptr = window as usize;
                let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
                    let event_window: *mut AnyObject = objc2::msg_send![event.as_ptr(), window];
                    if should_swallow_motion_cursor_event(event_window as usize, target_window_ptr)
                    {
                        std::ptr::null_mut()
                    } else {
                        event.as_ptr()
                    }
                });
                let mask = NSEventMask::MouseEntered
                    | NSEventMask::MouseExited
                    | NSEventMask::CursorUpdate;
                let monitor = NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler);
                *state.motion_event_monitor.borrow_mut() = monitor;
            }
            let _: () = objc2::msg_send![window, invalidateCursorRectsForView: self];
        }
    }

    fn invalidate_motion_link(&self) {
        if let Some(link) = self.ivars().motion_link.borrow_mut().take() {
            unsafe {
                let _: () = objc2::msg_send![&*link, invalidate];
            }
        }
    }

    fn stop_motion(&self) {
        self.sync_motion_cursor(false);
        self.invalidate_motion_link();
    }

    fn set_motion_link(&self, link: Retained<AnyObject>) {
        self.invalidate_motion_link();
        *self.ivars().motion_link.borrow_mut() = Some(link);
    }

    fn clear_motion_link(&self, pointer: *mut AnyObject) {
        let cleared = {
            let mut slot = self.ivars().motion_link.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|current| std::ptr::eq(Retained::as_ptr(current), pointer))
            {
                slot.take();
                true
            } else {
                false
            }
        };
        if cleared {
            self.sync_motion_cursor(false);
        }
    }

    fn apply_frames(&self) {
        let state = self.ivars();
        state.applied_version.set(state.geometry_version.get());
        let geometry = state.geometry();
        unsafe {
            let bounds: objc2_foundation::NSRect = objc2::msg_send![self, bounds];
            let frames = geometry.frames(bounds.size.width);
            let tx_cls = objc2::runtime::AnyClass::get(c"CATransaction");
            if let Some(tx) = tx_cls {
                let _: () = objc2::msg_send![tx, begin];
                let _: () = objc2::msg_send![tx, setDisableActions: true];
            }
            for (pointer, frame) in [
                (state.clipboard_view.get(), frames.history),
                (state.detail_view.get(), frames.translation),
            ] {
                if pointer == 0 {
                    continue;
                }
                let view = pointer as *mut AnyObject;
                let rect = objc2_foundation::NSRect::new(
                    objc2_foundation::NSPoint::new(bounds.origin.x + frame.x, bounds.origin.y),
                    objc2_foundation::NSSize::new(frame.width, bounds.size.height),
                );
                let current: objc2_foundation::NSRect = objc2::msg_send![view, frame];
                if current != rect {
                    if current.size == rect.size {
                        let _: () = objc2::msg_send![view, setFrameOrigin: rect.origin];
                    } else {
                        let _: () = objc2::msg_send![view, setFrame: rect];
                    }
                }
            }
            let detail_shown = state.right_visible.get()
                || (geometry.mode == StageMode::Explicit
                    && bounds.size.width > geometry.clipboard_extent + 0.5);
            let mut divider = state.divider_view.get() as *mut AnyObject;
            if divider.is_null() {
                divider = objc2::msg_send![self, viewWithTag: 206isize];
                if !divider.is_null() {
                    state.divider_view.set(divider as usize);
                }
            }
            if !divider.is_null() {
                let seam = geometry.seam(bounds.size.width);
                let divider_rect = NSRect::new(
                    NSPoint::new(seam - 6.0, bounds.size.height * 0.03),
                    NSSize::new(6.0, bounds.size.height * 0.94),
                );
                let current: NSRect = objc2::msg_send![divider, frame];
                if current != divider_rect {
                    if current.size == divider_rect.size {
                        let _: () = objc2::msg_send![divider, setFrameOrigin: divider_rect.origin];
                    } else {
                        let _: () = objc2::msg_send![divider, setFrame: divider_rect];
                        let _: () = objc2::msg_send![divider, setNeedsDisplay: true];
                    }
                }
                let hidden = !state.clipboard_visible.get() || !detail_shown;
                let is_hidden: bool = objc2::msg_send![divider, isHidden];
                if is_hidden != hidden {
                    let _: () = objc2::msg_send![divider, setHidden: hidden];
                }
            }
            if let Some(tx) = tx_cls {
                let _: () = objc2::msg_send![tx, commit];
            }
            if !state.animating.get() {
                let window: *mut AnyObject = objc2::msg_send![self, window];
                if !window.is_null() {
                    let _: () = objc2::msg_send![window, invalidateCursorRectsForView: self];
                }
            }
        }
    }

    fn configure(&self, geometry: StageGeometry) {
        self.configure_with_motion(geometry, false);
    }

    fn configure_with_motion(&self, geometry: StageGeometry, animating: bool) {
        let state = self.ivars();
        state.mode.set(geometry.mode.raw());
        state.clipboard_extent.set(geometry.clipboard_extent);
        state.detail_extent.set(geometry.detail_extent);
        state.clipboard_width.set(geometry.clipboard_width);
        state.right_width.set(geometry.right_width);
        state.clipboard_visible.set(geometry.clipboard_visible);
        state.right_visible.set(geometry.right_visible);
        state.detail_side.set(geometry.detail_side);
        state.resize_pane.set(geometry.resize_pane);
        state.animating.set(animating);
        self.sync_motion_cursor(should_lock_motion_cursor(animating, geometry.detail_side));
        state
            .geometry_version
            .set(state.geometry_version.get().wrapping_add(1));
        unsafe {
            let _: () = objc2::msg_send![self, setNeedsLayout: true];
        }
    }

    fn finish_layout(&self) {
        unsafe {
            // The stage is sized by the content view. Tests and programmatic
            // resizes may not have run an AppKit layout pass yet, so pull the
            // authoritative content bounds before laying out the pane views.
            let superview: *mut AnyObject = objc2::msg_send![self, superview];
            if !superview.is_null() {
                let bounds: objc2_foundation::NSRect = objc2::msg_send![superview, bounds];
                let current: objc2_foundation::NSRect = objc2::msg_send![self, frame];
                if current != bounds {
                    let _: () = objc2::msg_send![self, setFrame: bounds];
                }
            }
            let state = self.ivars();
            if state.applied_version.get() != state.geometry_version.get() {
                let _: () = objc2::msg_send![self, setNeedsLayout: true];
                let _: () = objc2::msg_send![self, layoutSubtreeIfNeeded];
            }
        }
    }

    fn invalidate_resize_cursors(&self) {
        unsafe {
            let window: *mut AnyObject = objc2::msg_send![self, window];
            if !window.is_null() {
                let _: () = objc2::msg_send![window, invalidateCursorRectsForView: self];
                let edge: *mut AnyObject = objc2::msg_send![self, viewWithTag: 301isize];
                if !edge.is_null() {
                    let _: () = objc2::msg_send![window, invalidateCursorRectsForView: edge];
                }
            }
        }
    }
}

static STAGE_KEY: u8 = 0;
static STANDALONE_STAGE_KEY: u8 = 0;

#[derive(Default)]
struct StandaloneStageState {
    translation_view: Cell<usize>,
    resizing: Cell<bool>,
}

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSView)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = StandaloneStageState]
    struct StandaloneTranslationStage;

    impl StandaloneTranslationStage {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: objc2_foundation::NSPoint) -> *mut AnyObject {
            unsafe {
                let edge: *mut AnyObject = objc2::msg_send![self, viewWithTag: 301isize];
                if !edge.is_null() {
                    let hit: *mut AnyObject = objc2::msg_send![edge, hitTest: point];
                    if !hit.is_null() {
                        return hit;
                    }
                }
                objc2::msg_send![super(self), hitTest: point]
            }
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            self.apply_frame();
            unsafe {
                let _: () = objc2::msg_send![super(self), layout];
            }
        }

        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews(&self, old_size: objc2_foundation::NSSize) {
            unsafe {
                let _: () = objc2::msg_send![super(self), resizeSubviewsWithOldSize: old_size];
            }
            self.apply_frame();
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: *mut AnyObject) {
            unsafe { handle_stage_key_down(event); }
        }
    }
);

unsafe fn handle_stage_key_down(event: *mut AnyObject) {
    if event.is_null() {
        return;
    }
    let app: *mut AnyObject = objc2::msg_send![objc2::class!(NSApplication), sharedApplication];
    if app.is_null() {
        return;
    }
    let menu: *mut AnyObject = objc2::msg_send![app, mainMenu];
    if !menu.is_null() {
        let _: bool = objc2::msg_send![menu, performKeyEquivalent: event];
    }
}

fn reset_webview_hover(view: &tauri::Webview) {
    let _ = view.eval("window.dispatchEvent(new Event('nami:hover-reset'))");
}

unsafe fn dispatch_js_hover_reset(wk: *mut AnyObject) {
    if wk.is_null() {
        return;
    }
    let _: () = objc2::msg_send![
        wk,
        evaluateJavaScript: objc2_foundation::ns_string!(
            "window.dispatchEvent(new Event('nami:hover-reset'))"
        ),
        completionHandler: std::ptr::null::<AnyObject>()
    ];
}

unsafe fn set_webview_hidden(wk: *mut AnyObject, hidden: bool) {
    let was_hidden: bool = objc2::msg_send![wk, isHidden];
    if was_hidden == hidden {
        return;
    }
    if hidden {
        dispatch_js_hover_reset(wk);
        let _: () = objc2::msg_send![wk, setHidden: true];
    } else {
        let _: () = objc2::msg_send![wk, setHidden: false];
        dispatch_js_hover_reset(wk);
    }
}

fn reset_host_webviews_hover(app: &AppHandle, host: &str) {
    let labels: &[&str] = match host {
        "clipboard" => crate::CLIPBOARD_WEBVIEWS,
        "translation" => &["translation"],
        _ => crate::FLOATING_WEBVIEWS,
    };
    for label in labels {
        if let Some(view) = app.get_webview(label) {
            reset_webview_hover(&view);
        }
    }
}

impl StandaloneTranslationStage {
    fn apply_frame(&self) {
        let pointer = self.ivars().translation_view.get();
        if pointer == 0 {
            return;
        }
        unsafe {
            let bounds: objc2_foundation::NSRect = objc2::msg_send![self, bounds];
            let tx_cls = objc2::runtime::AnyClass::get(c"CATransaction");
            if let Some(tx) = tx_cls {
                let _: () = objc2::msg_send![tx, begin];
                let _: () = objc2::msg_send![tx, setDisableActions: true];
            }
            let view = pointer as *mut AnyObject;
            let current: objc2_foundation::NSRect = objc2::msg_send![view, frame];
            if current != bounds {
                let _: () = objc2::msg_send![view, setFrame: bounds];
            }
            if let Some(tx) = tx_cls {
                let _: () = objc2::msg_send![tx, commit];
            }
        }
    }

    fn finish_layout(&self) {
        unsafe {
            let superview: *mut AnyObject = objc2::msg_send![self, superview];
            if !superview.is_null() {
                let bounds: objc2_foundation::NSRect = objc2::msg_send![superview, bounds];
                let current: objc2_foundation::NSRect = objc2::msg_send![self, frame];
                if current != bounds {
                    let _: () = objc2::msg_send![self, setFrame: bounds];
                }
            }
            self.apply_frame();
        }
    }

    fn invalidate_resize_cursors(&self) {
        unsafe {
            let window: *mut AnyObject = objc2::msg_send![self, window];
            if !window.is_null() {
                let edge: *mut AnyObject = objc2::msg_send![self, viewWithTag: 301isize];
                if !edge.is_null() {
                    let _: () = objc2::msg_send![window, invalidateCursorRectsForView: edge];
                }
            }
        }
    }
}

objc2::define_class!(
    #[unsafe(super = objc2_foundation::NSObject)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = AppHandle]
    struct AppBlurObserver;

    impl AppBlurObserver {
        #[unsafe(method(didResignActive:))]
        fn did_resign_active(&self, _: *mut AnyObject) {
            reset_host_webviews_hover(self.ivars(), "all");
            let _ = blur_unpinned_windows(self.ivars());
        }
    }
);

fn ensure_app_blur_observer(app: &AppHandle, marker: objc2::MainThreadMarker) {
    thread_local! {
        static OBSERVER: RefCell<Option<Retained<AppBlurObserver>>> = const { RefCell::new(None) };
    }
    OBSERVER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_some() {
            return;
        }
        let observer = AppBlurObserver::alloc(marker).set_ivars(app.clone());
        let observer: Retained<AppBlurObserver> =
            unsafe { objc2::msg_send![super(observer), init] };
        unsafe {
            let center: *mut AnyObject =
                objc2::msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
            let _: () = objc2::msg_send![
                center,
                addObserver: &*observer,
                selector: objc2::sel!(didResignActive:),
                name: objc2_foundation::ns_string!("NSApplicationDidResignActiveNotification"),
                object: std::ptr::null::<AnyObject>()
            ];
        }
        *slot = Some(observer);
    });
}

fn clipboard_stage(window: &Window) -> Result<Retained<TranslationStage>, String> {
    let native = window
        .ns_window()
        .map_err(|_| "window_geometry")?
        .cast::<AnyObject>();
    let pointer = unsafe { objc_getAssociatedObject(native, &STAGE_KEY) };
    if pointer.is_null() {
        return Err("window_geometry".into());
    }
    unsafe {
        Retained::retain(pointer.cast::<TranslationStage>()).ok_or_else(|| "window_geometry".into())
    }
}

fn standalone_translation_stage(
    window: &Window,
) -> Result<Retained<StandaloneTranslationStage>, String> {
    let native = window
        .ns_window()
        .map_err(|_| "window_geometry")?
        .cast::<AnyObject>();
    let pointer = unsafe { objc_getAssociatedObject(native, &STANDALONE_STAGE_KEY) };
    if pointer.is_null() {
        return Err("window_geometry".into());
    }
    unsafe {
        Retained::retain(pointer.cast::<StandaloneTranslationStage>())
            .ok_or_else(|| "window_geometry".into())
    }
}

fn update_clipboard_stage(window: &Window, geometry: StageGeometry) -> Result<(), String> {
    let stage = clipboard_stage(window)?;
    stage.configure(geometry);
    stage.finish_layout();
    Ok(())
}

const DISABLED_WEBKIT_FEATURES: &[&str] = &[
    // Note: Keep UseGPUProcessForDOMRenderingEnabled enabled on macOS.
    // `com.apple.WebProcess.sb` hardcodes `webcontent_gpu_sandbox_extensions_blocking? = #t`,
    // denying `IOSurfaceRootUserClient` and `IOAccelerator` inside WebContent; disabling
    // DOM GPU rendering leaves WKCompositingLayer.contents = nil (completely blank UI).
    // Disable unused GPU/media/3D/capture sub-engines so only lightweight DOM compositing uses WebKit.GPU.
    "UseGPUProcessForCanvasRenderingEnabled",
    "UseGPUProcessForMediaEnabled",
    "UseGPUProcessForWebGLEnabled",
    "UseGPUProcessForDisplayCapture",
    "CaptureAudioInGPUProcessEnabled",
    "CaptureVideoInGPUProcessEnabled",
    "WebRTCPlatformCodecsInGPUProcessEnabled",
    // Disable 64bpp half-float HDR surfaces, GPU accelerated tile backing (CGImage via GPU process
    // cuts WebKit.GPU + WebContent tile buffers drastically for Nami's compact text UI), & temporary scroll tile cohorts.
    "AcceleratedDrawingEnabled",
    "SupportHDRDisplayEnabled",
    "HDRAcceleratedApplyGainMapEnabled",
    "TemporaryTileCohortRetentionEnabled",
    // Keep overflow scroll containers on the main layer instead of promoting each into dual-buffered 3-4 MiB tile trees.
    "AsyncOverflowScrollingEnabled",
    // Avoid multi-process BFCache retention inside WebContent.
    "MultiProcessBackForwardCacheEnabled",
    // Disable unused 3D/media/cache/wasm/audio-session engines so audio.SandboxHelper & media buffers stay off.
    "WebAssemblyEnabled",
    "WebGPUEnabled",
    "WebGPUHDREnabled",
    "WebGLEnabled",
    "AllowWebGLInWorkers",
    "WebAudioEnabled",
    "DOMAudioSessionEnabled",
    "DOMAudioSessionFullEnabled",
    "AudioDescriptionsEnabled",
    "ExtendedAudioDescriptionsEnabled",
    "WebRTCAudioLatencyAdaptationEnabled",
    "LowPowerVideoAudioBufferSizeEnabled",
    "MediaEnabled",
    "MediaPlaybackEnabled",
    "MediaSourceEnabled",
    "MediaSourceInWorkerEnabled",
    "MediaSessionEnabled",
    "MediaRecorderEnabled",
    "MediaRecorderEnabledWebM",
    "ManagedMediaSourceEnabled",
    "RemotePlaybackEnabled",
    "WebCodecsAudioEnabled",
    "WebCodecsVideoEnabled",
    "EncryptedMediaAPIEnabled",
    "LegacyEncryptedMediaAPIEnabled",
    "AllowsAirPlayForMediaPlayback",
    "AllowsInlineMediaPlayback",
    "MediaDataLoadsAutomatically",
    "MediaCapabilitiesEnabled",
    "MediaCapabilitiesExtensionsEnabled",
    "ImageCaptureEnabled",
    "TextRecognitionInVideosEnabled",
    "OffscreenCanvasEnabled",
    "OffscreenCanvasInWorkersEnabled",
    "CacheAPIEnabled",
    "UsesBackForwardCache",
    "ProcessSwapOnCrossSiteNavigationEnabled",
    // Disable unused browser platform APIs / credential / autofill / worker subsystems (prevents SafariPlatformSupport.Helper).
    "WebAuthenticationEnabled",
    "WebAuthenticationASEnabled",
    "DigitalCredentialsEnabled",
    "PasswordEchoEnabled",
    "ApplePayCapabilityDisclosureAllowed",
    "ServiceWorkersEnabled",
    "ServiceWorkerInstallEventEnabled",
    "ServiceWorkerNavigationPreloadEnabled",
    "ServiceWorkersUserGestureEnabled",
    "SharedWorkerEnabled",
    "NotificationsEnabled",
    "NotificationEventEnabled",
    "DeclarativeWebPush",
    "SpeechRecognitionEnabled",
    "SpeechSynthesisAPIEnabled",
    "GamepadsEnabled",
    "GamepadVibrationActuatorEnabled",
    "WebShareEnabled",
    "WebShareFileAPIEnabled",
    "BeaconAPIEnabled",
];

unsafe fn configure_low_memory_webview_preferences(config: &objc2_web_kit::WKWebViewConfiguration) {
    let config_obj: *const AnyObject =
        (config as *const objc2_web_kit::WKWebViewConfiguration).cast();
    let airplay_sel = objc2::sel!(setAllowsAirPlayForMediaPlayback:);
    if objc2::msg_send![config_obj, respondsToSelector: airplay_sel] {
        let _: () = objc2::msg_send![config_obj, setAllowsAirPlayForMediaPlayback: false];
    }
    if objc2::msg_send![config_obj, respondsToSelector: objc2::sel!(_setMediaCaptureEnabled:)] {
        let _: () = objc2::msg_send![config_obj, _setMediaCaptureEnabled: false];
    }
    if objc2::msg_send![config_obj, respondsToSelector: objc2::sel!(_setMediaDataLoadsAutomatically:)]
    {
        let _: () = objc2::msg_send![config_obj, _setMediaDataLoadsAutomatically: false];
    }
    if objc2::msg_send![config_obj, respondsToSelector: objc2::sel!(_setLegacyEncryptedMediaAPIEnabled:)]
    {
        let _: () = objc2::msg_send![config_obj, _setLegacyEncryptedMediaAPIEnabled: false];
    }
    if objc2::msg_send![config_obj, respondsToSelector: objc2::sel!(_setImageControlsEnabled:)] {
        let _: () = objc2::msg_send![config_obj, _setImageControlsEnabled: false];
    }
    if objc2::msg_send![config_obj, respondsToSelector: objc2::sel!(_setBackgroundTextExtractionEnabled:)]
    {
        let _: () = objc2::msg_send![config_obj, _setBackgroundTextExtractionEnabled: false];
    }
    if objc2::msg_send![config_obj, respondsToSelector: objc2::sel!(_setSystemTextExtractionEnabled:)]
    {
        let _: () = objc2::msg_send![config_obj, _setSystemTextExtractionEnabled: false];
    }
    let writing_tools_sel = objc2::sel!(setWritingToolsBehavior:);
    if objc2::msg_send![config_obj, respondsToSelector: writing_tools_sel] {
        // NSWritingToolsBehaviorNone = 0
        let _: () = objc2::msg_send![config_obj, setWritingToolsBehavior: 0isize];
    }
    let _: () =
        objc2::msg_send![config_obj, setMediaTypesRequiringUserActionForPlayback: usize::MAX];

    let prefs: *mut AnyObject = objc2::msg_send![config_obj, preferences];
    if prefs.is_null() {
        return;
    }
    let disable_media_sel = objc2::sel!(_disableMediaPlaybackRelatedFeatures);
    if objc2::msg_send![prefs, respondsToSelector: disable_media_sel] {
        let _: () = objc2::msg_send![prefs, _disableMediaPlaybackRelatedFeatures];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setWebAudioEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setWebAudioEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setWebGLEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setWebGLEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setCanvasUsesAcceleratedDrawing:)] {
        let _: () = objc2::msg_send![prefs, _setCanvasUsesAcceleratedDrawing: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setAggressiveTileRetentionEnabled:)]
    {
        let _: () = objc2::msg_send![prefs, _setAggressiveTileRetentionEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setUseGiantTiles:)] {
        let _: () = objc2::msg_send![prefs, _setUseGiantTiles: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setUsesPageCache:)] {
        let _: () = objc2::msg_send![prefs, _setUsesPageCache: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setOfflineApplicationCacheIsEnabled:)]
    {
        let _: () = objc2::msg_send![prefs, _setOfflineApplicationCacheIsEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setModelProcessEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setModelProcessEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setAllowsPictureInPictureMediaPlayback:)]
    {
        let _: () = objc2::msg_send![prefs, _setAllowsPictureInPictureMediaPlayback: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setMediaDevicesEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setMediaDevicesEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setMediaSourceEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setMediaSourceEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setMediaStreamEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setMediaStreamEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setMediaSessionEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setMediaSessionEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setRemotePlaybackEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setRemotePlaybackEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setManagedMediaSourceEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setManagedMediaSourceEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setTextExtractionEnabled:)] {
        let _: () = objc2::msg_send![prefs, _setTextExtractionEnabled: false];
    }
    if objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setPageVisibilityBasedProcessSuppressionEnabled:)]
    {
        let _: () = objc2::msg_send![prefs, _setPageVisibilityBasedProcessSuppressionEnabled: true];
    }

    // Apply feature-flag overrides via WKPreferences._features + _setEnabled:forFeature:.
    let prefs_cls = objc2::class!(WKPreferences);
    if objc2::msg_send![prefs_cls, respondsToSelector: objc2::sel!(_features)]
        && objc2::msg_send![prefs, respondsToSelector: objc2::sel!(_setEnabled:forFeature:)]
    {
        thread_local! {
            static CACHED_DISABLED_FEATURES: RefCell<Option<Vec<Retained<AnyObject>>>> =
                const { RefCell::new(None) };
        }
        CACHED_DISABLED_FEATURES.with(|cell| {
            let mut cached = cell.borrow_mut();
            if cached.is_none() {
                let features: *mut AnyObject = objc2::msg_send![prefs_cls, _features];
                if !features.is_null() {
                    let count: usize = objc2::msg_send![features, count];
                    let mut found = Vec::new();
                    for idx in 0..count {
                        let feature: *mut AnyObject =
                            objc2::msg_send![features, objectAtIndex: idx];
                        if feature.is_null() {
                            continue;
                        }
                        let key_obj: *mut AnyObject = objc2::msg_send![feature, key];
                        if key_obj.is_null() {
                            continue;
                        }
                        let utf8: *const std::ffi::c_char = objc2::msg_send![key_obj, UTF8String];
                        if utf8.is_null() {
                            continue;
                        }
                        if let Ok(key) = std::ffi::CStr::from_ptr(utf8).to_str() {
                            if DISABLED_WEBKIT_FEATURES.contains(&key) {
                                if let Some(retained) = Retained::retain(feature) {
                                    found.push(retained);
                                }
                            }
                        }
                    }
                    *cached = Some(found);
                }
            }
            if let Some(matched) = cached.as_ref() {
                for feature in matched {
                    let _: () = objc2::msg_send![prefs, _setEnabled: false, forFeature: &**feature];
                }
            }
        });
    }
}

unsafe fn build_low_memory_process_pool() -> Option<Retained<AnyObject>> {
    let pool_cfg_cls = objc2::runtime::AnyClass::get(c"_WKProcessPoolConfiguration")?;
    let pool_cls = objc2::class!(WKProcessPool);
    let pool_cfg: *mut AnyObject = objc2::msg_send![pool_cfg_cls, alloc];
    let pool_cfg: Option<Retained<AnyObject>> =
        Retained::from_raw(objc2::msg_send![pool_cfg, init]);
    let pool_cfg = pool_cfg?;

    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setUsesSingleWebProcess:)] {
        let _: () = objc2::msg_send![&*pool_cfg, setUsesSingleWebProcess: true];
    }
    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setPrewarmsProcessesAutomatically:)]
    {
        let _: () = objc2::msg_send![&*pool_cfg, setPrewarmsProcessesAutomatically: false];
    }
    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setUsesWebProcessCache:)] {
        let _: () = objc2::msg_send![&*pool_cfg, setUsesWebProcessCache: false];
    }
    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setPageCacheEnabled:)] {
        let _: () = objc2::msg_send![&*pool_cfg, setPageCacheEnabled: false];
    }
    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setProcessSwapsOnNavigation:)] {
        let _: () = objc2::msg_send![&*pool_cfg, setProcessSwapsOnNavigation: false];
    }
    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setSuspendsWebProcessesAggressivelyOnMemoryPressure:)]
    {
        let _: () =
            objc2::msg_send![&*pool_cfg, setSuspendsWebProcessesAggressivelyOnMemoryPressure: true];
    }
    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setDiskCacheSizeOverride:)] {
        let _: () = objc2::msg_send![&*pool_cfg, setDiskCacheSizeOverride: 0i64];
    }
    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setDiskCacheSpeculativeValidationEnabled:)]
    {
        let _: () = objc2::msg_send![&*pool_cfg, setDiskCacheSpeculativeValidationEnabled: false];
    }
    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setMaximumProcessCount:)] {
        let _: () = objc2::msg_send![&*pool_cfg, setMaximumProcessCount: 1usize];
    }
    if objc2::msg_send![&*pool_cfg, respondsToSelector: objc2::sel!(setShouldCaptureAudioInUIProcess:)]
    {
        let _: () = objc2::msg_send![&*pool_cfg, setShouldCaptureAudioInUIProcess: false];
    }

    let pool_alloc: *mut AnyObject = objc2::msg_send![pool_cls, alloc];
    if objc2::msg_send![pool_alloc, respondsToSelector: objc2::sel!(_initWithConfiguration:)] {
        Retained::from_raw(objc2::msg_send![pool_alloc, _initWithConfiguration: &*pool_cfg])
    } else {
        Retained::from_raw(objc2::msg_send![pool_alloc, init])
    }
}

unsafe fn build_tuned_webview_config(
    marker: objc2::MainThreadMarker,
    related_translation_wk: Option<*mut AnyObject>,
) -> Retained<objc2_web_kit::WKWebViewConfiguration> {
    let config = objc2_web_kit::WKWebViewConfiguration::new(marker);
    let mut configured_pool = false;
    let mut configured_store = false;
    if let Some(translation_wk) = related_translation_wk {
        if !translation_wk.is_null() {
            let parent_config: *mut AnyObject = objc2::msg_send![translation_wk, configuration];
            if !parent_config.is_null() {
                let pool: *mut AnyObject = objc2::msg_send![parent_config, processPool];
                if !pool.is_null() {
                    let _: () = objc2::msg_send![&*config, setProcessPool: pool];
                    configured_pool = true;
                }
                let data_store: *mut AnyObject = objc2::msg_send![parent_config, websiteDataStore];
                if !data_store.is_null() {
                    let _: () = objc2::msg_send![&*config, setWebsiteDataStore: data_store];
                    configured_store = true;
                }
                if objc2::msg_send![&*config, respondsToSelector: objc2::sel!(_setRelatedWebView:)]
                {
                    let _: () = objc2::msg_send![&*config, _setRelatedWebView: translation_wk];
                }
            }
        }
    }
    if !configured_pool {
        if let Some(pool) = build_low_memory_process_pool() {
            let _: () = objc2::msg_send![&*config, setProcessPool: &*pool];
        }
    }
    if !configured_store {
        let store = objc2_web_kit::WKWebsiteDataStore::nonPersistentDataStore(marker);
        config.setWebsiteDataStore(&store);
    }
    configure_low_memory_webview_preferences(&config);
    config
}

const WARM_RECLAIM_DELAY_SECS: u64 = 10;
const SECONDARY_VIEW_IDLE_DESTROY_SECS: u64 = 3;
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

fn teardown_wkwebview_before_destroy(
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

fn cancel_idle_memory_reclaim(app: &AppHandle) -> u64 {
    let state = app.state::<AppState>();
    let generation = state.hide_reclaim.cancel();
    state.deep_sleep.cancel();
    generation
}

fn cancel_deep_sleep(app: &AppHandle) -> u64 {
    app.state::<AppState>().deep_sleep.cancel()
}

fn cancel_detail_idle_destroy(app: &AppHandle) -> u64 {
    app.state::<AppState>().detail_idle.cancel()
}

fn cancel_translation_idle_destroy(app: &AppHandle) -> u64 {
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

fn trim_deep_sleep_runtime_memory(state: &AppState) {
    nami::translation::clear_idle_clients();
    crate::link_preview::clear_http_clients();
    platform::clear_icon_caches();
    crate::media::clear_runtime_media_caches();
    crate::wallpaper::release_cached_surface();
    state.verified_image_cache.clear();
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

fn other_webview_window_alive(app: &AppHandle, excluding: &str) -> bool {
    ["clipboard", "translation", "settings"]
        .into_iter()
        .any(|candidate| candidate != excluding && app.get_window(candidate).is_some())
}

fn hide_and_destroy_window(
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

fn defer_reopen_if_destroying(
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

fn purge_surviving_webviews_memory_cache(app: &AppHandle, excluding: &str) {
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
    let can_destroy = {
        let windows = nami::lock_or_recover(&state.windows);
        (!windows.clipboard_visible || !windows.clipboard_detail_visible)
            && !windows.native_resizing
            && windows.motion_anchor.is_none()
            && !state.records_dirty.load(Ordering::SeqCst)
            && !state.clipboard_dragging.load(Ordering::SeqCst)
    };
    if !can_destroy {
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

fn schedule_detail_idle_destroy(app: &AppHandle) {
    if app.get_webview("clipboard-detail").is_none() {
        return;
    }
    let generation = cancel_detail_idle_destroy(app);
    let task_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(
            SECONDARY_VIEW_IDLE_DESTROY_SECS,
        ))
        .await;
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

fn schedule_translation_idle_destroy(app: &AppHandle) {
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

fn schedule_idle_memory_reclaim(app: &AppHandle) {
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

fn ensure_clipboard_detail_webview(app: &AppHandle, window: &Window) -> Result<(), String> {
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

fn notify_window_moving(app: &AppHandle, host: &str) {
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

fn sync_predicted_detail_side(app: &AppHandle) {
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
            notify_window_moving(self.ivars(), "clipboard");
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

pub(crate) fn settings_title(app: &AppHandle) -> &'static str {
    let state = app.state::<AppState>();
    let locale = nami::lock_or_recover(&state.locale);
    if crate::tray_menu::is_zh_locale(&locale) {
        "Nami · 设置"
    } else {
        "Nami · Settings"
    }
}

const SETTINGS_READY_FALLBACK_MS: u64 = 450;
const CLIPBOARD_READY_FALLBACK_MS: u64 = 300;

fn settings_window_background_rgba(dark: bool) -> [f64; 4] {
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

unsafe fn without_ca_actions(f: impl FnOnce()) {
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

unsafe fn sync_wallpaper_canvas_width(ns_window: *mut AnyObject, full_canvas_width: f64) {
    for_each_wallpaper_surface(ns_window, |wallpaper| {
        wallpaper.set_full_canvas_width(full_canvas_width);
    });
}

unsafe fn clear_wallpaper_surfaces(ns_window: *mut AnyObject) {
    for_each_wallpaper_surface(ns_window, |wallpaper| {
        wallpaper.clear_surface();
    });
}

fn ensure_wallpaper_surface_loaded(window: &Window) {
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

fn create(app: &AppHandle, label: &str) -> Result<Window, String> {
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
            }
            platform::clear_url_cache();
            platform::release_allocator_memory();
            if state.settings_reopen_pending.swap(false, Ordering::SeqCst) {
                schedule_main_thread_reopen(&handle, |target_app| {
                    let _ = resume_navigation(&target_app, "settings");
                });
            } else {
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
struct PanelLayoutSnapshot {
    clipboard_extent: f64,
    right_extent: f64,
    clipboard_width: f64,
    clipboard_detail_width: f64,
    clipboard_visible: bool,
    clipboard_detail_visible: bool,
    standalone_translation_visible: bool,
    clipboard_detail_side: ClipboardDetailSide,
    native_resizing: bool,
    native_resize_pane: NativeResizePane,
}

impl PanelLayoutSnapshot {
    fn from_window_state(state: &WindowState) -> Self {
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

    fn stage_geometry(self, frame: Option<PanelFrame>) -> StageGeometry {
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

fn sync_deferred_unhide_clipboard(app: &AppHandle) -> Result<(), String> {
    let layout = PanelLayoutSnapshot::from_window_state(&nami::lock_or_recover(
        &app.state::<AppState>().windows,
    ));
    sync_clipboard_webviews(app, layout)
}

fn sync_deferred_unhide_translation(app: &AppHandle) -> Result<(), String> {
    let visible =
        nami::lock_or_recover(&app.state::<AppState>().windows).standalone_translation_visible;
    sync_standalone_translation_webview(app, visible)
}

pub fn emit_state(app: &AppHandle) -> Result<(), String> {
    emit_state_with_visibility(app, true, true)
}

fn emit_state_with_visibility(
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

fn window_visible_screen_rect(window: &Window) -> Option<ScreenRect> {
    platform::window_screen_visible_frame(window).map(|rect| ScreenRect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    })
}

fn update_clipboard_size_limits(app: &AppHandle, window: &Window) -> Result<(), String> {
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

fn standalone_translation_size_limits_for_state(windows: &WindowState) -> (f64, Option<f64>, f64) {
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

fn native_window_frame(window: &Window) -> Result<objc2_foundation::NSRect, String> {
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

fn begin_clipboard_resize(app: &AppHandle) -> Result<(), String> {
    begin_clipboard_resize_for_direction(app, None)
}

fn begin_clipboard_resize_for_direction(
    app: &AppHandle,
    direction: Option<u32>,
) -> Result<(), String> {
    notify_window_moving(app, "clipboard");
    // Complete any interrupted extension before the native drag establishes its limits.
    let animating = nami::lock_or_recover(&app.state::<AppState>().windows)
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

fn resolve_translation_resize_pane_for_direction(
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

fn begin_standalone_translation_resize(app: &AppHandle) -> Result<(), String> {
    begin_standalone_translation_resize_for_direction(app, None)
}

fn begin_standalone_translation_resize_for_direction(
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

fn end_clipboard_resize(app: &AppHandle, window: &Window) -> Result<(), String> {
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

fn end_standalone_translation_resize(app: &AppHandle, window: &Window) -> Result<(), String> {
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

fn invalidate_shadow(window: &Window) {
    if let Ok(native) = window.ns_window() {
        unsafe {
            let _: () = objc2::msg_send![native.cast::<AnyObject>(), invalidateShadow];
        }
    }
}

fn track_clipboard_resize(app: &AppHandle, window: &Window) -> Result<(), String> {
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

fn track_standalone_translation_resize(app: &AppHandle, window: &Window) -> Result<(), String> {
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

fn sync_clipboard_views(app: &AppHandle, window: &Window) -> Result<(), String> {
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

fn quantize_panel_frame(frame: PanelFrame, left_detail: bool) -> PanelFrame {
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

fn smoothstep_y(start: f64, target: f64, elapsed: f64) -> f64 {
    const DURATION: f64 = 0.28;
    if (start - target).abs() < 0.5 || elapsed >= DURATION {
        return target.round();
    }
    let progress = (elapsed / DURATION).clamp(0.0, 1.0);
    let eased = progress * progress * (3.0 - 2.0 * progress);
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

fn set_panel_frame(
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

fn clamp_spring_frame(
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
fn advance_motion_sample(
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

fn layout_clipboard(app: &AppHandle, animated: bool) -> Result<(), String> {
    layout_clipboard_with_visibility(app, animated, true)
}

fn layout_standalone_translation(app: &AppHandle) -> Result<(), String> {
    layout_standalone_translation_with_visibility(app, true)
}

fn clipboard_left_detail_shift(state: &WindowState) -> f64 {
    if state.clipboard_detail_side == ClipboardDetailSide::Left && state.right_extent > 0.5 {
        state.right_extent
    } else {
        0.0
    }
}

fn maybe_reclaim_when_all_hidden(app: &AppHandle) {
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

fn layout_standalone_translation_with_visibility(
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

fn layout_clipboard_with_visibility(
    app: &AppHandle,
    animated: bool,
    sync_webviews: bool,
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
    let (start, velocity, mut target, target_height, min_height, revision, left_detail) = {
        let mut state = nami::lock_or_recover(&app_state.windows);
        state.motion_revision += 1;
        if !state.clipboard_visible {
            app_state.cancel_clipboard_pending_show();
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

fn sync_clipboard_level(app: &AppHandle, window: &Window) -> Result<(), String> {
    let pinned = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        windows.clipboard_visible && windows.clipboard_pinned
    };
    sync_window_always_on_top(window, pinned)
}

fn sync_standalone_translation_level(app: &AppHandle, window: &Window) -> Result<(), String> {
    let pinned = {
        let state = app.state::<AppState>();
        let windows = nami::lock_or_recover(&state.windows);
        windows.standalone_translation_visible && windows.translation_pinned
    };
    sync_window_always_on_top(window, pinned)
}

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

fn point_in_rect(point: NSPoint, rect: NSRect) -> bool {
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

fn present_settings_window(app: &AppHandle, window: &Window) -> Result<(), String> {
    let _ = blur_unpinned_windows(app);
    window.show().map_err(|_| "window_show")?;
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

const SETTINGS_HEIGHT_ANIM_DURATION: f64 = 0.24;
const SETTINGS_HEIGHT_ANIM_MAX_FPS: f64 = 120.0;

static SETTINGS_HEIGHT_ANIM_REV: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

thread_local! {
    static SETTINGS_HEIGHT_LINK: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

fn cancel_settings_height_animation() -> u64 {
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

fn interpolate_settings_frame(start: NSRect, target: NSRect, elapsed: f64) -> (NSRect, bool) {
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

const NS_VIEW_WIDTH_SIZABLE: usize = 1 << 1;
const NS_VIEW_MIN_Y_MARGIN: usize = 1 << 3;
const NS_VIEW_HEIGHT_SIZABLE: usize = 1 << 4;
const NS_VIEW_MAX_Y_MARGIN: usize = 1 << 5;
const NS_VIEW_FULL_SIZABLE_MASK: usize = NS_VIEW_WIDTH_SIZABLE | NS_VIEW_HEIGHT_SIZABLE;

fn top_pinned_webview_autoresizing_mask(flipped: bool) -> usize {
    if flipped {
        NS_VIEW_WIDTH_SIZABLE | NS_VIEW_MAX_Y_MARGIN
    } else {
        NS_VIEW_WIDTH_SIZABLE | NS_VIEW_MIN_Y_MARGIN
    }
}

fn compute_top_pinned_webview_frame(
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

fn activate_application() {
    unsafe {
        let application: *mut AnyObject =
            objc2::msg_send![objc2::class!(NSApplication), sharedApplication];
        let _: () = objc2::msg_send![application, activateIgnoringOtherApps: true];
    }
}

fn screen_point_to_window_local(screen: NSPoint, window_frame: NSRect) -> NSPoint {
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
                    return Err("window_hide".into());
                }
                if !other_window_alive {
                    platform::clear_url_cache();
                    platform::release_allocator_memory();
                } else {
                    purge_surviving_webviews_memory_cache(app, "settings");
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

#[cfg(test)]
mod stage_layout_tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn geometry(
        mode: StageMode,
        clipboard_extent: f64,
        detail_extent: f64,
        clipboard_width: f64,
        right_width: f64,
        clipboard_visible: bool,
        right_visible: bool,
        detail_side: ClipboardDetailSide,
        resize_pane: NativeResizePane,
    ) -> StageGeometry {
        StageGeometry {
            mode,
            clipboard_extent,
            detail_extent,
            clipboard_width,
            right_width,
            clipboard_visible,
            right_visible,
            detail_side,
            resize_pane,
        }
    }

    #[test]
    fn clipboard_stage_geometry_remains_independent_of_standalone_translation() {
        let mut state = WindowState::default();
        state.show_clipboard();
        state.open_clipboard_translation("rec-1".into());
        state.summon_standalone_translation();
        let attached = StageGeometry::explicit(
            &state,
            state.clipboard_width,
            state.right_target_width(),
            state.right_target_width(),
        );
        assert!(attached.clipboard_visible && attached.right_visible);
        assert_eq!(
            attached.right_width,
            crate::model::CLIPBOARD_DETAIL_DEFAULT_WIDTH
        );

        state.hide_clipboard();
        let hidden = StageGeometry::explicit(&state, 0.0, 0.0, 0.0);
        assert!(!hidden.clipboard_visible && !hidden.right_visible);
        assert!(state.standalone_translation_visible);
    }

    #[test]
    fn outer_edge_resizes_matching_pane_for_both_right_and_left_detail_sides() {
        // [List | Detail]: dragging list outer edge (left) changes list width, keeping detail fixed.
        let right_list = geometry(
            StageMode::NativeResize,
            360.0,
            700.0,
            360.0,
            700.0,
            true,
            true,
            ClipboardDetailSide::Right,
            NativeResizePane::Clipboard,
        )
        .frames(1_160.0);
        assert_eq!(
            right_list.history,
            StageFrame {
                x: 0.0,
                width: 460.0
            }
        );
        assert_eq!(
            right_list.translation,
            StageFrame {
                x: 460.0,
                width: 700.0
            }
        );

        // [List | Detail]: dragging detail outer edge (right) changes detail width, keeping list fixed.
        let right_detail = geometry(
            StageMode::NativeResize,
            360.0,
            700.0,
            360.0,
            700.0,
            true,
            true,
            ClipboardDetailSide::Right,
            NativeResizePane::Detail,
        )
        .frames(1_260.0);
        assert_eq!(
            right_detail.history,
            StageFrame {
                x: 0.0,
                width: 360.0
            }
        );
        assert_eq!(
            right_detail.translation,
            StageFrame {
                x: 360.0,
                width: 900.0
            }
        );

        // [Detail | List]: dragging detail outer edge (left) changes detail width, keeping list glued right.
        let left_detail = geometry(
            StageMode::NativeResize,
            360.0,
            700.0,
            360.0,
            700.0,
            true,
            true,
            ClipboardDetailSide::Left,
            NativeResizePane::Detail,
        )
        .frames(1_260.0);
        assert_eq!(
            left_detail.translation,
            StageFrame {
                x: 0.0,
                width: 900.0
            }
        );
        assert_eq!(
            left_detail.history,
            StageFrame {
                x: 900.0,
                width: 360.0
            }
        );

        // [Detail | List]: dragging list outer edge (right) changes list width, keeping detail glued left.
        let left_list = geometry(
            StageMode::NativeResize,
            360.0,
            700.0,
            360.0,
            700.0,
            true,
            true,
            ClipboardDetailSide::Left,
            NativeResizePane::Clipboard,
        )
        .frames(1_160.0);
        assert_eq!(
            left_list.translation,
            StageFrame {
                x: 0.0,
                width: 700.0
            }
        );
        assert_eq!(
            left_list.history,
            StageFrame {
                x: 700.0,
                width: 460.0
            }
        );
    }

    #[test]
    fn history_only_live_resize_uses_the_whole_window() {
        let frames = geometry(
            StageMode::NativeResize,
            500.0,
            0.0,
            500.0,
            920.0,
            true,
            false,
            ClipboardDetailSide::Right,
            NativeResizePane::Clipboard,
        )
        .frames(620.0);
        assert_eq!(
            frames.history,
            StageFrame {
                x: 0.0,
                width: 620.0
            }
        );
        assert_eq!(
            frames.translation,
            StageFrame {
                x: 620.0,
                width: 920.0
            }
        );
    }

    #[test]
    fn translation_only_live_resize_keeps_history_offscreen() {
        let frames = geometry(
            StageMode::NativeResize,
            0.0,
            920.0,
            360.0,
            920.0,
            false,
            true,
            ClipboardDetailSide::Right,
            NativeResizePane::Detail,
        )
        .frames(1_080.0);
        assert_eq!(
            frames.history,
            StageFrame {
                x: -360.0,
                width: 360.0
            }
        );
        assert_eq!(
            frames.translation,
            StageFrame {
                x: 0.0,
                width: 1_080.0
            }
        );
    }

    #[test]
    fn explicit_animation_keeps_the_seam_anchored_on_both_right_and_left_sides() {
        for extent in [0.0, 90.0, 180.0, 270.0, 360.0] {
            let frames = geometry(
                StageMode::Explicit,
                extent,
                920.0,
                360.0,
                920.0,
                true,
                true,
                ClipboardDetailSide::Right,
                NativeResizePane::Detail,
            )
            .frames(extent + 920.0);
            assert_eq!(frames.history.x + frames.history.width, extent);
            assert_eq!(frames.translation.x, extent);
            assert_eq!(
                frames.translation.x + frames.translation.width,
                extent + 920.0
            );
        }

        for detail_extent in [0.0, 120.0, 240.0, 360.0, 480.0] {
            let stage = geometry(
                StageMode::Explicit,
                360.0,
                detail_extent,
                360.0,
                480.0,
                true,
                true,
                ClipboardDetailSide::Left,
                NativeResizePane::Detail,
            );
            let frames = stage.frames(360.0 + detail_extent);
            assert_eq!(
                frames.translation.x + frames.translation.width,
                detail_extent
            );
            assert_eq!(frames.history.x, detail_extent);
            assert_eq!(frames.history.width, 360.0);
            assert_eq!(stage.seam(360.0 + detail_extent), detail_extent);
        }
    }

    #[test]
    fn translation_outer_edge_resize_resolves_pane_and_enforces_pane_limits() {
        assert_eq!(
            resolve_translation_resize_pane_for_direction(Some(native_resize::LEFT)),
            Some(TranslationResizePane::List)
        );
        assert_eq!(
            resolve_translation_resize_pane_for_direction(Some(native_resize::RIGHT)),
            Some(TranslationResizePane::Detail)
        );
        assert_eq!(
            resolve_translation_resize_pane_for_direction(Some(0)),
            Some(TranslationResizePane::Detail)
        );

        let mut state = WindowState::default();
        // Default: list 300 + detail 520 = 820.
        assert_eq!(
            standalone_translation_size_limits_for_state(&state),
            (300.0 + 392.0, None, STANDALONE_TRANSLATION_MIN_HEIGHT)
        );

        // Dragging left edge locks detail (520) and bounds total width to [288+520, 520+520].
        state.translation_resizing = true;
        state.translation_resize_pane = TranslationResizePane::List;
        assert_eq!(
            standalone_translation_size_limits_for_state(&state),
            (
                288.0 + 520.0,
                Some(520.0 + 520.0),
                STANDALONE_TRANSLATION_MIN_HEIGHT
            )
        );
        state.resize_translation_size(940.0, 560.0);
        assert_eq!(state.translation_list_width, 420.0);
        assert_eq!(state.translation_detail_width, 520.0);
        assert_eq!(state.translation_width, 940.0);

        // Dragging right edge locks list (420) and bounds min total width to 420+392 with no hard max.
        state.translation_resize_pane = TranslationResizePane::Detail;
        assert_eq!(
            standalone_translation_size_limits_for_state(&state),
            (420.0 + 392.0, None, STANDALONE_TRANSLATION_MIN_HEIGHT)
        );
        state.resize_translation_size(1100.0, 560.0);
        assert_eq!(state.translation_list_width, 420.0);
        assert_eq!(state.translation_detail_width, 680.0);
        assert_eq!(state.translation_width, 1100.0);
    }

    #[test]
    fn theme_surface_gradient_and_ink_colors_match_palette() {
        assert_eq!(
            palette_ink_rgb(false),
            (17.0 / 255.0, 18.0 / 255.0, 20.0 / 255.0)
        );
        assert_eq!(
            palette_ink_rgb(true),
            (244.0 / 255.0, 245.0 / 255.0, 247.0 / 255.0)
        );
        let (light_top, light_bottom) = translation_surface_gradient_rgba(false, false);
        assert_eq!(
            light_top,
            [250.0 / 255.0, 249.0 / 255.0, 247.0 / 255.0, 0.72]
        );
        assert_eq!(
            light_bottom,
            [231.0 / 255.0, 229.0 / 255.0, 224.0 / 255.0, 0.72]
        );
        let (light_top_opaque, light_bottom_opaque) =
            translation_surface_gradient_rgba(false, true);
        assert_eq!(light_top_opaque[3], 1.0);
        assert_eq!(light_bottom_opaque[3], 1.0);

        let (dark_top, dark_bottom) = translation_surface_gradient_rgba(true, false);
        assert_eq!(dark_top, [17.0 / 255.0, 18.0 / 255.0, 20.0 / 255.0, 0.72]);
        assert_eq!(
            dark_bottom,
            [29.0 / 255.0, 31.0 / 255.0, 36.0 / 255.0, 0.72]
        );
        let (dark_top_opaque, dark_bottom_opaque) = translation_surface_gradient_rgba(true, true);
        assert_eq!(dark_top_opaque[3], 1.0);
        assert_eq!(dark_bottom_opaque[3], 1.0);
    }

    #[test]
    fn should_hide_backdrop_vibrancy_only_when_fully_occluded() {
        assert!(!should_hide_backdrop_vibrancy(false, 0, false));
        assert!(!should_hide_backdrop_vibrancy(false, 72, false));
        assert!(!should_hide_backdrop_vibrancy(false, 99, false));
        assert!(should_hide_backdrop_vibrancy(false, 100, false));
        assert!(should_hide_backdrop_vibrancy(false, 150, false));
        assert!(should_hide_backdrop_vibrancy(false, 0, true));
        assert!(should_hide_backdrop_vibrancy(false, 72, true));
        assert!(should_hide_backdrop_vibrancy(true, 0, false));
        assert!(should_hide_backdrop_vibrancy(true, 45, false));
        assert!(should_hide_backdrop_vibrancy(true, 72, true));
    }

    #[test]
    fn translation_surface_gradient_rgba_respects_opacity_and_reduce_transparency() {
        for (opacity, expected_alpha) in [(0, 0.0), (45, 0.45), (72, 0.72), (100, 1.0)] {
            let (light_top, light_bottom) =
                translation_surface_gradient_rgba_for_opacity(false, false, opacity);
            assert_eq!(light_top[3], expected_alpha);
            assert_eq!(light_bottom[3], expected_alpha);
            let (dark_top, dark_bottom) =
                translation_surface_gradient_rgba_for_opacity(true, false, opacity);
            assert_eq!(dark_top[3], expected_alpha);
            assert_eq!(dark_bottom[3], expected_alpha);
        }
        let (light_top_reduced, light_bottom_reduced) =
            translation_surface_gradient_rgba_for_opacity(false, true, 0);
        assert_eq!(light_top_reduced[3], 1.0);
        assert_eq!(light_bottom_reduced[3], 1.0);
        let (dark_top_reduced, dark_bottom_reduced) =
            translation_surface_gradient_rgba_for_opacity(true, true, 45);
        assert_eq!(dark_top_reduced[3], 1.0);
        assert_eq!(dark_bottom_reduced[3], 1.0);
    }

    #[test]
    fn divider_stroke_and_gradient_match_spec() {
        assert_eq!(divider_alpha(false), 0.22);
        assert_eq!(divider_alpha(true), 0.26);
        assert_eq!(divider_stroke_width(1.0), 1.0);
        assert_eq!(divider_stroke_width(2.0), 1.0);
        assert_eq!(divider_stroke_width(0.0), 1.0);
        assert_eq!(
            DIVIDER_GRADIENT_LOCATIONS.len(),
            DIVIDER_GRADIENT_WEIGHTS.len()
        );
        assert_eq!(DIVIDER_GRADIENT_WEIGHTS[0], 0.0);
        assert_eq!(DIVIDER_GRADIENT_WEIGHTS[4], 1.0);
        assert_eq!(DIVIDER_GRADIENT_LOCATIONS[4], 0.50);
        for index in 0..4 {
            assert_eq!(
                DIVIDER_GRADIENT_WEIGHTS[index],
                DIVIDER_GRADIENT_WEIGHTS[8 - index]
            );
            assert!(
                (DIVIDER_GRADIENT_LOCATIONS[index] + DIVIDER_GRADIENT_LOCATIONS[8 - index] - 1.0)
                    .abs()
                    < 1e-12
            );
        }
    }

    #[test]
    fn spring_step_coalescer_caps_high_refresh_ticks_until_settled() {
        assert!(should_step_spring_tick(None, 0.004, false));
        // 240Hz (4.17ms) and 120Hz (8.33ms) intermediate ticks are skipped.
        assert!(!should_step_spring_tick(
            Some(0.010),
            0.010 + 1.0 / 240.0,
            false
        ));
        assert!(!should_step_spring_tick(
            Some(0.010),
            0.010 + 1.0 / 120.0,
            false
        ));
        assert!(!should_step_spring_tick(Some(0.010), 0.010 + 0.0125, false));
        // 60Hz ticks (~16.67ms, including slight VSync jitter) advance.
        assert!(should_step_spring_tick(
            Some(0.010),
            0.010 + 1.0 / 60.0,
            false
        ));
        assert!(should_step_spring_tick(Some(0.010), 0.010 + 0.0163, false));
        // Final settled frame is never skipped regardless of interval.
        assert!(should_step_spring_tick(Some(0.278), 0.280, true));
    }

    #[test]
    fn panel_layout_snapshot_matches_stage_geometry_and_clamp_spring_preserves_anchor() {
        let mut state = WindowState::default();
        state.show_clipboard();
        state.clipboard_width = 380.0;
        state.clipboard_extent = 380.0;
        state.open_clipboard_translation("rec-1".into());
        state.clipboard_detail_side = ClipboardDetailSide::Left;
        state.right_extent = 240.0;

        let snapshot = PanelLayoutSnapshot::from_window_state(&state);
        assert_eq!(
            snapshot.stage_geometry(None),
            StageGeometry::explicit(
                &state,
                state.clipboard_extent,
                state.right_extent,
                state.right_target_width(),
            )
        );

        let start = PanelFrame {
            left: 200.0,
            clipboard: 380.0,
            right: 0.0,
        };
        let target = PanelFrame {
            left: 200.0 - 480.0,
            clipboard: 380.0,
            right: 480.0,
        };
        let raw_frame = PanelFrame {
            left: -50.0,
            clipboard: 420.0, // exceeds clipboard_width 380
            right: 510.0,     // exceeds right_limit 480
        };
        let raw_speed = PanelFrame {
            left: 10.0,
            clipboard: 20.0,
            right: 30.0,
        };
        let expected_anchor = raw_frame.left + raw_frame.right + raw_frame.clipboard;
        let (clamped, speed, finished) =
            clamp_spring_frame(raw_frame, raw_speed, start, target, true, 380.0);
        assert!(!finished);
        assert_eq!(clamped.clipboard, 380.0);
        assert_eq!(clamped.right, 480.0);
        assert!((clamped.left + clamped.right + clamped.clipboard - expected_anchor).abs() < 1e-9);
        assert_eq!(speed.clipboard, 0.0);
        assert_eq!(speed.right, 0.0);
        assert_eq!(speed.left, 60.0);
    }

    #[test]
    fn quantize_panel_frame_keeps_anchor_exact_and_integral_on_both_sides() {
        let left_detail = quantize_panel_frame(
            PanelFrame {
                left: 559.4,
                clipboard: 360.0,
                right: 480.3,
            },
            true,
        );
        assert_eq!(left_detail.clipboard, 360.0);
        assert_eq!(left_detail.right, 480.0);
        assert_eq!(left_detail.left, 560.0);
        assert_eq!(
            left_detail.left + left_detail.right + left_detail.clipboard,
            1400.0
        );

        let right_detail = quantize_panel_frame(
            PanelFrame {
                left: 100.4,
                clipboard: 359.7,
                right: 240.4,
            },
            false,
        );
        assert_eq!(right_detail.clipboard, 360.0);
        assert_eq!(right_detail.right, 240.0);
        assert_eq!(right_detail.left, 100.0);
        assert_eq!(right_detail.left + right_detail.clipboard, 460.0);
    }

    #[test]
    fn explicit_left_detail_frames_weld_list_to_realized_bounds_width() {
        let frames = geometry(
            StageMode::Explicit,
            360.0,
            240.0,
            360.0,
            480.0,
            true,
            true,
            ClipboardDetailSide::Left,
            NativeResizePane::Detail,
        )
        .frames(601.0);
        assert_eq!(frames.history.x, 241.0);
        assert_eq!(frames.history.x + frames.history.width, 601.0);
        assert_eq!(frames.translation.x + frames.translation.width, 241.0);
    }

    #[test]
    fn smoothstep_y_interpolates_monotonically_and_snaps_when_settled() {
        assert_eq!(smoothstep_y(100.0, 100.2, 0.14), 100.0);
        assert_eq!(smoothstep_y(100.0, 160.0, 0.0), 100.0);
        assert_eq!(smoothstep_y(100.0, 160.0, 0.14), 130.0);
        assert_eq!(smoothstep_y(100.0, 160.0, 0.28), 160.0);
        assert_eq!(smoothstep_y(100.0, 160.0, 0.50), 160.0);
    }

    #[test]
    fn resolve_settings_default_dimensions_fit_and_clamp_to_screen() {
        assert_eq!(resolve_settings_default_width(None), 580.0);
        assert_eq!(resolve_settings_default_width(Some(1440.0)), 580.0);
        assert_eq!(resolve_settings_default_width(Some(620.0)), 580.0);
        assert_eq!(resolve_settings_default_width(Some(600.0)), 560.0);
        assert_eq!(resolve_settings_default_width(Some(500.0)), 540.0);
        assert_eq!(resolve_settings_default_width(Some(f64::NAN)), 580.0);

        assert_eq!(resolve_settings_default_height(None), 840.0);
        assert_eq!(resolve_settings_default_height(Some(1200.0)), 840.0);
        assert_eq!(resolve_settings_default_height(Some(900.0)), 840.0);
        assert_eq!(resolve_settings_default_height(Some(720.0)), 680.0);
        assert_eq!(resolve_settings_default_height(Some(640.0)), 600.0);
        assert_eq!(resolve_settings_default_height(Some(500.0)), 460.0);
        assert_eq!(resolve_settings_default_height(Some(400.0)), 460.0);
        assert_eq!(resolve_settings_default_height(Some(f64::NAN)), 840.0);
    }

    #[test]
    fn deep_sleep_runtime_trim_clears_hidden_screenshot_and_standalone_cache() {
        let state = AppState::default();
        *nami::lock_or_recover(&state.translation_screenshot) =
            Some(crate::selection::ScreenshotSession {
                id: "shot-1".into(),
                revision: 1,
                bytes: std::sync::Arc::new(vec![1u8; 64]),
                ocr_text: None,
            });
        // While translation window is visible, deep-sleep trim preserves the active screenshot.
        nami::lock_or_recover(&state.windows).standalone_translation_visible = true;
        trim_deep_sleep_runtime_memory(&state);
        assert!(nami::lock_or_recover(&state.translation_screenshot).is_some());

        // While hidden but a screenshot handoff is still in flight, preserve the screenshot buffer.
        nami::lock_or_recover(&state.windows).standalone_translation_visible = false;
        state.screenshot_busy.store(true, Ordering::SeqCst);
        trim_deep_sleep_runtime_memory(&state);
        assert!(nami::lock_or_recover(&state.translation_screenshot).is_some());
        state.screenshot_busy.store(false, Ordering::SeqCst);

        // Once translation window is hidden and idle, deep-sleep trim reclaims the screenshot buffer.
        trim_deep_sleep_runtime_memory(&state);
        assert!(nami::lock_or_recover(&state.translation_screenshot).is_none());
    }

    #[test]
    fn navigation_guard_permits_only_app_origins() {
        assert!(crate::is_allowed_app_navigation(
            &tauri::Url::parse("tauri://localhost/index.html").unwrap()
        ));
        assert!(crate::is_allowed_app_navigation(
            &tauri::Url::parse("about:blank").unwrap()
        ));
        assert!(!crate::is_allowed_app_navigation(
            &tauri::Url::parse("https://example.com").unwrap()
        ));
    }

    #[test]
    fn disabled_webkit_features_do_not_starve_layer_tree_commits() {
        assert!(!DISABLED_WEBKIT_FEATURES.contains(&"AllowMultipleCommitLayerTreePending"));
    }

    #[test]
    fn screen_point_to_window_local_preserves_cursor_offset_across_origins() {
        let cases = [
            (
                NSPoint::new(540.0, 720.0),
                NSRect::new(NSPoint::new(300.0, 200.0), NSSize::new(360.0, 560.0)),
                NSPoint::new(240.0, 520.0),
            ),
            (
                NSPoint::new(-820.0, 140.0),
                NSRect::new(NSPoint::new(-1200.0, -100.0), NSSize::new(420.0, 480.0)),
                NSPoint::new(380.0, 240.0),
            ),
            (
                NSPoint::new(100.5, 250.25),
                NSRect::new(NSPoint::new(100.5, 250.25), NSSize::new(360.0, 560.0)),
                NSPoint::new(0.0, 0.0),
            ),
        ];
        for (screen, frame, expected) in cases {
            let local = screen_point_to_window_local(screen, frame);
            assert!((local.x - expected.x).abs() < 1e-9);
            assert!((local.y - expected.y).abs() < 1e-9);
            assert!((frame.origin.x + local.x - screen.x).abs() < 1e-9);
            assert!((frame.origin.y + local.y - screen.y).abs() < 1e-9);
        }
    }

    #[test]
    fn point_in_rect_checks_bounds_and_rejects_degenerate_or_non_finite_rects() {
        let rect = NSRect::new(NSPoint::new(100.0, 200.0), NSSize::new(360.0, 560.0));
        assert!(point_in_rect(NSPoint::new(100.0, 200.0), rect));
        assert!(point_in_rect(NSPoint::new(460.0, 760.0), rect));
        assert!(point_in_rect(NSPoint::new(280.0, 480.0), rect));
        assert!(!point_in_rect(NSPoint::new(99.9, 480.0), rect));
        assert!(!point_in_rect(NSPoint::new(460.1, 480.0), rect));
        assert!(!point_in_rect(NSPoint::new(280.0, 199.9), rect));
        assert!(!point_in_rect(NSPoint::new(280.0, 760.1), rect));
        assert!(!point_in_rect(NSPoint::new(f64::NAN, 480.0), rect));
        assert!(!point_in_rect(
            NSPoint::new(100.0, 200.0),
            NSRect::new(NSPoint::new(100.0, 200.0), NSSize::new(0.0, 560.0))
        ));
    }

    #[test]
    fn clipboard_presentation_gate_resets_and_preserves_ready_on_warm_hide() {
        let state = AppState::default();
        assert!(!state.clipboard_ready.load(Ordering::SeqCst));
        assert!(!state.clipboard_pending_show.load(Ordering::SeqCst));
        assert!(!state.clipboard_can_present());

        // Visible and not destroying -> can present.
        nami::lock_or_recover(&state.windows).show_clipboard();
        assert!(state.clipboard_can_present());

        // Simulate cold-show pending and ready transition.
        state.clipboard_pending_show.store(true, Ordering::SeqCst);
        let gen1 = state
            .clipboard_show_generation
            .fetch_add(1, Ordering::SeqCst)
            + 1;
        state.clipboard_ready.store(true, Ordering::SeqCst);

        // Warm hide cancels pending show and bumps generation while keeping ready = true.
        state.cancel_clipboard_pending_show();
        assert!(!state.clipboard_pending_show.load(Ordering::SeqCst));
        assert!(state.clipboard_ready.load(Ordering::SeqCst));
        assert!(state.clipboard_show_generation.load(Ordering::SeqCst) > gen1);

        // Destroying blocks presentation even while clipboard_visible is true.
        state.clipboard_destroying.store(true, Ordering::SeqCst);
        assert!(!state.clipboard_can_present());

        // Full reset (destroy / cold recreate) clears ready, pending, and bumps generation.
        let gen2 = state.clipboard_show_generation.load(Ordering::SeqCst);
        state.reset_clipboard_presentation();
        assert!(!state.clipboard_ready.load(Ordering::SeqCst));
        assert!(!state.clipboard_pending_show.load(Ordering::SeqCst));
        assert!(state.clipboard_show_generation.load(Ordering::SeqCst) > gen2);
    }

    #[test]
    fn motion_cursor_lock_and_event_filter_only_target_left_detail_animation() {
        assert!(should_lock_motion_cursor(true, ClipboardDetailSide::Left));
        assert!(!should_lock_motion_cursor(false, ClipboardDetailSide::Left));
        assert!(!should_lock_motion_cursor(true, ClipboardDetailSide::Right));
        assert!(!should_lock_motion_cursor(
            false,
            ClipboardDetailSide::Right
        ));

        assert!(should_swallow_motion_cursor_event(0x1234, 0x1234));
        assert!(!should_swallow_motion_cursor_event(0x1234, 0x5678));
        assert!(!should_swallow_motion_cursor_event(0, 0));
        assert!(!should_swallow_motion_cursor_event(0, 0x1234));
    }

    #[test]
    fn wallpaper_image_frame_clips_left_when_collapsed_and_reveals_full_on_expand() {
        assert_eq!(
            compute_wallpaper_image_frame(380.0, 600.0, 880.0),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(880.0, 600.0))
        );
        assert_eq!(
            compute_wallpaper_image_frame(880.0, 600.0, 880.0),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(880.0, 600.0))
        );
        assert_eq!(
            compute_wallpaper_image_frame(960.0, 600.0, 880.0),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(960.0, 600.0))
        );
        assert_eq!(
            compute_wallpaper_image_frame(500.0, 600.0, 0.0),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(500.0, 600.0))
        );
    }

    #[test]
    fn settings_target_height_fits_content_and_clamps_to_screen_bounds() {
        // Fits fixed tab heights down to SETTINGS_MIN_HEIGHT (460px) and normal tabs verbatim (ceil).
        assert_eq!(resolve_settings_target_height(180.0, Some(900.0)), 460.0);
        assert_eq!(resolve_settings_target_height(499.2, Some(900.0)), 500.0);
        assert_eq!(resolve_settings_target_height(640.0, Some(900.0)), 640.0);
        // Clamps tall tabs to visible_height - SETTINGS_SCREEN_MARGIN (40px).
        assert_eq!(resolve_settings_target_height(920.0, Some(760.0)), 720.0);
        // Invalid desired height falls back to default clamped height.
        assert_eq!(
            resolve_settings_target_height(f64::NAN, Some(900.0)),
            SETTINGS_DEFAULT_HEIGHT
        );
        assert_eq!(resolve_settings_target_height(0.0, Some(700.0)), 660.0);
    }

    #[test]
    fn settings_top_anchored_frame_preserves_top_edge_and_stays_within_visible_screen() {
        let visible = NSRect::new(NSPoint::new(0.0, 40.0), NSSize::new(1440.0, 860.0));
        let current = NSRect::new(NSPoint::new(430.0, 200.0), NSSize::new(580.0, 600.0));
        // Sub-pixel change is ignored.
        assert_eq!(
            compute_top_anchored_frame(current, 600.4, Some(visible)),
            None
        );
        // Shrinking keeps the top edge (y=800) anchored.
        let shrunk = compute_top_anchored_frame(current, 420.0, Some(visible)).unwrap();
        assert_eq!(shrunk.origin.x, 430.0);
        assert_eq!(shrunk.origin.y + shrunk.size.height, 800.0);
        assert_eq!(shrunk.size.height, 420.0);
        // Growing past bottom visible edge shifts upward to stay within vis.origin.y + 8.
        let grown = compute_top_anchored_frame(current, 800.0, Some(visible)).unwrap();
        assert_eq!(grown.origin.y, 48.0);
        assert_eq!(grown.size.height, 800.0);
    }

    #[test]
    fn settings_window_dark_background_matches_css_page_bg_and_height_animation_converges() {
        assert_eq!(
            settings_window_background_rgba(true),
            [22.0 / 255.0, 22.0 / 255.0, 23.0 / 255.0, 1.0]
        );
        assert_eq!(
            settings_window_background_rgba(false),
            [244.0 / 255.0, 244.0 / 255.0, 246.0 / 255.0, 1.0]
        );

        let start = NSRect::new(NSPoint::new(430.0, 200.0), NSSize::new(580.0, 600.0));
        let target = NSRect::new(NSPoint::new(430.0, 400.0), NSSize::new(580.0, 400.0));
        let mut prev_h = start.size.height;
        for elapsed in [0.0, 0.06, 0.12, 0.18] {
            let (frame, finished) = interpolate_settings_frame(start, target, elapsed);
            assert!(!finished || elapsed >= SETTINGS_HEIGHT_ANIM_DURATION);
            assert_eq!(frame.origin.x, 430.0);
            assert_eq!(frame.size.width, 580.0);
            assert_eq!(frame.origin.y + frame.size.height, 800.0);
            assert!(frame.size.height <= prev_h);
            assert!(frame.size.height >= target.size.height);
            prev_h = frame.size.height;
        }
        let (done, finished) =
            interpolate_settings_frame(start, target, SETTINGS_HEIGHT_ANIM_DURATION);
        assert!(finished);
        assert_eq!(done, target);
    }

    #[test]
    fn settings_initial_height_matches_all_pages_and_aliases() {
        assert_eq!(settings_initial_height_for_page(None), 571.0);
        assert_eq!(settings_initial_height_for_page(Some("general")), 571.0);
        assert_eq!(settings_initial_height_for_page(Some("unknown")), 571.0);
        assert_eq!(settings_initial_height_for_page(Some("appearance")), 832.0);
        assert_eq!(settings_initial_height_for_page(Some("smartViews")), 832.0);
        assert_eq!(settings_initial_height_for_page(Some("clipboard")), 818.0);
        assert_eq!(settings_initial_height_for_page(Some("capture")), 818.0);
        assert_eq!(settings_initial_height_for_page(Some("interaction")), 818.0);
        assert_eq!(settings_initial_height_for_page(Some("ignore")), 560.0);
        assert_eq!(settings_initial_height_for_page(Some("privacy")), 560.0);
        assert_eq!(
            settings_initial_height_for_page(Some("ignoredTypes")),
            560.0
        );
        assert_eq!(
            settings_initial_height_for_page(Some("ignoredRegex")),
            560.0
        );
        assert_eq!(settings_initial_height_for_page(Some("translation")), 570.0);
        assert_eq!(
            settings_initial_height_for_page(Some("translationPage")),
            570.0
        );
        assert_eq!(settings_initial_height_for_page(Some("data")), 487.0);
        assert_eq!(settings_initial_height_for_page(Some("storage")), 487.0);
        assert_eq!(settings_initial_height_for_page(Some("about")), 500.0);
    }

    #[test]
    fn settings_top_pinned_webview_frame_and_mask_support_both_coordinate_modes() {
        assert_eq!(
            top_pinned_webview_autoresizing_mask(false),
            NS_VIEW_WIDTH_SIZABLE | NS_VIEW_MIN_Y_MARGIN
        );
        assert_eq!(
            top_pinned_webview_autoresizing_mask(true),
            NS_VIEW_WIDTH_SIZABLE | NS_VIEW_MAX_Y_MARGIN
        );

        let super_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(580.0, 571.0));
        // Growing (571 -> 832): non-flipped pins top edge at y=571 (origin.y = -261).
        assert_eq!(
            compute_top_pinned_webview_frame(super_bounds, 832.0, false),
            NSRect::new(NSPoint::new(0.0, -261.0), NSSize::new(580.0, 832.0))
        );
        // Shrinking (571 -> 487): non-flipped pins top edge at y=571 (origin.y = 84).
        assert_eq!(
            compute_top_pinned_webview_frame(super_bounds, 487.0, false),
            NSRect::new(NSPoint::new(0.0, 84.0), NSSize::new(580.0, 487.0))
        );
        // Flipped superview pins top edge at origin.y = 0 for both growing and shrinking.
        assert_eq!(
            compute_top_pinned_webview_frame(super_bounds, 832.0, true),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(580.0, 832.0))
        );
        assert_eq!(
            compute_top_pinned_webview_frame(super_bounds, 487.0, true),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(580.0, 487.0))
        );
        // Degenerate height clamps to 1.0.
        assert_eq!(
            compute_top_pinned_webview_frame(super_bounds, 0.0, false),
            NSRect::new(NSPoint::new(0.0, 570.0), NSSize::new(580.0, 1.0))
        );
    }
}
