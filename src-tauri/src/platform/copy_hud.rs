use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    time::Duration,
};

use objc2::{
    class, msg_send,
    rc::{autoreleasepool, Allocated, Retained},
    runtime::{AnyClass, AnyObject},
    MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::NSPanel;
use objc2_foundation::{ns_string, NSPoint, NSRect, NSSize, NSString};

use super::{compute_copy_hud_origin, is_main_thread, CopyHudRect};

#[link(name = "AppKit", kind = "framework")]
extern "C" {
    static NSFontWeightMedium: f64;
    static NSAccessibilityAnnouncementRequestedNotification: *const AnyObject;
    static NSAccessibilityAnnouncementKey: *const AnyObject;
    static NSAccessibilityPriorityKey: *const AnyObject;
    fn NSAccessibilityPostNotificationWithUserInfo(
        element: *mut AnyObject,
        notification: *const AnyObject,
        user_info: *const AnyObject,
    );
}

const HUD_HEIGHT: f64 = 46.0;
const HUD_MIN_WIDTH: f64 = 148.0;
const HUD_ICON_SIZE: f64 = 20.0;
const HUD_PAD_LEFT: f64 = 16.0;
const HUD_PAD_RIGHT: f64 = 20.0;
const HUD_ICON_GAP: f64 = 10.0;
const HUD_FONT_SIZE: f64 = 15.0;
const HUD_FADE_IN_SECS: f64 = 0.16;
const HUD_HOLD_MS: u64 = 1350;
const HUD_FADE_OUT_SECS: f64 = 0.24;
const HUD_FADE_OUT_ORDER_OUT_MS: u64 = 260;
const HUD_SLIDE_OFFSET: f64 = 6.0;

// NSWindowStyleMaskNonactivatingPanel (borderless + non-activating)
const HUD_STYLE_MASK: usize = 1 << 7;
// kCGStatusWindowLevel
const HUD_WINDOW_LEVEL: isize = 25;
// CanJoinAllSpaces (1 << 0) | Transient (1 << 3) | IgnoresCycle (1 << 6) | FullScreenAuxiliary (1 << 8)
const HUD_COLLECTION_BEHAVIOR: usize = (1 << 0) | (1 << 3) | (1 << 6) | (1 << 8);

objc2::define_class!(
    #[unsafe(super = NSPanel)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = ()]
    struct NamiCopyHudPanel;

    impl NamiCopyHudPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            false
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            false
        }
    }
);

struct CopyHudWindowState {
    panel_ptr: usize,
    backdrop_ptr: usize,
    inner_ptr: usize,
    icon_view_ptr: usize,
    label_view_ptr: usize,
    uses_glass: bool,
    last_label: &'static str,
    announced: bool,
}

unsafe fn post_copy_hud_announcement(label: &str) -> bool {
    let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
    if app.is_null() {
        return false;
    }
    let notification = NSAccessibilityAnnouncementRequestedNotification;
    let announcement_key = NSAccessibilityAnnouncementKey;
    let priority_key = NSAccessibilityPriorityKey;
    if notification.is_null() || announcement_key.is_null() || priority_key.is_null() {
        return false;
    }
    let message = NSString::from_str(label);
    // NSAccessibilityPriorityHigh = 90
    let priority: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithInteger: 90isize];
    let dict: Retained<AnyObject> =
        msg_send![class!(NSMutableDictionary), dictionaryWithCapacity: 2usize];
    let _: () = msg_send![&*dict, setObject: &*message, forKey: announcement_key];
    let _: () = msg_send![&*dict, setObject: &*priority, forKey: priority_key];
    NSAccessibilityPostNotificationWithUserInfo(app, notification, &*dict as *const AnyObject);
    true
}

static COPY_HUD_WINDOW: OnceLock<Mutex<Option<CopyHudWindowState>>> = OnceLock::new();
static COPY_HUD_GENERATION: AtomicU64 = AtomicU64::new(0);

unsafe fn is_dark_appearance(view: *mut AnyObject) -> bool {
    let appearance: *mut AnyObject = if !view.is_null() {
        msg_send![view, effectiveAppearance]
    } else {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            std::ptr::null_mut()
        } else {
            msg_send![app, effectiveAppearance]
        }
    };
    if appearance.is_null() {
        return false;
    }
    let aqua = NSString::from_str("NSAppearanceNameAqua");
    let dark = NSString::from_str("NSAppearanceNameDarkAqua");
    let names = objc2_foundation::NSArray::from_retained_slice(&[aqua, dark]);
    let best: Option<Retained<NSString>> =
        msg_send![appearance, bestMatchFromAppearancesWithNames: &*names];
    best.is_some_and(|name| name.to_string().contains("Dark"))
}

unsafe fn reduce_motion_enabled() -> bool {
    let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
    if workspace.is_null() {
        return false;
    }
    msg_send![workspace, accessibilityDisplayShouldReduceMotion]
}

unsafe fn reduce_transparency_enabled() -> bool {
    let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
    if workspace.is_null() {
        return false;
    }
    msg_send![workspace, accessibilityDisplayShouldReduceTransparency]
}

unsafe fn fallback_screen_visible_frame() -> CopyHudRect {
    let mut screen: *mut AnyObject = msg_send![class!(NSScreen), mainScreen];
    if screen.is_null() {
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        if !screens.is_null() {
            let count: usize = msg_send![screens, count];
            if count > 0 {
                screen = msg_send![screens, objectAtIndex: 0usize];
            }
        }
    }
    if screen.is_null() {
        return CopyHudRect {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
    }
    let rect: NSRect = msg_send![screen, visibleFrame];
    CopyHudRect {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    }
}

pub fn window_screen_visible_frame(window: &tauri::Window) -> Option<CopyHudRect> {
    if !is_main_thread() {
        return None;
    }
    let ns_window = window.ns_window().ok()?;
    unsafe {
        let screen: *mut AnyObject = msg_send![ns_window.cast::<AnyObject>(), screen];
        if screen.is_null() {
            return None;
        }
        let rect: NSRect = msg_send![screen, visibleFrame];
        Some(CopyHudRect {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        })
    }
}

unsafe fn hud_nami_image() -> Option<Retained<AnyObject>> {
    let bytes: &[u8] = include_bytes!("../../icons/tray-icon.png");
    let data: *mut AnyObject = msg_send![
        class!(NSData),
        dataWithBytes: bytes.as_ptr().cast::<c_void>(),
        length: bytes.len()
    ];
    if data.is_null() {
        return None;
    }
    let alloc: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
    let image: Option<Retained<AnyObject>> = msg_send![alloc, initWithData: data];
    let image = image?;
    let _: () = msg_send![&*image, setSize: NSSize::new(HUD_ICON_SIZE, HUD_ICON_SIZE)];
    let _: () = msg_send![&*image, setTemplate: true];
    Some(image)
}

unsafe fn apply_fallback_surface_appearance(backdrop: *mut AnyObject, uses_glass: bool) {
    if uses_glass || backdrop.is_null() {
        return;
    }
    let dark = is_dark_appearance(backdrop);
    let reduced = reduce_transparency_enabled();
    let layer: *mut AnyObject = msg_send![backdrop, layer];
    if layer.is_null() {
        return;
    }
    let border_color: Retained<AnyObject> = if dark {
        msg_send![
            class!(NSColor),
            colorWithSRGBRed: 248.0 / 255.0,
            green: 247.0 / 255.0,
            blue: 244.0 / 255.0,
            alpha: if reduced { 0.16_f64 } else { 0.14_f64 }
        ]
    } else {
        msg_send![
            class!(NSColor),
            colorWithSRGBRed: 31.0 / 255.0,
            green: 30.0 / 255.0,
            blue: 28.0 / 255.0,
            alpha: if reduced { 0.12_f64 } else { 0.10_f64 }
        ]
    };
    let cg_border: *const c_void = msg_send![&*border_color, CGColor];
    let _: () = msg_send![layer, setBorderColor: cg_border];
    let _: () = msg_send![layer, setBorderWidth: 0.5_f64];
    if reduced {
        let _: () = msg_send![backdrop, setState: 2isize]; // NSVisualEffectStateInactive
        let bg: Retained<AnyObject> = if dark {
            msg_send![
                class!(NSColor),
                colorWithSRGBRed: 37.0 / 255.0,
                green: 36.0 / 255.0,
                blue: 34.0 / 255.0,
                alpha: 0.98_f64
            ]
        } else {
            msg_send![
                class!(NSColor),
                colorWithSRGBRed: 243.0 / 255.0,
                green: 241.0 / 255.0,
                blue: 236.0 / 255.0,
                alpha: 0.98_f64
            ]
        };
        let cg_bg: *const c_void = msg_send![&*bg, CGColor];
        let _: () = msg_send![layer, setBackgroundColor: cg_bg];
    } else {
        let _: () = msg_send![backdrop, setState: 1isize]; // NSVisualEffectStateActive
        let _: () = msg_send![layer, setBackgroundColor: std::ptr::null::<c_void>()];
    }
}

unsafe fn ensure_hud_window(mtm: MainThreadMarker) -> Result<usize, String> {
    let lock = COPY_HUD_WINDOW.get_or_init(|| Mutex::new(None));
    if let Some(existing) = lock.lock().unwrap().as_ref() {
        return Ok(existing.panel_ptr);
    }

    let initial_rect = NSRect::new(NSPoint::ZERO, NSSize::new(220.0, HUD_HEIGHT));
    let panel: Retained<NamiCopyHudPanel> = msg_send![
        NamiCopyHudPanel::alloc(mtm),
        initWithContentRect: initial_rect,
        styleMask: HUD_STYLE_MASK,
        backing: 2usize, // NSBackingStoreBuffered
        defer: false
    ];
    let panel_obj: *mut AnyObject = Retained::into_raw(panel).cast();
    let clear: *mut AnyObject = msg_send![class!(NSColor), clearColor];
    let _: () = msg_send![panel_obj, setOpaque: false];
    let _: () = msg_send![panel_obj, setBackgroundColor: clear];
    let _: () = msg_send![panel_obj, setHasShadow: true];
    let _: () = msg_send![panel_obj, setIgnoresMouseEvents: true];
    let _: () = msg_send![panel_obj, setHidesOnDeactivate: false];
    let _: () = msg_send![panel_obj, setCanHide: false];
    let _: () = msg_send![panel_obj, setFloatingPanel: true];
    let _: () = msg_send![panel_obj, setBecomesKeyOnlyIfNeeded: true];
    let _: () = msg_send![panel_obj, setReleasedWhenClosed: false];
    let _: () = msg_send![panel_obj, setLevel: HUD_WINDOW_LEVEL];
    let _: () = msg_send![panel_obj, setCollectionBehavior: HUD_COLLECTION_BEHAVIOR];

    let inner_alloc: Allocated<AnyObject> = msg_send![class!(NSView), alloc];
    let inner_view: Retained<AnyObject> = msg_send![inner_alloc, initWithFrame: initial_rect];
    let _: () = msg_send![&*inner_view, setAutoresizesSubviews: false];
    let _: () = msg_send![&*inner_view, setAutoresizingMask: 18usize];

    let icon_frame = NSRect::new(
        NSPoint::new(HUD_PAD_LEFT, (HUD_HEIGHT - HUD_ICON_SIZE) * 0.5),
        NSSize::new(HUD_ICON_SIZE, HUD_ICON_SIZE),
    );
    let icon_alloc: Allocated<AnyObject> = msg_send![class!(NSImageView), alloc];
    let icon_view: Retained<AnyObject> = msg_send![icon_alloc, initWithFrame: icon_frame];
    let _: () = msg_send![&*icon_view, setImageScaling: 3usize]; // NSImageScaleProportionallyUpOrDown
    let _: () = msg_send![&*inner_view, addSubview: &*icon_view];

    let label_alloc: Allocated<AnyObject> = msg_send![class!(NSTextField), alloc];
    let label_view: Retained<AnyObject> = msg_send![label_alloc, initWithFrame: NSRect::ZERO];
    let _: () = msg_send![&*label_view, setBezeled: false];
    let _: () = msg_send![&*label_view, setDrawsBackground: false];
    let _: () = msg_send![&*label_view, setEditable: false];
    let _: () = msg_send![&*label_view, setSelectable: false];
    let _: () = msg_send![&*label_view, setLineBreakMode: 4usize]; // NSLineBreakByTruncatingTail
    let _: () = msg_send![&*label_view, setMaximumNumberOfLines: 1isize];
    let font: *mut AnyObject = msg_send![
        class!(NSFont),
        systemFontOfSize: HUD_FONT_SIZE,
        weight: NSFontWeightMedium
    ];
    let label_color: *mut AnyObject = msg_send![class!(NSColor), labelColor];
    let _: () = msg_send![&*label_view, setFont: font];
    let _: () = msg_send![&*label_view, setTextColor: label_color];
    let _: () = msg_send![&*inner_view, addSubview: &*label_view];

    let (backdrop_obj, uses_glass): (Retained<AnyObject>, bool) =
        if let Some(glass_cls) = AnyClass::get(c"NSGlassEffectView") {
            let alloc: Allocated<AnyObject> = msg_send![glass_cls, alloc];
            let glass: Retained<AnyObject> = msg_send![alloc, initWithFrame: initial_rect];
            let _: () = msg_send![&*glass, setStyle: 0isize]; // NSGlassEffectViewStyleRegular
            let _: () = msg_send![&*glass, setCornerRadius: HUD_HEIGHT * 0.5];
            let _: () = msg_send![&*glass, setContentView: &*inner_view];
            (glass, true)
        } else {
            let alloc: Allocated<AnyObject> = msg_send![class!(NSVisualEffectView), alloc];
            let effect: Retained<AnyObject> = msg_send![alloc, initWithFrame: initial_rect];
            let _: () = msg_send![&*effect, setMaterial: 13isize]; // NSVisualEffectMaterialHUDWindow
            let _: () = msg_send![&*effect, setBlendingMode: 0isize]; // BehindWindow
            let _: () = msg_send![&*effect, setState: 1isize]; // Active
            let _: () = msg_send![&*effect, setWantsLayer: true];
            let layer: *mut AnyObject = msg_send![&*effect, layer];
            if !layer.is_null() {
                let _: () = msg_send![layer, setCornerRadius: HUD_HEIGHT * 0.5];
                let _: () = msg_send![layer, setMasksToBounds: true];
            }
            let _: () = msg_send![&*effect, addSubview: &*inner_view];
            (effect, false)
        };

    let _: () = msg_send![&*backdrop_obj, setAutoresizingMask: 18usize];
    let _: () = msg_send![panel_obj, setContentView: &*backdrop_obj];
    let backdrop_ptr = (&*backdrop_obj as *const AnyObject) as usize;
    let inner_ptr = (&*inner_view as *const AnyObject) as usize;
    let icon_view_ptr = (&*icon_view as *const AnyObject) as usize;
    let label_view_ptr = (&*label_view as *const AnyObject) as usize;

    let mut slot = lock.lock().unwrap();
    *slot = Some(CopyHudWindowState {
        panel_ptr: panel_obj as usize,
        backdrop_ptr,
        inner_ptr,
        icon_view_ptr,
        label_view_ptr,
        uses_glass,
        last_label: "",
        announced: false,
    });
    Ok(panel_obj as usize)
}

fn present_copy_hud_on_main(
    app: &tauri::AppHandle,
    label: &'static str,
    screen_frame: Option<CopyHudRect>,
) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let generation = COPY_HUD_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let reduce_motion = autoreleasepool(|_| unsafe {
        if ensure_hud_window(mtm).is_err() {
            return false;
        }
        let Some(lock) = COPY_HUD_WINDOW.get() else {
            return false;
        };
        let (panel_ptr, backdrop_ptr, inner_ptr, icon_view_ptr, label_view_ptr, uses_glass) = {
            let mut guard = lock.lock().unwrap();
            let Some(state) = guard.as_mut() else {
                return false;
            };
            state.last_label = label;
            state.announced = false;
            (
                state.panel_ptr,
                state.backdrop_ptr,
                state.inner_ptr,
                state.icon_view_ptr,
                state.label_view_ptr,
                state.uses_glass,
            )
        };

        let panel = panel_ptr as *mut AnyObject;
        let backdrop = backdrop_ptr as *mut AnyObject;
        let inner = inner_ptr as *mut AnyObject;
        let icon_view = icon_view_ptr as *mut AnyObject;
        let label_view = label_view_ptr as *mut AnyObject;

        let visible = screen_frame.unwrap_or_else(|| fallback_screen_visible_frame());
        let text = NSString::from_str(label);
        let _: () = msg_send![label_view, setStringValue: &*text];
        let fitting: NSSize = msg_send![label_view, fittingSize];
        let max_hud_width = (visible.width - 32.0).max(HUD_MIN_WIDTH);
        let max_text_width =
            (max_hud_width - HUD_PAD_LEFT - HUD_ICON_SIZE - HUD_ICON_GAP - HUD_PAD_RIGHT).max(40.0);
        let text_width = fitting.width.ceil().min(max_text_width);
        let text_height = fitting.height.ceil().min(HUD_HEIGHT - 8.0);
        let hud_width = (HUD_PAD_LEFT + HUD_ICON_SIZE + HUD_ICON_GAP + text_width + HUD_PAD_RIGHT)
            .max(HUD_MIN_WIDTH)
            .min(max_hud_width);

        let content_bounds = NSRect::new(NSPoint::ZERO, NSSize::new(hud_width, HUD_HEIGHT));
        let _: () = msg_send![backdrop, setFrame: content_bounds];
        if uses_glass {
            let _: () = msg_send![backdrop, setCornerRadius: HUD_HEIGHT * 0.5];
        } else {
            let layer: *mut AnyObject = msg_send![backdrop, layer];
            if !layer.is_null() {
                let _: () = msg_send![layer, setCornerRadius: HUD_HEIGHT * 0.5];
            }
        }
        let _: () = msg_send![inner, setFrame: content_bounds];
        let _: () = msg_send![
            icon_view,
            setFrame: NSRect::new(
                NSPoint::new(HUD_PAD_LEFT, ((HUD_HEIGHT - HUD_ICON_SIZE) * 0.5).round()),
                NSSize::new(HUD_ICON_SIZE, HUD_ICON_SIZE)
            )
        ];
        let _: () = msg_send![
            label_view,
            setFrame: NSRect::new(
                NSPoint::new(
                    HUD_PAD_LEFT + HUD_ICON_SIZE + HUD_ICON_GAP,
                    ((HUD_HEIGHT - text_height) * 0.5).floor()
                ),
                NSSize::new(text_width, text_height)
            )
        ];

        if let Some(image) = hud_nami_image() {
            let _: () = msg_send![icon_view, setImage: &*image];
            let tint: *mut AnyObject = msg_send![class!(NSColor), labelColor];
            let _: () = msg_send![icon_view, setContentTintColor: tint];
        }

        apply_fallback_surface_appearance(backdrop, uses_glass);

        let (target_x, target_y) = compute_copy_hud_origin(visible, hud_width, HUD_HEIGHT);
        let target_frame = NSRect::new(
            NSPoint::new(target_x, target_y),
            NSSize::new(hud_width, HUD_HEIGHT),
        );
        let reduced = reduce_motion_enabled();
        if reduced {
            let _: () = msg_send![panel, setFrame: target_frame, display: true];
            let _: () = msg_send![panel, setAlphaValue: 1.0_f64];
            let _: () = msg_send![panel, invalidateShadow];
            let _: () = msg_send![panel, orderFrontRegardless];
        } else {
            let start_frame = NSRect::new(
                NSPoint::new(target_x, target_y - HUD_SLIDE_OFFSET),
                NSSize::new(hud_width, HUD_HEIGHT),
            );
            let _: () = msg_send![panel, setFrame: start_frame, display: true];
            let _: () = msg_send![panel, setAlphaValue: 0.0_f64];
            let _: () = msg_send![panel, invalidateShadow];
            let _: () = msg_send![panel, orderFrontRegardless];
            let _: () = msg_send![class!(NSAnimationContext), beginGrouping];
            let ctx: *mut AnyObject = msg_send![class!(NSAnimationContext), currentContext];
            if !ctx.is_null() {
                let _: () = msg_send![ctx, setDuration: HUD_FADE_IN_SECS];
                if let Some(timing_cls) = AnyClass::get(c"CAMediaTimingFunction") {
                    let timing: *mut AnyObject = msg_send![
                        timing_cls,
                        functionWithName: ns_string!("easeOut")
                    ];
                    if !timing.is_null() {
                        let _: () = msg_send![ctx, setTimingFunction: timing];
                    }
                }
            }
            let animator: *mut AnyObject = msg_send![panel, animator];
            if !animator.is_null() {
                let _: () = msg_send![animator, setAlphaValue: 1.0_f64];
                let _: () = msg_send![animator, setFrame: target_frame, display: true];
            } else {
                let _: () = msg_send![panel, setAlphaValue: 1.0_f64];
                let _: () = msg_send![panel, setFrame: target_frame, display: true];
            }
            let _: () = msg_send![class!(NSAnimationContext), endGrouping];
        }
        let announced = post_copy_hud_announcement(label);
        if let Some(state) = lock.lock().unwrap().as_mut() {
            state.announced = announced;
        }
        reduced
    });

    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(HUD_HOLD_MS)).await;
        if COPY_HUD_GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        let fade_app = app_handle.clone();
        let _ = app_handle.run_on_main_thread(move || {
            if COPY_HUD_GENERATION.load(Ordering::SeqCst) != generation {
                return;
            }
            let Some(lock) = COPY_HUD_WINDOW.get() else {
                return;
            };
            let Some(panel_ptr) = lock.lock().unwrap().as_ref().map(|state| state.panel_ptr) else {
                return;
            };
            let panel = panel_ptr as *mut AnyObject;
            autoreleasepool(|_| unsafe {
                if reduce_motion || reduce_motion_enabled() {
                    let _: () = msg_send![panel, orderOut: std::ptr::null_mut::<AnyObject>()];
                    return;
                }
                let _: () = msg_send![class!(NSAnimationContext), beginGrouping];
                let ctx: *mut AnyObject = msg_send![class!(NSAnimationContext), currentContext];
                if !ctx.is_null() {
                    let _: () = msg_send![ctx, setDuration: HUD_FADE_OUT_SECS];
                    if let Some(timing_cls) = AnyClass::get(c"CAMediaTimingFunction") {
                        let timing: *mut AnyObject = msg_send![
                            timing_cls,
                            functionWithName: ns_string!("easeIn")
                        ];
                        if !timing.is_null() {
                            let _: () = msg_send![ctx, setTimingFunction: timing];
                        }
                    }
                }
                let animator: *mut AnyObject = msg_send![panel, animator];
                if !animator.is_null() {
                    let _: () = msg_send![animator, setAlphaValue: 0.0_f64];
                } else {
                    let _: () = msg_send![panel, setAlphaValue: 0.0_f64];
                }
                let _: () = msg_send![class!(NSAnimationContext), endGrouping];
            });
            if !reduce_motion {
                let order_out_app = fade_app.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(HUD_FADE_OUT_ORDER_OUT_MS)).await;
                    if COPY_HUD_GENERATION.load(Ordering::SeqCst) != generation {
                        return;
                    }
                    let _ = order_out_app.run_on_main_thread(move || {
                        if COPY_HUD_GENERATION.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        if let Some(panel_ptr) = COPY_HUD_WINDOW
                            .get()
                            .and_then(|lock| lock.lock().unwrap().as_ref().map(|s| s.panel_ptr))
                        {
                            unsafe {
                                let panel = panel_ptr as *mut AnyObject;
                                let _: () =
                                    msg_send![panel, orderOut: std::ptr::null_mut::<AnyObject>()];
                            }
                        }
                    });
                });
            }
        });
    });
}

pub fn show_copy_hud(
    app: &tauri::AppHandle,
    label: &'static str,
    screen_frame: Option<CopyHudRect>,
) {
    if is_main_thread() {
        present_copy_hud_on_main(app, label, screen_frame);
    } else {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            present_copy_hud_on_main(&handle, label, screen_frame);
        });
    }
}

#[cfg(feature = "ui-tests")]
pub fn test_copy_hud_snapshot() -> Option<serde_json::Value> {
    if !is_main_thread() {
        return None;
    }
    let (panel_ptr, uses_glass, label, announced) = {
        let lock = COPY_HUD_WINDOW.get()?;
        let guard = lock.lock().unwrap();
        let state = guard.as_ref()?;
        (
            state.panel_ptr,
            state.uses_glass,
            state.last_label,
            state.announced,
        )
    };
    unsafe {
        let panel = panel_ptr as *mut AnyObject;
        let visible: bool = msg_send![panel, isVisible];
        let is_key: bool = msg_send![panel, isKeyWindow];
        let can_become_key: bool = msg_send![panel, canBecomeKeyWindow];
        let ignores_mouse: bool = msg_send![panel, ignoresMouseEvents];
        let hides_on_deactivate: bool = msg_send![panel, hidesOnDeactivate];
        let level: isize = msg_send![panel, level];
        let frame: NSRect = msg_send![panel, frame];
        Some(serde_json::json!({
            "visible": visible,
            "isKey": is_key,
            "canBecomeKey": can_become_key,
            "ignoresMouse": ignores_mouse,
            "hidesOnDeactivate": hides_on_deactivate,
            "level": level,
            "x": frame.origin.x,
            "y": frame.origin.y,
            "width": frame.size.width,
            "height": frame.size.height,
            "icon": "nami",
            "label": label,
            "usesGlass": uses_glass,
            "announced": announced,
        }))
    }
}
