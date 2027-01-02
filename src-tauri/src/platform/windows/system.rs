use std::collections::{HashMap, HashSet};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nami::clipboard::open_target::OpenExecution;
use nami::model::{AppearanceMode, SavedWindowSizes};
use nami::sieve_cache::SieveCache;
use windows::core::{w, Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICImagingFactory,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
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
    ILCreateFromPathW, ILFree, IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName,
    SHCreateMemStream, SHGetFileInfoW, SHGetImageList, SHOpenFolderAndSelectItems, ShellExecuteW,
    SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES,
    SHIL_EXTRALARGE, SIGDN_NORMALDISPLAY, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, HICON, ICONINFO, SW_SHOWNORMAL,
};

const MAX_ICON_CACHE_ENTRIES: usize = 512;
const MAX_ICON_CACHE_BYTES: usize = 4 * 1024 * 1024;
const POSITIVE_ICON_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const NEGATIVE_ICON_CACHE_TTL: Duration = Duration::from_secs(60);
const DISCOVERED_CATALOG_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_APP_META_ENTRIES: usize = 384;
const MAX_APP_META_FILE_BYTES: u64 = 512 * 1024;
const MAX_DISCOVERED_CATALOG_ENTRIES: usize = 512;
const MAX_ICON_BATCH_REQUEST: usize = 48;
const SHELL_ITEM_ICON_PIXEL_SIZE: i32 = 36;

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_APPROVED_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const RUN_VALUE_NAME: &str = "Nami";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AppMetaRecord {
    pub(super) bundle_id: String,
    pub(super) name: String,
    pub(super) path: PathBuf,
    pub(super) aumid: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AppIconSource {
    ExePath(PathBuf),
    AppsFolderAumid {
        aumid: String,
        fallback_exe: Option<PathBuf>,
    },
}

impl AppIconSource {
    pub(super) fn from_record(record: &AppMetaRecord) -> Option<Self> {
        let fallback_exe = (!record.path.as_os_str().is_empty()).then(|| record.path.clone());
        if let Some(aumid) = record.aumid.as_deref().filter(|s| !s.is_empty()) {
            return Some(Self::AppsFolderAumid {
                aumid: aumid.to_owned(),
                fallback_exe,
            });
        }
        if let Some(path) = fallback_exe {
            return Some(Self::ExePath(path));
        }
        if is_packaged_aumid(&record.bundle_id) {
            return Some(Self::AppsFolderAumid {
                aumid: record.bundle_id.clone(),
                fallback_exe: None,
            });
        }
        None
    }

    fn from_meta_entry(bundle_id: &str, entry: &AppMetaEntry) -> Option<Self> {
        let fallback_exe = (!entry.exe_path.as_os_str().is_empty()).then(|| entry.exe_path.clone());
        if let Some(aumid) = entry.aumid.as_deref().filter(|s| !s.is_empty()) {
            return Some(Self::AppsFolderAumid {
                aumid: aumid.to_owned(),
                fallback_exe,
            });
        }
        if is_packaged_aumid(bundle_id) {
            return Some(Self::AppsFolderAumid {
                aumid: bundle_id.to_owned(),
                fallback_exe,
            });
        }
        fallback_exe.map(Self::ExePath)
    }

    fn cache_key(&self) -> String {
        match self {
            Self::ExePath(path) => format!("app:{}", path.to_string_lossy().to_ascii_lowercase()),
            Self::AppsFolderAumid { aumid, .. } => format!("aumid:{}", aumid.to_ascii_lowercase()),
        }
    }
}

fn valid_appx_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.contains("..")
        && segment
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
}

/// Returns `true` when `id` follows the Windows packaged MSIX/UWP AUMID form
/// `<PackageName>_<13-char-PublisherId>!<AppId>` rather than a classic Win32 `.exe`.
pub(super) fn is_packaged_aumid(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 255 {
        return false;
    }
    let Some((family, app_id)) = trimmed.split_once('!') else {
        return false;
    };
    if !valid_appx_segment(app_id) {
        return false;
    }
    let Some((pkg_name, publisher_id)) = family.rsplit_once('_') else {
        return false;
    };
    valid_appx_segment(pkg_name)
        && publisher_id.len() == 13
        && publisher_id.chars().all(|ch| ch.is_ascii_alphanumeric())
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppMetaEntry {
    #[serde(default)]
    exe_path: PathBuf,
    display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    aumid: Option<String>,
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

#[derive(Default)]
struct DiscoveredAppCatalog {
    updated_at: Option<Instant>,
    entries: HashMap<String, AppMetaRecord>,
}

impl DiscoveredAppCatalog {
    fn clear(&mut self) {
        self.entries.clear();
        self.updated_at = None;
    }

    fn replace_at(&mut self, records: &[AppMetaRecord], now: Instant) {
        self.entries.clear();
        for record in records.iter().take(MAX_DISCOVERED_CATALOG_ENTRIES) {
            self.entries
                .insert(record.bundle_id.to_ascii_lowercase(), record.clone());
        }
        self.updated_at = (!self.entries.is_empty()).then_some(now);
    }

    fn prune_if_expired_at(&mut self, now: Instant) -> bool {
        if self
            .updated_at
            .is_some_and(|at| now.saturating_duration_since(at) >= DISCOVERED_CATALOG_TTL)
        {
            self.clear();
            true
        } else {
            false
        }
    }

    fn prune_if_expired(&mut self) -> bool {
        self.prune_if_expired_at(Instant::now())
    }
}

static APP_META_CACHE: OnceLock<Mutex<Option<HashMap<String, AppMetaEntry>>>> = OnceLock::new();
static APP_META_PERSIST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static APP_META_FLUSH_PENDING: AtomicBool = AtomicBool::new(false);
static APP_META_FLUSH_DIRTY: AtomicBool = AtomicBool::new(false);
static DISCOVERED_APP_CATALOG: OnceLock<Mutex<DiscoveredAppCatalog>> = OnceLock::new();
static ICON_PNG_CACHE: OnceLock<Mutex<SieveCache<String, Option<Vec<u8>>>>> = OnceLock::new();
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

fn discovered_app_catalog() -> &'static Mutex<DiscoveredAppCatalog> {
    DISCOVERED_APP_CATALOG.get_or_init(|| Mutex::new(DiscoveredAppCatalog::default()))
}

pub(super) fn replace_discovered_app_catalog(records: &[AppMetaRecord]) {
    nami::lock_or_recover(discovered_app_catalog()).replace_at(records, Instant::now());
}

fn lookup_discovered_app(bundle_id: &str) -> Option<AppMetaRecord> {
    let key = bundle_id.to_ascii_lowercase();
    let mut catalog = nami::lock_or_recover(discovered_app_catalog());
    if catalog.prune_if_expired() {
        return None;
    }
    catalog.entries.get(&key).cloned()
}

fn app_paths_file() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join(nami::APP_BUNDLE_ID).join("app-paths.json"))
}

fn load_app_meta_from_disk() -> HashMap<String, AppMetaEntry> {
    let Some(path) = app_paths_file() else {
        return HashMap::new();
    };
    let Ok(meta) = std::fs::metadata(&path) else {
        return HashMap::new();
    };
    if meta.len() > MAX_APP_META_FILE_BYTES {
        return HashMap::new();
    }
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    let mut map = serde_json::from_str::<HashMap<String, AppMetaEntry>>(&raw).unwrap_or_default();
    evict_app_meta_to_limit(&mut map, MAX_APP_META_ENTRIES);
    map
}

fn evict_app_meta_to_limit(map: &mut HashMap<String, AppMetaEntry>, limit: usize) {
    while map.len() > limit {
        // Evict least-recently-used unpinned entry first; only evict pinned if all are pinned.
        let victim = map
            .iter()
            .filter(|(_, v)| !v.pinned)
            .min_by_key(|(_, v)| v.last_used_ms)
            .or_else(|| map.iter().min_by_key(|(_, v)| v.last_used_ms))
            .map(|(k, _)| k.clone());
        let Some(key) = victim else {
            break;
        };
        map.remove(&key);
    }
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

fn icon_png_cache() -> &'static Mutex<SieveCache<String, Option<Vec<u8>>>> {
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

fn app_meta_persist_lock() -> &'static Mutex<()> {
    APP_META_PERSIST_LOCK.get_or_init(|| Mutex::new(()))
}

fn flush_app_meta_to_disk() {
    let _persist_guard = nami::lock_or_recover(app_meta_persist_lock());
    let snapshot = with_app_meta_map(|map| map.clone());
    persist_app_meta(&snapshot);
}

/// Coalesces non-critical `app-paths.json` writes off the UI/capture thread so
/// clipboard capture never stalls on filesystem I/O or `APP_META_PERSIST_LOCK`.
fn schedule_app_meta_flush() {
    APP_META_FLUSH_DIRTY.store(true, Ordering::Release);
    if APP_META_FLUSH_PENDING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("nami-app-meta-flush".into())
        .spawn(|| loop {
            while APP_META_FLUSH_DIRTY.swap(false, Ordering::AcqRel) {
                flush_app_meta_to_disk();
            }
            APP_META_FLUSH_PENDING.store(false, Ordering::Release);
            if !APP_META_FLUSH_DIRTY.load(Ordering::Acquire) {
                break;
            }
            if APP_META_FLUSH_PENDING
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                break;
            }
        });
    if spawned.is_err() {
        APP_META_FLUSH_PENDING.store(false, Ordering::Release);
        APP_META_FLUSH_DIRTY.store(false, Ordering::Release);
        flush_app_meta_to_disk();
    }
}

fn find_app_meta_key(map: &HashMap<String, AppMetaEntry>, bundle_id: &str) -> Option<String> {
    let key = bundle_id.to_ascii_lowercase();
    if map.contains_key(&key) {
        return Some(key);
    }
    if map.contains_key(bundle_id) {
        return Some(bundle_id.to_owned());
    }
    map.keys()
        .find(|existing| existing.eq_ignore_ascii_case(bundle_id))
        .cloned()
}

fn upsert_app_meta_in_map(
    map: &mut HashMap<String, AppMetaEntry>,
    record: &AppMetaRecord,
    pinned: bool,
    now: u64,
) -> bool {
    let canonical = record.bundle_id.to_ascii_lowercase();
    let normalized_aumid = record
        .aumid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(existing_key) = find_app_meta_key(map, &record.bundle_id) {
        if existing_key != canonical {
            if let Some(mut migrated) = map.remove(&existing_key) {
                if !record.path.as_os_str().is_empty() {
                    migrated.exe_path = record.path.clone();
                }
                if normalized_aumid.is_some() {
                    migrated.aumid = normalized_aumid;
                }
                migrated.display_name = record.name.clone();
                migrated.pinned |= pinned;
                migrated.last_used_ms = now;
                map.insert(canonical, migrated);
                return true;
            }
        }
        if let Some(existing) = map.get_mut(&canonical) {
            let next_path = if !record.path.as_os_str().is_empty() {
                record.path.as_path()
            } else {
                existing.exe_path.as_path()
            };
            let next_aumid = normalized_aumid.as_ref().or(existing.aumid.as_ref());
            let changed = existing.exe_path != next_path
                || existing.aumid.as_ref() != next_aumid
                || existing.display_name != record.name
                || (pinned && !existing.pinned);
            existing.last_used_ms = now;
            if !changed {
                return false;
            }
            existing.exe_path = next_path.to_path_buf();
            existing.aumid = next_aumid.cloned();
            existing.display_name = record.name.clone();
            existing.pinned |= pinned;
            return true;
        }
    }
    evict_app_meta_to_limit(map, MAX_APP_META_ENTRIES.saturating_sub(1));
    map.insert(
        canonical,
        AppMetaEntry {
            exe_path: record.path.clone(),
            display_name: record.name.clone(),
            aumid: normalized_aumid,
            last_used_ms: now,
            pinned,
        },
    );
    true
}

fn set_app_meta_pinned_in_map(
    map: &mut HashMap<String, AppMetaEntry>,
    bundle_id: &str,
    pinned: bool,
    now: u64,
) -> bool {
    let Some(existing_key) = find_app_meta_key(map, bundle_id) else {
        return false;
    };
    let Some(entry) = map.get_mut(&existing_key) else {
        return false;
    };
    if entry.pinned == pinned {
        return false;
    }
    entry.pinned = pinned;
    if pinned {
        entry.last_used_ms = now;
    }
    true
}

fn recent_app_meta_from_map(map: &HashMap<String, AppMetaEntry>) -> Vec<AppMetaRecord> {
    let mut entries = map
        .iter()
        .map(|(bundle_id, entry)| {
            (
                AppMetaRecord {
                    bundle_id: bundle_id.clone(),
                    name: entry.display_name.clone(),
                    path: entry.exe_path.clone(),
                    aumid: entry.aumid.clone(),
                },
                entry.last_used_ms,
            )
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| left.0.bundle_id.cmp(&right.0.bundle_id))
    });
    entries.into_iter().map(|(record, _)| record).collect()
}

pub(crate) fn register_app_exe_path(bundle_id: &str, exe_path: &Path, display_name: &str) {
    register_app_meta(bundle_id, exe_path, None, display_name);
}

pub(super) fn register_app_meta(
    bundle_id: &str,
    exe_path: &Path,
    aumid: Option<&str>,
    display_name: &str,
) {
    let record = AppMetaRecord {
        bundle_id: bundle_id.to_owned(),
        name: display_name.to_owned(),
        path: exe_path.to_path_buf(),
        aumid: aumid.map(str::to_owned),
    };
    let now = now_epoch_ms();
    let changed = with_app_meta_map(|map| upsert_app_meta_in_map(map, &record, false, now));
    if changed {
        schedule_app_meta_flush();
    }
}

/// Fast cache-only lookup used on clipboard capture so repeated copies from the same
/// Win32 or packaged MSIX/UWP app perform zero PE reads and zero STA COM calls.
pub(super) fn lookup_cached_source_presentation(
    bundle_id: &str,
    exe_path: &Path,
    aumid: Option<&str>,
) -> Option<(String, Option<String>)> {
    let cached_name = with_app_meta_map(|map| {
        let key = find_app_meta_key(map, bundle_id)?;
        let entry = map.get_mut(&key)?;
        let path_matches = aumid.is_some()
            || (!entry.exe_path.as_os_str().is_empty() && entry.exe_path == exe_path);
        let aumid_matches = match (aumid, entry.aumid.as_deref()) {
            (Some(req), Some(stored)) => req.eq_ignore_ascii_case(stored),
            (None, None) => true,
            _ => false,
        };
        if !path_matches || !aumid_matches || entry.display_name.trim().is_empty() {
            return None;
        }
        entry.last_used_ms = now_epoch_ms();
        Some(entry.display_name.clone())
    })?;

    let icon_source = match aumid.filter(|s| !s.is_empty()) {
        Some(id) => AppIconSource::AppsFolderAumid {
            aumid: id.to_owned(),
            fallback_exe: (!exe_path.as_os_str().is_empty()).then(|| exe_path.to_path_buf()),
        },
        None => AppIconSource::ExePath(exe_path.to_path_buf()),
    };
    let key = icon_source.cache_key();
    let cached_icon = nami::lock_or_recover(icon_png_cache()).get_cloned(&key)?;
    Some((
        cached_name,
        cached_icon.map(|bytes| encode_png_data_url(&bytes)),
    ))
}

pub(crate) fn set_excluded_apps_pinned(
    bundle_ids: &[String],
    pinned: bool,
    refresh_from_catalog: bool,
) {
    if bundle_ids.is_empty() {
        return;
    }
    let now = now_epoch_ms();
    let discovered: Vec<Option<AppMetaRecord>> = bundle_ids
        .iter()
        .map(|bundle_id| {
            (pinned && refresh_from_catalog)
                .then(|| lookup_discovered_app(bundle_id))
                .flatten()
        })
        .collect();
    let changed = with_app_meta_map(|map| {
        let mut any_changed = false;
        for (bundle_id, record) in bundle_ids.iter().zip(discovered) {
            let updated = if let Some(record) = record {
                upsert_app_meta_in_map(map, &record, true, now)
            } else {
                set_app_meta_pinned_in_map(map, bundle_id, pinned, now)
            };
            any_changed |= updated;
        }
        any_changed
    });
    if changed {
        flush_app_meta_to_disk();
    }
}

pub(super) fn recent_app_meta_entries() -> Vec<AppMetaRecord> {
    with_app_meta_map(|map| recent_app_meta_from_map(map))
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
pub(super) fn run_on_sta_com<T: Send + 'static>(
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
// Window Size Persistence (%LOCALAPPDATA%\com.namipaste.nami\window-sizes.json)
// ---------------------------------------------------------------------------

fn window_sizes_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join(nami::APP_BUNDLE_ID).join("window-sizes.json"))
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

unsafe fn encode_bgra_to_png_with_factory(
    factory: &IWICImagingFactory,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> windows::core::Result<Vec<u8>> {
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
    let out_stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::from_thread)?;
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
}

fn encode_bgra_to_png_via_wic(width: u32, height: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let com_init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = com_init.is_ok();
        let result = (|| -> windows::core::Result<Vec<u8>> {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            encode_bgra_to_png_with_factory(&factory, width, height, bgra)
        })();
        if should_uninit {
            CoUninitialize();
        }
        result.ok()
    }
}

fn hicon_to_png_with_factory(
    hicon: HICON,
    wic_factory: Option<&IWICImagingFactory>,
) -> Option<Vec<u8>> {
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
            match wic_factory {
                Some(factory) => {
                    encode_bgra_to_png_with_factory(factory, width, height, &bgra).ok()
                }
                None => encode_bgra_to_png_via_wic(width, height, &bgra),
            }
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

fn extract_sh_icon_png_on_sta(
    path_or_ext: &str,
    use_file_attributes: bool,
    is_dir: bool,
    image_list: Option<&IImageList>,
    wic_factory: Option<&IWICImagingFactory>,
) -> Option<Vec<u8>> {
    let wide = wide_nul(path_or_ext);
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
    if let Some(image_list) = image_list {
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
            if let Ok(hicon) = unsafe { image_list.GetIcon(info.iIcon, ILD_TRANSPARENT.0) } {
                if !hicon.0.is_null() {
                    let png = hicon_to_png_with_factory(hicon, wic_factory);
                    let _ = unsafe { DestroyIcon(hicon) };
                    if png.is_some() {
                        return png;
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
        return None;
    }
    let png = hicon_to_png_with_factory(fallback_info.hIcon, wic_factory);
    let _ = unsafe { DestroyIcon(fallback_info.hIcon) };
    png
}

fn sh_icon_png(path_or_ext: &str, use_file_attributes: bool, is_dir: bool) -> Option<Vec<u8>> {
    let owned = path_or_ext.to_owned();
    run_on_sta_com(move || {
        let image_list = unsafe { SHGetImageList::<IImageList>(SHIL_EXTRALARGE as i32) }.ok();
        let wic_factory: Option<IWICImagingFactory> =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok();
        extract_sh_icon_png_on_sta(
            &owned,
            use_file_attributes,
            is_dir,
            image_list.as_ref(),
            wic_factory.as_ref(),
        )
        .ok_or_else(|| "icon_unavailable".to_owned())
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
        return hit;
    }
    let png = load();
    let (cost, ttl) = match &png {
        Some(bytes) => (bytes.len(), Some(POSITIVE_ICON_CACHE_TTL)),
        None => (0, Some(NEGATIVE_ICON_CACHE_TTL)),
    };
    nami::lock_or_recover(icon_png_cache()).insert(cache_key.to_owned(), png.clone(), cost, ttl);
    png
}

fn hbitmap_to_png_with_factory(
    hbm: HBITMAP,
    wic_factory: Option<&IWICImagingFactory>,
) -> Option<Vec<u8>> {
    if hbm.0.is_null() {
        return None;
    }
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(
            hbm.into(),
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
            hbm,
            0,
            height,
            Some(bgra.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);
        if lines == 0 {
            return None;
        }
        if bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 0) {
            for px in bgra.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        match wic_factory {
            Some(factory) => encode_bgra_to_png_with_factory(factory, width, height, &bgra).ok(),
            None => encode_bgra_to_png_via_wic(width, height, &bgra),
        }
    }
}

fn extract_shell_item_icon_png_on_sta(
    item: &IShellItem,
    wic_factory: Option<&IWICImagingFactory>,
) -> Option<Vec<u8>> {
    let factory: IShellItemImageFactory = item.cast().ok()?;
    let size = SIZE {
        cx: SHELL_ITEM_ICON_PIXEL_SIZE,
        cy: SHELL_ITEM_ICON_PIXEL_SIZE,
    };
    let hbm = unsafe {
        factory
            .GetImage(size, SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY)
            .or_else(|_| factory.GetImage(size, SIIGBF_BIGGERSIZEOK))
            .ok()?
    };
    let png = hbitmap_to_png_with_factory(hbm, wic_factory);
    let _ = unsafe { DeleteObject(hbm.into()) };
    png
}

fn extract_apps_folder_icon_png_on_sta(
    aumid: &str,
    wic_factory: Option<&IWICImagingFactory>,
) -> Option<Vec<u8>> {
    let parsing = format!("shell:AppsFolder\\{aumid}");
    let wide = wide_nul(&parsing);
    let item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.ok()?;
    extract_shell_item_icon_png_on_sta(&item, wic_factory)
}

fn extract_app_source_icon_png_on_sta(
    source: &AppIconSource,
    image_list: Option<&IImageList>,
    wic_factory: Option<&IWICImagingFactory>,
) -> Option<Vec<u8>> {
    match source {
        AppIconSource::AppsFolderAumid {
            aumid,
            fallback_exe,
        } => extract_apps_folder_icon_png_on_sta(aumid, wic_factory).or_else(|| {
            fallback_exe
                .as_deref()
                .and_then(|path| extract_exe_icon_png_on_sta(path, image_list, wic_factory))
        }),
        AppIconSource::ExePath(path) => extract_exe_icon_png_on_sta(path, image_list, wic_factory),
    }
}

fn extract_exe_icon_png_on_sta(
    path: &Path,
    image_list: Option<&IImageList>,
    wic_factory: Option<&IWICImagingFactory>,
) -> Option<Vec<u8>> {
    let path_str = path.to_string_lossy();
    extract_sh_icon_png_on_sta(&path_str, false, false, image_list, wic_factory).or_else(|| {
        let wide = wide_path_nul(path);
        let item: IShellItem =
            unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.ok()?;
        extract_shell_item_icon_png_on_sta(&item, wic_factory)
    })
}

fn apps_folder_icon_png(aumid: &str) -> Option<Vec<u8>> {
    let key = format!("aumid:{}", aumid.to_ascii_lowercase());
    let owned = aumid.to_owned();
    cached_icon_png(&key, move || {
        run_on_sta_com(move || {
            let wic_factory: Option<IWICImagingFactory> =
                unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                    .ok();
            extract_apps_folder_icon_png_on_sta(&owned, wic_factory.as_ref())
                .ok_or_else(|| "icon_unavailable".to_owned())
        })
        .ok()
    })
}

/// Resolves the localized display name and native icon for a packaged app directly
/// from Windows `shell:AppsFolder\<AUMID>` (self-healing even if `app-paths.json`
/// does not yet hold an entry for it).
pub(super) fn resolve_apps_folder_presentation_for_aumid(
    aumid: &str,
) -> Option<(String, Option<String>)> {
    let key = format!("aumid:{}", aumid.to_ascii_lowercase());
    let cached_entry = nami::lock_or_recover(icon_png_cache()).get_cloned(&key);
    let owned = aumid.to_owned();
    let need_icon = cached_entry.is_none();
    let (name, fresh_png) = run_on_sta_com(move || {
        let parsing = format!("shell:AppsFolder\\{owned}");
        let wide = wide_nul(&parsing);
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
            .map_err(|_| "not_found".to_owned())?;
        let display_name = unsafe {
            let pwstr = item
                .GetDisplayName(SIGDN_NORMALDISPLAY)
                .map_err(|_| "not_found".to_owned())?;
            let text = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0.cast()));
            text
        };
        let display_name = display_name.trim().to_owned();
        if display_name.is_empty() {
            return Err("not_found".to_owned());
        }
        let png = if need_icon {
            let wic_factory: Option<IWICImagingFactory> =
                unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                    .ok();
            extract_shell_item_icon_png_on_sta(&item, wic_factory.as_ref())
        } else {
            None
        };
        Ok((display_name, png))
    })
    .ok()?;
    let png = match cached_entry {
        Some(cached_png) => cached_png,
        None => {
            let (cost, ttl) = match &fresh_png {
                Some(bytes) => (bytes.len(), Some(POSITIVE_ICON_CACHE_TTL)),
                None => (0, Some(NEGATIVE_ICON_CACHE_TTL)),
            };
            nami::lock_or_recover(icon_png_cache()).insert(key, fresh_png.clone(), cost, ttl);
            fresh_png
        }
    };
    Some((name, png.map(|bytes| encode_png_data_url(&bytes))))
}

pub(crate) fn application_icon_data_url_for_path(path: &Path) -> Option<String> {
    let key = format!("app:{}", path.to_string_lossy().to_ascii_lowercase());
    let png = cached_icon_png(&key, || sh_icon_png(&path.to_string_lossy(), false, false))?;
    Some(encode_png_data_url(&png))
}

/// Attaches cached icons for all `sources` and extracts uncached misses within the
/// leading `extract_prefix_limit` items in a single STA COM session so cold opens cover
/// the initial viewport while warm re-opens do zero off-screen COM extraction.
/// Failed lookups are negatively cached for `NEGATIVE_ICON_CACHE_TTL` so iconless apps
/// are not repeatedly re-queried.
pub(super) fn application_icon_data_urls_for_sources(
    sources: &[Option<AppIconSource>],
    extract_prefix_limit: usize,
) -> Vec<Option<String>> {
    if sources.is_empty() {
        return Vec::new();
    }
    let mut pngs: Vec<Option<Vec<u8>>> = vec![None; sources.len()];
    let mut misses: Vec<(usize, String, AppIconSource)> = Vec::new();
    {
        let mut cache = nami::lock_or_recover(icon_png_cache());
        for (idx, source_opt) in sources.iter().enumerate() {
            let Some(source) = source_opt else {
                continue;
            };
            let key = source.cache_key();
            if let Some(hit) = cache.get_cloned(&key) {
                pngs[idx] = hit;
            } else if idx < extract_prefix_limit {
                misses.push((idx, key, source.clone()));
            }
        }
    }
    if !misses.is_empty() {
        let extracted = run_on_sta_com(move || {
            let image_list = unsafe { SHGetImageList::<IImageList>(SHIL_EXTRALARGE as i32) }.ok();
            let wic_factory: Option<IWICImagingFactory> =
                unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                    .ok();
            let mut results = Vec::with_capacity(misses.len());
            for (idx, key, source) in misses {
                let png = extract_app_source_icon_png_on_sta(
                    &source,
                    image_list.as_ref(),
                    wic_factory.as_ref(),
                );
                results.push((idx, key, png));
            }
            Ok(results)
        })
        .unwrap_or_default();
        let mut cache = nami::lock_or_recover(icon_png_cache());
        for (idx, key, png) in extracted {
            let (cost, ttl) = match &png {
                Some(bytes) => (bytes.len(), Some(POSITIVE_ICON_CACHE_TTL)),
                None => (0, Some(NEGATIVE_ICON_CACHE_TTL)),
            };
            cache.insert(key, png.clone(), cost, ttl);
            pngs[idx] = png;
        }
    }
    pngs.into_iter()
        .map(|png| png.map(|bytes| encode_png_data_url(&bytes)))
        .collect()
}

fn resolve_icon_batch_sources<'a>(
    bundle_ids: &'a [String],
    catalog: &HashMap<String, AppMetaRecord>,
    meta_map: &HashMap<String, AppMetaEntry>,
) -> (Vec<&'a str>, Vec<Option<AppIconSource>>) {
    let cap = bundle_ids.len().min(MAX_ICON_BATCH_REQUEST);
    let mut raw_ids: Vec<&'a str> = Vec::with_capacity(cap);
    let mut sources: Vec<Option<AppIconSource>> = Vec::with_capacity(cap);
    let mut seen: HashSet<String> = HashSet::with_capacity(cap);

    for raw in bundle_ids.iter().take(MAX_ICON_BATCH_REQUEST) {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 255 {
            continue;
        }
        let key = trimmed.to_ascii_lowercase();
        if !seen.insert(key.clone()) {
            continue;
        }
        let source = catalog
            .get(&key)
            .and_then(AppIconSource::from_record)
            .or_else(|| {
                find_app_meta_key(meta_map, &key)
                    .and_then(|k| meta_map.get(&k))
                    .and_then(|entry| AppIconSource::from_meta_entry(&key, entry))
            })
            .or_else(|| {
                is_packaged_aumid(&key).then_some(AppIconSource::AppsFolderAumid {
                    aumid: key,
                    fallback_exe: None,
                })
            });
        if source.is_some() {
            raw_ids.push(raw.as_str());
            sources.push(source);
        }
    }
    (raw_ids, sources)
}

pub(crate) fn load_excluded_app_candidate_icons(bundle_ids: &[String]) -> HashMap<String, String> {
    if bundle_ids.is_empty() {
        return HashMap::new();
    }
    let (raw_ids, sources) = {
        let mut catalog = nami::lock_or_recover(discovered_app_catalog());
        catalog.prune_if_expired();
        with_app_meta_map(|meta_map| {
            resolve_icon_batch_sources(bundle_ids, &catalog.entries, meta_map)
        })
    };
    if raw_ids.is_empty() {
        return HashMap::new();
    }
    let urls = application_icon_data_urls_for_sources(&sources, raw_ids.len());
    let mut out = HashMap::with_capacity(raw_ids.len());
    for (raw_id, url) in raw_ids.into_iter().zip(urls) {
        if let Some(data_url) = url {
            out.insert(raw_id.to_owned(), data_url);
        }
    }
    out
}

fn touch_app_meta_entry(bundle_id: &str) -> Option<AppMetaEntry> {
    with_app_meta_map(|map| {
        let key = find_app_meta_key(map, bundle_id)?;
        let entry = map.get_mut(&key)?;
        entry.last_used_ms = now_epoch_ms();
        Some(entry.clone())
    })
}

fn icon_png_for_source(source: &AppIconSource) -> Option<Vec<u8>> {
    match source {
        AppIconSource::AppsFolderAumid {
            aumid,
            fallback_exe,
        } => apps_folder_icon_png(aumid).or_else(|| {
            fallback_exe.as_deref().and_then(|path| {
                let key = format!("app:{}", path.to_string_lossy().to_ascii_lowercase());
                cached_icon_png(&key, || sh_icon_png(&path.to_string_lossy(), false, false))
            })
        }),
        AppIconSource::ExePath(path) => {
            let key = format!("app:{}", path.to_string_lossy().to_ascii_lowercase());
            cached_icon_png(&key, || sh_icon_png(&path.to_string_lossy(), false, false))
        }
    }
}

pub(crate) fn application_presentation(
    bundle_id: &str,
) -> Option<(Option<String>, Option<String>)> {
    if let Some(entry) = touch_app_meta_entry(bundle_id) {
        let mut icon_png = AppIconSource::from_meta_entry(bundle_id, &entry)
            .and_then(|source| icon_png_for_source(&source));
        if icon_png.is_none() {
            if let Some(discovered) = lookup_discovered_app(bundle_id) {
                icon_png = AppIconSource::from_record(&discovered)
                    .and_then(|source| icon_png_for_source(&source));
            }
        }
        return Some((
            Some(entry.display_name),
            icon_png.map(|png| encode_png_data_url(&png)),
        ));
    }
    if let Some(discovered) = lookup_discovered_app(bundle_id) {
        let icon = AppIconSource::from_record(&discovered)
            .and_then(|source| icon_png_for_source(&source))
            .map(|png| encode_png_data_url(&png));
        return Some((Some(discovered.name), icon));
    }
    if is_packaged_aumid(bundle_id) {
        if let Some((name, icon)) = resolve_apps_folder_presentation_for_aumid(bundle_id) {
            return Some((Some(name), icon));
        }
    }
    None
}

pub(crate) fn application_icon_png(bundle_id: &str) -> Option<Vec<u8>> {
    if let Some(entry) = touch_app_meta_entry(bundle_id) {
        if let Some(png) = AppIconSource::from_meta_entry(bundle_id, &entry)
            .and_then(|source| icon_png_for_source(&source))
        {
            return Some(png);
        }
    }
    if let Some(discovered) = lookup_discovered_app(bundle_id) {
        if let Some(png) =
            AppIconSource::from_record(&discovered).and_then(|source| icon_png_for_source(&source))
        {
            return Some(png);
        }
    }
    if is_packaged_aumid(bundle_id) {
        return apps_folder_icon_png(bundle_id);
    }
    None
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
    nami::lock_or_recover(discovered_app_catalog()).clear();
    super::target_and_paste::clear_apps_folder_cache();
}

pub(crate) fn trim_icon_caches_idle() {
    nami::lock_or_recover(icon_png_cache()).prune_expired();
    nami::lock_or_recover(discovered_app_catalog()).prune_if_expired();
    super::target_and_paste::clear_apps_folder_cache();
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

    #[test]
    fn packaged_aumid_detection_enforces_msix_publisher_id_and_safe_characters() {
        assert!(is_packaged_aumid(
            "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"
        ));
        assert!(is_packaged_aumid("openai.codex_2p2nqsd0c76g0!app"));
        assert!(is_packaged_aumid(
            "28017CharlesMilette.TranslucentTB_v826wp6bftszj!TranslucentTB"
        ));
        // Desktop Bridge MSIX packages can legally end their AppId with `.exe`.
        assert!(is_packaged_aumid("Vendor.App_8wekyb3d8bbwe!App.exe"));
        assert!(!is_packaged_aumid("notepad.exe"));
        assert!(!is_packaged_aumid("weird!name.exe"));
        assert!(!is_packaged_aumid("BiliBiliPC"));
        assert!(!is_packaged_aumid("NoPublisher!App"));
        // Short non-13-char suffix and path-traversal/invalid characters must be rejected.
        assert!(!is_packaged_aumid("foo_1!bar"));
        assert!(!is_packaged_aumid("Vendor..Bad_8wekyb3d8bbwe!App"));
        assert!(!is_packaged_aumid(r"Vendor\Bad_8wekyb3d8bbwe!App"));
        assert!(!is_packaged_aumid("Vendor.App_8wekyb3d8bbwe!App!Extra"));
        assert!(!is_packaged_aumid(""));
    }

    #[test]
    fn resolve_icon_batch_sources_enforces_cap_dedup_precedence_and_validation() {
        let mut catalog = HashMap::new();
        catalog.insert(
            "code.exe".to_owned(),
            AppMetaRecord {
                bundle_id: "code.exe".into(),
                name: "VS Code".into(),
                path: PathBuf::from(r"C:\Apps\Code.exe"),
                aumid: None,
            },
        );
        let mut meta = HashMap::new();
        meta.insert(
            "keepassxc.exe".to_owned(),
            AppMetaEntry {
                exe_path: PathBuf::from(r"D:\Portable\KeePassXC.exe"),
                display_name: "KeePassXC".into(),
                aumid: None,
                last_used_ms: 100,
                pinned: false,
            },
        );
        let mut batch = vec![
            "CODE.EXE".to_owned(),
            "code.exe".to_owned(), // duplicate case-insensitively
            "   ".to_owned(),
            "keepassxc.exe".to_owned(),
            "OpenAI.Codex_2p2nqsd0c76g0!App".to_owned(),
            r"..\evil_8wekyb3d8bbwe!App".to_owned(),
        ];
        for i in 0..60 {
            batch.push(format!("Vendor.App{i:02}_8wekyb3d8bbwe!App"));
        }
        let (ids, sources) = resolve_icon_batch_sources(&batch, &catalog, &meta);
        assert!(ids.len() <= MAX_ICON_BATCH_REQUEST);
        assert_eq!(ids.len(), sources.len());
        assert_eq!(ids[0], "CODE.EXE");
        assert_eq!(
            sources[0],
            Some(AppIconSource::ExePath(PathBuf::from(r"C:\Apps\Code.exe")))
        );
        assert_eq!(ids[1], "keepassxc.exe");
        assert_eq!(ids[2], "OpenAI.Codex_2p2nqsd0c76g0!App");
        assert_eq!(
            sources[2],
            Some(AppIconSource::AppsFolderAumid {
                aumid: "openai.codex_2p2nqsd0c76g0!app".into(),
                fallback_exe: None,
            })
        );
        assert!(!ids.iter().any(|id| id.contains("evil")));
    }

    #[test]
    fn app_meta_map_handles_case_normalization_pinning_eviction_and_recency_order() {
        let mut map = HashMap::new();
        let code_rec = AppMetaRecord {
            bundle_id: "Code.EXE".into(),
            name: "Visual Studio Code".into(),
            path: PathBuf::from(r"C:\Apps\Code.exe"),
            aumid: None,
        };
        assert!(upsert_app_meta_in_map(&mut map, &code_rec, false, 100));
        assert!(map.contains_key("code.exe"));

        // Unchanged metadata returns false (no disk persistence needed) while bumping recency.
        assert!(!upsert_app_meta_in_map(&mut map, &code_rec, false, 120));
        assert_eq!(map["code.exe"].last_used_ms, 120);

        // Packaged AUMID preserves its AUMID field and supports pinning.
        let chatgpt_rec = AppMetaRecord {
            bundle_id: "OpenAI.Codex_2p2nqsd0c76g0!App".into(),
            name: "ChatGPT".into(),
            path: PathBuf::new(),
            aumid: Some("OpenAI.Codex_2p2nqsd0c76g0!App".into()),
        };
        assert!(upsert_app_meta_in_map(&mut map, &chatgpt_rec, true, 150));
        assert_eq!(
            map["openai.codex_2p2nqsd0c76g0!app"].aumid.as_deref(),
            Some("OpenAI.Codex_2p2nqsd0c76g0!App")
        );

        // Pinning uses case-insensitive lookup and skips redundant persistence when unchanged.
        assert!(set_app_meta_pinned_in_map(&mut map, "CODE.EXE", true, 200));
        assert!(map["code.exe"].pinned);
        assert_eq!(map["code.exe"].last_used_ms, 200);
        assert!(!set_app_meta_pinned_in_map(&mut map, "code.exe", true, 300));
        assert!(!set_app_meta_pinned_in_map(
            &mut map,
            "missing.exe",
            true,
            300
        ));

        // Fill up to MAX_APP_META_ENTRIES and verify pinned entries survive eviction over newer unpinned entries.
        for i in 2..MAX_APP_META_ENTRIES {
            let rec = AppMetaRecord {
                bundle_id: format!("app-{i:03}.exe"),
                name: format!("App {i}"),
                path: PathBuf::from(r"C:\Apps\app.exe"),
                aumid: None,
            };
            upsert_app_meta_in_map(&mut map, &rec, false, 300 + i as u64);
        }
        assert_eq!(map.len(), MAX_APP_META_ENTRIES);
        upsert_app_meta_in_map(
            &mut map,
            &AppMetaRecord {
                bundle_id: "newest.exe".into(),
                name: "Newest".into(),
                path: PathBuf::from(r"C:\Apps\newest.exe"),
                aumid: None,
            },
            false,
            9999,
        );
        assert!(map.contains_key("code.exe"));
        assert!(map.contains_key("openai.codex_2p2nqsd0c76g0!app"));
        assert!(!map.contains_key("app-002.exe"));

        // After unpinning, oldest unpinned entry (`code.exe` at t=200) becomes eligible for eviction.
        assert!(set_app_meta_pinned_in_map(&mut map, "code.exe", false, 500));
        assert!(!map["code.exe"].pinned);
        upsert_app_meta_in_map(
            &mut map,
            &AppMetaRecord {
                bundle_id: "evictor.exe".into(),
                name: "Evictor".into(),
                path: PathBuf::from(r"C:\Apps\evictor.exe"),
                aumid: None,
            },
            false,
            10_000,
        );
        assert!(!map.contains_key("code.exe"));

        // Verify recency order (descending last_used_ms, tie-broken alphabetically by bundle_id).
        let mut small = HashMap::new();
        for (id, name, ts) in [("b.exe", "B", 50), ("a.exe", "A", 50), ("c.exe", "C", 80)] {
            upsert_app_meta_in_map(
                &mut small,
                &AppMetaRecord {
                    bundle_id: id.into(),
                    name: name.into(),
                    path: PathBuf::from(id),
                    aumid: None,
                },
                false,
                ts,
            );
        }
        let ordered: Vec<String> = recent_app_meta_from_map(&small)
            .into_iter()
            .map(|r| r.bundle_id)
            .collect();
        assert_eq!(ordered, vec!["c.exe", "a.exe", "b.exe"]);
    }

    #[test]
    fn discovered_app_catalog_expires_on_ttl_and_clears() {
        let mut catalog = DiscoveredAppCatalog::default();
        let t0 = Instant::now();
        catalog.replace_at(
            &[AppMetaRecord {
                bundle_id: "Code.exe".into(),
                name: "VS Code".into(),
                path: PathBuf::from(r"C:\Apps\Code.exe"),
                aumid: None,
            }],
            t0,
        );
        assert_eq!(catalog.entries.len(), 1);
        assert!(!catalog.prune_if_expired_at(t0 + Duration::from_secs(60)));
        assert_eq!(catalog.entries.len(), 1);

        assert!(catalog.prune_if_expired_at(t0 + DISCOVERED_CATALOG_TTL));
        assert!(catalog.entries.is_empty());
        assert!(catalog.updated_at.is_none());
    }
}
