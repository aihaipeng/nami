use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::AnyObject,
    ClassType,
};
use objc2_foundation::{ns_string, NSArray, NSPoint, NSRect, NSSize};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

const MIN_SELECTION_POINTS: f64 = 4.0;
const OVERLAY_WINDOW_LEVEL: isize = 1000; // NSScreenSaverWindowLevel
const OVERLAY_COLLECTION_BEHAVIOR: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);

static ACTIVE_OVERLAY_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

struct OverlaySession {
    id: u64,
    windows: Vec<Retained<NamiScreenshotOverlayWindow>>,
    views: Vec<Retained<NamiScreenshotOverlayView>>,
    primary_screen_height: f64,
    dragging: bool,
    start_point: NSPoint,
    current_point: NSPoint,
    sender: Option<mpsc::SyncSender<Option<CaptureRect>>>,
}

thread_local! {
    static OVERLAY_SESSION: RefCell<Option<OverlaySession>> = const { RefCell::new(None) };
    static CROSSHAIR_CURSOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

fn normalized_screen_rect(a: NSPoint, b: NSPoint) -> NSRect {
    let min_x = a.x.min(b.x);
    let min_y = a.y.min(b.y);
    let width = (a.x - b.x).abs();
    let height = (a.y - b.y).abs();
    NSRect::new(NSPoint::new(min_x, min_y), NSSize::new(width, height))
}

pub(crate) fn appkit_rect_to_cg_rect(
    selection: NSRect,
    primary_screen_height: f64,
) -> Option<CaptureRect> {
    if !primary_screen_height.is_finite()
        || primary_screen_height <= 0.0
        || !selection.origin.x.is_finite()
        || !selection.origin.y.is_finite()
        || !selection.size.width.is_finite()
        || !selection.size.height.is_finite()
        || selection.size.width < MIN_SELECTION_POINTS
        || selection.size.height < MIN_SELECTION_POINTS
    {
        return None;
    }
    let x = selection.origin.x.round() as i32;
    let y = (primary_screen_height - (selection.origin.y + selection.size.height)).round() as i32;
    let width = selection.size.width.round() as i32;
    let height = selection.size.height.round() as i32;
    if width < MIN_SELECTION_POINTS as i32 || height < MIN_SELECTION_POINTS as i32 {
        return None;
    }
    Some(CaptureRect {
        x,
        y,
        width,
        height,
    })
}

/// Renders a crisp, minimal 28x28pt (@2x = 56x56px) crosshair cursor:
/// 1pt solid black core with a 0.5pt white halo for contrast on both light and dark surfaces.
unsafe fn build_crosshair_cursor() -> Option<Retained<AnyObject>> {
    const PX: usize = 56;
    const PT: f64 = 28.0;
    const ARM_MIN: usize = 7;
    const ARM_MAX: usize = 48;
    const CORE_A: usize = 27;
    const CORE_B: usize = 28;

    let alloc: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
    let bitmap: Option<Retained<AnyObject>> = msg_send![
        alloc,
        initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
        pixelsWide: PX as isize,
        pixelsHigh: PX as isize,
        bitsPerSample: 8isize,
        samplesPerPixel: 4isize,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: ns_string!("NSCalibratedRGBColorSpace"),
        bytesPerRow: (PX * 4) as isize,
        bitsPerPixel: 32isize
    ];
    let bitmap = bitmap?;
    let ptr: *mut u8 = msg_send![&*bitmap, bitmapData];
    if ptr.is_null() {
        return None;
    }
    let slice = std::slice::from_raw_parts_mut(ptr, PX * PX * 4);
    slice.fill(0);

    let put = |buf: &mut [u8], x: usize, y: usize, rgba: [u8; 4]| {
        if x < PX && y < PX {
            let idx = (y * PX + x) * 4;
            buf[idx..idx + 4].copy_from_slice(&rgba);
        }
    };

    let halo = [255u8, 255, 255, 230];
    let core = [0u8, 0, 0, 255];

    // White 0.5pt halo around both horizontal and vertical arms.
    for x in (ARM_MIN - 1)..=(ARM_MAX + 1) {
        for y in (CORE_A - 1)..=(CORE_B + 1) {
            put(slice, x, y, halo);
        }
    }
    for y in (ARM_MIN - 1)..=(ARM_MAX + 1) {
        for x in (CORE_A - 1)..=(CORE_B + 1) {
            put(slice, x, y, halo);
        }
    }

    // 1pt solid black core.
    for x in ARM_MIN..=ARM_MAX {
        put(slice, x, CORE_A, core);
        put(slice, x, CORE_B, core);
    }
    for y in ARM_MIN..=ARM_MAX {
        put(slice, CORE_A, y, core);
        put(slice, CORE_B, y, core);
    }

    let size = NSSize::new(PT, PT);
    let _: () = msg_send![&*bitmap, setSize: size];
    let img_alloc: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
    let img: Retained<AnyObject> = msg_send![img_alloc, initWithSize: size];
    let _: () = msg_send![&*img, addRepresentation: &*bitmap];
    let cursor_alloc: Allocated<AnyObject> = msg_send![class!(NSCursor), alloc];
    msg_send![cursor_alloc, initWithImage: &*img, hotSpot: NSPoint::new(PT / 2.0, PT / 2.0)]
}

unsafe fn crosshair_cursor() -> Option<Retained<AnyObject>> {
    CROSSHAIR_CURSOR.with(|cell| {
        if let Some(existing) = cell.borrow().as_ref() {
            return Some(existing.clone());
        }
        let built =
            build_crosshair_cursor().or_else(|| msg_send![class!(NSCursor), crosshairCursor]);
        if let Some(cursor) = &built {
            *cell.borrow_mut() = Some(cursor.clone());
        }
        built
    })
}

unsafe fn apply_crosshair_cursor() {
    if let Some(cursor) = crosshair_cursor() {
        let _: () = msg_send![&*cursor, set];
    }
}

fn current_selection_rect() -> Option<NSRect> {
    OVERLAY_SESSION.with(|slot| {
        let borrow = slot.borrow();
        let session = borrow.as_ref()?;
        session
            .dragging
            .then(|| normalized_screen_rect(session.start_point, session.current_point))
    })
}

fn invalidate_all_overlay_views() {
    OVERLAY_SESSION.with(|slot| {
        let borrow = slot.borrow();
        let Some(session) = borrow.as_ref() else {
            return;
        };
        unsafe {
            for view in &session.views {
                let _: () = msg_send![&**view, setNeedsDisplay: true];
            }
        }
    });
}

fn finish_overlay(result: Option<CaptureRect>) {
    let session = OVERLAY_SESSION.with(|slot| slot.borrow_mut().take());
    let Some(mut session) = session else {
        return;
    };
    let _ = ACTIVE_OVERLAY_ID.compare_exchange(session.id, 0, Ordering::SeqCst, Ordering::SeqCst);
    unsafe {
        for window in &session.windows {
            let _: () = msg_send![&**window, orderOut: std::ptr::null::<AnyObject>()];
            let _: () = msg_send![&**window, close];
        }
        let arrow: Option<Retained<AnyObject>> = msg_send![class!(NSCursor), arrowCursor];
        if let Some(arrow) = arrow {
            let _: () = msg_send![&*arrow, set];
        }
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if !app.is_null() {
            let _: () = msg_send![app, updateWindows];
        }
    }
    if let Some(sender) = session.sender.take() {
        let _ = sender.try_send(result);
    }
}

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSView)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = ()]
    struct NamiScreenshotOverlayView;

    impl NamiScreenshotOverlayView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: *mut AnyObject) -> bool {
            true
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            unsafe {
                let bounds: NSRect = msg_send![self, bounds];
                if let Some(cursor) = crosshair_cursor() {
                    let _: () = msg_send![self, addCursorRect: bounds, cursor: &*cursor];
                }
            }
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let Some(selection) = current_selection_rect() else {
                return;
            };
            if selection.size.width < 1.0 || selection.size.height < 1.0 {
                return;
            }
            unsafe {
                let window: *mut AnyObject = msg_send![self, window];
                if window.is_null() {
                    return;
                }
                let win_frame: NSRect = msg_send![window, frame];
                let local = NSRect::new(
                    NSPoint::new(
                        selection.origin.x - win_frame.origin.x,
                        selection.origin.y - win_frame.origin.y,
                    ),
                    selection.size,
                );
                let bounds: NSRect = msg_send![self, bounds];
                let intersects = local.origin.x < bounds.origin.x + bounds.size.width
                    && local.origin.x + local.size.width > bounds.origin.x
                    && local.origin.y < bounds.origin.y + bounds.size.height
                    && local.origin.y + local.size.height > bounds.origin.y;
                if !intersects {
                    return;
                }

                // Draw only crisp 1pt dual-tone border (no interior fill / no color tint).
                let outer = NSRect::new(
                    NSPoint::new(local.origin.x - 0.5, local.origin.y - 0.5),
                    NSSize::new(local.size.width + 1.0, local.size.height + 1.0),
                );
                let outer_color: Retained<AnyObject> = msg_send![
                    class!(NSColor),
                    colorWithCalibratedWhite: 1.0f64,
                    alpha: 0.88f64
                ];
                let _: () = msg_send![&*outer_color, setStroke];
                let outer_path: Retained<AnyObject> =
                    msg_send![class!(NSBezierPath), bezierPathWithRect: outer];
                let _: () = msg_send![&*outer_path, setLineWidth: 1.0f64];
                let _: () = msg_send![&*outer_path, stroke];

                let inner = NSRect::new(
                    NSPoint::new(local.origin.x + 0.5, local.origin.y + 0.5),
                    NSSize::new(
                        (local.size.width - 1.0).max(0.0),
                        (local.size.height - 1.0).max(0.0),
                    ),
                );
                if inner.size.width > 0.0 && inner.size.height > 0.0 {
                    let inner_color: Retained<AnyObject> = msg_send![
                        class!(NSColor),
                        colorWithCalibratedWhite: 0.0f64,
                        alpha: 0.78f64
                    ];
                    let _: () = msg_send![&*inner_color, setStroke];
                    let inner_path: Retained<AnyObject> =
                        msg_send![class!(NSBezierPath), bezierPathWithRect: inner];
                    let _: () = msg_send![&*inner_path, setLineWidth: 1.0f64];
                    let _: () = msg_send![&*inner_path, stroke];
                }
            }
        }
    }
);

objc2::define_class!(
    #[unsafe(super = objc2_app_kit::NSWindow)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = ()]
    struct NamiScreenshotOverlayWindow;

    impl NamiScreenshotOverlayWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            true
        }

        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: *mut AnyObject) {
            if event.is_null() {
                return;
            }
            unsafe {
                let event_type: usize = msg_send![event, type];
                match event_type {
                    // NSEventTypeLeftMouseDown
                    1 => {
                        let point: NSPoint = msg_send![class!(NSEvent), mouseLocation];
                        OVERLAY_SESSION.with(|slot| {
                            if let Some(session) = slot.borrow_mut().as_mut() {
                                session.dragging = true;
                                session.start_point = point;
                                session.current_point = point;
                            }
                        });
                        apply_crosshair_cursor();
                        invalidate_all_overlay_views();
                        return;
                    }
                    // NSEventTypeLeftMouseUp
                    2 => {
                        let point: NSPoint = msg_send![class!(NSEvent), mouseLocation];
                        let captured = OVERLAY_SESSION.with(|slot| {
                            let mut borrow = slot.borrow_mut();
                            let session = borrow.as_mut()?;
                            if !session.dragging {
                                return None;
                            }
                            session.current_point = point;
                            let selection =
                                normalized_screen_rect(session.start_point, session.current_point);
                            Some(appkit_rect_to_cg_rect(
                                selection,
                                session.primary_screen_height,
                            ))
                        });
                        if let Some(rect) = captured {
                            finish_overlay(rect);
                        }
                        return;
                    }
                    // NSEventTypeRightMouseDown
                    3 => {
                        finish_overlay(None);
                        return;
                    }
                    // NSEventTypeMouseMoved
                    5 => {
                        apply_crosshair_cursor();
                        return;
                    }
                    // NSEventTypeLeftMouseDragged
                    6 => {
                        let point: NSPoint = msg_send![class!(NSEvent), mouseLocation];
                        let mut changed = false;
                        OVERLAY_SESSION.with(|slot| {
                            if let Some(session) = slot.borrow_mut().as_mut() {
                                if session.dragging {
                                    session.current_point = point;
                                    changed = true;
                                }
                            }
                        });
                        apply_crosshair_cursor();
                        if changed {
                            invalidate_all_overlay_views();
                        }
                        return;
                    }
                    // NSEventTypeKeyDown
                    10 => {
                        let key_code: u16 = msg_send![event, keyCode];
                        if key_code == 53 {
                            finish_overlay(None);
                        }
                        return;
                    }
                    _ => {}
                }
                let _: () = msg_send![super(self), sendEvent: event];
            }
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: *mut AnyObject) {
            finish_overlay(None);
        }
    }
);

fn start_overlay_on_main(id: u64, sender: mpsc::SyncSender<Option<CaptureRect>>) {
    if ACTIVE_OVERLAY_ID.load(Ordering::SeqCst) != id {
        let _ = sender.try_send(None);
        return;
    }
    finish_overlay(None);
    let Some(mtm) = objc2_foundation::MainThreadMarker::new() else {
        let _ = sender.try_send(None);
        return;
    };

    unsafe {
        let screens: Option<Retained<NSArray<AnyObject>>> = msg_send![class!(NSScreen), screens];
        let Some(screens) = screens else {
            let _ = sender.try_send(None);
            return;
        };
        if screens.count() == 0 {
            let _ = sender.try_send(None);
            return;
        }
        let first_screen = screens.objectAtIndex(0);
        let first_frame: NSRect = msg_send![&*first_screen, frame];
        let primary_screen_height = first_frame.size.height;
        if primary_screen_height <= 0.0 {
            let _ = sender.try_send(None);
            return;
        }

        // Near-zero alpha (0.001) is visually invisible yet guarantees WindowServer hit-testing
        // and cursor rects intercept all clicks/drags across every display without pass-through.
        let hit_test_clear: Retained<AnyObject> = msg_send![
            class!(NSColor),
            colorWithCalibratedWhite: 0.0f64,
            alpha: 0.001f64
        ];
        let mouse: NSPoint = msg_send![class!(NSEvent), mouseLocation];
        let mut windows = Vec::with_capacity(screens.count());
        let mut views = Vec::with_capacity(screens.count());
        let mut key_index = 0usize;

        for idx in 0..screens.count() {
            let screen = screens.objectAtIndex(idx);
            let frame: NSRect = msg_send![&*screen, frame];
            if mouse.x >= frame.origin.x
                && mouse.x <= frame.origin.x + frame.size.width
                && mouse.y >= frame.origin.y
                && mouse.y <= frame.origin.y + frame.size.height
            {
                key_index = idx;
            }

            let win_alloc: Allocated<NamiScreenshotOverlayWindow> =
                msg_send![NamiScreenshotOverlayWindow::class(), alloc];
            let win: Retained<NamiScreenshotOverlayWindow> = msg_send![
                win_alloc,
                initWithContentRect: frame,
                styleMask: 0usize,
                backing: 2usize,
                defer: false
            ];
            let _: () = msg_send![&*win, setReleasedWhenClosed: false];
            let _: () = msg_send![&*win, setOpaque: false];
            let _: () = msg_send![&*win, setBackgroundColor: &*hit_test_clear];
            let _: () = msg_send![&*win, setHasShadow: false];
            let _: () = msg_send![&*win, setIgnoresMouseEvents: false];
            let _: () = msg_send![&*win, setAcceptsMouseMovedEvents: true];
            let _: () = msg_send![&*win, setLevel: OVERLAY_WINDOW_LEVEL];
            let _: () = msg_send![&*win, setCollectionBehavior: OVERLAY_COLLECTION_BEHAVIOR];
            let _: () = msg_send![&*win, setFrame: frame, display: false];

            let view_bounds = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);
            let view_alloc = mtm.alloc::<NamiScreenshotOverlayView>().set_ivars(());
            let view: Retained<NamiScreenshotOverlayView> =
                msg_send![super(view_alloc), initWithFrame: view_bounds];
            let _: () = msg_send![&*win, setContentView: &*view];
            let _: () = msg_send![&*win, invalidateCursorRectsForView: &*view];

            windows.push(win);
            views.push(view);
        }

        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if !app.is_null() {
            let _: () = msg_send![app, activateIgnoringOtherApps: true];
        }
        for (idx, win) in windows.iter().enumerate() {
            if idx == key_index {
                let _: () = msg_send![&**win, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
            } else {
                let _: () = msg_send![&**win, orderFrontRegardless];
            }
        }
        apply_crosshair_cursor();

        OVERLAY_SESSION.with(|slot| {
            *slot.borrow_mut() = Some(OverlaySession {
                id,
                windows,
                views,
                primary_screen_height,
                dragging: false,
                start_point: NSPoint::new(0.0, 0.0),
                current_point: NSPoint::new(0.0, 0.0),
                sender: Some(sender),
            });
        });
    }
}

pub fn select_screen_rect() -> Option<CaptureRect> {
    let id = ACTIVE_OVERLAY_ID.fetch_add(1, Ordering::SeqCst) + 1;
    let (tx, rx) = mpsc::sync_channel(1);
    super::defer_on_main(move || start_overlay_on_main(id, tx));
    rx.recv().ok().flatten()
}

pub fn cancel_active_selection() {
    ACTIVE_OVERLAY_ID.store(0, Ordering::SeqCst);
    super::defer_on_main(|| finish_overlay(None));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_appkit_rect_to_cg_coordinates_across_primary_and_secondary_displays() {
        // Primary display 1440x900: selection near top-left in AppKit (y=700..850) -> CG y=50..200.
        let primary = appkit_rect_to_cg_rect(
            NSRect::new(NSPoint::new(100.0, 700.0), NSSize::new(300.0, 150.0)),
            900.0,
        );
        assert_eq!(
            primary,
            Some(CaptureRect {
                x: 100,
                y: 50,
                width: 300,
                height: 150
            })
        );

        // Secondary display positioned to the left (negative x) and above primary (y > 900 -> negative CG y).
        let secondary = appkit_rect_to_cg_rect(
            NSRect::new(NSPoint::new(-500.0, 1000.0), NSSize::new(240.0, 120.0)),
            900.0,
        );
        assert_eq!(
            secondary,
            Some(CaptureRect {
                x: -500,
                y: -220,
                width: 240,
                height: 120
            })
        );
    }

    #[test]
    fn rejects_tiny_or_invalid_selections() {
        assert_eq!(
            appkit_rect_to_cg_rect(
                NSRect::new(NSPoint::new(10.0, 10.0), NSSize::new(3.0, 50.0)),
                900.0
            ),
            None
        );
        assert_eq!(
            appkit_rect_to_cg_rect(
                NSRect::new(NSPoint::new(10.0, 10.0), NSSize::new(50.0, 2.0)),
                900.0
            ),
            None
        );
        assert_eq!(
            appkit_rect_to_cg_rect(
                NSRect::new(NSPoint::new(10.0, 10.0), NSSize::new(50.0, 50.0)),
                0.0
            ),
            None
        );
    }

    #[test]
    fn overlay_classes_register_cleanly() {
        let win_cls = <NamiScreenshotOverlayWindow as objc2::ClassType>::class();
        assert!(win_cls
            .name()
            .to_string_lossy()
            .contains("NamiScreenshotOverlayWindow"));
        let view_cls = <NamiScreenshotOverlayView as objc2::ClassType>::class();
        assert!(view_cls
            .name()
            .to_string_lossy()
            .contains("NamiScreenshotOverlayView"));
    }
}
