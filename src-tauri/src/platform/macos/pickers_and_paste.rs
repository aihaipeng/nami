#[allow(unused_imports)]
use super::*;

pub(crate) fn pick_wallpaper_open_path(
    window: &tauri::Window,
    zh: bool,
    complete: impl FnOnce(Result<Option<std::path::PathBuf>, String>) + 'static,
) -> Result<(), String> {
    use std::cell::Cell;
    unsafe {
        let parent = window.ns_window().map_err(|_| "wallpaper_dialog_failed")?;
        let parent = parent.cast::<AnyObject>();
        let visible: bool = msg_send![parent, isVisible];
        let sheet: *mut AnyObject = msg_send![parent, attachedSheet];
        if !visible || !sheet.is_null() {
            return Err("wallpaper_dialog_failed".into());
        }
        let panel: Retained<AnyObject> = msg_send![class!(NSOpenPanel), openPanel];
        let _: () = msg_send![&*panel, setCanChooseFiles: true];
        let _: () = msg_send![&*panel, setCanChooseDirectories: false];
        let _: () = msg_send![&*panel, setAllowsMultipleSelection: false];
        let mut allowed_types: Vec<Retained<AnyObject>> = Vec::new();
        for identifier in [
            ns_string!("public.png"),
            ns_string!("public.jpeg"),
            ns_string!("org.webmproject.webp"),
            ns_string!("public.heic"),
            ns_string!("public.heif"),
            ns_string!("public.avif"),
        ] {
            let ut: Option<Retained<AnyObject>> =
                msg_send![class!(UTType), typeWithIdentifier: identifier];
            if let Some(ut) = ut {
                allowed_types.push(ut);
            }
        }
        if !allowed_types.is_empty() {
            let types = NSArray::from_retained_slice(&allowed_types);
            let _: () = msg_send![&*panel, setAllowedContentTypes: &*types];
        }
        let (message, prompt) = if zh {
            (
                ns_string!("选择 1 张静态图片作为背景（PNG、JPG、WebP、HEIC、AVIF，≤ 20 MB）。"),
                ns_string!("选择"),
            )
        } else {
            (
                ns_string!(
                    "Choose 1 static image as your background (PNG, JPG, WebP, HEIC, AVIF, up to 20 MB)."
                ),
                ns_string!("Choose"),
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
            complete(match response {
                1 => {
                    let url: Option<Retained<NSURL>> = msg_send![&*result_panel, URL];
                    url.and_then(|url| url.path())
                        .map(|path| Some(path.to_string().into()))
                        .ok_or_else(|| "wallpaper_dialog_failed".into())
                }
                0 => Ok(None),
                _ => Err("wallpaper_dialog_failed".into()),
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

// Cross-platform: Windows-only picker candidate enumeration, progressive icon loading, and
// app-paths.json pin lifecycle hooks; macOS uses native NSOpenPanel directly.
pub(crate) fn list_excluded_app_candidates(
) -> Vec<crate::clipboard_preferences::ExcludedAppCandidate> {
    Vec::new()
}

pub(crate) fn load_excluded_app_candidate_icons(
    _bundle_ids: &[String],
) -> std::collections::HashMap<String, String> {
    std::collections::HashMap::new()
}

pub(crate) fn set_excluded_apps_pinned(
    _bundle_ids: &[String],
    _pinned: bool,
    _refresh_from_catalog: bool,
) {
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

pub(super) fn canonical_app_bundle_path(path: &std::path::Path) -> Option<std::path::PathBuf> {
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
pub(super) struct CachedAppPresentation {
    pub(super) bundle_id: Option<String>,
    pub(super) name: Option<String>,
    pub(super) icon_png: Option<Vec<u8>>,
}

impl CachedAppPresentation {
    fn from_png(
        bundle_id: Option<String>,
        name: Option<String>,
        icon_png: Option<Vec<u8>>,
    ) -> Self {
        Self {
            bundle_id,
            name,
            icon_png,
        }
    }

    pub(super) fn icon_data_url(&self) -> Option<String> {
        self.icon_png.as_deref().map(png_bytes_data_url)
    }
}

pub(super) struct AppIconCache {
    pub(super) entries: nami::sieve_cache::SieveCache<String, CachedAppPresentation>,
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

    pub(super) fn prune_expired(&mut self) {
        self.entries.prune_expired();
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}

static APP_ICON_CACHE: OnceLock<Mutex<AppIconCache>> = OnceLock::new();

pub(super) fn app_icon_cache() -> &'static Mutex<AppIconCache> {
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

pub(super) unsafe fn workspace_bundle_path_for_id(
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

pub(super) unsafe fn running_app_for_bundle_id(bundle_id: &str) -> Option<Retained<AnyObject>> {
    let apps: Option<Retained<NSArray<AnyObject>>> = msg_send![
        class!(NSRunningApplication),
        runningApplicationsWithBundleIdentifier: &*NSString::from_str(bundle_id)
    ];
    apps?.firstObject()
}

pub(super) fn lookup_bundle_presentation(bundle_id: &str) -> Option<CachedAppPresentation> {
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
        CachedAppPresentation::from_png(
            canonical_id.or_else(|| Some(bundle_id.to_owned())),
            name,
            icon_png,
        )
    });
    let found = entry.name.is_some() || entry.icon_png.is_some();
    nami::lock_or_recover(app_icon_cache()).insert(cache_key, entry.clone());
    found.then_some(entry)
}

pub(super) fn app_info_for_bundle_id_with_id(
    bundle_id: &str,
) -> Option<(Option<String>, serde_json::Value)> {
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

pub(super) fn universal_clipboard_app_info() -> serde_json::Value {
    let icon_data_url = lookup_bundle_presentation(UNIVERSAL_CLIPBOARD_BUNDLE_ID)
        .and_then(|entry| entry.icon_data_url())
        .or_else(generic_app_icon_data_url);
    serde_json::json!({
        "bundleId": UNIVERSAL_CLIPBOARD_BUNDLE_ID,
        "name": "Universal Clipboard",
        "iconDataUrl": icon_data_url,
    })
}

pub(super) fn resolve_snapshot_app_info(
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
            .and_then(|entry| entry.icon_png);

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
                if let Some(key) = cache_key {
                    nami::lock_or_recover(app_icon_cache()).insert(
                        key,
                        CachedAppPresentation::from_png(
                            bundle_id.clone(),
                            Some(name.clone()),
                            icon_png.clone(),
                        ),
                    );
                }
                icon_png
            })
            .as_deref()
            .map(png_bytes_data_url)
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

const RTLD_LAZY: std::ffi::c_int = 0x1;
const RTLD_DEFAULT: *mut c_void = (-2isize) as *mut c_void;
const TCC_ACCESS_PREFLIGHT_UNKNOWN: std::ffi::c_int = 2;
#[cfg(not(feature = "ui-tests"))]
const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1 << 0;
#[cfg(not(feature = "ui-tests"))]
const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
#[cfg(not(feature = "ui-tests"))]
const K_CG_NULL_WINDOW_ID: u32 = 0;
#[cfg(not(feature = "ui-tests"))]
const NS_APPLICATION_ACTIVATE_IGNORING_OTHER_APPS: usize = 1 << 1;

#[cfg(not(feature = "ui-tests"))]
const SYSTEM_SETTINGS_BUNDLE_ID: &str = "com.apple.systempreferences";
#[cfg(not(feature = "ui-tests"))]
const AUTH_WARN_BUNDLE_ID: &str = "com.apple.accessibility.universalAccessAuthWarn";
#[cfg(not(feature = "ui-tests"))]
const USER_NOTIFICATION_CENTER_BUNDLE_ID: &str = "com.apple.UserNotificationCenter";
#[cfg(not(feature = "ui-tests"))]
const CORE_SERVICES_UI_AGENT_BUNDLE_ID: &str = "com.apple.CoreServicesUIAgent";
#[cfg(any(test, not(feature = "ui-tests")))]
const PRIVACY_ROOT_URL: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension";
const PRIVACY_ACCESSIBILITY_ANCHOR: &str = "Privacy_Accessibility";
const PRIVACY_SCREEN_CAPTURE_ANCHOR: &str = "Privacy_ScreenCapture";
const PRIVACY_FULL_DISK_ACCESS_ANCHOR: &str = "Privacy_AllFiles";
#[cfg(not(feature = "ui-tests"))]
const PERMISSION_PROMPT_FALLBACK_DELAY: std::time::Duration = std::time::Duration::from_millis(350);
#[cfg(not(feature = "ui-tests"))]
const PRIVACY_PANE_SWITCH_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

static ACCESSIBILITY_PROMPTED_ONCE: AtomicBool = AtomicBool::new(false);
static SCREEN_RECORDING_PROMPTED_ONCE: AtomicBool = AtomicBool::new(false);
static TCC_CHANGE_EPOCH: AtomicU64 = AtomicU64::new(0);
static PROMPT_FALLBACK_GENERATION: AtomicU64 = AtomicU64::new(0);
static OPEN_SETTINGS_GENERATION: AtomicU64 = AtomicU64::new(0);
#[cfg(not(feature = "ui-tests"))]
static LAST_OPENED_SETTINGS_ANCHOR: Mutex<Option<&'static str>> = Mutex::new(None);

#[cfg(not(feature = "ui-tests"))]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> *const c_void;
}

unsafe extern "C" {
    fn dlopen(path: *const std::ffi::c_char, mode: std::ffi::c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
    fn notify_register_dispatch(
        name: *const std::ffi::c_char,
        out_token: *mut std::ffi::c_int,
        queue: *mut c_void,
        handler: *const c_void,
    ) -> u32;
    fn sysctlbyname(
        name: *const std::ffi::c_char,
        oldp: *mut c_void,
        oldlenp: *mut usize,
        newp: *const c_void,
        newlen: usize,
    ) -> std::ffi::c_int;
}

/// Subscribes once to macOS `tccd`'s `com.apple.tcc.access.changed` Darwin notification
/// so permission toggles in System Settings reflect immediately even while Nami is unfocused.
pub(crate) fn install_permission_observer(on_change: impl Fn() + Send + Sync + 'static) {
    const QOS_CLASS_UTILITY: isize = 0x11;
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        let queue = unsafe { dispatch_get_global_queue(QOS_CLASS_UTILITY, 0) };
        if queue.is_null() {
            return;
        }
        let block = RcBlock::new(move |_token: std::ffi::c_int| {
            TCC_CHANGE_EPOCH.fetch_add(1, Ordering::SeqCst);
            on_change();
        });
        let mut token: std::ffi::c_int = 0;
        let status = unsafe {
            notify_register_dispatch(
                c"com.apple.tcc.access.changed".as_ptr(),
                &mut token,
                queue,
                (&*block as *const block2::Block<dyn Fn(std::ffi::c_int)>).cast::<c_void>(),
            )
        };
        if status != 0 {
            eprintln!(
                "macos permission observer: notify_register_dispatch failed with status {status}"
            );
        }
    });
}

#[cfg(not(feature = "ui-tests"))]
fn current_frontmost_bundle_id() -> Option<String> {
    unsafe {
        let app = frontmost()?;
        let bundle_id: Option<Retained<NSString>> = msg_send![&*app, bundleIdentifier];
        bundle_id.map(|id| id.to_string())
    }
}

#[cfg(not(feature = "ui-tests"))]
fn running_app_pids(bundle_id: &str) -> Vec<i32> {
    unsafe {
        let id = NSString::from_str(bundle_id);
        let apps: Retained<AnyObject> = msg_send![
            class!(NSRunningApplication),
            runningApplicationsWithBundleIdentifier: &*id
        ];
        let count: usize = msg_send![&*apps, count];
        let mut pids = Vec::with_capacity(count);
        for index in 0..count {
            let app: *mut AnyObject = msg_send![&*apps, objectAtIndex: index];
            if app.is_null() {
                continue;
            }
            let terminated: bool = msg_send![app, isTerminated];
            if terminated {
                continue;
            }
            let pid: i32 = msg_send![app, processIdentifier];
            if pid > 0 {
                pids.push(pid);
            }
        }
        pids
    }
}

#[cfg(not(feature = "ui-tests"))]
fn app_has_visible_window(bundle_id: &str) -> bool {
    let pids = running_app_pids(bundle_id);
    if pids.is_empty() {
        return false;
    }
    unsafe {
        let raw_list = CGWindowListCopyWindowInfo(
            K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
            K_CG_NULL_WINDOW_ID,
        );
        if raw_list.is_null() {
            return false;
        }
        let array = raw_list.cast::<AnyObject>();
        let count: usize = msg_send![array, count];
        let mut found = false;
        for index in 0..count {
            let dict: *mut AnyObject = msg_send![array, objectAtIndex: index];
            if dict.is_null() {
                continue;
            }
            let pid_num: *mut AnyObject =
                msg_send![dict, objectForKey: ns_string!("kCGWindowOwnerPID")];
            if pid_num.is_null() {
                continue;
            }
            let owner_pid: i32 = msg_send![pid_num, intValue];
            if !pids.contains(&owner_pid) {
                continue;
            }
            let layer_num: *mut AnyObject =
                msg_send![dict, objectForKey: ns_string!("kCGWindowLayer")];
            let layer: i32 = if layer_num.is_null() {
                0
            } else {
                msg_send![layer_num, intValue]
            };
            // Native TCC alerts live on normal (0) or floating/modal (> 0) window layers.
            if layer >= 0 {
                found = true;
                break;
            }
        }
        CFRelease(raw_list);
        found
    }
}

#[cfg(not(feature = "ui-tests"))]
fn is_permission_ui_visible() -> bool {
    matches!(
        current_frontmost_bundle_id().as_deref(),
        Some(AUTH_WARN_BUNDLE_ID)
            | Some(SYSTEM_SETTINGS_BUNDLE_ID)
            | Some(USER_NOTIFICATION_CENTER_BUNDLE_ID)
            | Some(CORE_SERVICES_UI_AGENT_BUNDLE_ID)
    ) || app_has_visible_window(AUTH_WARN_BUNDLE_ID)
        || app_has_visible_window(USER_NOTIFICATION_CENTER_BUNDLE_ID)
        || app_has_visible_window(CORE_SERVICES_UI_AGENT_BUNDLE_ID)
}

type TccAccessPreflightFn = unsafe extern "C" fn(*const c_void, *const c_void) -> std::ffi::c_int;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PermissionPromptAction {
    PromptSystem,
    OpenSettings,
    None,
}

pub(super) fn decide_permission_request_action(
    already_granted: bool,
    tcc_has_no_entry: Option<bool>,
    already_prompted_in_process: bool,
    open_settings_if_denied: bool,
) -> PermissionPromptAction {
    if already_granted {
        return PermissionPromptAction::None;
    }
    // Always cap native prompting at once per process: on macOS 27+, `TCCAccessPreflight`
    // for ScreenCapture still returns 2/unknown even after a denied entry exists, so repeat
    // clicks must fall straight through to System Settings.
    let can_show_system_prompt = !already_prompted_in_process && tcc_has_no_entry.unwrap_or(true);
    if can_show_system_prompt {
        PermissionPromptAction::PromptSystem
    } else if open_settings_if_denied {
        PermissionPromptAction::OpenSettings
    } else {
        PermissionPromptAction::None
    }
}

#[cfg(any(test, not(feature = "ui-tests")))]
pub(super) fn privacy_settings_urls(anchor: &str) -> (String, String) {
    (
        format!("{PRIVACY_ROOT_URL}?{anchor}"),
        format!("x-apple.systempreferences:com.apple.preference.security?{anchor}"),
    )
}

unsafe fn create_cf_single_entry_dict(key: *const c_void, value: *const c_void) -> *const c_void {
    CFDictionaryCreate(
        std::ptr::null(),
        &key,
        &value,
        1,
        &raw const kCFTypeDictionaryKeyCallBacks,
        &raw const kCFTypeDictionaryValueCallBacks,
    )
}

#[derive(Clone, Copy)]
struct SendConstPtr(*const c_void);
unsafe impl Send for SendConstPtr {}
unsafe impl Sync for SendConstPtr {}

pub(super) fn parse_macos_version(product_version: &str) -> Option<(u32, u32)> {
    let mut parts = product_version.trim().split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = match parts.next() {
        Some(part) if !part.is_empty() => part.parse().ok()?,
        _ => 0,
    };
    Some((major, minor))
}

pub(super) fn macos_version_at_least(
    version: Option<(u32, u32)>,
    min_major: u32,
    min_minor: u32,
) -> bool {
    version.is_some_and(|v| v >= (min_major, min_minor))
}

fn macos_version() -> Option<(u32, u32)> {
    static VERSION: OnceLock<Option<(u32, u32)>> = OnceLock::new();
    *VERSION.get_or_init(|| {
        let mut size: usize = 0;
        let query = unsafe {
            sysctlbyname(
                c"kern.osproductversion".as_ptr(),
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null(),
                0,
            )
        };
        if query != 0 || size == 0 || size > 64 {
            return None;
        }
        let mut buffer = vec![0u8; size];
        let read = unsafe {
            sysctlbyname(
                c"kern.osproductversion".as_ptr(),
                buffer.as_mut_ptr().cast::<c_void>(),
                &mut size,
                std::ptr::null(),
                0,
            )
        };
        if read != 0 {
            return None;
        }
        let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
        let version = std::str::from_utf8(&buffer[..end]).ok()?;
        parse_macos_version(version)
    })
}

/// On macOS 27.3+, Apple allows per-app scoped Accessibility grants where plain
/// `AXIsProcessTrusted()` returns `true` even when system-wide control is denied.
/// Resolve the public 27.3 HIServices constants dynamically to verify all-apps trust.
pub(super) fn accessibility_all_apps_trusted() -> Option<bool> {
    if !macos_version_at_least(macos_version(), 27, 3) {
        return None;
    }
    static ALL_APPS_CONSTANTS: OnceLock<Option<(SendConstPtr, SendConstPtr)>> = OnceLock::new();
    let (key, value) = (*ALL_APPS_CONSTANTS.get_or_init(|| unsafe {
        let key_sym = dlsym(
            RTLD_DEFAULT,
            c"kAXTrustedCheckOptionTargetBundleIdentifier".as_ptr(),
        );
        let value_sym = dlsym(
            RTLD_DEFAULT,
            c"kAXTrustedCheckTargetAllApplications".as_ptr(),
        );
        if key_sym.is_null() || value_sym.is_null() {
            return None;
        }
        let key_ref = *(key_sym.cast::<*const c_void>());
        let value_ref = *(value_sym.cast::<*const c_void>());
        if key_ref.is_null() || value_ref.is_null() {
            return None;
        }
        Some((SendConstPtr(key_ref), SendConstPtr(value_ref)))
    }))?;
    unsafe {
        let options = create_cf_single_entry_dict(key.0, value.0);
        if options.is_null() {
            return None;
        }
        let trusted = AXIsProcessTrustedWithOptions(options);
        CFRelease(options);
        Some(trusted)
    }
}

pub(super) fn decide_accessibility_request_action(
    already_granted: bool,
    os_version: Option<(u32, u32)>,
    tcc_has_no_entry: Option<bool>,
    already_prompted_in_process: bool,
) -> PermissionPromptAction {
    if already_granted {
        return PermissionPromptAction::None;
    }
    // Starting in macOS 27.3 ("System & App Protection Override"), the legacy prompt
    // no longer pre-populates the main list and can offer per-app access; open the
    // settings pane directly after querying all-apps trust (which registers Nami under
    // the '+' -> Recently Requested menu).
    if macos_version_at_least(os_version, 27, 3) {
        return PermissionPromptAction::OpenSettings;
    }
    decide_permission_request_action(false, tcc_has_no_entry, already_prompted_in_process, true)
}

fn tcc_access_preflight() -> Option<TccAccessPreflightFn> {
    static PREFLIGHT: OnceLock<Option<TccAccessPreflightFn>> = OnceLock::new();
    *PREFLIGHT.get_or_init(|| unsafe {
        let handle = dlopen(
            c"/System/Library/PrivateFrameworks/TCC.framework/TCC".as_ptr(),
            RTLD_LAZY,
        );
        if handle.is_null() {
            return None;
        }
        let sym = dlsym(handle, c"TCCAccessPreflight".as_ptr());
        if sym.is_null() {
            return None;
        }
        Some(std::mem::transmute::<*mut c_void, TccAccessPreflightFn>(
            sym,
        ))
    })
}

/// Returns `Some(true)` when macOS has no TCC entry yet for `service` (so a native
/// prompt will be presented), `Some(false)` when an entry already exists (so a prompt
/// call is a silent no-op and we should open System Settings directly), or `None` if
/// TCC preflight is unavailable.
fn tcc_has_no_entry(service: &NSString) -> Option<bool> {
    let preflight = tcc_access_preflight()?;
    let status = unsafe {
        preflight(
            (service as *const NSString).cast::<c_void>(),
            std::ptr::null(),
        )
    };
    Some(status == TCC_ACCESS_PREFLIGHT_UNKNOWN)
}

#[cfg(not(feature = "ui-tests"))]
fn open_workspace_url(raw_url: &str) -> bool {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let ns_url = NSString::from_str(raw_url);
        if let Some(url) = NSURL::URLWithString(&ns_url) {
            msg_send![workspace, openURL: &*url]
        } else {
            false
        }
    }
}

#[cfg(not(feature = "ui-tests"))]
fn activate_system_settings() {
    unsafe {
        let id = NSString::from_str(SYSTEM_SETTINGS_BUNDLE_ID);
        let apps: Retained<AnyObject> = msg_send![
            class!(NSRunningApplication),
            runningApplicationsWithBundleIdentifier: &*id
        ];
        let count: usize = msg_send![&*apps, count];
        for index in 0..count {
            let app: *mut AnyObject = msg_send![&*apps, objectAtIndex: index];
            if app.is_null() {
                continue;
            }
            let terminated: bool = msg_send![app, isTerminated];
            if !terminated {
                let _: bool = msg_send![
                    app,
                    activateWithOptions: NS_APPLICATION_ACTIVATE_IGNORING_OTHER_APPS
                ];
                break;
            }
        }
    }
}

#[cfg(not(feature = "ui-tests"))]
fn open_privacy_target_now(anchor: &str) {
    let (modern_url, legacy_url) = privacy_settings_urls(anchor);
    if !open_workspace_url(&modern_url) {
        let _ = open_workspace_url(&legacy_url);
    }
    activate_system_settings();
}

fn open_privacy_settings(anchor: &'static str) {
    PROMPT_FALLBACK_GENERATION.fetch_add(1, Ordering::SeqCst);
    let generation = OPEN_SETTINGS_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    #[cfg(not(feature = "ui-tests"))]
    {
        let already_running = !running_app_pids(SYSTEM_SETTINGS_BUNDLE_ID).is_empty();
        let previous = {
            let mut last = nami::lock_or_recover(&LAST_OPENED_SETTINGS_ANCHOR);
            let prev = *last;
            *last = Some(anchor);
            prev
        };
        // On macOS 27.3+, `Privacy_AllFiles` lands on the Privacy & Security root page directly,
        // so skip the redundant root-pop hop for Full Disk Access.
        let skip_root_hop = anchor == PRIVACY_FULL_DISK_ACCESS_ANCHOR
            && macos_version_at_least(macos_version(), 27, 3);
        if already_running && previous != Some(anchor) && !skip_root_hop {
            // macOS System Settings often ignores direct anchor-to-anchor swaps inside the
            // Privacy & Security extension; popping to the extension root first makes
            // switching between Accessibility, Screen Recording, and Full Disk Access reliable.
            let _ = open_workspace_url(PRIVACY_ROOT_URL);
            activate_system_settings();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(PRIVACY_PANE_SWITCH_DELAY).await;
                defer_on_main(move || {
                    if OPEN_SETTINGS_GENERATION.load(Ordering::SeqCst) != generation {
                        return;
                    }
                    open_privacy_target_now(anchor);
                });
            });
        } else {
            open_privacy_target_now(anchor);
        }
    }
    #[cfg(feature = "ui-tests")]
    {
        let _ = (anchor, generation);
    }
}

fn schedule_prompt_fallback_to_settings(
    anchor: &'static str,
    epoch_before: u64,
    is_granted: fn() -> bool,
) {
    #[cfg(not(feature = "ui-tests"))]
    {
        let generation = PROMPT_FALLBACK_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(PERMISSION_PROMPT_FALLBACK_DELAY).await;
            defer_on_main(move || {
                if PROMPT_FALLBACK_GENERATION.load(Ordering::SeqCst) != generation {
                    return;
                }
                if is_granted()
                    || TCC_CHANGE_EPOCH.load(Ordering::SeqCst) != epoch_before
                    || is_permission_ui_visible()
                {
                    return;
                }
                open_privacy_settings(anchor);
            });
        });
    }
    #[cfg(feature = "ui-tests")]
    let _ = (anchor, epoch_before, is_granted);
}

fn trigger_accessibility_prompt() -> bool {
    unsafe {
        let options = create_cf_single_entry_dict(kAXTrustedCheckOptionPrompt, kCFBooleanTrue);
        if options.is_null() {
            return false;
        }
        let trusted = AXIsProcessTrustedWithOptions(options);
        CFRelease(options);
        trusted
    }
}

fn trigger_screen_capture_kit_prompt(
    fallback_anchor: Option<&'static str>,
    epoch_before: u64,
) -> bool {
    static SC_CLASS: OnceLock<Option<&'static objc2::runtime::AnyClass>> = OnceLock::new();
    let cls = *SC_CLASS.get_or_init(|| unsafe {
        let handle = dlopen(
            c"/System/Library/Frameworks/ScreenCaptureKit.framework/ScreenCaptureKit".as_ptr(),
            RTLD_LAZY,
        );
        if handle.is_null() {
            return None;
        }
        objc2::runtime::AnyClass::get(c"SCShareableContent")
    });
    let Some(cls) = cls else {
        return false;
    };
    let generation = PROMPT_FALLBACK_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let started_at = std::time::Instant::now();
    // Wrap Objective-C invocation in an autoreleasepool because callers like `selection.rs`
    // invoke `request_screen_recording(false)` from a Tokio `spawn_blocking` worker thread.
    objc2::rc::autoreleasepool(|_| unsafe {
        let handler = RcBlock::new(move |content: *mut AnyObject, error: *mut AnyObject| {
            #[cfg(not(feature = "ui-tests"))]
            if let Some(anchor) = fallback_anchor {
                // When macOS presents the native Screen Recording consent alert, the completion
                // handler stays pending until the user responds; an immediate error while no
                // TCC change or permission UI occurred indicates macOS silently suppressed the
                // prompt (e.g., an existing denied record), so fall back to System Settings.
                if content.is_null()
                    && !error.is_null()
                    && started_at.elapsed() < PERMISSION_PROMPT_FALLBACK_DELAY
                {
                    defer_on_main(move || {
                        if PROMPT_FALLBACK_GENERATION.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        if screen_recording()
                            || TCC_CHANGE_EPOCH.load(Ordering::SeqCst) != epoch_before
                            || is_permission_ui_visible()
                        {
                            return;
                        }
                        open_privacy_settings(anchor);
                    });
                }
            }
            #[cfg(feature = "ui-tests")]
            let _ = (
                content,
                error,
                fallback_anchor,
                epoch_before,
                generation,
                started_at,
            );
        });
        let _: () = msg_send![cls, getShareableContentWithCompletionHandler: &*handler];
    });
    true
}

pub fn request_accessibility() -> bool {
    if accessibility() {
        return true;
    }
    match decide_accessibility_request_action(
        false,
        macos_version(),
        tcc_has_no_entry(ns_string!("kTCCServiceAccessibility")),
        ACCESSIBILITY_PROMPTED_ONCE.load(Ordering::SeqCst),
    ) {
        PermissionPromptAction::PromptSystem => {
            if ACCESSIBILITY_PROMPTED_ONCE.swap(true, Ordering::SeqCst) {
                open_privacy_settings(PRIVACY_ACCESSIBILITY_ANCHOR);
                return false;
            }
            let epoch_before = TCC_CHANGE_EPOCH.load(Ordering::SeqCst);
            let trusted = trigger_accessibility_prompt();
            if !trusted {
                schedule_prompt_fallback_to_settings(
                    PRIVACY_ACCESSIBILITY_ANCHOR,
                    epoch_before,
                    accessibility,
                );
            }
            trusted
        }
        PermissionPromptAction::OpenSettings => {
            open_privacy_settings(PRIVACY_ACCESSIBILITY_ANCHOR);
            false
        }
        PermissionPromptAction::None => false,
    }
}

pub fn request_screen_recording(open_settings_if_denied: bool) -> bool {
    if screen_recording() {
        return true;
    }
    match decide_permission_request_action(
        false,
        tcc_has_no_entry(ns_string!("kTCCServiceScreenCapture")),
        SCREEN_RECORDING_PROMPTED_ONCE.load(Ordering::SeqCst),
        open_settings_if_denied,
    ) {
        PermissionPromptAction::PromptSystem => {
            if SCREEN_RECORDING_PROMPTED_ONCE.swap(true, Ordering::SeqCst) {
                if open_settings_if_denied {
                    open_privacy_settings(PRIVACY_SCREEN_CAPTURE_ANCHOR);
                }
                return false;
            }
            let epoch_before = TCC_CHANGE_EPOCH.load(Ordering::SeqCst);
            let fallback_anchor = open_settings_if_denied.then_some(PRIVACY_SCREEN_CAPTURE_ANCHOR);
            // On macOS 15+, `CGRequestScreenCaptureAccess()` frequently fails to present the
            // system consent alert or register the app in Screen Recording; requesting
            // `SCShareableContent` triggers the native prompt, populates the TCC list, and
            // reports silent suppression through its completion handler without racing a live alert.
            if macos_version_at_least(macos_version(), 15, 0)
                && trigger_screen_capture_kit_prompt(fallback_anchor, epoch_before)
            {
                return screen_recording();
            }
            let granted = unsafe { CGRequestScreenCaptureAccess() };
            if !granted && open_settings_if_denied {
                schedule_prompt_fallback_to_settings(
                    PRIVACY_SCREEN_CAPTURE_ANCHOR,
                    epoch_before,
                    screen_recording,
                );
            }
            granted
        }
        PermissionPromptAction::OpenSettings => {
            open_privacy_settings(PRIVACY_SCREEN_CAPTURE_ANCHOR);
            false
        }
        PermissionPromptAction::None => false,
    }
}

pub fn request_full_disk_access() -> bool {
    let granted = full_disk_access();
    if !granted {
        open_privacy_settings(PRIVACY_FULL_DISK_ACCESS_ANCHOR);
    }
    granted
}

// Native UI fixtures never read or replace the user's general pasteboard.
pub(crate) unsafe fn runtime_pasteboard() -> *mut AnyObject {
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

const K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION_STATE: i32 = 0;
const K_CG_ANY_INPUT_EVENT_TYPE: u32 = u32::MAX;

/// Returns elapsed time since the last combined-session HID input event, if available.
pub(crate) fn hid_idle_duration() -> Option<std::time::Duration> {
    let seconds = unsafe {
        CGEventSourceSecondsSinceLastEventType(
            K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION_STATE,
            K_CG_ANY_INPUT_EVENT_TYPE,
        )
    };
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    std::time::Duration::try_from_secs_f64(seconds).ok()
}

pub fn write_text(text: &str) -> Result<i64, (&'static str, Option<i64>)> {
    objc2::rc::autoreleasepool(|_| unsafe {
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
    })
}

// Command down, V down, V up, Command up. Flags match a physical Cmd+V.
pub(super) fn paste_chord() -> [(u16, bool, u64); 4] {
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
pub(super) fn is_uttype_only_extension(ext: &str) -> bool {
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
pub(super) struct FileIconCacheKey {
    pub(super) path: String,
    pub(super) exists: bool,
    pub(super) is_dir: bool,
    pub(super) len: u64,
    pub(super) mtime_secs: u64,
    pub(super) mtime_nanos: u32,
}

pub(super) struct FileIconCache {
    pub(super) entries: nami::sieve_cache::SieveCache<FileIconCacheKey, Option<Vec<u8>>>,
    pub(super) by_ext: nami::sieve_cache::SieveCache<String, Option<Vec<u8>>>,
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

pub(super) fn file_icon_cache() -> &'static Mutex<FileIconCache> {
    static CACHE: OnceLock<Mutex<FileIconCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(FileIconCache::default()))
}
