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
type FrontmostClipboardObserver = std::sync::Arc<dyn Fn(i64) + Send + Sync>;
static FRONTMOST_CLIPBOARD_OBSERVER: Mutex<Option<FrontmostClipboardObserver>> = Mutex::new(None);
static ACTIVATION_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Registers a callback invoked with the latest pasteboard change count when the frontmost app changes.
pub(crate) fn set_frontmost_clipboard_observer(observer: impl Fn(i64) + Send + Sync + 'static) {
    *nami::lock_or_recover(&FRONTMOST_CLIPBOARD_OBSERVER) = Some(std::sync::Arc::new(observer));
}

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
const NAMI_BUNDLE_ID: &str = nami::APP_BUNDLE_ID;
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
            let version = clipboard_version();
            nami::lock_or_recover(&CLIPBOARD_FOCUS).observe_snapshot(
                Some(snapshot),
                version,
                self_pid,
                true,
            );
            if let Some(target) = target {
                if target.pid != self_pid {
                    remember_foreign_frontmost(target);
                }
            }
            let observer = nami::lock_or_recover(&FRONTMOST_CLIPBOARD_OBSERVER).clone();
            if let Some(observer) = observer {
                observer(version);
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
    fn CGEventSourceSecondsSinceLastEventType(state_id: i32, event_type: u32) -> f64;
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
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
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

unsafe fn target_from_metadata(
    application: &AnyObject,
    pid: i32,
    bundle_id: Option<&str>,
    bundle_path: Option<&str>,
    executable_path: Option<&str>,
) -> Option<Target> {
    if pid <= 0 {
        return None;
    }
    // launchDate is unavailable for some system-managed applications on
    // current macOS versions; a missing value must not discard the target.
    let date: Option<Retained<AnyObject>> = msg_send![application, launchDate];
    let started = date
        .as_ref()
        .map_or(0.0, |date| msg_send![date, timeIntervalSince1970]);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if let Some(bundle) = bundle_id {
        bundle.hash(&mut hasher);
    }
    if let Some(path) = bundle_path {
        path.hash(&mut hasher);
    }
    if let Some(path) = executable_path {
        path.hash(&mut hasher);
    }
    Some(Target {
        pid,
        started,
        bundle: hasher.finish(),
    })
}

unsafe fn app_snapshot(application: &AnyObject) -> AppSnapshot {
    let pid: i32 = msg_send![application, processIdentifier];
    // NSApplicationActivationPolicyRegular = 0
    let activation_policy: isize = msg_send![application, activationPolicy];
    let is_regular = activation_policy == 0;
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
    let target = target_from_metadata(
        application,
        pid,
        bundle_id.as_deref(),
        bundle_path.as_deref(),
        executable_path.as_deref(),
    );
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
    let bundle_id = bundle_identifier(application);
    let bundle_url: Option<Retained<NSURL>> = msg_send![application, bundleURL];
    let bundle_path = bundle_url
        .and_then(|url| url.path())
        .map(|path| path.to_string());
    let executable_url: Option<Retained<NSURL>> = msg_send![application, executableURL];
    let executable_path = executable_url
        .and_then(|url| url.path())
        .map(|path| path.to_string());
    target_from_metadata(
        application,
        pid,
        bundle_id.as_deref(),
        bundle_path.as_deref(),
        executable_path.as_deref(),
    )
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
    if let Some(trusted) = pickers_and_paste::accessibility_all_apps_trusted() {
        return trusted;
    }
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

static INSTANCE_LOCK: Mutex<Option<std::fs::File>> = Mutex::new(None);

pub(crate) fn ensure_single_instance_or_activate() -> bool {
    if cfg!(feature = "ui-tests") {
        return true;
    }
    use std::fs::OpenOptions;
    use std::os::fd::AsRawFd;
    use std::path::PathBuf;

    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;

    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }

    let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) else {
        return true;
    };
    let dir = PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join(NAMI_BUNDLE_ID);
    if std::fs::create_dir_all(&dir).is_err() {
        return true;
    }
    let lock_path = dir.join(".instance.lock");
    let Ok(file) = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(lock_path)
    else {
        return true;
    };
    // Hold an exclusive advisory lock for the process lifetime so `open -n` or CLI launches
    // cannot run two instances concurrently against the same SQLite database and shortcuts.
    loop {
        if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
            *nami::lock_or_recover(&INSTANCE_LOCK) = Some(file);
            return true;
        }
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if err.kind() == std::io::ErrorKind::WouldBlock {
            unsafe {
                let apps: Retained<NSArray<AnyObject>> = msg_send![
                    class!(NSRunningApplication),
                    runningApplicationsWithBundleIdentifier: &*NSString::from_str(NAMI_BUNDLE_ID)
                ];
                let current_pid = std::process::id() as i32;
                for app in apps.iter() {
                    let pid: i32 = msg_send![&*app, processIdentifier];
                    if pid != current_pid {
                        let _: bool = msg_send![&*app, activateWithOptions: 1usize << 1];
                        break;
                    }
                }
            }
            return false;
        }
        // Fail open on filesystems that do not support advisory `flock`.
        return true;
    }
}

pub(crate) fn release_single_instance_lock() {
    *nami::lock_or_recover(&INSTANCE_LOCK) = None;
}

mod enlarged_preview;
mod icons_and_drag;
mod pickers_and_paste;

pub use enlarged_preview::*;
pub use icons_and_drag::*;
pub use pickers_and_paste::*;

#[cfg(test)]
mod tests;
