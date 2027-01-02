use super::{
    http::{
        canonical_favicon_host, is_valid_hex_hash, normalize_link_url, strip_tracking_query_params,
    },
    FAVICON_CACHE_SUFFIX, LINK_PREVIEW_FRESH_TTL_SECS, MAX_FAVICON_CACHE_BYTES,
    MAX_FAVICON_CACHE_FILES, MAX_IMAGE_CACHE_BYTES, MAX_IMAGE_CACHE_FILES, MAX_META_CACHE_BYTES,
    MAX_META_CACHE_FILES, MAX_PER_LINK_CACHE_PURGE, MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES,
    META_CACHE_VERSION, ORPHAN_IMAGE_MIN_AGE, PRUNE_WRITE_INTERVAL,
};
#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
use super::{FAVICON_TARGET_PIXELS, MAX_PORTABLE_IMAGE_BYTES};
use crate::{media, platform::LinkPreviewImageKind};
use nami::sieve_cache::SieveCache;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};

static CACHE_WRITE_COUNT: AtomicUsize = AtomicUsize::new(0);
static SCHEDULED_PRUNE_COUNT: AtomicUsize = AtomicUsize::new(0);
pub(super) static LINK_PREVIEW_CACHE_DIRTY: AtomicBool = AtomicBool::new(false);
static LINK_PREVIEW_PRUNE_RUNNING: AtomicBool = AtomicBool::new(false);
static LEGACY_FAVICON_PRUNED: AtomicBool = AtomicBool::new(false);
const MAX_META_FILE_BYTES: usize = 64 * 1024;
const ORPHAN_SCAN_PRUNE_INTERVAL: usize = 8;

const MAX_META_MEMORY_CACHE_ENTRIES: usize = 64;
const MAX_META_MEMORY_CACHE_BYTES: usize = 256 * 1024;
const MAX_FAVICON_MEMORY_CACHE_ENTRIES: usize = 128;
const MAX_FAVICON_MEMORY_CACHE_BYTES: usize = 512 * 1024;
const MEMORY_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const META_MEMORY_ENTRY_OVERHEAD: usize = 192;
const META_DISK_MAX_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const FAVICON_DISK_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

struct GenerationalSieveCache<K, V> {
    inner: Mutex<SieveCache<K, V>>,
    max_bytes: usize,
    generation: AtomicU64,
}

impl<K, V> GenerationalSieveCache<K, V>
where
    K: Eq,
{
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(SieveCache::new(max_entries, Some(max_bytes))),
            max_bytes,
            generation: AtomicU64::new(0),
        }
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn get_cloned<Q>(&self, key: &Q) -> Option<V>
    where
        K: std::borrow::Borrow<Q>,
        Q: Eq + ?Sized,
        V: Clone,
    {
        nami::lock_or_recover(&self.inner).get_cloned(key)
    }

    fn insert_if_gen(
        &self,
        key: K,
        bytes: usize,
        expected_gen: u64,
        build: impl FnOnce() -> V,
    ) -> bool {
        if bytes > self.max_bytes {
            return false;
        }
        with_global_cache_state_guard(|| {
            let mut cache = nami::lock_or_recover(&self.inner);
            if self.generation.load(Ordering::Acquire) != expected_gen {
                return false;
            }
            cache.insert(key, build(), bytes, Some(MEMORY_CACHE_TTL))
        })
    }

    fn prune_expired(&self) -> usize {
        with_global_cache_state_guard(|| nami::lock_or_recover(&self.inner).prune_expired())
    }

    fn remove<Q>(&self, key: &Q) -> u64
    where
        K: std::borrow::Borrow<Q>,
        Q: Eq + ?Sized,
    {
        with_global_cache_state_guard(|| {
            let mut cache = nami::lock_or_recover(&self.inner);
            let next = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
            cache.remove(key);
            next
        })
    }

    fn retain(&self, keep: impl FnMut(&K, &V) -> bool) {
        with_global_cache_state_guard(|| {
            let mut cache = nami::lock_or_recover(&self.inner);
            self.generation.fetch_add(1, Ordering::AcqRel);
            cache.retain(keep);
        });
    }

    fn clear(&self) {
        with_global_cache_state_guard(|| {
            let mut cache = nami::lock_or_recover(&self.inner);
            self.generation.fetch_add(1, Ordering::AcqRel);
            cache.clear();
        });
    }
}

type CachedFaviconBytes = (Vec<u8>, &'static str);

static META_MEMORY_CACHE: OnceLock<GenerationalSieveCache<PathBuf, CachedMeta>> = OnceLock::new();
static FAVICON_MEMORY_CACHE: OnceLock<GenerationalSieveCache<PathBuf, CachedFaviconBytes>> =
    OnceLock::new();

fn meta_memory_cache() -> &'static GenerationalSieveCache<PathBuf, CachedMeta> {
    META_MEMORY_CACHE.get_or_init(|| {
        GenerationalSieveCache::new(MAX_META_MEMORY_CACHE_ENTRIES, MAX_META_MEMORY_CACHE_BYTES)
    })
}

fn favicon_memory_cache() -> &'static GenerationalSieveCache<PathBuf, CachedFaviconBytes> {
    FAVICON_MEMORY_CACHE.get_or_init(|| {
        GenerationalSieveCache::new(
            MAX_FAVICON_MEMORY_CACHE_ENTRIES,
            MAX_FAVICON_MEMORY_CACHE_BYTES,
        )
    })
}

fn estimate_cached_meta_bytes(path: &Path, meta: &CachedMeta) -> usize {
    let candidates_bytes: usize = meta
        .pending_image_candidates
        .iter()
        .map(|candidate| 24 + candidate.url.len())
        .sum();
    let validator_bytes = meta
        .validator
        .as_ref()
        .map_or(0, |validator| match validator {
            super::http::PageValidator::Etag(value)
            | super::http::PageValidator::Modified(value) => 24 + value.len(),
        });
    META_MEMORY_ENTRY_OVERHEAD
        + path.as_os_str().len()
        + meta.title.as_deref().map_or(0, str::len)
        + meta.final_url.as_deref().map_or(0, str::len)
        + meta.image_hash.as_deref().map_or(0, str::len)
        + meta.resolved_url.as_deref().map_or(0, str::len)
        + candidates_bytes
        + validator_bytes
}

fn estimate_favicon_bytes(path: &Path, bytes: &[u8]) -> usize {
    bytes
        .len()
        .saturating_add(path.as_os_str().len())
        .saturating_add(64)
}

pub(super) fn clear_memory_caches() {
    meta_memory_cache().clear();
    favicon_memory_cache().clear();
}

pub(super) fn prune_expired_memory_caches() -> usize {
    meta_memory_cache().prune_expired() + favicon_memory_cache().prune_expired()
}

pub(super) fn clear_memory_caches_under(root: &Path) {
    meta_memory_cache().retain(|key, _| !key.starts_with(root));
    favicon_memory_cache().retain(|key, _| !key.starts_with(root));
}

#[cfg(test)]
static TEST_GLOBAL_CACHE_STATE_LOCK: std::sync::RwLock<()> = std::sync::RwLock::new(());
#[cfg(test)]
std::thread_local! {
    static TEST_HOLDS_GLOBAL_CACHE_STATE_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) struct TestGlobalCacheStateWriteGuard {
    _guard: std::sync::RwLockWriteGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for TestGlobalCacheStateWriteGuard {
    fn drop(&mut self) {
        TEST_HOLDS_GLOBAL_CACHE_STATE_WRITE.with(|flag| flag.set(false));
    }
}

#[cfg(test)]
pub(super) fn lock_global_cache_state_exclusive() -> TestGlobalCacheStateWriteGuard {
    let guard = TEST_GLOBAL_CACHE_STATE_LOCK
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TEST_HOLDS_GLOBAL_CACHE_STATE_WRITE.with(|flag| flag.set(true));
    TestGlobalCacheStateWriteGuard { _guard: guard }
}

#[cfg(test)]
pub(super) fn with_global_cache_state_shared<R>(f: impl FnOnce() -> R) -> R {
    if TEST_HOLDS_GLOBAL_CACHE_STATE_WRITE.with(|flag| flag.get()) {
        return f();
    }
    let _guard = TEST_GLOBAL_CACHE_STATE_LOCK
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f()
}

#[inline]
fn with_global_cache_state_guard<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(test)]
    {
        with_global_cache_state_shared(f)
    }
    #[cfg(not(test))]
    {
        f()
    }
}

pub(super) fn mark_cache_dirty() {
    with_global_cache_state_guard(|| {
        LINK_PREVIEW_CACHE_DIRTY.store(true, Ordering::Release);
    });
}

pub(crate) fn take_cache_dirty() -> bool {
    LINK_PREVIEW_CACHE_DIRTY.swap(false, Ordering::AcqRel)
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CoverImageCandidate {
    pub(super) url: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) icon_fallback: bool,
}

impl CoverImageCandidate {
    pub(super) fn primary(url: String) -> Self {
        Self {
            url,
            icon_fallback: false,
        }
    }

    pub(super) fn fallback(url: String) -> Self {
        Self {
            url,
            icon_fallback: true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CachedMeta {
    #[serde(default)]
    pub(super) version: u8,
    pub(super) title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) validator: Option<super::http::PageValidator>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) defer_cover: bool,
    #[serde(default)]
    pub(super) final_url: Option<String>,
    #[serde(default)]
    pub(super) image_hash: Option<String>,
    #[serde(default)]
    pub(super) has_image: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) resolved_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) pending_image_candidates: Vec<CoverImageCandidate>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub(super) image_retry_after_secs: u64,
    pub(super) failed: bool,
    #[serde(default)]
    pub(super) negative_ttl_secs: u64,
    pub(super) fetched_at_secs: u64,
}

#[derive(Clone, Debug)]
pub(super) struct NormalizedImageBytes {
    pub(super) bytes: Vec<u8>,
    pub(super) source_max_dim: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn cache_root(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_cache_dir()
        .ok()
        .map(|root| root.join("link-previews"))
}

#[cfg(unix)]
pub(super) fn ensure_private_dir_with(
    directory: &Path,
    set_mode: impl FnOnce(&Path, std::fs::Permissions) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(directory)?;
    set_mode(directory, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

pub(super) fn ensure_private_dir(directory: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        ensure_private_dir_with(directory, |path, perms| {
            std::fs::set_permissions(path, perms)
        })
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(directory)?;
        Ok(())
    }
}

pub(super) fn sha256_hex(prefix: &[u8], value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(value.as_bytes());
    format!("{:x}", hasher.finalize())
}

pub(super) fn meta_url_hash(url: &Url) -> String {
    sha256_hex(b"link-meta\0", url.as_str())
}

pub(super) fn cover_image_hash(image_url: &str) -> String {
    sha256_hex(b"link-image\0", image_url)
}

pub(super) fn cover_candidate_hash(candidate: &CoverImageCandidate) -> String {
    if candidate.icon_fallback {
        sha256_hex(b"link-icon-cover\0", &candidate.url)
    } else {
        cover_image_hash(&candidate.url)
    }
}

fn favicon_hash_for_canonical(canonical: &str) -> String {
    sha256_hex(b"favicon\0", canonical)
}

pub(crate) fn favicon_hash(host: &str) -> Option<String> {
    let canonical = canonical_favicon_host(host)?;
    Some(favicon_hash_for_canonical(&canonical))
}

pub(crate) fn detect_raster_mime(bytes: &[u8]) -> Option<&'static str> {
    match nami::clipboard::detect_web_raster_mime(bytes) {
        Some(mime @ ("image/png" | "image/jpeg" | "image/gif" | "image/webp")) => Some(mime),
        _ if bytes.len() >= 4
            && (bytes[0..4] == [0x00, 0x00, 0x01, 0x00]
                || bytes[0..4] == [0x00, 0x00, 0x02, 0x00]) =>
        {
            Some("image/x-icon")
        }
        _ => None,
    }
}

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
fn detect_raster_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.len() >= 24 {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }
    if (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) && bytes.len() >= 10 {
        let w = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        let h = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
        return (w > 0 && h > 0).then_some((w, h));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        if bytes.len() >= 30 && &bytes[12..16] == b"VP8X" {
            let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            return (w > 0 && h > 0).then_some((w, h));
        }
        if bytes.len() >= 25 && &bytes[12..16] == b"VP8L" {
            let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
            let w = (bits & 0x3fff) + 1;
            let h = ((bits >> 14) & 0x3fff) + 1;
            return Some((w, h));
        }
        if bytes.len() >= 30 && &bytes[12..16] == b"VP8 " {
            let w = u32::from(u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3fff);
            let h = u32::from(u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3fff);
            return (w > 0 && h > 0).then_some((w, h));
        }
    }
    if bytes.len() >= 4 && bytes[0] == 0xff && bytes[1] == 0xd8 {
        let mut i = 2;
        while i + 4 < bytes.len() {
            while i < bytes.len() && bytes[i] != 0xff {
                i += 1;
            }
            while i < bytes.len() && bytes[i] == 0xff {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0xd9 || marker == 0xda {
                break;
            }
            if (0xd0..=0xd8).contains(&marker) || marker == 0x01 {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = usize::from(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            if matches!(
                marker,
                0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
            ) && seg_len >= 7
            {
                let h = u32::from(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]));
                let w = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
                return (w > 0 && h > 0).then_some((w, h));
            }
            i += seg_len;
        }
    }
    None
}

pub(super) fn normalize_downloaded_image(
    bytes: Vec<u8>,
    max_w: u32,
    max_h: Option<u32>,
    kind: LinkPreviewImageKind,
) -> Option<NormalizedImageBytes> {
    if bytes.is_empty() {
        return None;
    }
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    {
        let normalized =
            crate::platform::normalize_link_preview_image(&bytes, max_w, max_h, kind).ok()?;
        Some(NormalizedImageBytes {
            bytes: normalized.bytes,
            source_max_dim: normalized.source_max_dim,
            width: normalized.width,
            height: normalized.height,
        })
    }
    #[cfg(any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ))]
    {
        let _ = (max_w, max_h);
        if bytes.len() > MAX_PORTABLE_IMAGE_BYTES {
            return None;
        }
        let mime = detect_raster_mime(&bytes)?;
        let (width, height) = match detect_raster_dimensions(&bytes) {
            Some(size) => size,
            None if mime == "image/x-icon" && matches!(kind, LinkPreviewImageKind::Favicon) => {
                (FAVICON_TARGET_PIXELS, FAVICON_TARGET_PIXELS)
            }
            None => return None,
        };
        if u64::from(width) * u64::from(height) > 64 * 1024 * 1024
            || (matches!(kind, LinkPreviewImageKind::Cover)
                && (width < 32
                    || height < 32
                    || width.max(height) > width.min(height).saturating_mul(12)))
        {
            return None;
        }
        Some(NormalizedImageBytes {
            bytes,
            source_max_dim: width.max(height),
            width,
            height,
        })
    }
}

fn write_atomic_file_with_gen(
    directory: &Path,
    filename: &str,
    bytes: &[u8],
) -> std::io::Result<Option<u64>> {
    ensure_private_dir(directory)?;
    let target = directory.join(filename);
    let temp = directory.join(format!(".{filename}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let result =
        std::fs::write(&temp, bytes).and_then(|()| nami::replace_file_atomic(&temp, &target));
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    let next_gen = if filename.ends_with(".json") {
        Some(meta_memory_cache().remove(&target))
    } else if filename.ends_with(FAVICON_CACHE_SUFFIX) {
        Some(favicon_memory_cache().remove(&target))
    } else {
        None
    };
    Ok(next_gen)
}

#[cfg(test)]
pub(super) fn write_atomic_file(
    directory: &Path,
    filename: &str,
    bytes: &[u8],
) -> std::io::Result<()> {
    write_atomic_file_with_gen(directory, filename, bytes).map(|_| ())
}

pub(super) fn maybe_schedule_throttled_prune(root: &Path) {
    struct PruneGuard;
    impl Drop for PruneGuard {
        fn drop(&mut self) {
            LINK_PREVIEW_PRUNE_RUNNING.store(false, Ordering::Release);
        }
    }

    let count = CACHE_WRITE_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if count.is_multiple_of(PRUNE_WRITE_INTERVAL)
        && LINK_PREVIEW_PRUNE_RUNNING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    {
        let count = SCHEDULED_PRUNE_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
        let force_orphan_scan = count.is_multiple_of(ORPHAN_SCAN_PRUNE_INTERVAL);
        let root_buf = root.to_path_buf();
        tauri::async_runtime::spawn_blocking(move || {
            let _guard = PruneGuard;
            let _ = prune_caches_in_with_ages(
                &root_buf,
                ORPHAN_IMAGE_MIN_AGE,
                ORPHAN_IMAGE_MIN_AGE,
                force_orphan_scan,
            );
        });
    }
}

pub(super) fn read_cached_meta(root: &Path, url_hash: &str) -> Option<CachedMeta> {
    let path = root.join("meta").join(format!("{url_hash}.json"));
    let cache = meta_memory_cache();
    if let Some(cached) = cache.get_cloned(&path) {
        return Some(cached);
    }
    let generation = cache.generation();
    let parsed = read_meta_file(&path).ok().flatten()?;
    let bytes = estimate_cached_meta_bytes(&path, &parsed);
    cache.insert_if_gen(path, bytes, generation, || parsed.clone());
    Some(parsed)
}

fn read_meta_file(path: &Path) -> std::io::Result<Option<CachedMeta>> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_META_FILE_BYTES as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
    std::fs::File::open(path)?
        .take(MAX_META_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_META_FILE_BYTES {
        return Ok(None);
    }
    Ok(serde_json::from_slice(&bytes).ok())
}

pub(super) fn write_cached_meta(root: &Path, url_hash: &str, meta: &CachedMeta) {
    if let Ok(bytes) = serde_json::to_vec(meta) {
        let meta_dir = root.join("meta");
        let filename = format!("{url_hash}.json");
        if bytes.len() <= MAX_META_FILE_BYTES {
            if let Ok(next_gen) = write_atomic_file_with_gen(&meta_dir, &filename, &bytes) {
                if let Some(generation) = next_gen {
                    let target = meta_dir.join(&filename);
                    let est = estimate_cached_meta_bytes(&target, meta);
                    meta_memory_cache().insert_if_gen(target, est, generation, || meta.clone());
                }
                mark_cache_dirty();
                crate::clipboard_preferences::mark_storage_disk_changed();
                maybe_schedule_throttled_prune(root);
            }
        }
    }
}

pub(super) async fn save_cached_meta(
    root: &Path,
    url_hash: &str,
    meta: &CachedMeta,
    ticket: &super::CacheTicket,
) {
    let ticket = ticket.clone();
    let root = root.to_path_buf();
    let url_hash = url_hash.to_string();
    // Signed CDN links are usable in-flight, but must not become plaintext resume tokens.
    if meta.pending_image_candidates.iter().any(|candidate| {
        candidate.url.contains('?')
            && Url::parse(&candidate.url)
                .is_ok_and(|url| super::http::has_sensitive_query_params(&url))
    }) {
        return;
    }
    let meta = meta.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if let Some(_guard) = ticket.commit() {
            write_cached_meta(&root, &url_hash, &meta);
        };
    })
    .await;
}

pub(super) async fn write_cached_asset(
    root: &Path,
    subdir: &str,
    filename: String,
    bytes: Vec<u8>,
    ticket: &super::CacheTicket,
) -> bool {
    let ticket = ticket.clone();
    let is_favicon = subdir == "favicons" && filename.ends_with(FAVICON_CACHE_SUFFIX);
    let dir = root.join(subdir);
    let root_for_prune = root.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(_guard) = ticket.commit() else {
            return false;
        };
        let Ok(next_gen) = write_atomic_file_with_gen(&dir, &filename, &bytes) else {
            return false;
        };
        if is_favicon {
            if let (Some(generation), Some(mime)) = (next_gen, detect_raster_mime(&bytes)) {
                let target = dir.join(&filename);
                let est = estimate_favicon_bytes(&target, &bytes);
                favicon_memory_cache().insert_if_gen(target, est, generation, || (bytes, mime));
            }
        }
        mark_cache_dirty();
        crate::clipboard_preferences::mark_storage_disk_changed();
        maybe_schedule_throttled_prune(&root_for_prune);
        true
    })
    .await
    .unwrap_or(false)
}

pub(super) fn read_fresh_target_cache(
    root: &Path,
    target_hash: &str,
    now: u64,
) -> Option<CachedMeta> {
    let cached = read_cached_meta(root, target_hash)?;
    if cached.failed
        || cached.version != META_CACHE_VERSION
        || cached
            .image_hash
            .as_deref()
            .is_some_and(|hash| !is_valid_hex_hash(hash))
        || cached.resolved_url.is_some()
        || !cached.pending_image_candidates.is_empty()
    {
        return None;
    }
    if !super::is_detail_meta_fresh(cached.fetched_at_secs, now) {
        return None;
    }
    Some(cached)
}

pub(super) fn favicon_cache_filename(hash: &str) -> String {
    format!("{hash}{FAVICON_CACHE_SUFFIX}")
}

fn favicon_cache_path(root: &Path, raw_host: &str) -> Option<PathBuf> {
    let canonical = canonical_favicon_host(raw_host)?;
    let hash = favicon_hash_for_canonical(&canonical);
    Some(root.join("favicons").join(favicon_cache_filename(&hash)))
}

pub(crate) fn lookup_cached_favicon_memory(
    app: &AppHandle,
    raw_host: &str,
) -> Option<(Vec<u8>, &'static str)> {
    let root = cache_root(app)?;
    let path = favicon_cache_path(&root, raw_host)?;
    favicon_memory_cache().get_cloned(&path)
}

pub(super) fn read_cached_favicon_in(
    root: &Path,
    raw_host: &str,
) -> Option<(Vec<u8>, &'static str)> {
    let path = favicon_cache_path(root, raw_host)?;
    let cache = favicon_memory_cache();
    if let Some(hit) = cache.get_cloned(&path) {
        return Some(hit);
    }
    let generation = cache.generation();
    let (bytes, mime) = read_cached_image_file(&path)?;
    let est = estimate_favicon_bytes(&path, &bytes);
    cache.insert_if_gen(path, est, generation, || (bytes.clone(), mime));
    Some((bytes, mime))
}

pub(crate) fn read_cached_favicon(
    app: &AppHandle,
    raw_host: &str,
) -> Option<(Vec<u8>, &'static str)> {
    let root = cache_root(app)?;
    read_cached_favicon_in(&root, raw_host)
}

pub(crate) fn read_cached_preview_image(
    app: &AppHandle,
    image_hash: &str,
) -> Option<(Vec<u8>, &'static str)> {
    if !is_valid_hex_hash(image_hash) {
        return None;
    }
    let root = cache_root(app)?;
    read_cached_image_file(&root.join("images").join(format!("{image_hash}.img")))
        .or_else(|| read_cached_image_file(&root.join("images").join(format!("{image_hash}.png"))))
}

fn read_cached_image_file(path: &Path) -> Option<(Vec<u8>, &'static str)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES as u64 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mime = detect_raster_mime(&bytes)?;
    Some((bytes, mime))
}

fn is_non_empty_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FaviconCacheState {
    Missing,
    Fresh(u64),
    Stale,
}

pub(super) fn favicon_cache_state(root: &Path, host: &str, max_age_secs: u64) -> FaviconCacheState {
    let Some(hash) = favicon_hash(host) else {
        return FaviconCacheState::Missing;
    };
    let path = root.join("favicons").join(favicon_cache_filename(&hash));
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return FaviconCacheState::Missing;
    };
    if !meta.is_file() || meta.len() == 0 {
        return FaviconCacheState::Missing;
    }
    match meta
        .modified()
        .ok()
        .and_then(|modified| modified.elapsed().ok())
    {
        Some(age) if age.as_secs() < max_age_secs => {
            FaviconCacheState::Fresh(max_age_secs - age.as_secs())
        }
        _ => FaviconCacheState::Stale,
    }
}

pub(super) fn read_favicon_bytes_in(root: &Path, host: &str) -> Option<Vec<u8>> {
    let hash = favicon_hash(host)?;
    let path = root.join("favicons").join(favicon_cache_filename(&hash));
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES as u64 {
        return None;
    }
    std::fs::read(path).ok()
}

pub(super) fn touch_file_mtime(path: &Path) {
    crate::media::touch_file_mtime(path);
}

pub(super) fn touch_file_mtime_if_stale(path: &Path, min_age: Duration) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_file() {
        return;
    }
    let stale = meta
        .modified()
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age >= min_age);
    if stale {
        touch_file_mtime(path);
    }
}

pub(super) fn touch_favicon_mtime_in(root: &Path, host: &str) {
    if let Some(hash) = favicon_hash(host) {
        touch_file_mtime(&root.join("favicons").join(favicon_cache_filename(&hash)));
    }
}

pub(super) fn touch_detail_cache_lru(root: &Path, origin_hash: &str) {
    let min_age = Duration::from_secs(LINK_PREVIEW_FRESH_TTL_SECS);
    touch_file_mtime_if_stale(
        &root.join("meta").join(format!("{origin_hash}.json")),
        min_age,
    );
}

pub(super) fn favicon_file_exists(root: &Path, host: &str) -> bool {
    favicon_hash(host).is_some_and(|hash| {
        is_non_empty_file(&root.join("favicons").join(favicon_cache_filename(&hash)))
    })
}

pub(super) async fn favicon_file_exists_async(root: &Path, host: &str) -> bool {
    let root = root.to_path_buf();
    let host = host.to_owned();
    tauri::async_runtime::spawn_blocking(move || favicon_file_exists(&root, &host))
        .await
        .unwrap_or(false)
}

fn prune_legacy_favicon_files(directory: &Path) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return (0, 0);
    };
    let mut removed = 0usize;
    let mut removed_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if (name.starts_with('.') && name.ends_with(".tmp")) || name.ends_with(FAVICON_CACHE_SUFFIX)
        {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
            removed_bytes = removed_bytes.saturating_add(meta.len());
        }
    }
    (removed, removed_bytes)
}

pub(super) fn spawn_one_time_favicon_cleanup(root: &Path) {
    if !LEGACY_FAVICON_PRUNED.swap(true, Ordering::AcqRel) {
        let favicons_dir = root.join("favicons");
        tauri::async_runtime::spawn_blocking(move || {
            let (legacy_removed, _) = prune_legacy_favicon_files(&favicons_dir);
            if legacy_removed > 0 {
                mark_cache_dirty();
                crate::clipboard_preferences::mark_storage_disk_changed();
            }
        });
    }
}

pub(super) fn preview_image_file_exists(root: &Path, image_hash: &str) -> bool {
    let dir = root.join("images");
    is_non_empty_file(&dir.join(format!("{image_hash}.img")))
        || is_non_empty_file(&dir.join(format!("{image_hash}.png")))
}

pub(super) async fn preview_image_file_exists_async(root: &Path, image_hash: &str) -> bool {
    let root = root.to_path_buf();
    let image_hash = image_hash.to_owned();
    tauri::async_runtime::spawn_blocking(move || preview_image_file_exists(&root, &image_hash))
        .await
        .unwrap_or(false)
}

pub(crate) async fn purge_deleted_link_caches(
    app: &AppHandle,
    removed_links: Vec<String>,
    overflowed: bool,
) {
    if !overflowed && removed_links.is_empty() {
        return;
    }
    let Some(root) = cache_root(app) else {
        return;
    };
    let writes = app
        .state::<crate::AppState>()
        .link_preview
        .cache_writes
        .clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let _guard = writes.invalidate();
        purge_deleted_link_caches_in(&root, &removed_links, overflowed);
    })
    .await;
}

pub(super) fn purge_deleted_link_caches_in(
    root: &Path,
    removed_links: &[String],
    overflowed: bool,
) {
    // Bookmark deletion can only pass the target list, with an empty entry on overflow.
    // Delete on disk BEFORE evicting L2 memory so concurrent readers cannot resurrect deleted files.
    if overflowed || removed_links.iter().any(String::is_empty) {
        let meta_dir = root.join("meta");
        let cleared = media::clear_dir_regular_files(&meta_dir);
        meta_memory_cache().retain(|key, _| !key.starts_with(&meta_dir));
        if cleared > 0 {
            mark_cache_dirty();
        }
        return;
    }
    if removed_links.len() <= MAX_PER_LINK_CACHE_PURGE {
        for text in removed_links {
            remove_detail_cache_for_text_in(root, text);
        }
        return;
    }

    let targets: HashSet<_> = removed_links
        .iter()
        .flat_map(|text| detail_cache_hashes(text))
        .collect();
    let mut removed = false;
    for (bucket, extension) in [("meta", "json"), ("images", "png")] {
        let Ok(entries) = std::fs::read_dir(root.join(bucket)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let path = Path::new(&name);
            if path.extension().is_some_and(|ext| ext == extension)
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| targets.contains(stem))
            {
                let entry_path = entry.path();
                removed |= std::fs::remove_file(&entry_path).is_ok();
                if bucket == "meta" {
                    meta_memory_cache().remove(&entry_path);
                }
            }
        }
    }
    if removed {
        mark_cache_dirty();
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
}

fn detail_cache_hashes(text: &str) -> impl Iterator<Item = String> {
    normalize_link_url(text).into_iter().flat_map(|mut url| {
        let raw_hash = meta_url_hash(&url);
        strip_tracking_query_params(&mut url);
        let canonical_hash = meta_url_hash(&url);
        let legacy_hash = (raw_hash != canonical_hash).then_some(raw_hash);
        [Some(canonical_hash), legacy_hash].into_iter().flatten()
    })
}

pub(super) fn remove_detail_cache_for_text_in(root: &Path, text: &str) {
    // Delete meta entries for this URL (canonical + legacy raw hash) and any legacy per-URL PNG.
    // Shared deduplicated `images/{image_hash}.img` files are reclaimed safely by `prune_caches_in`
    // so deleting one record never breaks sibling records referencing the same cover image.
    let mut removed = false;
    for hash in detail_cache_hashes(text) {
        let meta_path = root.join("meta").join(format!("{hash}.json"));
        removed |= std::fs::remove_file(&meta_path).is_ok();
        meta_memory_cache().remove(&meta_path);
        removed |= std::fs::remove_file(root.join("images").join(format!("{hash}.png"))).is_ok();
    }
    if removed {
        mark_cache_dirty();
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
}

fn is_older_than(now: SystemTime, modified: SystemTime, min_age: Duration) -> bool {
    min_age.is_zero() || now.duration_since(modified).is_ok_and(|age| age >= min_age)
}

#[derive(Default)]
struct CacheBucket {
    files: Vec<(SystemTime, u64, PathBuf)>,
    bytes: u64,
    removed: usize,
    removed_bytes: u64,
}

impl CacheBucket {
    fn scan(directory: &Path, now: SystemTime, min_tmp_age: Duration) -> Self {
        let mut bucket = Self::default();
        let Ok(entries) = std::fs::read_dir(directory) else {
            return bucket;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let modified = meta.modified().unwrap_or(UNIX_EPOCH);
            if name.starts_with('.') && name.ends_with(".tmp") {
                if is_older_than(now, modified, min_tmp_age)
                    && std::fs::remove_file(entry.path()).is_ok()
                {
                    bucket.removed += 1;
                    bucket.removed_bytes = bucket.removed_bytes.saturating_add(meta.len());
                }
                continue;
            }
            bucket.bytes = bucket.bytes.saturating_add(meta.len());
            bucket.files.push((modified, meta.len(), entry.path()));
        }
        bucket
    }

    fn prune_orphans(&mut self, referenced: &HashSet<String>, now: SystemTime, min_age: Duration) {
        self.files.retain(|(modified, size, path)| {
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default();
            if is_older_than(now, *modified, min_age)
                && !referenced.contains(stem)
                && std::fs::remove_file(path).is_ok()
            {
                self.removed += 1;
                self.removed_bytes = self.removed_bytes.saturating_add(*size);
                self.bytes = self.bytes.saturating_sub(*size);
                return false;
            }
            true
        });
    }

    fn evict_memory_cache_for_path(path: &Path) {
        if path.extension().is_some_and(|ext| ext == "json") {
            meta_memory_cache().remove(path);
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(FAVICON_CACHE_SUFFIX))
        {
            favicon_memory_cache().remove(path);
        }
    }

    fn prune_expired(&mut self, now: SystemTime, max_age: Duration) {
        self.files.retain(|(modified, size, path)| {
            if is_older_than(now, *modified, max_age) && std::fs::remove_file(path).is_ok() {
                Self::evict_memory_cache_for_path(path);
                self.removed += 1;
                self.removed_bytes = self.removed_bytes.saturating_add(*size);
                self.bytes = self.bytes.saturating_sub(*size);
                return false;
            }
            true
        });
    }

    fn trim(mut self, max_files: usize, max_bytes: u64) -> (usize, u64) {
        let mut remaining_files = self.files.len();
        if remaining_files > max_files || self.bytes > max_bytes {
            self.files
                .sort_unstable_by_key(|(modified, _, _)| *modified);
            for (_, size, path) in self.files {
                if remaining_files <= max_files && self.bytes <= max_bytes {
                    break;
                }
                if std::fs::remove_file(&path).is_ok() {
                    Self::evict_memory_cache_for_path(&path);
                    self.removed += 1;
                    self.removed_bytes = self.removed_bytes.saturating_add(size);
                    remaining_files -= 1;
                    self.bytes = self.bytes.saturating_sub(size);
                }
            }
        }
        (self.removed, self.removed_bytes)
    }
}

pub(super) fn prune_bucket_with_max_age(
    directory: &Path,
    max_files: usize,
    max_bytes: u64,
    min_tmp_age: Duration,
    referenced_stems: Option<&HashSet<String>>,
    min_orphan_age: Duration,
    max_file_age: Option<Duration>,
) -> (usize, u64) {
    let now = SystemTime::now();
    let mut bucket = CacheBucket::scan(directory, now, min_tmp_age);
    if let Some(max_age) = max_file_age {
        bucket.prune_expired(now, max_age);
    }
    if let Some(referenced) = referenced_stems {
        bucket.prune_orphans(referenced, now, min_orphan_age);
    }
    bucket.trim(max_files, max_bytes)
}

#[cfg(test)]
pub(super) fn prune_bucket(
    directory: &Path,
    max_files: usize,
    max_bytes: u64,
    min_tmp_age: Duration,
    referenced_stems: Option<&HashSet<String>>,
    min_orphan_age: Duration,
) -> (usize, u64) {
    prune_bucket_with_max_age(
        directory,
        max_files,
        max_bytes,
        min_tmp_age,
        referenced_stems,
        min_orphan_age,
        None,
    )
}

fn collect_referenced_image_hashes(meta_dir: &Path) -> std::io::Result<HashSet<String>> {
    let mut referenced = HashSet::new();
    let entries = match std::fs::read_dir(meta_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(referenced),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let path = entry?.path();
        if !path.extension().is_some_and(|ext| ext == "json") {
            continue;
        }
        let parsed = match read_meta_file(&path) {
            Ok(Some(parsed)) => parsed,
            Ok(None) => continue,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if let Some(hash) = parsed.image_hash {
            if is_valid_hex_hash(&hash) {
                referenced.insert(hash);
            }
        } else if parsed.has_image {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if is_valid_hex_hash(stem) {
                    referenced.insert(stem.to_string());
                }
            }
        }
    }
    Ok(referenced)
}

pub(super) fn prune_caches_in_with_ages(
    root: &Path,
    min_tmp_age: Duration,
    min_orphan_age: Duration,
    force_orphan_scan: bool,
) -> (usize, u64) {
    let meta_dir = root.join("meta");
    let (m_count, m_bytes) = prune_bucket_with_max_age(
        &meta_dir,
        MAX_META_CACHE_FILES,
        MAX_META_CACHE_BYTES,
        min_tmp_age,
        None,
        min_orphan_age,
        Some(META_DISK_MAX_AGE),
    );
    let favicons_dir = root.join("favicons");
    let (legacy_f_count, legacy_f_bytes) = prune_legacy_favicon_files(&favicons_dir);
    let (f_count, f_bytes) = prune_bucket_with_max_age(
        &favicons_dir,
        MAX_FAVICON_CACHE_FILES,
        MAX_FAVICON_CACHE_BYTES,
        min_tmp_age,
        None,
        min_orphan_age,
        Some(FAVICON_DISK_MAX_AGE),
    );
    let f_count = f_count + legacy_f_count;
    let f_bytes = f_bytes.saturating_add(legacy_f_bytes);
    let now = SystemTime::now();
    let mut images = CacheBucket::scan(&root.join("images"), now, min_tmp_age);
    if force_orphan_scan
        && images
            .files
            .iter()
            .any(|(modified, _, _)| !is_older_than(now, *modified, min_orphan_age))
    {
        // A protected young file can outlive the dirty flag. Revisit on the next idle tick.
        mark_cache_dirty();
    }
    if (force_orphan_scan
        || m_count > 0
        || images.files.len() >= MAX_IMAGE_CACHE_FILES * 4 / 5
        || images.bytes >= MAX_IMAGE_CACHE_BYTES * 4 / 5)
        && images
            .files
            .iter()
            .any(|(modified, _, _)| is_older_than(now, *modified, min_orphan_age))
    {
        if let Ok(referenced) = collect_referenced_image_hashes(&meta_dir) {
            images.prune_orphans(&referenced, now, min_orphan_age);
        }
    }
    let (i_count, i_bytes) = images.trim(MAX_IMAGE_CACHE_FILES, MAX_IMAGE_CACHE_BYTES);
    let total_removed = m_count + f_count + i_count;
    if total_removed > 0 {
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
    (
        total_removed,
        m_bytes.saturating_add(f_bytes).saturating_add(i_bytes),
    )
}

pub(crate) fn prune_caches_in(root: &Path) -> (usize, u64) {
    prune_caches_in_with_ages(root, ORPHAN_IMAGE_MIN_AGE, ORPHAN_IMAGE_MIN_AGE, true)
}

pub(crate) fn prune_caches(app: &AppHandle) -> (usize, u64) {
    let Some(root) = cache_root(app) else {
        return (0, 0);
    };
    prune_caches_in(&root)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("nami-link-cache-{}", uuid::Uuid::new_v4())))
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            clear_memory_caches_under(&self.0);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn atomic_write_reports_failed_rename_and_cleans_tmp_file() {
        let root = TempRoot::new();
        let target = root.0.join("occupied");
        std::fs::create_dir_all(&target).unwrap();

        assert!(write_atomic_file(&root.0, "occupied", b"cache").is_err());
        assert!(target.is_dir());
        assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 1);
    }

    #[test]
    fn meta_write_stops_at_the_read_limit() {
        let root = TempRoot::new();
        let mut meta = CachedMeta {
            title: Some(String::new()),
            ..CachedMeta::default()
        };
        let overhead = serde_json::to_vec(&meta).unwrap().len();
        meta.title = Some("a".repeat(64 * 1024 - overhead));
        write_cached_meta(&root.0, "boundary", &meta);
        assert_eq!(
            read_cached_meta(&root.0, "boundary").unwrap().title,
            meta.title
        );

        meta.title.as_mut().unwrap().push('a');
        write_cached_meta(&root.0, "boundary", &meta);
        assert_eq!(
            read_cached_meta(&root.0, "boundary")
                .unwrap()
                .title
                .unwrap()
                .len(),
            64 * 1024 - overhead
        );
    }

    #[test]
    fn complete_large_purge_is_targeted_and_true_overflow_clears_metadata() {
        let root = TempRoot::new();
        let meta_dir = root.0.join("meta");
        let mut removed = vec!["https://example.com/removed?utm_source=test#fragment".to_owned()];
        removed.extend((0..64).map(|i| format!("https://example.com/removed/{i}")));
        let mut raw_url = normalize_link_url(&removed[0]).unwrap();
        let raw_hash = meta_url_hash(&raw_url);
        strip_tracking_query_params(&mut raw_url);
        let canonical_hash = meta_url_hash(&raw_url);
        let keeper = meta_url_hash(&Url::parse("https://example.com/keeper").unwrap());
        for hash in [&raw_hash, &canonical_hash, &keeper] {
            write_atomic_file(&meta_dir, &format!("{hash}.json"), b"meta").unwrap();
        }
        let images = root.0.join("images");
        write_atomic_file(&images, &format!("{canonical_hash}.png"), b"legacy").unwrap();
        write_atomic_file(&images, &format!("{canonical_hash}.img"), b"shared").unwrap();

        purge_deleted_link_caches_in(&root.0, &removed, false);
        assert!(meta_dir.join(format!("{keeper}.json")).is_file());
        assert!(!meta_dir.join(format!("{canonical_hash}.json")).exists());
        assert!(!meta_dir.join(format!("{raw_hash}.json")).exists());
        assert!(!images.join(format!("{canonical_hash}.png")).exists());
        assert!(images.join(format!("{canonical_hash}.img")).is_file());

        write_atomic_file(&meta_dir, &format!("{canonical_hash}.json"), b"meta").unwrap();
        purge_deleted_link_caches_in(&root.0, &removed[..1], true);
        assert!(!meta_dir.join(format!("{canonical_hash}.json")).exists());
        assert!(!meta_dir.join(format!("{keeper}.json")).exists());

        write_atomic_file(&meta_dir, &format!("{keeper}.json"), b"meta").unwrap();
        purge_deleted_link_caches_in(&root.0, &[String::new()], false);
        assert!(!meta_dir.join(format!("{keeper}.json")).exists());
    }

    #[test]
    fn orphan_scan_counts_only_published_metadata_references() {
        let root = TempRoot::new();
        let meta_dir = root.0.join("meta");
        let images = root.0.join("images");
        let orphan = "a".repeat(64);
        let retained = "b".repeat(64);
        for (hash, filename) in [(&orphan, "backup.json.bak"), (&retained, "published.json")] {
            let meta = CachedMeta {
                image_hash: Some(hash.clone()),
                ..CachedMeta::default()
            };
            write_atomic_file(&meta_dir, filename, &serde_json::to_vec(&meta).unwrap()).unwrap();
            write_atomic_file(&images, &format!("{hash}.img"), b"image").unwrap();
        }

        let result = prune_caches_in_with_ages(&root.0, Duration::ZERO, Duration::ZERO, true);
        assert_eq!(result, (1, 5));
        assert!(!preview_image_file_exists(&root.0, &orphan));
        assert!(preview_image_file_exists(&root.0, &retained));
    }

    #[test]
    fn generational_sieve_cache_rejects_stale_fill_and_oversized_entries() {
        let cache: GenerationalSieveCache<String, String> = GenerationalSieveCache::new(4, 32);
        let gen0 = cache.generation();
        assert!(cache.insert_if_gen("a".into(), 16, gen0, || "alpha".into()));
        assert_eq!(cache.get_cloned("a").as_deref(), Some("alpha"));

        // Oversized entry is rejected without invoking the builder closure or evicting existing items.
        let mut built = false;
        assert!(!cache.insert_if_gen("huge".into(), 64, gen0, || {
            built = true;
            "x".repeat(64)
        }));
        assert!(!built);
        assert_eq!(cache.get_cloned("a").as_deref(), Some("alpha"));

        // Stale generation (after concurrent removal/clear) skips insert cleanly.
        let gen1 = cache.remove("a");
        assert!(gen1 > gen0);
        assert!(!cache.insert_if_gen("a".into(), 16, gen0, || "resurrected".into()));
        assert_eq!(cache.get_cloned("a"), None);
        assert!(cache.insert_if_gen("a".into(), 16, gen1, || "fresh".into()));
        assert_eq!(cache.get_cloned("a").as_deref(), Some("fresh"));
    }

    #[test]
    fn meta_memory_cache_serves_hot_reads_and_invalidates_on_delete_overwrite_or_clear() {
        let _global_state_guard = lock_global_cache_state_exclusive();
        let root = TempRoot::new();
        let url = "https://example.com/cached-meta";
        let hash = meta_url_hash(&Url::parse(url).unwrap());
        let disk_path = root.0.join("meta").join(format!("{hash}.json"));
        let meta = CachedMeta {
            version: META_CACHE_VERSION,
            title: Some("Hot Title".into()),
            fetched_at_secs: 1_700_000_000,
            ..CachedMeta::default()
        };
        write_cached_meta(&root.0, &hash, &meta);
        assert_eq!(
            meta_memory_cache()
                .get_cloned(&disk_path)
                .and_then(|m| m.title),
            Some("Hot Title".into())
        );
        // Remove the disk file directly (bypassing cache helpers) to prove read_cached_meta
        // genuinely serves from L2 RAM rather than falling back to disk.
        std::fs::remove_file(&disk_path).unwrap();
        assert_eq!(
            read_cached_meta(&root.0, &hash).and_then(|m| m.title),
            Some("Hot Title".into())
        );

        // Overwriting the backing file via write_atomic_file invalidates the previous cached entry.
        let updated = CachedMeta {
            title: Some("Updated Title".into()),
            ..meta.clone()
        };
        write_atomic_file(
            &root.0.join("meta"),
            &format!("{hash}.json"),
            &serde_json::to_vec(&updated).unwrap(),
        )
        .unwrap();
        assert!(meta_memory_cache().get_cloned(&disk_path).is_none());
        assert_eq!(
            read_cached_meta(&root.0, &hash).and_then(|m| m.title),
            Some("Updated Title".into())
        );
        assert_eq!(
            meta_memory_cache()
                .get_cloned(&disk_path)
                .and_then(|m| m.title),
            Some("Updated Title".into())
        );

        // Targeted record deletion removes both disk and memory entries.
        remove_detail_cache_for_text_in(&root.0, url);
        assert!(meta_memory_cache().get_cloned(&disk_path).is_none());
        assert!(read_cached_meta(&root.0, &hash).is_none());

        // Re-seed and verify overflow purge clears all entries under this root's meta dir.
        write_cached_meta(&root.0, &hash, &meta);
        assert!(meta_memory_cache().get_cloned(&disk_path).is_some());
        purge_deleted_link_caches_in(&root.0, &[], true);
        assert!(meta_memory_cache().get_cloned(&disk_path).is_none());
        assert!(read_cached_meta(&root.0, &hash).is_none());
    }

    #[test]
    fn favicon_memory_cache_populates_on_cold_read_and_evicts_on_trim_or_clear() {
        let _global_state_guard = lock_global_cache_state_exclusive();
        let root = TempRoot::new();
        let host = "cache-test.example.com";
        let hash = favicon_hash(host).unwrap();
        let fav_dir = root.0.join("favicons");
        let filename = favicon_cache_filename(&hash);
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89";
        let disk_path = fav_dir.join(&filename);
        write_atomic_file_with_gen(&fav_dir, &filename, png).unwrap();
        assert!(favicon_memory_cache().get_cloned(&disk_path).is_none());

        // Cold read from disk populates FAVICON_MEMORY_CACHE.
        let (cold_bytes, cold_mime) = read_cached_favicon_in(&root.0, host).unwrap();
        assert_eq!(cold_bytes, png);
        assert_eq!(cold_mime, "image/png");
        assert!(favicon_memory_cache().get_cloned(&disk_path).is_some());

        // Deleting the file directly proves subsequent read_cached_favicon_in serves from L2 RAM.
        std::fs::remove_file(&disk_path).unwrap();
        let (hot_bytes, hot_mime) = read_cached_favicon_in(&root.0, host).unwrap();
        assert_eq!(hot_bytes, png);
        assert_eq!(hot_mime, "image/png");

        // Re-write and verify bucket trim removes both disk and memory entries.
        write_atomic_file_with_gen(&fav_dir, &filename, png).unwrap();
        assert!(read_cached_favicon_in(&root.0, host).is_some());
        assert!(favicon_memory_cache().get_cloned(&disk_path).is_some());
        let (removed, _) = prune_bucket(&fav_dir, 0, 0, Duration::ZERO, None, Duration::ZERO);
        assert_eq!(removed, 1);
        assert!(favicon_memory_cache().get_cloned(&disk_path).is_none());
        assert!(read_cached_favicon_in(&root.0, host).is_none());

        // Scoped clear evicts entries under this root cleanly.
        write_atomic_file_with_gen(&fav_dir, &filename, png).unwrap();
        assert!(read_cached_favicon_in(&root.0, host).is_some());
        clear_memory_caches_under(&root.0);
        assert!(favicon_memory_cache().get_cloned(&disk_path).is_none());

        // Runtime clear_memory_status and clear_all_caches also evict memory cache entries.
        let runtime = crate::link_preview::LinkPreviewRuntime::default();
        assert!(read_cached_favicon_in(&root.0, host).is_some());
        assert!(favicon_memory_cache().get_cloned(&disk_path).is_some());
        runtime.clear_memory_status();
        assert!(favicon_memory_cache().get_cloned(&disk_path).is_none());

        assert!(read_cached_favicon_in(&root.0, host).is_some());
        assert!(favicon_memory_cache().get_cloned(&disk_path).is_some());
        runtime.clear_all_caches(Some(&root.0));
        assert!(favicon_memory_cache().get_cloned(&disk_path).is_none());
        assert!(read_cached_favicon_in(&root.0, host).is_none());
    }

    #[test]
    fn exclusive_global_cache_lock_blocks_parallel_mutations_and_permits_same_thread_reentrancy() {
        let guard = lock_global_cache_state_exclusive();
        let gen_before = meta_memory_cache().generation();

        // Same-thread TempRoot::drop calls clear_memory_caches_under without deadlocking.
        {
            let nested = TempRoot::new();
            std::fs::create_dir_all(&nested.0).unwrap();
        }
        let gen_after_local_drop = meta_memory_cache().generation();
        assert!(gen_after_local_drop > gen_before);

        // Concurrent thread calling TempRoot::drop blocks until the exclusive guard is released.
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let other = TempRoot::new();
            let _ = started_tx.send(());
            drop(other);
            let _ = done_tx.send(());
        });
        started_rx.recv().unwrap();
        assert!(done_rx
            .recv_timeout(std::time::Duration::from_millis(40))
            .is_err());
        assert_eq!(meta_memory_cache().generation(), gen_after_local_drop);

        drop(guard);
        done_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        worker.join().unwrap();
        assert!(meta_memory_cache().generation() > gen_after_local_drop);
    }

    #[test]
    fn prune_caches_expires_stale_meta_favicons_and_cascades_orphan_images() {
        let _global_state_guard = lock_global_cache_state_exclusive();
        let root = TempRoot::new();
        let meta_dir = root.0.join("meta");
        let images_dir = root.0.join("images");
        let favicons_dir = root.0.join("favicons");

        let stale_img = "c".repeat(64);
        let fresh_img = "d".repeat(64);
        let stale_meta_hash = "1".repeat(64);
        let fresh_meta_hash = "2".repeat(64);

        let stale_meta = CachedMeta {
            version: META_CACHE_VERSION,
            image_hash: Some(stale_img.clone()),
            ..CachedMeta::default()
        };
        let fresh_meta = CachedMeta {
            version: META_CACHE_VERSION,
            image_hash: Some(fresh_img.clone()),
            ..CachedMeta::default()
        };
        write_cached_meta(&root.0, &stale_meta_hash, &stale_meta);
        write_cached_meta(&root.0, &fresh_meta_hash, &fresh_meta);
        write_atomic_file(&images_dir, &format!("{stale_img}.img"), b"stale-cover").unwrap();
        write_atomic_file(&images_dir, &format!("{fresh_img}.img"), b"fresh-cover").unwrap();

        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89";
        let stale_fav_host = "expired-fav.example.com";
        let fresh_fav_host = "fresh-fav.example.com";
        let stale_fav_name = favicon_cache_filename(&favicon_hash(stale_fav_host).unwrap());
        let fresh_fav_name = favicon_cache_filename(&favicon_hash(fresh_fav_host).unwrap());
        write_atomic_file(&favicons_dir, &stale_fav_name, png).unwrap();
        write_atomic_file(&favicons_dir, &fresh_fav_name, png).unwrap();
        assert!(read_cached_favicon_in(&root.0, stale_fav_host).is_some());

        // Backdate stale meta past META_DISK_MAX_AGE and stale favicon past FAVICON_DISK_MAX_AGE.
        let expired_meta_time = SystemTime::now() - META_DISK_MAX_AGE - Duration::from_secs(60);
        let expired_fav_time = SystemTime::now() - FAVICON_DISK_MAX_AGE - Duration::from_secs(60);
        std::fs::OpenOptions::new()
            .write(true)
            .open(meta_dir.join(format!("{stale_meta_hash}.json")))
            .unwrap()
            .set_modified(expired_meta_time)
            .unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(favicons_dir.join(&stale_fav_name))
            .unwrap()
            .set_modified(expired_fav_time)
            .unwrap();

        let (removed, _) =
            prune_caches_in_with_ages(&root.0, Duration::ZERO, Duration::ZERO, false);
        // Stale meta + cascaded orphan stale cover image + stale favicon = 3 removed.
        assert_eq!(removed, 3);
        assert!(!meta_dir.join(format!("{stale_meta_hash}.json")).exists());
        assert!(meta_memory_cache()
            .get_cloned(&meta_dir.join(format!("{stale_meta_hash}.json")))
            .is_none());
        assert!(!preview_image_file_exists(&root.0, &stale_img));
        assert!(!favicons_dir.join(&stale_fav_name).exists());
        assert!(favicon_memory_cache()
            .get_cloned(&favicons_dir.join(&stale_fav_name))
            .is_none());

        // Fresh entries stay intact.
        assert!(meta_dir.join(format!("{fresh_meta_hash}.json")).exists());
        assert!(preview_image_file_exists(&root.0, &fresh_img));
        assert!(favicons_dir.join(&fresh_fav_name).exists());
    }
}
