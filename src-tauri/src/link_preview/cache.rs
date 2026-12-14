use super::{
    http::{
        canonical_favicon_host, is_valid_hex_hash, normalize_link_url, strip_tracking_query_params,
    },
    FAVICON_CACHE_SUFFIX, MAX_FAVICON_CACHE_BYTES, MAX_FAVICON_CACHE_FILES, MAX_IMAGE_CACHE_BYTES,
    MAX_IMAGE_CACHE_FILES, MAX_META_CACHE_BYTES, MAX_META_CACHE_FILES, MAX_PER_LINK_CACHE_PURGE,
    MAX_PREVIEW_IMAGE_DOWNLOAD_BYTES, META_CACHE_VERSION, META_SOFT_TTL_SECS, ORPHAN_IMAGE_MIN_AGE,
    PRUNE_WRITE_INTERVAL,
};
#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
use super::{FAVICON_TARGET_PIXELS, MAX_PORTABLE_IMAGE_BYTES};
use crate::{media, platform::LinkPreviewImageKind};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};

static CACHE_WRITE_COUNT: AtomicUsize = AtomicUsize::new(0);
pub(super) static LINK_PREVIEW_CACHE_DIRTY: AtomicBool = AtomicBool::new(false);
static LINK_PREVIEW_PRUNE_RUNNING: AtomicBool = AtomicBool::new(false);
static LEGACY_FAVICON_PRUNED: AtomicBool = AtomicBool::new(false);

include!(concat!(env!("OUT_DIR"), "/builtin_site_hosts.rs"));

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

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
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
    bytes: &[u8],
    max_w: u32,
    max_h: Option<u32>,
    kind: LinkPreviewImageKind,
) -> Option<NormalizedImageBytes> {
    if bytes.is_empty() {
        return None;
    }
    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    {
        let normalized =
            crate::platform::normalize_link_preview_image(bytes, max_w, max_h, kind).ok()?;
        Some(NormalizedImageBytes {
            bytes: normalized.bytes,
            source_max_dim: normalized.source_max_dim,
            width: normalized.width,
            height: normalized.height,
        })
    }
    #[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
    {
        let _ = (max_w, max_h);
        if bytes.len() > MAX_PORTABLE_IMAGE_BYTES {
            return None;
        }
        detect_raster_mime(bytes)?;
        let (width, height) = detect_raster_dimensions(bytes)
            .unwrap_or((FAVICON_TARGET_PIXELS, FAVICON_TARGET_PIXELS));
        if matches!(kind, LinkPreviewImageKind::Cover) && (width < 32 || height < 32) {
            return None;
        }
        Some(NormalizedImageBytes {
            bytes: bytes.to_vec(),
            source_max_dim: width.max(height),
            width,
            height,
        })
    }
}

pub(super) fn write_atomic_file(
    directory: &Path,
    filename: &str,
    bytes: &[u8],
) -> std::io::Result<()> {
    ensure_private_dir(directory)?;
    let target = directory.join(filename);
    let temp = directory.join(format!(".{filename}.{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, bytes)?;
    if std::fs::rename(&temp, &target).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    Ok(())
}

fn maybe_schedule_throttled_prune(root: &Path) {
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
        let root_buf = root.to_path_buf();
        tauri::async_runtime::spawn_blocking(move || {
            let _guard = PruneGuard;
            let _ = prune_caches_in_throttled(&root_buf);
        });
    }
}

pub(super) fn read_cached_meta(root: &Path, url_hash: &str) -> Option<CachedMeta> {
    let path = root.join("meta").join(format!("{url_hash}.json"));
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn write_cached_meta(root: &Path, url_hash: &str, meta: &CachedMeta) {
    if let Ok(bytes) = serde_json::to_vec(meta) {
        if write_atomic_file(&root.join("meta"), &format!("{url_hash}.json"), &bytes).is_ok() {
            LINK_PREVIEW_CACHE_DIRTY.store(true, Ordering::Release);
            maybe_schedule_throttled_prune(root);
        }
    }
}

pub(super) async fn save_cached_meta(root: &Path, url_hash: &str, meta: &CachedMeta) {
    let root = root.to_path_buf();
    let url_hash = url_hash.to_string();
    let meta = meta.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        write_cached_meta(&root, &url_hash, &meta);
    })
    .await;
}

pub(super) async fn write_cached_asset(
    root: &Path,
    subdir: &str,
    filename: String,
    bytes: Vec<u8>,
) -> bool {
    let dir = root.join(subdir);
    let root_for_prune = root.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let ok = write_atomic_file(&dir, &filename, &bytes).is_ok();
        if ok {
            LINK_PREVIEW_CACHE_DIRTY.store(true, Ordering::Release);
            maybe_schedule_throttled_prune(&root_for_prune);
        }
        ok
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
        || cached.version < META_CACHE_VERSION
        || !cached.pending_image_candidates.is_empty()
    {
        return None;
    }
    if now.saturating_sub(cached.fetched_at_secs) >= META_SOFT_TTL_SECS {
        return None;
    }
    Some(cached)
}

pub(super) fn favicon_cache_filename(hash: &str) -> String {
    format!("{hash}{FAVICON_CACHE_SUFFIX}")
}

pub(crate) fn read_cached_favicon(
    app: &AppHandle,
    raw_host: &str,
) -> Option<(Vec<u8>, &'static str)> {
    let canonical = canonical_favicon_host(raw_host)?;
    if is_builtin_site_host(&canonical) {
        return None;
    }
    let root = cache_root(app)?;
    let hash = favicon_hash_for_canonical(&canonical);
    read_cached_image_file(&root.join("favicons").join(favicon_cache_filename(&hash)))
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

fn prune_builtin_favicon_files(directory: &Path) -> (usize, u64) {
    if !directory.is_dir() {
        return (0, 0);
    }
    let mut removed = 0usize;
    let mut removed_bytes = 0u64;
    for host in BUILTIN_SITE_CLEANUP_HOSTS {
        let hash = favicon_hash_for_canonical(host);
        let path = directory.join(favicon_cache_filename(&hash));
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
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
            let (builtin_removed, _) = prune_builtin_favicon_files(&favicons_dir);
            if legacy_removed + builtin_removed > 0 {
                LINK_PREVIEW_CACHE_DIRTY.store(true, Ordering::Release);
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
    let _ = tauri::async_runtime::spawn_blocking(move || {
        purge_deleted_link_caches_in(&root, &removed_links, overflowed);
    })
    .await;
}

pub(super) fn purge_deleted_link_caches_in(
    root: &Path,
    removed_links: &[String],
    overflowed: bool,
) {
    if overflowed || removed_links.len() > MAX_PER_LINK_CACHE_PURGE {
        if media::clear_dir_regular_files(&root.join("meta")) > 0 {
            LINK_PREVIEW_CACHE_DIRTY.store(true, Ordering::Release);
        }
    } else {
        for text in removed_links {
            remove_detail_cache_for_text_in(root, text);
        }
    }
}

pub(super) fn remove_detail_cache_for_text_in(root: &Path, text: &str) {
    let Some(raw_url) = normalize_link_url(text) else {
        return;
    };
    let raw_hash = meta_url_hash(&raw_url);
    let mut canonical = raw_url;
    strip_tracking_query_params(&mut canonical);
    let canonical_hash = meta_url_hash(&canonical);

    // Delete meta entries for this URL (canonical + legacy raw hash) and any legacy per-URL PNG.
    // Shared deduplicated `images/{image_hash}.img` files are reclaimed safely by `prune_caches_in`
    // so deleting one record never breaks sibling records referencing the same cover image.
    let _ = std::fs::remove_file(root.join("meta").join(format!("{canonical_hash}.json")));
    let _ = std::fs::remove_file(root.join("images").join(format!("{canonical_hash}.png")));
    if raw_hash != canonical_hash {
        let _ = std::fs::remove_file(root.join("meta").join(format!("{raw_hash}.json")));
        let _ = std::fs::remove_file(root.join("images").join(format!("{raw_hash}.png")));
    }
}

fn is_older_than(modified: SystemTime, min_age: Duration) -> bool {
    if min_age.is_zero() {
        return true;
    }
    SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age >= min_age)
}

pub(super) fn prune_bucket(
    directory: &Path,
    max_files: usize,
    max_bytes: u64,
    min_tmp_age: Duration,
    referenced_stems: Option<&HashSet<String>>,
    min_orphan_age: Duration,
) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return (0, 0);
    };
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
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
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.ends_with(".tmp") {
            if is_older_than(modified, min_tmp_age) && std::fs::remove_file(&path).is_ok() {
                removed += 1;
                removed_bytes = removed_bytes.saturating_add(meta.len());
            }
            continue;
        }
        if let Some(referenced) = referenced_stems {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if !referenced.contains(stem) && is_older_than(modified, min_orphan_age) {
                if std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                    removed_bytes = removed_bytes.saturating_add(meta.len());
                }
                continue;
            }
        }
        total_bytes = total_bytes.saturating_add(meta.len());
        files.push((modified, meta.len(), path));
    }

    if files.len() <= max_files && total_bytes <= max_bytes {
        return (removed, removed_bytes);
    }

    files.sort_by_key(|(modified, _, _)| *modified);
    let mut remaining_files = files.len();
    for (_, size, path) in files {
        if remaining_files <= max_files && total_bytes <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
            removed_bytes = removed_bytes.saturating_add(size);
            remaining_files = remaining_files.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(size);
        }
    }
    (removed, removed_bytes)
}

fn collect_referenced_image_hashes(meta_dir: &Path) -> HashSet<String> {
    let mut referenced = HashSet::new();
    let Ok(entries) = std::fs::read_dir(meta_dir) else {
        return referenced;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !file_meta.is_file() || file_meta.len() > 64 * 1024 {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_slice::<CachedMeta>(&bytes) else {
            continue;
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
    referenced
}

fn dir_regular_file_stats(directory: &Path) -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut bytes = 0u64;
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
        if name.starts_with('.') && name.ends_with(".tmp") {
            continue;
        }
        count += 1;
        bytes = bytes.saturating_add(meta.len());
    }
    (count, bytes)
}

pub(super) fn prune_caches_in_with_ages(
    root: &Path,
    min_tmp_age: Duration,
    min_orphan_age: Duration,
    force_orphan_scan: bool,
) -> (usize, u64) {
    let meta_dir = root.join("meta");
    let (m_count, m_bytes) = prune_bucket(
        &meta_dir,
        MAX_META_CACHE_FILES,
        MAX_META_CACHE_BYTES,
        min_tmp_age,
        None,
        min_orphan_age,
    );
    let favicons_dir = root.join("favicons");
    let (legacy_f_count, legacy_f_bytes) = prune_legacy_favicon_files(&favicons_dir);
    let (builtin_f_count, builtin_f_bytes) = prune_builtin_favicon_files(&favicons_dir);
    let (f_count, f_bytes) = prune_bucket(
        &favicons_dir,
        MAX_FAVICON_CACHE_FILES,
        MAX_FAVICON_CACHE_BYTES,
        min_tmp_age,
        None,
        min_orphan_age,
    );
    let f_count = f_count + legacy_f_count + builtin_f_count;
    let f_bytes = f_bytes
        .saturating_add(legacy_f_bytes)
        .saturating_add(builtin_f_bytes);
    let images_dir = root.join("images");
    let (img_files, img_bytes) = dir_regular_file_stats(&images_dir);
    let should_scan_orphans = img_files > 0
        && (force_orphan_scan
            || m_count > 0
            || img_files >= MAX_IMAGE_CACHE_FILES * 4 / 5
            || img_bytes >= MAX_IMAGE_CACHE_BYTES * 4 / 5);
    let referenced_images = should_scan_orphans.then(|| collect_referenced_image_hashes(&meta_dir));
    let (i_count, i_bytes) = prune_bucket(
        &images_dir,
        MAX_IMAGE_CACHE_FILES,
        MAX_IMAGE_CACHE_BYTES,
        min_tmp_age,
        referenced_images.as_ref(),
        min_orphan_age,
    );
    (
        m_count + f_count + i_count,
        m_bytes.saturating_add(f_bytes).saturating_add(i_bytes),
    )
}

fn prune_caches_in_throttled(root: &Path) -> (usize, u64) {
    prune_caches_in_with_ages(root, ORPHAN_IMAGE_MIN_AGE, ORPHAN_IMAGE_MIN_AGE, false)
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
