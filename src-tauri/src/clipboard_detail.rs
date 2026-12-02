use crate::platform;
use nami::clipboard::{self, open_target, rich_text, ClipboardDetail, ClipboardTextFormatting};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_VERIFIED_IMAGE_CACHE: usize = 256;
// Classic racy-clean guard: only trust cached metadata once the file mtime is at least 1s in the past.
const VERIFIED_IMAGE_RACY_GUARD: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct VerifiedFileStamp {
    path: PathBuf,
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

#[derive(Default)]
struct VerifiedImageCacheInner {
    entries: HashMap<VerifiedFileStamp, VerifiedImageMeta>,
    order: VecDeque<VerifiedFileStamp>,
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
                path: path.to_path_buf(),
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
            path: path.to_path_buf(),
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
        let inner = self.inner.lock().unwrap();
        inner.entries.get(&stamp).copied()
    }

    #[cfg_attr(
        any(not(target_os = "macos"), feature = "portable-ui"),
        allow(dead_code)
    )]
    pub(crate) fn lookup_verified_path(&self, root: &Path, relative: &str) -> Option<PathBuf> {
        self.lookup(root, relative)?;
        Some(root.join(relative))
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
        let mut inner = self.inner.lock().unwrap();
        if inner.entries.insert(stamp.clone(), meta).is_none() {
            inner.order.push_back(stamp);
            while inner.entries.len() > MAX_VERIFIED_IMAGE_CACHE {
                if let Some(oldest) = inner.order.pop_front() {
                    inner.entries.remove(&oldest);
                } else {
                    break;
                }
            }
        }
    }

    pub(crate) fn clear(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.entries.clear();
        inner.order.clear();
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
        None,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn enrich_with_options(
    mut detail: ClipboardDetail,
    root: &Path,
    measure_files: bool,
    image_file_paths: Option<Vec<String>>,
    directory_paths: &[String],
    formatting: Option<&ClipboardTextFormatting>,
    verified_cache: Option<&VerifiedImageCache>,
    resolve_open_target: bool,
) -> Result<ClipboardDetail, String> {
    if let Some(formatting) = formatting {
        if detail.kind == "text"
            && detail.text_subtype.is_none()
            && clipboard::classify::classify_text_subtype(&detail.text).is_none()
        {
            let (format, html) = rich_text::preview(formatting);
            detail.rich_text_format = format;
            detail.rich_text_html = html;
        }
    }
    let image = match detail.kind.as_str() {
        "image" => {
            if let Some(paths) = image_file_paths {
                detail.files = clipboard::file_entries_from_paths(paths)?;
            }
            if let Some(relative) = detail.image_path.as_deref() {
                if let Some(cached) = verified_cache.and_then(|cache| cache.lookup(root, relative))
                {
                    detail.size = Some(cached.size);
                    detail.width = cached.width;
                    detail.height = cached.height;
                    None
                } else {
                    clipboard::open_verified_image(root, relative)
                        .ok()
                        .map(|(file, size)| {
                            detail.size = Some(size);
                            (file, Some(relative.to_owned()))
                        })
                }
            } else {
                None
            }
        }
        "files" => {
            detail.files = clipboard::all_file_entries_with_dirs(&detail.text, directory_paths)?;
            if measure_files {
                detail.size = detail.files.iter().try_fold(0u64, |total, entry| {
                    let metadata = std::fs::metadata(&entry.path).ok()?;
                    metadata.is_file().then_some(())?;
                    total.checked_add(metadata.len())
                });
            }
            match detail.files.as_slice() {
                [entry] if entry.exists && entry.is_image => {
                    clipboard::open_file_preview(Path::new(&entry.path))
                        .ok()
                        .map(|file| (file, None))
                }
                _ => None,
            }
        }
        "text" => {
            if resolve_open_target {
                let kind = match open_target::resolve("text", &detail.text, None) {
                    Ok(Some(open_target::OpenTarget::File(path))) => {
                        path.exists().then_some("file")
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
        if let Ok((width, height)) = platform::image_dimensions_from_file(&file) {
            detail.width = Some(width);
            detail.height = Some(height);
        }
        if let (Some(cache), Some(relative), Some(size)) =
            (verified_cache, stored_relative.as_deref(), detail.size)
        {
            cache.insert(
                root,
                relative,
                VerifiedImageMeta {
                    size,
                    width: detail.width,
                    height: detail.height,
                },
            );
        }
    }
    Ok(detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nami::{clipboard::ClipboardRecord, database::HistoryDatabase};

    const WIDE_PNG: &[u8] = include_bytes!("../../tests/fixtures/clipboard-wide.png");
    const WIDE_DIMENSIONS: (Option<u32>, Option<u32>) =
        if cfg!(all(target_os = "macos", not(feature = "portable-ui"))) {
            (Some(2048), Some(256))
        } else {
            (None, None)
        };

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
    fn file_detail_lists_every_file_and_never_reports_partial_or_directory_sizes() {
        let root = std::env::temp_dir().join(format!("nami-detail-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let paths: Vec<_> = (0..5).map(|i| root.join(format!("file-{i}.txt"))).collect();
        for path in &paths {
            std::fs::write(path, b"synthetic").unwrap();
        }
        let text = serde_json::to_string(&paths).unwrap();
        let result = enrich(detail("files", &text), &root, true, None, &[]).unwrap();
        assert_eq!(result.files.len(), 5);
        assert_eq!(result.size, Some(45));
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
    fn invalid_oversized_and_multiple_images_keep_file_sizes_without_dimensions() {
        let root =
            std::env::temp_dir().join(format!("nami-detail-limits-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let first = root.join("first.png");
        let second = root.join("second.png");
        std::fs::write(&first, WIDE_PNG).unwrap();
        std::fs::write(&second, WIDE_PNG).unwrap();
        let multiple = files_detail(&root, &[&first, &second], true);
        assert_eq!(multiple.files.len(), 2);
        assert_eq!(multiple.size, Some(2 * WIDE_PNG.len() as u64));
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
            None,
            Some(&cache),
            false,
        )
        .unwrap();
        assert_eq!(first.size, Some(WIDE_PNG.len() as u64));
        // Freshly written file (< 1s old) is not blindly trusted on same-second tamper.
        let mut tampered = WIDE_PNG.to_vec();
        *tampered.last_mut().unwrap() ^= 0xFF;
        std::fs::write(root.join(&relative), &tampered).unwrap();
        let after_tamper = enrich_with_options(
            img_detail,
            &root,
            false,
            None,
            &[],
            None,
            Some(&cache),
            false,
        )
        .unwrap();
        assert_eq!(
            (after_tamper.width, after_tamper.height, after_tamper.size),
            (None, None, None)
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
