use crate::platform;
use nami::{
    clipboard::{self, open_target, ClipboardDetail},
    sieve_cache::SieveCache,
};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_VERIFIED_IMAGE_CACHE: usize = 64;
const VERIFIED_IMAGE_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
// Classic racy-clean guard: only trust cached metadata once the file mtime is at least 1s in the past.
const VERIFIED_IMAGE_RACY_GUARD: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
struct VerifiedFileStamp {
    len: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime_secs: i64,
    #[cfg(unix)]
    ctime_nanos: i64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct VerifiedImageMeta {
    pub(crate) size: u64,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProbedLocalImage {
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) mtime_ms: Option<u64>,
}

struct VerifiedImageCacheInner {
    entries: SieveCache<PathBuf, (VerifiedFileStamp, VerifiedImageMeta)>,
    local_probes: SieveCache<PathBuf, (VerifiedFileStamp, Option<ProbedLocalImage>)>,
    text_probes: SieveCache<PathBuf, (VerifiedFileStamp, bool)>,
}

impl Default for VerifiedImageCacheInner {
    fn default() -> Self {
        Self {
            entries: SieveCache::new(MAX_VERIFIED_IMAGE_CACHE, None),
            local_probes: SieveCache::new(MAX_VERIFIED_IMAGE_CACHE, None),
            text_probes: SieveCache::new(MAX_VERIFIED_IMAGE_CACHE, None),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DetailPreviewOptions {
    pub(crate) image_file_preview: bool,
    pub(crate) file_preview: bool,
}

impl Default for DetailPreviewOptions {
    fn default() -> Self {
        Self {
            image_file_preview: true,
            file_preview: true,
        }
    }
}

#[derive(Default)]
pub(crate) struct VerifiedImageCache {
    inner: Mutex<VerifiedImageCacheInner>,
}

impl VerifiedImageCache {
    fn file_stamp(path: &Path) -> Option<(VerifiedFileStamp, bool)> {
        let metadata = std::fs::symlink_metadata(path).ok()?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return None;
        }
        let modified = metadata.modified().ok()?;
        let since_epoch = modified.duration_since(UNIX_EPOCH).ok()?;
        let cacheable = SystemTime::now()
            .duration_since(modified)
            .is_ok_and(|age| age >= VERIFIED_IMAGE_RACY_GUARD);
        #[cfg(unix)]
        let stamp = {
            use std::os::unix::fs::MetadataExt;
            VerifiedFileStamp {
                len: metadata.len(),
                mtime_secs: since_epoch.as_secs(),
                mtime_nanos: since_epoch.subsec_nanos(),
                dev: metadata.dev(),
                ino: metadata.ino(),
                ctime_secs: metadata.ctime(),
                ctime_nanos: metadata.ctime_nsec(),
            }
        };
        #[cfg(not(unix))]
        let stamp = VerifiedFileStamp {
            len: metadata.len(),
            mtime_secs: since_epoch.as_secs(),
            mtime_nanos: since_epoch.subsec_nanos(),
        };
        Some((stamp, cacheable))
    }

    pub(crate) fn lookup(&self, root: &Path, relative: &str) -> Option<VerifiedImageMeta> {
        if !clipboard::valid_image_name(relative) {
            return None;
        }
        let path = root.join(relative);
        let (stamp, cacheable) = Self::file_stamp(&path)?;
        if !cacheable {
            return None;
        }
        let mut inner = nami::lock_or_recover(&self.inner);
        let (cached_stamp, meta) = inner.entries.get(&path)?;
        (cached_stamp == &stamp).then_some(*meta)
    }

    /// Returns the verified on-disk path and cached image metadata for a stored clipboard
    /// image, populating `VerifiedImageCache` (including probed dimensions) on cache miss so
    /// subsequent thumbnail, enlarged-preview, detail, and OCR calls skip redundant SHA-256
    /// and `CGImageSource` reads.
    pub(crate) fn verify_and_cache_path(
        &self,
        root: &Path,
        relative: &str,
    ) -> Result<(PathBuf, VerifiedImageMeta), String> {
        if let Some(meta) = self.lookup(root, relative) {
            return Ok((root.join(relative), meta));
        }
        let path = root.join(relative);
        let (file, size) = clipboard::open_verified_image(root, relative)?;
        let (width, height) = platform::image_dimensions_from_verified_file(file, &path)
            .ok()
            .map_or((None, None), |(w, h)| (Some(w), Some(h)));
        let meta = VerifiedImageMeta {
            size,
            width,
            height,
        };
        self.insert(root, relative, meta);
        Ok((path, meta))
    }

    pub(crate) fn insert(&self, root: &Path, relative: &str, meta: VerifiedImageMeta) {
        if !clipboard::valid_image_name(relative) {
            return;
        }
        let path = root.join(relative);
        let Some((stamp, cacheable)) = Self::file_stamp(&path) else {
            return;
        };
        if !cacheable {
            return;
        }
        let mut inner = nami::lock_or_recover(&self.inner);
        inner
            .entries
            .insert(path, (stamp, meta), 0, Some(VERIFIED_IMAGE_CACHE_TTL));
    }

    pub(crate) fn remove(&self, root: &Path, relative: &str) {
        if !clipboard::valid_image_name(relative) {
            return;
        }
        let path = root.join(relative);
        let mut inner = nami::lock_or_recover(&self.inner);
        inner.entries.remove(&path);
    }

    pub(crate) fn lookup_local_image(&self, path: &Path) -> Option<Option<ProbedLocalImage>> {
        let (stamp, cacheable) = Self::file_stamp(path)?;
        if !cacheable {
            return None;
        }
        let mut inner = nami::lock_or_recover(&self.inner);
        let (cached_stamp, probed) = inner.local_probes.get(path)?;
        (cached_stamp == &stamp).then_some(*probed)
    }

    pub(crate) fn insert_local_image(&self, path: &Path, probed: Option<ProbedLocalImage>) {
        let Some((stamp, cacheable)) = Self::file_stamp(path) else {
            return;
        };
        if !cacheable {
            return;
        }
        let mut inner = nami::lock_or_recover(&self.inner);
        inner.local_probes.insert(
            path.to_path_buf(),
            (stamp, probed),
            0,
            Some(VERIFIED_IMAGE_CACHE_TTL),
        );
    }

    pub(crate) fn clear_local_probes(&self) {
        let mut inner = nami::lock_or_recover(&self.inner);
        inner.local_probes.clear();
    }

    pub(crate) fn lookup_local_text(&self, path: &Path) -> Option<bool> {
        let (stamp, cacheable) = Self::file_stamp(path)?;
        if !cacheable {
            return None;
        }
        let mut inner = nami::lock_or_recover(&self.inner);
        let (cached_stamp, previewable) = inner.text_probes.get(path)?;
        (cached_stamp == &stamp).then_some(*previewable)
    }

    pub(crate) fn insert_local_text(&self, path: &Path, text_previewable: bool) {
        let Some((stamp, cacheable)) = Self::file_stamp(path) else {
            return;
        };
        if !cacheable {
            return;
        }
        let mut inner = nami::lock_or_recover(&self.inner);
        inner.text_probes.insert(
            path.to_path_buf(),
            (stamp, text_previewable),
            0,
            Some(VERIFIED_IMAGE_CACHE_TTL),
        );
    }

    pub(crate) fn remove_local_probes_for_paths(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let mut inner = nami::lock_or_recover(&self.inner);
        for path in paths {
            inner.local_probes.remove(path);
            inner.text_probes.remove(path);
        }
    }

    pub(crate) fn clear_text_probes(&self) {
        let mut inner = nami::lock_or_recover(&self.inner);
        inner.text_probes.clear();
    }

    pub(crate) fn prune_expired(&self) -> usize {
        self.prune_expired_at(std::time::Instant::now())
    }

    pub(crate) fn prune_expired_at(&self, now: std::time::Instant) -> usize {
        let mut inner = nami::lock_or_recover(&self.inner);
        inner.entries.prune_expired_at(now)
            + inner.local_probes.prune_expired_at(now)
            + inner.text_probes.prune_expired_at(now)
    }

    pub(crate) fn clear(&self) {
        let mut inner = nami::lock_or_recover(&self.inner);
        inner.entries.clear();
        inner.local_probes.clear();
        inner.text_probes.clear();
    }
}

#[cfg(test)]
pub(crate) fn enrich(
    detail: ClipboardDetail,
    root: &Path,
    measure_files: bool,
    image_file_paths: Option<Vec<String>>,
    directory_paths: &[String],
) -> Result<ClipboardDetail, String> {
    enrich_with_options(
        detail,
        root,
        measure_files,
        image_file_paths,
        directory_paths,
        None,
        false,
    )
}

fn probe_local_image(path: &Path, metadata: &std::fs::Metadata) -> Option<ProbedLocalImage> {
    use std::io::{Read, Seek, SeekFrom};

    if !metadata.is_file() || metadata.len() == 0 || clipboard::is_dataless_file(metadata) {
        return None;
    }
    let size = metadata.len();
    let mtime_ms = clipboard::file_mtime_ms(metadata);

    if clipboard::is_svg_path(path) {
        if size > clipboard::MAX_SVG_PREVIEW_BYTES as u64 {
            return None;
        }
        let file = std::fs::File::open(path).ok()?;
        let mut head = Vec::with_capacity((size as usize).min(64 * 1024));
        file.take(64 * 1024).read_to_end(&mut head).ok()?;
        if !clipboard::is_likely_svg(&head) {
            return None;
        }
        let dims = platform::svg_dimensions_from_bytes(&head);
        return Some(ProbedLocalImage {
            width: dims.map(|(w, _)| w),
            height: dims.map(|(_, h)| h),
            mtime_ms,
        });
    }

    let has_raster_ext = clipboard::is_raster_image_path(path);
    let has_no_ext = path.extension().is_none();
    if (!has_raster_ext && !has_no_ext) || size > clipboard::MAX_IMAGE_BYTES as u64 {
        return None;
    }

    let mut file = std::fs::File::open(path).ok()?;
    let mut magic = [0u8; 64];
    let count = file.read(&mut magic).ok()?;
    let magic = &magic[..count];
    if has_no_ext && clipboard::detect_raster_image_extension(magic).is_none() {
        return None;
    }
    #[cfg(any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ))]
    clipboard::detect_web_raster_mime(magic)?;
    file.seek(SeekFrom::Start(0)).ok()?;

    let (width, height) = platform::image_dimensions_from_verified_file(file, path).ok()?;
    if u64::from(width) * u64::from(height) > clipboard::MAX_LOCAL_IMAGE_PIXELS {
        return None;
    }
    Some(ProbedLocalImage {
        width: Some(width),
        height: Some(height),
        mtime_ms,
    })
}

fn probe_local_text_file(path: &Path, metadata: &std::fs::Metadata) -> bool {
    use std::io::Read;

    let size = metadata.len();
    if !metadata.is_file()
        || size == 0
        || clipboard::is_dataless_file(metadata)
        || clipboard::is_known_binary_preview_extension(path)
    {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut probe = [0u8; clipboard::FILE_TEXT_PROBE_BYTES];
    let mut filled = 0usize;
    while filled < probe.len() {
        match file.read(&mut probe[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    if path.extension().is_none()
        && clipboard::detect_raster_image_extension(&probe[..filled]).is_some()
    {
        return false;
    }
    let truncated = size > filled as u64;
    clipboard::looks_like_text_bytes(&probe[..filled], truncated)
}

fn map_file_text_io_error(err: std::io::Error) -> String {
    match err.kind() {
        std::io::ErrorKind::NotFound => "clipboard_file_missing".to_owned(),
        std::io::ErrorKind::PermissionDenied => "clipboard_file_denied".to_owned(),
        _ => "clipboard_file_unpreviewable".to_owned(),
    }
}

pub(crate) fn read_single_file_text_preview(
    path: &Path,
) -> Result<clipboard::FileTextPreview, String> {
    use std::io::Read;

    if !open_target::is_safe_local_file_path(path) {
        return Err("clipboard_file_unpreviewable".into());
    }
    let metadata = std::fs::metadata(path).map_err(map_file_text_io_error)?;
    if !metadata.is_file()
        || metadata.len() == 0
        || clipboard::is_dataless_file(&metadata)
        || clipboard::is_image_file_path(path)
        || clipboard::is_known_binary_preview_extension(path)
    {
        return Err("clipboard_file_unpreviewable".into());
    }
    let file = std::fs::File::open(path).map_err(map_file_text_io_error)?;
    let cap = clipboard::MAX_FILE_TEXT_PREVIEW_BYTES;
    let initial_cap = (metadata.len() as usize).min(cap + 1);
    let mut buf = Vec::with_capacity(initial_cap);
    file.take((cap + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| "clipboard_file_unpreviewable".to_owned())?;
    let truncated = buf.len() > cap;
    if truncated {
        buf.truncate(cap);
    }
    let probe_len = buf.len().min(clipboard::FILE_TEXT_PROBE_BYTES);
    let probe_truncated = truncated || buf.len() > probe_len;
    if !clipboard::looks_like_text_bytes(&buf[..probe_len], probe_truncated) {
        return Err("clipboard_file_unpreviewable".into());
    }
    let text = clipboard::decode_bounded_preview_text(&buf, truncated)
        .ok_or_else(|| "clipboard_file_unpreviewable".to_owned())?;
    Ok(clipboard::FileTextPreview {
        text,
        is_code: clipboard::is_code_preview_file_path(path),
        truncated,
    })
}

pub(crate) fn read_single_file_text_full(path: &Path) -> Result<String, String> {
    read_single_file_text_with_limit(path, clipboard::MAX_TEXT_BYTES)
}

fn read_single_file_text_with_limit(path: &Path, max_bytes: usize) -> Result<String, String> {
    use std::io::Read;

    if !open_target::is_safe_local_file_path(path) {
        return Err("clipboard_file_unpreviewable".into());
    }
    let metadata = std::fs::metadata(path).map_err(map_file_text_io_error)?;
    if !metadata.is_file()
        || metadata.len() == 0
        || clipboard::is_dataless_file(&metadata)
        || clipboard::is_image_file_path(path)
        || clipboard::is_known_binary_preview_extension(path)
    {
        return Err("clipboard_file_unpreviewable".into());
    }
    if metadata.len() > max_bytes as u64 {
        return Err("clipboard_file_too_large".into());
    }
    let file = std::fs::File::open(path).map_err(map_file_text_io_error)?;
    let initial_cap = (metadata.len() as usize).min(max_bytes + 1);
    let mut buf = Vec::with_capacity(initial_cap);
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| "clipboard_file_unpreviewable".to_owned())?;
    if buf.len() > max_bytes {
        return Err("clipboard_file_too_large".into());
    }
    let probe_len = buf.len().min(clipboard::FILE_TEXT_PROBE_BYTES);
    let probe_truncated = buf.len() > probe_len;
    if !clipboard::looks_like_text_bytes(&buf[..probe_len], probe_truncated) {
        return Err("clipboard_file_unpreviewable".into());
    }
    let text = clipboard::decode_bounded_preview_text(&buf, false)
        .ok_or_else(|| "clipboard_file_unpreviewable".to_owned())?;
    if text.is_empty() || text.contains('\0') {
        return Err("clipboard_file_unpreviewable".into());
    }
    if text.len() > max_bytes {
        return Err("clipboard_file_too_large".into());
    }
    Ok(text)
}

fn apply_initial_file_entries(
    detail: &mut ClipboardDetail,
    paths: &[String],
    directory_paths: &[String],
) -> Result<(usize, Vec<Option<std::fs::Metadata>>), String> {
    let (page, metas) = clipboard::file_entries_page_from_paths_with_meta(
        paths,
        0,
        clipboard::DETAIL_FILES_PAGE_SIZE,
        directory_paths,
    )?;
    let has_existing = page.entries.iter().any(|entry| entry.exists)
        || (page.has_more && clipboard::any_existing_file_after(paths, page.entries.len()));
    detail.files = page.entries;
    detail.files_total_count = Some(page.total_count);
    detail.has_existing_file = Some(has_existing);
    Ok((page.total_count, metas))
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn enrich_with_options(
    detail: ClipboardDetail,
    root: &Path,
    measure_files: bool,
    image_file_paths: Option<Vec<String>>,
    directory_paths: &[String],
    verified_cache: Option<&VerifiedImageCache>,
    resolve_open_target: bool,
) -> Result<ClipboardDetail, String> {
    enrich_with_preview_options(
        detail,
        root,
        measure_files,
        image_file_paths,
        directory_paths,
        verified_cache,
        resolve_open_target,
        DetailPreviewOptions::default(),
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn enrich_with_preview_options(
    detail: ClipboardDetail,
    root: &Path,
    measure_files: bool,
    image_file_paths: Option<Vec<String>>,
    directory_paths: &[String],
    verified_cache: Option<&VerifiedImageCache>,
    resolve_open_target: bool,
    preview_options: DetailPreviewOptions,
) -> Result<ClipboardDetail, String> {
    enrich_with_preview_options_and_meta(
        detail,
        root,
        measure_files,
        image_file_paths,
        directory_paths,
        verified_cache,
        resolve_open_target,
        preview_options,
    )
    .map(|(detail, _)| detail)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn enrich_with_preview_options_and_meta(
    mut detail: ClipboardDetail,
    root: &Path,
    measure_files: bool,
    image_file_paths: Option<Vec<String>>,
    directory_paths: &[String],
    verified_cache: Option<&VerifiedImageCache>,
    resolve_open_target: bool,
    preview_options: DetailPreviewOptions,
) -> Result<(ClipboardDetail, Vec<Option<std::fs::Metadata>>), String> {
    let mut file_metas = Vec::new();
    let image = match detail.kind.as_str() {
        "image" => {
            if let Some(paths) = image_file_paths {
                let (_, metas) = apply_initial_file_entries(&mut detail, &paths, &[])?;
                file_metas = metas;
            }
            if let Some(relative) = detail.image_path.as_deref() {
                let persisted_matches = detail
                    .size
                    .zip(detail.width)
                    .zip(detail.height)
                    .is_some_and(|((size, _), _)| {
                        clipboard::stat_stored_image_len(root, relative) == Some(size)
                    });
                if persisted_matches {
                    None
                } else if let Some(cached) =
                    verified_cache.and_then(|cache| cache.lookup(root, relative))
                {
                    detail.size = Some(cached.size);
                    detail.width = cached.width;
                    detail.height = cached.height;
                    None
                } else {
                    detail.size = None;
                    detail.width = None;
                    detail.height = None;
                    match clipboard::open_verified_image(root, relative) {
                        Ok((file, size)) => {
                            detail.size = Some(size);
                            Some((file, relative.to_owned()))
                        }
                        Err(_) => {
                            detail.image_palette = None;
                            None
                        }
                    }
                }
            } else {
                detail.size = None;
                detail.width = None;
                detail.height = None;
                detail.image_palette = None;
                None
            }
        }
        "files" => {
            let paths = clipboard::parse_file_paths(&detail.text)?;
            let (total_count, metas) =
                apply_initial_file_entries(&mut detail, &paths, directory_paths)?;
            file_metas = metas;
            if total_count == 1 {
                if let [entry] = detail.files.as_mut_slice() {
                    let path = Path::new(&entry.path);
                    let metadata = file_metas
                        .first()
                        .and_then(Option::as_ref)
                        .filter(|metadata| entry.exists && metadata.is_file());
                    if let Some(metadata) = metadata {
                        if measure_files {
                            detail.size = Some(metadata.len());
                        }
                    }
                    let should_probe_image = preview_options.image_file_preview
                        && entry.exists
                        && !entry.is_dir
                        && (entry.is_image || path.extension().is_none());
                    let probed = metadata.and_then(|metadata| {
                        if !should_probe_image {
                            return None;
                        }
                        if let Some(cached) =
                            verified_cache.and_then(|cache| cache.lookup_local_image(path))
                        {
                            return cached;
                        }
                        let probed = probe_local_image(path, metadata);
                        if let Some(cache) = verified_cache {
                            cache.insert_local_image(path, probed);
                        }
                        probed
                    });
                    if let Some(probed) = probed {
                        entry.is_image = true;
                        entry.previewable = Some(true);
                        entry.mtime_ms = probed.mtime_ms;
                        detail.width = probed.width;
                        detail.height = probed.height;
                    } else if preview_options.image_file_preview && entry.is_image {
                        entry.previewable = Some(false);
                    } else if preview_options.file_preview
                        && entry.exists
                        && !entry.is_dir
                        && !entry.is_image
                    {
                        if let Some(metadata) = metadata {
                            let text_previewable = verified_cache
                                .and_then(|cache| cache.lookup_local_text(path))
                                .unwrap_or_else(|| {
                                    let probed = probe_local_text_file(path, metadata);
                                    if let Some(cache) = verified_cache {
                                        cache.insert_local_text(path, probed);
                                    }
                                    probed
                                });
                            if text_previewable {
                                entry.text_previewable = Some(true);
                            }
                        }
                    }
                }
            }
            None
        }
        "text" => {
            if resolve_open_target {
                let kind = match open_target::resolve("text", &detail.text, None) {
                    Ok(Some(open_target::OpenTarget::File(path))) => {
                        clipboard::probe_local_path_availability(&path)
                            .is_accessible()
                            .then_some("file")
                    }
                    Ok(Some(target)) => Some(target.kind()),
                    _ => None,
                };
                detail.open_target_kind = Some(kind);
            }
            None
        }
        _ => return Err("storage_corrupt".into()),
    };
    if let Some((file, stored_relative)) = image {
        let verified_path = root.join(&stored_relative);
        if let Ok((width, height)) =
            platform::image_dimensions_from_verified_file(file, &verified_path)
        {
            detail.width = Some(width);
            detail.height = Some(height);
        }
        if let (Some(cache), Some(size)) = (verified_cache, detail.size) {
            cache.insert(
                root,
                &stored_relative,
                VerifiedImageMeta {
                    size,
                    width: detail.width,
                    height: detail.height,
                },
            );
        }
    }
    Ok((detail, file_metas))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nami::{clipboard::ClipboardRecord, database::HistoryDatabase};

    const WIDE_PNG: &[u8] = include_bytes!("../../tests/fixtures/clipboard-wide.png");
    const WIDE_DIMENSIONS: (Option<u32>, Option<u32>) = (Some(2048), Some(256));

    fn detail(kind: &str, text: &str) -> ClipboardDetail {
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        database
            .clipboard_insert(&ClipboardRecord {
                id: "detail".into(),
                kind: kind.into(),
                text: text.into(),
                date: "2026-11-16T12:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: Some(serde_json::json!({"name":"Synthetic Application"})),
                image_path: None,
                fingerprint: clipboard::fingerprint(kind, text.as_bytes()),
            })
            .unwrap();
        database.clipboard_detail("detail").unwrap()
    }

    #[test]
    fn text_detail_returns_complete_unicode_content_and_record_metadata() {
        let text = "Full 🌊\n中文 text ".repeat(200);
        let result = enrich(detail("text", &text), Path::new("unused"), true, None, &[]).unwrap();
        assert_eq!(result.text, text);
        assert_eq!(result.character_count, Some(text.chars().count()));
        assert_eq!(result.id, "detail");
        assert_eq!(result.source_app.unwrap()["name"], "Synthetic Application");
        assert!(result.width.is_none() && result.height.is_none() && result.size.is_none());
        assert!(result.files.is_empty());
    }

    #[test]
    fn file_detail_lists_every_file_and_only_measures_single_regular_files() {
        let root = std::env::temp_dir().join(format!("nami-detail-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let paths: Vec<_> = (0..5).map(|i| root.join(format!("file-{i}.txt"))).collect();
        for path in &paths {
            std::fs::write(path, b"synthetic").unwrap();
        }
        let single_text = serde_json::to_string(&paths[..1]).unwrap();
        let single = enrich(detail("files", &single_text), &root, true, None, &[]).unwrap();
        assert_eq!(single.files.len(), 1);
        assert_eq!(single.size, Some(9));
        assert!(
            enrich(detail("files", &single_text), &root, false, None, &[])
                .unwrap()
                .size
                .is_none()
        );

        let text = serde_json::to_string(&paths).unwrap();
        let result = enrich(detail("files", &text), &root, true, None, &[]).unwrap();
        assert_eq!(result.files.len(), 5);
        assert!(result.size.is_none());
        assert!(enrich(detail("files", &text), &root, false, None, &[])
            .unwrap()
            .size
            .is_none());
        assert!(result.character_count.is_none() && result.width.is_none());
        std::fs::remove_file(&paths[1]).unwrap();
        let missing = enrich(detail("files", &text), &root, true, None, &[]).unwrap();
        assert!(!missing.files[1].exists);
        assert!(missing.size.is_none());
        let directory = serde_json::to_string(&vec![root.clone()]).unwrap();
        let dir_path = root.to_string_lossy().into_owned();
        let live_dir = enrich(detail("files", &directory), &root, true, None, &[]).unwrap();
        assert!(live_dir.size.is_none());
        assert!(live_dir.files[0].exists && live_dir.files[0].is_dir);
        std::fs::remove_dir_all(&root).unwrap();
        let deleted_dir =
            enrich(detail("files", &directory), &root, true, None, &[dir_path]).unwrap();
        assert!(!deleted_dir.files[0].exists);
        assert!(deleted_dir.files[0].is_dir);
        assert!(!deleted_dir.files[0].is_image);
        assert!(deleted_dir.size.is_none());
    }

    fn files_detail(root: &Path, paths: &[&Path], measure_files: bool) -> ClipboardDetail {
        let text = serde_json::to_string(paths).unwrap();
        enrich(detail("files", &text), root, measure_files, None, &[]).unwrap()
    }

    #[test]
    fn single_image_file_returns_original_dimensions_and_byte_size() {
        let root = std::env::temp_dir().join(format!("nami-detail-image-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("synthetic.png");
        std::fs::write(&path, WIDE_PNG).unwrap();
        for measure in [true, false] {
            let result = files_detail(&root, &[&path], measure);
            assert_eq!((result.width, result.height), WIDE_DIMENSIONS);
            assert_eq!(result.size, measure.then_some(WIDE_PNG.len() as u64));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_oversized_single_images_keep_size_while_multiple_files_omit_size_and_dimensions() {
        let root =
            std::env::temp_dir().join(format!("nami-detail-limits-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let first = root.join("first.png");
        let second = root.join("second.png");
        std::fs::write(&first, WIDE_PNG).unwrap();
        std::fs::write(&second, WIDE_PNG).unwrap();
        let multiple = files_detail(&root, &[&first, &second], true);
        assert_eq!(multiple.files.len(), 2);
        assert!(multiple.size.is_none());
        assert_eq!((multiple.width, multiple.height), (None, None));

        std::fs::write(&second, b"not a PNG").unwrap();
        let invalid = files_detail(&root, &[&second], true);
        assert_eq!(
            (invalid.width, invalid.height, invalid.size),
            (None, None, Some(9))
        );
        let over_limit = clipboard::MAX_IMAGE_BYTES as u64 + 1;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&first)
            .unwrap()
            .set_len(over_limit)
            .unwrap();
        for measure in [true, false] {
            let large = files_detail(&root, &[&first], measure);
            assert_eq!((large.width, large.height), (None, None));
            assert_eq!(large.size, measure.then_some(over_limit));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn private_image_dimensions_use_verified_attachment_and_reject_changed_bytes() {
        let root =
            std::env::temp_dir().join(format!("nami-detail-private-{}", uuid::Uuid::new_v4()));
        let relative = clipboard::store_image(&root, WIDE_PNG, "png").unwrap();
        let make_detail = || {
            let mut value = detail("text", "");
            value.kind = "image".into();
            value.character_count = None;
            value.image_path = Some(relative.clone());
            value
        };
        let result = enrich(make_detail(), &root, true, None, &[]).unwrap();
        assert_eq!((result.width, result.height), WIDE_DIMENSIONS);
        assert_eq!(result.size, Some(WIDE_PNG.len() as u64));
        assert!(result.character_count.is_none());
        assert!(result.files.is_empty());
        let original = root.join("local-photo.png");
        let with_original = || {
            enrich(
                make_detail(),
                &root,
                false,
                Some(vec![original.to_string_lossy().into_owned()]),
                &[],
            )
            .unwrap()
        };
        std::fs::write(&original, b"different local file").unwrap();
        let local = with_original();
        assert_eq!(local.files.len(), 1);
        assert_eq!(local.files[0].path, original.to_string_lossy());
        assert_eq!(local.files[0].name, "local-photo.png");
        assert!(local.files[0].exists);
        assert!(local.files[0].is_image);
        assert_eq!((local.width, local.height), WIDE_DIMENSIONS);
        assert_eq!(local.size, Some(WIDE_PNG.len() as u64));
        std::fs::remove_file(&original).unwrap();
        let removed = with_original();
        assert_eq!(removed.files.len(), 1);
        assert_eq!(removed.files[0].path, original.to_string_lossy());
        assert!(!removed.files[0].exists);
        assert_eq!((removed.width, removed.height), WIDE_DIMENSIONS);
        assert_eq!(removed.size, Some(WIDE_PNG.len() as u64));

        std::fs::write(&original, WIDE_PNG).unwrap();
        let stored = root.join(&relative);
        let assert_unavailable = || {
            let unavailable = with_original();
            assert_eq!(
                (unavailable.width, unavailable.height, unavailable.size),
                (None, None, None)
            );
        };
        std::fs::write(
            &stored,
            include_bytes!("../../tests/fixtures/clipboard-preview.jpg"),
        )
        .unwrap();
        assert_unavailable();
        std::fs::remove_file(&stored).unwrap();
        assert_unavailable();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&original, &stored).unwrap();
            assert_unavailable();
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn private_size_requires_a_full_hash_but_not_decodable_dimensions() {
        let root = std::env::temp_dir().join(format!("nami-detail-hash-{}", uuid::Uuid::new_v4()));
        let mut bytes = vec![0; 128 * 1024];
        bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        let relative = clipboard::store_image(&root, &bytes, "png").unwrap();
        let mut value = detail("text", "");
        value.kind = "image".into();
        value.image_path = Some(relative.clone());
        let verified = enrich(value.clone(), &root, false, None, &[]).unwrap();
        assert_eq!(
            (verified.width, verified.height, verified.size),
            (None, None, Some(bytes.len() as u64))
        );
        *bytes.last_mut().unwrap() = 1;
        std::fs::write(root.join(relative), bytes).unwrap();
        let corrupt = enrich(value, &root, false, None, &[]).unwrap();
        assert_eq!(
            (corrupt.width, corrupt.height, corrupt.size),
            (None, None, None)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn image_detail_rejects_untrusted_resource_paths_without_serializing_them() {
        let mut value = detail("text", "");
        value.kind = "image".into();
        value.image_path = Some("../outside.png".into());
        let unavailable = enrich(value, Path::new("unused"), true, None, &[]).unwrap();
        assert!(
            unavailable.width.is_none()
                && unavailable.height.is_none()
                && unavailable.size.is_none()
        );
        let mut value = detail("text", "");
        value.kind = "image".into();
        value.image_path = Some("private/path".into());
        assert!(serde_json::to_value(value)
            .unwrap()
            .get("imagePath")
            .is_none());
    }

    #[test]
    fn enrich_with_options_bundles_open_target_and_respects_racy_guard_in_verified_cache() {
        let root = std::env::temp_dir().join(format!("nami-detail-opt-{}", uuid::Uuid::new_v4()));
        let link = enrich_with_options(
            detail("text", "https://example.test/docs"),
            &root,
            false,
            None,
            &[],
            None,
            true,
        )
        .unwrap();
        assert_eq!(link.open_target_kind, Some(Some("link")));

        let plain = enrich_with_options(
            detail("text", "ordinary plain text"),
            &root,
            false,
            None,
            &[],
            None,
            true,
        )
        .unwrap();
        assert_eq!(plain.open_target_kind, Some(None));

        let cache = VerifiedImageCache::default();
        let relative = clipboard::store_image(&root, WIDE_PNG, "png").unwrap();
        let mut img_detail = detail("text", "");
        img_detail.kind = "image".into();
        img_detail.character_count = None;
        img_detail.image_path = Some(relative.clone());
        let first = enrich_with_options(
            img_detail.clone(),
            &root,
            false,
            None,
            &[],
            Some(&cache),
            false,
        )
        .unwrap();
        assert_eq!(first.size, Some(WIDE_PNG.len() as u64));
        // Freshly written file (< 1s old) is not blindly trusted on same-second tamper.
        let mut tampered = WIDE_PNG.to_vec();
        *tampered.last_mut().unwrap() ^= 0xFF;
        std::fs::write(root.join(&relative), &tampered).unwrap();
        let after_tamper =
            enrich_with_options(img_detail, &root, false, None, &[], Some(&cache), false).unwrap();
        assert_eq!(
            (after_tamper.width, after_tamper.height, after_tamper.size),
            (None, None, None)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn text_paths_only_resolve_open_target_while_svg_and_image_files_still_probe() {
        let root = std::env::temp_dir().join(format!(
            "nami-detail-text-image-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();

        // 1. Plain-text local image paths never probe dimensions/size; only open_target_kind resolves when enabled.
        let jpg_path = root.join("synthetic_local_photo.jpg");
        let jpg_bytes = include_bytes!("../../tests/fixtures/clipboard-wide.jpg");
        std::fs::write(&jpg_path, jpg_bytes).unwrap();
        let quoted_text = format!("\"{}\"", jpg_path.to_string_lossy());
        let portable_text = enrich_with_options(
            detail("text", &quoted_text),
            &root,
            false,
            None,
            &[],
            None,
            false,
        )
        .unwrap();
        assert_eq!(portable_text.open_target_kind, None);
        assert_eq!(
            (
                portable_text.width,
                portable_text.height,
                portable_text.size
            ),
            (None, None, None)
        );

        let native_text = enrich_with_options(
            detail("text", &jpg_path.to_string_lossy()),
            &root,
            false,
            None,
            &[],
            None,
            true,
        )
        .unwrap();
        assert_eq!(native_text.open_target_kind, Some(Some("file")));
        assert_eq!(
            (native_text.width, native_text.height, native_text.size),
            (None, None, None)
        );

        let missing_text = enrich_with_options(
            detail("text", &root.join("missing.png").to_string_lossy()),
            &root,
            false,
            None,
            &[],
            None,
            true,
        )
        .unwrap();
        assert_eq!(missing_text.open_target_kind, Some(None));

        // 2. Local SVG file enriches for kind="files", while kind="text" only resolves open_target_kind.
        let svg_path = root.join("diagram.svg");
        let svg_bytes = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 180"><rect width="320" height="180" fill="#0ea5e9"/></svg>"##;
        std::fs::write(&svg_path, svg_bytes).unwrap();
        let svg_text_detail = enrich_with_options(
            detail("text", &svg_path.to_string_lossy()),
            &root,
            false,
            None,
            &[],
            None,
            true,
        )
        .unwrap();
        assert_eq!(svg_text_detail.open_target_kind, Some(Some("file")));
        assert_eq!(
            (
                svg_text_detail.width,
                svg_text_detail.height,
                svg_text_detail.size
            ),
            (None, None, None)
        );

        let svg_file_detail = files_detail(&root, &[&svg_path], true);
        assert_eq!(svg_file_detail.files[0].previewable, Some(true));
        assert_eq!(
            (svg_file_detail.width, svg_file_detail.height),
            (Some(320), Some(180))
        );

        // 3. Pixel bomb image files still mark previewable=Some(false).
        let bomb_path = root.join("bomb.png");
        std::fs::write(
            &bomb_path,
            include_bytes!("../../tests/fixtures/clipboard-oversized.png"),
        )
        .unwrap();
        let bomb_file = files_detail(&root, &[&bomb_path], true);
        assert_eq!(bomb_file.files[0].previewable, Some(false));
        assert_eq!((bomb_file.width, bomb_file.height), (None, None));

        // 4. Ordinary non-image text file resolves open_target_kind="file".
        let txt_path = root.join("notes.txt");
        std::fs::write(&txt_path, b"plain text").unwrap();
        let txt_detail = enrich_with_options(
            detail("text", &txt_path.to_string_lossy()),
            &root,
            false,
            None,
            &[],
            None,
            true,
        )
        .unwrap();
        assert_eq!(txt_detail.open_target_kind, Some(Some("file")));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn single_file_text_preview_probes_eligibility_and_reads_bounded_64k_prefix() {
        let root = std::env::temp_dir().join(format!(
            "nami-detail-text-file-preview-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();

        // Single code file: eligible, is_code=true, not truncated
        let html_path = root.join("preview.html");
        std::fs::write(
            &html_path,
            "<!doctype html>\r\n<html><body>Hi</body></html>",
        )
        .unwrap();
        let html_detail = files_detail(&root, &[&html_path], true);
        assert_eq!(html_detail.files[0].text_previewable, Some(true));
        let html_preview = read_single_file_text_preview(&html_path).unwrap();
        assert_eq!(
            html_preview.text,
            "<!doctype html>\n<html><body>Hi</body></html>"
        );
        assert!(html_preview.is_code);
        assert!(!html_preview.truncated);

        // Large UTF-8 prose file (> 64 KiB): eligible, bounded prefix, valid UTF-8, is_code=false
        let large_md = root.join("large.md");
        let unit = "中文段落测试内容。"; // 27 UTF-8 bytes
        let repeats = (clipboard::MAX_FILE_TEXT_PREVIEW_BYTES / unit.len()) + 50;
        std::fs::write(&large_md, unit.repeat(repeats)).unwrap();
        let large_detail = files_detail(&root, &[&large_md], true);
        assert_eq!(large_detail.files[0].text_previewable, Some(true));
        let large_preview = read_single_file_text_preview(&large_md).unwrap();
        assert!(large_preview.truncated);
        assert!(!large_preview.is_code);
        assert!(large_preview.text.len() <= clipboard::MAX_FILE_TEXT_PREVIEW_BYTES);
        assert!(large_preview.text.starts_with(unit));
        let large_full = read_single_file_text_full(&large_md).unwrap();
        assert_eq!(large_full, unit.repeat(repeats));
        assert_eq!(
            read_single_file_text_with_limit(&large_md, clipboard::MAX_FILE_TEXT_PREVIEW_BYTES)
                .unwrap_err(),
            "clipboard_file_too_large"
        );

        // Multi-file omits text_previewable
        let multi = files_detail(&root, &[&html_path, &large_md], true);
        assert!(multi.files.iter().all(|f| f.text_previewable.is_none()));

        // Empty file, binary file, known binary extension, directory, and image file are excluded
        let empty_path = root.join("empty.txt");
        std::fs::write(&empty_path, b"").unwrap();
        assert_eq!(
            files_detail(&root, &[&empty_path], true).files[0].text_previewable,
            None
        );
        assert_eq!(
            read_single_file_text_preview(&empty_path).unwrap_err(),
            "clipboard_file_unpreviewable"
        );

        let bin_path = root.join("raw.dat");
        std::fs::write(&bin_path, b"abc\x00\x01\x02\x03def").unwrap();
        assert_eq!(
            files_detail(&root, &[&bin_path], true).files[0].text_previewable,
            None
        );
        assert_eq!(
            read_single_file_text_preview(&bin_path).unwrap_err(),
            "clipboard_file_unpreviewable"
        );

        let pdf_path = root.join("fake.pdf");
        std::fs::write(&pdf_path, b"%PDF-1.7 plain text").unwrap();
        assert_eq!(
            files_detail(&root, &[&pdf_path], true).files[0].text_previewable,
            None
        );
        assert_eq!(
            read_single_file_text_preview(&pdf_path).unwrap_err(),
            "clipboard_file_unpreviewable"
        );

        let svg_path = root.join("icon.svg");
        std::fs::write(
            &svg_path,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"></svg>"#,
        )
        .unwrap();
        let svg_detail = files_detail(&root, &[&svg_path], true);
        assert_eq!(svg_detail.files[0].previewable, Some(true));
        assert_eq!(svg_detail.files[0].text_previewable, None);

        assert_eq!(
            files_detail(&root, &[&root], true).files[0].text_previewable,
            None
        );
        let missing = root.join("missing.txt");
        assert_eq!(
            read_single_file_text_preview(&missing).unwrap_err(),
            "clipboard_file_missing"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn local_image_probe_cache_hits_invalidates_on_change_and_clears() {
        let root = std::env::temp_dir().join(format!(
            "nami-local-probe-cache-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("photo.png");
        std::fs::write(&path, WIDE_PNG).unwrap();
        // Move mtime 5 seconds into the past so the 1s racy-clean guard allows caching.
        let past = SystemTime::now() - Duration::from_secs(5);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(past)
            .unwrap();

        let cache = VerifiedImageCache::default();
        let single_text = serde_json::to_string(&[path.to_string_lossy().to_string()]).unwrap();
        let first = enrich_with_options(
            detail("files", &single_text),
            &root,
            true,
            None,
            &[],
            Some(&cache),
            false,
        )
        .unwrap();
        assert_eq!((first.width, first.height), WIDE_DIMENSIONS);
        assert_eq!(first.files[0].previewable, Some(true));

        let cached = cache.lookup_local_image(&path);
        assert!(cached.is_some());
        assert_eq!(
            cached.unwrap().map(|item| (item.width, item.height)),
            Some(WIDE_DIMENSIONS)
        );
        // Stored image entry survives clear_local_probes(), while local_probes is cleared.
        let stored_relative = format!("origin/ab/{}.png", "ab".repeat(32));
        let stored_path = root.join(&stored_relative);
        std::fs::create_dir_all(stored_path.parent().unwrap()).unwrap();
        std::fs::write(&stored_path, WIDE_PNG).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&stored_path)
            .unwrap()
            .set_modified(past)
            .unwrap();
        cache.insert(
            &root,
            &stored_relative,
            VerifiedImageMeta {
                size: 42,
                width: Some(10),
                height: Some(10),
            },
        );
        cache.clear_local_probes();
        assert!(cache.lookup_local_image(&path).is_none());
        assert!(cache.lookup(&root, &stored_relative).is_some());

        // Disabling image_file_preview skips local image probing, dimensions, previewable, and SVG text probing.
        let svg_path = root.join("icon.svg");
        std::fs::write(
            &svg_path,
            b"<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24'/>",
        )
        .unwrap();
        let png_no_preview = enrich_with_preview_options(
            detail("files", &single_text),
            &root,
            true,
            None,
            &[],
            Some(&cache),
            false,
            DetailPreviewOptions {
                image_file_preview: false,
                file_preview: true,
            },
        )
        .unwrap();
        assert_eq!(
            (
                png_no_preview.width,
                png_no_preview.height,
                png_no_preview.files[0].previewable,
                png_no_preview.files[0].text_previewable
            ),
            (None, None, None, None)
        );
        assert!(png_no_preview.size.is_some());
        assert!(cache.lookup_local_image(&path).is_none());

        let svg_text = serde_json::to_string(&[svg_path.to_string_lossy().to_string()]).unwrap();
        let svg_no_preview = enrich_with_preview_options(
            detail("files", &svg_text),
            &root,
            true,
            None,
            &[],
            Some(&cache),
            false,
            DetailPreviewOptions {
                image_file_preview: false,
                file_preview: true,
            },
        )
        .unwrap();
        assert_eq!(
            (
                svg_no_preview.width,
                svg_no_preview.height,
                svg_no_preview.files[0].previewable,
                svg_no_preview.files[0].text_previewable
            ),
            (None, None, None, None)
        );

        // Modifying the file invalidates the cached stamp immediately.
        std::fs::write(&path, b"not-an-image").unwrap();
        assert!(cache.lookup_local_image(&path).is_none());
        // Clearing empties the local probe map cleanly.
        cache.clear();
        assert!(cache.lookup_local_image(&path).is_none());

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn verified_image_cache_recovers_after_poisoned_mutex() {
        use std::sync::Arc;
        let cache = Arc::new(VerifiedImageCache::default());
        let poisoned = Arc::clone(&cache);
        let handle = std::thread::spawn(move || {
            let _guard = poisoned.inner.lock().unwrap();
            panic!("intentional poison");
        });
        assert!(handle.join().is_err());
        assert!(cache.inner.is_poisoned());
        cache.clear();
        assert!(cache.lookup(Path::new("unused"), "missing.png").is_none());
    }

    #[test]
    fn large_file_detail_paginates_initial_entries_and_probes_later_existing_files() {
        let root = std::env::temp_dir().join(format!(
            "nami-detail-files-page-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let total = clipboard::DETAIL_FILES_PAGE_SIZE + 75;
        let paths: Vec<String> = (0..total)
            .map(|i| {
                root.join(format!("f-{i:04}.txt"))
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        // Leave the first page entirely missing and create only one file beyond the first page.
        let survivor_idx = clipboard::DETAIL_FILES_PAGE_SIZE + 42;
        std::fs::write(&paths[survivor_idx], b"alive").unwrap();

        let text = serde_json::to_string(&paths).unwrap();
        let result = enrich(detail("files", &text), &root, true, None, &[]).unwrap();
        assert_eq!(result.files.len(), clipboard::DETAIL_FILES_PAGE_SIZE);
        assert_eq!(result.files_total_count, Some(total));
        assert!(result.files.iter().all(|entry| !entry.exists));
        assert_eq!(result.has_existing_file, Some(true));
        assert!(result.size.is_none());

        // Second page fetches remaining entries incrementally and observes the survivor.
        let page2 = clipboard::file_entries_page_with_dirs(
            &text,
            clipboard::DETAIL_FILES_PAGE_SIZE,
            clipboard::DETAIL_FILES_PAGE_SIZE,
            &[],
        )
        .unwrap();
        assert_eq!(page2.total_count, total);
        assert_eq!(page2.entries.len(), 75);
        assert!(!page2.has_more);
        assert!(page2.entries[42].exists);

        // Removing the lone survivor flips has_existing_file to false.
        std::fs::remove_file(&paths[survivor_idx]).unwrap();
        let all_missing = enrich(detail("files", &text), &root, true, None, &[]).unwrap();
        assert_eq!(all_missing.has_existing_file, Some(false));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn verify_and_cache_path_populates_dimensions_and_rejects_corrupt_bytes() {
        let root = std::env::temp_dir().join(format!(
            "nami_p3_verified_cache_path_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let png = WIDE_PNG;
        let (relative, _) = clipboard::store_image_with_status(&root, png, "png").unwrap();
        let full = root.join(&relative);
        // Backdate mtime past the 1s racy-clean guard so VerifiedImageCache accepts the entry.
        let past = std::time::SystemTime::now() - Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&full)
            .unwrap()
            .set_modified(past)
            .unwrap();

        let cache = VerifiedImageCache::default();
        assert!(cache.lookup(&root, &relative).is_none());
        let (verified, meta) = cache.verify_and_cache_path(&root, &relative).unwrap();
        assert_eq!(verified, full);
        assert_eq!(meta.size, png.len() as u64);
        assert!(meta.width.is_some() && meta.height.is_some());
        let cached = cache
            .lookup(&root, &relative)
            .expect("verify_and_cache_path should populate VerifiedImageCache");
        assert_eq!(cached.size, png.len() as u64);
        assert!(cached.width.is_some() && cached.height.is_some());

        // Tampering with the file changes metadata/hash and must fail verification.
        std::fs::write(&full, b"corrupt-bytes").unwrap();
        assert_eq!(
            cache.verify_and_cache_path(&root, &relative).unwrap_err(),
            "storage_corrupt"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_local_image_accepts_valid_image_rejects_oversized_and_clear_local_probes_evicts() {
        let root = std::env::temp_dir().join(format!(
            "nami_probe_local_image_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();

        let valid_path = root.join("wide.png");
        std::fs::write(&valid_path, WIDE_PNG).unwrap();
        let past = std::time::SystemTime::now() - Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&valid_path)
            .unwrap()
            .set_modified(past)
            .unwrap();
        let valid_meta = std::fs::metadata(&valid_path).unwrap();
        let probed = probe_local_image(&valid_path, &valid_meta).expect("valid PNG should probe");
        assert_eq!((probed.width, probed.height), WIDE_DIMENSIONS);

        // Empty file, >64MP pixel bomb, and directory must return None.
        let empty_path = root.join("empty.png");
        std::fs::write(&empty_path, b"").unwrap();
        let empty_meta = std::fs::metadata(&empty_path).unwrap();
        assert_eq!(probe_local_image(&empty_path, &empty_meta), None);

        let bomb_path = root.join("oversized.png");
        std::fs::write(
            &bomb_path,
            include_bytes!("../../tests/fixtures/clipboard-oversized.png"),
        )
        .unwrap();
        let bomb_meta = std::fs::metadata(&bomb_path).unwrap();
        assert_eq!(probe_local_image(&bomb_path, &bomb_meta), None);

        assert_eq!(
            probe_local_image(&root, &std::fs::metadata(&root).unwrap()),
            None
        );

        // Local probe cache can be selectively cleared without losing stored verified entries.
        let cache = VerifiedImageCache::default();
        cache.insert_local_image(&valid_path, Some(probed));
        assert!(cache.lookup_local_image(&valid_path).is_some());
        cache.clear_local_probes();
        assert!(cache.lookup_local_image(&valid_path).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enrich_with_preview_options_gates_file_preview_and_caches_text_probes() {
        let root = std::env::temp_dir().join(format!(
            "nami_file_preview_gate_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();

        let txt_path = root.join("notes.txt");
        std::fs::write(&txt_path, b"hello previewable text").unwrap();
        let past = SystemTime::now() - Duration::from_secs(5);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&txt_path)
            .unwrap()
            .set_modified(past)
            .unwrap();

        let extless_png = root.join("rawimage");
        std::fs::write(&extless_png, WIDE_PNG).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&extless_png)
            .unwrap()
            .set_modified(past)
            .unwrap();

        let cache = VerifiedImageCache::default();
        let txt_json = serde_json::to_string(&[txt_path.to_string_lossy().to_string()]).unwrap();

        // When file_preview is disabled, text_previewable must stay None and text_probes is untouched.
        let disabled = enrich_with_preview_options(
            detail("files", &txt_json),
            &root,
            true,
            None,
            &[],
            Some(&cache),
            false,
            DetailPreviewOptions {
                image_file_preview: true,
                file_preview: false,
            },
        )
        .unwrap();
        assert_eq!(disabled.files[0].text_previewable, None);
        assert_eq!(cache.lookup_local_text(&txt_path), None);

        // When file_preview is enabled, text_previewable becomes Some(true) and is cached.
        let enabled = enrich_with_preview_options(
            detail("files", &txt_json),
            &root,
            true,
            None,
            &[],
            Some(&cache),
            false,
            DetailPreviewOptions {
                image_file_preview: false,
                file_preview: true,
            },
        )
        .unwrap();
        assert_eq!(enabled.files[0].text_previewable, Some(true));
        assert_eq!(cache.lookup_local_text(&txt_path), Some(true));

        // Extensionless raster image with image_file_preview=false & file_preview=true is not text_previewable,
        // and the negative result is cached.
        let extless_json =
            serde_json::to_string(&[extless_png.to_string_lossy().to_string()]).unwrap();
        let extless_detail = enrich_with_preview_options(
            detail("files", &extless_json),
            &root,
            true,
            None,
            &[],
            Some(&cache),
            false,
            DetailPreviewOptions {
                image_file_preview: false,
                file_preview: true,
            },
        )
        .unwrap();
        assert_eq!(extless_detail.files[0].text_previewable, None);
        assert_eq!(cache.lookup_local_text(&extless_png), Some(false));

        // Extensionless text file starting with "BM" must stay text-previewable (not misread as BMP).
        let extless_bm_text = root.join("bm25_notes");
        std::fs::write(&extless_bm_text, b"BM25 ranking algorithm notes\n").unwrap();
        let bm_json =
            serde_json::to_string(&[extless_bm_text.to_string_lossy().to_string()]).unwrap();
        let bm_detail = enrich_with_preview_options(
            detail("files", &bm_json),
            &root,
            true,
            None,
            &[],
            Some(&cache),
            false,
            DetailPreviewOptions {
                image_file_preview: true,
                file_preview: true,
            },
        )
        .unwrap();
        assert_eq!(bm_detail.files[0].text_previewable, Some(true));
        assert!(!bm_detail.files[0].is_image);

        cache.clear_text_probes();
        assert_eq!(cache.lookup_local_text(&txt_path), None);
        assert_eq!(cache.lookup_local_text(&extless_png), None);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let denied_text = root.join("denied.txt");
            std::fs::write(&denied_text, b"secret line").unwrap();
            std::fs::set_permissions(&denied_text, std::fs::Permissions::from_mode(0o000)).unwrap();
            let enforced = matches!(
                std::fs::File::open(&denied_text),
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
            );
            let preview_err = read_single_file_text_preview(&denied_text).unwrap_err();
            let full_err = read_single_file_text_full(&denied_text).unwrap_err();
            std::fs::set_permissions(&denied_text, std::fs::Permissions::from_mode(0o644)).unwrap();
            if enforced {
                assert_eq!(preview_err, "clipboard_file_denied");
                assert_eq!(full_err, "clipboard_file_denied");
            }
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn verified_image_cache_scoped_remove_preserves_other_entries_and_handles_missing_files() {
        let root = std::env::temp_dir().join(format!(
            "nami_verified_cache_scoped_remove_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let past = std::time::SystemTime::now() - Duration::from_secs(5);
        let (rel_a, _) = clipboard::store_image_with_status(&root, WIDE_PNG, "png").unwrap();
        let file_a = root.join("a.txt");
        let file_b = root.join("b.txt");
        std::fs::write(&file_a, b"alpha").unwrap();
        std::fs::write(&file_b, b"beta").unwrap();
        for p in [root.join(&rel_a), file_a.clone(), file_b.clone()] {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(past)
                .unwrap();
        }

        let cache = VerifiedImageCache::default();
        let _ = cache.verify_and_cache_path(&root, &rel_a).unwrap();
        cache.insert_local_image(&file_a, None);
        cache.insert_local_text(&file_a, true);
        cache.insert_local_image(&file_b, None);
        cache.insert_local_text(&file_b, true);

        cache.remove(&root, &rel_a);
        assert!(cache.lookup(&root, &rel_a).is_none());
        assert!(cache.lookup_local_image(&file_a).is_some());
        assert!(cache.lookup_local_text(&file_a).is_some());

        // Scoped probe eviction works cleanly and leaves unrelated paths intact.
        cache.remove_local_probes_for_paths(std::slice::from_ref(&file_a));
        assert_eq!(cache.lookup_local_image(&file_a), None);
        assert_eq!(cache.lookup_local_text(&file_a), None);
        assert!(cache.lookup_local_image(&file_b).is_some());
        assert_eq!(cache.lookup_local_text(&file_b), Some(true));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn persisted_image_meta_fast_path_skips_full_hash_and_recovers_if_file_changes() {
        let root = std::env::temp_dir().join(format!(
            "nami_persisted_img_meta_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let relative = clipboard::store_image(&root, WIDE_PNG, "png").unwrap();
        let disk_path = root.join(&relative);
        // Age mtime past VERIFIED_IMAGE_RACY_GUARD before the first lookup so VerifiedImageCache
        // would genuinely record an entry if the persisted fast path regressed to open_verified_image.
        let past = std::time::SystemTime::now() - Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&disk_path)
            .unwrap()
            .set_modified(past)
            .unwrap();
        let len = std::fs::metadata(&disk_path).unwrap().len();

        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "persisted-img".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-12-27T00:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(relative.clone()),
            fingerprint: "persisted-fp".into(),
        })
        .unwrap();
        db.clipboard_set_image_dimensions("persisted-img", Some(2048), Some(256), Some(len))
            .unwrap();
        db.clipboard_set_image_palette("persisted-img", &["#1E293B".into()])
            .unwrap();
        let (loaded, _) = db.clipboard_detail_with_source_id("persisted-img").unwrap();
        let cache = VerifiedImageCache::default();
        let enriched =
            enrich_with_options(loaded, &root, false, None, &[], Some(&cache), false).unwrap();
        assert_eq!(enriched.size, Some(len));
        assert_eq!((enriched.width, enriched.height), WIDE_DIMENSIONS);
        assert_eq!(enriched.image_palette, Some(vec!["#1E293B".to_string()]));
        // Fast path did not need to open/hash the image or populate VerifiedImageCache.
        assert!(cache.lookup(&root, &relative).is_none());

        // If persisted size mismatches a valid file on disk, fall back to open_verified_image
        // to recover true dimensions, populate VerifiedImageCache, and preserve the palette.
        db.clipboard_set_image_dimensions("persisted-img", Some(1), Some(1), Some(len + 1))
            .unwrap();
        let (loaded_stale, _) = db.clipboard_detail_with_source_id("persisted-img").unwrap();
        let recovered =
            enrich_with_options(loaded_stale, &root, false, None, &[], Some(&cache), false)
                .unwrap();
        assert_eq!(recovered.size, Some(len));
        assert_eq!((recovered.width, recovered.height), WIDE_DIMENSIONS);
        assert_eq!(recovered.image_palette, Some(vec!["#1E293B".to_string()]));
        assert!(cache.lookup(&root, &relative).is_some());

        // If the backing file is missing, clear stale dimensions, size, AND image_palette.
        cache.clear();
        std::fs::remove_file(&disk_path).unwrap();
        let (loaded_missing, _) = db.clipboard_detail_with_source_id("persisted-img").unwrap();
        let enriched_missing =
            enrich_with_options(loaded_missing, &root, false, None, &[], Some(&cache), false)
                .unwrap();
        assert_eq!(enriched_missing.size, None);
        assert_eq!(enriched_missing.width, None);
        assert_eq!(enriched_missing.height, None);
        assert_eq!(enriched_missing.image_palette, None);

        drop(db);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn verified_image_cache_expires_all_sub_caches_on_ttl_prune() {
        let dir = std::env::temp_dir().join(format!("nami-verified-ttl-{}", uuid::Uuid::new_v4()));
        let origin = dir.join("origin").join("ab");
        std::fs::create_dir_all(&origin).unwrap();
        let hash = "ab".to_owned() + &"0".repeat(62);
        let rel = format!("origin/ab/{hash}.png");
        let img_path = dir.join(&rel);
        let local_img = dir.join("local.png");
        let local_txt = dir.join("local.txt");
        let old = SystemTime::now() - Duration::from_secs(10);
        for path in [&img_path, &local_img, &local_txt] {
            std::fs::write(path, b"fixture").unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }

        let cache = VerifiedImageCache::default();
        cache.insert(
            &dir,
            &rel,
            VerifiedImageMeta {
                size: 7,
                width: Some(10),
                height: Some(10),
            },
        );
        cache.insert_local_image(&local_img, None);
        cache.insert_local_text(&local_txt, true);

        let now = std::time::Instant::now();
        assert_eq!(cache.prune_expired_at(now), 0);
        assert!(cache.lookup(&dir, &rel).is_some());
        assert!(cache.lookup_local_image(&local_img).is_some());
        assert_eq!(cache.lookup_local_text(&local_txt), Some(true));

        let after_ttl = now + VERIFIED_IMAGE_CACHE_TTL + Duration::from_secs(1);
        assert_eq!(cache.prune_expired_at(after_ttl), 3);
        assert!(cache.lookup(&dir, &rel).is_none());
        assert!(cache.lookup_local_image(&local_img).is_none());
        assert!(cache.lookup_local_text(&local_txt).is_none());

        let _ = std::fs::remove_dir_all(dir);
    }
}
