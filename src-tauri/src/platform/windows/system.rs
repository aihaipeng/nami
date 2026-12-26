use std::collections::HashMap;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use nami::clipboard::open_target::OpenExecution;
use nami::model::{AppearanceMode, SavedWindowSizes};
use nami::sieve_cache::SieveCache;
use windows::core::{w, PCSTR, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICImagingFactory,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_BINARY, REG_OPTION_NON_VOLATILE, REG_SZ,
    RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SHCreateMemStream, SHGetFileInfoW, SHGetImageList,
    SHOpenFolderAndSelectItems, ShellExecuteW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
    SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHIL_EXTRALARGE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, HICON, ICONINFO, SW_SHOWNORMAL,
};

const MAX_ICON_CACHE_ENTRIES: usize = 128;
const MAX_ICON_CACHE_BYTES: usize = 2 * 1024 * 1024;
const MAX_APP_META_ENTRIES: usize = 128;

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_APPROVED_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const RUN_VALUE_NAME: &str = "Nami";

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppMetaEntry {
    exe_path: PathBuf,
    display_name: String,
    #[serde(default)]
    last_used_ms: u64,
    #[serde(default)]
    pinned: bool,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

static APP_META_CACHE: OnceLock<Mutex<Option<HashMap<String, AppMetaEntry>>>> = OnceLock::new();
static ICON_PNG_CACHE: OnceLock<Mutex<SieveCache<String, Vec<u8>>>> = OnceLock::new();
static WINDOW_SIZES_CACHE: OnceLock<Mutex<Option<SavedWindowSizes>>> = OnceLock::new();
static MAIN_APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

pub(crate) fn set_main_app_handle(app: tauri::AppHandle) {
    let _ = MAIN_APP_HANDLE.set(app);
}

pub(crate) fn defer_on_main(work: impl FnOnce() + Send + 'static) {
    if let Some(app) = MAIN_APP_HANDLE.get() {
        let _ = app.run_on_main_thread(work);
    } else {
        work();
    }
}

fn app_meta_cache() -> &'static Mutex<Option<HashMap<String, AppMetaEntry>>> {
    APP_META_CACHE.get_or_init(|| Mutex::new(None))
}

fn app_paths_file() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join("dev.local.nami").join("app-paths.json"))
}

fn load_app_meta_from_disk() -> HashMap<String, AppMetaEntry> {
    let Some(path) = app_paths_file() else {
        return HashMap::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, AppMetaEntry>>(&raw).unwrap_or_default()
}

fn persist_app_meta(map: &HashMap<String, AppMetaEntry>) {
    let Some(path) = app_paths_file() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    let _ = std::fs::create_dir_all(parent);
    let Ok(bytes) = serde_json::to_vec(map) else {
        return;
    };
    let temp = parent.join(format!(".app-paths.{}.tmp", uuid::Uuid::new_v4().simple()));
    if std::fs::write(&temp, bytes).is_ok() && nami::replace_file_atomic(&temp, &path).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
}

fn with_app_meta_map<R>(f: impl FnOnce(&mut HashMap<String, AppMetaEntry>) -> R) -> R {
    let mut guard = nami::lock_or_recover(app_meta_cache());
    let map = guard.get_or_insert_with(load_app_meta_from_disk);
    f(map)
}

fn icon_png_cache() -> &'static Mutex<SieveCache<String, Vec<u8>>> {
    ICON_PNG_CACHE.get_or_init(|| {
        Mutex::new(SieveCache::new(
            MAX_ICON_CACHE_ENTRIES,
            Some(MAX_ICON_CACHE_BYTES),
        ))
    })
}

fn window_sizes_cache() -> &'static Mutex<Option<SavedWindowSizes>> {
    WINDOW_SIZES_CACHE.get_or_init(|| Mutex::new(None))
}

fn wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_path_nul(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Windows does not require macOS Accessibility permission for auto-paste.
pub fn accessibility() -> bool {
    true
}

/// Windows does not require macOS Screen Recording TCC permission for desktop capture.
pub fn screen_recording() -> bool {
    true
}

fn register_app_exe_path_inner(bundle_id: &str, exe_path: &Path, display_name: &str, pinned: bool) {
    let now = now_epoch_ms();
    let snapshot = with_app_meta_map(|map| {
        if let Some(existing) = map.get_mut(bundle_id) {
            let changed = existing.exe_path != exe_path
                || existing.display_name != display_name
                || (pinned && !existing.pinned);
            existing.last_used_ms = now;
            if !changed {
                return None;
            }
            existing.exe_path = exe_path.to_path_buf();
            existing.display_name = display_name.to_owned();
            existing.pinned |= pinned;
            return Some(map.clone());
        }
        if map.len() >= MAX_APP_META_ENTRIES {
            // Evict least-recently-used unpinned entry first; only evict pinned if all are pinned.
            let victim = map
                .iter()
                .filter(|(_, v)| !v.pinned)
                .min_by_key(|(_, v)| v.last_used_ms)
                .or_else(|| map.iter().min_by_key(|(_, v)| v.last_used_ms))
                .map(|(k, _)| k.clone());
            if let Some(key) = victim {
                map.remove(&key);
            }
        }
        map.insert(
            bundle_id.to_owned(),
            AppMetaEntry {
                exe_path: exe_path.to_path_buf(),
                display_name: display_name.to_owned(),
                last_used_ms: now,
                pinned,
            },
        );
        Some(map.clone())
    });
    if let Some(snapshot) = snapshot {
        persist_app_meta(&snapshot);
    }
}

pub(crate) fn register_app_exe_path(bundle_id: &str, exe_path: &Path, display_name: &str) {
    register_app_exe_path_inner(bundle_id, exe_path, display_name, false);
}

pub(crate) fn register_app_exe_path_pinned(bundle_id: &str, exe_path: &Path, display_name: &str) {
    register_app_exe_path_inner(bundle_id, exe_path, display_name, true);
}

// ---------------------------------------------------------------------------
// Open / Reveal Clipboard Target
// ---------------------------------------------------------------------------

pub fn open_clipboard_target(execution: OpenExecution) -> Result<(), String> {
    match execution {
        OpenExecution::Link(url) | OpenExecution::Email(url) => shell_open_str(url.as_str()),
        OpenExecution::OpenFile(path) => shell_open_path(&path),
        OpenExecution::RevealFiles(paths) => reveal_files_in_explorer(&paths),
    }
}

fn shell_open_str(target: &str) -> Result<(), String> {
    let wide = wide_nul(target);
    let ret = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (ret.0 as isize) <= 32 {
        return Err("open_failed".into());
    }
    Ok(())
}

/// Strips Windows' `\\?\` (and `\\?\UNC\`) verbatim prefix from standard paths
/// (`<= MAX_PATH` without trailing dots/spaces) because Win32 `ShellExecuteW` and
/// `ILCreateFromPathW` reject verbatim prefixes.
pub(super) fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.as_os_str().to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        let candidate = format!(r"\\{unc}");
        if candidate.len() < 260 && !candidate.ends_with(' ') && !candidate.ends_with('.') {
            return PathBuf::from(candidate);
        }
        return path.to_path_buf();
    }
    let Some(stripped) = raw.strip_prefix(r"\\?\") else {
        return path.to_path_buf();
    };
    let bytes = stripped.as_bytes();
    let is_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    if is_drive && stripped.len() < 260 && !stripped.ends_with(' ') && !stripped.ends_with('.') {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

/// Runs a Win32 Shell operation on an STA COM apartment (`COINIT_APARTMENTTHREADED`),
/// spawning a short-lived STA worker thread if the current thread is already initialized MTA.
fn run_on_sta_com<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if hr.is_ok() {
        let out = work();
        unsafe { CoUninitialize() };
        return out;
    }
    // `RPC_E_CHANGED_MODE` (0x80010106): current thread is MTA (e.g. Tokio worker); use STA thread.
    if hr.0 == 0x8001_0106_u32 as i32 {
        return std::thread::Builder::new()
            .name("nami-shell-sta".into())
            .spawn(move || {
                let inner_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                let out = work();
                if inner_hr.is_ok() {
                    unsafe { CoUninitialize() };
                }
                out
            })
            .map_err(|_| "open_failed".to_owned())?
            .join()
            .unwrap_or_else(|_| Err("open_failed".to_owned()));
    }
    work()
}

fn shell_open_path_sta(path: &Path) -> Result<(), String> {
    let clean = strip_verbatim_prefix(path);
    let wide = wide_path_nul(&clean);
    let ret = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (ret.0 as isize) <= 32 {
        return Err("open_failed".into());
    }
    Ok(())
}

fn shell_open_path(path: &Path) -> Result<(), String> {
    let owned = path.to_path_buf();
    run_on_sta_com(move || shell_open_path_sta(&owned))
}

fn reveal_files_in_explorer(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("clipboard_file_missing".into());
    }
    let clean_paths: Vec<PathBuf> = paths.iter().map(|p| strip_verbatim_prefix(p)).collect();
    run_on_sta_com(move || {
        // Group paths by parent directory while preserving insertion order and deduplicating,
        // matching macOS `NSWorkspace.activateFileViewerSelectingURLs:` multi-folder behavior.
        let mut groups: Vec<(Option<PathBuf>, Vec<PathBuf>)> = Vec::new();
        for path in clean_paths {
            let parent = path.parent().map(Path::to_path_buf);
            if let Some((_, items)) = groups.iter_mut().find(|(p, _)| *p == parent) {
                if !items.iter().any(|existing| existing == &path) {
                    items.push(path);
                }
            } else {
                groups.push((parent, vec![path]));
            }
        }
        let mut any_ok = false;
        for (parent_opt, items) in groups {
            let Some(parent) = parent_opt else {
                if let Some(first) = items.first() {
                    if shell_open_path_sta(first).is_ok() {
                        any_ok = true;
                    }
                }
                continue;
            };
            unsafe {
                let parent_w = wide_path_nul(&parent);
                let folder_pidl = ILCreateFromPathW(PCWSTR(parent_w.as_ptr()));
                if folder_pidl.is_null() {
                    if shell_open_path_sta(&parent).is_ok() {
                        any_ok = true;
                    }
                    continue;
                }
                let mut item_pidls = Vec::with_capacity(items.len());
                for path in &items {
                    let item_w = wide_path_nul(path);
                    let pidl = ILCreateFromPathW(PCWSTR(item_w.as_ptr()));
                    if !pidl.is_null() {
                        item_pidls.push(pidl.cast_const());
                    }
                }
                let hr = if item_pidls.is_empty() {
                    SHOpenFolderAndSelectItems(folder_pidl.cast_const(), None, 0)
                } else {
                    SHOpenFolderAndSelectItems(folder_pidl.cast_const(), Some(&item_pidls), 0)
                };
                for pidl in item_pidls {
                    ILFree(Some(pidl));
                }
                ILFree(Some(folder_pidl.cast_const()));
                if hr.is_ok() {
                    any_ok = true;
                }
            }
        }
        if any_ok {
            Ok(())
        } else {
            Err("open_failed".to_owned())
        }
    })
}

// ---------------------------------------------------------------------------
// Launch at Login (HKCU\Software\Microsoft\Windows\CurrentVersion\Run + StartupApproved)
// ---------------------------------------------------------------------------

fn startup_approved_disabled() -> bool {
    let sub_key = wide_nul(STARTUP_APPROVED_SUBKEY);
    let value_name = wide_nul(RUN_VALUE_NAME);
    let mut buf = [0u8; 32];
    let mut size = buf.len() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_key.as_ptr()),
            PCWSTR(value_name.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    // Windows Task Manager marks startup items disabled when the first byte of
    // StartupApproved\Run is odd (e.g. 0x03). Even values (0x02, 0x06) are enabled.
    status.0 == 0 && size >= 1 && (buf[0] & 1) == 1
}

fn read_run_command_value() -> Option<String> {
    let sub_key = wide_nul(RUN_SUBKEY);
    let value_name = wide_nul(RUN_VALUE_NAME);
    let mut size: u32 = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_key.as_ptr()),
            PCWSTR(value_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if status.0 != 0 || size <= 2 {
        return None;
    }
    let mut wide = vec![0u16; (size as usize).div_ceil(2)];
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_key.as_ptr()),
            PCWSTR(value_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(wide.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.0 != 0 {
        return None;
    }
    let nul = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    Some(String::from_utf16_lossy(&wide[..nul]))
}

pub fn launch_at_login_enabled() -> bool {
    let Some(command) = read_run_command_value() else {
        return false;
    };
    if startup_approved_disabled() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return !command.trim().is_empty();
    };
    let expected = format!("\"{}\"", exe.to_string_lossy());
    command
        .to_ascii_lowercase()
        .contains(&expected.to_ascii_lowercase())
}

pub fn set_launch_at_login(enabled: bool) -> Result<bool, String> {
    let sub_key = wide_nul(RUN_SUBKEY);
    let value_name = wide_nul(RUN_VALUE_NAME);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_key.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut hkey,
        )
        .0 != 0
        {
            return Err("launch_at_login_failed".into());
        }
        let result = if enabled {
            let exe = std::env::current_exe().map_err(|_| "launch_at_login_failed".to_owned())?;
            let command = format!("\"{}\" --background", exe.to_string_lossy());
            let wide = wide_nul(&command);
            let bytes = std::slice::from_raw_parts(
                wide.as_ptr().cast::<u8>(),
                wide.len() * std::mem::size_of::<u16>(),
            );
            if RegSetValueExW(
                hkey,
                PCWSTR(value_name.as_ptr()),
                Some(0),
                REG_SZ,
                Some(bytes),
            )
            .0 == 0
            {
                // Clear any Task Manager disabled state in StartupApproved\Run so re-enabling works.
                let approved_key = wide_nul(STARTUP_APPROVED_SUBKEY);
                let mut approved_hkey = HKEY::default();
                if RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(approved_key.as_ptr()),
                    Some(0),
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    None,
                    &mut approved_hkey,
                    None,
                )
                .0 == 0
                {
                    let enabled_blob: [u8; 12] = [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                    let _ = RegSetValueExW(
                        approved_hkey,
                        PCWSTR(value_name.as_ptr()),
                        Some(0),
                        REG_BINARY,
                        Some(&enabled_blob),
                    );
                    let _ = RegCloseKey(approved_hkey);
                }
                Ok(true)
            } else {
                Err("launch_at_login_failed".into())
            }
        } else {
            let status = RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr())).0;
            // ERROR_FILE_NOT_FOUND (2) means already removed.
            if status == 0 || status == 2 {
                let approved_key = wide_nul(STARTUP_APPROVED_SUBKEY);
                let mut approved_hkey = HKEY::default();
                if RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(approved_key.as_ptr()),
                    Some(0),
                    KEY_SET_VALUE,
                    &mut approved_hkey,
                )
                .0 == 0
                {
                    let _ = RegDeleteValueW(approved_hkey, PCWSTR(value_name.as_ptr()));
                    let _ = RegCloseKey(approved_hkey);
                }
                Ok(false)
            } else {
                Err("launch_at_login_failed".into())
            }
        };
        let _ = RegCloseKey(hkey);
        result
    }
}

// ---------------------------------------------------------------------------
// App-Wide Native Dark/Light Appearance (uxtheme.dll ordinals 135 & 136)
// ---------------------------------------------------------------------------

pub fn apply_app_appearance(mode: AppearanceMode) {
    // Undocumented but standard Windows 10 1903+ / Windows 11 dark-mode menu API
    // used by Chromium, Firefox, VS Code, and WinUI to theme native tray/context menus.
    // Ordinal 135: SetPreferredAppMode(0=Default, 1=AllowDark, 2=ForceDark, 3=ForceLight)
    // Ordinal 136: FlushMenuThemes()
    let preferred_mode: i32 = match mode {
        AppearanceMode::System => 1, // AllowDark
        AppearanceMode::Dark => 2,   // ForceDark
        AppearanceMode::Light => 3,  // ForceLight
    };
    unsafe {
        if let Ok(uxtheme) = LoadLibraryW(w!("uxtheme.dll")) {
            if let Some(set_mode_raw) = GetProcAddress(uxtheme, PCSTR(135usize as *const u8)) {
                let set_mode: unsafe extern "system" fn(i32) -> i32 =
                    std::mem::transmute(set_mode_raw);
                let _ = set_mode(preferred_mode);
            }
            if let Some(flush_raw) = GetProcAddress(uxtheme, PCSTR(136usize as *const u8)) {
                let flush: unsafe extern "system" fn() = std::mem::transmute(flush_raw);
                flush();
            }
        }
    }
    super::enlarged_preview::refresh_enlarged_preview_theme(super::dwm::resolve_dark_appearance(
        mode,
    ));
}

pub fn apply_app_theme(_theme: nami::theme::ThemeId) {
    super::dwm::clear_floating_chrome_cache();
}

// ---------------------------------------------------------------------------
// Window Size Persistence (%LOCALAPPDATA%\dev.local.nami\window-sizes.json)
// ---------------------------------------------------------------------------

fn window_sizes_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join("dev.local.nami").join("window-sizes.json"))
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedWindowSizes {
    clipboard_width: Option<f64>,
    clipboard_detail_width: Option<f64>,
    clipboard_height: Option<f64>,
    translation_width: Option<f64>,
    translation_list_width: Option<f64>,
    translation_detail_width: Option<f64>,
    translation_height: Option<f64>,
}

impl From<PersistedWindowSizes> for SavedWindowSizes {
    fn from(value: PersistedWindowSizes) -> Self {
        Self {
            clipboard_width: value.clipboard_width,
            clipboard_detail_width: value.clipboard_detail_width,
            clipboard_height: value.clipboard_height,
            translation_width: value.translation_width,
            translation_list_width: value.translation_list_width,
            translation_detail_width: value.translation_detail_width,
            translation_height: value.translation_height,
        }
    }
}

impl From<&SavedWindowSizes> for PersistedWindowSizes {
    fn from(value: &SavedWindowSizes) -> Self {
        Self {
            clipboard_width: value.clipboard_width,
            clipboard_detail_width: value.clipboard_detail_width,
            clipboard_height: value.clipboard_height,
            translation_width: value.translation_width,
            translation_list_width: value.translation_list_width,
            translation_detail_width: value.translation_detail_width,
            translation_height: value.translation_height,
        }
    }
}

fn load_window_sizes_from_disk() -> SavedWindowSizes {
    let Some(path) = window_sizes_path() else {
        return SavedWindowSizes::default();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return SavedWindowSizes::default();
    };
    serde_json::from_str::<PersistedWindowSizes>(&raw)
        .map(Into::into)
        .unwrap_or_default()
}

fn persist_window_sizes(sizes: &SavedWindowSizes) {
    let Some(path) = window_sizes_path() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    let _ = std::fs::create_dir_all(parent);
    let Ok(bytes) = serde_json::to_vec(&PersistedWindowSizes::from(sizes)) else {
        return;
    };
    let temp = parent.join(format!(
        ".window-sizes.{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    if std::fs::write(&temp, bytes).is_ok() && nami::replace_file_atomic(&temp, &path).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
}

pub fn saved_window_sizes() -> SavedWindowSizes {
    let mut guard = nami::lock_or_recover(window_sizes_cache());
    if let Some(cached) = *guard {
        return cached;
    }
    let loaded = load_window_sizes_from_disk();
    *guard = Some(loaded);
    loaded
}

fn update_saved_window_sizes(update: impl FnOnce(&mut SavedWindowSizes)) {
    let mut guard = nami::lock_or_recover(window_sizes_cache());
    let mut current = guard.unwrap_or_else(load_window_sizes_from_disk);
    update(&mut current);
    *guard = Some(current);
    persist_window_sizes(&current);
}

pub fn save_history_width(width: f64) {
    if width.is_finite() {
        update_saved_window_sizes(|s| s.clipboard_width = Some(width));
    }
}

pub fn save_clipboard_detail_width(width: f64) {
    if width.is_finite() {
        update_saved_window_sizes(|s| s.clipboard_detail_width = Some(width));
    }
}

#[allow(dead_code)]
pub fn save_clipboard_height(height: f64) {
    if height.is_finite() {
        update_saved_window_sizes(|s| s.clipboard_height = Some(height));
    }
}

#[allow(dead_code)]
pub fn save_translation_width(width: f64) {
    if width.is_finite() {
        update_saved_window_sizes(|s| s.translation_width = Some(width));
    }
}

#[allow(dead_code)]
pub fn save_translation_list_width(width: f64) {
    if width.is_finite() {
        update_saved_window_sizes(|s| s.translation_list_width = Some(width));
    }
}

#[allow(dead_code)]
pub fn save_translation_detail_width(width: f64) {
    if width.is_finite() {
        update_saved_window_sizes(|s| s.translation_detail_width = Some(width));
    }
}

#[allow(dead_code)]
pub fn save_translation_height(height: f64) {
    if height.is_finite() {
        update_saved_window_sizes(|s| s.translation_height = Some(height));
    }
}

// ---------------------------------------------------------------------------
// File & Application Icons (SHGetFileInfoW -> BGRA -> WIC PNG)
// ---------------------------------------------------------------------------

fn encode_bgra_to_png_via_wic(width: u32, height: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let com_init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = com_init.is_ok();
        let result = (|| -> windows::core::Result<Vec<u8>> {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stride = width
                .checked_mul(4)
                .ok_or_else(windows::core::Error::from_thread)?;
            let bitmap = factory.CreateBitmapFromMemory(
                width,
                height,
                &GUID_WICPixelFormat32bppBGRA,
                stride,
                bgra,
            )?;
            let out_stream =
                SHCreateMemStream(None).ok_or_else(windows::core::Error::from_thread)?;
            let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(
                &out_stream,
                windows::Win32::Graphics::Imaging::WICBitmapEncoderNoCache,
            )?;
            let mut frame = None;
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or_else(windows::core::Error::from_thread)?;
            frame.Initialize(None)?;
            frame.WriteSource(&bitmap, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()?;

            let mut stat = windows::Win32::System::Com::STATSTG::default();
            out_stream.Stat(&mut stat, windows::Win32::System::Com::STATFLAG_NONAME)?;
            let len = usize::try_from(stat.cbSize).unwrap_or(0);
            if len == 0 || len > 512 * 1024 {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_FAIL,
                ));
            }
            out_stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None)?;
            let mut png = vec![0u8; len];
            let mut read = 0u32;
            out_stream
                .Read(png.as_mut_ptr().cast(), len as u32, Some(&mut read))
                .ok()?;
            png.truncate(read as usize);
            Ok(png)
        })();
        if should_uninit {
            CoUninitialize();
        }
        result.ok()
    }
}

fn hicon_to_png(hicon: HICON) -> Option<Vec<u8>> {
    if hicon.0.is_null() {
        return None;
    }
    unsafe {
        let mut icon_info = ICONINFO::default();
        if GetIconInfo(hicon, &mut icon_info).is_err() {
            return None;
        }
        let color_bmp = icon_info.hbmColor;
        let mask_bmp = icon_info.hbmMask;
        let result = (|| -> Option<Vec<u8>> {
            let target_bmp = if !color_bmp.0.is_null() {
                color_bmp
            } else {
                mask_bmp
            };
            let mut bm = BITMAP::default();
            if GetObjectW(
                target_bmp.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            ) == 0
            {
                return None;
            }
            let width = u32::try_from(bm.bmWidth).ok()?;
            let height = u32::try_from(bm.bmHeight.abs()).ok()?;
            if width == 0 || height == 0 || width > 256 || height > 256 {
                return None;
            }
            let hdc = CreateCompatibleDC(None);
            if hdc.0.is_null() {
                return None;
            }
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bgra = vec![0u8; (width * height * 4) as usize];
            let lines = GetDIBits(
                hdc,
                target_bmp,
                0,
                height,
                Some(bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines == 0 {
                let _ = DeleteDC(hdc);
                return None;
            }
            // Legacy 24bpp/1bpp icons have all-zero alpha in `hbmColor`; reconstruct true
            // per-pixel transparency from `hbmMask` (black = opaque, white = transparent)
            // instead of painting solid black boxes behind legacy app icons.
            if bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 0) {
                let mut applied_mask = false;
                if !mask_bmp.0.is_null() {
                    let mut mask_bm = BITMAP::default();
                    if GetObjectW(
                        mask_bmp.into(),
                        std::mem::size_of::<BITMAP>() as i32,
                        Some((&mut mask_bm as *mut BITMAP).cast()),
                    ) != 0
                        && mask_bm.bmWidth as u32 == width
                        && mask_bm.bmHeight.unsigned_abs() >= height
                    {
                        let mask_h = mask_bm.bmHeight.unsigned_abs();
                        let mut mask_bmi = BITMAPINFO {
                            bmiHeader: BITMAPINFOHEADER {
                                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                                biWidth: width as i32,
                                biHeight: -(mask_h as i32), // top-down
                                biPlanes: 1,
                                biBitCount: 32,
                                biCompression: BI_RGB.0,
                                ..Default::default()
                            },
                            ..Default::default()
                        };
                        let mut mask_bgra = vec![0u8; (width * mask_h * 4) as usize];
                        let mask_lines = GetDIBits(
                            hdc,
                            mask_bmp,
                            0,
                            mask_h,
                            Some(mask_bgra.as_mut_ptr().cast()),
                            &mut mask_bmi,
                            DIB_RGB_COLORS,
                        );
                        if mask_lines > 0 {
                            let mut any_opaque = false;
                            for (px, mpx) in bgra
                                .as_chunks_mut::<4>()
                                .0
                                .iter_mut()
                                .zip(mask_bgra.as_chunks::<4>().0.iter())
                            {
                                // AND mask: 0x00 = opaque pixel, 0xFF = transparent pixel.
                                let opaque = mpx[0] == 0 && mpx[1] == 0 && mpx[2] == 0;
                                px[3] = if opaque { 255 } else { 0 };
                                any_opaque |= opaque;
                            }
                            applied_mask = any_opaque;
                        }
                    }
                }
                if !applied_mask {
                    for px in bgra.as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                }
            }
            let _ = DeleteDC(hdc);
            encode_bgra_to_png_via_wic(width, height, &bgra)
        })();
        if !color_bmp.0.is_null() {
            let _ = DeleteObject(color_bmp.into());
        }
        if !mask_bmp.0.is_null() {
            let _ = DeleteObject(mask_bmp.into());
        }
        result
    }
}

fn sh_icon_png(path_or_ext: &str, use_file_attributes: bool, is_dir: bool) -> Option<Vec<u8>> {
    let owned = path_or_ext.to_owned();
    run_on_sta_com(move || {
        let wide = wide_nul(&owned);
        let attrs = if use_file_attributes {
            if is_dir {
                FILE_ATTRIBUTE_DIRECTORY
            } else {
                FILE_ATTRIBUTE_NORMAL
            }
        } else {
            Default::default()
        };
        let extra_flag = if use_file_attributes {
            SHGFI_USEFILEATTRIBUTES
        } else {
            Default::default()
        };
        // Prefer 48x48 (`SHIL_EXTRALARGE`) via system image list for Retina-grade crispness
        // at 150%-200% DPI; fall back to 32x32 (`SHGFI_LARGEICON`) if unavailable.
        let mut info = SHFILEINFOW::default();
        let sys_ok = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                attrs,
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX | extra_flag,
            )
        };
        if sys_ok != 0 {
            if let Ok(image_list) = unsafe { SHGetImageList::<IImageList>(SHIL_EXTRALARGE as i32) }
            {
                if let Ok(hicon) = unsafe { image_list.GetIcon(info.iIcon, ILD_TRANSPARENT.0) } {
                    if !hicon.0.is_null() {
                        let png = hicon_to_png(hicon);
                        let _ = unsafe { DestroyIcon(hicon) };
                        if let Some(png) = png {
                            return Ok(png);
                        }
                    }
                }
            }
        }
        let mut fallback_info = SHFILEINFOW::default();
        let ok = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                attrs,
                Some(&mut fallback_info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON | extra_flag,
            )
        };
        if ok == 0 || fallback_info.hIcon.0.is_null() {
            return Err("icon_unavailable".to_owned());
        }
        let png = hicon_to_png(fallback_info.hIcon);
        let _ = unsafe { DestroyIcon(fallback_info.hIcon) };
        png.ok_or_else(|| "icon_unavailable".to_owned())
    })
    .ok()
}

fn encode_png_data_url(png: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(22 + png.len().div_ceil(3) * 4);
    out.push_str("data:image/png;base64,");
    for chunk in png.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn cached_icon_png(cache_key: &str, load: impl FnOnce() -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    if let Some(hit) = nami::lock_or_recover(icon_png_cache()).get_cloned(&cache_key.to_owned()) {
        return Some(hit);
    }
    let png = load()?;
    let cost = png.len();
    nami::lock_or_recover(icon_png_cache()).insert(cache_key.to_owned(), png.clone(), cost, None);
    Some(png)
}

pub(crate) fn application_icon_data_url_for_path(path: &Path) -> Option<String> {
    let key = format!("app:{}", path.to_string_lossy().to_ascii_lowercase());
    let png = cached_icon_png(&key, || sh_icon_png(&path.to_string_lossy(), false, false))?;
    Some(encode_png_data_url(&png))
}

fn touch_app_meta_entry(bundle_id: &str) -> Option<AppMetaEntry> {
    with_app_meta_map(|map| {
        let entry = map.get_mut(bundle_id)?;
        entry.last_used_ms = now_epoch_ms();
        Some(entry.clone())
    })
}

pub(crate) fn application_presentation(
    bundle_id: &str,
) -> Option<(Option<String>, Option<String>)> {
    let entry = touch_app_meta_entry(bundle_id)?;
    let icon = application_icon_data_url_for_path(&entry.exe_path);
    Some((Some(entry.display_name), icon))
}

pub(crate) fn application_icon_png(bundle_id: &str) -> Option<Vec<u8>> {
    let entry = touch_app_meta_entry(bundle_id)?;
    let key = format!(
        "app:{}",
        entry.exe_path.to_string_lossy().to_ascii_lowercase()
    );
    cached_icon_png(&key, || {
        sh_icon_png(&entry.exe_path.to_string_lossy(), false, false)
    })
}

pub(crate) fn application_icon_data_url(bundle_id: &str) -> Option<String> {
    application_icon_png(bundle_id).map(|png| encode_png_data_url(&png))
}

pub fn file_icon_png_for_extension(extension: &str, is_dir: bool) -> Option<Vec<u8>> {
    if is_dir {
        return cached_icon_png("ext:dir", || sh_icon_png("folder", true, true));
    }
    let normalized = extension
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    let key = format!("ext:{normalized}");
    let sample = if normalized.is_empty() {
        "file".to_owned()
    } else {
        format!("file.{normalized}")
    };
    cached_icon_png(&key, || sh_icon_png(&sample, true, false))
}

/// Returns `Some(None)` for generic folder icon, `Some(Some(ext))` for extension-cached icon,
/// or `None` when a per-file icon lookup (e.g. `.exe`/`.ico`/`.lnk`) is required.
pub fn file_icon_ext_route(
    path: &str,
    exists: bool,
    is_dir: bool,
    metadata: Option<&std::fs::Metadata>,
) -> Option<Option<String>> {
    if is_dir {
        return Some(None);
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !exists {
        return Some(Some(ext));
    }
    let is_dataless = match metadata {
        Some(meta) => nami::clipboard::is_dataless_file(meta),
        None => std::fs::symlink_metadata(path)
            .ok()
            .is_some_and(|meta| nami::clipboard::is_dataless_file(&meta)),
    };
    if is_dataless {
        return Some(Some(ext));
    }
    if matches!(ext.as_str(), "exe" | "ico" | "lnk" | "cur" | "url") {
        return None;
    }
    Some(Some(ext))
}

#[allow(dead_code)]
pub fn file_icon_png_with_metadata(
    path: &str,
    exists: bool,
    is_dir: bool,
    _metadata: Option<&std::fs::Metadata>,
) -> Option<Vec<u8>> {
    if exists && !is_dir {
        let ext = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        if ext.eq_ignore_ascii_case("exe")
            || ext.eq_ignore_ascii_case("ico")
            || ext.eq_ignore_ascii_case("lnk")
            || ext.eq_ignore_ascii_case("cur")
            || ext.eq_ignore_ascii_case("url")
        {
            let key = format!("file:{}", path.to_ascii_lowercase());
            return cached_icon_png(&key, || sh_icon_png(path, false, false));
        }
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    file_icon_png_for_extension(ext, is_dir)
}

#[allow(dead_code)]
pub fn file_icon_data_url(path: &str, exists: bool, is_dir: bool) -> Option<String> {
    file_icon_png_with_metadata(path, exists, is_dir, None).map(|png| encode_png_data_url(&png))
}

#[allow(dead_code)]
pub fn file_icon_data_url_for_extension(extension: &str, is_dir: bool) -> Option<String> {
    file_icon_png_for_extension(extension, is_dir).map(|png| encode_png_data_url(&png))
}

pub(crate) fn clear_icon_caches() {
    nami::lock_or_recover(icon_png_cache()).clear();
}

#[allow(dead_code)]
pub(crate) fn trim_icon_caches_idle() {
    nami::lock_or_recover(icon_png_cache()).clear();
}

#[allow(dead_code)]
pub(crate) fn set_hwnd_unused_marker(_: HWND) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_icon_ext_route_routes_regular_files_and_preserves_per_file_binaries() {
        assert_eq!(
            file_icon_ext_route(r"C:\Temp", true, true, None),
            Some(None)
        );
        assert_eq!(
            file_icon_ext_route(r"C:\Temp\report.PDF", true, false, None),
            Some(Some("pdf".into()))
        );
        assert_eq!(
            file_icon_ext_route(r"C:\Temp\app.exe", true, false, None),
            None
        );
        assert_eq!(
            file_icon_ext_route(r"C:\Temp\missing.exe", false, false, None),
            Some(Some("exe".into()))
        );
    }

    #[test]
    fn strip_verbatim_prefix_normalizes_local_and_unc_paths() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\Users\Alice\doc.txt")),
            PathBuf::from(r"C:\Users\Alice\doc.txt")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\file.png")),
            PathBuf::from(r"\\server\share\file.png")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"C:\Normal\path.rs")),
            PathBuf::from(r"C:\Normal\path.rs")
        );
    }
}
