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

use crate::windows_common::settings_initial_height_for_page;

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
#[path = "../ui_tests.rs"]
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
            let current: NSRect = objc2::msg_send![&*image_layer, frame];
            if current != frame {
                without_ca_actions(|| {
                    let _: () = objc2::msg_send![&*image_layer, setFrame: frame];
                });
            }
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

    fn divider_visible(self, width: f64) -> bool {
        self.clipboard_visible
            && match self.mode {
                StageMode::Explicit => width > self.clipboard_extent + 0.5,
                StageMode::NativeResize => self.right_visible,
            }
    }

    fn divider_interactive(self, width: f64) -> bool {
        self.clipboard_visible
            && self.right_visible
            && (self.mode == StageMode::NativeResize || width > self.clipboard_extent + 0.5)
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

const SPRING_MAX_FPS: f64 = 120.0;
// Allow 0.5 ms VSync jitter so a 120 Hz ProMotion display does not drop to 60 Hz while still
// skipping intermediate 240 Hz (4.17 ms) display-link ticks.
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
                let geometry = state.geometry();
                let seam = geometry.seam(bounds.size.width);
                if geometry.divider_interactive(bounds.size.width)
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
                let bounds: objc2_foundation::NSRect = objc2::msg_send![self, bounds];
                let geometry = state.geometry();
                if !geometry.divider_interactive(bounds.size.width) {
                    return;
                }
                let seam = geometry.seam(bounds.size.width);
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
                let hidden = !geometry.divider_visible(bounds.size.width);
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

mod lifecycle;
mod presentation;
mod resize;

pub use lifecycle::*;
pub use presentation::*;
pub use resize::*;

#[cfg(test)]
mod stage_layout_tests;
