use crate::{clipboard_preferences, clipboard_runtime, commands::authorize, platform, AppState};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Duration,
};
use tauri::{AppHandle, Manager, Webview};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StorageLocationInfo {
    pub data_dir: String,
    pub log_dir: String,
}

pub(crate) fn default_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|_| "storage_unavailable".into())
}

pub(crate) fn active_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    default_data_dir(app)
}

fn ensure_private_dir(directory: &Path) -> Result<(), String> {
    ensure_private_dir_with(directory, |dir| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        }
        #[cfg(not(unix))]
        {
            let _ = dir;
            Ok(())
        }
    })
}

fn ensure_private_dir_with(
    directory: &Path,
    set_permissions: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<(), String> {
    if is_symlink_or_has_symlink_leaf(directory) {
        return Err("storage_dir_invalid".into());
    }
    fs::create_dir_all(directory).map_err(|_| "storage_unavailable")?;
    set_permissions(directory).map_err(|_| "storage_dir_invalid")?;
    Ok(())
}

fn is_symlink_or_has_symlink_leaf(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.file_type().is_symlink())
}

fn build_location_info(app: &AppHandle) -> Result<StorageLocationInfo, String> {
    let data_dir = active_data_dir(app)?;
    let log_dir = app
        .path()
        .app_log_dir()
        .map_err(|_| "storage_unavailable")?;
    Ok(StorageLocationInfo {
        data_dir: data_dir.to_string_lossy().into_owned(),
        log_dir: log_dir.to_string_lossy().into_owned(),
    })
}

#[tauri::command]
pub async fn storage_location_info(
    window: Webview,
    app: AppHandle,
) -> Result<StorageLocationInfo, String> {
    authorize(&window, &["settings"])?;
    build_location_info(&app)
}

#[tauri::command]
pub async fn storage_open_data_dir(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().storage_locations {
        return Err("platform_unavailable".into());
    }
    let dir = active_data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        ensure_private_dir(&dir)?;
        platform::open_directory(&dir)
    })
    .await
    .map_err(|_| "storage_worker")?
}

#[tauri::command]
pub async fn storage_open_log_dir(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().storage_locations {
        return Err("platform_unavailable".into());
    }
    let dir = app
        .path()
        .app_log_dir()
        .map_err(|_| "storage_unavailable")?;
    tauri::async_runtime::spawn_blocking(move || {
        fs::create_dir_all(&dir).map_err(|_| "storage_unavailable")?;
        platform::open_directory(&dir)
    })
    .await
    .map_err(|_| "storage_worker")?
}

const AUTO_CACHE_DRAG_MAX_AGE: Duration = Duration::from_secs(30 * 60);
const AUTO_CACHE_STAGING_MAX_AGE: Duration = Duration::from_secs(10 * 60);

/// Lossless background cache maintenance (caller holds `clipboard_writes`).
/// Preserves hot thumbnails of live records and skips completely when nothing changed.
pub(crate) async fn run_auto_cache_cleanup_locked(app: &AppHandle) {
    let state = app.state::<AppState>();
    // Always expire TTL-bounded L2 in-memory caches on every 30-minute tick even if clipboard
    // records did not change (e.g. when a floating panel stays pinned open).
    crate::clipboard_text::prune_expired_image_text_cache();
    platform::trim_icon_caches_idle();
    state.link_preview.prune_expired_memory_status();
    let cache_root_for_staging = app.path().app_cache_dir().ok();
    let staging_removed = tauri::async_runtime::spawn_blocking(move || {
        cache_root_for_staging.map_or(0, |cache_root| {
            crate::backup_runtime::cleanup_stale_backup_staging(
                &cache_root,
                Some(AUTO_CACHE_STAGING_MAX_AGE),
            )
            .0
        })
    })
    .await
    .unwrap_or(0);
    let current_rev = state.clipboard_revision.load(Ordering::SeqCst);
    let dirty = state.cache_cleanup_dirty.swap(false, Ordering::SeqCst);
    let link_preview_dirty = crate::link_preview::take_cache_dirty();
    let last_rev = state.cache_cleanup_revision.load(Ordering::SeqCst);
    if !dirty && last_rev == current_rev {
        let mut refreshed = staging_removed > 0;
        if link_preview_dirty {
            let app_for_lp = app.clone();
            let (lp_removed, _) = tauri::async_runtime::spawn_blocking(move || {
                crate::link_preview::prune_caches(&app_for_lp)
            })
            .await
            .unwrap_or((0, 0));
            if lp_removed > 0 {
                refreshed = true;
            }
        }
        if refreshed {
            crate::tray_menu::refresh_disk_usage(app, 0);
        }
        return;
    }

    if state.backup_image_gate.defer_orphan_cleanup_if_exporting() {
        state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
        return;
    }

    let Ok(root) = clipboard_runtime::image_root(app) else {
        state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
        return;
    };

    // 1. Retry any pending image deletions first.
    let pending_unlinked =
        clipboard_preferences::retry_image_deletions_detailed_locked(app, root.clone())
            .await
            .map(|outcome| outcome.unlinked)
            .unwrap_or(0);

    // 2. Remove orphan stored images & external blobs older than 60s and stale thumbnails.
    let Ok((referenced, referenced_blobs, blob_root)) = clipboard_runtime::database(app, |db| {
        Ok((
            db.referenced_clipboard_images()?,
            db.referenced_clipboard_blobs()?,
            db.blob_root().map(Path::to_path_buf),
        ))
    })
    .await
    else {
        state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
        return;
    };
    let referenced_for_orphans = referenced.clone();
    let root_for_orphans = root.clone();
    let orphan_outcome = tauri::async_runtime::spawn_blocking(move || {
        let (img_files, _img_bytes, paths) = nami::database::unlink_orphan_clipboard_images(
            &root_for_orphans,
            &referenced_for_orphans,
            Duration::from_secs(60),
        );
        let blob_files = if let Some(blob_dir) = blob_root {
            nami::database::unlink_orphan_clipboard_blobs(
                &blob_dir,
                &referenced_blobs,
                Duration::from_secs(60),
            )
            .0
        } else {
            0
        };
        (img_files + blob_files, paths)
    })
    .await;
    let (orphan_files, orphan_paths) = match orphan_outcome {
        Ok((files, paths)) => (files, paths),
        Err(_) => (0, Vec::new()),
    };
    if !orphan_paths.is_empty() {
        crate::media::remove_thumbs_for_image_paths(app, &orphan_paths);
    }

    // 3. Prune unreferenced thumbnails and expired drag exports (>30 min) without touching hot thumbs.
    let app_for_cache = app.clone();
    let (stale_files, _) = tauri::async_runtime::spawn_blocking(move || {
        crate::media::prune_stale_caches(&app_for_cache, &referenced, AUTO_CACHE_DRAG_MAX_AGE)
    })
    .await
    .unwrap_or((0, 0));

    // 4. Reclaim unreferenced source_apps icon rows, truncate WAL, and compact SQLite above debounce floor.
    let (removed_sources, compacted_bytes) = clipboard_runtime::database(app, |db| {
        let (sources, _) = db.reclaim_unreferenced_source_apps()?;
        let compacted = db.compact_if_needed(nami::database::SqliteCompactPolicy::DEBOUNCED)?;
        Ok((sources, compacted))
    })
    .await
    .unwrap_or((0, 0));
    if removed_sources > 0 {
        crate::media::clear_source_icon_cache();
    }

    state
        .cache_cleanup_revision
        .store(current_rev, Ordering::SeqCst);

    if staging_removed > 0
        || pending_unlinked > 0
        || orphan_files > 0
        || stale_files > 0
        || removed_sources > 0
        || compacted_bytes > 0
    {
        crate::tray_menu::refresh_disk_usage(app, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempRoot(PathBuf);
    impl TempRoot {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("nami-storage-loc-{label}-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn storage_location_info_serializes_data_and_log_dirs_only() {
        let info = StorageLocationInfo {
            data_dir: "/tmp/nami-data".into(),
            log_dir: "/tmp/nami-logs".into(),
        };
        let value = serde_json::to_value(info).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "dataDir": "/tmp/nami-data",
                "logDir": "/tmp/nami-logs"
            })
        );
    }

    #[cfg(unix)]
    #[test]
    fn ensure_private_dir_restricts_to_0700_and_propagates_permission_errors() {
        use std::os::unix::fs::PermissionsExt;

        let root = TempRoot::new("private-dir");
        let target = root.0.join("private");
        fs::create_dir_all(&target).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();

        ensure_private_dir(&target).unwrap();
        let mode = fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        let err = ensure_private_dir_with(&target, |_| {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        })
        .unwrap_err();
        assert_eq!(err, "storage_dir_invalid");

        let link = root.0.join("link-dir");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(
            ensure_private_dir(&link).unwrap_err(),
            "storage_dir_invalid"
        );
    }
}
