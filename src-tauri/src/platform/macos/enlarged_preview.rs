#[allow(unused_imports)]
use super::*;

const ENLARGED_PREVIEW_INSET: f64 = 4.0;
const ENLARGED_PREVIEW_MIN_CARD: f64 = 120.0;
const ENLARGED_PREVIEW_SVG_MIN_SIDE: f64 = 360.0;
const ENLARGED_PREVIEW_BITMAP_UP_TARGET: f64 = 320.0;
const ENLARGED_PREVIEW_BITMAP_MAX_UPSCALE: f64 = 2.0;
const ENLARGED_PREVIEW_SCREEN_RATIO: f64 = 0.88;
const ENLARGED_PREVIEW_MAX_MAGNIFICATION: f64 = 4.0;
const ENLARGED_PREVIEW_DRAG_THRESHOLD: f64 = 4.0;

// 0 = none, 1 = light checkerboard, 2 = dark checkerboard
static ENLARGED_PREVIEW_CHECKERBOARD: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(0);
// 0 = AdaptiveNeutral, 1 = Checkerboard
static ENLARGED_PREVIEW_BACKDROP: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
// Lock-free stage view pointer for AppKit appearance callbacks (main-thread only).
static ENLARGED_PREVIEW_STAGE_VIEW: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static ENLARGED_PREVIEW_ZOOMED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct EnlargedDragState {
    start_screen: NSPoint,
    start_origin: NSPoint,
    dragged: bool,
}

thread_local! {
    static ENLARGED_LOCAL_MONITOR: std::cell::RefCell<Option<Retained<AnyObject>>> =
        const { std::cell::RefCell::new(None) };
    static ENLARGED_DRAG_STATE: std::cell::RefCell<Option<EnlargedDragState>> =
        const { std::cell::RefCell::new(None) };
}

thread_local! {
    static CHECKERBOARD_PATTERN_LIGHT: std::cell::RefCell<
        Option<(nami::theme::ThemeId, Retained<AnyObject>)>,
    > = const { std::cell::RefCell::new(None) };
    static CHECKERBOARD_PATTERN_DARK: std::cell::RefCell<
        Option<(nami::theme::ThemeId, Retained<AnyObject>)>,
    > = const { std::cell::RefCell::new(None) };
}

unsafe fn cached_checkerboard_pattern_color(dark: bool) -> Option<Retained<AnyObject>> {
    let theme = nami::theme::active_theme();
    let slot = if dark {
        &CHECKERBOARD_PATTERN_DARK
    } else {
        &CHECKERBOARD_PATTERN_LIGHT
    };
    if let Some(existing) = slot.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|(cached_theme, _)| *cached_theme == theme)
            .map(|(_, color)| color.clone())
    }) {
        return Some(existing);
    }
    let created = checkerboard_pattern_color(theme, dark)?;
    slot.with(|cell| {
        *cell.borrow_mut() = Some((theme, created.clone()));
    });
    Some(created)
}

unsafe fn srgb_color(r: f64, g: f64, b: f64, alpha: f64) -> Retained<AnyObject> {
    msg_send![
        class!(NSColor),
        colorWithSRGBRed: r,
        green: g,
        blue: b,
        alpha: alpha
    ]
}

unsafe fn enlarged_preview_ink_color(dark: bool, alpha: f64) -> Retained<AnyObject> {
    let [r, g, b] = nami::theme::active_theme().palette(dark).ink;
    srgb_color(r, g, b, alpha)
}

unsafe fn apply_enlarged_preview_appearance(
    content: *mut AnyObject,
    stage_view: *mut AnyObject,
    backdrop: crate::platform::EnlargedPreviewBackdrop,
    dark: bool,
) {
    if !content.is_null() {
        let content_layer: *mut AnyObject = msg_send![content, layer];
        if !content_layer.is_null() {
            let [r, g, b] = nami::theme::active_theme().palette(dark).surface;
            let bg_color = srgb_color(r, g, b, 0.98);
            let border_color = enlarged_preview_ink_color(dark, if dark { 0.16 } else { 0.12 });
            let cg_bg: *const c_void = msg_send![&*bg_color, CGColor];
            let cg_border: *const c_void = msg_send![&*border_color, CGColor];
            let _: () = msg_send![content_layer, setBackgroundColor: cg_bg];
            let _: () = msg_send![content_layer, setBorderColor: cg_border];
        }
    }
    if !stage_view.is_null() {
        let stage_layer: *mut AnyObject = msg_send![stage_view, layer];
        if backdrop == crate::platform::EnlargedPreviewBackdrop::Checkerboard {
            ENLARGED_PREVIEW_CHECKERBOARD.store(if dark { 2 } else { 1 }, Ordering::SeqCst);
            if !stage_layer.is_null() {
                let _: () = msg_send![stage_layer, setCornerRadius: 6.0_f64];
                let _: () = msg_send![stage_layer, setMasksToBounds: true];
                let hairline = enlarged_preview_ink_color(dark, if dark { 0.10 } else { 0.08 });
                let cg_hairline: *const c_void = msg_send![&*hairline, CGColor];
                let _: () = msg_send![stage_layer, setBorderColor: cg_hairline];
                let _: () = msg_send![stage_layer, setBorderWidth: 0.5_f64];
            }
        } else {
            ENLARGED_PREVIEW_CHECKERBOARD.store(0, Ordering::SeqCst);
            if !stage_layer.is_null() {
                let _: () = msg_send![stage_layer, setCornerRadius: 6.0_f64];
                let _: () = msg_send![stage_layer, setMasksToBounds: true];
                let _: () = msg_send![stage_layer, setBorderWidth: 0.0_f64];
                let _: () = msg_send![stage_layer, setBorderColor: std::ptr::null::<c_void>()];
            }
        }
        let _: () = msg_send![stage_view, setNeedsDisplay: true];
    }
}

fn current_enlarged_backdrop() -> crate::platform::EnlargedPreviewBackdrop {
    match ENLARGED_PREVIEW_BACKDROP.load(Ordering::SeqCst) {
        1 => crate::platform::EnlargedPreviewBackdrop::Checkerboard,
        _ => crate::platform::EnlargedPreviewBackdrop::AdaptiveNeutral,
    }
}

unsafe fn is_dark_appearance(target: Option<*mut AnyObject>) -> bool {
    let appearance: *mut AnyObject = target
        .map(|obj| msg_send![obj, effectiveAppearance])
        .filter(|ptr: &*mut AnyObject| !ptr.is_null())
        .unwrap_or_else(|| {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            if app.is_null() {
                std::ptr::null_mut()
            } else {
                msg_send![app, effectiveAppearance]
            }
        });
    if appearance.is_null() {
        return false;
    }
    let aqua = NSString::from_str("NSAppearanceNameAqua");
    let dark = NSString::from_str("NSAppearanceNameDarkAqua");
    let names = NSArray::from_retained_slice(&[aqua, dark]);
    let best: Option<Retained<NSString>> =
        msg_send![appearance, bestMatchFromAppearancesWithNames: &*names];
    best.is_some_and(|name| name.to_string().contains("Dark"))
}

unsafe fn checkerboard_pattern_color(
    theme: nami::theme::ThemeId,
    dark: bool,
) -> Option<Retained<AnyObject>> {
    let tile_px: usize = 32; // 16pt @ 2x -> 8pt crisp checkerboard squares
    let half_px: usize = tile_px / 2;
    let alloc: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
    let bitmap: Option<Retained<AnyObject>> = msg_send![
        alloc,
        initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
        pixelsWide: tile_px as isize,
        pixelsHigh: tile_px as isize,
        bitsPerSample: 8isize,
        samplesPerPixel: 4isize,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: ns_string!("NSCalibratedRGBColorSpace"),
        bytesPerRow: (tile_px * 4) as isize,
        bitsPerPixel: 32isize
    ];
    let bitmap = bitmap?;
    let ptr: *mut u8 = msg_send![&*bitmap, bitmapData];
    if ptr.is_null() {
        return None;
    }
    let palette = theme.palette(dark);
    let (a, b): ([u8; 4], [u8; 4]) = (palette.checkerboard_a, palette.checkerboard_b);
    let slice = std::slice::from_raw_parts_mut(ptr, tile_px * tile_px * 4);
    for y in 0..tile_px {
        for x in 0..tile_px {
            let color = if (x < half_px) == (y < half_px) { a } else { b };
            let idx = (y * tile_px + x) * 4;
            slice[idx..idx + 4].copy_from_slice(&color);
        }
    }
    let point_size = NSSize::new(16.0, 16.0);
    let _: () = msg_send![&*bitmap, setSize: point_size];
    let img_alloc: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
    let img: Retained<AnyObject> = msg_send![img_alloc, initWithSize: point_size];
    let _: () = msg_send![&*img, addRepresentation: &*bitmap];
    msg_send![class!(NSColor), colorWithPatternImage: &*img]
}

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSView)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = ()]
    pub(super) struct NamiPreviewStageView;

    impl NamiPreviewStageView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty_rect: NSRect) {
            let mode = ENLARGED_PREVIEW_CHECKERBOARD.load(Ordering::SeqCst);
            if mode == 0 {
                return;
            }
            unsafe {
                if let Some(color) = cached_checkerboard_pattern_color(mode == 2) {
                    let _: () = msg_send![&*color, setFill];
                    let _: () = msg_send![class!(NSBezierPath), fillRect: dirty_rect];
                }
            }
        }
    }
);

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSView)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = ()]
    pub(super) struct NamiQrCardView;

    impl NamiQrCardView {
        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            unsafe {
                let bounds: NSRect = msg_send![self, bounds];
                let cursor = if ENLARGED_PREVIEW_ZOOMED.load(Ordering::SeqCst) {
                    msg_send![class!(NSCursor), openHandCursor]
                } else {
                    zoom_out_cursor()
                };
                if let Some(cursor) = cursor {
                    let _: () = msg_send![self, addCursorRect: bounds, cursor: &*cursor];
                }
            }
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            unsafe {
                let _: () = msg_send![super(self), viewDidChangeEffectiveAppearance];
                let self_obj = (self as *const NamiQrCardView)
                    .cast::<AnyObject>()
                    .cast_mut();
                let dark = is_dark_appearance(Some(self_obj));
                // Read stage view lock-free so AppKit synchronous appearance callbacks
                // during window setup or live theme changes can never deadlock on ENLARGED_QR_WINDOW.
                let stage_ptr = ENLARGED_PREVIEW_STAGE_VIEW.load(Ordering::SeqCst);
                apply_enlarged_preview_appearance(
                    self_obj,
                    stage_ptr as *mut AnyObject,
                    current_enlarged_backdrop(),
                    dark,
                );
            }
        }
    }
);

pub(super) fn should_swallow_enlarged_preview_local_click(
    event_window_ptr: usize,
    preview_window_ptr: usize,
    mouse_loc: NSPoint,
    preview_frame: NSRect,
) -> bool {
    if preview_window_ptr == 0 || event_window_ptr == preview_window_ptr {
        return false;
    }
    let inside_preview = mouse_loc.x >= preview_frame.origin.x
        && mouse_loc.x <= preview_frame.origin.x + preview_frame.size.width
        && mouse_loc.y >= preview_frame.origin.y
        && mouse_loc.y <= preview_frame.origin.y + preview_frame.size.height;
    !inside_preview
}

pub(super) fn is_enlarged_preview_pannable(doc_size: NSSize, visible_size: NSSize) -> bool {
    doc_size.width > visible_size.width + 4.0 || doc_size.height > visible_size.height + 4.0
}

pub(super) fn compute_initial_scroll_origin(
    doc_size: NSSize,
    visible_size: NSSize,
    is_flipped: bool,
) -> NSPoint {
    if is_flipped {
        NSPoint::ZERO
    } else {
        NSPoint::new(0.0, (doc_size.height - visible_size.height).max(0.0))
    }
}

pub(super) fn compute_step_magnification(current: f64, direction: i8, min_mag: f64) -> f64 {
    let min = if min_mag.is_finite() && min_mag > 0.05 && min_mag <= 1.0 {
        min_mag
    } else {
        1.0
    };
    let base = if current.is_finite() && current >= min {
        current
    } else {
        min
    };
    if direction == 0 {
        return min;
    }
    if direction == 2 {
        return 1.0_f64.clamp(min, ENLARGED_PREVIEW_MAX_MAGNIFICATION);
    }
    if direction > 0 {
        let next = (base * 1.25).min(ENLARGED_PREVIEW_MAX_MAGNIFICATION);
        if base < 0.99 && (next - 1.0).abs() <= 0.06 {
            1.0
        } else {
            next
        }
    } else {
        let next = (base / 1.25).max(min);
        if base > 1.01 && (next - 1.0).abs() <= 0.06 {
            1.0
        } else if (next - min).abs() <= (min * 0.05).max(0.02) {
            min
        } else {
            next
        }
    }
}

pub(super) fn compute_wheel_magnification(
    current: f64,
    delta_y: f64,
    precise: bool,
    min_mag: f64,
) -> f64 {
    let min = if min_mag.is_finite() && min_mag > 0.05 && min_mag <= 1.0 {
        min_mag
    } else {
        1.0
    };
    let base = if current.is_finite() && current >= min {
        current
    } else {
        min
    };
    if !delta_y.is_finite() || delta_y == 0.0 {
        return base;
    }
    let step = if precise {
        delta_y * 0.01
    } else {
        delta_y * 0.08
    };
    let factor = (1.0 + step).clamp(0.8, 1.25);
    let next = (base * factor).clamp(min, ENLARGED_PREVIEW_MAX_MAGNIFICATION);
    if step < 0.0 && (next - min).abs() <= 0.02 {
        min
    } else {
        next
    }
}

pub(super) fn compute_pan_origin(
    start_origin: NSPoint,
    delta_screen: NSPoint,
    magnification: f64,
    doc_size: NSSize,
    visible_size: NSSize,
    is_flipped: bool,
) -> NSPoint {
    let mag = if magnification.is_finite() && magnification > 0.01 {
        magnification
    } else {
        1.0
    };
    let raw_x = start_origin.x - delta_screen.x / mag;
    let raw_y = if is_flipped {
        start_origin.y + delta_screen.y / mag
    } else {
        start_origin.y - delta_screen.y / mag
    };
    let max_x = (doc_size.width - visible_size.width).max(0.0);
    let max_y = (doc_size.height - visible_size.height).max(0.0);
    NSPoint::new(raw_x.clamp(0.0, max_x), raw_y.clamp(0.0, max_y))
}

unsafe fn sync_enlarged_zoom_state(
    window: *mut AnyObject,
    scroll_view: *mut AnyObject,
    doc_view: *mut AnyObject,
) {
    if scroll_view.is_null() {
        return;
    }
    let pannable = if !doc_view.is_null() {
        let doc_bounds: NSRect = msg_send![doc_view, bounds];
        let vis: NSRect = msg_send![scroll_view, documentVisibleRect];
        is_enlarged_preview_pannable(doc_bounds.size, vis.size)
    } else {
        let mag: f64 = msg_send![scroll_view, magnification];
        mag.is_finite() && mag > 1.01
    };
    let prev = ENLARGED_PREVIEW_ZOOMED.swap(pannable, Ordering::SeqCst);
    if prev != pannable && !window.is_null() {
        let content: *mut AnyObject = msg_send![window, contentView];
        if !content.is_null() {
            let _: () = msg_send![window, invalidateCursorRectsForView: content];
        }
    }
}

unsafe fn apply_enlarged_magnification(
    window: *mut AnyObject,
    scroll_view: *mut AnyObject,
    doc_view: *mut AnyObject,
    next_mag: f64,
    centered_at_doc_point: Option<NSPoint>,
) {
    if scroll_view.is_null() {
        return;
    }
    let min_mag: f64 = msg_send![scroll_view, minMagnification];
    let min = if min_mag.is_finite() && min_mag > 0.05 && min_mag <= 1.0 {
        min_mag
    } else {
        1.0
    };
    let clamped = next_mag.clamp(min, ENLARGED_PREVIEW_MAX_MAGNIFICATION);
    let center = centered_at_doc_point.unwrap_or_else(|| {
        let vis: NSRect = msg_send![scroll_view, documentVisibleRect];
        NSPoint::new(
            vis.origin.x + vis.size.width * 0.5,
            vis.origin.y + vis.size.height * 0.5,
        )
    });
    let _: () = msg_send![scroll_view, setMagnification: clamped, centeredAtPoint: center];
    sync_enlarged_zoom_state(window, scroll_view, doc_view);
}

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSWindow)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = ()]
    pub(super) struct NamiQrWindow;

    impl NamiQrWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: *mut AnyObject) {
            if !event.is_null() {
                unsafe {
                    let event_type: usize = msg_send![event, type];
                    let win_obj = (self as *const NamiQrWindow)
                        .cast::<AnyObject>()
                        .cast_mut();
                    let scroll_view = ENLARGED_PREVIEW_SCROLL_VIEW.load(Ordering::SeqCst) as *mut AnyObject;
                    let doc_view = ENLARGED_PREVIEW_DOC_VIEW.load(Ordering::SeqCst) as *mut AnyObject;

                    // NSEventTypeLeftMouseDown (1): begin click-or-drag tracking.
                    if event_type == 1 {
                        let start_screen = NSEvent::mouseLocation();
                        let start_origin = if !scroll_view.is_null() {
                            let vis: NSRect = msg_send![scroll_view, documentVisibleRect];
                            vis.origin
                        } else {
                            NSPoint::ZERO
                        };
                        ENLARGED_DRAG_STATE.with(|slot| {
                            *slot.borrow_mut() = Some(EnlargedDragState {
                                start_screen,
                                start_origin,
                                dragged: false,
                            });
                        });
                        return;
                    }

                    // NSEventTypeLeftMouseDragged (6): pan enlarged view whenever content exceeds viewport.
                    if event_type == 6 {
                        if !scroll_view.is_null() && !doc_view.is_null() {
                            let doc_bounds: NSRect = msg_send![doc_view, bounds];
                            let vis: NSRect = msg_send![scroll_view, documentVisibleRect];
                            if is_enlarged_preview_pannable(doc_bounds.size, vis.size) {
                                let mag: f64 = msg_send![scroll_view, magnification];
                                let loc = NSEvent::mouseLocation();
                                let next_pan = ENLARGED_DRAG_STATE.with(|slot| {
                                    let mut guard = slot.borrow_mut();
                                    let state = guard.as_mut()?;
                                    let dx = loc.x - state.start_screen.x;
                                    let dy = loc.y - state.start_screen.y;
                                    if !state.dragged && dx.hypot(dy) > ENLARGED_PREVIEW_DRAG_THRESHOLD {
                                        state.dragged = true;
                                    }
                                    state.dragged.then_some((state.start_origin, NSPoint::new(dx, dy)))
                                });
                                if let Some((start_origin, delta_screen)) = next_pan {
                                    let clip_view: *mut AnyObject = msg_send![scroll_view, contentView];
                                    if !clip_view.is_null() {
                                        let is_flipped: bool = msg_send![clip_view, isFlipped];
                                        let target = compute_pan_origin(
                                            start_origin,
                                            delta_screen,
                                            mag,
                                            doc_bounds.size,
                                            vis.size,
                                            is_flipped,
                                        );
                                        let _: () = msg_send![clip_view, scrollToPoint: target];
                                        let _: () = msg_send![scroll_view, reflectScrolledClipView: clip_view];
                                    }
                                }
                            }
                        }
                        return;
                    }

                    // NSEventTypeLeftMouseUp (2): single-click without drag closes the preview.
                    if event_type == 2 {
                        let dragged = ENLARGED_DRAG_STATE
                            .with(|slot| slot.borrow_mut().take().is_some_and(|s| s.dragged));
                        if !dragged {
                            dismiss_enlarged_qr(false);
                        }
                        return;
                    }

                    // NSEventTypeScrollWheel (22): Cmd+scroll zooms around pointer; plain scroll pans.
                    if event_type == 22 {
                        let modifiers: usize = msg_send![event, modifierFlags];
                        if (modifiers & (1usize << 20)) != 0 && !scroll_view.is_null() {
                            let delta_y: f64 = msg_send![event, scrollingDeltaY];
                            let precise: bool = msg_send![event, hasPreciseScrollingDeltas];
                            let mag: f64 = msg_send![scroll_view, magnification];
                            let min_mag: f64 = msg_send![scroll_view, minMagnification];
                            let next_mag = compute_wheel_magnification(mag, delta_y, precise, min_mag);
                            let pt_in_doc = if !doc_view.is_null() {
                                let loc_in_win: NSPoint = msg_send![event, locationInWindow];
                                let pt: NSPoint = msg_send![doc_view, convertPoint: loc_in_win, fromView: std::ptr::null::<AnyObject>()];
                                Some(pt)
                            } else {
                                None
                            };
                            apply_enlarged_magnification(win_obj, scroll_view, doc_view, next_mag, pt_in_doc);
                            return;
                        }
                        let _: () = msg_send![super(self), sendEvent: event];
                        return;
                    }

                    // NSEventTypeMagnify (30): trackpad pinch-to-zoom.
                    if event_type == 30 {
                        let _: () = msg_send![super(self), sendEvent: event];
                        sync_enlarged_zoom_state(win_obj, scroll_view, doc_view);
                        return;
                    }

                    // NSEventTypeKeyDown (10): Escape (53) or Space (49) shrinks back;
                    // +/=/−/0/1 (with or without Cmd) adjusts zoom; swallow unmodified keys so no NSBeep.
                    if event_type == 10 {
                        let key_code: u16 = msg_send![event, keyCode];
                        if key_code == 53 || key_code == 49 {
                            dismiss_enlarged_qr(false);
                            return;
                        }
                        let modifiers: usize = msg_send![event, modifierFlags];
                        let ctrl_or_opt = (modifiers & ((1usize << 18) | (1usize << 19))) != 0;
                        if !ctrl_or_opt && !scroll_view.is_null() {
                            let direction = match key_code {
                                24 | 69 => Some(1),
                                27 | 78 => Some(-1),
                                29 | 82 => Some(0),
                                18 | 83 => Some(2),
                                _ => None,
                            };
                            if let Some(dir) = direction {
                                let mag: f64 = msg_send![scroll_view, magnification];
                                let min_mag: f64 = msg_send![scroll_view, minMagnification];
                                let next_mag = compute_step_magnification(mag, dir, min_mag);
                                apply_enlarged_magnification(win_obj, scroll_view, doc_view, next_mag, None);
                                return;
                            }
                        }
                        if (modifiers & (1usize << 20)) == 0 {
                            return;
                        }
                    }
                    let _: () = msg_send![super(self), sendEvent: event];
                }
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: *mut AnyObject) {
            dismiss_enlarged_qr(false);
        }

        #[unsafe(method(resignKeyWindow))]
        fn resign_key_window(&self) {
            unsafe {
                let _: () = msg_send![super(self), resignKeyWindow];
            }
            dismiss_enlarged_qr(true);
        }
    }
);

type EnlargedQrDismissCallback = Box<dyn Fn(bool) + Send + Sync>;

pub(super) struct EnlargedQrWindowState {
    pub(super) window_ptr: usize,
    pub(super) stage_view_ptr: usize,
    pub(super) scroll_view_ptr: usize,
    pub(super) doc_view_ptr: usize,
    pub(super) image_view_ptr: usize,
    pub(super) surface_ptr: usize,
    pub(super) visible: bool,
    pub(super) closing_internally: bool,
    pub(super) on_dismiss: Option<EnlargedQrDismissCallback>,
}

pub(super) static ENLARGED_QR_WINDOW: OnceLock<Mutex<Option<EnlargedQrWindowState>>> =
    OnceLock::new();
pub(super) static ENLARGED_QR_VISIBLE: AtomicBool = AtomicBool::new(false);
static ENLARGED_PREVIEW_SCROLL_VIEW: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static ENLARGED_PREVIEW_DOC_VIEW: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

fn remove_enlarged_local_monitor() {
    ENLARGED_LOCAL_MONITOR.with(|slot| {
        if let Some(monitor) = slot.borrow_mut().take() {
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
    });
}

fn install_enlarged_local_monitor(preview_window_ptr: usize) {
    remove_enlarged_local_monitor();
    if preview_window_ptr == 0 {
        return;
    }
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        if !enlarged_qr_visible() {
            return event.as_ptr();
        }
        let preview_window = preview_window_ptr as *mut AnyObject;
        if preview_window.is_null() {
            return event.as_ptr();
        }
        unsafe {
            let event_window: *mut AnyObject = msg_send![event.as_ptr(), window];
            let mouse_loc = NSEvent::mouseLocation();
            let preview_frame: NSRect = msg_send![preview_window, frame];
            if should_swallow_enlarged_preview_local_click(
                event_window as usize,
                preview_window_ptr,
                mouse_loc,
                preview_frame,
            ) {
                dismiss_enlarged_qr(false);
                return std::ptr::null_mut();
            }
        }
        event.as_ptr()
    });
    let mask =
        NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown;
    let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) };
    ENLARGED_LOCAL_MONITOR.with(|slot| {
        *slot.borrow_mut() = monitor;
    });
}

fn clear_enlarged_interaction_state() {
    remove_enlarged_local_monitor();
    ENLARGED_DRAG_STATE.with(|slot| {
        *slot.borrow_mut() = None;
    });
    ENLARGED_PREVIEW_ZOOMED.store(false, Ordering::SeqCst);
}

pub fn enlarged_qr_visible() -> bool {
    ENLARGED_QR_VISIBLE.load(Ordering::SeqCst)
}

const IO_SURFACE_PURGEABLE_EMPTY: u32 = 2;

unsafe fn purge_and_release_io_surface(surface_ptr: usize) {
    if surface_ptr != 0 {
        let ptr = surface_ptr as *const c_void;
        let mut old_state = 0u32;
        let _ = IOSurfaceSetPurgeable(ptr, IO_SURFACE_PURGEABLE_EMPTY, &mut old_state);
        CFRelease(ptr);
    }
}

pub(super) struct EnlargedQrDismissPlan {
    pub(super) window_ptr: usize,
    pub(super) doc_view_ptr: usize,
    pub(super) image_view_ptr: usize,
    pub(super) surface_ptr: usize,
    pub(super) callback: Option<EnlargedQrDismissCallback>,
}

pub(super) fn take_enlarged_qr_dismiss_plan(
    invoke_callback: bool,
) -> Option<EnlargedQrDismissPlan> {
    let lock = ENLARGED_QR_WINDOW.get()?;
    let mut slot = lock.lock().ok()?;
    let state = slot.as_mut()?;
    if !state.visible || state.closing_internally {
        return None;
    }
    state.closing_internally = true;
    state.visible = false;
    ENLARGED_QR_VISIBLE.store(false, Ordering::SeqCst);
    let surface_ptr = std::mem::take(&mut state.surface_ptr);
    let callback = if invoke_callback {
        state.on_dismiss.take()
    } else {
        state.on_dismiss = None;
        None
    };
    Some(EnlargedQrDismissPlan {
        window_ptr: state.window_ptr,
        doc_view_ptr: state.doc_view_ptr,
        image_view_ptr: state.image_view_ptr,
        surface_ptr,
        callback,
    })
}

unsafe fn flush_ca_transaction() {
    if let Some(tx_cls) = objc2::runtime::AnyClass::get(c"CATransaction") {
        let _: () = msg_send![tx_cls, flush];
    }
}

unsafe fn clear_enlarged_preview_contents(
    window: *mut AnyObject,
    doc_view: *mut AnyObject,
    image_view: *mut AnyObject,
) {
    if !image_view.is_null() {
        let image_layer: *mut AnyObject = msg_send![image_view, layer];
        if !image_layer.is_null() {
            let _: () = msg_send![image_layer, setContents: std::ptr::null_mut::<AnyObject>()];
        }
        let _: () = msg_send![image_view, setFrame: NSRect::ZERO];
    }
    if !doc_view.is_null() {
        let _: () = msg_send![doc_view, setFrame: NSRect::ZERO];
    }
    if !window.is_null() {
        let _: () = msg_send![window, setContentSize: NSSize::new(1.0, 1.0)];
    }
}

pub(super) fn finish_enlarged_qr_close() {
    if let Some(lock) = ENLARGED_QR_WINDOW.get() {
        if let Ok(mut slot) = lock.lock() {
            if let Some(state) = slot.as_mut() {
                state.closing_internally = false;
            }
        }
    }
}

fn perform_enlarged_qr_hide(plan: &EnlargedQrDismissPlan) {
    clear_enlarged_interaction_state();
    let window = plan.window_ptr as *mut AnyObject;
    let doc_view = plan.doc_view_ptr as *mut AnyObject;
    let image_view = plan.image_view_ptr as *mut AnyObject;
    objc2::rc::autoreleasepool(|_| unsafe {
        clear_enlarged_preview_contents(window, doc_view, image_view);
        let _: () = msg_send![window, orderOut: std::ptr::null_mut::<AnyObject>()];
        flush_ca_transaction();
        purge_and_release_io_surface(plan.surface_ptr);
    });
    finish_enlarged_qr_close();
    crate::platform::release_allocator_memory();
    // Tear down the NSWindow + NSBackingStoreBuffered off the current AppKit call stack.
    defer_on_main(close_enlarged_qr_if_hidden);
}

fn dismiss_enlarged_qr(clicked_outside: bool) {
    // Release ENLARGED_QR_WINDOW before calling AppKit orderOut:, because orderOut:
    // synchronously re-enters resignKeyWindow -> dismiss_enlarged_qr on the main thread.
    let Some(plan) = take_enlarged_qr_dismiss_plan(true) else {
        return;
    };
    perform_enlarged_qr_hide(&plan);
    if let Some(callback) = plan.callback {
        callback(clicked_outside);
    }
}

pub fn hide_enlarged_qr() {
    if !is_main_thread() {
        return;
    }
    let Some(plan) = take_enlarged_qr_dismiss_plan(false) else {
        return;
    };
    perform_enlarged_qr_hide(&plan);
}

#[cfg(feature = "ui-tests")]
pub fn test_enlarged_preview_metrics() -> Option<(f64, f64, f64)> {
    let window_ptr = {
        let lock = ENLARGED_QR_WINDOW.get()?;
        let guard = lock.lock().ok()?;
        let state = guard.as_ref()?;
        if !state.visible {
            return None;
        }
        state.window_ptr
    };
    unsafe {
        let window = window_ptr as *mut AnyObject;
        let frame: NSRect = msg_send![window, frame];
        let screen: Option<Retained<AnyObject>> = msg_send![window, screen];
        let scale: f64 = screen
            .as_deref()
            .map(|s| msg_send![s, backingScaleFactor])
            .unwrap_or(1.0);
        Some((frame.size.width, frame.size.height, scale))
    }
}

#[cfg(feature = "ui-tests")]
pub fn test_send_enlarged_preview_key(key_code: u16, chars: &str) -> bool {
    let window_ptr = {
        let Some(lock) = ENLARGED_QR_WINDOW.get() else {
            return false;
        };
        let Ok(guard) = lock.lock() else {
            return false;
        };
        let Some(state) = guard.as_ref() else {
            return false;
        };
        if !state.visible {
            return false;
        }
        state.window_ptr
    };
    unsafe {
        let window = window_ptr as *mut AnyObject;
        let window_number: isize = msg_send![window, windowNumber];
        let ns_chars = NSString::from_str(chars);
        let event: Option<Retained<AnyObject>> = msg_send![
            class!(NSEvent),
            keyEventWithType: 10usize,
            location: NSPoint::new(0.0, 0.0),
            modifierFlags: 0usize,
            timestamp: 0.0f64,
            windowNumber: window_number,
            context: std::ptr::null_mut::<AnyObject>(),
            characters: &*ns_chars,
            charactersIgnoringModifiers: &*ns_chars,
            isARepeat: false,
            keyCode: key_code
        ];
        if let Some(event) = event {
            let _: () = msg_send![window, sendEvent: &*event];
            true
        } else {
            false
        }
    }
}

#[cfg(feature = "ui-tests")]
pub fn test_resign_enlarged_preview_external() -> bool {
    let visible = ENLARGED_QR_WINDOW
        .get()
        .and_then(|lock| lock.lock().ok())
        .and_then(|guard| guard.as_ref().map(|state| state.visible))
        .unwrap_or(false);
    if !visible {
        return false;
    }
    unsafe {
        // Real AppKit deactivation — lets macOS WindowServer fire resignKeyWindow on NamiQrWindow.
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, deactivate];
    }
    true
}

pub fn apply_app_appearance(mode: nami::model::AppearanceMode) {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let appearance: Option<Retained<AnyObject>> = match mode {
            nami::model::AppearanceMode::Light => {
                msg_send![class!(NSAppearance), appearanceNamed: ns_string!("NSAppearanceNameAqua")]
            }
            nami::model::AppearanceMode::Dark => {
                msg_send![class!(NSAppearance), appearanceNamed: ns_string!("NSAppearanceNameDarkAqua")]
            }
            nami::model::AppearanceMode::System => None,
        };
        let ptr = appearance.as_deref().map_or(std::ptr::null_mut(), |a| {
            a as *const AnyObject as *mut AnyObject
        });
        let _: () = msg_send![app, setAppearance: ptr];
    }
}

pub fn apply_app_theme(theme: nami::theme::ThemeId) {
    nami::theme::set_active_theme(theme);
    if !is_main_thread() {
        return;
    }
    let Some(window_ptr) = ENLARGED_QR_WINDOW
        .get()
        .and_then(|lock| lock.lock().ok())
        .and_then(|guard| {
            guard
                .as_ref()
                .filter(|state| state.visible)
                .map(|state| state.window_ptr)
        })
    else {
        return;
    };
    unsafe {
        let window = window_ptr as *mut AnyObject;
        let content: *mut AnyObject = msg_send![window, contentView];
        if content.is_null() {
            return;
        }
        let stage_ptr = ENLARGED_PREVIEW_STAGE_VIEW.load(Ordering::SeqCst);
        let dark = is_dark_appearance(Some(content));
        apply_enlarged_preview_appearance(
            content,
            stage_ptr as *mut AnyObject,
            current_enlarged_backdrop(),
            dark,
        );
    }
}

#[cfg(feature = "ui-tests")]
pub fn test_set_app_appearance(mode: Option<&str>) {
    apply_app_appearance(nami::model::AppearanceMode::parse(mode));
}

#[cfg(feature = "ui-tests")]
unsafe fn snapshot_ns_window_png(window: *mut AnyObject) -> Option<(Vec<u8>, u8)> {
    objc2::rc::autoreleasepool(|_| {
        let content: Option<Retained<AnyObject>> = msg_send![window, contentView];
        let content = content?;
        let _: () = msg_send![&*content, displayIfNeeded];
        let bounds: NSRect = msg_send![&*content, bounds];
        if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
            return None;
        }
        let rep: Option<Retained<AnyObject>> =
            msg_send![&*content, bitmapImageRepForCachingDisplayInRect: bounds];
        let rep = rep?;
        let _: () = msg_send![&*content, cacheDisplayInRect: bounds, toBitmapImageRep: &*rep];
        let color: Option<Retained<AnyObject>> = msg_send![&*rep, colorAtX: 24isize, y: 24isize];
        let luma = color
            .and_then(|c| {
                let srgb: *mut AnyObject = msg_send![class!(NSColorSpace), sRGBColorSpace];
                let converted: Option<Retained<AnyObject>> =
                    msg_send![&*c, colorUsingColorSpace: srgb];
                converted
            })
            .map(|c| {
                let r: f64 = msg_send![&*c, redComponent];
                let g: f64 = msg_send![&*c, greenComponent];
                let b: f64 = msg_send![&*c, blueComponent];
                ((0.2126 * r + 0.7152 * g + 0.0722 * b) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8
            })
            .unwrap_or(0);
        let data = bitmap_png(&rep)?;
        Some((data.to_vec(), luma))
    })
}

#[cfg(feature = "ui-tests")]
pub fn test_snapshot_enlarged_preview_png() -> Option<(Vec<u8>, u8)> {
    let window_ptr = {
        let lock = ENLARGED_QR_WINDOW.get()?;
        let guard = lock.lock().ok()?;
        let state = guard.as_ref()?;
        if !state.visible {
            return None;
        }
        state.window_ptr
    };
    unsafe { snapshot_ns_window_png(window_ptr as *mut AnyObject) }
}

#[cfg(feature = "ui-tests")]
pub fn test_hide_self_for_external_owner() {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, hide: std::ptr::null::<AnyObject>()];
    }
}

#[cfg(feature = "ui-tests")]
pub fn test_unhide_self() {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, unhideWithoutActivation];
    }
}

#[cfg(feature = "ui-tests")]
pub fn test_has_external_menu_bar_owner() -> bool {
    let Some(owner) = (unsafe { menu_bar_owner() }) else {
        return false;
    };
    let snap = unsafe { app_snapshot(&owner) };
    snap.is_regular && snap.pid != std::process::id() as i32 && snap.bundle_id.is_some()
}

#[cfg(feature = "ui-tests")]
pub fn test_verify_excluded_screenshot_capture() -> Result<serde_json::Value, String> {
    let Some(owner) = (unsafe { menu_bar_owner() }) else {
        return Err("missing live menuBarOwningApplication".into());
    };
    let snap = unsafe { app_snapshot(&owner) };
    let Some(owner_bundle) = snap.bundle_id.clone() else {
        return Err("live menuBarOwningApplication has no bundleIdentifier".into());
    };
    if !snap.is_regular || snap.pid == std::process::id() as i32 {
        return Err(format!(
            "live menuBarOwningApplication is not an external Regular app: pid={} regular={}",
            snap.pid, snap.is_regular
        ));
    }
    let ver = clipboard_version().saturating_add(1);
    let excluded_result =
        clipboard_source_app(ver, Some("com.apple.screencaptureui"), false, |bundle| {
            bundle == owner_bundle
        });
    if excluded_result.is_some() {
        return Err(
            "excluded live menuBarOwningApplication with screencaptureui was not blocked".into(),
        );
    }
    let allowed_result = clipboard_source_app(
        ver.saturating_add(1),
        Some("com.apple.screencaptureui"),
        false,
        |_| false,
    );
    let attributed_bundle = allowed_result.flatten().and_then(|v| {
        v.get("bundleId")
            .and_then(|b| b.as_str())
            .map(str::to_owned)
    });
    if attributed_bundle.as_deref() == Some("com.apple.screencaptureui") {
        return Err(
            "allowed screenshot with screencaptureui misattributed to screencaptureui instead of Regular owner"
                .into(),
        );
    }
    Ok(serde_json::json!({
        "excludedMenuBarScreenshotBlocked": true,
        "allowedScreenshotAttributedRegularApp": attributed_bundle.is_some(),
        "screencaptureuiDetectedAsAccessory": bundle_is_accessory("com.apple.screencaptureui"),
    }))
}

#[cfg(feature = "ui-tests")]
pub fn test_snapshot_window_png(window: &tauri::Window) -> Option<Vec<u8>> {
    let ns_window = window.ns_window().ok()? as usize;
    // Run cacheDisplayInRect: on the GCD main queue outside tao's EventHandler mutex
    // so TaoView::drawRect: does not re-enter handle_nonuser_event while the lock is held.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    defer_on_main(move || {
        let png = unsafe { snapshot_ns_window_png(ns_window as *mut AnyObject).map(|(p, _)| p) };
        let _ = tx.send(png);
    });
    rx.recv_timeout(std::time::Duration::from_secs(5))
        .ok()
        .flatten()
}

pub(super) fn compute_enlarged_preview_origin(
    anchor_frame: Option<NSRect>,
    visible: NSRect,
    size: NSSize,
) -> NSPoint {
    let target = anchor_frame.unwrap_or(visible);
    let raw_x = target.origin.x + (target.size.width - size.width) * 0.5;
    let raw_y = target.origin.y + (target.size.height - size.height) * 0.5;
    let margin = 12.0;
    let min_x = visible.origin.x + margin;
    let max_x = (visible.origin.x + visible.size.width - size.width - margin).max(min_x);
    let min_y = visible.origin.y + margin;
    let max_y = (visible.origin.y + visible.size.height - size.height - margin).max(min_y);
    NSPoint::new(
        raw_x.clamp(min_x, max_x).round(),
        raw_y.clamp(min_y, max_y).round(),
    )
}

#[cfg(test)]
pub(super) fn compute_enlarged_qr_origin(
    anchor_frame: Option<NSRect>,
    visible: NSRect,
    side: f64,
) -> NSPoint {
    compute_enlarged_preview_origin(anchor_frame, visible, NSSize::new(side, side))
}

#[derive(Clone, Copy, Debug)]
pub(super) struct EnlargedImageLayout {
    pub(super) card_size: NSSize,
    pub(super) stage_size: NSSize,
    pub(super) doc_size: NSSize,
    pub(super) image_frame_in_doc: NSRect,
    pub(super) initial_magnification: f64,
    pub(super) min_magnification: f64,
    pub(super) max_magnification: f64,
}

pub(super) fn normalize_screen_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale >= 1.0 {
        scale
    } else {
        1.0
    }
}

pub(super) fn enlarged_preview_stage_limits(visible: NSRect) -> (f64, f64, f64, f64) {
    let inset = ENLARGED_PREVIEW_INSET;
    let max_card_w = (visible.size.width * ENLARGED_PREVIEW_SCREEN_RATIO)
        .min((visible.size.width - inset * 2.0).max(ENLARGED_PREVIEW_MIN_CARD))
        .max(ENLARGED_PREVIEW_MIN_CARD);
    let max_card_h = (visible.size.height * ENLARGED_PREVIEW_SCREEN_RATIO)
        .min((visible.size.height - inset * 2.0).max(ENLARGED_PREVIEW_MIN_CARD))
        .max(ENLARGED_PREVIEW_MIN_CARD);
    let max_stage_w = (max_card_w - inset * 2.0).max(1.0);
    let max_stage_h = (max_card_h - inset * 2.0).max(1.0);
    (max_card_w, max_card_h, max_stage_w, max_stage_h)
}

unsafe fn screen_for_anchor(anchor_obj: Option<*mut AnyObject>) -> *mut AnyObject {
    anchor_obj
        .and_then(|ns| {
            let s: *mut AnyObject = msg_send![ns, screen];
            (!s.is_null()).then_some(s)
        })
        .unwrap_or_else(|| msg_send![class!(NSScreen), mainScreen])
}

pub(super) fn compute_enlarged_image_layout(
    visible: NSRect,
    natural_w: f64,
    natural_h: f64,
    vector: bool,
) -> EnlargedImageLayout {
    let w = if natural_w.is_finite() && natural_w > 0.0 {
        natural_w
    } else {
        320.0
    };
    let h = if natural_h.is_finite() && natural_h > 0.0 {
        natural_h
    } else {
        320.0
    };
    let inset = ENLARGED_PREVIEW_INSET;
    let (max_card_w, max_card_h, max_stage_w, max_stage_h) = enlarged_preview_stage_limits(visible);

    if vector || w.max(h) < ENLARGED_PREVIEW_BITMAP_UP_TARGET {
        let fit_scale = (max_stage_w / w).min(max_stage_h / h);
        let desired_scale = if vector {
            let min_side = w.min(h);
            if min_side < ENLARGED_PREVIEW_SVG_MIN_SIDE {
                ENLARGED_PREVIEW_SVG_MIN_SIDE / min_side
            } else {
                1.0
            }
        } else {
            let max_side = w.max(h);
            (ENLARGED_PREVIEW_BITMAP_UP_TARGET / max_side).min(ENLARGED_PREVIEW_BITMAP_MAX_UPSCALE)
        };
        let scale = desired_scale.min(fit_scale);
        let raw_img_w = (w * scale).round().max(1.0);
        let raw_img_h = (h * scale).round().max(1.0);
        let card_w = (raw_img_w + inset * 2.0)
            .max(ENLARGED_PREVIEW_MIN_CARD)
            .min(max_card_w)
            .round();
        let card_h = (raw_img_h + inset * 2.0)
            .max(ENLARGED_PREVIEW_MIN_CARD)
            .min(max_card_h)
            .round();
        let stage_size = NSSize::new(
            (card_w - inset * 2.0).max(1.0),
            (card_h - inset * 2.0).max(1.0),
        );
        let img_w = raw_img_w.min(stage_size.width);
        let img_h = raw_img_h.min(stage_size.height);
        let img_x = ((stage_size.width - img_w) * 0.5).round();
        let img_y = ((stage_size.height - img_h) * 0.5).round();
        return EnlargedImageLayout {
            card_size: NSSize::new(card_w, card_h),
            stage_size,
            doc_size: stage_size,
            image_frame_in_doc: NSRect::new(NSPoint::new(img_x, img_y), NSSize::new(img_w, img_h)),
            initial_magnification: 1.0,
            min_magnification: 1.0,
            max_magnification: ENLARGED_PREVIEW_MAX_MAGNIFICATION,
        };
    }

    let full_w = w.round().max(1.0);
    let full_h = h.round().max(1.0);
    let overflow_w = full_w > max_stage_w + 0.5;
    let overflow_h = full_h > max_stage_h + 0.5;

    if overflow_w && overflow_h {
        // Huge both-axes overflow (e.g. 4K photo): fit screen cleanly at launch while
        // keeping the documentView at full 1:1 resolution for lossless Cmd+1 / zoom.
        let fit_scale = (max_stage_w / full_w)
            .min(max_stage_h / full_h)
            .clamp(0.05, 1.0);
        let fit_w = (full_w * fit_scale).round().max(1.0);
        let fit_h = (full_h * fit_scale).round().max(1.0);
        let card_w = (fit_w + inset * 2.0)
            .max(ENLARGED_PREVIEW_MIN_CARD)
            .min(max_card_w)
            .round();
        let card_h = (fit_h + inset * 2.0)
            .max(ENLARGED_PREVIEW_MIN_CARD)
            .min(max_card_h)
            .round();
        let stage_size = NSSize::new(
            (card_w - inset * 2.0).max(1.0),
            (card_h - inset * 2.0).max(1.0),
        );
        let min_mag = (stage_size.width / full_w)
            .min(stage_size.height / full_h)
            .clamp(0.05, 1.0);
        return EnlargedImageLayout {
            card_size: NSSize::new(card_w, card_h),
            stage_size,
            doc_size: NSSize::new(full_w, full_h),
            image_frame_in_doc: NSRect::new(NSPoint::ZERO, NSSize::new(full_w, full_h)),
            initial_magnification: min_mag,
            min_magnification: min_mag,
            max_magnification: ENLARGED_PREVIEW_MAX_MAGNIFICATION,
        };
    }

    if overflow_w || overflow_h {
        // Single-axis overflow (tall or ultra-wide screenshot): open at exact 1:1 readable
        // size with scrollbars/pan, while allowing zoom-out down to fit-screen.
        let stage_w_cap = max_stage_w.floor().max(1.0);
        let stage_h_cap = max_stage_h.floor().max(1.0);
        let card_w = (full_w.min(stage_w_cap) + inset * 2.0)
            .max(ENLARGED_PREVIEW_MIN_CARD)
            .min(max_card_w)
            .round();
        let card_h = (full_h.min(stage_h_cap) + inset * 2.0)
            .max(ENLARGED_PREVIEW_MIN_CARD)
            .min(max_card_h)
            .round();
        let stage_size = NSSize::new(
            (card_w - inset * 2.0).max(1.0),
            (card_h - inset * 2.0).max(1.0),
        );
        let doc_w = full_w.max(stage_size.width);
        let doc_h = full_h.max(stage_size.height);
        let img_x = ((doc_w - full_w) * 0.5).round();
        let img_y = ((doc_h - full_h) * 0.5).round();
        let min_mag = (stage_size.width / doc_w)
            .min(stage_size.height / doc_h)
            .clamp(0.05, 1.0);
        return EnlargedImageLayout {
            card_size: NSSize::new(card_w, card_h),
            stage_size,
            doc_size: NSSize::new(doc_w, doc_h),
            image_frame_in_doc: NSRect::new(
                NSPoint::new(img_x, img_y),
                NSSize::new(full_w, full_h),
            ),
            initial_magnification: 1.0,
            min_magnification: min_mag,
            max_magnification: ENLARGED_PREVIEW_MAX_MAGNIFICATION,
        };
    }

    // Standard bitmap (<= 88% screen): exact 1:1 physical Retina clarity with zero scaling.
    let card_w = (full_w + inset * 2.0)
        .max(ENLARGED_PREVIEW_MIN_CARD)
        .min(max_card_w)
        .round();
    let card_h = (full_h + inset * 2.0)
        .max(ENLARGED_PREVIEW_MIN_CARD)
        .min(max_card_h)
        .round();
    let stage_size = NSSize::new(
        (card_w - inset * 2.0).max(1.0),
        (card_h - inset * 2.0).max(1.0),
    );
    let img_x = ((stage_size.width - full_w) * 0.5).round().max(0.0);
    let img_y = ((stage_size.height - full_h) * 0.5).round().max(0.0);
    EnlargedImageLayout {
        card_size: NSSize::new(card_w, card_h),
        stage_size,
        doc_size: stage_size,
        image_frame_in_doc: NSRect::new(NSPoint::new(img_x, img_y), NSSize::new(full_w, full_h)),
        initial_magnification: 1.0,
        min_magnification: 1.0,
        max_magnification: ENLARGED_PREVIEW_MAX_MAGNIFICATION,
    }
}

pub(super) fn logical_bitmap_dimensions(
    pixel_w: f64,
    pixel_h: f64,
    scale_factor: f64,
) -> (f64, f64) {
    let scale = normalize_screen_scale(scale_factor);
    ((pixel_w / scale).max(1.0), (pixel_h / scale).max(1.0))
}

pub(super) fn compute_enlarged_viewport_pixels(visible: NSRect, screen_scale: f64) -> (u32, u32) {
    let scale = normalize_screen_scale(screen_scale);
    let (_, _, max_stage_w, max_stage_h) = enlarged_preview_stage_limits(visible);
    let px_w = (max_stage_w * scale).ceil().max(1.0) as u32;
    let px_h = (max_stage_h * scale).ceil().max(1.0) as u32;
    (px_w, px_h)
}

pub fn enlarged_preview_decode_budget(
    anchor_window: Option<&tauri::Window>,
    max_edge: u32,
) -> crate::platform::EnlargedDecodeBudget {
    if !is_main_thread() {
        return crate::platform::EnlargedDecodeBudget::edge_only(max_edge);
    }
    objc2::rc::autoreleasepool(|_| unsafe {
        let anchor_obj = anchor_window
            .and_then(|win| win.ns_window().ok())
            .map(|ns| ns.cast::<AnyObject>());
        let screen = screen_for_anchor(anchor_obj);
        if screen.is_null() {
            return crate::platform::EnlargedDecodeBudget::edge_only(max_edge);
        }
        let visible: NSRect = msg_send![screen, visibleFrame];
        let scale: f64 = msg_send![screen, backingScaleFactor];
        let (viewport_max_width, viewport_max_height) =
            compute_enlarged_viewport_pixels(visible, scale);
        crate::platform::EnlargedDecodeBudget {
            max_edge,
            viewport_max_width,
            viewport_max_height,
        }
    })
}

fn show_enlarged_window_inner(
    image: &crate::platform::EnlargedImageData,
    backdrop: crate::platform::EnlargedPreviewBackdrop,
    anchor_window: Option<&tauri::Window>,
    layout_for_visible: impl FnOnce(Option<NSRect>, f64) -> (EnlargedImageLayout, Option<NSPoint>),
    on_dismiss: impl Fn(bool) + Send + Sync + 'static,
) -> Result<(), String> {
    let contents_ptr = image.layer_contents_ptr();
    if contents_ptr.is_null() {
        return Err("invalid_argument".into());
    }
    objc2::rc::autoreleasepool(|_| unsafe {
        #[link(name = "QuartzCore", kind = "framework")]
        unsafe extern "C" {
            static kCAGravityResizeAspect: *const AnyObject;
        }
        let new_surface_ptr = image
            .io_surface_ptr()
            .map_or(0usize, |ptr| CFRetain(ptr) as usize);
        let anchor_ns = anchor_window.and_then(|win| win.ns_window().ok());
        let anchor_obj = anchor_ns.map(|ns| ns.cast::<AnyObject>());
        let anchor_level: isize = anchor_obj.map(|ns| msg_send![ns, level]).unwrap_or(0);
        let preview_level = anchor_level.saturating_add(1).max(4);
        let dark = is_dark_appearance(anchor_obj);
        let screen = screen_for_anchor(anchor_obj);
        let (visible, screen_scale) = if !screen.is_null() {
            let rect: NSRect = msg_send![screen, visibleFrame];
            let scale: f64 = msg_send![screen, backingScaleFactor];
            (Some(rect), normalize_screen_scale(scale))
        } else {
            (None, 1.0)
        };
        let (layout, origin) = layout_for_visible(visible, screen_scale);
        let card_size = layout.card_size;
        let inset = ENLARGED_PREVIEW_INSET;
        let stage_frame = NSRect::new(NSPoint::new(inset, inset), layout.stage_size);
        let stage_bounds = NSRect::new(NSPoint::ZERO, layout.stage_size);
        let doc_frame = NSRect::new(NSPoint::ZERO, layout.doc_size);
        let image_frame_in_doc = layout.image_frame_in_doc;
        let mut on_dismiss: Option<EnlargedQrDismissCallback> = Some(Box::new(on_dismiss));
        let mut replaced_surface_ptr = 0usize;
        let existing = {
            let mut slot =
                nami::lock_or_recover(ENLARGED_QR_WINDOW.get_or_init(|| Mutex::new(None)));
            slot.as_mut().map(|state| {
                replaced_surface_ptr = std::mem::replace(&mut state.surface_ptr, new_surface_ptr);
                state.visible = true;
                state.closing_internally = false;
                state.on_dismiss = on_dismiss.take();
                ENLARGED_QR_VISIBLE.store(true, Ordering::SeqCst);
                (
                    state.window_ptr as *mut AnyObject,
                    state.stage_view_ptr as *mut AnyObject,
                    state.scroll_view_ptr as *mut AnyObject,
                    state.doc_view_ptr as *mut AnyObject,
                    state.image_view_ptr as *mut AnyObject,
                )
            })
        };

        // Never hold ENLARGED_QR_WINDOW across AppKit calls: setContentView:, setContentSize:,
        // and appearance updates can synchronously invoke NSView / NSWindow delegates.
        let (window, stage_view, scroll_view, doc_view, image_view) = if let Some(handles) =
            existing
        {
            handles
        } else {
            let rect = NSRect::new(NSPoint::new(0.0, 0.0), card_size);
            // Must use NamiQrWindow::class() so objc2 registers the custom class.
            let alloc: Allocated<NamiQrWindow> = msg_send![NamiQrWindow::class(), alloc];
            // Borderless floating card (styleMask = 0), NSBackingStoreBuffered = 2.
            let win: Retained<NamiQrWindow> = msg_send![
                alloc,
                initWithContentRect: rect,
                styleMask: 0usize,
                backing: 2usize,
                defer: false
            ];
            let win_obj = (&*win as *const NamiQrWindow)
                .cast::<AnyObject>()
                .cast_mut();
            let _: () = msg_send![win_obj, setReleasedWhenClosed: false];
            let _: () = msg_send![win_obj, setOpaque: false];
            let clear: Retained<AnyObject> = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![win_obj, setBackgroundColor: &*clear];
            let _: () = msg_send![win_obj, setHasShadow: true];
            // Above normal floating panels so it renders cleanly over the clipboard window.
            let _: () = msg_send![win_obj, setLevel: 4isize];
            let _: () = msg_send![win_obj, setCollectionBehavior: (1usize << 1) | (1usize << 8)];

            let content_alloc: Allocated<NamiQrCardView> =
                msg_send![NamiQrCardView::class(), alloc];
            let content_view: Retained<NamiQrCardView> =
                msg_send![content_alloc, initWithFrame: rect];
            let _: () = msg_send![win_obj, setContentView: &*content_view];
            let content: *mut AnyObject = msg_send![win_obj, contentView];
            let _: () = msg_send![content, setWantsLayer: true];
            let content_layer: *mut AnyObject = msg_send![content, layer];
            if !content_layer.is_null() {
                let _: () = msg_send![content_layer, setCornerRadius: 10.0_f64];
                let _: () = msg_send![content_layer, setMasksToBounds: true];
                let _: () = msg_send![content_layer, setBorderWidth: 0.5_f64];
            }

            let stage_alloc: Allocated<NamiPreviewStageView> =
                msg_send![NamiPreviewStageView::class(), alloc];
            let stage: Retained<NamiPreviewStageView> =
                msg_send![stage_alloc, initWithFrame: stage_frame];
            let stage_obj = (&*stage as *const NamiPreviewStageView)
                .cast::<AnyObject>()
                .cast_mut();
            let _: () = msg_send![stage_obj, setWantsLayer: true];
            let _: () = msg_send![content, addSubview: stage_obj];

            let scroll_alloc: Allocated<AnyObject> = msg_send![class!(NSScrollView), alloc];
            let scroll: Retained<AnyObject> = msg_send![scroll_alloc, initWithFrame: stage_bounds];
            let scroll_obj = (&*scroll as *const AnyObject).cast_mut();
            let _: () = msg_send![scroll_obj, setDrawsBackground: false];
            let _: () = msg_send![scroll_obj, setBorderType: 0usize];
            let _: () = msg_send![scroll_obj, setHasVerticalScroller: true];
            let _: () = msg_send![scroll_obj, setHasHorizontalScroller: true];
            let _: () = msg_send![scroll_obj, setAutohidesScrollers: true];
            // NSScrollerStyleOverlay = 1.
            let _: () = msg_send![scroll_obj, setScrollerStyle: 1isize];
            let _: () = msg_send![scroll_obj, setAllowsMagnification: true];
            let _: () = msg_send![scroll_obj, setMinMagnification: 1.0_f64];
            let _: () =
                msg_send![scroll_obj, setMaxMagnification: ENLARGED_PREVIEW_MAX_MAGNIFICATION];
            let clip_view: *mut AnyObject = msg_send![scroll_obj, contentView];
            if !clip_view.is_null() {
                let _: () = msg_send![clip_view, setDrawsBackground: false];
                let _: () = msg_send![clip_view, setCopiesOnScroll: false];
            }

            let doc_alloc: Allocated<AnyObject> = msg_send![class!(NSView), alloc];
            let doc: Retained<AnyObject> = msg_send![doc_alloc, initWithFrame: doc_frame];
            let doc_obj = (&*doc as *const AnyObject).cast_mut();

            // Use a layer-hosting NSView + CALayer.contents directly bound to an IOSurfaceRef
            // (with CGImageRef fallback only when IOSurface is unavailable) so CoreGraphics never
            // pins permanent SM=COW buffers in process-global get_cache.image_cache.
            let view_alloc: Allocated<AnyObject> = msg_send![class!(NSView), alloc];
            let view: Retained<AnyObject> =
                msg_send![view_alloc, initWithFrame: image_frame_in_doc];
            if let Some(ca_cls) = objc2::runtime::AnyClass::get(c"CALayer") {
                let ca_layer: Retained<AnyObject> = msg_send![ca_cls, layer];
                let _: () = msg_send![&*view, setLayer: &*ca_layer];
            }
            let _: () = msg_send![&*view, setWantsLayer: true];
            // NSViewLayerContentsRedrawNever = 0.
            let _: () = msg_send![&*view, setLayerContentsRedrawPolicy: 0isize];
            let _: () = msg_send![doc_obj, addSubview: &*view];
            let _: () = msg_send![scroll_obj, setDocumentView: doc_obj];
            let _: () = msg_send![stage_obj, addSubview: scroll_obj];

            let stage_ptr = stage_obj as usize;
            let scroll_ptr = scroll_obj as usize;
            let doc_ptr = doc_obj as usize;
            let view_ptr = (&*view as *const AnyObject) as usize;
            let win_ptr = Retained::into_raw(win) as usize;
            ENLARGED_PREVIEW_STAGE_VIEW.store(stage_ptr, Ordering::SeqCst);
            ENLARGED_PREVIEW_SCROLL_VIEW.store(scroll_ptr, Ordering::SeqCst);
            ENLARGED_PREVIEW_DOC_VIEW.store(doc_ptr, Ordering::SeqCst);
            ENLARGED_QR_VISIBLE.store(true, Ordering::SeqCst);
            {
                let mut slot =
                    nami::lock_or_recover(ENLARGED_QR_WINDOW.get_or_init(|| Mutex::new(None)));
                *slot = Some(EnlargedQrWindowState {
                    window_ptr: win_ptr,
                    stage_view_ptr: stage_ptr,
                    scroll_view_ptr: scroll_ptr,
                    doc_view_ptr: doc_ptr,
                    image_view_ptr: view_ptr,
                    surface_ptr: new_surface_ptr,
                    visible: true,
                    closing_internally: false,
                    on_dismiss: on_dismiss.take(),
                });
            }
            (
                win_ptr as *mut AnyObject,
                stage_ptr as *mut AnyObject,
                scroll_ptr as *mut AnyObject,
                doc_ptr as *mut AnyObject,
                view_ptr as *mut AnyObject,
            )
        };

        let _: () = msg_send![window, setLevel: preview_level];
        let _: () = msg_send![window, setContentSize: card_size];
        let content: *mut AnyObject = msg_send![window, contentView];
        ENLARGED_PREVIEW_BACKDROP.store(
            match backdrop {
                crate::platform::EnlargedPreviewBackdrop::AdaptiveNeutral => 0,
                crate::platform::EnlargedPreviewBackdrop::Checkerboard => 1,
            },
            Ordering::SeqCst,
        );
        ENLARGED_DRAG_STATE.with(|slot| {
            *slot.borrow_mut() = None;
        });
        let _: () = msg_send![stage_view, setFrame: stage_frame];
        let _: () = msg_send![scroll_view, setMinMagnification: layout.min_magnification];
        let _: () = msg_send![scroll_view, setMaxMagnification: layout.max_magnification];
        let _: () = msg_send![scroll_view, setFrame: stage_bounds];
        let _: () = msg_send![doc_view, setFrame: doc_frame];
        apply_enlarged_preview_appearance(content, stage_view, backdrop, dark);

        let _: () = msg_send![image_view, setFrame: image_frame_in_doc];
        let image_layer: *mut AnyObject = msg_send![image_view, layer];
        if !image_layer.is_null() {
            let _: () = msg_send![image_layer, setContents: contents_ptr.cast::<AnyObject>()];
            let _: () = msg_send![image_layer, setContentsScale: screen_scale];
            let _: () = msg_send![image_layer, setContentsGravity: kCAGravityResizeAspect];
            let _: () = msg_send![image_layer, setMagnificationFilter: ns_string!("linear")];
            let _: () = msg_send![image_layer, setMinificationFilter: ns_string!("linear")];
            if backdrop == crate::platform::EnlargedPreviewBackdrop::AdaptiveNeutral {
                let _: () = msg_send![image_layer, setCornerRadius: 6.0_f64];
                let _: () = msg_send![image_layer, setMasksToBounds: true];
            } else {
                let _: () = msg_send![image_layer, setCornerRadius: 0.0_f64];
                let _: () = msg_send![image_layer, setMasksToBounds: false];
            }
        }
        if replaced_surface_ptr != 0 {
            flush_ca_transaction();
            purge_and_release_io_surface(replaced_surface_ptr);
        }
        let _: () = msg_send![scroll_view, setMagnification: layout.initial_magnification];
        let clip_view: *mut AnyObject = msg_send![scroll_view, contentView];
        if !clip_view.is_null() {
            let is_flipped: bool = msg_send![clip_view, isFlipped];
            let doc_bounds: NSRect = msg_send![doc_view, bounds];
            let vis: NSRect = msg_send![scroll_view, documentVisibleRect];
            let initial_origin =
                compute_initial_scroll_origin(doc_bounds.size, vis.size, is_flipped);
            let _: () = msg_send![clip_view, scrollToPoint: initial_origin];
            let _: () = msg_send![scroll_view, reflectScrolledClipView: clip_view];
        }
        sync_enlarged_zoom_state(window, scroll_view, doc_view);

        if let Some(pos) = origin {
            let _: () = msg_send![window, setFrameOrigin: pos];
        } else {
            let _: () = msg_send![window, center];
        }
        let _: () = msg_send![window, invalidateShadow];
        if !content.is_null() {
            let _: () = msg_send![window, invalidateCursorRectsForView: content];
        }

        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
        let _: () = msg_send![window, makeKeyAndOrderFront: std::ptr::null_mut::<AnyObject>()];
        install_enlarged_local_monitor(window as usize);
        let content: *mut AnyObject = msg_send![window, contentView];
        if !content.is_null() {
            let _: () = msg_send![window, invalidateCursorRectsForView: content];
        }
        Ok(())
    })
}

pub fn show_enlarged_image(
    image: &crate::platform::EnlargedImageData,
    options: crate::platform::EnlargedImageOptions,
    anchor_window: Option<&tauri::Window>,
    on_dismiss: impl Fn(bool) + Send + Sync + 'static,
) -> Result<(), String> {
    let anchor_frame = anchor_window
        .and_then(|win| win.ns_window().ok())
        .map(|ns| unsafe {
            let frame: NSRect = msg_send![ns.cast::<AnyObject>(), frame];
            frame
        });
    show_enlarged_window_inner(
        image,
        options.backdrop,
        anchor_window,
        move |visible, screen_scale| {
            let fallback_visible = NSRect::new(NSPoint::ZERO, NSSize::new(1440.0, 900.0));
            let effective_visible = visible.unwrap_or(fallback_visible);
            let (logical_w, logical_h) = if options.vector {
                (options.natural_width, options.natural_height)
            } else {
                logical_bitmap_dimensions(
                    options.natural_width,
                    options.natural_height,
                    screen_scale,
                )
            };
            let layout = compute_enlarged_image_layout(
                effective_visible,
                logical_w,
                logical_h,
                options.vector,
            );
            let origin = visible
                .map(|vis| compute_enlarged_preview_origin(anchor_frame, vis, layout.card_size));
            (layout, origin)
        },
        on_dismiss,
    )
}

unsafe fn destroy_enlarged_window(
    window: *mut NamiQrWindow,
    scroll_view: *mut AnyObject,
    doc_view: *mut AnyObject,
    image_view: *mut AnyObject,
    surface_ptr: usize,
) {
    clear_enlarged_preview_contents(window.cast(), doc_view, image_view);
    if !image_view.is_null() {
        let image_layer: *mut AnyObject = msg_send![image_view, layer];
        if !image_layer.is_null() {
            let _: () = msg_send![image_layer, removeFromSuperlayer];
        }
    }
    if !scroll_view.is_null() {
        let _: () = msg_send![scroll_view, setDocumentView: std::ptr::null_mut::<AnyObject>()];
    }
    let _: () = msg_send![window, setContentView: std::ptr::null_mut::<AnyObject>()];
    let _: () = msg_send![window, orderOut: std::ptr::null_mut::<AnyObject>()];
    let _: () = msg_send![window, close];
    drop(Retained::from_raw(window));
    flush_ca_transaction();
    purge_and_release_io_surface(surface_ptr);
}

pub fn close_enlarged_qr_if_hidden() {
    if !is_main_thread() {
        return;
    }
    let taken = ENLARGED_QR_WINDOW.get().and_then(|lock| {
        lock.lock().ok().and_then(|mut slot| {
            let hidden = slot.as_ref().is_some_and(|state| !state.visible);
            if !hidden {
                return None;
            }
            ENLARGED_PREVIEW_CHECKERBOARD.store(0, Ordering::SeqCst);
            ENLARGED_PREVIEW_STAGE_VIEW.store(0, Ordering::SeqCst);
            ENLARGED_PREVIEW_SCROLL_VIEW.store(0, Ordering::SeqCst);
            ENLARGED_PREVIEW_DOC_VIEW.store(0, Ordering::SeqCst);
            slot.take().map(|mut state| {
                state.closing_internally = true;
                state.visible = false;
                state.on_dismiss = None;
                ENLARGED_QR_VISIBLE.store(false, Ordering::SeqCst);
                (
                    state.window_ptr,
                    state.scroll_view_ptr,
                    state.doc_view_ptr,
                    state.image_view_ptr,
                    state.surface_ptr,
                )
            })
        })
    });
    if let Some((window_ptr, scroll_ptr, doc_ptr, image_ptr, surface_ptr)) = taken {
        clear_enlarged_interaction_state();
        objc2::rc::autoreleasepool(|_| unsafe {
            destroy_enlarged_window(
                window_ptr as *mut NamiQrWindow,
                scroll_ptr as *mut AnyObject,
                doc_ptr as *mut AnyObject,
                image_ptr as *mut AnyObject,
                surface_ptr,
            );
        });
        crate::platform::release_allocator_memory();
    }
}

pub fn close_enlarged_qr() {
    if !is_main_thread() {
        return;
    }
    clear_enlarged_interaction_state();
    ENLARGED_PREVIEW_CHECKERBOARD.store(0, Ordering::SeqCst);
    ENLARGED_PREVIEW_STAGE_VIEW.store(0, Ordering::SeqCst);
    ENLARGED_PREVIEW_SCROLL_VIEW.store(0, Ordering::SeqCst);
    ENLARGED_PREVIEW_DOC_VIEW.store(0, Ordering::SeqCst);
    let taken = ENLARGED_QR_WINDOW.get().and_then(|lock| {
        lock.lock().ok().and_then(|mut slot| {
            slot.take().map(|mut state| {
                state.closing_internally = true;
                state.visible = false;
                state.on_dismiss = None;
                ENLARGED_QR_VISIBLE.store(false, Ordering::SeqCst);
                (
                    state.window_ptr,
                    state.scroll_view_ptr,
                    state.doc_view_ptr,
                    state.image_view_ptr,
                    state.surface_ptr,
                )
            })
        })
    });
    if let Some((window_ptr, scroll_ptr, doc_ptr, image_ptr, surface_ptr)) = taken {
        objc2::rc::autoreleasepool(|_| unsafe {
            destroy_enlarged_window(
                window_ptr as *mut NamiQrWindow,
                scroll_ptr as *mut AnyObject,
                doc_ptr as *mut AnyObject,
                image_ptr as *mut AnyObject,
                surface_ptr,
            );
        });
        crate::platform::release_allocator_memory();
    }
}
