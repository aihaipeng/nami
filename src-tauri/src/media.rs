use crate::{clipboard_runtime, platform, AppState};
#[cfg(test)]
use nami::clipboard::ClipboardPage;
use nami::clipboard::MAX_IMAGE_BYTES;
use nami::sieve_cache::SieveCache;
#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime},
};
use tauri::{AppHandle, Manager, UriSchemeContext, UriSchemeResponder};

pub(crate) const MEDIA_SCHEME: &str = "nami-media";
const MIN_PREVIEW_PIXELS: u32 = 128;
const MIN_PREVIEW_HEIGHT: u32 = 32;
const MAX_PREVIEW_PIXELS: u32 = 2048;
const DEFAULT_PREVIEW_PIXELS: u32 = 1024;
const MIN_ICON_COVER_PIXELS: u32 = 32;
const MAX_ICON_COVER_PIXELS: u32 = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImagePreviewFit {
    Contain,
    Cover { trim_transparent: bool },
}
const MAX_THUMB_CACHE_FILES: usize = 512;
const MAX_THUMB_CACHE_BYTES: u64 = 32 * 1024 * 1024;
#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
const THUMB_LRU_TOUCH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const FILE_THUMB_MAX_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const MAX_ICON_BYTES: usize = 4 * 1024 * 1024;
#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
const PORTABLE_THUMB_PASSTHROUGH_MAX_BYTES: usize = 16 * 1024 * 1024;
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
const JPEG_SIGNATURE: &[u8; 3] = &[0xFF, 0xD8, 0xFF];
const SVG_PREVIEW_CSP: &str =
    "sandbox; default-src 'none'; img-src data:; style-src 'unsafe-inline'";

const MAX_PREVIEW_SOURCE_CACHE_ENTRIES: usize = 256;
const PREVIEW_SOURCE_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_SOURCE_ICON_CACHE_ENTRIES: usize = 32;
const MAX_SOURCE_ICON_CACHE_BYTES: usize = 512 * 1024;
const SOURCE_ICON_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_SOURCE_APP_META_CACHE_ENTRIES: usize = 64;
const SOURCE_APP_META_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
#[cfg_attr(
    any(not(target_os = "macos"), feature = "portable-ui"),
    allow(dead_code)
)]
const MAX_FILE_ICON_MEDIA_CACHE_ENTRIES: usize = 128;
#[cfg_attr(
    any(not(target_os = "macos"), feature = "portable-ui"),
    allow(dead_code)
)]
const MAX_FILE_ICON_MEDIA_CACHE_BYTES: usize = 2 * 1024 * 1024;
#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    )),
    allow(dead_code)
)]
const FILE_ICON_MEDIA_CACHE_TTL: Duration = Duration::from_secs(10 * 60);

static IMAGE_PREVIEW_SEMAPHORE: std::sync::OnceLock<tokio::sync::Semaphore> =
    std::sync::OnceLock::new();
static NON_IMAGE_MEDIA_SEMAPHORE: std::sync::OnceLock<tokio::sync::Semaphore> =
    std::sync::OnceLock::new();
static PREVIEW_SOURCE_CACHE: std::sync::OnceLock<Mutex<SieveCache<String, PreviewSource>>> =
    std::sync::OnceLock::new();
static SOURCE_ICON_PNG_CACHE: std::sync::OnceLock<Mutex<SieveCache<i64, Vec<u8>>>> =
    std::sync::OnceLock::new();
static SOURCE_APP_META_CACHE: std::sync::OnceLock<Mutex<SieveCache<i64, serde_json::Value>>> =
    std::sync::OnceLock::new();
static FILE_ICON_MEDIA_CACHE: std::sync::OnceLock<Mutex<SieveCache<String, Vec<u8>>>> =
    std::sync::OnceLock::new();
#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
static THUMB_PRUNE_STATE: Mutex<(bool, bool)> = Mutex::new((false, false));
#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
const MAX_THUMB_PRUNE_ROUNDS: usize = 4;

fn image_preview_semaphore() -> &'static tokio::sync::Semaphore {
    IMAGE_PREVIEW_SEMAPHORE.get_or_init(|| tokio::sync::Semaphore::new(2))
}

fn non_image_media_semaphore() -> &'static tokio::sync::Semaphore {
    NON_IMAGE_MEDIA_SEMAPHORE.get_or_init(|| tokio::sync::Semaphore::new(8))
}

fn preview_source_cache() -> &'static Mutex<SieveCache<String, PreviewSource>> {
    PREVIEW_SOURCE_CACHE
        .get_or_init(|| Mutex::new(SieveCache::new(MAX_PREVIEW_SOURCE_CACHE_ENTRIES, None)))
}

fn source_icon_png_cache() -> &'static Mutex<SieveCache<i64, Vec<u8>>> {
    SOURCE_ICON_PNG_CACHE.get_or_init(|| {
        Mutex::new(SieveCache::new(
            MAX_SOURCE_ICON_CACHE_ENTRIES,
            Some(MAX_SOURCE_ICON_CACHE_BYTES),
        ))
    })
}

fn source_app_meta_cache() -> &'static Mutex<SieveCache<i64, serde_json::Value>> {
    SOURCE_APP_META_CACHE
        .get_or_init(|| Mutex::new(SieveCache::new(MAX_SOURCE_APP_META_CACHE_ENTRIES, None)))
}

fn file_icon_media_cache() -> &'static Mutex<SieveCache<String, Vec<u8>>> {
    FILE_ICON_MEDIA_CACHE.get_or_init(|| {
        Mutex::new(SieveCache::new(
            MAX_FILE_ICON_MEDIA_CACHE_ENTRIES,
            Some(MAX_FILE_ICON_MEDIA_CACHE_BYTES),
        ))
    })
}

pub(crate) fn clear_runtime_media_caches() {
    nami::lock_or_recover(preview_source_cache()).clear();
    nami::lock_or_recover(source_icon_png_cache()).clear();
    nami::lock_or_recover(source_app_meta_cache()).clear();
    nami::lock_or_recover(file_icon_media_cache()).clear();
}

pub(crate) fn prune_expired_runtime_media_caches() -> usize {
    prune_expired_runtime_media_caches_at(std::time::Instant::now())
}

pub(crate) fn prune_expired_runtime_media_caches_at(now: std::time::Instant) -> usize {
    nami::lock_or_recover(preview_source_cache()).prune_expired_at(now)
        + nami::lock_or_recover(source_icon_png_cache()).prune_expired_at(now)
        + nami::lock_or_recover(source_app_meta_cache()).prune_expired_at(now)
        + nami::lock_or_recover(file_icon_media_cache()).prune_expired_at(now)
}

pub(crate) fn clear_preview_source_cache() {
    nami::lock_or_recover(preview_source_cache()).clear();
}

pub(crate) fn clear_source_icon_cache() {
    nami::lock_or_recover(source_icon_png_cache()).clear();
    nami::lock_or_recover(source_app_meta_cache()).clear();
}

pub(crate) fn lookup_cached_source_app_meta(id: i64) -> Option<serde_json::Value> {
    nami::lock_or_recover(source_app_meta_cache()).get_cloned(&id)
}

pub(crate) fn cache_rewritten_source_app_meta(
    id: i64,
    mut value: serde_json::Value,
) -> serde_json::Value {
    rewrite_source_app_icon(id, &mut value);
    nami::lock_or_recover(source_app_meta_cache()).insert(
        id,
        value.clone(),
        0,
        Some(SOURCE_APP_META_CACHE_TTL),
    );
    value
}

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    )),
    allow(dead_code)
)]
pub(crate) fn is_safe_file_icon_ext(ext: &str) -> bool {
    !ext.is_empty()
        && ext.len() <= 32
        && ext.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'+')
        })
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
pub(crate) fn file_icon_dir_media_url() -> String {
    media_url("/file-icon/dir")
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
pub(crate) fn file_icon_ext_media_url(ext: &str) -> Option<String> {
    let normalized = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if normalized.is_empty() {
        return Some(media_url("/file-icon/data"));
    }
    is_safe_file_icon_ext(&normalized).then(|| media_url(&format!("/file-icon/ext/{normalized}")))
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
pub(crate) fn file_icon_item_media_url(key: &str) -> String {
    media_url(&format!("/file-icon/item/{key}"))
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
pub(crate) fn file_icon_media_key(
    path: &str,
    exists: bool,
    is_dir: bool,
    metadata: Option<&std::fs::Metadata>,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"file-icon\0");
    hasher.update(path.as_bytes());
    hasher.update([u8::from(exists), u8::from(is_dir)]);
    if exists {
        let meta_owned;
        let meta_ref = match metadata {
            Some(meta) => Some(meta),
            None => {
                meta_owned = std::fs::metadata(path).ok();
                meta_owned.as_ref()
            }
        };
        if let Some(meta) = meta_ref {
            hasher.update(meta.len().to_be_bytes());
            if let Ok(modified) = meta.modified() {
                if let Ok(duration) = modified.duration_since(SystemTime::UNIX_EPOCH) {
                    hasher.update(duration.as_secs().to_be_bytes());
                    hasher.update(duration.subsec_nanos().to_be_bytes());
                }
            }
        }
    }
    format!("{:x}", hasher.finalize())
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
pub(crate) fn has_file_icon_png(key: &str) -> bool {
    nami::lock_or_recover(file_icon_media_cache())
        .get(key)
        .is_some()
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
pub(crate) fn store_file_icon_png(key: String, bytes: Vec<u8>) {
    let len = bytes.len();
    nami::lock_or_recover(file_icon_media_cache()).insert(
        key,
        bytes,
        len,
        Some(FILE_ICON_MEDIA_CACHE_TTL),
    );
}

pub(crate) fn invalidate_preview_source(record_id: &str) {
    nami::lock_or_recover(preview_source_cache()).remove(record_id);
}

#[derive(Debug)]
pub(crate) struct PreviewPayload {
    pub(crate) bytes: Vec<u8>,
    pub(crate) mime: &'static str,
    pub(crate) is_svg: bool,
}

pub(crate) fn media_url(path: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("http://{MEDIA_SCHEME}.localhost{path}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("{MEDIA_SCHEME}://localhost{path}")
    }
}

pub(crate) fn rewrite_source_app_icon(id: i64, value: &mut serde_json::Value) {
    let caps = platform::capabilities();
    let dynamic_bundle_icons = caps.native_history || caps.platform == "windows";
    let Some(object) = value.as_object_mut() else {
        return;
    };
    let has_inline_png = object
        .get("iconDataUrl")
        .and_then(|value| value.as_str())
        .is_some_and(|url| url.starts_with("data:image/png;base64,"));
    let has_bundle_id = dynamic_bundle_icons
        && object
            .get("bundleId")
            .and_then(|value| value.as_str())
            .is_some_and(|bundle| !bundle.trim().is_empty() && bundle != nami::APP_BUNDLE_ID);
    if has_inline_png || has_bundle_id {
        object.insert(
            "iconDataUrl".into(),
            serde_json::Value::String(media_url(&format!("/icon/{id}"))),
        );
    }
}

#[cfg(test)]
pub(crate) fn rewrite_page_source_icons(page: &mut ClipboardPage) {
    for (id, value) in &mut page.sources {
        rewrite_source_app_icon(*id, value);
    }
}

pub(crate) fn thumb_cache_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_cache_dir()
        .ok()
        .map(|root| root.join("clipboard-thumbs"))
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn ensure_thumb_dir(directory: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn extract_stored_image_hash(relative: &str) -> Option<&str> {
    let filename = relative.rsplit('/').next()?;
    let (hash, _) = filename.rsplit_once('.')?;
    if hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        Some(hash)
    } else {
        None
    }
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn fit_box_max_pixels(orig_w: u32, orig_h: u32, max_w: u32, max_h: Option<u32>) -> u32 {
    let Some(max_h) = max_h else {
        return max_w;
    };
    if orig_w == 0 || orig_h == 0 {
        return max_w;
    }
    let scale = (f64::from(max_w) / f64::from(orig_w))
        .min(f64::from(max_h) / f64::from(orig_h))
        .min(1.0);
    let target_w = (f64::from(orig_w) * scale).ceil().max(1.0) as u32;
    let target_h = (f64::from(orig_h) * scale).ceil().max(1.0) as u32;
    target_w.max(target_h).clamp(1, max_w)
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn cache_dim_suffix(max_w: u32, max_h: Option<u32>, fit: ImagePreviewFit) -> String {
    match fit {
        ImagePreviewFit::Cover {
            trim_transparent: true,
        } => format!("sq{max_w}_trim"),
        ImagePreviewFit::Cover {
            trim_transparent: false,
        } => format!("sq{max_w}"),
        ImagePreviewFit::Contain => match max_h {
            Some(h) => format!("{max_w}x{h}"),
            None => max_w.to_string(),
        },
    }
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn stored_image_cache_key(
    relative: &str,
    max_w: u32,
    max_h: Option<u32>,
    fit: ImagePreviewFit,
) -> Option<String> {
    let hash = extract_stored_image_hash(relative)?;
    let dims = cache_dim_suffix(max_w, max_h, fit);
    Some(format!("img_{hash}_{dims}.png"))
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn file_thumb_hash(path: &Path, metadata: &std::fs::Metadata) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"file-thumb\0");
    hasher.update(path.to_string_lossy().as_bytes());
    hasher.update([0]);
    hasher.update(metadata.len().to_be_bytes());
    if let Ok(modified) = metadata.modified() {
        if let Ok(duration) = modified.duration_since(SystemTime::UNIX_EPOCH) {
            hasher.update(duration.as_secs().to_be_bytes());
            hasher.update(duration.subsec_nanos().to_be_bytes());
        }
    }
    format!("{:x}", hasher.finalize())
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn file_image_cache_key(
    path: &Path,
    metadata: &std::fs::Metadata,
    max_w: u32,
    max_h: Option<u32>,
    fit: ImagePreviewFit,
) -> String {
    let hash = file_thumb_hash(path, metadata);
    let dims = cache_dim_suffix(max_w, max_h, fit);
    format!("file_{hash}_{dims}.png")
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn cache_key_stem(key: &str) -> &str {
    key.strip_suffix(".png")
        .or_else(|| key.strip_suffix(".jpg"))
        .unwrap_or(key)
}

// Cross-platform: Windows `set_modified` only requires `FILE_WRITE_ATTRIBUTES` (0x0100) with full
// sharing flags; requesting `GENERIC_WRITE` via `write(true)` amplifies sharing conflicts against
// concurrent atomic replacement/removal and triggers Defender write-rescans on hot cache reads.
pub(crate) fn touch_file_mtime(path: &Path) {
    #[cfg(windows)]
    let opened = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
        std::fs::OpenOptions::new()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .share_mode(FILE_SHARE_ALL)
            .open(path)
    };
    #[cfg(not(windows))]
    let opened = std::fs::OpenOptions::new().write(true).open(path);
    if let Ok(file) = opened {
        let _ = file.set_modified(SystemTime::now());
    }
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn read_cached_image_file(directory: &Path, filename: &str, signature: &[u8]) -> Option<Vec<u8>> {
    let path = directory.join(filename);
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    if !bytes.starts_with(signature) {
        return None;
    }
    let stale_for_lru = metadata
        .modified()
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age >= THUMB_LRU_TOUCH_INTERVAL);
    if stale_for_lru {
        touch_file_mtime(&path);
    }
    Some(bytes)
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
fn read_cached_preview(directory: &Path, key: &str) -> Option<(Vec<u8>, &'static str)> {
    let stem = cache_key_stem(key);
    if let Some(bytes) = read_cached_image_file(directory, &format!("{stem}.jpg"), JPEG_SIGNATURE) {
        return Some((bytes, "image/jpeg"));
    }
    read_cached_image_file(directory, &format!("{stem}.png"), PNG_SIGNATURE)
        .map(|bytes| (bytes, "image/png"))
}

#[cfg(test)]
fn read_cached_png(directory: &Path, key: &str) -> Option<Vec<u8>> {
    read_cached_image_file(directory, key, PNG_SIGNATURE)
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
const THUMB_PRUNE_INTERVAL: usize = 16;
#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
const THUMB_PRUNE_LARGE_WRITE_BYTES: usize = 1024 * 1024;
#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
static THUMB_CACHE_WRITES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn write_cached_preview(directory: &Path, key: &str, bytes: &[u8], mime: &str) {
    let (ext, valid) = match mime {
        "image/jpeg" => ("jpg", bytes.starts_with(JPEG_SIGNATURE)),
        "image/png" => ("png", bytes.starts_with(PNG_SIGNATURE)),
        _ => return,
    };
    if !valid || bytes.len() > MAX_IMAGE_BYTES {
        return;
    }
    if ensure_thumb_dir(directory).is_err() {
        return;
    }
    let filename = format!("{}.{ext}", cache_key_stem(key));
    let target = directory.join(&filename);
    let temp = directory.join(format!(".{filename}.{}.tmp", uuid::Uuid::new_v4().simple()));
    if std::fs::write(&temp, bytes).is_ok() {
        if nami::replace_file_atomic(&temp, &target).is_err() {
            let _ = std::fs::remove_file(&temp);
        } else {
            crate::clipboard_preferences::mark_storage_disk_changed();
            let count = THUMB_CACHE_WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if count.is_multiple_of(THUMB_PRUNE_INTERVAL)
                || bytes.len() >= THUMB_PRUNE_LARGE_WRITE_BYTES
            {
                schedule_thumb_cache_prune(directory);
            }
        }
    } else {
        let _ = std::fs::remove_file(&temp);
    }
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn schedule_thumb_cache_prune(directory: &Path) {
    struct ThumbPruneGuard;
    impl Drop for ThumbPruneGuard {
        fn drop(&mut self) {
            let mut state = nami::lock_or_recover(&THUMB_PRUNE_STATE);
            state.0 = false;
            state.1 = false;
        }
    }
    {
        let mut state = nami::lock_or_recover(&THUMB_PRUNE_STATE);
        if state.0 {
            state.1 = true;
            return;
        }
        state.0 = true;
        state.1 = false;
    }
    let dir = directory.to_path_buf();
    let run = move || {
        let mut guard = Some(ThumbPruneGuard);
        for round in 0..MAX_THUMB_PRUNE_ROUNDS {
            let _ = prune_thumb_cache(&dir, MAX_THUMB_CACHE_FILES, MAX_THUMB_CACHE_BYTES);
            let mut state = nami::lock_or_recover(&THUMB_PRUNE_STATE);
            if !state.1 || round + 1 >= MAX_THUMB_PRUNE_ROUNDS {
                state.0 = false;
                state.1 = false;
                // Disarm guard drop after atomically clearing under the same lock.
                if let Some(g) = guard.take() {
                    std::mem::forget(g);
                }
                break;
            }
            state.1 = false;
        }
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        drop(handle.spawn_blocking(run));
    } else {
        run();
    }
}

#[cfg(test)]
fn write_cached_png(directory: &Path, key: &str, bytes: &[u8]) {
    write_cached_preview(directory, key, bytes, "image/png");
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
fn prune_thumb_cache(directory: &Path, max_files: usize, max_bytes: u64) -> (usize, u64) {
    let (removed, removed_bytes) = prune_thumbs_single_pass(
        directory,
        None,
        Duration::from_secs(60),
        None,
        max_files,
        max_bytes,
    );
    if removed > 0 {
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
    (removed, removed_bytes)
}

fn prune_thumbs_single_pass(
    directory: &Path,
    referenced_hashes: Option<&std::collections::HashSet<&str>>,
    min_tmp_age: Duration,
    file_thumb_max_age: Option<Duration>,
    max_files: usize,
    max_bytes: u64,
) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return (0, 0);
    };
    let now = SystemTime::now();
    let mut survivors = Vec::new();
    let mut total_bytes = 0u64;
    let mut removed = 0usize;
    let mut removed_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let len = metadata.len();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let is_tmp = name.starts_with('.') && name.ends_with(".tmp");
        if is_tmp {
            let stale = min_tmp_age.is_zero()
                || metadata
                    .modified()
                    .ok()
                    .and_then(|modified| now.duration_since(modified).ok())
                    .is_some_and(|age| age >= min_tmp_age);
            if stale && std::fs::remove_file(&path).is_ok() {
                removed += 1;
                removed_bytes = removed_bytes.saturating_add(len);
            }
            continue;
        }
        let should_evict_now = if let Some(rest) = name.strip_prefix("img_") {
            referenced_hashes.is_some_and(|refs| {
                rest.split_once('_')
                    .map(|(hash, _)| !refs.contains(hash))
                    .unwrap_or(false)
            })
        } else if name.starts_with("file_") {
            file_thumb_max_age.is_some_and(|max_age| {
                max_age.is_zero()
                    || metadata
                        .modified()
                        .ok()
                        .and_then(|modified| now.duration_since(modified).ok())
                        .is_some_and(|age| age >= max_age)
            })
        } else {
            false
        };
        if should_evict_now {
            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
                removed_bytes = removed_bytes.saturating_add(len);
            }
            continue;
        }
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(len);
        survivors.push((path, len, modified));
    }
    if survivors.len() > max_files || total_bytes > max_bytes {
        survivors.sort_by_key(|(_, _, modified)| *modified);
        let mut remaining_files = survivors.len();
        for (path, len, _) in survivors {
            if remaining_files <= max_files && total_bytes <= max_bytes {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                removed += 1;
                removed_bytes = removed_bytes.saturating_add(len);
                remaining_files = remaining_files.saturating_sub(1);
                total_bytes = total_bytes.saturating_sub(len);
            }
        }
    }
    (removed, removed_bytes)
}

pub(crate) async fn remove_thumbs_for_image_paths_async(
    app: &AppHandle,
    relative_paths: Vec<String>,
) {
    if relative_paths.is_empty() {
        return;
    }
    let Some(directory) = thumb_cache_dir(app) else {
        return;
    };
    let _ = tauri::async_runtime::spawn_blocking(move || {
        remove_thumbs_for_image_paths_in(&directory, &relative_paths);
    })
    .await;
}

pub(crate) fn remove_thumbs_for_image_paths_in(directory: &Path, relative_paths: &[String]) {
    let hashes: std::collections::HashSet<&str> = relative_paths
        .iter()
        .filter_map(|path| extract_stored_image_hash(path))
        .collect();
    if hashes.is_empty() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut removed_any = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name
            .strip_prefix("img_")
            .and_then(|rest| rest.split('_').next())
            .is_some_and(|hash| hashes.contains(hash))
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed_any = true;
        }
    }
    if removed_any {
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
}

#[cfg(any(
    all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ),
    test
))]
pub(crate) fn remove_file_thumbs_for_paths_in(directory: &Path, paths: &[PathBuf]) {
    let hashes: std::collections::HashSet<String> = paths
        .iter()
        .filter_map(|path| {
            let meta = std::fs::metadata(path).ok()?;
            meta.is_file().then(|| file_thumb_hash(path, &meta))
        })
        .collect();
    if hashes.is_empty() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut removed_any = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name
            .strip_prefix("file_")
            .and_then(|rest| rest.split('_').next())
            .is_some_and(|hash| hashes.contains(hash))
            && std::fs::remove_file(entry.path()).is_ok()
        {
            removed_any = true;
        }
    }
    if removed_any {
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
}

pub(crate) async fn remove_file_thumbs_for_paths_async(app: &AppHandle, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    #[cfg(any(
        all(
            any(target_os = "macos", target_os = "windows"),
            not(feature = "portable-ui")
        ),
        test
    ))]
    if let Some(directory) = thumb_cache_dir(app) {
        let _ = tauri::async_runtime::spawn_blocking(move || {
            remove_file_thumbs_for_paths_in(&directory, &paths);
        })
        .await;
    }
    #[cfg(all(
        any(
            not(any(target_os = "macos", target_os = "windows")),
            feature = "portable-ui"
        ),
        not(test)
    ))]
    let _ = (app, paths);
}

pub(crate) fn remove_file_thumbs(app: &AppHandle) {
    let Some(directory) = thumb_cache_dir(app) else {
        return;
    };
    drop(tauri::async_runtime::spawn_blocking(move || {
        remove_file_thumbs_in(&directory);
    }));
}

pub(crate) async fn remove_file_thumbs_async(app: &AppHandle) {
    let Some(directory) = thumb_cache_dir(app) else {
        return;
    };
    let _ = tauri::async_runtime::spawn_blocking(move || {
        remove_file_thumbs_in(&directory);
    })
    .await;
}

pub(crate) fn remove_file_thumbs_in(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut removed_any = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with("file_") && std::fs::remove_file(entry.path()).is_ok()
        {
            removed_any = true;
        }
    }
    if removed_any {
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StaleCachePruneOutcome {
    pub(crate) removed: usize,
    pub(crate) bytes: u64,
    pub(crate) has_remaining_drag_exports: bool,
}

pub(crate) fn prune_stale_caches(
    app: &AppHandle,
    referenced_images: &std::collections::HashSet<String>,
    drag_max_age: std::time::Duration,
    prune_link_preview: bool,
) -> StaleCachePruneOutcome {
    let Ok(cache_root) = app.path().app_cache_dir() else {
        return StaleCachePruneOutcome::default();
    };
    let mut outcome = prune_stale_caches_in(
        &cache_root,
        referenced_images,
        std::time::Duration::from_secs(60),
        drag_max_age,
    );
    if prune_link_preview {
        let (lp_removed, lp_bytes) = crate::link_preview::prune_caches(app);
        outcome.removed = outcome.removed.saturating_add(lp_removed);
        outcome.bytes = outcome.bytes.saturating_add(lp_bytes);
    }
    outcome
}

fn dir_regular_bytes(directory: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return 0;
    };
    let mut bytes = 0u64;
    for entry in entries.flatten() {
        if let Ok(meta) = std::fs::symlink_metadata(entry.path()) {
            if meta.is_file() {
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    bytes
}

pub(crate) fn clear_dir_regular_files(directory: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return 0;
    };
    let mut removed_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if meta.is_file() && std::fs::remove_file(&path).is_ok() {
                removed_bytes = removed_bytes.saturating_add(meta.len());
            }
        }
    }
    if removed_bytes > 0 {
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
    removed_bytes
}

pub(crate) fn app_cache_bytes_in(cache_root: &Path) -> u64 {
    let lp = cache_root.join("link-previews");
    [
        cache_root.join("clipboard-thumbs"),
        cache_root.join("drag-exports"),
        lp.join("meta"),
        lp.join("favicons"),
        lp.join("images"),
    ]
    .iter()
    .fold(0u64, |acc, dir| acc.saturating_add(dir_regular_bytes(dir)))
}

pub(crate) fn app_cache_bytes(app: &AppHandle) -> u64 {
    let Ok(cache_root) = app.path().app_cache_dir() else {
        return 0;
    };
    app_cache_bytes_in(&cache_root)
}

pub(crate) async fn clear_all_app_caches(app: &AppHandle) -> u64 {
    let lp_root = crate::link_preview::cache_root(app);
    let cache_root = app.path().app_cache_dir().ok();
    let app_for_clear = app.clone();
    let removed_bytes = tauri::async_runtime::spawn_blocking(move || {
        let state = app_for_clear.state::<AppState>();
        let lp_bytes = state.link_preview.clear_all_caches(lp_root.as_deref());
        let media_bytes = if let Some(root) = cache_root {
            clear_dir_regular_files(&root.join("clipboard-thumbs"))
                .saturating_add(clear_dir_regular_files(&root.join("drag-exports")))
        } else {
            0
        };
        state.verified_image_cache.clear();
        clear_runtime_media_caches();
        crate::clipboard_text::clear_image_text_cache();
        platform::clear_icon_caches();
        platform::release_allocator_memory();
        lp_bytes.saturating_add(media_bytes)
    })
    .await
    .unwrap_or(0);

    crate::link_preview::emit_cache_cleared(app);
    removed_bytes
}

fn prune_stale_caches_in(
    cache_root: &Path,
    referenced_images: &std::collections::HashSet<String>,
    min_tmp_age: std::time::Duration,
    drag_max_age: std::time::Duration,
) -> StaleCachePruneOutcome {
    prune_stale_caches_in_with_limits(
        cache_root,
        referenced_images,
        min_tmp_age,
        drag_max_age,
        MAX_THUMB_CACHE_FILES,
        MAX_THUMB_CACHE_BYTES,
    )
}

fn prune_stale_caches_in_with_limits(
    cache_root: &Path,
    referenced_images: &std::collections::HashSet<String>,
    min_tmp_age: std::time::Duration,
    drag_max_age: std::time::Duration,
    max_thumb_files: usize,
    max_thumb_bytes: u64,
) -> StaleCachePruneOutcome {
    let referenced_hashes: std::collections::HashSet<&str> = referenced_images
        .iter()
        .filter_map(|rel| extract_stored_image_hash(rel))
        .collect();
    let thumbs_dir = cache_root.join("clipboard-thumbs");
    let (thumb_removed, thumb_bytes) = prune_thumbs_single_pass(
        &thumbs_dir,
        Some(&referenced_hashes),
        min_tmp_age,
        Some(FILE_THUMB_MAX_AGE),
        max_thumb_files,
        max_thumb_bytes,
    );
    let (drag_removed, drag_bytes, has_remaining_drag_exports) =
        prune_expired_files(&cache_root.join("drag-exports"), drag_max_age);
    let total_removed = thumb_removed + drag_removed;
    if total_removed > 0 {
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
    StaleCachePruneOutcome {
        removed: total_removed,
        bytes: thumb_bytes.saturating_add(drag_bytes),
        has_remaining_drag_exports,
    }
}

fn prune_expired_files(directory: &Path, max_age: std::time::Duration) -> (usize, u64, bool) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return (0, 0, false);
    };
    let now = SystemTime::now();
    let mut removed = 0usize;
    let mut bytes = 0u64;
    let mut remaining = false;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let expired = max_age.is_zero()
            || metadata
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age >= max_age);
        if !expired {
            remaining = true;
            continue;
        }
        let len = metadata.len();
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
            bytes = bytes.saturating_add(len);
        } else {
            remaining = true;
        }
    }
    (removed, bytes, remaining)
}

#[derive(Clone)]
enum PreviewSource {
    StoredImage { relative: String },
    LocalFile { path: PathBuf },
}

async fn resolve_preview_source(
    app: &AppHandle,
    record_id: String,
) -> Result<PreviewSource, String> {
    if let Some(hit) = nami::lock_or_recover(preview_source_cache()).get_cloned(&record_id) {
        return Ok(hit);
    }
    let lookup_id = record_id.clone();
    let source = clipboard_runtime::database_read(app, move |database| {
        database.clipboard_preview_source(&lookup_id)
    })
    .await?;
    let source = match source {
        nami::database::ClipboardPreviewSource::StoredImage { relative } => {
            PreviewSource::StoredImage { relative }
        }
        nami::database::ClipboardPreviewSource::LocalFiles { paths } => {
            if paths.len() != 1 {
                return Err("invalid_argument".into());
            }
            let path = PathBuf::from(&paths[0]);
            if !path.is_absolute() || paths[0].contains('\0') {
                return Err("storage_corrupt".into());
            }
            if !nami::clipboard::open_target::is_safe_local_file_path(&path) {
                return Err("invalid_argument".into());
            }
            PreviewSource::LocalFile { path }
        }
    };
    nami::lock_or_recover(preview_source_cache()).insert(
        record_id,
        source.clone(),
        0,
        Some(PREVIEW_SOURCE_CACHE_TTL),
    );
    Ok(source)
}

fn try_load_local_svg(path: &Path) -> Result<Option<PreviewPayload>, String> {
    if !nami::clipboard::is_svg_path(path) {
        return Ok(None);
    }
    let bytes =
        nami::clipboard::read_file_preview_bounded(path, nami::clipboard::MAX_SVG_PREVIEW_BYTES)?;
    if !nami::clipboard::is_likely_svg(&bytes) {
        return Err("clipboard_image_invalid".into());
    }
    Ok(Some(PreviewPayload {
        bytes,
        mime: "image/svg+xml; charset=utf-8",
        is_svg: true,
    }))
}

fn effective_image_file_preview_enabled(app: &AppHandle) -> bool {
    nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_image_file_preview_enabled()
}

fn effective_link_preview_enabled(app: &AppHandle) -> bool {
    nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_link_preview_enabled()
}

fn probe_local_media_metadata(path: &Path) -> Result<std::fs::Metadata, String> {
    if !nami::clipboard::open_target::is_safe_local_file_path(path) {
        return Err("invalid_argument".into());
    }
    let metadata =
        std::fs::metadata(path).map_err(|err| nami::clipboard::map_local_file_io_error(&err))?;
    if !metadata.is_file() {
        return Err("invalid_argument".into());
    }
    if nami::clipboard::is_dataless_file(&metadata) {
        return Err("clipboard_file_unavailable".into());
    }
    if let Err(err) = std::fs::File::open(path) {
        return Err(nami::clipboard::map_local_file_io_error(&err).into());
    }
    Ok(metadata)
}

pub(crate) async fn load_enlarged_image(
    app: &AppHandle,
    record_id: String,
    budget: platform::EnlargedDecodeBudget,
) -> Result<platform::DecodedEnlargedImage, String> {
    let root = clipboard_runtime::image_root(app)?;
    let verified_cache = std::sync::Arc::clone(&app.state::<AppState>().verified_image_cache);
    let source = resolve_preview_source(app, record_id).await?;
    let is_local_file = matches!(source, PreviewSource::LocalFile { .. });
    if is_local_file && !effective_image_file_preview_enabled(app) {
        return Err("clipboard_file_unavailable".into());
    }
    let _permit = image_preview_semaphore()
        .acquire()
        .await
        .map_err(|_| "storage_worker")?;
    if is_local_file && !effective_image_file_preview_enabled(app) {
        return Err("clipboard_file_unavailable".into());
    }
    tauri::async_runtime::spawn_blocking(move || match source {
        PreviewSource::StoredImage { relative } => {
            let (path, _meta) = verified_cache.verify_and_cache_path(&root, &relative)?;
            platform::clipboard_image_enlarge_from_path(&path, budget).map_err(str::to_owned)
        }
        PreviewSource::LocalFile { path } => {
            let metadata = probe_local_media_metadata(&path)?;
            if metadata.len() > MAX_IMAGE_BYTES as u64 {
                return Err("clipboard_image_limit".into());
            }
            platform::clipboard_image_enlarge_from_path(&path, budget).map_err(str::to_owned)
        }
    })
    .await
    .map_err(|_| "storage_worker")?
}

fn is_detail_image_request_stale_for_state(
    windows: &nami::model::WindowState,
    record_id: &str,
) -> bool {
    let Some(active_id) = windows.clipboard_detail_id.as_deref() else {
        return false;
    };
    !windows.clipboard_visible || !windows.clipboard_detail_visible || active_id != record_id
}

fn is_detail_image_request_stale(app: &AppHandle, record_id: &str) -> bool {
    let state = app.state::<AppState>();
    let windows = nami::lock_or_recover(&state.windows);
    is_detail_image_request_stale_for_state(&windows, record_id)
}

fn valid_image_preview_dimensions(
    max_pixels: u32,
    max_height: Option<u32>,
    fit: ImagePreviewFit,
    detail_only: bool,
) -> bool {
    match fit {
        ImagePreviewFit::Cover { .. } => {
            !detail_only
                && (MIN_ICON_COVER_PIXELS..=MAX_ICON_COVER_PIXELS).contains(&max_pixels)
                && max_height.is_none_or(|h| h == max_pixels)
        }
        ImagePreviewFit::Contain => {
            (MIN_PREVIEW_PIXELS..=MAX_PREVIEW_PIXELS).contains(&max_pixels)
                && max_height.is_none_or(|h| (MIN_PREVIEW_HEIGHT..=MAX_PREVIEW_PIXELS).contains(&h))
        }
    }
}

pub(crate) async fn load_image_preview_payload(
    app: &AppHandle,
    record_id: String,
    max_pixels: u32,
    max_height: Option<u32>,
    fit: ImagePreviewFit,
    detail_only: bool,
) -> Result<PreviewPayload, String> {
    if !valid_image_preview_dimensions(max_pixels, max_height, fit, detail_only) {
        return Err("invalid_argument".into());
    }
    if detail_only && is_detail_image_request_stale(app, &record_id) {
        return Err("preview_stale".into());
    }
    let root = clipboard_runtime::image_root(app)?;
    let cache_dir = thumb_cache_dir(app);
    let verified_cache = app.state::<AppState>().verified_image_cache.clone();
    let source = resolve_preview_source(app, record_id.clone()).await?;
    let is_local_file = matches!(source, PreviewSource::LocalFile { .. });
    if is_local_file && !effective_image_file_preview_enabled(app) {
        return Err("clipboard_file_unavailable".into());
    }
    // Fast path: serve warm disk thumbnail hits under the 8-permit non-image semaphore so
    // two slow uncached ImageIO decodes never stall cached cards in the viewport.
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    let precomputed = if let Some(dir) = cache_dir.clone() {
        let fast_source = source.clone();
        let fast_permit = non_image_media_semaphore()
            .acquire()
            .await
            .map_err(|_| "storage_worker")?;
        if detail_only && is_detail_image_request_stale(app, &record_id) {
            return Err("preview_stale".into());
        }
        if is_local_file && !effective_image_file_preview_enabled(app) {
            return Err("clipboard_file_unavailable".into());
        }
        let lookup = tauri::async_runtime::spawn_blocking(move || {
            try_read_cached_preview_fast(&dir, &fast_source, max_pixels, max_height, fit)
        })
        .await
        .map_err(|_| "storage_worker")?;
        drop(fast_permit);
        match lookup {
            FastPreviewLookup::Hit(payload) => return Ok(payload),
            FastPreviewLookup::Miss(precomputed) => precomputed,
        }
    } else {
        PrecomputedPreviewLookup::default()
    };
    let _permit = image_preview_semaphore()
        .acquire()
        .await
        .map_err(|_| "storage_worker")?;
    if detail_only && is_detail_image_request_stale(app, &record_id) {
        return Err("preview_stale".into());
    }
    if is_local_file && !effective_image_file_preview_enabled(app) {
        return Err("clipboard_file_unavailable".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(all(
            any(target_os = "macos", target_os = "windows"),
            not(feature = "portable-ui")
        ))]
        {
            load_preview_payload_with_cache_and_precomputed(
                &root,
                cache_dir.as_deref(),
                Some(&verified_cache),
                source,
                max_pixels,
                max_height,
                fit,
                precomputed,
            )
        }
        #[cfg(any(
            not(any(target_os = "macos", target_os = "windows")),
            feature = "portable-ui"
        ))]
        {
            load_preview_payload_with_cache(
                &root,
                cache_dir.as_deref(),
                Some(&verified_cache),
                source,
                max_pixels,
                max_height,
                fit,
            )
        }
    })
    .await
    .map_err(|_| "storage_worker")?
}

pub(crate) async fn load_image_preview(
    app: &AppHandle,
    record_id: String,
    max_pixels: u32,
    max_height: Option<u32>,
) -> Result<Vec<u8>, String> {
    load_image_preview_payload(
        app,
        record_id,
        max_pixels,
        max_height,
        ImagePreviewFit::Contain,
        false,
    )
    .await
    .map(|payload| payload.bytes)
}

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
fn passthrough_web_raster(bytes: Vec<u8>) -> Result<PreviewPayload, String> {
    let mime = nami::clipboard::detect_web_raster_mime(&bytes).ok_or("clipboard_image_invalid")?;
    let (w, h) = platform::image_dimensions(&bytes)?;
    if u64::from(w) * u64::from(h) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS {
        return Err("clipboard_image_limit".into());
    }
    Ok(PreviewPayload {
        bytes,
        mime,
        is_svg: false,
    })
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
#[derive(Default)]
struct PrecomputedPreviewLookup {
    cache_key: Option<String>,
    local_metadata: Option<std::fs::Metadata>,
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
enum FastPreviewLookup {
    Hit(PreviewPayload),
    Miss(PrecomputedPreviewLookup),
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
fn try_read_cached_preview_fast(
    cache_dir: &Path,
    source: &PreviewSource,
    max_pixels: u32,
    max_height: Option<u32>,
    fit: ImagePreviewFit,
) -> FastPreviewLookup {
    let precomputed = match source {
        PreviewSource::StoredImage { relative } => PrecomputedPreviewLookup {
            cache_key: stored_image_cache_key(relative, max_pixels, max_height, fit),
            local_metadata: None,
        },
        PreviewSource::LocalFile { path } => {
            if nami::clipboard::is_svg_path(path) {
                return FastPreviewLookup::Miss(PrecomputedPreviewLookup::default());
            }
            let Some(metadata) = probe_local_media_metadata(path)
                .ok()
                .filter(|metadata| metadata.len() <= MAX_IMAGE_BYTES as u64)
            else {
                return FastPreviewLookup::Miss(PrecomputedPreviewLookup::default());
            };
            let key = file_image_cache_key(path, &metadata, max_pixels, max_height, fit);
            PrecomputedPreviewLookup {
                cache_key: Some(key),
                local_metadata: Some(metadata),
            }
        }
    };
    if let Some(key) = precomputed.cache_key.as_deref() {
        if let Some((bytes, mime)) = read_cached_preview(cache_dir, key) {
            return FastPreviewLookup::Hit(PreviewPayload {
                bytes,
                mime,
                is_svg: false,
            });
        }
    }
    FastPreviewLookup::Miss(precomputed)
}

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui",
    test
))]
fn load_preview_payload_with_cache(
    root: &Path,
    cache_dir: Option<&Path>,
    verified_cache: Option<&crate::clipboard_detail::VerifiedImageCache>,
    source: PreviewSource,
    max_pixels: u32,
    max_height: Option<u32>,
    fit: ImagePreviewFit,
) -> Result<PreviewPayload, String> {
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    {
        load_preview_payload_with_cache_and_precomputed(
            root,
            cache_dir,
            verified_cache,
            source,
            max_pixels,
            max_height,
            fit,
            PrecomputedPreviewLookup::default(),
        )
    }
    #[cfg(any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ))]
    {
        let _ = (verified_cache, cache_dir, max_pixels, fit);
        match source {
            PreviewSource::StoredImage { relative } => {
                let bytes = nami::clipboard::read_image(root, &relative)?;
                passthrough_web_raster(bytes)
            }
            PreviewSource::LocalFile { path } => {
                if !nami::clipboard::open_target::is_safe_local_file_path(&path) {
                    return Err("invalid_argument".into());
                }
                if let Some(svg) = try_load_local_svg(&path)? {
                    return Ok(svg);
                }
                let limit = if max_height.is_some() {
                    PORTABLE_THUMB_PASSTHROUGH_MAX_BYTES
                } else {
                    MAX_IMAGE_BYTES
                };
                let bytes = nami::clipboard::read_file_preview_bounded(&path, limit)?;
                passthrough_web_raster(bytes)
            }
        }
    }
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
#[allow(clippy::too_many_arguments)]
fn load_preview_payload_with_cache_and_precomputed(
    root: &Path,
    cache_dir: Option<&Path>,
    verified_cache: Option<&crate::clipboard_detail::VerifiedImageCache>,
    source: PreviewSource,
    max_pixels: u32,
    max_height: Option<u32>,
    fit: ImagePreviewFit,
    precomputed: PrecomputedPreviewLookup,
) -> Result<PreviewPayload, String> {
    let render_and_cache = |path: &Path,
                            cache_key: Option<&str>,
                            known_dims: Option<(u32, u32)>|
     -> Result<PreviewPayload, String> {
        let preview = match fit {
            ImagePreviewFit::Cover { trim_transparent } => {
                platform::clipboard_square_icon_thumb_from_path(path, max_pixels, trim_transparent)
            }
            ImagePreviewFit::Contain => {
                let effective = match max_height {
                    Some(max_h) => match known_dims
                        .or_else(|| platform::image_dimensions_from_path(path).ok())
                    {
                        Some((w, h)) => fit_box_max_pixels(w, h, max_pixels, Some(max_h)),
                        None => max_pixels,
                    },
                    None => max_pixels,
                };
                platform::clipboard_image_preview_encoded_from_path(path, effective)
            }
        }
        .map_err(str::to_owned)?;
        if let (Some(dir), Some(key)) = (cache_dir, cache_key) {
            write_cached_preview(dir, key, &preview.bytes, preview.mime);
        }
        // Return temporary CoreGraphics/ImageIO raster pages back to the OS right after
        // generating an uncached thumbnail so fast scrolling does not balloon Host RAM.
        platform::release_allocator_memory();
        Ok(PreviewPayload {
            bytes: preview.bytes,
            mime: preview.mime,
            is_svg: false,
        })
    };
    match source {
        PreviewSource::StoredImage { relative } => {
            let cache_key = precomputed
                .cache_key
                .or_else(|| stored_image_cache_key(&relative, max_pixels, max_height, fit));
            if let (Some(dir), Some(key)) = (cache_dir, cache_key.as_deref()) {
                if let Some((bytes, mime)) = read_cached_preview(dir, key) {
                    return Ok(PreviewPayload {
                        bytes,
                        mime,
                        is_svg: false,
                    });
                }
            }
            let (path, dims) = match verified_cache {
                Some(cache) => {
                    let (path, meta) = cache.verify_and_cache_path(root, &relative)?;
                    let dims = match (meta.width, meta.height) {
                        (Some(w), Some(h)) => (w, h),
                        _ => platform::image_dimensions_from_path(&path)?,
                    };
                    (path, dims)
                }
                None => {
                    let path = nami::clipboard::verified_image_path(root, &relative)?;
                    let dims = platform::image_dimensions_from_path(&path)?;
                    (path, dims)
                }
            };
            if u64::from(dims.0) * u64::from(dims.1) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS {
                return Err("clipboard_image_limit".into());
            }
            render_and_cache(&path, cache_key.as_deref(), Some(dims))
        }
        PreviewSource::LocalFile { path } => {
            let cache_key = match precomputed.local_metadata {
                Some(metadata) => precomputed.cache_key.unwrap_or_else(|| {
                    file_image_cache_key(&path, &metadata, max_pixels, max_height, fit)
                }),
                None => {
                    let metadata = probe_local_media_metadata(&path)?;
                    if let Some(svg) = try_load_local_svg(&path)? {
                        return Ok(svg);
                    }
                    if metadata.len() > MAX_IMAGE_BYTES as u64 {
                        return Err("clipboard_image_limit".into());
                    }
                    file_image_cache_key(&path, &metadata, max_pixels, max_height, fit)
                }
            };
            if let Some(dir) = cache_dir {
                if let Some((bytes, mime)) = read_cached_preview(dir, &cache_key) {
                    return Ok(PreviewPayload {
                        bytes,
                        mime,
                        is_svg: false,
                    });
                }
            }
            let (w, h) = platform::image_dimensions_from_path(&path)?;
            if u64::from(w) * u64::from(h) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS {
                return Err("clipboard_image_limit".into());
            }
            render_and_cache(&path, Some(&cache_key), Some((w, h)))
        }
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui"), test))]
fn load_preview_with_cache(
    root: &Path,
    cache_dir: Option<&Path>,
    verified_cache: Option<&crate::clipboard_detail::VerifiedImageCache>,
    source: PreviewSource,
    max_pixels: u32,
    max_height: Option<u32>,
) -> Result<Vec<u8>, String> {
    load_preview_payload_with_cache(
        root,
        cache_dir,
        verified_cache,
        source,
        max_pixels,
        max_height,
        ImagePreviewFit::Contain,
    )
    .map(|payload| payload.bytes)
}

#[cfg(test)]
fn load_preview_with_renderer(
    root: &Path,
    cache_dir: Option<&Path>,
    source: PreviewSource,
    max_pixels: u32,
    max_height: Option<u32>,
    render: impl FnOnce(&[u8], u32) -> Result<Vec<u8>, &'static str>,
) -> Result<Vec<u8>, String> {
    let target_pixels = |bytes: &[u8]| match max_height {
        Some(max_h) => match platform::image_dimensions(bytes) {
            Ok((w, h)) => fit_box_max_pixels(w, h, max_pixels, Some(max_h)),
            Err(_) => max_pixels,
        },
        None => max_pixels,
    };
    match source {
        PreviewSource::StoredImage { relative } => {
            let cache_key =
                stored_image_cache_key(&relative, max_pixels, max_height, ImagePreviewFit::Contain);
            if let (Some(dir), Some(key)) = (cache_dir, cache_key.as_deref()) {
                if let Some(cached) = read_cached_png(dir, key) {
                    return Ok(cached);
                }
            }
            let bytes = nami::clipboard::read_image(root, &relative)?;
            let effective = target_pixels(&bytes);
            let preview = render(&bytes, effective).map_err(str::to_owned)?;
            if let (Some(dir), Some(key)) = (cache_dir, cache_key.as_deref()) {
                write_cached_png(dir, key, &preview);
            }
            Ok(preview)
        }
        PreviewSource::LocalFile { path } => {
            let metadata = std::fs::metadata(&path)
                .map_err(|err| nami::clipboard::map_local_file_io_error(&err))?;
            if !metadata.is_file() {
                return Err("invalid_argument".into());
            }
            if nami::clipboard::is_dataless_file(&metadata) {
                return Err("clipboard_file_unavailable".into());
            }
            if metadata.len() > MAX_IMAGE_BYTES as u64 {
                return Err("clipboard_image_limit".into());
            }
            let cache_key = file_image_cache_key(
                &path,
                &metadata,
                max_pixels,
                max_height,
                ImagePreviewFit::Contain,
            );
            if let Some(dir) = cache_dir {
                if let Some(cached) = read_cached_png(dir, &cache_key) {
                    return Ok(cached);
                }
            }
            let bytes = nami::clipboard::read_file_preview(&path)?;
            let effective = target_pixels(&bytes);
            let preview = render(&bytes, effective).map_err(str::to_owned)?;
            if let Some(dir) = cache_dir {
                write_cached_png(dir, &cache_key, &preview);
            }
            Ok(preview)
        }
    }
}

pub(crate) fn decode_base64_bounded(input: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() / 4 * 3).min(max_bytes));
    let mut buf = 0u32;
    let mut bits = 0u8;
    let mut padding = 0u8;
    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            padding += 1;
            if padding > 2 {
                return None;
            }
            continue;
        }
        if padding > 0 {
            return None;
        }
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
            if out.len() > max_bytes {
                return None;
            }
        }
    }
    if bits >= 6 || (bits > 0 && (buf & ((1u32 << bits) - 1)) != 0) {
        return None;
    }
    Some(out)
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    decode_base64_bounded(input, MAX_ICON_BYTES)
}

fn decode_png_data_url(url: &str) -> Option<Vec<u8>> {
    let encoded = url.strip_prefix("data:image/png;base64,")?;
    let bytes = decode_base64(encoded)?;
    bytes.starts_with(PNG_SIGNATURE).then_some(bytes)
}

pub(crate) async fn load_source_icon(
    app: &AppHandle,
    source_app_id: i64,
) -> Result<Vec<u8>, String> {
    if source_app_id <= 0 {
        return Err("invalid_argument".into());
    }
    if let Some(cached) = nami::lock_or_recover(source_icon_png_cache()).get_cloned(&source_app_id)
    {
        return Ok(cached);
    }
    let payload = clipboard_runtime::database_read(app, move |database| {
        database.source_app_payload(source_app_id)
    })
    .await?
    .ok_or("not_found")?;
    let value: serde_json::Value = serde_json::from_str(&payload).map_err(|_| "storage_corrupt")?;
    if let Some(png) = value
        .get("iconDataUrl")
        .and_then(|value| value.as_str())
        .and_then(decode_png_data_url)
    {
        let len = png.len();
        nami::lock_or_recover(source_icon_png_cache()).insert(
            source_app_id,
            png.clone(),
            len,
            Some(SOURCE_ICON_CACHE_TTL),
        );
        return Ok(png);
    }
    let bundle_id = value
        .get("bundleId")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != nami::APP_BUNDLE_ID)
        .map(str::to_owned)
        .ok_or("not_found")?;
    let _permit = non_image_media_semaphore()
        .acquire()
        .await
        .map_err(|_| "storage_worker")?;
    let png =
        tauri::async_runtime::spawn_blocking(move || platform::application_icon_png(&bundle_id))
            .await
            .map_err(|_| "storage_worker".to_owned())?
            .ok_or_else(|| "not_found".to_owned())?;
    let len = png.len();
    nami::lock_or_recover(source_icon_png_cache()).insert(
        source_app_id,
        png.clone(),
        len,
        Some(SOURCE_ICON_CACHE_TTL),
    );
    Ok(png)
}

#[derive(Debug, PartialEq, Eq)]
enum FileIconRoute {
    Dir,
    Ext(String),
    Item(String),
}

#[derive(Debug, PartialEq, Eq)]
enum MediaRoute {
    Image {
        record_id: String,
        max_pixels: u32,
        max_height: Option<u32>,
        fit: ImagePreviewFit,
        detail_only: bool,
    },
    Icon {
        source_app_id: i64,
    },
    FileIcon(FileIconRoute),
    Favicon {
        host: String,
    },
    LinkPreview {
        hash: String,
    },
    TranslationScreenshot {
        id: String,
    },
    Wallpaper {
        id: String,
        thumb: bool,
    },
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
            let value = u8::from_str_radix(hex, 16).ok()?;
            out.push(value);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn parse_media_route(uri: &tauri::http::Uri) -> Result<MediaRoute, u16> {
    let path = uri.path();
    if let Some(raw_id) = path.strip_prefix("/image/") {
        if raw_id.is_empty() || raw_id.contains('/') {
            return Err(400);
        }
        let record_id = percent_decode(raw_id).ok_or(400u16)?;
        if record_id.is_empty()
            || record_id.len() > 256
            || record_id.contains('/')
            || record_id.contains('\\')
            || record_id.contains('\0')
            || record_id == "."
            || record_id == ".."
        {
            return Err(400);
        }
        let mut max_pixels = DEFAULT_PREVIEW_PIXELS;
        let mut max_height = None;
        let mut detail_only = false;
        let mut fit_cover = false;
        let mut trim_transparent = false;
        if let Some(query) = uri.query() {
            for pair in query.split('&') {
                if pair.is_empty() {
                    continue;
                }
                if let Some((key, value)) = pair.split_once('=') {
                    match key {
                        "w" => max_pixels = value.parse::<u32>().map_err(|_| 400u16)?,
                        "h" => max_height = Some(value.parse::<u32>().map_err(|_| 400u16)?),
                        // Cache-busting file revision stamp (`mtimeMs`); validate numeric format.
                        "v" => {
                            let _ = value.parse::<u64>().map_err(|_| 400u16)?;
                        }
                        "fit" if value == "cover" => fit_cover = true,
                        "fit" if value == "contain" => fit_cover = false,
                        "fit" => return Err(400),
                        "trim" if value == "1" => trim_transparent = true,
                        "trim" if value == "0" => trim_transparent = false,
                        "trim" => return Err(400),
                        "scope" if value == "detail" => detail_only = true,
                        "scope" => return Err(400),
                        _ => {}
                    }
                }
            }
        }
        if trim_transparent && !fit_cover {
            return Err(400);
        }
        let fit = if fit_cover {
            ImagePreviewFit::Cover { trim_transparent }
        } else {
            ImagePreviewFit::Contain
        };
        if !valid_image_preview_dimensions(max_pixels, max_height, fit, detail_only) {
            return Err(400);
        }
        return Ok(MediaRoute::Image {
            record_id,
            max_pixels,
            max_height,
            fit,
            detail_only,
        });
    }
    if let Some(raw_id) = path.strip_prefix("/icon/") {
        if raw_id.is_empty() || raw_id.contains('/') {
            return Err(400);
        }
        let source_app_id = raw_id.parse::<i64>().map_err(|_| 400u16)?;
        if source_app_id <= 0 {
            return Err(400);
        }
        return Ok(MediaRoute::Icon { source_app_id });
    }
    if let Some(rest) = path.strip_prefix("/file-icon/") {
        if rest == "dir" {
            return Ok(MediaRoute::FileIcon(FileIconRoute::Dir));
        }
        if rest == "data" {
            return Ok(MediaRoute::FileIcon(FileIconRoute::Ext(String::new())));
        }
        if let Some(ext) = rest.strip_prefix("ext/") {
            if !is_safe_file_icon_ext(ext) {
                return Err(400);
            }
            return Ok(MediaRoute::FileIcon(FileIconRoute::Ext(ext.to_owned())));
        }
        if let Some(hash) = rest.strip_prefix("item/") {
            if !crate::link_preview::is_valid_hex_hash(hash) {
                return Err(400);
            }
            return Ok(MediaRoute::FileIcon(FileIconRoute::Item(hash.to_owned())));
        }
        return Err(400);
    }
    if let Some(raw_host) = path.strip_prefix("/favicon/") {
        if raw_host.is_empty() || raw_host.contains('/') {
            return Err(400);
        }
        let host = percent_decode(raw_host).ok_or(400u16)?;
        let canonical = crate::link_preview::canonical_favicon_host(&host).ok_or(400u16)?;
        return Ok(MediaRoute::Favicon { host: canonical });
    }
    if let Some(raw_hash) = path.strip_prefix("/link-preview/") {
        if !crate::link_preview::is_valid_hex_hash(raw_hash) {
            return Err(400);
        }
        return Ok(MediaRoute::LinkPreview {
            hash: raw_hash.to_string(),
        });
    }
    if let Some(raw_id) = path.strip_prefix("/translation-screenshot/") {
        if raw_id.is_empty()
            || raw_id.len() > 64
            || !raw_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(400);
        }
        return Ok(MediaRoute::TranslationScreenshot {
            id: raw_id.to_string(),
        });
    }
    if let Some(rest) = path.strip_prefix("/wallpaper/") {
        let Some((raw_id, variant)) = rest.split_once('/') else {
            return Err(400);
        };
        if !crate::wallpaper::is_valid_wallpaper_id(raw_id) {
            return Err(400);
        }
        let thumb = match variant {
            "thumb" => true,
            "image" => false,
            _ => return Err(400),
        };
        return Ok(MediaRoute::Wallpaper {
            id: raw_id.to_string(),
            thumb,
        });
    }
    Err(404)
}

fn authorize_media_request(webview_label: &str, route: &MediaRoute) -> bool {
    match route {
        MediaRoute::Image { .. }
        | MediaRoute::FileIcon(_)
        | MediaRoute::Favicon { .. }
        | MediaRoute::LinkPreview { .. } => {
            matches!(webview_label, "clipboard" | "clipboard-detail")
        }
        MediaRoute::Icon { .. } => {
            matches!(
                webview_label,
                "clipboard" | "clipboard-detail" | "translation" | "settings"
            )
        }
        MediaRoute::TranslationScreenshot { .. } => webview_label == "translation",
        MediaRoute::Wallpaper { thumb: true, .. } => webview_label == "settings",
        MediaRoute::Wallpaper { thumb: false, .. } => {
            matches!(
                webview_label,
                "clipboard" | "clipboard-detail" | "translation"
            )
        }
    }
}

fn allowed_media_cors_origin(origin: Option<&tauri::http::HeaderValue>) -> Option<&'static str> {
    let raw = origin?.to_str().ok()?;
    match raw {
        "tauri://localhost" => Some("tauri://localhost"),
        "http://tauri.localhost" => Some("http://tauri.localhost"),
        "https://tauri.localhost" => Some("https://tauri.localhost"),
        "http://localhost:5173" if cfg!(debug_assertions) => Some("http://localhost:5173"),
        "http://127.0.0.1:5173" if cfg!(debug_assertions) => Some("http://127.0.0.1:5173"),
        _ => None,
    }
}

fn attach_cors_origin(
    mut response: tauri::http::Response<Vec<u8>>,
    origin: Option<&'static str>,
) -> tauri::http::Response<Vec<u8>> {
    if let Some(origin) = origin {
        if let Ok(value) = tauri::http::HeaderValue::from_str(origin) {
            response
                .headers_mut()
                .insert("Access-Control-Allow-Origin", value);
            response
                .headers_mut()
                .insert("Vary", tauri::http::HeaderValue::from_static("Origin"));
        }
    }
    response
}

fn empty_response(status: u16) -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(status)
        .header("X-Content-Type-Options", "nosniff")
        .body(Vec::new())
        .unwrap()
}

fn image_response(
    bytes: Vec<u8>,
    mime: &str,
    cache_control: &str,
) -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(200)
        .header("Content-Type", mime)
        .header("Cache-Control", cache_control)
        .header("X-Content-Type-Options", "nosniff")
        .body(bytes)
        .unwrap()
}

fn png_response(bytes: Vec<u8>, cache_control: &str) -> tauri::http::Response<Vec<u8>> {
    image_response(bytes, "image/png", cache_control)
}

fn preview_payload_response(
    payload: PreviewPayload,
    cache_control: &str,
) -> tauri::http::Response<Vec<u8>> {
    let mut builder = tauri::http::Response::builder()
        .status(200)
        .header("Content-Type", payload.mime)
        .header("Cache-Control", cache_control)
        .header("X-Content-Type-Options", "nosniff");
    if payload.is_svg {
        builder = builder.header("Content-Security-Policy", SVG_PREVIEW_CSP);
    }
    builder.body(payload.bytes).unwrap()
}

pub(crate) fn handle_uri_scheme_request(
    ctx: UriSchemeContext<'_, tauri::Wry>,
    request: tauri::http::Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let cors_origin = allowed_media_cors_origin(request.headers().get("origin"));
    let method = request.method();
    if method == tauri::http::Method::OPTIONS {
        responder.respond(attach_cors_origin(empty_response(204), cors_origin));
        return;
    }
    if method != tauri::http::Method::GET {
        responder.respond(attach_cors_origin(empty_response(405), cors_origin));
        return;
    }
    let route = match parse_media_route(request.uri()) {
        Ok(route) => route,
        Err(status) => {
            responder.respond(attach_cors_origin(empty_response(status), cors_origin));
            return;
        }
    };
    if !authorize_media_request(ctx.webview_label(), &route) {
        responder.respond(attach_cors_origin(empty_response(403), cors_origin));
        return;
    }
    let app = ctx.app_handle().clone();
    tauri::async_runtime::spawn(async move {
        let response = match route {
            MediaRoute::Image {
                record_id,
                max_pixels,
                max_height,
                fit,
                detail_only,
            } => match load_image_preview_payload(
                &app,
                record_id,
                max_pixels,
                max_height,
                fit,
                detail_only,
            )
            .await
            {
                Ok(payload) => {
                    // Reuse decoded thumbnails across filter switches within a session; idle hide
                    // purges WebKit's non-persistent website data store so bitmaps never accumulate.
                    preview_payload_response(payload, "private, max-age=3600")
                }
                Err(code) => empty_response(match code.as_str() {
                    "preview_stale" => 204,
                    "invalid_argument" => 400,
                    "clipboard_file_denied" => 403,
                    "not_found"
                    | "clipboard_image_missing"
                    | "clipboard_file_missing"
                    | "clipboard_file_unavailable" => 404,
                    "clipboard_image_limit" => 413,
                    "clipboard_image_invalid" => 415,
                    _ => 500,
                }),
            },
            MediaRoute::Icon { source_app_id } => match load_source_icon(&app, source_app_id).await
            {
                Ok(bytes) => png_response(bytes, "private, max-age=86400, immutable"),
                Err(code) => empty_response(match code.as_str() {
                    "invalid_argument" => 400,
                    "not_found" => 404,
                    _ => 500,
                }),
            },
            MediaRoute::FileIcon(icon_route) => match icon_route {
                FileIconRoute::Item(hash) => {
                    match nami::lock_or_recover(file_icon_media_cache()).get_cloned(&hash) {
                        Some(bytes) => png_response(bytes, "private, max-age=86400, immutable"),
                        None => empty_response(404),
                    }
                }
                FileIconRoute::Dir | FileIconRoute::Ext(_) => {
                    match non_image_media_semaphore().acquire().await {
                        Ok(_permit) => {
                            let (ext, is_dir) = match icon_route {
                                FileIconRoute::Dir => (String::new(), true),
                                FileIconRoute::Ext(ext) => (ext, false),
                                FileIconRoute::Item(_) => unreachable!(),
                            };
                            let bytes = tauri::async_runtime::spawn_blocking(move || {
                                platform::file_icon_png_for_extension(&ext, is_dir)
                            })
                            .await
                            .ok()
                            .flatten();
                            match bytes {
                                Some(bytes) => {
                                    png_response(bytes, "private, max-age=86400, immutable")
                                }
                                None => empty_response(404),
                            }
                        }
                        Err(_) => empty_response(500),
                    }
                }
            },
            MediaRoute::Favicon { host } => {
                if !effective_link_preview_enabled(&app) {
                    empty_response(404)
                } else if let Some((bytes, mime)) =
                    crate::link_preview::lookup_cached_favicon_memory(&app, &host)
                {
                    image_response(bytes, mime, "private, max-age=3600")
                } else {
                    match non_image_media_semaphore().acquire().await {
                        Ok(_permit) => {
                            let app_for_read = app.clone();
                            let hit = tauri::async_runtime::spawn_blocking(move || {
                                crate::link_preview::read_cached_favicon(&app_for_read, &host)
                            })
                            .await
                            .ok()
                            .flatten();
                            match hit {
                                Some((bytes, mime)) => {
                                    image_response(bytes, mime, "private, max-age=3600")
                                }
                                None => empty_response(404),
                            }
                        }
                        Err(_) => empty_response(500),
                    }
                }
            }
            MediaRoute::LinkPreview { hash } => {
                if !effective_link_preview_enabled(&app) {
                    empty_response(404)
                } else {
                    match non_image_media_semaphore().acquire().await {
                        Ok(_permit) => {
                            let app_for_read = app.clone();
                            let hit = tauri::async_runtime::spawn_blocking(move || {
                                crate::link_preview::read_cached_preview_image(&app_for_read, &hash)
                            })
                            .await
                            .ok()
                            .flatten();
                            match hit {
                                Some((bytes, mime)) => {
                                    image_response(bytes, mime, "private, max-age=3600, immutable")
                                }
                                None => empty_response(404),
                            }
                        }
                        Err(_) => empty_response(500),
                    }
                }
            }
            MediaRoute::TranslationScreenshot { id } => {
                let bytes = {
                    let state = app.state::<AppState>();
                    let guard = nami::lock_or_recover(&state.translation_screenshot);
                    guard
                        .as_ref()
                        .filter(|session| session.id == id)
                        .map(|session| session.bytes.as_ref().clone())
                };
                match bytes {
                    Some(bytes) => png_response(bytes, "no-store"),
                    None => empty_response(404),
                }
            }
            MediaRoute::Wallpaper { id, thumb } => {
                match non_image_media_semaphore().acquire().await {
                    Ok(_permit) => {
                        let app_for_read = app.clone();
                        let result = tauri::async_runtime::spawn_blocking(move || {
                            crate::wallpaper::read_wallpaper_media(&app_for_read, &id, thumb)
                        })
                        .await
                        .map_err(|_| "storage_worker".to_owned())
                        .and_then(|res| res);
                        match result {
                            Ok(bytes) => image_response(
                                bytes,
                                "image/jpeg",
                                "private, max-age=86400, immutable",
                            ),
                            Err(code) => {
                                empty_response(if code == "invalid_argument" { 400 } else { 404 })
                            }
                        }
                    }
                    Err(_) => empty_response(500),
                }
            }
        };
        responder.respond(attach_cors_origin(response, cors_origin));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn media_cors_origin_allows_only_internal_app_origins() {
        let allowed_tauri = tauri::http::HeaderValue::from_static("tauri://localhost");
        let allowed_win = tauri::http::HeaderValue::from_static("http://tauri.localhost");
        let rejected = tauri::http::HeaderValue::from_static("https://evil.example");
        assert_eq!(
            allowed_media_cors_origin(Some(&allowed_tauri)),
            Some("tauri://localhost")
        );
        assert_eq!(
            allowed_media_cors_origin(Some(&allowed_win)),
            Some("http://tauri.localhost")
        );
        assert_eq!(allowed_media_cors_origin(Some(&rejected)), None);
        assert_eq!(allowed_media_cors_origin(None), None);
    }

    #[test]
    fn parses_media_routes_and_rejects_invalid_or_out_of_budget_requests() {
        let uri: tauri::http::Uri = "nami-media://localhost/image/rec-123?w=768&h=128"
            .parse()
            .unwrap();
        assert_eq!(
            parse_media_route(&uri),
            Ok(MediaRoute::Image {
                record_id: "rec-123".into(),
                max_pixels: 768,
                max_height: Some(128),
                fit: ImagePreviewFit::Contain,
                detail_only: false,
            })
        );
        let icon_cover_uri: tauri::http::Uri =
            "nami-media://localhost/image/rec-123?w=44&h=44&v=12345&fit=cover&trim=1"
                .parse()
                .unwrap();
        assert_eq!(
            parse_media_route(&icon_cover_uri),
            Ok(MediaRoute::Image {
                record_id: "rec-123".into(),
                max_pixels: 44,
                max_height: Some(44),
                fit: ImagePreviewFit::Cover {
                    trim_transparent: true,
                },
                detail_only: false,
            })
        );
        let detail_uri: tauri::http::Uri =
            "nami-media://localhost/image/rec-123?w=1024&h=480&scope=detail"
                .parse()
                .unwrap();
        assert_eq!(
            parse_media_route(&detail_uri),
            Ok(MediaRoute::Image {
                record_id: "rec-123".into(),
                max_pixels: 1024,
                max_height: Some(480),
                fit: ImagePreviewFit::Contain,
                detail_only: true,
            })
        );
        let default_uri: tauri::http::Uri = "nami-media://localhost/image/rec%201".parse().unwrap();
        assert_eq!(
            parse_media_route(&default_uri),
            Ok(MediaRoute::Image {
                record_id: "rec 1".into(),
                max_pixels: DEFAULT_PREVIEW_PIXELS,
                max_height: None,
                fit: ImagePreviewFit::Contain,
                detail_only: false,
            })
        );
        let icon_uri: tauri::http::Uri = "nami-media://localhost/icon/42".parse().unwrap();
        assert_eq!(
            parse_media_route(&icon_uri),
            Ok(MediaRoute::Icon { source_app_id: 42 })
        );
        let favicon_uri: tauri::http::Uri = "nami-media://localhost/favicon/Wallhaven.CC"
            .parse()
            .unwrap();
        assert_eq!(
            parse_media_route(&favicon_uri),
            Ok(MediaRoute::Favicon {
                host: "wallhaven.cc".into()
            })
        );
        let sample_hash = "a".repeat(64);
        let preview_uri: tauri::http::Uri =
            format!("nami-media://localhost/link-preview/{sample_hash}?v=123")
                .parse()
                .unwrap();
        assert_eq!(
            parse_media_route(&preview_uri),
            Ok(MediaRoute::LinkPreview {
                hash: sample_hash.clone()
            })
        );
        for bad in [
            "nami-media://localhost/image/rec-1?w=0",
            "nami-media://localhost/image/rec-1?w=127",
            "nami-media://localhost/image/rec-1?w=2049",
            "nami-media://localhost/image/rec-1?w=768&h=31",
            "nami-media://localhost/image/rec-1?w=768&h=2049",
            "nami-media://localhost/image/rec-1?w=768&scope=invalid",
            "nami-media://localhost/image/rec-1?w=44&h=44&fit=invalid",
            "nami-media://localhost/image/rec-1?w=44&h=44&fit=cover&trim=2",
            "nami-media://localhost/image/rec-1?w=128&trim=1",
            "nami-media://localhost/image/rec-1?w=44&h=64&fit=cover",
            "nami-media://localhost/image/rec-1?w=24&h=24&fit=cover",
            "nami-media://localhost/image/rec-1?w=128&h=128&fit=cover",
            "nami-media://localhost/image/rec-1?w=44&h=44&fit=cover&scope=detail",
            "nami-media://localhost/image/..%2Fsecret?w=512",
            "nami-media://localhost/image/..",
            "nami-media://localhost/icon/0",
            "nami-media://localhost/icon/-1",
            "nami-media://localhost/favicon/localhost",
            "nami-media://localhost/favicon/127.0.0.1",
            "nami-media://localhost/favicon/192.168.1.1",
            "nami-media://localhost/link-preview/not-a-hash",
            "nami-media://localhost/link-preview/..%2Fsecret",
        ] {
            let uri: tauri::http::Uri = bad.parse().unwrap();
            assert_eq!(parse_media_route(&uri), Err(400), "must reject {bad}");
        }
        let unknown: tauri::http::Uri = "nami-media://localhost/other/1".parse().unwrap();
        assert_eq!(parse_media_route(&unknown), Err(404));
        assert!(authorize_media_request(
            "clipboard",
            &MediaRoute::Favicon {
                host: "github.com".into()
            }
        ));
        assert!(!authorize_media_request(
            "settings",
            &MediaRoute::Favicon {
                host: "github.com".into()
            }
        ));
        assert!(authorize_media_request(
            "clipboard-detail",
            &MediaRoute::LinkPreview {
                hash: sample_hash.clone()
            }
        ));
        assert!(!authorize_media_request(
            "translation",
            &MediaRoute::LinkPreview { hash: sample_hash }
        ));
        let wp_thumb_uri: tauri::http::Uri = "nami-media://localhost/wallpaper/abc-123/thumb"
            .parse()
            .unwrap();
        assert_eq!(
            parse_media_route(&wp_thumb_uri),
            Ok(MediaRoute::Wallpaper {
                id: "abc-123".into(),
                thumb: true
            })
        );
        let wp_image_uri: tauri::http::Uri = "nami-media://localhost/wallpaper/abc-123/image"
            .parse()
            .unwrap();
        assert_eq!(
            parse_media_route(&wp_image_uri),
            Ok(MediaRoute::Wallpaper {
                id: "abc-123".into(),
                thumb: false
            })
        );
        for bad_wp in [
            "nami-media://localhost/wallpaper/abc-123",
            "nami-media://localhost/wallpaper/abc-123/other",
            "nami-media://localhost/wallpaper/../thumb",
            "nami-media://localhost/wallpaper/bad%20id/thumb",
        ] {
            let uri: tauri::http::Uri = bad_wp.parse().unwrap();
            assert_eq!(parse_media_route(&uri), Err(400), "must reject {bad_wp}");
        }
        assert!(authorize_media_request(
            "settings",
            &MediaRoute::Wallpaper {
                id: "abc-123".into(),
                thumb: true
            }
        ));
        assert!(!authorize_media_request(
            "settings",
            &MediaRoute::Wallpaper {
                id: "abc-123".into(),
                thumb: false
            }
        ));
        assert!(authorize_media_request(
            "clipboard",
            &MediaRoute::Wallpaper {
                id: "abc-123".into(),
                thumb: false
            }
        ));
        assert!(authorize_media_request(
            "translation",
            &MediaRoute::Wallpaper {
                id: "abc-123".into(),
                thumb: false
            }
        ));
        assert!(!authorize_media_request(
            "clipboard",
            &MediaRoute::Wallpaper {
                id: "abc-123".into(),
                thumb: true
            }
        ));
        assert!(!authorize_media_request(
            "settings",
            &MediaRoute::LinkPreview {
                hash: "b".repeat(64)
            }
        ));
        assert!(authorize_media_request(
            "clipboard",
            &MediaRoute::Image {
                record_id: "a".into(),
                max_pixels: 512,
                max_height: Some(128),
                fit: ImagePreviewFit::Contain,
                detail_only: false,
            }
        ));
        assert!(!authorize_media_request(
            "settings",
            &MediaRoute::Image {
                record_id: "a".into(),
                max_pixels: 512,
                max_height: None,
                fit: ImagePreviewFit::Contain,
                detail_only: true,
            }
        ));
        assert!(authorize_media_request(
            "settings",
            &MediaRoute::Icon { source_app_id: 1 }
        ));
        assert_eq!(fit_box_max_pixels(1920, 1080, 768, Some(128)), 228);
        assert_eq!(fit_box_max_pixels(1000, 2000, 768, Some(128)), 128);
        assert_eq!(fit_box_max_pixels(2400, 300, 768, Some(128)), 768);
        assert_eq!(fit_box_max_pixels(1920, 1080, 1536, None), 1536);
        assert_eq!(
            cache_dim_suffix(
                44,
                Some(44),
                ImagePreviewFit::Cover {
                    trim_transparent: true
                }
            ),
            "sq44_trim"
        );
        assert_eq!(
            cache_dim_suffix(
                44,
                Some(44),
                ImagePreviewFit::Cover {
                    trim_transparent: false
                }
            ),
            "sq44"
        );
        assert_eq!(
            cache_dim_suffix(128, Some(64), ImagePreviewFit::Contain),
            "128x64"
        );
    }

    #[test]
    fn decodes_valid_png_data_url_and_rewrites_page_source_icons() {
        let valid_data_url = "data:image/png;base64,iVBORw0KGgo=";
        assert_eq!(
            decode_png_data_url(valid_data_url).as_deref(),
            Some(PNG_SIGNATURE.as_slice())
        );
        assert_eq!(decode_png_data_url("data:image/png;base64,AAAA"), None);
        assert_eq!(decode_png_data_url("https://example.com/icon.png"), None);

        let mut sources = BTreeMap::new();
        sources.insert(
            7,
            serde_json::json!({ "name": "Finder", "iconDataUrl": valid_data_url }),
        );
        sources.insert(8, serde_json::json!({ "name": "Nami" }));
        sources.insert(
            9,
            serde_json::json!({ "bundleId": "com.apple.Safari", "name": "Safari", "iconDataUrl": null }),
        );
        let mut page = ClipboardPage {
            records: Vec::new(),
            sources,
            cursor: None,
            has_more: false,
            total_records: 0,
        };
        rewrite_page_source_icons(&mut page);
        assert_eq!(
            page.sources[&7]["iconDataUrl"].as_str(),
            Some(media_url("/icon/7").as_str())
        );
        assert!(page.sources[&8].get("iconDataUrl").is_none());
        let caps = platform::capabilities();
        if caps.native_history || caps.platform == "windows" {
            assert_eq!(
                page.sources[&9]["iconDataUrl"].as_str(),
                Some(media_url("/icon/9").as_str())
            );
        } else {
            assert!(page.sources[&9]["iconDataUrl"].is_null());
        }
    }

    #[test]
    fn caches_and_cleans_stored_and_file_image_thumbnails() {
        let base = std::env::temp_dir().join(format!("nami-media-cache-{}", uuid::Uuid::new_v4()));
        let root = base.join("images");
        let cache = base.join("thumbs");
        std::fs::create_dir_all(&root).unwrap();
        let original = b"\x89PNG\r\n\x1a\noriginal-image-payload";
        let relative = nami::clipboard::store_image(&root, original, "png").unwrap();

        let rendered = b"\x89PNG\r\n\x1a\nresized-thumb-bytes".to_vec();
        let mut render_calls = 0usize;
        let first = load_preview_with_renderer(
            &root,
            Some(&cache),
            PreviewSource::StoredImage {
                relative: relative.clone(),
            },
            512,
            None,
            |bytes, max_pixels| {
                render_calls += 1;
                assert_eq!(bytes, original);
                assert_eq!(max_pixels, 512);
                Ok(rendered.clone())
            },
        )
        .unwrap();
        assert_eq!(first, rendered);
        assert_eq!(render_calls, 1);

        let second = load_preview_with_renderer(
            &root,
            Some(&cache),
            PreviewSource::StoredImage {
                relative: relative.clone(),
            },
            512,
            None,
            |_, _| {
                render_calls += 1;
                Err("should_hit_cache")
            },
        )
        .unwrap();
        assert_eq!(second, rendered);
        assert_eq!(render_calls, 1);

        remove_thumbs_for_image_paths_in(&cache, std::slice::from_ref(&relative));
        let cache_key =
            stored_image_cache_key(&relative, 512, None, ImagePreviewFit::Contain).unwrap();
        assert!(!cache.join(cache_key).exists());

        let local = base.join("local.png");
        std::fs::write(&local, original).unwrap();
        let file_thumb = load_preview_with_renderer(
            &root,
            Some(&cache),
            PreviewSource::LocalFile { path: local },
            256,
            Some(128),
            |_, _| Ok(rendered.clone()),
        )
        .unwrap();
        assert_eq!(file_thumb, rendered);
        assert!(std::fs::read_dir(&cache).unwrap().count() == 1);
        remove_file_thumbs_in(&cache);
        assert!(std::fs::read_dir(&cache).unwrap().count() == 0);

        // Verify cache pruning enforces file budget.
        for index in 0..5 {
            write_cached_png(&cache, &format!("img_{index:064x}_256.png"), &rendered);
        }
        prune_thumb_cache(&cache, 2, MAX_THUMB_CACHE_BYTES);
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 2);

        std::fs::remove_dir_all(base).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    #[ignore = "explicit synthetic image preview cold/warm and serialization benchmark"]
    fn benchmark_image_preview_cache() {
        let base = std::env::temp_dir().join(format!("nami-media-bench-{}", uuid::Uuid::new_v4()));
        let root = base.join("images");
        let cache = base.join("thumbs");
        std::fs::create_dir_all(&root).unwrap();
        let fixture = include_bytes!("../icons/icon.png");
        let relative = nami::clipboard::store_image(&root, fixture, "png").unwrap();

        let cold_iters = 20u32;
        let cold_start = std::time::Instant::now();
        let mut preview = Vec::new();
        for _ in 0..cold_iters {
            preview = platform::clipboard_image_preview(fixture, 768).unwrap();
        }
        let cold_avg_ms = cold_start.elapsed().as_secs_f64() * 1000.0 / f64::from(cold_iters);

        // Prime disk cache once.
        let primed = load_preview_with_cache(
            &root,
            Some(&cache),
            None,
            PreviewSource::StoredImage {
                relative: relative.clone(),
            },
            768,
            None,
        )
        .unwrap();
        assert_eq!(primed, preview);

        let warm_iters = 200u32;
        let warm_start = std::time::Instant::now();
        for _ in 0..warm_iters {
            let hit = load_preview_with_cache(
                &root,
                Some(&cache),
                None,
                PreviewSource::StoredImage {
                    relative: relative.clone(),
                },
                768,
                None,
            )
            .unwrap();
            assert_eq!(hit.len(), preview.len());
        }
        let warm_avg_ms = warm_start.elapsed().as_secs_f64() * 1000.0 / f64::from(warm_iters);

        let json_iters = 20u32;
        let json_start = std::time::Instant::now();
        let mut json_len = 0usize;
        for _ in 0..json_iters {
            let encoded = serde_json::to_vec(&serde_json::json!({
                "bytes": &preview,
                "mime": "image/png",
            }))
            .unwrap();
            json_len = encoded.len();
        }
        let json_avg_ms = json_start.elapsed().as_secs_f64() * 1000.0 / f64::from(json_iters);

        eprintln!(
            "BENCH_MEDIA source_bytes={} preview_bytes={} json_bytes={} json_ratio={:.2}x cold_ms={:.3} warm_ms={:.3} speedup={:.1}x json_ser_ms={:.3}",
            fixture.len(),
            preview.len(),
            json_len,
            json_len as f64 / preview.len() as f64,
            cold_avg_ms,
            warm_avg_ms,
            cold_avg_ms / warm_avg_ms.max(0.0001),
            json_avg_ms,
        );

        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn prune_stale_caches_keeps_live_thumbs_and_prunes_stale_entries() {
        let base = std::env::temp_dir().join(format!("nami-prune-cache-{}", uuid::Uuid::new_v4()));
        let thumbs = base.join("clipboard-thumbs");
        let drags = base.join("drag-exports");
        std::fs::create_dir_all(&thumbs).unwrap();
        std::fs::create_dir_all(&drags).unwrap();

        let live_hash = "a".repeat(64);
        let orphan_hash = "b".repeat(64);
        let live_thumb = thumbs.join(format!("img_{live_hash}_512.png"));
        let orphan_thumb = thumbs.join(format!("img_{orphan_hash}_512.png"));
        let stale_tmp = thumbs.join(".partial.tmp");
        let file_thumb = thumbs.join("file_1234_512.png");
        let drag_file = drags.join("Nami_export.png");

        std::fs::write(&live_thumb, b"live-thumb").unwrap();
        std::fs::write(&orphan_thumb, b"orphan-thumb").unwrap();
        std::fs::write(&stale_tmp, b"tmp").unwrap();
        std::fs::write(&file_thumb, b"file-thumb").unwrap();
        std::fs::write(&drag_file, b"drag-export").unwrap();

        let mut referenced = std::collections::HashSet::new();
        referenced.insert(format!("origin/aa/{live_hash}.png"));

        // With 30-min drag max age, a freshly created drag export is preserved while orphan thumb & tmp are pruned.
        let first = prune_stale_caches_in(
            &base,
            &referenced,
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(30 * 60),
        );
        assert_eq!(first.removed, 2);
        assert_eq!(first.bytes, (b"orphan-thumb".len() + b"tmp".len()) as u64);
        assert!(first.has_remaining_drag_exports);
        assert!(live_thumb.exists());
        assert!(file_thumb.exists());
        assert!(drag_file.exists());
        assert!(!orphan_thumb.exists());
        assert!(!stale_tmp.exists());

        // Once expired (ZERO max age), drag export is pruned while live thumb stays intact.
        let second = prune_stale_caches_in(
            &base,
            &referenced,
            std::time::Duration::ZERO,
            std::time::Duration::ZERO,
        );
        assert_eq!(second.removed, 1);
        assert!(!second.has_remaining_drag_exports);
        assert!(live_thumb.exists());
        assert!(!drag_file.exists());

        // Stale file_* thumbs older than FILE_THUMB_MAX_AGE are expired by periodic maintenance.
        let old_time = SystemTime::now() - FILE_THUMB_MAX_AGE - Duration::from_secs(60);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&file_thumb)
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        let third = prune_stale_caches_in(
            &base,
            &referenced,
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(30 * 60),
        );
        assert_eq!(third.removed, 1);
        assert!(!file_thumb.exists());
        assert!(live_thumb.exists());

        // Reading a stale (>24h) cached preview touches its mtime so eviction behaves as LRU.
        let png_thumb = thumbs.join(format!("img_{live_hash}_256.png"));
        std::fs::write(&png_thumb, PNG_SIGNATURE).unwrap();
        let two_days_ago = SystemTime::now() - Duration::from_secs(48 * 60 * 60);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&png_thumb)
            .unwrap()
            .set_modified(two_days_ago)
            .unwrap();
        assert!(read_cached_png(&thumbs, &format!("img_{live_hash}_256.png")).is_some());
        let touched_age = std::fs::metadata(&png_thumb)
            .unwrap()
            .modified()
            .unwrap()
            .elapsed()
            .unwrap();
        assert!(touched_age < Duration::from_secs(60));

        // Single-pass prune_stale_caches_in_with_limits enforces file/byte caps on surviving thumbs.
        let extra_thumb = thumbs.join(format!("img_{live_hash}_128.png"));
        std::fs::write(&extra_thumb, PNG_SIGNATURE).unwrap();
        let capped = prune_stale_caches_in_with_limits(
            &base,
            &referenced,
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(30 * 60),
            1,
            u64::MAX,
        );
        assert_eq!(capped.removed, 2);
        assert_eq!(std::fs::read_dir(&thumbs).unwrap().count(), 1);

        // Runtime media RAM caches expire deterministically on TTL prune.
        let key = format!("ttl-preview-{}", uuid::Uuid::new_v4());
        nami::lock_or_recover(preview_source_cache()).insert(
            key.clone(),
            PreviewSource::StoredImage {
                relative: "origin/aa/test.png".into(),
            },
            0,
            Some(PREVIEW_SOURCE_CACHE_TTL),
        );
        let now = std::time::Instant::now();
        assert_eq!(prune_expired_runtime_media_caches_at(now), 0);
        assert!(nami::lock_or_recover(preview_source_cache())
            .get(&key)
            .is_some());
        let after_ttl = now + PREVIEW_SOURCE_CACHE_TTL + Duration::from_secs(1);
        assert!(prune_expired_runtime_media_caches_at(after_ttl) >= 1);
        assert!(nami::lock_or_recover(preview_source_cache())
            .get(&key)
            .is_none());

        std::fs::remove_dir_all(base).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn local_file_preview_caches_valid_images_and_rejects_pixel_bombs_and_missing_files() {
        let base = std::env::temp_dir().join(format!("nami-local-media-{}", uuid::Uuid::new_v4()));
        let cache = base.join("thumbs");
        std::fs::create_dir_all(&base).unwrap();

        let valid = base.join("photo.jpg");
        std::fs::write(
            &valid,
            include_bytes!("../../tests/fixtures/clipboard-wide.jpg"),
        )
        .unwrap();
        let first = load_preview_with_cache(
            &base,
            Some(&cache),
            None,
            PreviewSource::LocalFile {
                path: valid.clone(),
            },
            512,
            Some(128),
        )
        .unwrap();
        assert!(first.starts_with(JPEG_SIGNATURE));
        let second = load_preview_with_cache(
            &base,
            Some(&cache),
            None,
            PreviewSource::LocalFile {
                path: valid.clone(),
            },
            512,
            Some(128),
        )
        .unwrap();
        assert_eq!(first, second);

        // Removing the local file immediately fails with clipboard_file_missing.
        std::fs::remove_file(&valid).unwrap();
        assert_eq!(
            load_preview_with_cache(
                &base,
                Some(&cache),
                None,
                PreviewSource::LocalFile { path: valid },
                512,
                Some(128),
            )
            .unwrap_err(),
            "clipboard_file_missing"
        );

        // A compressed pixel bomb (8193x8193 > 64M pixels) is rejected before decoding.
        let bomb = base.join("bomb.png");
        std::fs::write(
            &bomb,
            include_bytes!("../../tests/fixtures/clipboard-oversized.png"),
        )
        .unwrap();
        assert_eq!(
            load_preview_with_cache(
                &base,
                Some(&cache),
                None,
                PreviewSource::LocalFile { path: bomb },
                512,
                Some(128),
            )
            .unwrap_err(),
            "clipboard_image_limit"
        );

        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn app_cache_bytes_counts_all_buckets_skips_symlinks_and_clear_reclaims_bytes() {
        let root = std::env::temp_dir().join(format!(
            "nami-app-cache-bytes-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let thumbs = root.join("clipboard-thumbs");
        let drags = root.join("drag-exports");
        let lp = root.join("link-previews");
        for dir in [
            &thumbs,
            &drags,
            &lp.join("meta"),
            &lp.join("favicons"),
            &lp.join("images"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(thumbs.join("img_1.png"), vec![1u8; 100]).unwrap();
        std::fs::write(drags.join("clip.png"), vec![2u8; 200]).unwrap();
        std::fs::write(lp.join("meta").join("m.json"), vec![3u8; 50]).unwrap();
        std::fs::write(lp.join("favicons").join("f.png"), vec![4u8; 75]).unwrap();
        std::fs::write(lp.join("images").join("i.img"), vec![5u8; 300]).unwrap();
        std::fs::create_dir_all(thumbs.join("nested-dir")).unwrap();

        #[cfg(unix)]
        {
            let outside = root.join("outside.bin");
            std::fs::write(&outside, vec![9u8; 999]).unwrap();
            std::os::unix::fs::symlink(&outside, thumbs.join("link.png")).unwrap();
        }

        assert_eq!(app_cache_bytes_in(&root), 100 + 200 + 50 + 75 + 300);

        let cleared_thumbs = clear_dir_regular_files(&thumbs);
        let cleared_drags = clear_dir_regular_files(&drags);
        assert_eq!(cleared_thumbs, 100);
        assert_eq!(cleared_drags, 200);
        assert_eq!(app_cache_bytes_in(&root), 50 + 75 + 300);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_versioned_media_route_and_serves_local_svg_and_portable_rasters_safely() {
        let versioned: tauri::http::Uri =
            "nami-media://localhost/image/rec-42?w=512&h=64&v=1733221100000"
                .parse()
                .unwrap();
        assert_eq!(
            parse_media_route(&versioned),
            Ok(MediaRoute::Image {
                record_id: "rec-42".into(),
                max_pixels: 512,
                max_height: Some(64),
                fit: ImagePreviewFit::Contain,
                detail_only: false,
            })
        );
        let bad_version: tauri::http::Uri =
            "nami-media://localhost/image/rec-42?w=512&v=notanumber"
                .parse()
                .unwrap();
        assert_eq!(parse_media_route(&bad_version), Err(400));

        let base =
            std::env::temp_dir().join(format!("nami-svg-media-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&base).unwrap();

        // Valid SVG returns image/svg+xml + is_svg=true (gets sandbox CSP header in response).
        let svg_path = base.join("icon.svg");
        let svg_bytes =
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="24"/></svg>"#;
        std::fs::write(&svg_path, svg_bytes).unwrap();
        let payload = load_preview_payload_with_cache(
            &base,
            None,
            None,
            PreviewSource::LocalFile { path: svg_path },
            512,
            None,
            ImagePreviewFit::Contain,
        )
        .unwrap();
        assert_eq!(payload.mime, "image/svg+xml; charset=utf-8");
        assert!(payload.is_svg);
        assert_eq!(payload.bytes, svg_bytes);
        let response = preview_payload_response(payload, "private, max-age=15");
        assert_eq!(
            response.headers().get("content-security-policy").unwrap(),
            SVG_PREVIEW_CSP
        );

        // Non-SVG content masquerading with .svg extension is rejected.
        let fake_svg = base.join("fake.svg");
        std::fs::write(&fake_svg, b"<html><script>alert(1)</script></html>").unwrap();
        assert_eq!(
            load_preview_payload_with_cache(
                &base,
                None,
                None,
                PreviewSource::LocalFile { path: fake_svg },
                512,
                None,
                ImagePreviewFit::Contain,
            )
            .unwrap_err(),
            "clipboard_image_invalid"
        );

        // Local opaque JPEG emits compact JPEG thumbnail on macOS and verified JPEG passthrough on portable-ui.
        let jpg_path = base.join("sample.jpg");
        std::fs::write(
            &jpg_path,
            include_bytes!("../../tests/fixtures/clipboard-wide.jpg"),
        )
        .unwrap();
        let jpg_payload = load_preview_payload_with_cache(
            &base,
            None,
            None,
            PreviewSource::LocalFile {
                path: jpg_path.clone(),
            },
            512,
            None,
            ImagePreviewFit::Contain,
        )
        .unwrap();
        assert!(!jpg_payload.is_svg);
        assert_eq!(jpg_payload.mime, "image/jpeg");
        assert!(jpg_payload.bytes.starts_with(JPEG_SIGNATURE));

        // Square 44x44 cover icon mode uses isolated sq44_trim disk cache key and emits compact square JPEG on macOS.
        #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
        let jpg_path_for_cache_test = jpg_path.clone();
        let cache = base.join("thumbs");
        let sq_payload = load_preview_payload_with_cache(
            &base,
            Some(&cache),
            None,
            PreviewSource::LocalFile { path: jpg_path },
            44,
            Some(44),
            ImagePreviewFit::Cover {
                trim_transparent: true,
            },
        )
        .unwrap();
        assert!(!sq_payload.is_svg);
        assert_eq!(sq_payload.mime, "image/jpeg");
        #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
        {
            assert_eq!(
                platform::image_dimensions(&sq_payload.bytes).unwrap(),
                (44, 44)
            );
            let sq_cached = load_preview_payload_with_cache(
                &base,
                Some(&cache),
                None,
                PreviewSource::LocalFile {
                    path: jpg_path_for_cache_test,
                },
                44,
                Some(44),
                ImagePreviewFit::Cover {
                    trim_transparent: true,
                },
            )
            .unwrap();
            assert_eq!(sq_cached.bytes, sq_payload.bytes);
            assert!(std::fs::read_dir(&cache)
                .unwrap()
                .flatten()
                .any(|entry| entry
                    .file_name()
                    .to_string_lossy()
                    .ends_with("_sq44_trim.jpg")));
        }

        // Transparent PNG preserves alpha by encoding as image/png and caches as .png.
        let alpha_png_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x72, 0xB6, 0x0D, 0x24, 0x00, 0x00, 0x00, 0x13, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0x80, 0x07, 0x18, 0x05, 0xA3, 0x60, 0x14, 0x00, 0x00,
            0x36, 0x0A, 0x02, 0x01, 0x4B, 0xA8, 0x48, 0xA6, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
            0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let alpha_path = base.join("alpha.png");
        std::fs::write(&alpha_path, alpha_png_bytes).unwrap();
        let alpha_payload = load_preview_payload_with_cache(
            &base,
            Some(&cache),
            None,
            PreviewSource::LocalFile {
                path: alpha_path.clone(),
            },
            512,
            Some(480),
            ImagePreviewFit::Contain,
        )
        .unwrap();
        assert!(!alpha_payload.is_svg);
        assert_eq!(alpha_payload.mime, "image/png");
        assert!(alpha_payload.bytes.starts_with(PNG_SIGNATURE));
        let alpha_cached = load_preview_payload_with_cache(
            &base,
            Some(&cache),
            None,
            PreviewSource::LocalFile { path: alpha_path },
            512,
            Some(480),
            ImagePreviewFit::Contain,
        )
        .unwrap();
        assert_eq!(alpha_cached.mime, "image/png");
        assert_eq!(alpha_cached.bytes, alpha_payload.bytes);

        // Detail stale-request shedding checks active detail visibility and current record ID.
        let mut windows = nami::model::WindowState::default();
        assert!(!is_detail_image_request_stale_for_state(&windows, "rec-1"));
        windows.clipboard_visible = true;
        windows.clipboard_detail_visible = true;
        windows.clipboard_detail_id = Some("rec-1".into());
        assert!(!is_detail_image_request_stale_for_state(&windows, "rec-1"));
        assert!(is_detail_image_request_stale_for_state(&windows, "rec-old"));
        windows.clipboard_detail_visible = false;
        assert!(is_detail_image_request_stale_for_state(&windows, "rec-1"));
        windows.clipboard_detail_visible = true;
        windows.clipboard_visible = false;
        assert!(is_detail_image_request_stale_for_state(&windows, "rec-1"));

        // PermissionDenied maps cleanly to clipboard_file_denied (HTTP 403) instead of missing (404).
        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "tcc denied");
        assert_eq!(
            nami::clipboard::map_local_file_io_error(&denied),
            "clipboard_file_denied"
        );
        let missing = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
        assert_eq!(
            nami::clipboard::map_local_file_io_error(&missing),
            "clipboard_file_missing"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let unreadable = base.join("unreadable.png");
            std::fs::write(&unreadable, b"png").unwrap();
            std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
            let enforced = matches!(
                std::fs::File::open(&unreadable),
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
            );
            let probe_res = probe_local_media_metadata(&unreadable);
            std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o644)).unwrap();
            if enforced {
                assert_eq!(probe_res.unwrap_err(), "clipboard_file_denied");
            }
        }

        std::fs::remove_dir_all(base).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    #[ignore = "explicit synthetic overview box jpeg vs unclamped png benchmark"]
    fn benchmark_file_overview_jpeg_vs_unclamped_png() {
        let base = std::env::temp_dir().join(format!(
            "nami-overview-bench-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&base).unwrap();

        let write_textured_bmp = |path: &Path, w: u32, h: u32| {
            let row_bytes = (w * 3) as usize;
            let pixel_bytes = row_bytes * h as usize;
            let file_size = 54 + pixel_bytes;
            let mut bmp = Vec::with_capacity(file_size);
            bmp.extend_from_slice(b"BM");
            bmp.extend_from_slice(&(file_size as u32).to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.extend_from_slice(&54u32.to_le_bytes());
            bmp.extend_from_slice(&40u32.to_le_bytes());
            bmp.extend_from_slice(&w.to_le_bytes());
            bmp.extend_from_slice(&h.to_le_bytes());
            bmp.extend_from_slice(&1u16.to_le_bytes());
            bmp.extend_from_slice(&24u16.to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
            bmp.extend_from_slice(&2835u32.to_le_bytes());
            bmp.extend_from_slice(&2835u32.to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            bmp.extend_from_slice(&0u32.to_le_bytes());
            let mut state = 0x9E37_79B9u32;
            for y in 0..h {
                for x in 0..w {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let noise = (state >> 24) as u8 & 0x1F;
                    let r = ((x * 255 / w) as u8).saturating_add(noise);
                    let g = ((y * 255 / h) as u8).saturating_add(noise >> 1);
                    let b = (((x ^ y) & 0xFF) as u8).saturating_add(noise >> 2);
                    bmp.extend_from_slice(&[b, g, r]);
                }
            }
            std::fs::write(path, bmp).unwrap();
        };

        let cases = [
            ("landscape_2560x1440", 2560u32, 1440u32),
            ("portrait_1200x3600", 1200u32, 3600u32),
        ];
        for (name, w, h) in cases {
            let path = base.join(format!("{name}.bmp"));
            write_textured_bmp(&path, w, h);

            let legacy_max = 1536u32;
            let new_max = fit_box_max_pixels(w, h, 1024, Some(480));

            // Warmup once
            let _ = platform::clipboard_image_preview_from_path(&path, legacy_max).unwrap();
            let _ = platform::clipboard_image_preview_encoded_from_path(&path, new_max).unwrap();

            let mut legacy_ms = Vec::new();
            let mut legacy_bytes = 0usize;
            for _ in 0..7 {
                let start = std::time::Instant::now();
                let bytes = platform::clipboard_image_preview_from_path(&path, legacy_max).unwrap();
                legacy_ms.push(start.elapsed().as_secs_f64() * 1000.0);
                legacy_bytes = bytes.len();
            }
            let mut new_ms = Vec::new();
            let mut new_bytes = 0usize;
            let mut new_mime = "";
            for _ in 0..7 {
                let start = std::time::Instant::now();
                let encoded =
                    platform::clipboard_image_preview_encoded_from_path(&path, new_max).unwrap();
                new_ms.push(start.elapsed().as_secs_f64() * 1000.0);
                new_bytes = encoded.bytes.len();
                new_mime = encoded.mime;
            }
            legacy_ms.sort_by(|a, b| a.total_cmp(b));
            new_ms.sort_by(|a, b| a.total_cmp(b));
            let legacy_dims = platform::image_dimensions(
                &platform::clipboard_image_preview_from_path(&path, legacy_max).unwrap(),
            )
            .unwrap();
            let new_dims = platform::image_dimensions(
                &platform::clipboard_image_preview_encoded_from_path(&path, new_max)
                    .unwrap()
                    .bytes,
            )
            .unwrap();
            println!(
                "BENCH {name}: legacy=({}x{}, {} B, p50 {:.2} ms) -> new=({}x{}, {} B, {}, p50 {:.2} ms)",
                legacy_dims.0,
                legacy_dims.1,
                legacy_bytes,
                legacy_ms[3],
                new_dims.0,
                new_dims.1,
                new_bytes,
                new_mime,
                new_ms[3]
            );
            assert!(new_bytes < legacy_bytes / 4);
        }

        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn non_image_media_semaphore_is_bounded_to_8() {
        let sem = non_image_media_semaphore();
        let mut permits = Vec::new();
        for _ in 0..8 {
            permits.push(sem.try_acquire().expect("should acquire up to 8 permits"));
        }
        assert!(
            sem.try_acquire().is_err(),
            "9th concurrent non-image media IO should wait for a permit"
        );
        drop(permits);
        assert!(sem.try_acquire().is_ok());
    }

    #[test]
    fn translation_screenshot_route_validates_id_and_restricts_webview_access() {
        let valid_uri: tauri::http::Uri =
            "nami-media://localhost/translation-screenshot/550e8400-e29b-41d4-a716-446655440000"
                .parse()
                .unwrap();
        let route = parse_media_route(&valid_uri).expect("valid screenshot route");
        assert_eq!(
            route,
            MediaRoute::TranslationScreenshot {
                id: "550e8400-e29b-41d4-a716-446655440000".into(),
            }
        );
        assert!(authorize_media_request("translation", &route));
        assert!(!authorize_media_request("clipboard", &route));
        assert!(!authorize_media_request("clipboard-detail", &route));
        assert!(!authorize_media_request("settings", &route));

        for invalid in [
            "nami-media://localhost/translation-screenshot/",
            "nami-media://localhost/translation-screenshot/bad/slash",
            "nami-media://localhost/translation-screenshot/..",
            "nami-media://localhost/translation-screenshot/bad%20space",
        ] {
            let uri: tauri::http::Uri = invalid.parse().unwrap();
            assert_eq!(parse_media_route(&uri), Err(400), "should reject {invalid}");
        }
    }

    #[test]
    fn stored_image_preview_rejects_images_exceeding_64mp_limit() {
        let root = std::env::temp_dir().join(format!(
            "nami-stored-64mp-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let cache = root.join("thumbs");
        std::fs::create_dir_all(&root).unwrap();

        let (relative, _) = nami::clipboard::store_image_with_status(
            &root,
            include_bytes!("../../tests/fixtures/clipboard-oversized.png"),
            "png",
        )
        .unwrap();

        let err = load_preview_payload_with_cache(
            &root,
            Some(&cache),
            None,
            PreviewSource::StoredImage { relative },
            512,
            Some(128),
            ImagePreviewFit::Contain,
        )
        .unwrap_err();
        assert_eq!(err, "clipboard_image_limit");

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalidate_preview_source_preserves_other_entries() {
        let key_a = format!("test-invalidate-a-{}", uuid::Uuid::new_v4());
        let key_b = format!("test-invalidate-b-{}", uuid::Uuid::new_v4());
        {
            let mut cache = nami::lock_or_recover(preview_source_cache());
            cache.insert(
                key_a.clone(),
                PreviewSource::StoredImage {
                    relative: "a.png".into(),
                },
                0,
                None,
            );
            cache.insert(
                key_b.clone(),
                PreviewSource::StoredImage {
                    relative: "b.png".into(),
                },
                0,
                None,
            );
        }

        invalidate_preview_source(&key_a);

        let mut cache = nami::lock_or_recover(preview_source_cache());
        assert!(cache.get(&key_a).is_none());
        assert!(matches!(
            cache.get(&key_b),
            Some(PreviewSource::StoredImage { relative }) if relative == "b.png"
        ));
        cache.remove(&key_b);
    }

    #[test]
    fn file_icon_routes_validate_and_authorize_correctly() {
        let hash = "a".repeat(64);
        assert_eq!(
            parse_media_route(&"nami-media://localhost/file-icon/dir".parse().unwrap()),
            Ok(MediaRoute::FileIcon(FileIconRoute::Dir))
        );
        assert_eq!(
            parse_media_route(&"nami-media://localhost/file-icon/data".parse().unwrap()),
            Ok(MediaRoute::FileIcon(FileIconRoute::Ext(String::new())))
        );
        assert_eq!(
            parse_media_route(&"nami-media://localhost/file-icon/ext/pdf".parse().unwrap()),
            Ok(MediaRoute::FileIcon(FileIconRoute::Ext("pdf".into())))
        );
        assert_eq!(
            parse_media_route(
                &format!("nami-media://localhost/file-icon/item/{hash}")
                    .parse()
                    .unwrap()
            ),
            Ok(MediaRoute::FileIcon(FileIconRoute::Item(hash)))
        );
        for bad in [
            "nami-media://localhost/file-icon/",
            "nami-media://localhost/file-icon/ext/",
            "nami-media://localhost/file-icon/ext/PDF",
            "nami-media://localhost/file-icon/ext/..",
            "nami-media://localhost/file-icon/item/not-a-hash",
            "nami-media://localhost/file-icon/other",
        ] {
            assert_eq!(
                parse_media_route(&bad.parse().unwrap()),
                Err(400),
                "must reject {bad}"
            );
        }
        let route = MediaRoute::FileIcon(FileIconRoute::Ext("pdf".into()));
        assert!(authorize_media_request("clipboard", &route));
        assert!(authorize_media_request("clipboard-detail", &route));
        assert!(!authorize_media_request("settings", &route));
        assert!(!authorize_media_request("translation", &route));
    }

    #[test]
    fn source_app_meta_cache_rewrites_and_clears_with_source_icon_cache() {
        let id = 987_654;
        let stored = serde_json::json!({
            "bundleId": "com.example.Test",
            "name": "Test App",
            "iconDataUrl": "data:image/png;base64,iVBORw0KGgo="
        });
        let cached = cache_rewritten_source_app_meta(id, stored);
        assert_eq!(
            cached["iconDataUrl"].as_str(),
            Some(media_url(&format!("/icon/{id}")).as_str())
        );
        assert_eq!(lookup_cached_source_app_meta(id), Some(cached));

        clear_source_icon_cache();
        assert_eq!(lookup_cached_source_app_meta(id), None);
    }

    #[test]
    fn remove_file_thumbs_for_paths_only_deletes_matching_file_hashes() {
        let root =
            std::env::temp_dir().join(format!("nami-file-thumb-scope-{}", uuid::Uuid::new_v4()));
        let thumbs = root.join("thumbs");
        std::fs::create_dir_all(&thumbs).unwrap();
        let target = root.join("a.png");
        let survivor = root.join("b.png");
        std::fs::write(&target, b"target-bytes").unwrap();
        std::fs::write(&survivor, b"survivor-bytes").unwrap();

        let target_meta = std::fs::metadata(&target).unwrap();
        let survivor_meta = std::fs::metadata(&survivor).unwrap();
        let target_thumb = thumbs.join(file_image_cache_key(
            &target,
            &target_meta,
            256,
            None,
            ImagePreviewFit::Contain,
        ));
        let survivor_thumb = thumbs.join(file_image_cache_key(
            &survivor,
            &survivor_meta,
            256,
            None,
            ImagePreviewFit::Contain,
        ));
        std::fs::write(&target_thumb, b"t").unwrap();
        std::fs::write(&survivor_thumb, b"s").unwrap();

        remove_file_thumbs_for_paths_in(&thumbs, &[target]);
        assert!(!target_thumb.exists());
        assert!(survivor_thumb.exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
