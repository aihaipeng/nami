use block2::RcBlock;
use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::AnyObject,
    ClassType,
};
use objc2_app_kit::{NSEvent, NSEventMask};
use objc2_foundation::{ns_string, NSArray, NSData, NSPoint, NSRect, NSSize, NSString, NSURL};
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};

mod screenshot_overlay;
mod selection;
pub(super) use selection::send_copy;
pub use selection::{
    enable_selection_accessibility, selected_text, wait_for_ax_ready, ManualAccessibility,
};

/// Last non-Nami application that received focus. Used when Nami is frontmost
/// (for example while a settings window is open) so a shortcut still targets
/// the application the user was working in before.
static LAST_FOREIGN_FRONTMOST: OnceLock<Mutex<Option<Target>>> = OnceLock::new();
static FRONTMOST_TRACKER: Once = Once::new();
static ACTIVATION_EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn activation_epoch() -> u64 {
    ACTIVATION_EPOCH.load(Ordering::SeqCst)
}

pub fn is_main_thread() -> bool {
    unsafe { msg_send![class!(NSThread), isMainThread] }
}

pub fn window_screen_visible_frame(window: &tauri::Window) -> Option<super::ScreenFrame> {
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
        Some(super::ScreenFrame {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        })
    }
}

const MAX_CLIPBOARD_FOCUS_SOURCES: usize = 32;
const APP_ICON_SIZE: usize = 40;
const FILE_ICON_SIZE: usize = 44;
const APP_ICON_CACHE_MAX_ENTRIES: usize = 32;
const APP_ICON_POSITIVE_TTL: std::time::Duration = std::time::Duration::from_secs(5 * 60);
const APP_ICON_NEGATIVE_TTL: std::time::Duration = std::time::Duration::from_secs(60);
const NAMI_BUNDLE_ID: &str = "dev.local.nami";
const UNIVERSAL_CLIPBOARD_BUNDLE_ID: &str = "com.apple.finder.Open-iCloudDrive";

#[derive(Clone, Debug)]
struct AppSnapshot {
    pid: i32,
    is_regular: bool,
    target: Option<Target>,
    bundle_id: Option<String>,
    name: Option<String>,
    bundle_path: Option<String>,
    executable_path: Option<String>,
}

impl AppSnapshot {
    fn same_identity(&self, other: &Self) -> bool {
        if self.pid > 0 && other.pid > 0 {
            self.pid == other.pid
        } else {
            self.bundle_id == other.bundle_id && self.bundle_path == other.bundle_path
        }
    }
}

#[derive(Default)]
struct ClipboardFocus {
    active: Option<AppSnapshot>,
    last_regular: Option<AppSnapshot>,
    boundary: Option<i64>,
    outgoing: Vec<String>,
    boundary_source: Option<AppSnapshot>,
    boundary_ambiguous: bool,
    boundary_from_activation: bool,
}

impl ClipboardFocus {
    #[cfg(test)]
    fn observe_bundle(&mut self, active: Option<String>, version: i64) {
        let snapshot = active.map(|bundle_id| AppSnapshot {
            pid: 0,
            is_regular: true,
            target: None,
            bundle_id: Some(bundle_id),
            name: None,
            bundle_path: None,
            executable_path: None,
        });
        self.observe_snapshot(snapshot, version, -1, true);
    }

    fn observe_snapshot(
        &mut self,
        next: Option<AppSnapshot>,
        version: i64,
        self_pid: i32,
        from_activation: bool,
    ) {
        if let Some(app) = &next {
            if app.pid != self_pid && app.is_regular {
                self.last_regular = Some(app.clone());
            }
        }
        let unchanged = match (&self.active, &next) {
            (None, None) => true,
            (Some(left), Some(right)) => left.same_identity(right),
            _ => false,
        };
        if unchanged {
            if next.is_some() {
                self.active = next;
            }
            return;
        }
        if self.boundary != Some(version) {
            self.boundary = Some(version);
            self.outgoing.clear();
            self.boundary_source = None;
            self.boundary_ambiguous = false;
            self.boundary_from_activation = from_activation;
        } else if from_activation {
            self.boundary_from_activation = true;
        }
        if let Some(previous) = std::mem::replace(&mut self.active, next) {
            if let Some(bundle) = previous.bundle_id.as_ref() {
                if self.outgoing.len() < MAX_CLIPBOARD_FOCUS_SOURCES
                    && !self.outgoing.contains(bundle)
                {
                    self.outgoing.push(bundle.clone());
                }
            }
            if previous.pid != self_pid {
                match &self.boundary_source {
                    None if !self.boundary_ambiguous => {
                        self.boundary_source = Some(previous);
                    }
                    Some(existing) if existing.same_identity(&previous) => {}
                    // Transient Accessory/Prohibited overlays (e.g. PixPin, screencaptureui)
                    // entering or leaving around a Regular app do not make the Regular source ambiguous.
                    Some(existing) if !existing.is_regular && previous.is_regular => {
                        self.boundary_source = Some(previous);
                    }
                    Some(existing) if existing.is_regular && !previous.is_regular => {}
                    _ => {
                        self.boundary_source = None;
                        self.boundary_ambiguous = true;
                    }
                }
            }
        }
    }

    fn blocks(&self, version: i64, excluded: impl Fn(&str) -> bool) -> bool {
        self.active
            .as_ref()
            .and_then(|app| app.bundle_id.as_deref())
            .is_some_and(&excluded)
            || (self.boundary == Some(version)
                && (self.outgoing.len() == MAX_CLIPBOARD_FOCUS_SOURCES
                    || self.outgoing.iter().any(|bundle| excluded(bundle))))
    }

    fn resolve(&self, version: i64, self_pid: i32) -> Option<AppSnapshot> {
        if self.boundary != Some(version) {
            return self.active.clone().filter(|app| app.pid != self_pid);
        }
        if self.boundary_ambiguous {
            return None;
        }
        let active_is_self_or_none = self.active.as_ref().is_none_or(|app| app.pid == self_pid);
        if active_is_self_or_none {
            return self.boundary_source.clone();
        }
        // When an Accessory/Prohibited overlay (e.g. screenshot tool) dismisses back to a
        // Regular foreground app, attribute the capture to the Regular app being captured.
        if self.active.as_ref().is_some_and(|app| app.is_regular)
            && self
                .boundary_source
                .as_ref()
                .is_some_and(|prev| !prev.is_regular)
        {
            return self.active.clone();
        }
        if self.boundary_from_activation {
            self.boundary_source.clone()
        } else {
            None
        }
    }
}

static CLIPBOARD_FOCUS: Mutex<ClipboardFocus> = Mutex::new(ClipboardFocus {
    active: None,
    last_regular: None,
    boundary: None,
    outgoing: Vec::new(),
    boundary_source: None,
    boundary_ambiguous: false,
    boundary_from_activation: false,
});

fn last_foreign_frontmost() -> Option<Target> {
    (*LAST_FOREIGN_FRONTMOST
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()?)
    .filter(|target| unsafe { running(*target).is_some() })
}

fn remember_foreign_frontmost(target: Target) {
    if let Ok(mut last) = LAST_FOREIGN_FRONTMOST
        .get_or_init(|| Mutex::new(None))
        .lock()
    {
        *last = Some(target);
    }
}

/// Tracks application activation independently of any shortcut press. Current
/// workflows rely on the frontmost application, while the previous owner is
/// kept for the case where Nami itself has just become active.
pub fn install_frontmost_tracker() {
    FRONTMOST_TRACKER.call_once(|| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return;
        }
        let center: *mut AnyObject = msg_send![workspace, notificationCenter];
        if center.is_null() {
            return;
        }
        let handler = RcBlock::new(|notification: NonNull<AnyObject>| {
            let notification = notification.as_ref();
            let info: *mut AnyObject = msg_send![notification, userInfo];
            if info.is_null() {
                return;
            }
            let app: *mut AnyObject =
                msg_send![info, objectForKey: ns_string!("NSWorkspaceApplicationKey")];
            if app.is_null() {
                return;
            }
            ACTIVATION_EPOCH.fetch_add(1, Ordering::SeqCst);
            let self_pid = std::process::id() as i32;
            let snapshot = app_snapshot(&*app);
            let target = snapshot.target;
            nami::lock_or_recover(&CLIPBOARD_FOCUS).observe_snapshot(
                Some(snapshot),
                clipboard_version(),
                self_pid,
                true,
            );
            if let Some(target) = target {
                if target.pid != self_pid {
                    remember_foreign_frontmost(target);
                }
            }
        });
        let main_queue: *mut AnyObject = msg_send![class!(NSOperationQueue), mainQueue];
        let token: *mut AnyObject = msg_send![
            center,
            addObserverForName: ns_string!("NSWorkspaceDidActivateApplicationNotification"),
            object: std::ptr::null::<AnyObject>(),
            queue: main_queue,
            usingBlock: &*handler
        ];
        if !token.is_null() {
            // The tracker lives for the whole process; keeping the token
            // retained avoids relying on autorelease lifetime.
            std::mem::forget(Retained::retain(token));
        }
        {
            let initial = frontmost()
                .or_else(|| menu_bar_owner())
                .as_deref()
                .map(|app| app_snapshot(app));
            let self_pid = std::process::id() as i32;
            let mut focus = nami::lock_or_recover(&CLIPBOARD_FOCUS);
            if let Some(app) = &initial {
                if app.pid != self_pid && app.is_regular {
                    focus.last_regular = Some(app.clone());
                }
            }
            focus.active = initial;
        }
        // Seed the previous owner in case an external application was already
        // frontmost when the tracker was installed.
        if let Some(target) = workspace_frontmost_target() {
            remember_foreign_frontmost(target);
        }
    });
}

static DISPLAY_SLEEP_OBSERVER: Once = Once::new();

/// Suspends background clipboard polling while the display, system, or login session is inactive,
/// eliminating idle timer wakeups on battery and probing immediately on wake.
pub(crate) fn install_display_sleep_observer(
    on_sleep: impl Fn() + Send + Sync + 'static,
    on_wake: impl Fn() + Send + Sync + 'static,
) {
    DISPLAY_SLEEP_OBSERVER.call_once(|| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() {
            return;
        }
        let center: *mut AnyObject = msg_send![workspace, notificationCenter];
        if center.is_null() {
            return;
        }
        let main_queue: *mut AnyObject = msg_send![class!(NSOperationQueue), mainQueue];
        let register = |names: [&NSString; 3], cb: std::sync::Arc<dyn Fn() + Send + Sync>| {
            for name in names {
                let callback = std::sync::Arc::clone(&cb);
                let handler = RcBlock::new(move |_notification: NonNull<AnyObject>| {
                    callback();
                });
                let token: *mut AnyObject = msg_send![
                    center,
                    addObserverForName: name,
                    object: std::ptr::null::<AnyObject>(),
                    queue: main_queue,
                    usingBlock: &*handler
                ];
                if !token.is_null() {
                    std::mem::forget(Retained::retain(token));
                }
            }
        };

        register(
            [
                ns_string!("NSWorkspaceScreensDidSleepNotification"),
                ns_string!("NSWorkspaceWillSleepNotification"),
                ns_string!("NSWorkspaceSessionDidResignActiveNotification"),
            ],
            std::sync::Arc::new(on_sleep),
        );
        register(
            [
                ns_string!("NSWorkspaceScreensDidWakeNotification"),
                ns_string!("NSWorkspaceDidWakeNotification"),
                ns_string!("NSWorkspaceSessionDidBecomeActiveNotification"),
            ],
            std::sync::Arc::new(on_wake),
        );
    });
}

#[derive(Clone, Copy, Debug)]
pub struct Target {
    pid: i32,
    started: f64,
    bundle: u64,
}

#[cfg(all(feature = "ui-tests", not(feature = "portable-ui")))]
impl Target {
    pub(crate) fn test_identity() -> Self {
        Self {
            pid: -1,
            started: 0.0,
            bundle: 0,
        }
    }

    pub(crate) fn pid(&self) -> i32 {
        self.pid
    }
}

fn same_target(actual: Target, expected: Target) -> bool {
    actual.pid == expected.pid
        && (expected.started == 0.0 || actual.started == 0.0 || actual.started == expected.started)
        && (expected.bundle == 0 || actual.bundle == 0 || actual.bundle == expected.bundle)
}

#[cfg(all(feature = "ui-tests", not(feature = "portable-ui")))]
pub fn test_self_target() -> Option<Target> {
    unsafe {
        let application: Option<Retained<AnyObject>> = msg_send![
            class!(NSRunningApplication),
            runningApplicationWithProcessIdentifier: std::process::id() as i32
        ];
        identity(application.as_deref()?)
    }
}

#[cfg(feature = "ui-tests")]
pub fn test_copy_from_fixture(target: Target) -> Result<(), &'static str> {
    selection::send_copy(Some(target))
}

#[cfg(all(feature = "ui-tests", not(feature = "portable-ui")))]
pub fn test_set_last_foreign(target: Option<Target>) {
    if let Ok(mut last) = LAST_FOREIGN_FRONTMOST
        .get_or_init(|| Mutex::new(None))
        .lock()
    {
        *last = target;
    }
}

#[cfg(all(feature = "ui-tests", not(feature = "portable-ui")))]
pub fn test_last_foreign() -> Option<Target> {
    last_foreign_frontmost()
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "UniformTypeIdentifiers", kind = "framework")]
unsafe extern "C" {}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    static kAXTrustedCheckOptionPrompt: *const c_void;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventSourceCreate(state_id: i32) -> *mut c_void;
    fn CGEventPost(tap: u32, event: *const c_void);
    fn CGEventPostToPid(pid: i32, event: *const c_void);
    #[cfg(feature = "ui-tests")]
    fn CGEventCreate(source: *const c_void) -> *mut c_void;
    #[cfg(feature = "ui-tests")]
    fn CGEventGetLocation(event: *const c_void) -> NSPoint;
    #[cfg(feature = "ui-tests")]
    fn CGEventCreateMouseEvent(
        source: *const c_void,
        kind: u32,
        position: NSPoint,
        button: u32,
    ) -> *mut c_void;
    fn AXUIElementCreateSystemWide() -> *const c_void;
    fn AXUIElementSetMessagingTimeout(element: *const c_void, timeout: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: *const c_void,
        attribute: *const c_void,
        value: *mut *const c_void,
    ) -> i32;
    fn AXUIElementCopyParameterizedAttributeValue(
        element: *const c_void,
        attribute: *const c_void,
        parameter: *const c_void,
        value: *mut *const c_void,
    ) -> i32;
    fn AXValueGetValue(value: *const c_void, kind: i32, out: *mut c_void) -> bool;
    fn AXUIElementGetPid(element: *const c_void, pid: *mut i32) -> i32;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: *const c_void;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        count: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *const c_void;
    fn CFRetain(value: *const c_void) -> *const c_void;
    fn CFRelease(value: *const c_void);
}

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceSetPurgeable(buffer: *const c_void, new_state: u32, old_state: *mut u32) -> i32;
}

// libSystem exports the main queue object itself; `dispatch_get_main_queue()`
// is only an inline wrapper around it.
unsafe extern "C" {
    static _dispatch_main_q: c_void;
    static _dispatch_source_type_memorypressure: c_void;
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
    fn dispatch_source_create(
        source_type: *const c_void,
        handle: usize,
        mask: usize,
        queue: *mut c_void,
    ) -> *mut c_void;
    fn dispatch_set_context(object: *mut c_void, context: *mut c_void);
    fn dispatch_source_set_event_handler_f(
        source: *mut c_void,
        handler: Option<unsafe extern "C" fn(*mut c_void)>,
    );
    fn dispatch_resume(object: *mut c_void);
    fn dispatch_async_f(
        queue: *mut c_void,
        context: *mut c_void,
        work: Option<unsafe extern "C" fn(*mut c_void)>,
    );
}

static MEMORY_PRESSURE_SOURCE: OnceLock<usize> = OnceLock::new();

unsafe extern "C" fn memory_pressure_trampoline(context: *mut c_void) {
    if context.is_null() {
        return;
    }
    let callback = &*(context as *const Box<dyn Fn() + Send + Sync>);
    callback();
}

/// Registers a process-wide macOS GCD memory-pressure listener (Warning & Critical).
pub(crate) fn install_memory_pressure_handler(handler: impl Fn() + Send + Sync + 'static) {
    const DISPATCH_MEMORYPRESSURE_WARN: usize = 0x2;
    const DISPATCH_MEMORYPRESSURE_CRITICAL: usize = 0x4;
    const QOS_CLASS_UTILITY: isize = 0x11;
    let _ = MEMORY_PRESSURE_SOURCE.get_or_init(|| unsafe {
        let queue = dispatch_get_global_queue(QOS_CLASS_UTILITY, 0);
        if queue.is_null() {
            return 0;
        }
        let source = dispatch_source_create(
            std::ptr::from_ref(&_dispatch_source_type_memorypressure),
            0,
            DISPATCH_MEMORYPRESSURE_WARN | DISPATCH_MEMORYPRESSURE_CRITICAL,
            queue,
        );
        if source.is_null() {
            return 0;
        }
        let boxed: Box<Box<dyn Fn() + Send + Sync>> = Box::new(Box::new(handler));
        dispatch_set_context(source, Box::into_raw(boxed).cast::<c_void>());
        dispatch_source_set_event_handler_f(source, Some(memory_pressure_trampoline));
        dispatch_resume(source);
        source as usize
    });
}

/// Finder reveals that returned on the main queue; observed by the native UI case.
#[cfg(feature = "ui-tests")]
pub(crate) static FINDER_REVEALS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
/// Direct file/folder opens that returned on the main queue; observed by the native UI case.
#[cfg(feature = "ui-tests")]
pub(crate) static FILE_OPENS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

// Every AppKit call in this module runs on Tauri's main thread.
pub fn current_apple_event() -> Option<serde_json::Value> {
    unsafe {
        let manager: *mut AnyObject =
            msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let event: Option<Retained<AnyObject>> = msg_send![manager, currentAppleEvent];
        let event = event?;
        let event_class: u32 = msg_send![&*event, eventClass];
        let event_id: u32 = msg_send![&*event, eventID];
        let sender: Option<Retained<AnyObject>> =
            msg_send![&*event, attributeDescriptorForKeyword: u32::from_be_bytes(*b"spid")];
        let sender_pid: Option<i32> = sender.map(|sender| msg_send![&*sender, int32Value]);
        let sender_bundle = sender_pid.and_then(|pid| {
            let application: Option<Retained<AnyObject>> = msg_send![class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid];
            let bundle: Option<Retained<NSString>> = msg_send![&*application?, bundleIdentifier];
            bundle.map(|bundle| bundle.to_string())
        });
        Some(serde_json::json!({
            "class": event_class,
            "id": event_id,
            "senderPid": sender_pid,
            "senderBundle": sender_bundle,
        }))
    }
}

#[cfg(not(feature = "portable-ui"))]
pub fn reduce_motion() -> bool {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        msg_send![workspace, accessibilityDisplayShouldReduceMotion]
    }
}

fn read_saved_dimension(key: &NSString, min: f64, max: f64) -> Option<f64> {
    unsafe {
        let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let value: f64 = msg_send![defaults, doubleForKey: key];
        (value.is_finite() && (min..=max).contains(&value)).then_some(value)
    }
}

fn write_saved_dimension(key: &NSString, value: f64, min: f64, max: f64) {
    if !value.is_finite() {
        return;
    }
    let clamped = value.clamp(min, max).round();
    unsafe {
        let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let _: () = msg_send![defaults, setDouble: clamped, forKey: key];
    }
}

pub fn saved_window_sizes() -> nami::model::SavedWindowSizes {
    use nami::model::{
        CLIPBOARD_DETAIL_MIN_WIDTH, CLIPBOARD_MAX_WIDTH, CLIPBOARD_MIN_HEIGHT, CLIPBOARD_MIN_WIDTH,
        STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH, STANDALONE_TRANSLATION_LIST_MAX_WIDTH,
        STANDALONE_TRANSLATION_LIST_MIN_WIDTH, STANDALONE_TRANSLATION_MIN_HEIGHT,
        STANDALONE_TRANSLATION_MIN_WIDTH, WINDOW_SAVED_DIMENSION_MAX,
    };
    nami::model::SavedWindowSizes {
        clipboard_width: read_saved_dimension(
            ns_string!("translation.window.historyWidth"),
            CLIPBOARD_MIN_WIDTH,
            CLIPBOARD_MAX_WIDTH,
        ),
        clipboard_detail_width: read_saved_dimension(
            ns_string!("clipboard.window.detailWidth"),
            CLIPBOARD_DETAIL_MIN_WIDTH,
            WINDOW_SAVED_DIMENSION_MAX,
        ),
        clipboard_height: read_saved_dimension(
            ns_string!("clipboard.window.height"),
            CLIPBOARD_MIN_HEIGHT,
            WINDOW_SAVED_DIMENSION_MAX,
        ),
        translation_width: read_saved_dimension(
            ns_string!("translation.window.width"),
            STANDALONE_TRANSLATION_MIN_WIDTH,
            WINDOW_SAVED_DIMENSION_MAX,
        ),
        translation_list_width: read_saved_dimension(
            ns_string!("translation.window.listWidth"),
            STANDALONE_TRANSLATION_LIST_MIN_WIDTH,
            STANDALONE_TRANSLATION_LIST_MAX_WIDTH,
        ),
        translation_detail_width: read_saved_dimension(
            ns_string!("translation.window.detailWidth"),
            STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH,
            WINDOW_SAVED_DIMENSION_MAX,
        ),
        translation_height: read_saved_dimension(
            ns_string!("translation.window.height"),
            STANDALONE_TRANSLATION_MIN_HEIGHT,
            WINDOW_SAVED_DIMENSION_MAX,
        ),
    }
}

pub fn save_history_width(width: f64) {
    write_saved_dimension(
        ns_string!("translation.window.historyWidth"),
        width,
        nami::model::CLIPBOARD_MIN_WIDTH,
        nami::model::CLIPBOARD_MAX_WIDTH,
    );
}

pub fn save_clipboard_detail_width(width: f64) {
    write_saved_dimension(
        ns_string!("clipboard.window.detailWidth"),
        width,
        nami::model::CLIPBOARD_DETAIL_MIN_WIDTH,
        nami::model::WINDOW_SAVED_DIMENSION_MAX,
    );
}

pub fn save_clipboard_height(height: f64) {
    write_saved_dimension(
        ns_string!("clipboard.window.height"),
        height,
        nami::model::CLIPBOARD_MIN_HEIGHT,
        nami::model::WINDOW_SAVED_DIMENSION_MAX,
    );
}

pub fn save_translation_width(width: f64) {
    write_saved_dimension(
        ns_string!("translation.window.width"),
        width,
        nami::model::STANDALONE_TRANSLATION_MIN_WIDTH,
        nami::model::WINDOW_SAVED_DIMENSION_MAX,
    );
}

pub fn save_translation_list_width(width: f64) {
    write_saved_dimension(
        ns_string!("translation.window.listWidth"),
        width,
        nami::model::STANDALONE_TRANSLATION_LIST_MIN_WIDTH,
        nami::model::STANDALONE_TRANSLATION_LIST_MAX_WIDTH,
    );
}

pub fn save_translation_detail_width(width: f64) {
    write_saved_dimension(
        ns_string!("translation.window.detailWidth"),
        width,
        nami::model::STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH,
        nami::model::WINDOW_SAVED_DIMENSION_MAX,
    );
}

pub fn save_translation_height(height: f64) {
    write_saved_dimension(
        ns_string!("translation.window.height"),
        height,
        nami::model::STANDALONE_TRANSLATION_MIN_HEIGHT,
        nami::model::WINDOW_SAVED_DIMENSION_MAX,
    );
}

unsafe fn frontmost() -> Option<Retained<AnyObject>> {
    let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
    msg_send![workspace, frontmostApplication]
}

unsafe fn menu_bar_owner() -> Option<Retained<AnyObject>> {
    let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
    msg_send![workspace, menuBarOwningApplication]
}

pub(crate) fn frontmost_is_self() -> bool {
    unsafe {
        let Some(application) = frontmost() else {
            return false;
        };
        let pid: i32 = msg_send![&*application, processIdentifier];
        pid == std::process::id() as i32
    }
}

pub(crate) fn app_is_active() -> bool {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        !app.is_null() && msg_send![app, isActive]
    }
}

unsafe extern "C" fn run_deferred_main(context: *mut c_void) {
    let work = Box::from_raw(context.cast::<Box<dyn FnOnce() + Send + 'static>>());
    objc2::rc::autoreleasepool(|_| work());
}

pub(crate) fn defer_on_main(work: impl FnOnce() + Send + 'static) {
    let boxed: Box<Box<dyn FnOnce() + Send + 'static>> = Box::new(Box::new(work));
    unsafe {
        dispatch_async_f(
            std::ptr::from_ref(&_dispatch_main_q).cast_mut(),
            Box::into_raw(boxed).cast(),
            Some(run_deferred_main),
        );
    }
}

unsafe fn app_snapshot(application: &AnyObject) -> AppSnapshot {
    let pid: i32 = msg_send![application, processIdentifier];
    // NSApplicationActivationPolicyRegular = 0
    let activation_policy: isize = msg_send![application, activationPolicy];
    let is_regular = activation_policy == 0;
    let target = identity(application);
    let bundle_id = bundle_identifier(application);
    let name: Option<Retained<NSString>> = msg_send![application, localizedName];
    let name = name
        .map(|value| value.to_string())
        .filter(|value| !value.trim().is_empty());
    let bundle_url: Option<Retained<NSURL>> = msg_send![application, bundleURL];
    let bundle_path = bundle_url
        .and_then(|url| url.path())
        .map(|path| path.to_string());
    let executable_url: Option<Retained<NSURL>> = msg_send![application, executableURL];
    let executable_path = executable_url
        .and_then(|url| url.path())
        .map(|path| path.to_string());
    AppSnapshot {
        pid,
        is_regular,
        target,
        bundle_id,
        name,
        bundle_path,
        executable_path,
    }
}

unsafe fn info_dict_bool(bundle: &AnyObject, key: &NSString) -> bool {
    let value: Option<Retained<AnyObject>> = msg_send![bundle, objectForInfoDictionaryKey: key];
    let Some(value) = value else {
        return false;
    };
    if let Ok(text) = value.clone().downcast::<NSString>() {
        let raw = text.to_string();
        return matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        );
    }
    let responds: bool = msg_send![&*value, respondsToSelector: objc2::sel!(boolValue)];
    if responds {
        msg_send![&*value, boolValue]
    } else {
        false
    }
}

fn bundle_is_accessory(bundle_id: &str) -> bool {
    objc2::rc::autoreleasepool(|_| unsafe {
        if let Some(app) = running_app_for_bundle_id(bundle_id) {
            let policy: isize = msg_send![&*app, activationPolicy];
            return policy != 0;
        }
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let Some(path) = workspace_bundle_path_for_id(workspace, bundle_id) else {
            return false;
        };
        let canonical = canonical_app_bundle_path(&path).unwrap_or(path);
        let Some(path_str) = canonical.to_str() else {
            return false;
        };
        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
        let bundle: Option<Retained<AnyObject>> = msg_send![class!(NSBundle), bundleWithURL: &*url];
        let Some(bundle) = bundle else {
            return false;
        };
        info_dict_bool(&bundle, ns_string!("LSUIElement"))
            || info_dict_bool(&bundle, ns_string!("LSBackgroundOnly"))
    })
}

#[derive(Clone, Debug)]
enum RegularForeground {
    Allowed(AppSnapshot),
    Excluded,
    Unavailable,
}

fn resolve_regular_foreground(
    self_pid: i32,
    menu_bar: Option<AppSnapshot>,
    last_regular: Option<AppSnapshot>,
    excluded: &impl Fn(&str) -> bool,
) -> RegularForeground {
    if let Some(snap) = menu_bar {
        if snap.pid != self_pid && snap.is_regular {
            if snap.bundle_id.as_deref().is_some_and(excluded) {
                return RegularForeground::Excluded;
            }
            return RegularForeground::Allowed(snap);
        }
    }
    if let Some(snap) = last_regular {
        if snap.pid != self_pid && snap.is_regular {
            if snap.bundle_id.as_deref().is_some_and(excluded) {
                return RegularForeground::Excluded;
            }
            return RegularForeground::Allowed(snap);
        }
    }
    RegularForeground::Unavailable
}

fn regular_foreground_snapshot(
    self_pid: i32,
    last_regular: Option<AppSnapshot>,
    excluded: &impl Fn(&str) -> bool,
) -> RegularForeground {
    let menu_bar = unsafe { menu_bar_owner().map(|owner| app_snapshot(&owner)) };
    resolve_regular_foreground(self_pid, menu_bar, last_regular, excluded)
}

unsafe fn identity(application: &AnyObject) -> Option<Target> {
    let pid: i32 = msg_send![application, processIdentifier];
    if pid <= 0 {
        return None;
    }
    // launchDate is unavailable for some system-managed applications on
    // current macOS versions; a missing value must not discard the target.
    let date: Option<Retained<AnyObject>> = msg_send![application, launchDate];
    let started = date
        .as_ref()
        .map_or(0.0, |date| msg_send![date, timeIntervalSince1970]);
    let bundle: Option<Retained<NSString>> = msg_send![application, bundleIdentifier];
    let bundle_url: Option<Retained<NSURL>> = msg_send![application, bundleURL];
    let executable_url: Option<Retained<NSURL>> = msg_send![application, executableURL];
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if let Some(bundle) = bundle {
        bundle.to_string().hash(&mut hasher);
    }
    if let Some(url) = bundle_url.and_then(|url| url.path()) {
        url.to_string().hash(&mut hasher);
    }
    if let Some(url) = executable_url.and_then(|url| url.path()) {
        url.to_string().hash(&mut hasher);
    }
    Some(Target {
        pid,
        started,
        bundle: hasher.finish(),
    })
}

fn choose_clipboard_target(current: Option<Target>) -> Option<Target> {
    current
}

fn choose_selection_target(
    current: Option<Target>,
    previous: Option<Target>,
    ax: impl FnOnce() -> Option<Target>,
) -> Option<Target> {
    current.or(previous).or_else(ax)
}

/// Uses only the current external app for paste; the user may have left any previous target.
pub fn capture_target() -> Option<Target> {
    install_frontmost_tracker();
    let target = choose_clipboard_target(unsafe { workspace_frontmost_target() });
    if let Some(target) = target {
        remember_foreign_frontmost(target);
    }
    target
}

/// None means skip the capture. Resolves explicit `org.nspasteboard.source`,
/// Universal Clipboard, and frontmost/transition app metadata while enforcing
/// exclusion rules across both departing and active applications.
pub(super) fn clipboard_source_app(
    version: i64,
    pasteboard_source_bundle: Option<&str>,
    is_remote_clipboard: bool,
    excluded: impl Fn(&str) -> bool,
) -> Option<Option<serde_json::Value>> {
    install_frontmost_tracker();
    let self_pid = std::process::id() as i32;
    let application = unsafe { frontmost() };
    let current_snapshot = application
        .as_deref()
        .map(|app| unsafe { app_snapshot(app) });

    let (blocked, focus_resolved, last_regular) = {
        let mut focus = nami::lock_or_recover(&CLIPBOARD_FOCUS);
        // AppKit's frontmost value can change before its activation notification arrives.
        focus.observe_snapshot(current_snapshot.clone(), version, self_pid, false);
        let blocked = focus.blocks(version, &excluded);
        let resolved = (!blocked)
            .then(|| focus.resolve(version, self_pid))
            .flatten();
        (blocked, resolved, focus.last_regular.clone())
    };

    let mut accessory_pasteboard_fallback: Option<serde_json::Value> = None;
    if let Some(bundle_id) = pasteboard_source_bundle {
        if excluded(bundle_id) {
            return None;
        }
        if let Some((canonical_bundle, info)) = app_info_for_bundle_id_with_id(bundle_id) {
            if canonical_bundle
                .as_deref()
                .is_some_and(|id| id != bundle_id && excluded(id))
            {
                return None;
            }
            let check_id = canonical_bundle.as_deref().unwrap_or(bundle_id);
            if !bundle_is_accessory(check_id) {
                return Some(Some(info));
            }
            accessory_pasteboard_fallback = Some(info);
        }
    }

    if blocked {
        return None;
    }

    if is_remote_clipboard {
        return Some(Some(universal_clipboard_app_info()));
    }

    let resolved = match focus_resolved {
        Some(snap) if snap.is_regular => Some(snap),
        Some(accessory_snap) => {
            // Prefer the Regular foreground app (e.g. browser/editor owning the menu bar)
            // over transient Accessory/LSUIElement screenshot or overlay utilities like PixPin.
            // If that Regular foreground app is excluded, skip the capture rather than
            // falling back to an older Regular app or the screenshot utility itself.
            match regular_foreground_snapshot(self_pid, last_regular, &excluded) {
                RegularForeground::Allowed(snap) => Some(snap),
                RegularForeground::Excluded => return None,
                RegularForeground::Unavailable => Some(accessory_snap),
            }
        }
        None => {
            // Only fall back to menuBarOwningApplication when frontmostApplication itself is nil
            // or an external accessory app explicitly declared org.nspasteboard.source
            // (never when Nami itself is frontmost and initiated a local copy).
            let self_frontmost = current_snapshot
                .as_ref()
                .is_some_and(|current| current.pid == self_pid);
            if application.is_some() && (self_frontmost || accessory_pasteboard_fallback.is_none())
            {
                None
            } else {
                match regular_foreground_snapshot(self_pid, last_regular, &excluded) {
                    RegularForeground::Allowed(snap) => Some(snap),
                    RegularForeground::Excluded => return None,
                    RegularForeground::Unavailable => None,
                }
            }
        }
    };

    let Some(snapshot) = resolved else {
        return Some(accessory_pasteboard_fallback);
    };

    let live_app = if current_snapshot
        .as_ref()
        .is_some_and(|current| current.same_identity(&snapshot))
    {
        application
    } else if snapshot.pid > 0 {
        unsafe {
            msg_send![
                class!(NSRunningApplication),
                runningApplicationWithProcessIdentifier: snapshot.pid
            ]
        }
    } else {
        None
    };

    let (canonical_bundle, info) = resolve_snapshot_app_info(&snapshot, live_app.as_deref());
    if canonical_bundle.as_deref().is_some_and(&excluded) {
        return None;
    }
    Some(info)
}

/// Resolves the application that owned the selection when the selection
/// shortcut fired. The current external frontmost application wins; when Nami
/// itself is frontmost, the most recent external activation is used. AX focus
/// is only a fallback because it can lag behind the workspace or be
/// unavailable. A missing target is allowed; callers then use the system-wide
/// element and broadcast key events.
pub fn capture_selection_target() -> Option<Target> {
    install_frontmost_tracker();
    let target = choose_selection_target(
        unsafe { workspace_frontmost_target() },
        last_foreign_frontmost(),
        || unsafe { ax_focused_application() },
    );
    if let Some(target) = target {
        remember_foreign_frontmost(target);
    }
    target
}

unsafe fn workspace_frontmost_target() -> Option<Target> {
    let application = frontmost()?;
    let target = identity(&application)?;
    (target.pid != std::process::id() as i32).then_some(target)
}

unsafe fn ax_focused_application() -> Option<Target> {
    let system = AXUIElementCreateSystemWide();
    if system.is_null() {
        return None;
    }
    let _ = AXUIElementSetMessagingTimeout(system, 0.25);
    let mut value: *const c_void = std::ptr::null();
    let status = AXUIElementCopyAttributeValue(
        system,
        (ns_string!("AXFocusedApplication") as *const NSString).cast(),
        &mut value,
    );
    CFRelease(system);
    if status != 0 || value.is_null() {
        return None;
    }
    let mut pid: i32 = 0;
    let valid = AXUIElementGetPid(value, &mut pid) == 0;
    CFRelease(value);
    if !valid || pid <= 0 || pid == std::process::id() as i32 {
        return None;
    }
    let application: Option<Retained<AnyObject>> = msg_send![
        class!(NSRunningApplication),
        runningApplicationWithProcessIdentifier: pid
    ];
    identity(application.as_deref()?)
}

unsafe fn running(target: Target) -> Option<Retained<AnyObject>> {
    let application: Option<Retained<AnyObject>> = msg_send![class!(NSRunningApplication), runningApplicationWithProcessIdentifier: target.pid];
    let application = application?;
    let terminated: bool = msg_send![&*application, isTerminated];
    let actual = identity(&application)?;
    (!terminated && same_target(actual, target)).then_some(application)
}

/// Opens a clipboard target. Link and Email open synchronously on the main
/// thread and report failure. Revealing a file is queued to the main queue and
/// cannot report failure: AppKit runs a nested event loop until Finder answers,
/// and tao keeps its event handler lock for the whole callback of a task posted
/// with `run_on_main_thread`. A view redraw inside that nested loop re-takes
/// the lock and would block the main thread against itself.
pub fn open_translation_language_settings() -> Result<(), String> {
    if !nami::translation::apple_available() {
        return Err("platform_unavailable".into());
    }
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let url = NSURL::URLWithString(ns_string!(
            "x-apple.systempreferences:com.apple.Localization-Settings.extension"
        ))
        .ok_or("translation_settings_open_failed")?;
        let opened: bool = msg_send![workspace, openURL: &*url];
        opened
            .then_some(())
            .ok_or_else(|| "translation_settings_open_failed".into())
    }
}

pub fn open_clipboard_target(
    target: nami::clipboard::open_target::OpenExecution,
) -> Result<(), String> {
    use nami::clipboard::open_target::OpenExecution;
    unsafe {
        match target {
            OpenExecution::Link(url) | OpenExecution::Email(url) => {
                let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
                let url = NSURL::URLWithString(&NSString::from_str(url.as_str()))
                    .ok_or("invalid_argument")?;
                let opened: bool = msg_send![workspace, openURL: &*url];
                if !opened {
                    return Err("clipboard_open_failed".into());
                }
            }
            OpenExecution::OpenFile(path) => {
                let path = path.to_str().ok_or("invalid_argument")?.to_owned();
                dispatch_async_f(
                    std::ptr::from_ref(&_dispatch_main_q).cast_mut(),
                    Box::into_raw(Box::new(path)).cast(),
                    Some(open_file_in_workspace),
                );
            }
            OpenExecution::RevealFiles(paths) => {
                let mut raw_paths = Vec::with_capacity(paths.len());
                for path in paths {
                    raw_paths.push(path.to_str().ok_or("invalid_argument")?.to_owned());
                }
                if raw_paths.is_empty() {
                    return Err("invalid_argument".into());
                }
                dispatch_async_f(
                    std::ptr::from_ref(&_dispatch_main_q).cast_mut(),
                    Box::into_raw(Box::new(raw_paths)).cast(),
                    Some(reveal_in_finder),
                );
            }
        }
    }
    Ok(())
}

// Runs on the main thread from the main queue, outside tao's event handler callbacks.
unsafe extern "C" fn open_file_in_workspace(context: *mut c_void) {
    let path = Box::from_raw(context.cast::<String>());
    objc2::rc::autoreleasepool(|_| {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path));
        let _: bool = msg_send![workspace, openURL: &*url];
    });
    #[cfg(feature = "ui-tests")]
    FILE_OPENS.fetch_add(1, Ordering::SeqCst);
}

// Runs on the main thread from the main queue, outside tao's event handler callbacks.
unsafe extern "C" fn reveal_in_finder(context: *mut c_void) {
    let paths = Box::from_raw(context.cast::<Vec<String>>());
    objc2::rc::autoreleasepool(|_| {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let urls: Vec<Retained<NSURL>> = paths
            .iter()
            .map(|path| NSURL::fileURLWithPath(&NSString::from_str(path)))
            .collect();
        let urls = NSArray::from_retained_slice(&urls);
        let _: () = msg_send![workspace, activateFileViewerSelectingURLs: &*urls];
    });
    #[cfg(feature = "ui-tests")]
    FINDER_REVEALS.fetch_add(1, Ordering::SeqCst);
}

pub fn open_directory(path: &std::path::Path) -> Result<(), String> {
    if !path.is_dir() {
        return Err("storage_path".into());
    }
    let path = path.to_str().ok_or("storage_path")?.to_owned();
    unsafe {
        dispatch_async_f(
            std::ptr::from_ref(&_dispatch_main_q).cast_mut(),
            Box::into_raw(Box::new(path)).cast(),
            Some(open_directory_in_finder),
        );
    }
    Ok(())
}

unsafe extern "C" fn open_directory_in_finder(context: *mut c_void) {
    let path = Box::from_raw(context.cast::<String>());
    objc2::rc::autoreleasepool(|_| {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path));
        let _: bool = msg_send![workspace, openURL: &*url];
    });
}

#[cfg(feature = "ui-tests")]
pub fn test_activate_fixture(pid: u32, bundle: &std::path::Path) -> Result<Target, &'static str> {
    let pid = i32::try_from(pid).map_err(|_| "invalid fixture PID")?;
    let target = unsafe {
        let application: Option<Retained<AnyObject>> =
            msg_send![class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid];
        let application = application.ok_or("fixture process was not registered with AppKit")?;
        if !matching_fixture_bundle(&application, bundle) {
            return Err("fixture process did not register the generated bundle path");
        }
        identity(&application).ok_or("fixture process has no launch identity")?
    };
    if target_bundle_id(target).as_deref() != Some("dev.local.nami.cross-app-fixture") {
        return Err("fixture process did not register the expected bundle identity");
    }
    if !target_focused(target) {
        activate(target);
    }
    Ok(target)
}

#[cfg(feature = "ui-tests")]
unsafe fn matching_fixture_bundle(application: &AnyObject, bundle: &std::path::Path) -> bool {
    let url: Option<Retained<NSURL>> = msg_send![application, bundleURL];
    url.and_then(|url| url.path())
        .is_some_and(|path| std::path::Path::new(&path.to_string()) == bundle)
}

#[cfg(feature = "ui-tests")]
pub fn test_close_fixture(bundle: &std::path::Path) {
    unsafe {
        let applications: Retained<AnyObject> = msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: ns_string!("dev.local.nami.cross-app-fixture")];
        let count: usize = msg_send![&*applications, count];
        for index in 0..count {
            let application: Retained<AnyObject> = msg_send![&*applications, objectAtIndex: index];
            if matching_fixture_bundle(&application, bundle) {
                let _: bool = msg_send![&*application, forceTerminate];
            }
        }
    }
}

pub fn activate(target: Target) -> bool {
    unsafe {
        let Some(application) = running(target) else {
            return false;
        };
        msg_send![&*application, activateWithOptions: 2usize]
    }
}

pub fn target_alive(target: Target) -> bool {
    unsafe { running(target).is_some() }
}

pub fn target_focused(target: Target) -> bool {
    unsafe {
        let Some(actual) = frontmost().and_then(|app| identity(&app)) else {
            return false;
        };
        same_target(actual, target) && target_alive(target)
    }
}

pub fn accessibility() -> bool {
    unsafe { AXIsProcessTrusted() }
}

pub fn screen_recording() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

fn probe_full_disk_access_paths(paths: &[std::path::PathBuf]) -> bool {
    for path in paths {
        match std::fs::File::open(path) {
            Ok(_) => return true,
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => return false,
            Err(_) => continue,
        }
    }
    false
}

#[cfg(feature = "ui-tests")]
static TEST_FULL_DISK_ACCESS: AtomicBool = AtomicBool::new(false);

pub fn full_disk_access() -> bool {
    #[cfg(feature = "ui-tests")]
    {
        TEST_FULL_DISK_ACCESS.load(Ordering::SeqCst)
    }
    #[cfg(not(feature = "ui-tests"))]
    {
        let mut candidates = Vec::with_capacity(4);
        candidates.push(std::path::PathBuf::from(
            "/Library/Application Support/com.apple.TCC/TCC.db",
        ));
        candidates.push(std::path::PathBuf::from(
            "/Library/Preferences/com.apple.TimeMachine.plist",
        ));
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                let home_dir = std::path::PathBuf::from(&home);
                candidates.push(home_dir.join("Library/Safari/Bookmarks.plist"));
                candidates.push(home_dir.join("Library/Application Support/com.apple.TCC/TCC.db"));
            }
        }
        probe_full_disk_access_paths(&candidates)
    }
}

#[cfg(feature = "ui-tests")]
static TEST_LAUNCH_AT_LOGIN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn launch_at_login_enabled() -> bool {
    #[cfg(feature = "ui-tests")]
    {
        TEST_LAUNCH_AT_LOGIN.load(Ordering::SeqCst)
    }
    #[cfg(not(feature = "ui-tests"))]
    unsafe {
        let Some(cls) = objc2::runtime::AnyClass::get(c"SMAppService") else {
            return false;
        };
        let service: Retained<AnyObject> = msg_send![cls, mainAppService];
        let status: isize = msg_send![&*service, status];
        status == 1
    }
}

pub fn set_launch_at_login(enabled: bool) -> Result<bool, String> {
    #[cfg(feature = "ui-tests")]
    {
        TEST_LAUNCH_AT_LOGIN.store(enabled, Ordering::SeqCst);
        Ok(enabled)
    }
    #[cfg(not(feature = "ui-tests"))]
    unsafe {
        let cls = objc2::runtime::AnyClass::get(c"SMAppService")
            .ok_or_else(|| "platform_unavailable".to_string())?;
        let service: Retained<AnyObject> = msg_send![cls, mainAppService];
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let ok: bool = if enabled {
            msg_send![&*service, registerAndReturnError: &mut error]
        } else {
            msg_send![&*service, unregisterAndReturnError: &mut error]
        };
        if !ok {
            return Err("launch_at_login_failed".into());
        }
        Ok(launch_at_login_enabled())
    }
}

unsafe fn bundle_identifier(application: &AnyObject) -> Option<String> {
    let bundle: Option<Retained<NSString>> = msg_send![application, bundleIdentifier];
    bundle.map(|id| id.to_string())
}

#[cfg(feature = "ui-tests")]
pub(super) fn target_bundle_id(target: Target) -> Option<String> {
    unsafe { bundle_identifier(&*running(target)?) }
}

pub(crate) fn pick_backup_save_path(
    window: &tauri::Window,
    complete: impl FnOnce(Result<Option<std::path::PathBuf>, String>) + 'static,
) -> Result<(), String> {
    use std::cell::Cell;
    unsafe {
        let parent = window.ns_window().map_err(|_| "backup_dialog_failed")?;
        let parent = parent.cast::<AnyObject>();
        let visible: bool = msg_send![parent, isVisible];
        let sheet: *mut AnyObject = msg_send![parent, attachedSheet];
        if !visible || !sheet.is_null() {
            return Err("backup_dialog_failed".into());
        }
        let panel: Retained<AnyObject> = msg_send![class!(NSSavePanel), savePanel];
        let backup_type: Option<Retained<AnyObject>> =
            msg_send![class!(UTType), typeWithFilenameExtension: ns_string!("namibak")];
        if let Some(backup_type) = backup_type {
            let types = NSArray::from_retained_slice(&[backup_type]);
            let _: () = msg_send![&*panel, setAllowedContentTypes: &*types];
        }
        let _: () = msg_send![&*panel, setAllowsOtherFileTypes: false];
        let _: () = msg_send![&*panel, setCanCreateDirectories: true];
        let name = chrono::Local::now()
            .format("Nami_Backup_%Y-%m-%d_%H-%M-%S.namibak")
            .to_string();
        let _: () = msg_send![&*panel, setNameFieldStringValue: &*NSString::from_str(&name)];
        let result_panel = panel.clone();
        let complete = Cell::new(Some(complete));
        let finish = RcBlock::new(move |response: isize| {
            let Some(complete) = complete.take() else {
                return;
            };
            complete(match response {
                1 => {
                    let url: Option<Retained<NSURL>> = msg_send![&*result_panel, URL];
                    url.and_then(|url| url.path())
                        .map(|path| Some(path.to_string().into()))
                        .ok_or_else(|| "backup_dialog_failed".into())
                }
                0 => Ok(None),
                _ => Err("backup_dialog_failed".into()),
            });
        });
        let _: () =
            msg_send![&*panel, beginSheetModalForWindow: parent, completionHandler: &*finish];
    }
    Ok(())
}

unsafe fn zoom_out_cursor() -> Option<Retained<AnyObject>> {
    let cls = class!(NSCursor);
    let responds: bool = msg_send![cls, respondsToSelector: objc2::sel!(zoomOutCursor)];
    if responds {
        let cursor: Option<Retained<AnyObject>> = msg_send![cls, zoomOutCursor];
        if cursor.is_some() {
            return cursor;
        }
    }
    let symbol: Option<Retained<AnyObject>> = msg_send![
        class!(NSImage),
        imageWithSystemSymbolName: ns_string!("minus.magnifyingglass"),
        accessibilityDescription: std::ptr::null::<AnyObject>()
    ];
    if let Some(image) = symbol {
        let alloc: Allocated<AnyObject> = msg_send![cls, alloc];
        let cursor: Option<Retained<AnyObject>> =
            msg_send![alloc, initWithImage: &*image, hotSpot: NSPoint::new(7.0, 7.0)];
        if cursor.is_some() {
            return cursor;
        }
    }
    msg_send![cls, pointingHandCursor]
}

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
    backdrop: super::EnlargedPreviewBackdrop,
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
        if backdrop == super::EnlargedPreviewBackdrop::Checkerboard {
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

fn current_enlarged_backdrop() -> super::EnlargedPreviewBackdrop {
    match ENLARGED_PREVIEW_BACKDROP.load(Ordering::SeqCst) {
        1 => super::EnlargedPreviewBackdrop::Checkerboard,
        _ => super::EnlargedPreviewBackdrop::AdaptiveNeutral,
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
    struct NamiPreviewStageView;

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
    struct NamiQrCardView;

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

fn should_swallow_enlarged_preview_local_click(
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

fn is_enlarged_preview_pannable(doc_size: NSSize, visible_size: NSSize) -> bool {
    doc_size.width > visible_size.width + 4.0 || doc_size.height > visible_size.height + 4.0
}

fn compute_initial_scroll_origin(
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

fn compute_step_magnification(current: f64, direction: i8, min_mag: f64) -> f64 {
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

fn compute_wheel_magnification(current: f64, delta_y: f64, precise: bool, min_mag: f64) -> f64 {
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

fn compute_pan_origin(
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
    struct NamiQrWindow;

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

struct EnlargedQrWindowState {
    window_ptr: usize,
    stage_view_ptr: usize,
    scroll_view_ptr: usize,
    doc_view_ptr: usize,
    image_view_ptr: usize,
    surface_ptr: usize,
    visible: bool,
    closing_internally: bool,
    on_dismiss: Option<EnlargedQrDismissCallback>,
}

static ENLARGED_QR_WINDOW: OnceLock<Mutex<Option<EnlargedQrWindowState>>> = OnceLock::new();
static ENLARGED_QR_VISIBLE: AtomicBool = AtomicBool::new(false);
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

struct EnlargedQrDismissPlan {
    window_ptr: usize,
    doc_view_ptr: usize,
    image_view_ptr: usize,
    surface_ptr: usize,
    callback: Option<EnlargedQrDismissCallback>,
}

fn take_enlarged_qr_dismiss_plan(invoke_callback: bool) -> Option<EnlargedQrDismissPlan> {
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

fn finish_enlarged_qr_close() {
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
    super::release_allocator_memory();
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

fn compute_enlarged_preview_origin(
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
fn compute_enlarged_qr_origin(anchor_frame: Option<NSRect>, visible: NSRect, side: f64) -> NSPoint {
    compute_enlarged_preview_origin(anchor_frame, visible, NSSize::new(side, side))
}

#[derive(Clone, Copy, Debug)]
struct EnlargedImageLayout {
    card_size: NSSize,
    stage_size: NSSize,
    doc_size: NSSize,
    image_frame_in_doc: NSRect,
    initial_magnification: f64,
    min_magnification: f64,
    max_magnification: f64,
}

fn normalize_screen_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale >= 1.0 {
        scale
    } else {
        1.0
    }
}

fn enlarged_preview_stage_limits(visible: NSRect) -> (f64, f64, f64, f64) {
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

fn compute_enlarged_image_layout(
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

fn logical_bitmap_dimensions(pixel_w: f64, pixel_h: f64, scale_factor: f64) -> (f64, f64) {
    let scale = normalize_screen_scale(scale_factor);
    ((pixel_w / scale).max(1.0), (pixel_h / scale).max(1.0))
}

fn compute_enlarged_viewport_pixels(visible: NSRect, screen_scale: f64) -> (u32, u32) {
    let scale = normalize_screen_scale(screen_scale);
    let (_, _, max_stage_w, max_stage_h) = enlarged_preview_stage_limits(visible);
    let px_w = (max_stage_w * scale).ceil().max(1.0) as u32;
    let px_h = (max_stage_h * scale).ceil().max(1.0) as u32;
    (px_w, px_h)
}

pub fn enlarged_preview_decode_budget(
    anchor_window: Option<&tauri::Window>,
    max_edge: u32,
) -> super::EnlargedDecodeBudget {
    if !is_main_thread() {
        return super::EnlargedDecodeBudget::edge_only(max_edge);
    }
    objc2::rc::autoreleasepool(|_| unsafe {
        let anchor_obj = anchor_window
            .and_then(|win| win.ns_window().ok())
            .map(|ns| ns.cast::<AnyObject>());
        let screen = screen_for_anchor(anchor_obj);
        if screen.is_null() {
            return super::EnlargedDecodeBudget::edge_only(max_edge);
        }
        let visible: NSRect = msg_send![screen, visibleFrame];
        let scale: f64 = msg_send![screen, backingScaleFactor];
        let (viewport_max_width, viewport_max_height) =
            compute_enlarged_viewport_pixels(visible, scale);
        super::EnlargedDecodeBudget {
            max_edge,
            viewport_max_width,
            viewport_max_height,
        }
    })
}

fn show_enlarged_window_inner(
    image: &super::EnlargedImageData,
    backdrop: super::EnlargedPreviewBackdrop,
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
                super::EnlargedPreviewBackdrop::AdaptiveNeutral => 0,
                super::EnlargedPreviewBackdrop::Checkerboard => 1,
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
            if backdrop == super::EnlargedPreviewBackdrop::AdaptiveNeutral {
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
    image: &super::EnlargedImageData,
    options: super::EnlargedImageOptions,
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
        super::release_allocator_memory();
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
        super::release_allocator_memory();
    }
}

pub(crate) fn pick_backup_open_path(
    window: &tauri::Window,
    complete: impl FnOnce(Result<Option<std::path::PathBuf>, String>) + 'static,
) -> Result<(), String> {
    use std::cell::Cell;
    unsafe {
        let parent = window.ns_window().map_err(|_| "backup_dialog_failed")?;
        let parent = parent.cast::<AnyObject>();
        let visible: bool = msg_send![parent, isVisible];
        let sheet: *mut AnyObject = msg_send![parent, attachedSheet];
        if !visible || !sheet.is_null() {
            return Err("backup_dialog_failed".into());
        }
        let panel: Retained<AnyObject> = msg_send![class!(NSOpenPanel), openPanel];
        let _: () = msg_send![&*panel, setCanChooseFiles: true];
        let _: () = msg_send![&*panel, setCanChooseDirectories: false];
        let _: () = msg_send![&*panel, setAllowsMultipleSelection: false];
        let backup_type: Option<Retained<AnyObject>> =
            msg_send![class!(UTType), typeWithFilenameExtension: ns_string!("namibak")];
        if let Some(backup_type) = backup_type {
            let types = NSArray::from_retained_slice(&[backup_type]);
            let _: () = msg_send![&*panel, setAllowedContentTypes: &*types];
        }
        let result_panel = panel.clone();
        let complete = Cell::new(Some(complete));
        let finish = RcBlock::new(move |response: isize| {
            let Some(complete) = complete.take() else {
                return;
            };
            complete(match response {
                1 => {
                    let url: Option<Retained<NSURL>> = msg_send![&*result_panel, URL];
                    url.and_then(|url| url.path())
                        .map(|path| Some(path.to_string().into()))
                        .ok_or_else(|| "backup_dialog_failed".into())
                }
                0 => Ok(None),
                _ => Err("backup_dialog_failed".into()),
            });
        });
        let _: () =
            msg_send![&*panel, beginSheetModalForWindow: parent, completionHandler: &*finish];
    }
    Ok(())
}

pub(crate) fn pick_excluded_app(
    window: &tauri::Window,
    zh: bool,
    complete: impl FnOnce(Result<Option<crate::clipboard_preferences::ExcludedApp>, String>) + 'static,
) -> Result<(), String> {
    use std::cell::Cell;
    unsafe {
        let parent = window.ns_window().map_err(|_| "clipboard_manage_apps")?;
        let parent = parent.cast::<AnyObject>();
        let visible: bool = msg_send![parent, isVisible];
        let sheet: *mut AnyObject = msg_send![parent, attachedSheet];
        if !visible || !sheet.is_null() {
            return Err("clipboard_manage_apps".into());
        }
        let panel: Retained<AnyObject> = msg_send![class!(NSOpenPanel), openPanel];
        let applications: Retained<AnyObject> =
            msg_send![class!(NSURL), fileURLWithPath: ns_string!("/Applications")];
        let _: () = msg_send![&*panel, setDirectoryURL: &*applications];
        let _: () = msg_send![&*panel, setCanChooseFiles: true];
        let _: () = msg_send![&*panel, setCanChooseDirectories: false];
        let app_type: Retained<AnyObject> = msg_send![class!(UTType), typeWithIdentifier: ns_string!("com.apple.application-bundle")];
        let types = NSArray::from_retained_slice(&[app_type]);
        let _: () = msg_send![&*panel, setAllowedContentTypes: &*types];
        let _: () = msg_send![&*panel, setAllowsMultipleSelection: false];
        let _: () = msg_send![&*panel, setTreatsFilePackagesAsDirectories: false];
        let (message, prompt) = if zh {
            (
                ns_string!("选择要忽略剪贴板记录的应用。"),
                ns_string!("忽略"),
            )
        } else {
            (
                ns_string!("Choose an application to ignore from clipboard recording."),
                ns_string!("Ignore"),
            )
        };
        let _: () = msg_send![&*panel, setMessage: message];
        let _: () = msg_send![&*panel, setPrompt: prompt];
        let result_panel = panel.clone();
        let complete = Cell::new(Some(complete));
        let finish = RcBlock::new(move |response: isize| {
            let Some(complete) = complete.take() else {
                return;
            };
            let outcome = match response {
                1 => (|| {
                    let selected: Option<Retained<AnyObject>> = msg_send![&*result_panel, URL];
                    let selected = selected.ok_or_else(|| "clipboard_invalid_app".to_string())?;
                    let extension: Option<Retained<NSString>> =
                        msg_send![&*selected, pathExtension];
                    if !extension.is_some_and(|value| value.to_string().eq_ignore_ascii_case("app"))
                    {
                        return Err("clipboard_invalid_app".into());
                    }
                    let bundle: Option<Retained<AnyObject>> =
                        msg_send![class!(NSBundle), bundleWithURL: &*selected];
                    let bundle = bundle.ok_or_else(|| "clipboard_invalid_app".to_string())?;
                    let identifier: Option<Retained<NSString>> =
                        msg_send![&*bundle, bundleIdentifier];
                    let bundle_id = identifier
                        .ok_or_else(|| "clipboard_invalid_app".to_string())?
                        .to_string();
                    // Select by Bundle ID; retain no app path and launch no selected app.
                    let name = application_bundle_name(&bundle)
                        .or_else(|| {
                            let filename: Option<Retained<NSString>> =
                                msg_send![&*selected, lastPathComponent];
                            filename
                                .map(|value| value.to_string().trim_end_matches(".app").to_owned())
                        })
                        .unwrap_or_else(|| bundle_id.clone());
                    Ok(Some(crate::clipboard_preferences::ExcludedApp {
                        bundle_id,
                        name,
                        icon_data_url: None,
                    }))
                })(),
                0 => Ok(None),
                _ => Err("clipboard_manage_apps".into()),
            };
            complete(outcome);
        });
        let _: () =
            msg_send![&*panel, beginSheetModalForWindow: parent, completionHandler: &*finish];
    }
    Ok(())
}

pub(crate) fn pick_storage_directory(
    window: &tauri::Window,
    initial_dir: &std::path::Path,
    complete: impl FnOnce(Result<Option<std::path::PathBuf>, String>) + 'static,
) -> Result<(), String> {
    use std::cell::Cell;
    unsafe {
        let parent = window.ns_window().map_err(|_| "storage_dialog_failed")?;
        let parent = parent.cast::<AnyObject>();
        let visible: bool = msg_send![parent, isVisible];
        let sheet: *mut AnyObject = msg_send![parent, attachedSheet];
        if !visible || !sheet.is_null() {
            return Err("storage_dialog_failed".into());
        }
        let panel: Retained<AnyObject> = msg_send![class!(NSOpenPanel), openPanel];
        if let Some(dir_str) = initial_dir.to_str() {
            if initial_dir.is_dir() {
                let dir_url = NSURL::fileURLWithPath(&NSString::from_str(dir_str));
                let _: () = msg_send![&*panel, setDirectoryURL: &*dir_url];
            }
        }
        let _: () = msg_send![&*panel, setCanChooseFiles: false];
        let _: () = msg_send![&*panel, setCanChooseDirectories: true];
        let _: () = msg_send![&*panel, setCanCreateDirectories: true];
        let _: () = msg_send![&*panel, setAllowsMultipleSelection: false];
        let result_panel = panel.clone();
        let complete = Cell::new(Some(complete));
        let finish = RcBlock::new(move |response: isize| {
            let Some(complete) = complete.take() else {
                return;
            };
            complete(match response {
                1 => {
                    let url: Option<Retained<NSURL>> = msg_send![&*result_panel, URL];
                    url.and_then(|url| url.path())
                        .map(|path| Some(path.to_string().into()))
                        .ok_or_else(|| "storage_dialog_failed".into())
                }
                0 => Ok(None),
                _ => Err("storage_dialog_failed".into()),
            });
        });
        let _: () =
            msg_send![&*panel, beginSheetModalForWindow: parent, completionHandler: &*finish];
    }
    Ok(())
}

const HELPER_CONTAINERS: [&str; 7] = [
    "Frameworks",
    "Helpers",
    "XPCServices",
    "PlugIns",
    "Library",
    "SharedSupport",
    "MacOS",
];

fn canonical_app_bundle_path(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut app_ancestors: Vec<std::path::PathBuf> = Vec::new();
    for ancestor in path.ancestors() {
        if ancestor
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        {
            app_ancestors.push(ancestor.to_path_buf());
        }
    }
    if app_ancestors.is_empty() {
        return None;
    }
    let mut chosen = 0usize;
    for outer in 1..app_ancestors.len() {
        let Ok(relative) = app_ancestors[chosen].strip_prefix(&app_ancestors[outer]) else {
            continue;
        };
        let mut components = relative.components();
        let first = components.next().and_then(|c| c.as_os_str().to_str());
        let second = components.next().and_then(|c| c.as_os_str().to_str());
        if first == Some("Contents") && second.is_some_and(|dir| HELPER_CONTAINERS.contains(&dir)) {
            chosen = outer;
        }
    }
    Some(app_ancestors.swap_remove(chosen))
}

const APP_ICON_CACHE_MAX_BYTES: usize = 1024 * 1024;

#[derive(Clone)]
struct CachedAppPresentation {
    bundle_id: Option<String>,
    name: Option<String>,
    icon_png: Option<Vec<u8>>,
}

impl CachedAppPresentation {
    fn icon_data_url(&self) -> Option<String> {
        self.icon_png.as_deref().map(png_bytes_data_url)
    }
}

struct AppIconCache {
    entries: nami::sieve_cache::SieveCache<String, CachedAppPresentation>,
}

impl Default for AppIconCache {
    fn default() -> Self {
        Self {
            entries: nami::sieve_cache::SieveCache::new(
                APP_ICON_CACHE_MAX_ENTRIES,
                Some(APP_ICON_CACHE_MAX_BYTES),
            ),
        }
    }
}

impl AppIconCache {
    fn get(&mut self, key: &str) -> Option<CachedAppPresentation> {
        self.entries.get_cloned(key)
    }

    fn insert(&mut self, key: String, entry: CachedAppPresentation) {
        let ttl = if entry.icon_png.is_some() {
            APP_ICON_POSITIVE_TTL
        } else {
            APP_ICON_NEGATIVE_TTL
        };
        let bytes = entry.icon_png.as_ref().map_or(0, Vec::len);
        self.entries.insert(key, entry, bytes, Some(ttl));
    }

    fn prune_expired(&mut self) {
        self.entries.prune_expired();
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

static APP_ICON_CACHE: OnceLock<Mutex<AppIconCache>> = OnceLock::new();

fn app_icon_cache() -> &'static Mutex<AppIconCache> {
    APP_ICON_CACHE.get_or_init(|| Mutex::new(AppIconCache::default()))
}

unsafe fn bundle_metadata_at_path(path: &std::path::Path) -> (Option<String>, Option<String>) {
    let Some(path_str) = path.to_str() else {
        return (None, None);
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
    let bundle: Option<Retained<AnyObject>> = msg_send![class!(NSBundle), bundleWithURL: &*url];
    let Some(bundle) = bundle else {
        return (None, None);
    };
    let bundle_id: Option<Retained<NSString>> = msg_send![&*bundle, bundleIdentifier];
    let bundle_id = bundle_id
        .map(|value| value.to_string())
        .filter(|value| !value.trim().is_empty());
    let name = application_bundle_name(&bundle);
    (bundle_id, name)
}

unsafe fn workspace_bundle_path_for_id(
    workspace: *mut AnyObject,
    bundle_id: &str,
) -> Option<std::path::PathBuf> {
    let url: Option<Retained<AnyObject>> = msg_send![
        workspace,
        URLForApplicationWithBundleIdentifier: &*NSString::from_str(bundle_id)
    ];
    let path: Option<Retained<NSString>> = url.and_then(|url| msg_send![&*url, path]);
    path.map(|value| std::path::PathBuf::from(value.to_string()))
}

unsafe fn running_app_for_bundle_id(bundle_id: &str) -> Option<Retained<AnyObject>> {
    let apps: Option<Retained<NSArray<AnyObject>>> = msg_send![
        class!(NSRunningApplication),
        runningApplicationsWithBundleIdentifier: &*NSString::from_str(bundle_id)
    ];
    apps?.firstObject()
}

fn lookup_bundle_presentation(bundle_id: &str) -> Option<CachedAppPresentation> {
    if bundle_id.trim().is_empty() {
        return None;
    }
    let cache_key = format!("bundle:{bundle_id}");
    if let Some(cached) = nami::lock_or_recover(app_icon_cache()).get(&cache_key) {
        return (cached.name.is_some() || cached.icon_png.is_some()).then_some(cached);
    }
    let entry = objc2::rc::autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let workspace_path = workspace_bundle_path_for_id(workspace, bundle_id);
        let live_app = if workspace_path.is_none() {
            running_app_for_bundle_id(bundle_id)
        } else {
            None
        };
        let raw_path = workspace_path.or_else(|| {
            let app = live_app.as_deref()?;
            let url: Option<Retained<NSURL>> = msg_send![app, bundleURL];
            url.and_then(|u| u.path())
                .map(|p| std::path::PathBuf::from(p.to_string()))
        });
        let canonical_path = raw_path
            .as_deref()
            .and_then(canonical_app_bundle_path)
            .or(raw_path);
        let (canonical_id, bundle_name) = canonical_path
            .as_deref()
            .map(|path| bundle_metadata_at_path(path))
            .unwrap_or((None, None));
        let name = bundle_name.or_else(|| {
            let app = live_app.as_deref()?;
            let localized: Option<Retained<NSString>> = msg_send![app, localizedName];
            localized
                .map(|value| value.to_string())
                .filter(|value| !value.trim().is_empty())
        });
        let icon_png = canonical_path
            .as_deref()
            .and_then(|path| path.to_str())
            .and_then(|path| application_thumbnail_png(workspace, &NSString::from_str(path)))
            .or_else(|| {
                let app = live_app.as_deref()?;
                let icon: Option<Retained<AnyObject>> = msg_send![app, icon];
                icon.as_deref()
                    .and_then(|icon| render_icon_png(icon, APP_ICON_SIZE))
            });
        CachedAppPresentation {
            bundle_id: canonical_id.or_else(|| Some(bundle_id.to_owned())),
            name,
            icon_png,
        }
    });
    let found = entry.name.is_some() || entry.icon_png.is_some();
    nami::lock_or_recover(app_icon_cache()).insert(cache_key, entry.clone());
    found.then_some(entry)
}

fn app_info_for_bundle_id_with_id(bundle_id: &str) -> Option<(Option<String>, serde_json::Value)> {
    let entry = lookup_bundle_presentation(bundle_id)?;
    let resolved_id = entry
        .bundle_id
        .clone()
        .unwrap_or_else(|| bundle_id.to_owned());
    if resolved_id == NAMI_BUNDLE_ID {
        return None;
    }
    let icon_data_url = entry.icon_data_url().or_else(generic_app_icon_data_url);
    let name = entry.name.unwrap_or_else(|| resolved_id.clone());
    Some((
        Some(resolved_id.clone()),
        serde_json::json!({
            "bundleId": resolved_id,
            "name": name,
            "iconDataUrl": icon_data_url,
        }),
    ))
}

fn universal_clipboard_app_info() -> serde_json::Value {
    let icon_data_url = lookup_bundle_presentation(UNIVERSAL_CLIPBOARD_BUNDLE_ID)
        .and_then(|entry| entry.icon_data_url())
        .or_else(generic_app_icon_data_url);
    serde_json::json!({
        "bundleId": UNIVERSAL_CLIPBOARD_BUNDLE_ID,
        "name": "Universal Clipboard",
        "iconDataUrl": icon_data_url,
    })
}

fn resolve_snapshot_app_info(
    snapshot: &AppSnapshot,
    live_app: Option<&AnyObject>,
) -> (Option<String>, Option<serde_json::Value>) {
    objc2::rc::autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let raw_bundle_path = snapshot
            .bundle_path
            .as_deref()
            .map(std::path::PathBuf::from);
        let canonical_from_bundle = raw_bundle_path
            .as_deref()
            .and_then(canonical_app_bundle_path);
        let canonical_from_exec = snapshot
            .executable_path
            .as_deref()
            .map(std::path::Path::new)
            .and_then(canonical_app_bundle_path);
        let climbed_helper = match (&raw_bundle_path, &canonical_from_bundle) {
            (Some(raw), Some(canon)) => raw != canon,
            _ => false,
        };
        let mut canonical_path = canonical_from_bundle.or(canonical_from_exec);
        if canonical_path.is_none() {
            if let Some(bundle_id) = snapshot.bundle_id.as_deref() {
                let ws_path = workspace_bundle_path_for_id(workspace, bundle_id);
                canonical_path = ws_path
                    .as_deref()
                    .and_then(canonical_app_bundle_path)
                    .or(ws_path);
            }
        }
        let (outer_bundle_id, outer_name) = canonical_path
            .as_deref()
            .map(|path| bundle_metadata_at_path(path))
            .unwrap_or((None, None));
        let bundle_id = if climbed_helper {
            outer_bundle_id.or_else(|| snapshot.bundle_id.clone())
        } else {
            snapshot.bundle_id.clone().or(outer_bundle_id)
        };
        if bundle_id.as_deref() == Some(NAMI_BUNDLE_ID) {
            return (Some(NAMI_BUNDLE_ID.to_owned()), None);
        }
        let name = if climbed_helper {
            outer_name.or_else(|| snapshot.name.clone())
        } else {
            snapshot.name.clone().or(outer_name)
        }
        .or_else(|| {
            canonical_path
                .as_deref()
                .and_then(|path| path.file_stem())
                .and_then(|stem| stem.to_str())
                .filter(|stem| !stem.trim().is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            snapshot
                .executable_path
                .as_deref()
                .and_then(|path| std::path::Path::new(path).file_stem())
                .and_then(|stem| stem.to_str())
                .filter(|stem| !stem.trim().is_empty())
                .map(str::to_owned)
        })
        .or_else(|| bundle_id.clone());

        let Some(name) = name else {
            return (bundle_id, None);
        };

        let cache_key = bundle_id
            .as_deref()
            .map(|id| format!("bundle:{id}"))
            .or_else(|| {
                canonical_path
                    .as_deref()
                    .and_then(|p| p.to_str())
                    .map(|p| format!("path:{p}"))
            });
        let cached_icon = cache_key
            .as_deref()
            .and_then(|key| nami::lock_or_recover(app_icon_cache()).get(key))
            .and_then(|entry| entry.icon_data_url());

        let icon_data_url = cached_icon
            .or_else(|| {
                let icon_png = canonical_path
                    .as_deref()
                    .and_then(|path| path.to_str())
                    .and_then(|path| {
                        application_thumbnail_png(workspace, &NSString::from_str(path))
                    })
                    .or_else(|| {
                        let id = bundle_id.as_deref()?;
                        let ws_path = workspace_bundle_path_for_id(workspace, id)?;
                        let path_str = ws_path.to_str()?;
                        application_thumbnail_png(workspace, &NSString::from_str(path_str))
                    })
                    .or_else(|| {
                        let app = live_app?;
                        let icon: Option<Retained<AnyObject>> = msg_send![app, icon];
                        icon.as_deref()
                            .and_then(|icon| render_icon_png(icon, APP_ICON_SIZE))
                    })
                    .or_else(|| {
                        let exec_path = snapshot.executable_path.as_deref()?;
                        application_thumbnail_png(workspace, &NSString::from_str(exec_path))
                    });
                let data_url = icon_png.as_deref().map(png_bytes_data_url);
                if let Some(key) = cache_key {
                    nami::lock_or_recover(app_icon_cache()).insert(
                        key,
                        CachedAppPresentation {
                            bundle_id: bundle_id.clone(),
                            name: Some(name.clone()),
                            icon_png,
                        },
                    );
                }
                data_url
            })
            .or_else(generic_app_icon_data_url);

        let mut payload = serde_json::Map::new();
        if let Some(id) = &bundle_id {
            payload.insert("bundleId".into(), serde_json::Value::String(id.clone()));
        }
        payload.insert("name".into(), serde_json::Value::String(name));
        payload.insert(
            "iconDataUrl".into(),
            icon_data_url.map_or(serde_json::Value::Null, serde_json::Value::String),
        );
        (bundle_id, Some(serde_json::Value::Object(payload)))
    })
}

pub fn target_app_info(target: Target) -> Option<serde_json::Value> {
    unsafe {
        let application = running(target)?;
        let snapshot = app_snapshot(&application);
        resolve_snapshot_app_info(&snapshot, Some(&application)).1
    }
}

pub fn secure_input() -> bool {
    unsafe { IsSecureEventInputEnabled() }
}

pub fn request_accessibility() -> bool {
    let trusted = unsafe {
        let key = kAXTrustedCheckOptionPrompt;
        let value = kCFBooleanTrue;
        let options = CFDictionaryCreate(
            std::ptr::null(),
            &key,
            &value,
            1,
            std::ptr::null(),
            std::ptr::null(),
        );
        if options.is_null() {
            return false;
        }
        let trusted = AXIsProcessTrustedWithOptions(options);
        CFRelease(options);
        trusted
    };
    #[cfg(not(feature = "ui-tests"))]
    if !trusted {
        unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if let Some(url) = NSURL::URLWithString(ns_string!(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            )) {
                let _: bool = msg_send![workspace, openURL: &*url];
            }
        }
    }
    trusted
}

pub fn request_screen_recording(open_settings_if_denied: bool) -> bool {
    let granted = unsafe { CGRequestScreenCaptureAccess() };
    if !granted && open_settings_if_denied {
        unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if let Some(url) = NSURL::URLWithString(ns_string!(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            )) {
                let _: bool = msg_send![workspace, openURL: &*url];
            }
        }
    }
    granted
}

pub fn request_full_disk_access() -> bool {
    let granted = full_disk_access();
    #[cfg(not(feature = "ui-tests"))]
    if !granted {
        unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if let Some(url) = NSURL::URLWithString(ns_string!(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
            )) {
                let _: bool = msg_send![workspace, openURL: &*url];
            }
        }
    }
    granted
}

// Native UI fixtures never read or replace the user's general pasteboard.
pub(super) unsafe fn runtime_pasteboard() -> *mut AnyObject {
    #[cfg(feature = "ui-tests")]
    {
        msg_send![class!(NSPasteboard), pasteboardWithName: ns_string!("dev.local.nami.ui-tests.runtime")]
    }
    #[cfg(not(feature = "ui-tests"))]
    {
        msg_send![class!(NSPasteboard), generalPasteboard]
    }
}

pub fn clipboard_version() -> i64 {
    objc2::rc::autoreleasepool(|_| unsafe {
        let board = runtime_pasteboard();
        let count: isize = msg_send![board, changeCount];
        count as i64
    })
}

pub fn write_text(text: &str) -> Result<i64, (&'static str, Option<i64>)> {
    unsafe {
        let board = runtime_pasteboard();
        let text = NSString::from_str(text);
        let owned_version: isize = msg_send![board, clearContents];
        let success: bool =
            msg_send![board, setString: &*text, forType: ns_string!("public.utf8-plain-text")];
        if !success {
            Err(("clipboard_write", None))
        } else if clipboard_version() != owned_version as i64 {
            Err(("clipboard_changed", Some(owned_version as i64)))
        } else {
            Ok(owned_version as i64)
        }
    }
}

// Command down, V down, V up, Command up. Flags match a physical Cmd+V.
fn paste_chord() -> [(u16, bool, u64); 4] {
    const COMMAND: u64 = 1 << 20;
    [
        (0x37, true, COMMAND),
        (0x09, true, COMMAND),
        (0x09, false, COMMAND),
        (0x37, false, 0),
    ]
}

pub fn paste_keys_down(target: Target, expected_version: i64) -> Result<(), &'static str> {
    if !accessibility() {
        return Err("permission_required");
    }
    if !target_focused(target) {
        return Err("target_unavailable");
    }
    if clipboard_version() != expected_version {
        return Err("clipboard_changed");
    }
    #[cfg(feature = "ui-tests")]
    if std::env::var_os("NAMI_UI_TEST_REPORT").is_some()
        && std::env::var("NAMI_UI_TEST_CASE").as_deref() == Ok("cross-app")
        && (std::env::var("NAMI_UI_TEST_CROSS_APP").as_deref() != Ok("full")
            || target_bundle_id(target).as_deref() != Some("dev.local.nami.cross-app-fixture"))
    {
        return Err("cross_app_test_paste_not_enabled");
    }
    let chord = paste_chord();
    // Session tap, not the process id: a V event posted only to the pid never
    // becomes the composer paste event. Keyup is a separate call so the main
    // thread can return during the gap.
    post_chord([chord[0], chord[1]])
}

pub fn paste_keys_up() -> Result<(), &'static str> {
    let chord = paste_chord();
    post_chord([chord[2], chord[3]])
}

fn post_chord(steps: [(u16, bool, u64); 2]) -> Result<(), &'static str> {
    unsafe {
        // HID system state, so the chord is a user key rather than a private event.
        let source = CGEventSourceCreate(1);
        let mut events = [std::ptr::null_mut(); 2];
        for (index, (key, down, flags)) in steps.into_iter().enumerate() {
            let event = CGEventCreateKeyboardEvent(source, key, down);
            if event.is_null() {
                release_events(&events);
                if !source.is_null() {
                    CFRelease(source);
                }
                return Err("event_creation");
            }
            CGEventSetFlags(event, flags);
            events[index] = event;
        }
        if !source.is_null() {
            CFRelease(source);
        }
        for event in events {
            CGEventPost(2, event);
        }
        release_events(&events);
    }
    Ok(())
}

unsafe fn release_events(events: &[*mut c_void; 2]) {
    for event in events {
        if !event.is_null() {
            CFRelease(*event);
        }
    }
}

/// Pointer position in global screen points, measured from the top-left corner of the main display.
#[cfg(feature = "ui-tests")]
pub fn test_pointer_location() -> Result<(f64, f64), String> {
    unsafe {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return Err("pointer_location".into());
        }
        let point = CGEventGetLocation(event);
        CFRelease(event);
        Ok((point.x, point.y))
    }
}

/// Posts a real pointer move to the HID tap, so the view under it sees the hover a user's move produces.
#[cfg(feature = "ui-tests")]
pub fn test_move_pointer(x: f64, y: f64) -> Result<(), String> {
    unsafe {
        // HID system state, so the move is a user event rather than a private one.
        let source = CGEventSourceCreate(1);
        // kCGEventMouseMoved with kCGMouseButtonLeft.
        let event = CGEventCreateMouseEvent(source, 5, NSPoint::new(x, y), 0);
        if !source.is_null() {
            CFRelease(source);
        }
        if event.is_null() {
            return Err("pointer_move".into());
        }
        // Only the HID tap moves the pointer; the annotated tap that carries key chords does not.
        CGEventPost(0, event);
        CFRelease(event);
    }
    // The window server drops the event when the process is not trusted: never report a move that did not happen.
    for _ in 0..50 {
        if test_pointer_location()
            .is_ok_and(|(now_x, now_y)| (now_x - x).abs() < 1.0 && (now_y - y).abs() < 1.0)
        {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Err(match test_pointer_location() {
        Ok((now_x, now_y)) => format!("pointer_move: ({now_x}, {now_y}) instead of ({x}, {y})"),
        Err(error) => format!("pointer_move: {error} instead of ({x}, {y})"),
    })
}

const MAX_FILE_ICON_CACHE_ENTRIES: usize = 64;
const MAX_FILE_ICON_CACHE_BYTES: usize = 4 * 1024 * 1024;
const MAX_FILE_ICON_EXT_CACHE_ENTRIES: usize = 32;
const MAX_FILE_ICON_EXT_CACHE_BYTES: usize = 1024 * 1024;

/// Common text/code/config extensions whose macOS `NSWorkspace` icons are pure UTType icons
/// without per-file thumbnails; routing them through `by_ext` avoids redundant `stat()`,
/// CoreGraphics rasterization, and duplicated Base64 entries across hundreds of files.
fn is_uttype_only_extension(ext: &str) -> bool {
    matches!(
        ext,
        "txt"
            | "md"
            | "markdown"
            | "json"
            | "jsonl"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "csv"
            | "tsv"
            | "log"
            | "ini"
            | "conf"
            | "cfg"
            | "env"
            | "lock"
            | "rs"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "css"
            | "scss"
            | "less"
            | "html"
            | "htm"
            | "py"
            | "sh"
            | "zsh"
            | "bash"
            | "sql"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "hpp"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "rb"
            | "php"
    )
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct FileIconCacheKey {
    path: String,
    exists: bool,
    is_dir: bool,
    len: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
}

struct FileIconCache {
    entries: nami::sieve_cache::SieveCache<FileIconCacheKey, Option<String>>,
    by_ext: nami::sieve_cache::SieveCache<String, Option<String>>,
}

impl Default for FileIconCache {
    fn default() -> Self {
        Self {
            entries: nami::sieve_cache::SieveCache::new(
                MAX_FILE_ICON_CACHE_ENTRIES,
                Some(MAX_FILE_ICON_CACHE_BYTES),
            ),
            by_ext: nami::sieve_cache::SieveCache::new(
                MAX_FILE_ICON_EXT_CACHE_ENTRIES,
                Some(MAX_FILE_ICON_EXT_CACHE_BYTES),
            ),
        }
    }
}

fn file_icon_cache() -> &'static Mutex<FileIconCache> {
    static CACHE: OnceLock<Mutex<FileIconCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(FileIconCache::default()))
}

pub(crate) fn clear_icon_caches() {
    nami::lock_or_recover(app_icon_cache()).clear();
    let mut file_icons = nami::lock_or_recover(file_icon_cache());
    file_icons.entries.clear();
    file_icons.by_ext.clear();
}

pub(crate) fn trim_icon_caches_idle() {
    nami::lock_or_recover(app_icon_cache()).prune_expired();
    let mut file_icons = nami::lock_or_recover(file_icon_cache());
    file_icons.entries.clear();
    file_icons.by_ext.clear();
}

pub(crate) fn clear_url_cache() {
    unsafe {
        let cache: *mut AnyObject = msg_send![class!(NSURLCache), sharedURLCache];
        if !cache.is_null() {
            let _: () = msg_send![cache, removeAllCachedResponses];
        }
    }
}

pub(crate) unsafe fn tune_webview_instance(wkwebview: *mut AnyObject) {
    if wkwebview.is_null() {
        return;
    }
    if msg_send![wkwebview, respondsToSelector: objc2::sel!(_setCanUseCredentialStorage:)] {
        let _: () = msg_send![wkwebview, _setCanUseCredentialStorage: false];
    }
    if msg_send![wkwebview, respondsToSelector: objc2::sel!(_setWantsMediaPlaybackControlsView:)] {
        let _: () = msg_send![wkwebview, _setWantsMediaPlaybackControlsView: false];
    }
}

pub(crate) unsafe fn clear_webview_back_forward_cache(wkwebview: *mut AnyObject) {
    if wkwebview.is_null() {
        return;
    }
    if msg_send![wkwebview, respondsToSelector: objc2::sel!(_clearBackForwardCache)] {
        let _: () = msg_send![wkwebview, _clearBackForwardCache];
    }
}

pub(crate) unsafe fn purge_webview_memory_cache(wkwebview: *mut AnyObject) {
    if wkwebview.is_null() {
        return;
    }
    clear_webview_back_forward_cache(wkwebview);
    let config: *mut AnyObject = msg_send![wkwebview, configuration];
    if config.is_null() {
        return;
    }
    let pool: *mut AnyObject = msg_send![config, processPool];
    if !pool.is_null() {
        if msg_send![pool, respondsToSelector: objc2::sel!(_clearWebProcessCache)] {
            let _: () = msg_send![pool, _clearWebProcessCache];
        }
        if msg_send![
            pool,
            respondsToSelector: objc2::sel!(_garbageCollectJavaScriptObjectsForTesting)
        ] {
            let _: () = msg_send![pool, _garbageCollectJavaScriptObjectsForTesting];
        }
    }
    let data_store: *mut AnyObject = msg_send![config, websiteDataStore];
    if data_store.is_null() {
        return;
    }
    let types: Retained<AnyObject> = if msg_send![
        class!(WKWebsiteDataStore),
        respondsToSelector: objc2::sel!(allWebsiteDataTypes)
    ] {
        msg_send![class!(WKWebsiteDataStore), allWebsiteDataTypes]
    } else {
        let memory_cache_type = ns_string!("WKWebsiteDataTypeMemoryCache");
        msg_send![class!(NSSet), setWithObject: memory_cache_type]
    };
    let distant_past: Retained<AnyObject> = msg_send![class!(NSDate), distantPast];
    let noop = RcBlock::new(|| {});
    let _: () = msg_send![
        data_store,
        removeDataOfTypes: &*types,
        modifiedSince: &*distant_past,
        completionHandler: &*noop
    ];
}

fn file_icon_cache_key(path: &str, exists: bool, is_dir: bool) -> FileIconCacheKey {
    let (len, mtime_secs, mtime_nanos) = if exists {
        std::fs::metadata(path)
            .ok()
            .map(|meta| {
                let (secs, nanos) = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
                (meta.len(), secs, nanos)
            })
            .unwrap_or((0, 0, 0))
    } else {
        (0, 0, 0)
    };
    FileIconCacheKey {
        path: path.to_owned(),
        exists,
        is_dir,
        len,
        mtime_secs,
        mtime_nanos,
    }
}

pub fn file_icon_data_url_for_extension(extension: &str, is_dir: bool) -> Option<String> {
    if is_dir {
        return folder_icon_data_url();
    }
    let ext = extension
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if let Some(hit) = nami::lock_or_recover(file_icon_cache())
        .by_ext
        .get_cloned(&ext)
    {
        return hit;
    }
    let rendered = objc2::rc::autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let ut_type: Option<Retained<AnyObject>> = if ext.is_empty() {
            msg_send![class!(UTType), typeWithIdentifier: ns_string!("public.data")]
        } else {
            let ns_ext = NSString::from_str(&ext);
            msg_send![class!(UTType), typeWithFilenameExtension: &*ns_ext]
        };
        let ut_type = ut_type
            .or_else(|| msg_send![class!(UTType), typeWithIdentifier: ns_string!("public.data")])?;
        let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForContentType: &*ut_type];
        let icon = icon?;
        render_icon_png(&icon, FILE_ICON_SIZE)
            .as_deref()
            .map(png_bytes_data_url)
    });
    let bytes = rendered.as_ref().map_or(0, String::len);
    nami::lock_or_recover(file_icon_cache())
        .by_ext
        .insert(ext, rendered.clone(), bytes, None);
    rendered
}

// NSWorkspace file icons may be queried on a worker; no window/view API is touched.
pub fn file_icon_data_url(path: &str, exists: bool, is_dir: bool) -> Option<String> {
    if !exists && is_dir {
        return folder_icon_data_url();
    }
    if !exists {
        let ext = std::path::Path::new(path)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        return file_icon_data_url_for_extension(ext, false);
    }
    if !is_dir {
        if let Some(ext) = std::path::Path::new(path)
            .extension()
            .and_then(|value| value.to_str())
        {
            if ext.is_ascii() && ext.len() <= 8 {
                let mut buf = [0u8; 8];
                for (dst, src) in buf.iter_mut().zip(ext.bytes()) {
                    *dst = src.to_ascii_lowercase();
                }
                if let Ok(lower) = std::str::from_utf8(&buf[..ext.len()]) {
                    if is_uttype_only_extension(lower) {
                        return file_icon_data_url_for_extension(lower, false);
                    }
                }
            }
        }
    }
    let is_dataless = match std::fs::symlink_metadata(path) {
        Ok(meta) if nami::clipboard::is_dataless_file(&meta) => true,
        Ok(meta) if meta.file_type().is_symlink() => std::fs::metadata(path)
            .ok()
            .is_some_and(|target| nami::clipboard::is_dataless_file(&target)),
        _ => false,
    };
    if is_dataless {
        if is_dir {
            return folder_icon_data_url();
        }
        let ext = std::path::Path::new(path)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        return file_icon_data_url_for_extension(ext, false);
    }
    let key = file_icon_cache_key(path, exists, is_dir);
    if let Some(hit) = nami::lock_or_recover(file_icon_cache())
        .entries
        .get_cloned(&key)
    {
        return hit;
    }
    let rendered = objc2::rc::autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let ns_path = NSString::from_str(path);
        file_thumbnail(workspace, &ns_path).or_else(|| {
            let tiff = file_icon_tiff(workspace, &ns_path)?;
            super::clipboard_image_preview(tiff.as_bytes_unchecked(), FILE_ICON_SIZE as u32)
                .ok()
                .as_deref()
                .map(png_bytes_data_url)
        })
    });
    let bytes = rendered.as_ref().map_or(0, String::len);
    nami::lock_or_recover(file_icon_cache())
        .entries
        .insert(key, rendered.clone(), bytes, None);
    rendered
}

fn folder_icon_data_url() -> Option<String> {
    static FOLDER_ICON: OnceLock<Option<String>> = OnceLock::new();
    FOLDER_ICON
        .get_or_init(|| {
            objc2::rc::autoreleasepool(|_| unsafe {
                let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
                let ut_type: Option<Retained<AnyObject>> =
                    msg_send![class!(UTType), typeWithIdentifier: ns_string!("public.folder")];
                let ut_type = ut_type?;
                let icon: Option<Retained<AnyObject>> =
                    msg_send![workspace, iconForContentType: &*ut_type];
                let icon = icon?;
                render_icon_png(&icon, FILE_ICON_SIZE)
                    .as_deref()
                    .map(png_bytes_data_url)
                    .or_else(|| {
                        let tiff: Option<Retained<NSData>> = msg_send![&*icon, TIFFRepresentation];
                        super::clipboard_image_preview(
                            tiff?.as_bytes_unchecked(),
                            FILE_ICON_SIZE as u32,
                        )
                        .ok()
                        .as_deref()
                        .map(png_bytes_data_url)
                    })
            })
        })
        .clone()
}

fn generic_app_icon_png() -> Option<Vec<u8>> {
    static GENERIC_APP_ICON: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    GENERIC_APP_ICON
        .get_or_init(|| {
            objc2::rc::autoreleasepool(|_| unsafe {
                let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
                let ut_type: Option<Retained<AnyObject>> = msg_send![
                    class!(UTType),
                    typeWithIdentifier: ns_string!("com.apple.application-bundle")
                ];
                let ut_type = ut_type?;
                let icon: Option<Retained<AnyObject>> =
                    msg_send![workspace, iconForContentType: &*ut_type];
                let icon = icon?;
                render_icon_png(&icon, APP_ICON_SIZE)
            })
        })
        .clone()
}

fn generic_app_icon_data_url() -> Option<String> {
    static GENERIC_APP_ICON_DATA_URL: OnceLock<Option<String>> = OnceLock::new();
    GENERIC_APP_ICON_DATA_URL
        .get_or_init(|| generic_app_icon_png().as_deref().map(png_bytes_data_url))
        .clone()
}

pub(crate) fn application_presentation(
    bundle_id: &str,
) -> Option<(Option<String>, Option<String>)> {
    let entry = lookup_bundle_presentation(bundle_id)?;
    let data_url = entry.icon_data_url();
    Some((entry.name, data_url))
}

pub(crate) fn application_icon_png(bundle_id: &str) -> Option<Vec<u8>> {
    if bundle_id.trim().is_empty() || bundle_id == NAMI_BUNDLE_ID {
        return None;
    }
    lookup_bundle_presentation(bundle_id)
        .and_then(|entry| entry.icon_png)
        .or_else(generic_app_icon_png)
}

pub(crate) fn application_icon_data_url(bundle_id: &str) -> Option<String> {
    if bundle_id.trim().is_empty() || bundle_id == NAMI_BUNDLE_ID {
        return None;
    }
    lookup_bundle_presentation(bundle_id)
        .and_then(|entry| entry.icon_data_url())
        .or_else(generic_app_icon_data_url)
}

unsafe fn application_bundle_name(bundle: &AnyObject) -> Option<String> {
    [
        ns_string!("CFBundleDisplayName"),
        ns_string!("CFBundleName"),
    ]
    .into_iter()
    .find_map(|key| {
        let value: Option<Retained<AnyObject>> = msg_send![bundle, objectForInfoDictionaryKey: key];
        let name = value?.downcast::<NSString>().ok()?.to_string();
        (!name.trim().is_empty() && name.len() <= 512).then_some(name)
    })
}

unsafe fn application_thumbnail_png(workspace: *mut AnyObject, path: &NSString) -> Option<Vec<u8>> {
    let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForFile: path];
    let icon = icon?;
    render_icon_png(&icon, APP_ICON_SIZE)
}

unsafe fn file_thumbnail(workspace: *mut AnyObject, path: &NSString) -> Option<String> {
    let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForFile: path];
    let icon = icon?;
    render_icon_png(&icon, FILE_ICON_SIZE)
        .as_deref()
        .map(png_bytes_data_url)
}

unsafe fn render_icon_png(icon: &AnyObject, px: usize) -> Option<Vec<u8>> {
    // Primary path: render NSImage into a fixed-size RGBA8 NSBitmapImageRep via NSGraphicsContext.
    // Works reliably for IconServices, Asset Catalog, modern .icon bundles, and NSRunningApplication.icon.
    let alloc: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
    let bitmap: Option<Retained<AnyObject>> = msg_send![
        alloc,
        initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
        pixelsWide: px as isize,
        pixelsHigh: px as isize,
        bitsPerSample: 8isize,
        samplesPerPixel: 4isize,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: ns_string!("NSCalibratedRGBColorSpace"),
        bytesPerRow: 0isize,
        bitsPerPixel: 0isize
    ];
    if let Some(bitmap) = bitmap {
        let size = NSSize::new(px as f64, px as f64);
        let _: () = msg_send![&*bitmap, setSize: size];
        let ctx: Option<Retained<AnyObject>> = msg_send![
            class!(NSGraphicsContext),
            graphicsContextWithBitmapImageRep: &*bitmap
        ];
        if let Some(ctx) = ctx {
            let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*ctx];
            // NSImageInterpolationHigh = 3
            let _: () = msg_send![&*ctx, setImageInterpolation: 3usize];
            let dst = NSRect::new(NSPoint::new(0.0, 0.0), size);
            let src = NSRect::ZERO;
            // NSCompositingOperationCopy = 1
            let _: () = msg_send![
                icon,
                drawInRect: dst,
                fromRect: src,
                operation: 1usize,
                fraction: 1.0f64
            ];
            let _: () = msg_send![&*ctx, flushGraphics];
            let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
            if let Some(png) = bitmap_png(&bitmap) {
                let bytes = png.as_bytes_unchecked();
                if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                    return Some(bytes.to_vec());
                }
            }
        }
    }
    // Fallback path: CGImageForProposedRect + ImageIO thumbnail resize.
    let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(px as f64, px as f64));
    let image: *const c_void = msg_send![icon, CGImageForProposedRect: &mut rect as *mut NSRect,
        context: std::ptr::null::<AnyObject>(), hints: std::ptr::null::<AnyObject>()];
    if image.is_null() {
        return None;
    }
    let bitmap: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
    let bitmap: Option<Retained<AnyObject>> = msg_send![bitmap, initWithCGImage: image];
    let png = bitmap_png(&*bitmap?)?;
    super::clipboard_image_preview(png.as_bytes_unchecked(), px as u32).ok()
}

unsafe fn file_icon_tiff(workspace: *mut AnyObject, path: &NSString) -> Option<Retained<NSData>> {
    let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForFile: path];
    msg_send![&*icon?, TIFFRepresentation]
}

unsafe fn bitmap_png(bitmap: &AnyObject) -> Option<Retained<NSData>> {
    let properties: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
    msg_send![bitmap, representationUsingType: 4usize, properties: properties]
}

fn png_bytes_data_url(bytes: &[u8]) -> String {
    png_data_url(&NSData::with_bytes(bytes))
}

fn png_data_url(data: &NSData) -> String {
    let encoded: Retained<NSString> =
        unsafe { msg_send![data, base64EncodedStringWithOptions: 0usize] };
    format!("data:image/png;base64,{encoded}")
}

unsafe fn primary_screen_height() -> Option<f64> {
    let screens: Option<Retained<NSArray<AnyObject>>> = msg_send![class!(NSScreen), screens];
    let screens = screens?;
    let first = screens.firstObject()?;
    let frame: NSRect = msg_send![&*first, frame];
    (frame.size.height > 0.0).then_some(frame.size.height)
}

unsafe fn screen_visible_frame_for_point(
    point: Option<NSPoint>,
) -> Option<nami::model::ScreenRect> {
    let screens: Option<Retained<NSArray<AnyObject>>> = msg_send![class!(NSScreen), screens];
    let to_rect = |rect: NSRect| nami::model::ScreenRect {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    };
    if let (Some(point), Some(screens)) = (point, &screens) {
        for index in 0..screens.count() {
            let screen = screens.objectAtIndex(index);
            let frame: NSRect = msg_send![&*screen, frame];
            if point.x >= frame.origin.x
                && point.x <= frame.origin.x + frame.size.width
                && point.y >= frame.origin.y
                && point.y <= frame.origin.y + frame.size.height
            {
                let visible: NSRect = msg_send![&*screen, visibleFrame];
                return Some(to_rect(visible));
            }
        }
    }
    let main: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), mainScreen];
    if let Some(main) = main {
        let visible: NSRect = msg_send![&*main, visibleFrame];
        return Some(to_rect(visible));
    }
    screens.and_then(|screens| {
        screens.firstObject().map(|screen| {
            let visible: NSRect = msg_send![&*screen, visibleFrame];
            to_rect(visible)
        })
    })
}

unsafe fn focused_caret_rect() -> Option<nami::model::ScreenRect> {
    const K_AX_VALUE_CGPOINT_TYPE: i32 = 1;
    const K_AX_VALUE_CGSIZE_TYPE: i32 = 2;
    const K_AX_VALUE_CGRECT_TYPE: i32 = 3;

    if !AXIsProcessTrusted() {
        return None;
    }
    let primary_height = primary_screen_height()?;
    let system = AXUIElementCreateSystemWide();
    if system.is_null() {
        return None;
    }
    let _ = AXUIElementSetMessagingTimeout(system, 0.08);
    let mut focused: *const c_void = std::ptr::null();
    let status = AXUIElementCopyAttributeValue(
        system,
        (ns_string!("AXFocusedUIElement") as *const NSString).cast(),
        &mut focused,
    );
    CFRelease(system);
    if status != 0 || focused.is_null() {
        return None;
    }
    let _ = AXUIElementSetMessagingTimeout(focused, 0.08);

    let mut range: *const c_void = std::ptr::null();
    let range_ok = AXUIElementCopyAttributeValue(
        focused,
        (ns_string!("AXSelectedTextRange") as *const NSString).cast(),
        &mut range,
    ) == 0
        && !range.is_null();

    let mut cg_rect: Option<NSRect> = None;
    if range_ok {
        let mut bounds_val: *const c_void = std::ptr::null();
        let bounds_ok = AXUIElementCopyParameterizedAttributeValue(
            focused,
            (ns_string!("AXBoundsForRange") as *const NSString).cast(),
            range,
            &mut bounds_val,
        ) == 0
            && !bounds_val.is_null();
        CFRelease(range);
        if bounds_ok {
            let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
            if AXValueGetValue(
                bounds_val,
                K_AX_VALUE_CGRECT_TYPE,
                (&mut rect as *mut NSRect).cast(),
            ) && rect.size.height > 0.0
                && rect.origin.x.is_finite()
                && rect.origin.y.is_finite()
            {
                cg_rect = Some(rect);
            }
            CFRelease(bounds_val);
        }
    }

    if cg_rect.is_none() {
        // Fallback for compact single-line inputs that expose AXPosition/AXSize without range bounds.
        let mut pos_val: *const c_void = std::ptr::null();
        let mut size_val: *const c_void = std::ptr::null();
        let pos_ok = AXUIElementCopyAttributeValue(
            focused,
            (ns_string!("AXPosition") as *const NSString).cast(),
            &mut pos_val,
        ) == 0
            && !pos_val.is_null();
        let size_ok = AXUIElementCopyAttributeValue(
            focused,
            (ns_string!("AXSize") as *const NSString).cast(),
            &mut size_val,
        ) == 0
            && !size_val.is_null();
        if pos_ok && size_ok {
            let mut pos = NSPoint::new(0.0, 0.0);
            let mut size = NSSize::new(0.0, 0.0);
            if AXValueGetValue(
                pos_val,
                K_AX_VALUE_CGPOINT_TYPE,
                (&mut pos as *mut NSPoint).cast(),
            ) && AXValueGetValue(
                size_val,
                K_AX_VALUE_CGSIZE_TYPE,
                (&mut size as *mut NSSize).cast(),
            ) && size.height > 0.0
                && size.height <= 64.0
                && pos.x.is_finite()
                && pos.y.is_finite()
            {
                cg_rect = Some(NSRect::new(pos, size));
            }
        }
        if !pos_val.is_null() {
            CFRelease(pos_val);
        }
        if !size_val.is_null() {
            CFRelease(size_val);
        }
    }

    CFRelease(focused);
    let rect = cg_rect?;
    // Convert CoreGraphics global coordinates (origin at primary screen top-left, y down)
    // to AppKit global coordinates (origin at primary screen bottom-left, y up).
    Some(nami::model::ScreenRect {
        x: rect.origin.x,
        y: primary_height - (rect.origin.y + rect.size.height),
        width: rect.size.width.max(1.0),
        height: rect.size.height,
    })
}

pub fn visible_frame_for_point(point: nami::model::ScreenPoint) -> Option<nami::model::ScreenRect> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }
    unsafe { screen_visible_frame_for_point(Some(NSPoint::new(point.x, point.y))) }
}

pub fn capture_window_anchor(
    mode: nami::model::WindowPositionMode,
) -> Option<nami::model::PlacementAnchor> {
    if mode == nami::model::WindowPositionMode::LastPosition {
        return None;
    }
    unsafe {
        let mouse_pt: NSPoint = msg_send![class!(NSEvent), mouseLocation];
        let mouse = (mouse_pt.x.is_finite() && mouse_pt.y.is_finite()).then_some(
            nami::model::ScreenPoint {
                x: mouse_pt.x,
                y: mouse_pt.y,
            },
        );
        let caret = if mode == nami::model::WindowPositionMode::Cursor {
            focused_caret_rect()
        } else {
            None
        };
        let reference = caret
            .map(|rect| NSPoint::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0))
            .or_else(|| mouse.map(|point| NSPoint::new(point.x, point.y)));
        let visible_frame = screen_visible_frame_for_point(reference)?;
        Some(nami::model::PlacementAnchor {
            visible_frame,
            mouse,
            caret,
        })
    }
}

struct DragSourceState {
    on_end: std::cell::RefCell<Option<Box<dyn FnOnce()>>>,
}

objc2::define_class!(
    #[unsafe(super = objc2_foundation::NSObject)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = DragSourceState]
    struct NamiDragSource;

    impl NamiDragSource {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn source_operation_mask(&self, _session: *mut AnyObject, _context: isize) -> usize {
            // NSDragOperationCopy = 1 so external drops copy files instead of moving them.
            1
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn session_ended(&self, _session: *mut AnyObject, _point: NSPoint, _operation: usize) {
            let callback = objc2::DefinedClass::ivars(self).on_end.borrow_mut().take();
            ACTIVE_DRAG_SOURCES.with(|sources| {
                sources
                    .borrow_mut()
                    .retain(|item| !std::ptr::eq(Retained::as_ptr(item), self as *const Self));
            });
            if let Some(callback) = callback {
                callback();
            }
        }
    }
);

thread_local! {
    static ACTIVE_DRAG_SOURCES: std::cell::RefCell<Vec<Retained<NamiDragSource>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

unsafe fn drag_image_for_file(
    path: &std::path::Path,
    preview: bool,
    preview_png: Option<&[u8]>,
) -> Option<(Retained<AnyObject>, NSSize)> {
    if preview {
        if let Some(png) = preview_png {
            let data = NSData::with_bytes(png);
            let alloc: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
            let image: Option<Retained<AnyObject>> = msg_send![alloc, initWithData: &*data];
            if let Some(image) = image {
                let size: NSSize = msg_send![&*image, size];
                if size.width > 0.0 && size.height > 0.0 {
                    let scale = (96.0 / size.width.max(size.height)).min(1.0);
                    let target = NSSize::new(
                        (size.width * scale).max(24.0),
                        (size.height * scale).max(24.0),
                    );
                    let _: () = msg_send![&*image, setSize: target];
                    return Some((image, target));
                }
            }
        }
    }
    let path_str = path.to_str()?;
    let ns_path = NSString::from_str(path_str);
    if preview {
        let alloc: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
        let image: Option<Retained<AnyObject>> =
            msg_send![alloc, initWithContentsOfFile: &*ns_path];
        if let Some(image) = image {
            let size: NSSize = msg_send![&*image, size];
            if size.width > 0.0 && size.height > 0.0 {
                let scale = (96.0 / size.width.max(size.height)).min(1.0);
                let target = NSSize::new(
                    (size.width * scale).max(24.0),
                    (size.height * scale).max(24.0),
                );
                let _: () = msg_send![&*image, setSize: target];
                return Some((image, target));
            }
        }
    }
    let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
    let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForFile: &*ns_path];
    if let Some(icon) = icon {
        let target = NSSize::new(48.0, 48.0);
        let _: () = msg_send![&*icon, setSize: target];
        return Some((icon, target));
    }
    None
}

unsafe fn drag_image_for_text() -> Option<(Retained<AnyObject>, NSSize)> {
    let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
    let plain_type: Option<Retained<AnyObject>> =
        msg_send![class!(UTType), typeWithIdentifier: ns_string!("public.plain-text")];
    let icon: Option<Retained<AnyObject>> = if let Some(ut_type) = plain_type {
        msg_send![workspace, iconForContentType: &*ut_type]
    } else {
        None
    };
    let icon = icon?;
    let target = NSSize::new(36.0, 36.0);
    let _: () = msg_send![&*icon, setSize: target];
    Some((icon, target))
}

unsafe fn drag_trigger_event(ns_window: *mut AnyObject) -> Option<Retained<AnyObject>> {
    let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
    let current: Option<Retained<AnyObject>> = msg_send![app, currentEvent];
    if let Some(event) = current {
        let kind: usize = msg_send![&*event, type];
        let event_window: *mut AnyObject = msg_send![&*event, window];
        // NSEventTypeLeftMouseDown = 1, NSEventTypeLeftMouseDragged = 6
        if (kind == 1 || kind == 6) && event_window == ns_window {
            return Some(event);
        }
    }
    let screen_pt: NSPoint = msg_send![class!(NSEvent), mouseLocation];
    let screen_rect = NSRect::new(screen_pt, NSSize::new(0.0, 0.0));
    let win_rect: NSRect = msg_send![ns_window, convertRectFromScreen: screen_rect];
    let flags: usize = msg_send![class!(NSEvent), modifierFlags];
    let info: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
    let timestamp: f64 = msg_send![info, systemUptime];
    let window_number: isize = msg_send![ns_window, windowNumber];
    let event: Option<Retained<AnyObject>> = msg_send![
        class!(NSEvent),
        mouseEventWithType: 6usize,
        location: win_rect.origin,
        modifierFlags: flags,
        timestamp: timestamp,
        windowNumber: window_number,
        context: std::ptr::null::<AnyObject>(),
        eventNumber: 0isize,
        clickCount: 1isize,
        pressure: 1.0_f32
    ];
    event
}

pub(crate) fn start_clipboard_drag(
    webview: &tauri::Webview,
    item: super::DragItem,
    on_end: impl FnOnce() + Send + 'static,
    complete: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    let pressed: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    if (pressed & 1) == 0 {
        return Err("cancelled".into());
    }
    let mut on_end = Some(Box::new(on_end) as Box<dyn FnOnce() + Send>);
    let mut complete = Some(complete);
    webview
        .with_webview(move |wv| unsafe {
            let mut finish = |res: Result<(), String>| {
                if let Some(cb) = complete.take() {
                    cb(res);
                }
            };
            let Some(marker) = objc2::MainThreadMarker::new() else {
                finish(Err("main_thread_unavailable".into()));
                return;
            };
            let view = wv.inner().cast::<AnyObject>();
            let ns_window: *mut AnyObject = msg_send![view, window];
            if view.is_null() || ns_window.is_null() {
                finish(Err("window_unavailable".into()));
                return;
            }
            let Some(event) = drag_trigger_event(ns_window) else {
                finish(Err("clipboard_drag_failed".into()));
                return;
            };
            let location_in_window: NSPoint = msg_send![&*event, locationInWindow];
            let cursor: NSPoint = msg_send![view, convertPoint: location_in_window, fromView: std::ptr::null::<AnyObject>()];

            let mut dragging_items: Vec<Retained<AnyObject>> = Vec::new();
            match &item {
                super::DragItem::Text(text) => {
                    let pb_item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
                    let ns_text = NSString::from_str(text);
                    let ok: bool = msg_send![
                        &*pb_item,
                        setString: &*ns_text,
                        forType: ns_string!("public.utf8-plain-text")
                    ];
                    if !ok {
                        finish(Err("clipboard_drag_failed".into()));
                        return;
                    }
                    let alloc: Allocated<AnyObject> = msg_send![class!(NSDraggingItem), alloc];
                    let dragging_item: Retained<AnyObject> =
                        msg_send![alloc, initWithPasteboardWriter: &*pb_item];
                    if let Some((image, size)) = drag_image_for_text() {
                        let frame = NSRect::new(
                            NSPoint::new(cursor.x - size.width / 2.0, cursor.y - size.height / 2.0),
                            size,
                        );
                        let _: () =
                            msg_send![&*dragging_item, setDraggingFrame: frame, contents: &*image];
                    } else {
                        let frame = NSRect::new(cursor, NSSize::new(32.0, 32.0));
                        let _: () = msg_send![&*dragging_item, setDraggingFrame: frame, contents: std::ptr::null::<AnyObject>()];
                    }
                    dragging_items.push(dragging_item);
                }
                super::DragItem::Files {
                    paths,
                    preview_image,
                    preview_png,
                } => {
                    const MAX_DRAG_PREVIEW_ICONS: usize = 5;
                    for (index, path) in paths.iter().enumerate() {
                        let Some(path_str) = path.to_str() else {
                            finish(Err("clipboard_file_missing".into()));
                            return;
                        };
                        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
                        let alloc: Allocated<AnyObject> = msg_send![class!(NSDraggingItem), alloc];
                        let dragging_item: Retained<AnyObject> =
                            msg_send![alloc, initWithPasteboardWriter: &*url];
                        let is_preview = preview_image.as_deref() == Some(path.as_path());
                        let offset = (index.min(4) as f64) * 6.0;
                        let rendered = if index < MAX_DRAG_PREVIEW_ICONS || is_preview {
                            drag_image_for_file(
                                path,
                                is_preview,
                                if is_preview {
                                    preview_png.as_deref()
                                } else {
                                    None
                                },
                            )
                        } else {
                            None
                        };
                        if let Some((image, size)) = rendered {
                            let frame = NSRect::new(
                                NSPoint::new(
                                    cursor.x - size.width / 2.0 + offset,
                                    cursor.y - size.height / 2.0 - offset,
                                ),
                                size,
                            );
                            let _: () = msg_send![&*dragging_item, setDraggingFrame: frame, contents: &*image];
                        } else {
                            let frame = NSRect::new(
                                NSPoint::new(cursor.x + offset, cursor.y - offset),
                                NSSize::new(48.0, 48.0),
                            );
                            let _: () = msg_send![&*dragging_item, setDraggingFrame: frame, contents: std::ptr::null::<AnyObject>()];
                        }
                        dragging_items.push(dragging_item);
                    }
                }
            }
            if dragging_items.is_empty() {
                finish(Err("invalid_argument".into()));
                return;
            }
            let end_cb = on_end.take().map(|cb| cb as Box<dyn FnOnce()>);
            let source = <NamiDragSource as objc2::MainThreadOnly>::alloc(marker).set_ivars(
                DragSourceState {
                    on_end: std::cell::RefCell::new(end_cb),
                },
            );
            let source: Retained<NamiDragSource> = msg_send![super(source), init];
            ACTIVE_DRAG_SOURCES.with(|sources| sources.borrow_mut().push(source.clone()));
            let array = NSArray::from_retained_slice(&dragging_items);
            let session: Option<Retained<AnyObject>> = msg_send![
                view,
                beginDraggingSessionWithItems: &*array,
                event: &*event,
                source: &*source
            ];
            if session.is_some() {
                finish(Ok(()));
            } else {
                ACTIVE_DRAG_SOURCES.with(|sources| {
                    sources.borrow_mut().retain(|item| {
                        !std::ptr::eq(Retained::as_ptr(item), Retained::as_ptr(&source))
                    });
                });
                finish(Err("clipboard_drag_failed".into()));
            }
        })
        .map_err(|_| "clipboard_drag_failed".into())
}

static ACTIVE_SCREENCAPTURE_PID: std::sync::atomic::AtomicI32 =
    std::sync::atomic::AtomicI32::new(0);

struct TempScreenshotDir(std::path::PathBuf);

impl Drop for TempScreenshotDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn cancel_interactive_screenshot() {
    screenshot_overlay::cancel_active_selection();
    let pid = ACTIVE_SCREENCAPTURE_PID.swap(0, Ordering::SeqCst);
    if pid > 0 {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe {
            let _ = kill(pid, 15);
        }
    }
}

pub fn capture_interactive_screenshot() -> Result<Option<super::CapturedScreenshot>, &'static str> {
    use std::os::unix::fs::DirBuilderExt;
    use std::process::{Command, Stdio};

    let Some(rect) = screenshot_overlay::select_screen_rect() else {
        return Ok(None);
    };
    // Give WindowServer a couple of frames to composite the dismissed overlay before capturing.
    std::thread::sleep(std::time::Duration::from_millis(45));

    let dir_path = std::env::temp_dir().join(format!("nami-shot-{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir_path)
        .map_err(|_| "screenshot_capture_failed")?;
    let _cleanup = TempScreenshotDir(dir_path.clone());
    let output_path = dir_path.join("capture.png");
    let region_arg = format!("{},{},{},{}", rect.x, rect.y, rect.width, rect.height);

    let mut child = Command::new("/usr/sbin/screencapture")
        .arg("-R")
        .arg(&region_arg)
        .arg("-x")
        .arg("-t")
        .arg("png")
        .arg(&output_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "screenshot_capture_failed")?;

    let pid = i32::try_from(child.id()).unwrap_or(0);
    ACTIVE_SCREENCAPTURE_PID.store(pid, Ordering::SeqCst);
    let status = child.wait();
    let _ = ACTIVE_SCREENCAPTURE_PID.compare_exchange(pid, 0, Ordering::SeqCst, Ordering::SeqCst);

    let status = status.map_err(|_| "screenshot_capture_failed")?;
    if !status.success() || !output_path.exists() {
        return Ok(None);
    }
    let metadata = std::fs::metadata(&output_path).map_err(|_| "screenshot_capture_failed")?;
    let len = metadata.len();
    if len == 0 {
        return Ok(None);
    }
    if len > nami::clipboard::MAX_IMAGE_BYTES as u64 {
        return Err("screenshot_image_limit");
    }
    let bytes = std::fs::read(&output_path).map_err(|_| "screenshot_capture_failed")?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let (width, height) =
        super::image_dimensions(&bytes).map_err(|_| "screenshot_invalid_image")?;
    if width == 0 || height == 0 {
        return Err("screenshot_invalid_image");
    }
    Ok(Some(super::CapturedScreenshot {
        bytes,
        width,
        height,
    }))
}

#[cfg(test)]
mod tests {
    use super::{choose_clipboard_target, choose_selection_target, paste_chord, Target};

    fn target(pid: i32) -> Target {
        Target {
            pid,
            started: 0.0,
            bundle: 0,
        }
    }

    #[test]
    fn selection_target_falls_back_but_clipboard_target_does_not() {
        assert_eq!(
            choose_selection_target(Some(target(1)), Some(target(2)), || Some(target(3)))
                .map(|target| target.pid),
            Some(1)
        );
        assert_eq!(
            choose_selection_target(None, Some(target(2)), || Some(target(3)))
                .map(|target| target.pid),
            Some(2)
        );
        assert_eq!(
            choose_selection_target(None, None, || Some(target(3))).map(|target| target.pid),
            Some(3)
        );
        assert!(choose_selection_target(None, None, || None).is_none());
        assert!(choose_clipboard_target(None).is_none());
    }

    #[test]
    fn clipboard_exclusion_follows_one_version_across_multiple_activations() {
        let mut focus = super::ClipboardFocus::default();
        let excluded = |bundle: &str| bundle == "excluded";
        focus.observe_bundle(Some("excluded".into()), 20);
        assert!(focus.blocks(21, excluded));
        focus.observe_bundle(Some("other".into()), 21);
        focus.observe_bundle(Some("third".into()), 21);
        assert!(focus.blocks(21, excluded));
        assert!(!focus.blocks(22, excluded));
        focus.observe_bundle(None, 22);
        assert!(!focus.blocks(22, excluded));
    }

    #[test]
    fn clipboard_focus_preserves_source_on_fast_switch_and_never_misattributes_self_copy() {
        let snap = |pid: i32, bundle: &str, is_regular: bool| super::AppSnapshot {
            pid,
            is_regular,
            target: None,
            bundle_id: Some(bundle.into()),
            name: Some(bundle.into()),
            bundle_path: None,
            executable_path: None,
        };
        let self_pid = 999;
        let mut focus = super::ClipboardFocus::default();

        // Active in Chrome at version 10; user copies (version -> 11) and opens Nami before poll.
        focus.observe_snapshot(
            Some(snap(101, "com.google.Chrome", true)),
            10,
            self_pid,
            true,
        );
        focus.observe_snapshot(
            Some(snap(self_pid, "dev.local.nami", false)),
            11,
            self_pid,
            true,
        );
        assert_eq!(
            focus.resolve(11, self_pid).and_then(|app| app.bundle_id),
            Some("com.google.Chrome".into()),
            "copying in Chrome then opening Nami within the poll interval must attribute Chrome"
        );

        // User is now inside Nami and copies again (version -> 12): must NOT attribute Chrome.
        assert!(focus.resolve(12, self_pid).is_none());

        // User copies in Safari (version 13) then Cmd+Tabs to Terminal before poll.
        focus.observe_snapshot(
            Some(snap(102, "com.apple.Safari", true)),
            12,
            self_pid,
            true,
        );
        focus.observe_snapshot(
            Some(snap(103, "com.apple.Terminal", true)),
            13,
            self_pid,
            true,
        );
        assert_eq!(
            focus.resolve(13, self_pid).and_then(|app| app.bundle_id),
            Some("com.apple.Safari".into()),
            "activation notification observing an already-changed pasteboard attributes departing app"
        );

        // Multiple distinct Regular external apps switching on the same version becomes ambiguous.
        focus.observe_snapshot(Some(snap(104, "com.apple.Notes", true)), 13, self_pid, true);
        assert!(focus.resolve(13, self_pid).is_none());

        // Exclusion still blocks when the departing app is excluded.
        assert!(focus.blocks(13, |id| id == "com.apple.Safari"));
    }

    #[test]
    fn screenshot_accessory_overlay_attributes_underlying_regular_app_and_keeps_exclusion() {
        let snap = |pid: i32, bundle: &str, is_regular: bool| super::AppSnapshot {
            pid,
            is_regular,
            target: None,
            bundle_id: Some(bundle.into()),
            name: Some(bundle.into()),
            bundle_path: None,
            executable_path: None,
        };
        let self_pid = 999;
        let mut focus = super::ClipboardFocus::default();

        // User views Chrome (Regular), opens PixPin (Accessory), screenshots & copies (v=20 -> 21),
        // and PixPin closes back to Chrome.
        focus.observe_snapshot(
            Some(snap(101, "com.google.Chrome", true)),
            20,
            self_pid,
            true,
        );
        focus.observe_snapshot(
            Some(snap(201, "com.depthpicture.PixPin", false)),
            20,
            self_pid,
            true,
        );
        focus.observe_snapshot(
            Some(snap(101, "com.google.Chrome", true)),
            21,
            self_pid,
            true,
        );
        assert_eq!(
            focus.resolve(21, self_pid).and_then(|app| app.bundle_id),
            Some("com.google.Chrome".into()),
            "screenshot tool closing back to Chrome must attribute Chrome, not PixPin"
        );
        // Exclusion must STILL catch PixPin if the user explicitly excluded it.
        assert!(focus.blocks(21, |id| id == "com.depthpicture.PixPin"));

        // User immediately opens Nami on the same version 21 right after PixPin closed back to Chrome.
        focus.observe_snapshot(
            Some(snap(self_pid, "dev.local.nami", false)),
            21,
            self_pid,
            true,
        );
        assert_eq!(
            focus.resolve(21, self_pid).and_then(|app| app.bundle_id),
            Some("com.google.Chrome".into()),
            "PixPin -> Chrome -> Nami on the same version must still attribute Chrome"
        );

        // User screenshots Safari with PixPin and poll ticks before PixPin dismisses:
        // focus remembers Safari as last_regular and flags PixPin as non-regular so regular_foreground_snapshot wins.
        focus.observe_snapshot(
            Some(snap(102, "com.apple.Safari", true)),
            22,
            self_pid,
            true,
        );
        focus.observe_snapshot(
            Some(snap(201, "com.depthpicture.PixPin", false)),
            22,
            self_pid,
            true,
        );
        let active_overlay = focus
            .resolve(23, self_pid)
            .expect("expected overlay snapshot");
        assert!(!active_overlay.is_regular);
        assert_eq!(
            focus
                .last_regular
                .as_ref()
                .and_then(|app| app.bundle_id.as_deref()),
            Some("com.apple.Safari")
        );

        // Real macOS bundles: screencaptureui is LSUIElement (accessory), Finder is Regular.
        assert!(super::bundle_is_accessory("com.apple.screencaptureui"));
        assert!(!super::bundle_is_accessory("com.apple.finder"));
    }

    #[test]
    fn canonical_app_bundle_climbs_out_of_helpers_but_keeps_standalone_nested_apps() {
        use std::path::Path;
        assert_eq!(
            super::canonical_app_bundle_path(Path::new(
                "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/130/Helpers/Google Chrome Helper (Renderer).app"
            )),
            Some(std::path::PathBuf::from("/Applications/Google Chrome.app"))
        );
        assert_eq!(
            super::canonical_app_bundle_path(Path::new(
                "/Applications/WeChat.app/Contents/MacOS/WeChat"
            )),
            Some(std::path::PathBuf::from("/Applications/WeChat.app"))
        );
        assert_eq!(
            super::canonical_app_bundle_path(Path::new(
                "/Applications/Xcode.app/Contents/Applications/Simulator.app"
            )),
            Some(std::path::PathBuf::from(
                "/Applications/Xcode.app/Contents/Applications/Simulator.app"
            ))
        );
        assert_eq!(
            super::canonical_app_bundle_path(Path::new("/usr/bin/pbcopy")),
            None
        );
    }

    #[test]
    fn finder_icon_renders_valid_40px_png_and_populates_cache() {
        let png =
            super::application_icon_png("com.apple.finder").expect("expected Finder icon PNG");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let dims = super::super::image_dimensions(&png).expect("expected valid PNG dimensions");
        assert!(
            dims.0 > 0 && dims.0 <= 40 && dims.1 > 0 && dims.1 <= 40,
            "unexpected icon size: {dims:?}"
        );
        let presentation = super::application_presentation("com.apple.finder")
            .expect("expected cached Finder presentation");
        assert!(presentation
            .1
            .as_deref()
            .is_some_and(|url| url.starts_with("data:image/png;base64,")));
        assert!(super::application_icon_png("dev.local.nami").is_none());
    }

    #[test]
    fn image_paste_chord_matches_a_physical_command_v() {
        let chord = paste_chord();
        assert_eq!(
            chord.map(|(key, down, _)| (key, down)),
            [(0x37, true), (0x09, true), (0x09, false), (0x37, false)]
        );
        assert!(chord.iter().take(3).all(|(_, _, flags)| *flags == 1 << 20));
        assert_eq!(chord[3].2, 0);
        assert!(chord[..2].iter().all(|(_, down, _)| *down));
        assert!(chord[2..].iter().all(|(_, down, _)| !*down));
    }

    #[test]
    fn missing_directory_reuses_macos_folder_icon() {
        let missing =
            std::env::temp_dir().join(format!("nami-missing-folder-icon-{}", uuid::Uuid::new_v4()));
        let path = missing.to_string_lossy();
        let dir_icon = super::file_icon_data_url(&path, false, true);
        let file_icon = super::file_icon_data_url(&path, false, false);
        assert!(
            dir_icon
                .as_deref()
                .is_some_and(|url| url.starts_with("data:image/png;base64,")),
            "expected PNG data URL for missing folder icon"
        );
        assert_ne!(
            dir_icon, file_icon,
            "missing folder icon must reuse folder icon rather than generic missing file icon"
        );
    }

    #[test]
    fn nami_qr_window_class_registers_cleanly() {
        let win_cls = <super::NamiQrWindow as objc2::ClassType>::class();
        assert!(win_cls.name().to_string_lossy().contains("NamiQrWindow"));
        let view_cls = <super::NamiQrCardView as objc2::ClassType>::class();
        assert!(view_cls.name().to_string_lossy().contains("NamiQrCardView"));
        let stage_cls = <super::NamiPreviewStageView as objc2::ClassType>::class();
        assert!(stage_cls
            .name()
            .to_string_lossy()
            .contains("NamiPreviewStageView"));
    }

    #[test]
    fn enlarged_qr_centers_on_clipboard_window_and_clamps_to_screen() {
        use super::{NSPoint, NSRect, NSSize};
        let visible = NSRect::new(NSPoint::new(0.0, 40.0), NSSize::new(1440.0, 860.0));
        // Centered over a clipboard window positioned on the right side of the screen.
        let anchor = NSRect::new(NSPoint::new(600.0, 200.0), NSSize::new(800.0, 600.0));
        let pos = super::compute_enlarged_qr_origin(Some(anchor), visible, 420.0);
        assert_eq!(pos.x, 790.0);
        assert_eq!(pos.y, 290.0);

        // Clipboard parked near the left/bottom edge clamps cleanly inside visible screen bounds.
        let edge_anchor = NSRect::new(NSPoint::new(-100.0, 0.0), NSSize::new(360.0, 300.0));
        let clamped = super::compute_enlarged_qr_origin(Some(edge_anchor), visible, 420.0);
        assert_eq!(clamped.x, 12.0);
        assert_eq!(clamped.y, 52.0);
    }

    #[test]
    fn enlarged_qr_dismiss_plan_is_reentrant_safe_and_fires_once() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_cb = Arc::clone(&calls);
        {
            let mut slot = super::ENLARGED_QR_WINDOW
                .get_or_init(|| std::sync::Mutex::new(None))
                .lock()
                .unwrap();
            *slot = Some(super::EnlargedQrWindowState {
                window_ptr: 0,
                stage_view_ptr: 0,
                scroll_view_ptr: 0,
                doc_view_ptr: 0,
                image_view_ptr: 0,
                surface_ptr: 0,
                visible: true,
                closing_internally: false,
                on_dismiss: Some(Box::new(move |_| {
                    calls_cb.fetch_add(1, Ordering::SeqCst);
                })),
            });
            super::ENLARGED_QR_VISIBLE.store(true, Ordering::SeqCst);
        }

        // First call takes the plan and releases the lock before AppKit orderOut: runs.
        let plan = super::take_enlarged_qr_dismiss_plan(true);
        assert!(plan.is_some());
        assert!(!super::enlarged_qr_visible());

        // Simulated synchronous resignKeyWindow re-entry must NOT deadlock and must be a no-op.
        assert!(super::take_enlarged_qr_dismiss_plan(true).is_none());

        super::finish_enlarged_qr_close();
        if let Some(super::EnlargedQrDismissPlan {
            callback: Some(cb), ..
        }) = plan
        {
            cb(false);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Clean up synthetic test slot.
        *super::ENLARGED_QR_WINDOW.get().unwrap().lock().unwrap() = None;
    }

    #[test]
    fn enlarged_image_layout_handles_vector_small_bitmap_and_large_screen_clamping() {
        use super::{NSPoint, NSRect, NSSize};
        let visible = NSRect::new(NSPoint::new(0.0, 40.0), NSSize::new(1440.0, 860.0));

        // 24x24 vector SVG scales crisply up to 360x360 inside 368x368 card.
        let svg = super::compute_enlarged_image_layout(visible, 24.0, 24.0, true);
        assert_eq!(svg.image_frame_in_doc.size, NSSize::new(360.0, 360.0));
        assert_eq!(svg.card_size, NSSize::new(368.0, 368.0));
        assert_eq!(svg.image_frame_in_doc.origin, NSPoint::ZERO);
        assert_eq!(svg.initial_magnification, 1.0);

        // 200x100 rectangular SVG scales min side to 360 -> 720x360.
        let wide_svg = super::compute_enlarged_image_layout(visible, 200.0, 100.0, true);
        assert_eq!(wide_svg.image_frame_in_doc.size, NSSize::new(720.0, 360.0));
        assert_eq!(wide_svg.card_size, NSSize::new(728.0, 368.0));

        // 24x24 small bitmap upscales at most 2x (48x48) centered in 120x120 minimum card.
        let tiny = super::compute_enlarged_image_layout(visible, 24.0, 24.0, false);
        assert_eq!(tiny.image_frame_in_doc.size, NSSize::new(48.0, 48.0));
        assert_eq!(tiny.card_size, NSSize::new(120.0, 120.0));
        assert_eq!(tiny.image_frame_in_doc.origin, NSPoint::new(32.0, 32.0));

        // 120x80 medium bitmap upscales 2x to 240x160 inside 248x168 card.
        let med = super::compute_enlarged_image_layout(visible, 120.0, 80.0, false);
        assert_eq!(med.image_frame_in_doc.size, NSSize::new(240.0, 160.0));
        assert_eq!(med.card_size, NSSize::new(248.0, 168.0));

        // 700x450 bitmap (e.g. 1400x900 @2x Retina) opens at exact 1:1 (no fractional 1.5x blur).
        let norm = super::compute_enlarged_image_layout(visible, 700.0, 450.0, false);
        assert_eq!(norm.image_frame_in_doc.size, NSSize::new(700.0, 450.0));
        assert_eq!(norm.card_size, NSSize::new(708.0, 458.0));
        assert_eq!(norm.initial_magnification, 1.0);
        assert_eq!(norm.min_magnification, 1.0);

        // Tall 600x1800 (1200x3600 @2x) single-axis overflow keeps 1:1 sharpness inside 88% height card.
        let tall = super::compute_enlarged_image_layout(visible, 600.0, 1800.0, false);
        assert_eq!(tall.card_size.width, 608.0);
        assert!(tall.card_size.height <= visible.size.height * 0.88 + 0.5);
        assert_eq!(tall.doc_size, NSSize::new(600.0, 1800.0));
        assert_eq!(tall.image_frame_in_doc.size, NSSize::new(600.0, 1800.0));
        assert_eq!(tall.initial_magnification, 1.0);
        assert!(tall.min_magnification < 0.5);

        // Huge 4000x3000 both-axes overflow fits cleanly within 88% card while keeping full 4000x3000 document.
        let huge = super::compute_enlarged_image_layout(visible, 4000.0, 3000.0, false);
        assert!(huge.card_size.width <= visible.size.width * 0.88 + 0.5);
        assert!(huge.card_size.height <= visible.size.height * 0.88 + 0.5);
        assert!((huge.stage_size.width / huge.stage_size.height - (4.0 / 3.0)).abs() < 0.02);
        assert_eq!(huge.doc_size, NSSize::new(4000.0, 3000.0));
        assert_eq!(huge.initial_magnification, huge.min_magnification);
        assert!(huge.initial_magnification < 0.3);

        // Ultra-wide 2400x120 single-axis overflow clamps card width to 88% (1267) and opens at 1:1.
        let banner = super::compute_enlarged_image_layout(visible, 2400.0, 120.0, false);
        assert_eq!(banner.card_size.width, 1267.0);
        assert_eq!(banner.card_size.height, 128.0);
        assert_eq!(banner.doc_size, NSSize::new(2400.0, 120.0));
        assert_eq!(banner.initial_magnification, 1.0);
        assert!(banner.min_magnification < 0.6);
    }

    #[test]
    fn enlarged_preview_zoom_pan_and_local_click_helpers_behave_as_expected() {
        use super::{NSPoint, NSRect, NSSize};

        // Step magnification: zoom in, clamp at max, zoom out with snap to 1.0 / min_mag, Cmd+1 = 1:1, Cmd+0 = fit.
        assert_eq!(super::compute_step_magnification(1.0, 1, 1.0), 1.25);
        assert_eq!(super::compute_step_magnification(3.5, 1, 1.0), 4.0);
        assert_eq!(super::compute_step_magnification(1.25, -1, 1.0), 1.0);
        assert_eq!(super::compute_step_magnification(2.5, 0, 0.45), 0.45);
        assert_eq!(super::compute_step_magnification(0.45, 2, 0.45), 1.0);
        assert!((super::compute_step_magnification(0.81, 1, 0.45) - 1.0).abs() < 1e-9);

        // Pannable + initial scroll to TOP (non-flipped starts at max_y; flipped starts at 0).
        assert!(!super::is_enlarged_preview_pannable(
            NSSize::new(1000.0, 750.0),
            NSSize::new(998.0, 749.0)
        ));
        assert!(super::is_enlarged_preview_pannable(
            NSSize::new(600.0, 1800.0),
            NSSize::new(600.0, 749.0)
        ));
        assert_eq!(
            super::compute_initial_scroll_origin(
                NSSize::new(600.0, 1800.0),
                NSSize::new(600.0, 749.0),
                false
            ),
            NSPoint::new(0.0, 1051.0)
        );
        assert_eq!(
            super::compute_initial_scroll_origin(
                NSSize::new(600.0, 1800.0),
                NSSize::new(600.0, 749.0),
                true
            ),
            NSPoint::ZERO
        );

        // Pan clamping: non-flipped and flipped views clamp inside [0, doc - visible].
        let non_flipped = super::compute_pan_origin(
            NSPoint::new(100.0, 100.0),
            NSPoint::new(50.0, 50.0),
            2.0,
            NSSize::new(400.0, 300.0),
            NSSize::new(200.0, 150.0),
            false,
        );
        assert_eq!(non_flipped, NSPoint::new(75.0, 75.0));

        let flipped_clamped = super::compute_pan_origin(
            NSPoint::new(190.0, 140.0),
            NSPoint::new(-80.0, 80.0),
            2.0,
            NSSize::new(400.0, 300.0),
            NSSize::new(200.0, 150.0),
            true,
        );
        assert_eq!(flipped_clamped, NSPoint::new(200.0, 150.0));

        // Outside click swallowing only triggers when click is outside preview window & frame.
        let frame = NSRect::new(NSPoint::new(400.0, 300.0), NSSize::new(200.0, 160.0));
        assert!(!super::should_swallow_enlarged_preview_local_click(
            100,
            100,
            NSPoint::new(50.0, 50.0),
            frame
        ));
        assert!(!super::should_swallow_enlarged_preview_local_click(
            200,
            100,
            NSPoint::new(500.0, 380.0),
            frame
        ));
        assert!(super::should_swallow_enlarged_preview_local_click(
            200,
            100,
            NSPoint::new(350.0, 250.0),
            frame
        ));

        // Viewport physical pixel budget scales with active screen backingScaleFactor.
        let mbp14 = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1512.0, 944.0));
        let (vp_w_2x, vp_h_2x) = super::compute_enlarged_viewport_pixels(mbp14, 2.0);
        assert_eq!((vp_w_2x, vp_h_2x), (2646, 1646));
        let fhd = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1920.0, 1055.0));
        let (vp_w_1x, vp_h_1x) = super::compute_enlarged_viewport_pixels(fhd, 1.0);
        assert_eq!((vp_w_1x, vp_h_1x), (1682, 921));
        // Invalid scale falls back to 1.0 safely.
        assert_eq!(
            super::compute_enlarged_viewport_pixels(fhd, f64::NAN),
            (1682, 921)
        );
    }

    #[test]
    fn enlarged_preview_origin_centers_rectangular_card_and_clamps() {
        use super::{NSPoint, NSRect, NSSize};
        let visible = NSRect::new(NSPoint::new(0.0, 40.0), NSSize::new(1440.0, 860.0));
        let anchor = NSRect::new(NSPoint::new(500.0, 200.0), NSSize::new(700.0, 500.0));
        let pos = super::compute_enlarged_preview_origin(
            Some(anchor),
            visible,
            NSSize::new(800.0, 400.0),
        );
        assert_eq!(pos, NSPoint::new(450.0, 250.0));

        let edge_anchor = NSRect::new(NSPoint::new(1100.0, 700.0), NSSize::new(400.0, 300.0));
        let clamped = super::compute_enlarged_preview_origin(
            Some(edge_anchor),
            visible,
            NSSize::new(800.0, 400.0),
        );
        assert_eq!(clamped.x, 1440.0 - 800.0 - 12.0);
        assert_eq!(clamped.y, 40.0 + 860.0 - 400.0 - 12.0);
    }

    #[test]
    fn logical_bitmap_dimensions_converts_retina_pixels_to_points() {
        assert_eq!(
            super::logical_bitmap_dimensions(800.0, 600.0, 2.0),
            (400.0, 300.0)
        );
        assert_eq!(
            super::logical_bitmap_dimensions(800.0, 600.0, 1.0),
            (800.0, 600.0)
        );
        assert_eq!(
            super::logical_bitmap_dimensions(800.0, 600.0, 0.0),
            (800.0, 600.0)
        );
        assert_eq!(
            super::logical_bitmap_dimensions(800.0, 600.0, f64::NAN),
            (800.0, 600.0)
        );
    }

    #[test]
    fn excluded_regular_foreground_blocks_accessory_fallback() {
        let make_app = |pid: i32, bundle: &str, is_regular: bool| super::AppSnapshot {
            pid,
            is_regular,
            target: None,
            bundle_id: Some(bundle.into()),
            name: None,
            bundle_path: None,
            executable_path: None,
        };
        let excluded = |bundle: &str| bundle == "com.apple.Passwords";
        let passwords = make_app(200, "com.apple.Passwords", true);
        let safari = make_app(100, "com.apple.Safari", true);

        // Excluded menu bar owner must return Excluded rather than falling through to older Safari.
        assert!(matches!(
            super::resolve_regular_foreground(
                1,
                Some(passwords.clone()),
                Some(safari.clone()),
                &excluded
            ),
            super::RegularForeground::Excluded
        ));

        // When menu bar owner is absent/non-regular, excluded last_regular must also return Excluded.
        assert!(matches!(
            super::resolve_regular_foreground(1, None, Some(passwords), &excluded),
            super::RegularForeground::Excluded
        ));

        // Non-excluded menu bar owner wins over an older excluded last_regular.
        match super::resolve_regular_foreground(
            1,
            Some(safari),
            Some(make_app(200, "com.apple.Passwords", true)),
            &excluded,
        ) {
            super::RegularForeground::Allowed(snap) => {
                assert_eq!(snap.bundle_id.as_deref(), Some("com.apple.Safari"));
            }
            other => panic!("expected Allowed(Safari), got {other:?}"),
        }

        // Self PID is skipped cleanly.
        assert!(matches!(
            super::resolve_regular_foreground(
                1,
                Some(make_app(1, "dev.local.nami", true)),
                None,
                &excluded
            ),
            super::RegularForeground::Unavailable
        ));
    }

    #[test]
    fn probe_full_disk_access_paths_handles_readable_missing_and_denied_candidates() {
        use std::os::unix::fs::PermissionsExt;

        let temp_dir =
            std::env::temp_dir().join(format!("nami-fda-probe-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let missing = temp_dir.join("missing.db");
        let readable = temp_dir.join("readable.db");
        let denied = temp_dir.join("denied.db");
        std::fs::write(&readable, b"ok").unwrap();
        std::fs::write(&denied, b"secret").unwrap();

        // Readable candidate succeeds immediately.
        assert!(super::probe_full_disk_access_paths(std::slice::from_ref(
            &readable
        )));

        // Missing first candidate falls through to readable fallback.
        assert!(super::probe_full_disk_access_paths(&[
            missing.clone(),
            readable.clone(),
        ]));

        // All missing returns false.
        assert!(!super::probe_full_disk_access_paths(&[missing]));

        // PermissionDenied short-circuits immediately instead of falling through.
        std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o000)).unwrap();
        let is_denied_enforced = matches!(
            std::fs::File::open(&denied),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
        );
        let result = super::probe_full_disk_access_paths(&[denied.clone(), readable]);
        std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o644)).unwrap();
        if is_denied_enforced {
            assert!(!result);
        }

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
