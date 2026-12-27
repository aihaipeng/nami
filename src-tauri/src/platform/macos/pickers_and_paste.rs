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
