use crate::{
    clipboard_preferences, clipboard_runtime,
    commands::{authorize, on_main},
    platform, AppState,
};
use nami::database::HistoryDatabase;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::{Duration, SystemTime},
};
use tauri::{AppHandle, Manager, Webview};

const LOCATION_POINTER_FILE: &str = "storage-location.json";
const DB_FILENAME: &str = "nami.sqlite3";

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StorageLocationPointer {
    data_dir: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StorageLocationInfo {
    pub data_dir: String,
    pub default_data_dir: String,
    pub is_custom_data_dir: bool,
    pub log_dir: String,
}

pub(crate) fn default_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|_| "storage_unavailable".into())
}

pub(crate) fn active_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let state = app.state::<AppState>();
    if let Some(dir) = nami::lock_or_recover(&state.data_dir).clone() {
        return Ok(dir);
    }
    default_data_dir(app)
}

fn sync_file(path: &Path, err_code: &str) -> Result<(), String> {
    #[cfg(unix)]
    let file = fs::File::open(path).map_err(|_| err_code.to_owned())?;
    #[cfg(not(unix))]
    let file = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|_| err_code.to_owned())?;
    file.sync_all().map_err(|_| err_code.to_owned())
}

fn sync_dir(dir: &Path, err_code: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        let dir_file = fs::File::open(dir).map_err(|_| err_code.to_owned())?;
        dir_file.sync_all().map_err(|_| err_code.to_owned())?;
    }
    #[cfg(not(unix))]
    let _ = (dir, err_code);
    Ok(())
}

fn remove_non_symlink_path(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir() {
        let _ = fs::remove_dir_all(path);
    } else if meta.is_file() {
        let _ = fs::remove_file(path);
    }
}

fn remove_dir_if_empty(dir: &Path) {
    if fs::read_dir(dir)
        .ok()
        .is_some_and(|mut it| it.next().is_none())
    {
        let _ = fs::remove_dir(dir);
    }
}

fn remove_db_files(dir: &Path) {
    let _ = fs::remove_file(dir.join(DB_FILENAME));
    let _ = fs::remove_file(dir.join(format!("{DB_FILENAME}-wal")));
    let _ = fs::remove_file(dir.join(format!("{DB_FILENAME}-shm")));
}

const MAX_TRASH_WALK_DEPTH: usize = 16;

fn path_regular_bytes_depth(path: &Path, depth: usize) -> u64 {
    if depth > MAX_TRASH_WALK_DEPTH {
        return 0;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        total = total.saturating_add(path_regular_bytes_depth(&entry.path(), depth + 1));
    }
    total
}

fn path_regular_bytes(path: &Path) -> u64 {
    path_regular_bytes_depth(path, 0)
}

fn is_migrated_trash_name(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().contains(".migrated-trash-")
}

fn migrated_trash_entries_bytes(parent: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(parent) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        if is_migrated_trash_name(&entry.file_name()) {
            total = total.saturating_add(path_regular_bytes(&entry.path()));
        }
    }
    total
}

pub(crate) fn migrated_trash_bytes_in(dir: &Path) -> u64 {
    migrated_trash_entries_bytes(dir)
        .saturating_add(migrated_trash_entries_bytes(&dir.join("resources")))
}

fn migrated_trash_roots(app: &AppHandle) -> Vec<PathBuf> {
    let mut roots = Vec::with_capacity(2);
    if let Ok(default_dir) = default_data_dir(app) {
        roots.push(default_dir);
    }
    if let Ok(active_dir) = active_data_dir(app) {
        if !roots
            .iter()
            .any(|existing| same_directory(existing, &active_dir))
        {
            roots.push(active_dir);
        }
    }
    roots
}

pub(crate) fn migrated_trash_bytes(app: &AppHandle) -> u64 {
    migrated_trash_roots(app)
        .into_iter()
        .fold(0u64, |acc, dir| {
            acc.saturating_add(migrated_trash_bytes_in(&dir))
        })
}

fn remove_migrated_trash_entries_with_age(
    parent: &Path,
    min_age: Option<Duration>,
) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(parent) else {
        return (0, 0);
    };
    let now = SystemTime::now();
    let mut removed = 0usize;
    let mut reclaimed = 0u64;
    for entry in entries.flatten() {
        if !is_migrated_trash_name(&entry.file_name()) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if let Some(age) = min_age {
            let expired = meta
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|elapsed| elapsed >= age);
            if !expired {
                continue;
            }
        }
        let bytes = path_regular_bytes(&path);
        remove_non_symlink_path(&path);
        if fs::symlink_metadata(&path).is_err() {
            removed += 1;
            reclaimed = reclaimed.saturating_add(bytes);
        }
    }
    (removed, reclaimed)
}

pub(crate) fn cleanup_migrated_trash_in_with_age(
    dir: &Path,
    min_age: Option<Duration>,
) -> (usize, u64) {
    let (root_removed, root_bytes) = remove_migrated_trash_entries_with_age(dir, min_age);
    let resources = dir.join("resources");
    let (res_removed, res_bytes) = remove_migrated_trash_entries_with_age(&resources, min_age);
    remove_dir_if_empty(&resources);
    (
        root_removed + res_removed,
        root_bytes.saturating_add(res_bytes),
    )
}

pub(crate) fn cleanup_migrated_trash_in(dir: &Path) {
    let _ = cleanup_migrated_trash_in_with_age(dir, None);
}

pub(crate) fn cleanup_all_migrated_trash(app: &AppHandle) -> (usize, u64) {
    migrated_trash_roots(app)
        .into_iter()
        .fold((0usize, 0u64), |(count, bytes), dir| {
            let (removed, reclaimed) = cleanup_migrated_trash_in_with_age(&dir, None);
            (count + removed, bytes.saturating_add(reclaimed))
        })
}

pub(crate) fn cleanup_stale_migrated_trash(app: &AppHandle, min_age: Duration) -> (usize, u64) {
    migrated_trash_roots(app)
        .into_iter()
        .fold((0usize, 0u64), |(count, bytes), dir| {
            let (removed, reclaimed) = cleanup_migrated_trash_in_with_age(&dir, Some(min_age));
            (count + removed, bytes.saturating_add(reclaimed))
        })
}

pub(crate) fn resolve_startup_data_dir(default_dir: &Path) -> PathBuf {
    cleanup_migrated_trash_in(default_dir);
    let pointer_path = default_dir.join(LOCATION_POINTER_FILE);
    let Ok(raw) = fs::read_to_string(&pointer_path) else {
        return default_dir.to_path_buf();
    };
    let Ok(pointer) = serde_json::from_str::<StorageLocationPointer>(&raw) else {
        return default_dir.to_path_buf();
    };
    let trimmed = pointer.data_dir.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return default_dir.to_path_buf();
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return default_dir.to_path_buf();
    }
    if path != default_dir {
        cleanup_migrated_trash_in(&path);
    }
    path
}

fn persist_custom_data_dir(default_dir: &Path, custom_dir: Option<&Path>) -> Result<(), String> {
    let pointer_path = default_dir.join(LOCATION_POINTER_FILE);
    match custom_dir {
        None => {
            match fs::remove_file(&pointer_path) {
                Ok(()) => {
                    sync_dir(default_dir, "storage_unavailable")?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("storage_unavailable".into()),
            }
            Ok(())
        }
        Some(dir) => {
            ensure_private_dir(default_dir)?;
            let dir_str = dir.to_str().ok_or("storage_path")?.to_owned();
            let payload =
                serde_json::to_string_pretty(&StorageLocationPointer { data_dir: dir_str })
                    .map_err(|_| "storage_record")?;
            let temp = default_dir.join(format!(
                ".{LOCATION_POINTER_FILE}.{}.tmp",
                uuid::Uuid::new_v4().simple()
            ));
            let write_res = (|| -> Result<(), String> {
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temp)
                    .map_err(|_| "storage_unavailable")?;
                file.write_all(payload.as_bytes())
                    .map_err(|_| "storage_unavailable")?;
                file.sync_all().map_err(|_| "storage_unavailable")?;
                Ok(())
            })();
            if let Err(err) = write_res {
                let _ = fs::remove_file(&temp);
                return Err(err);
            }
            if fs::rename(&temp, &pointer_path).is_err() {
                let _ = fs::remove_file(&temp);
                return Err("storage_unavailable".into());
            }
            sync_dir(default_dir, "storage_unavailable")?;
            Ok(())
        }
    }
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

fn canonical_or_normalized(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn same_directory(left: &Path, right: &Path) -> bool {
    canonical_or_normalized(left) == canonical_or_normalized(right)
}

fn is_symlink_or_has_symlink_leaf(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.file_type().is_symlink())
}

fn validate_migration_target(
    source_dir: &Path,
    target_dir: &Path,
    forbidden_roots: &[PathBuf],
) -> Result<PathBuf, String> {
    if !target_dir.is_absolute()
        || target_dir
            .to_str()
            .is_none_or(|value| value.is_empty() || value.contains('\0'))
    {
        return Err("storage_dir_invalid".into());
    }
    if is_symlink_or_has_symlink_leaf(target_dir) {
        return Err("storage_dir_invalid".into());
    }
    fs::create_dir_all(target_dir).map_err(|_| "storage_dir_unwritable")?;
    let target = target_dir
        .canonicalize()
        .map_err(|_| "storage_dir_invalid")?;
    let source = canonical_or_normalized(source_dir);
    if target == source {
        return Err("storage_dir_same".into());
    }
    if target.starts_with(&source) || source.starts_with(&target) {
        return Err("storage_dir_nested".into());
    }
    for root in forbidden_roots {
        let forbidden = canonical_or_normalized(root);
        if target == forbidden || target.starts_with(&forbidden) || forbidden.starts_with(&target) {
            return Err("storage_dir_invalid".into());
        }
    }
    let meta = fs::symlink_metadata(&target).map_err(|_| "storage_dir_invalid")?;
    if !meta.is_dir() {
        return Err("storage_dir_invalid".into());
    }
    // Verify target is writable before copying any user data.
    let probe = target.join(format!(
        ".nami-write-probe-{}",
        uuid::Uuid::new_v4().simple()
    ));
    fs::write(&probe, b"ok").map_err(|_| "storage_dir_unwritable")?;
    let _ = fs::remove_file(&probe);

    if target.join(DB_FILENAME).exists()
        || target.join("resources").join("clipboard-images").exists()
        || target.join("resources").join("clipboard-blobs").exists()
    {
        return Err("storage_dir_not_empty".into());
    }
    Ok(target)
}

fn copy_clipboard_resource_trees(
    source_root: &Path,
    target_root: &Path,
    touched_target: &mut bool,
    skip_existing: bool,
    ignore_not_found: bool,
) -> Result<(), String> {
    for subdir in ["clipboard-images", "clipboard-blobs"] {
        let source = source_root.join("resources").join(subdir);
        let target = target_root.join("resources").join(subdir);
        copy_images_tree_with(
            &source,
            &target,
            touched_target,
            skip_existing,
            ignore_not_found,
        )?;
    }
    Ok(())
}

fn copy_images_tree_with(
    source_images: &Path,
    target_images: &Path,
    touched_target: &mut bool,
    skip_existing: bool,
    ignore_not_found: bool,
) -> Result<(), String> {
    match fs::symlink_metadata(source_images) {
        Ok(meta) if meta.is_dir() => (),
        Ok(_) => return Err("storage_path".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("storage_unavailable".into()),
    }
    *touched_target = true;
    copy_dir_recursive_with(
        source_images,
        target_images,
        skip_existing,
        ignore_not_found,
    )?;
    if let Some(resources_dir) = target_images.parent() {
        sync_dir(resources_dir, "storage_migrate_failed")?;
    }
    Ok(())
}

fn copy_dir_recursive_with(
    source: &Path,
    target: &Path,
    skip_existing: bool,
    ignore_not_found: bool,
) -> Result<(), String> {
    fs::create_dir_all(target).map_err(|_| "storage_migrate_failed")?;
    let entries = match fs::read_dir(source) {
        Ok(entries) => entries,
        Err(error) if ignore_not_found && error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(());
        }
        Err(_) => return Err("storage_migrate_failed".into()),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if ignore_not_found && error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(_) => return Err("storage_migrate_failed".into()),
        };
        let src_path = entry.path();
        let meta = match fs::symlink_metadata(&src_path) {
            Ok(meta) => meta,
            Err(error) if ignore_not_found && error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(_) => return Err("storage_migrate_failed".into()),
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let dst_path = target.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_recursive_with(&src_path, &dst_path, skip_existing, ignore_not_found)?;
        } else if meta.is_file() {
            if skip_existing
                && fs::symlink_metadata(&dst_path)
                    .ok()
                    .is_some_and(|dst_meta| dst_meta.is_file() && dst_meta.len() == meta.len())
            {
                continue;
            }
            // Verify the source file is readable before attempting a zero-copy same-volume
            // hard link so unreadable files still abort migration cleanly instead of migrating
            // broken permissions into the target directory.
            match fs::File::open(&src_path) {
                Ok(_) => (),
                Err(error) if ignore_not_found && error.kind() == std::io::ErrorKind::NotFound => {
                    continue;
                }
                Err(_) => return Err("storage_migrate_failed".into()),
            }
            // Content-addressed immutable blobs/images can be zero-copy hard-linked on the same
            // filesystem; cross-volume migrations transparently fall back to copy + fsync.
            match fs::hard_link(&src_path, &dst_path) {
                Ok(()) => continue,
                Err(error)
                    if error.kind() == std::io::ErrorKind::AlreadyExists && skip_existing =>
                {
                    continue;
                }
                Err(error) if ignore_not_found && error.kind() == std::io::ErrorKind::NotFound => {
                    continue;
                }
                Err(_) => {
                    let _ = fs::remove_file(&dst_path);
                }
            }
            match fs::copy(&src_path, &dst_path) {
                Ok(_) => (),
                Err(error) if ignore_not_found && error.kind() == std::io::ErrorKind::NotFound => {
                    let _ = fs::remove_file(&dst_path);
                    continue;
                }
                Err(_) => return Err("storage_migrate_failed".into()),
            }
            sync_file(&dst_path, "storage_migrate_failed")?;
        }
    }
    sync_dir(target, "storage_migrate_failed")?;
    Ok(())
}

fn cleanup_target_rollback(target: &Path, temp_db: &Path, copied_images: bool) {
    let _ = fs::remove_file(temp_db);
    remove_db_files(target);
    if copied_images {
        let images = target.join("resources").join("clipboard-images");
        let _ = fs::remove_dir_all(&images);
        let blobs = target.join("resources").join("clipboard-blobs");
        let _ = fs::remove_dir_all(&blobs);
        remove_dir_if_empty(&target.join("resources"));
    }
}

fn stage_migrated_source_trash(source: &Path) -> Vec<PathBuf> {
    let tag = uuid::Uuid::new_v4().simple().to_string();
    let mut trash_paths = Vec::new();
    for name in [
        DB_FILENAME.to_owned(),
        format!("{DB_FILENAME}-wal"),
        format!("{DB_FILENAME}-shm"),
    ] {
        let path = source.join(&name);
        if fs::symlink_metadata(&path).is_ok() {
            let trash = source.join(format!("{name}.migrated-trash-{tag}"));
            if fs::rename(&path, &trash).is_ok() {
                trash_paths.push(trash);
            } else {
                let _ = fs::remove_file(&path);
            }
        }
    }
    let resources = source.join("resources");
    for subdir in ["clipboard-images", "clipboard-blobs"] {
        let dir = resources.join(subdir);
        if fs::symlink_metadata(&dir)
            .ok()
            .is_some_and(|meta| meta.is_dir())
        {
            let trash = source.join(format!("{subdir}.migrated-trash-{tag}"));
            if fs::rename(&dir, &trash).is_ok() {
                trash_paths.push(trash);
            } else {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }
    remove_dir_if_empty(&resources);
    trash_paths
}

fn remove_migrated_trash_paths(trash_paths: Vec<PathBuf>) {
    for trash in trash_paths {
        remove_non_symlink_path(&trash);
    }
}

#[cfg(test)]
pub(crate) fn cleanup_migrated_source(source: &Path) {
    let trash_paths = stage_migrated_source_trash(source);
    remove_migrated_trash_paths(trash_paths);
}

#[cfg(test)]
fn migrate_database_and_images_with_hook<F>(
    db: &HistoryDatabase,
    source_dir: &Path,
    target_dir: &Path,
    default_dir: &Path,
    forbidden_roots: &[PathBuf],
    post_rename_hook: F,
) -> Result<(HistoryDatabase, PathBuf), String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    let target = validate_migration_target(source_dir, target_dir, forbidden_roots)?;
    let temp_db = target.join(format!(
        ".nami-migrate-{}.sqlite3",
        uuid::Uuid::new_v4().simple()
    ));
    let mut copied_images = false;
    let outcome = (|| -> Result<HistoryDatabase, String> {
        db.vacuum_into(&temp_db)?;
        copy_clipboard_resource_trees(source_dir, &target, &mut copied_images, false, false)?;
        let target_db_path = target.join(DB_FILENAME);
        fs::rename(&temp_db, &target_db_path).map_err(|_| "storage_migrate_failed")?;
        sync_dir(&target, "storage_migrate_failed")?;
        post_rename_hook(&target_db_path)?;
        let new_db = HistoryDatabase::open(&target_db_path)?;
        new_db.quick_check()?;
        let custom = (!same_directory(&target, default_dir)).then_some(target.as_path());
        persist_custom_data_dir(default_dir, custom)?;
        Ok(new_db)
    })();
    match outcome {
        Ok(new_db) => Ok((new_db, target)),
        Err(error) => {
            cleanup_target_rollback(&target, &temp_db, copied_images);
            Err(error)
        }
    }
}

#[cfg(test)]
pub(crate) fn migrate_database_and_images(
    db: &HistoryDatabase,
    source_dir: &Path,
    target_dir: &Path,
    default_dir: &Path,
    forbidden_roots: &[PathBuf],
) -> Result<(HistoryDatabase, PathBuf), String> {
    migrate_database_and_images_with_hook(
        db,
        source_dir,
        target_dir,
        default_dir,
        forbidden_roots,
        |_| Ok(()),
    )
}

fn build_location_info(app: &AppHandle) -> Result<StorageLocationInfo, String> {
    let default_dir = default_data_dir(app)?;
    let active_dir = active_data_dir(app)?;
    let log_dir = app
        .path()
        .app_log_dir()
        .map_err(|_| "storage_unavailable")?;
    let is_custom = !same_directory(&active_dir, &default_dir);
    Ok(StorageLocationInfo {
        data_dir: active_dir.to_string_lossy().into_owned(),
        default_data_dir: default_dir.to_string_lossy().into_owned(),
        is_custom_data_dir: is_custom,
        log_dir: log_dir.to_string_lossy().into_owned(),
    })
}

struct SpeculativeMigrationDb {
    ro_conn: rusqlite::Connection,
    pre_version: i64,
    db: HistoryDatabase,
}

fn sqlite_data_version(conn: &rusqlite::Connection) -> Option<i64> {
    conn.pragma_query_value(None, "data_version", |row| row.get(0))
        .ok()
}

fn prepare_speculative_migration_db(
    source_dir: &Path,
    target: &Path,
    temp_db: &Path,
) -> Option<SpeculativeMigrationDb> {
    let source_db_path = source_dir.join(DB_FILENAME);
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let ro_conn = rusqlite::Connection::open_with_flags(&source_db_path, flags).ok()?;
    let pre_version = sqlite_data_version(&ro_conn)?;
    let temp_str = temp_db.to_str()?;
    let _ = fs::remove_file(temp_db);
    let target_db_path = target.join(DB_FILENAME);
    if ro_conn.execute("VACUUM INTO ?1", [temp_str]).is_err()
        || sqlite_data_version(&ro_conn) != Some(pre_version)
        || sync_file(temp_db, "storage_migrate_failed").is_err()
        || fs::rename(temp_db, &target_db_path).is_err()
    {
        let _ = fs::remove_file(temp_db);
        return None;
    }
    if sync_dir(target, "storage_migrate_failed").is_err() {
        let _ = fs::remove_file(&target_db_path);
        return None;
    }
    let Ok(db) = HistoryDatabase::open(&target_db_path) else {
        remove_db_files(target);
        return None;
    };
    if db.quick_check().is_err() {
        drop(db);
        remove_db_files(target);
        return None;
    }
    Some(SpeculativeMigrationDb {
        ro_conn,
        pre_version,
        db,
    })
}

async fn perform_data_dir_migration(
    app: &AppHandle,
    target_dir: PathBuf,
) -> Result<StorageLocationInfo, String> {
    let _task_guard = crate::StorageTaskGuard::new(app);
    let mut forbidden = Vec::new();
    if let Ok(cache) = app.path().app_cache_dir() {
        forbidden.push(cache);
    }
    if let Ok(log) = app.path().app_log_dir() {
        forbidden.push(log);
    }
    let state = app.state::<AppState>();
    // Hold backup_image_gate.lock_migration() (NOT clipboard_writes) while copying images and
    // speculatively snapshotting SQLite so live clipboard capture is never blocked during slow I/O.
    let mut migration_guard = crate::backup_runtime::AppBackupMigrationGuard::acquire(
        app,
        std::sync::Arc::clone(&state.backup_image_gate),
    )
    .await;
    let default_dir = default_data_dir(app)?;
    let source_dir = active_data_dir(app)?;
    if let Some(error) = nami::lock_or_recover(&state.storage_error).clone() {
        return Err(error);
    }

    let source_for_precopy = source_dir.clone();
    let target_for_precopy = target_dir.clone();
    let forbidden_for_precopy = forbidden.clone();
    let temp_db = format!(".nami-migrate-{}.sqlite3", uuid::Uuid::new_v4().simple());
    let temp_db_name = temp_db.clone();
    let (canonical_target, mut copied_images, speculative) =
        tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
            let target = validate_migration_target(
                &source_for_precopy,
                &target_for_precopy,
                &forbidden_for_precopy,
            )?;
            let temp_db_path = target.join(&temp_db_name);
            // Open ro_conn and capture pre_version + speculative DB snapshot BEFORE
            // copy_images_tree_with starts, so any commit during image copy advances
            // PRAGMA data_version and forces the locked delta-copy + VACUUM INTO fallback.
            let speculative =
                prepare_speculative_migration_db(&source_for_precopy, &target, &temp_db_path);
            let mut copied_images = false;
            if let Err(err) = copy_clipboard_resource_trees(
                &source_for_precopy,
                &target,
                &mut copied_images,
                false,
                true,
            ) {
                drop(speculative);
                cleanup_target_rollback(&target, &temp_db_path, copied_images);
                return Err(err);
            }
            Ok((target, copied_images, speculative))
        })
        .await
        .map_err(|_| "storage_worker")??;

    // Acquire clipboard_writes ONLY for the atomic freshness check / delta / pointer & handle swap.
    let write_guard = state.clipboard_writes.lock().await;
    let app_clone = app.clone();
    let source_for_worker = source_dir.clone();
    let default_for_worker = default_dir.clone();
    let target_for_worker = canonical_target.clone();
    let (trash_paths, new_groups) = tauri::async_runtime::spawn_blocking(
        move || -> Result<(Vec<PathBuf>, Vec<nami::clipboard::BookmarkGroup>), String> {
            let state = app_clone.state::<AppState>();
            let temp_db_path = target_for_worker.join(&temp_db);
            if let Some(error) = nami::lock_or_recover(&state.storage_error).clone() {
                drop(speculative);
                cleanup_target_rollback(&target_for_worker, &temp_db_path, copied_images);
                return Err(error);
            }
            let mut db_guard = nami::lock_or_recover(&state.database);
            let Some(db) = db_guard.as_ref() else {
                drop(speculative);
                cleanup_target_rollback(&target_for_worker, &temp_db_path, copied_images);
                return Err("storage_unavailable".to_owned());
            };
            let custom = (!same_directory(&target_for_worker, &default_for_worker))
                .then_some(target_for_worker.as_path());

            let fast_path_db = match speculative {
                Some(spec) if sqlite_data_version(&spec.ro_conn) == Some(spec.pre_version) => {
                    drop(spec.ro_conn);
                    Some(spec.db)
                }
                other => {
                    drop(other);
                    let _ = fs::remove_file(&temp_db_path);
                    remove_db_files(&target_for_worker);
                    None
                }
            };

            let new_db = match fast_path_db {
                Some(new_db) => new_db,
                None => {
                    let outcome = (|| -> Result<HistoryDatabase, String> {
                        copy_clipboard_resource_trees(
                            &source_for_worker,
                            &target_for_worker,
                            &mut copied_images,
                            true,
                            false,
                        )?;
                        db.vacuum_into(&temp_db_path)?;
                        let target_db_path = target_for_worker.join(DB_FILENAME);
                        fs::rename(&temp_db_path, &target_db_path)
                            .map_err(|_| "storage_migrate_failed")?;
                        sync_dir(&target_for_worker, "storage_migrate_failed")?;
                        let new_db = HistoryDatabase::open(&target_db_path)?;
                        new_db.quick_check()?;
                        Ok(new_db)
                    })();
                    match outcome {
                        Ok(new_db) => new_db,
                        Err(error) => {
                            cleanup_target_rollback(
                                &target_for_worker,
                                &temp_db_path,
                                copied_images,
                            );
                            return Err(error);
                        }
                    }
                }
            };

            if let Err(error) = persist_custom_data_dir(&default_for_worker, custom) {
                drop(new_db);
                cleanup_target_rollback(&target_for_worker, &temp_db_path, copied_images);
                return Err(error);
            }

            // Close the old WAL read-only connection before swapping so the source directory
            // holds no open `-shm`/`-wal` descriptors when staging migrated trash.
            let mut ro_guard = nami::lock_or_recover(&state.read_database);
            *ro_guard = None;
            let new_groups = new_db.bookmark_groups().unwrap_or_default();
            *db_guard = Some(new_db);
            *ro_guard = HistoryDatabase::open_read_only(&target_for_worker.join(DB_FILENAME)).ok();
            drop(ro_guard);
            drop(db_guard);
            crate::media::clear_runtime_media_caches();
            *nami::lock_or_recover(&state.data_dir) = Some(target_for_worker);
            state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
            Ok((stage_migrated_source_trash(&source_for_worker), new_groups))
        },
    )
    .await
    .map_err(|_| "storage_worker")??;

    // Release clipboard_writes and migration_guard BEFORE deleting *.migrated-trash-* files.
    drop(write_guard);
    migration_guard.release();

    if !trash_paths.is_empty() {
        let _ =
            tauri::async_runtime::spawn_blocking(move || remove_migrated_trash_paths(trash_paths))
                .await;
    }

    let _ = clipboard_runtime::sync_bookmark_groups(app, new_groups);
    let _ = clipboard_runtime::changed_immediate(app);
    crate::tray_menu::refresh_disk_usage(app, 0);
    build_location_info(app)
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

#[tauri::command]
pub async fn storage_data_dir_pick(
    window: Webview,
    app: AppHandle,
) -> Result<Option<StorageLocationInfo>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().storage_locations {
        return Err("platform_unavailable".into());
    }
    let current = active_data_dir(&app)?;
    let parent = window.window();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    on_main(&app, move |_| {
        platform::pick_storage_directory(&parent, &current, move |result| {
            let _ = sender.send(result);
        })
    })
    .await??;
    let Some(selected) = receiver.await.map_err(|_| "storage_dialog_failed")?? else {
        return Ok(None);
    };
    let info = perform_data_dir_migration(&app, selected).await?;
    Ok(Some(info))
}

#[tauri::command]
pub async fn storage_data_dir_reset(
    window: Webview,
    app: AppHandle,
) -> Result<StorageLocationInfo, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().storage_locations {
        return Err("platform_unavailable".into());
    }
    let default_dir = default_data_dir(&app)?;
    let current = active_data_dir(&app)?;
    if same_directory(&current, &default_dir) {
        let _ = persist_custom_data_dir(&default_dir, None);
        return build_location_info(&app);
    }
    perform_data_dir_migration(&app, default_dir).await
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
    let app_for_trash = app.clone();
    let (staging_removed, trash_removed) = tauri::async_runtime::spawn_blocking(move || {
        let staging = cache_root_for_staging.map_or(0, |cache_root| {
            crate::backup_runtime::cleanup_stale_backup_staging(
                &cache_root,
                Some(AUTO_CACHE_STAGING_MAX_AGE),
            )
            .0
        });
        let trash = cleanup_stale_migrated_trash(&app_for_trash, AUTO_CACHE_STAGING_MAX_AGE).0;
        (staging, trash)
    })
    .await
    .unwrap_or((0, 0));
    let current_rev = state.clipboard_revision.load(Ordering::SeqCst);
    let dirty = state.cache_cleanup_dirty.swap(false, Ordering::SeqCst);
    let link_preview_dirty = crate::link_preview::take_cache_dirty();
    let last_rev = state.cache_cleanup_revision.load(Ordering::SeqCst);
    if !dirty && last_rev == current_rev {
        let mut refreshed = staging_removed > 0 || trash_removed > 0;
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
        || trash_removed > 0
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
    use nami::clipboard::{self, ClipboardRecord};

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
    fn resolves_default_and_custom_pointer_roundtrip() {
        let root = TempRoot::new("pointer");
        let default_dir = root.0.join("default");
        let custom_dir = root.0.join("custom");
        fs::create_dir_all(&default_dir).unwrap();
        fs::create_dir_all(&custom_dir).unwrap();

        assert_eq!(resolve_startup_data_dir(&default_dir), default_dir);
        persist_custom_data_dir(&default_dir, Some(&custom_dir)).unwrap();
        assert_eq!(resolve_startup_data_dir(&default_dir), custom_dir);

        persist_custom_data_dir(&default_dir, None).unwrap();
        assert_eq!(resolve_startup_data_dir(&default_dir), default_dir);
    }

    #[test]
    fn migrates_database_and_images_and_rejects_nested_or_non_empty_targets() {
        let root = TempRoot::new("migrate");
        let default_dir = root.0.join("default");
        let custom_dir = root.0.join("custom");
        let cache_dir = root.0.join("cache");
        fs::create_dir_all(&default_dir).unwrap();
        fs::create_dir_all(&custom_dir).unwrap();
        fs::create_dir_all(&cache_dir).unwrap();

        let mut db = HistoryDatabase::open(&default_dir.join(DB_FILENAME)).unwrap();
        let img_root = default_dir.join("resources").join("clipboard-images");
        let png = b"\x89PNG\r\n\x1a\nmigration-test-payload";
        let rel = clipboard::store_image(&img_root, png, "png").unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "rec-img-1".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-11-27T00:00:00Z".into(),
            is_favorite: true,
            is_pinned: false,
            source_app: None,
            image_path: Some(rel.clone()),
            fingerprint: clipboard::fingerprint("image", png),
        })
        .unwrap();

        // Reject same, nested, and forbidden targets.
        let nested = default_dir.join("sub");
        assert_eq!(
            validate_migration_target(&default_dir, &default_dir, std::slice::from_ref(&cache_dir))
                .unwrap_err(),
            "storage_dir_same"
        );
        assert_eq!(
            validate_migration_target(&default_dir, &nested, std::slice::from_ref(&cache_dir))
                .unwrap_err(),
            "storage_dir_nested"
        );
        assert_eq!(
            validate_migration_target(&default_dir, &cache_dir, std::slice::from_ref(&cache_dir))
                .unwrap_err(),
            "storage_dir_invalid"
        );

        // Migrate default -> custom.
        let (migrated_db, canonical_target) = migrate_database_and_images(
            &db,
            &default_dir,
            &custom_dir,
            &default_dir,
            std::slice::from_ref(&cache_dir),
        )
        .unwrap();
        drop(db);
        cleanup_migrated_source(&default_dir);

        assert_eq!(resolve_startup_data_dir(&default_dir), canonical_target);
        assert!(!default_dir.join(DB_FILENAME).exists());
        assert!(canonical_target.join(DB_FILENAME).exists());
        let restored = clipboard::read_image(
            &canonical_target.join("resources").join("clipboard-images"),
            &rel,
        )
        .unwrap();
        assert_eq!(restored, png);
        let rec = migrated_db.clipboard_record("rec-img-1").unwrap();
        assert!(rec.is_favorite);

        // Reject migrating into a directory that already has nami.sqlite3.
        let occupied = root.0.join("occupied");
        fs::create_dir_all(&occupied).unwrap();
        fs::write(occupied.join(DB_FILENAME), b"existing").unwrap();
        assert_eq!(
            migrate_database_and_images(
                &migrated_db,
                &canonical_target,
                &occupied,
                &default_dir,
                std::slice::from_ref(&cache_dir),
            )
            .err()
            .as_deref(),
            Some("storage_dir_not_empty")
        );

        // Migrate back custom -> default (reset).
        let (reset_db, reset_target) = migrate_database_and_images(
            &migrated_db,
            &canonical_target,
            &default_dir,
            &default_dir,
            &[cache_dir],
        )
        .unwrap();
        drop(migrated_db);
        cleanup_migrated_source(&canonical_target);

        assert_eq!(resolve_startup_data_dir(&default_dir), default_dir);
        assert!(!default_dir.join(LOCATION_POINTER_FILE).exists());
        assert!(reset_target.join(DB_FILENAME).exists());
        assert!(reset_db.clipboard_record("rec-img-1").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn mid_copy_image_failure_cleans_partial_directory_and_allows_retry() {
        use std::os::unix::fs::PermissionsExt;

        let root = TempRoot::new("migrate-retry");
        let default_dir = root.0.join("default");
        let target_dir = root.0.join("target");
        fs::create_dir_all(&default_dir).unwrap();
        fs::create_dir_all(&target_dir).unwrap();

        let db = HistoryDatabase::open(&default_dir.join(DB_FILENAME)).unwrap();
        let img_root = default_dir.join("resources").join("clipboard-images");
        let first = clipboard::store_image(&img_root, b"\x89PNG\r\n\x1a\nfirst", "png").unwrap();
        let second = clipboard::store_image(&img_root, b"\x89PNG\r\n\x1a\nsecond", "png").unwrap();
        let blocked_file = img_root.join(&second);
        fs::set_permissions(&blocked_file, fs::Permissions::from_mode(0o000)).unwrap();

        let failed = migrate_database_and_images(&db, &default_dir, &target_dir, &default_dir, &[]);
        // Restore permissions immediately so TempRoot drop and retry work cleanly.
        fs::set_permissions(&blocked_file, fs::Permissions::from_mode(0o644)).unwrap();

        assert_eq!(failed.err().as_deref(), Some("storage_migrate_failed"));
        assert!(!target_dir
            .join("resources")
            .join("clipboard-images")
            .exists());
        assert!(!target_dir.join(DB_FILENAME).exists());

        // Retrying migration to the exact same target must succeed rather than failing with storage_dir_not_empty.
        let (migrated_db, canonical) =
            migrate_database_and_images(&db, &default_dir, &target_dir, &default_dir, &[]).unwrap();
        drop(db);
        assert!(canonical
            .join("resources")
            .join("clipboard-images")
            .join(&first)
            .exists());
        assert!(canonical
            .join("resources")
            .join("clipboard-images")
            .join(&second)
            .exists());
        drop(migrated_db);
    }

    #[test]
    fn quick_check_failure_rejects_migration_rolls_back_target_and_preserves_source() {
        let root = TempRoot::new("quick-check-fail");
        let default_dir = root.0.join("default");
        let target_dir = root.0.join("target");
        fs::create_dir_all(&default_dir).unwrap();
        fs::create_dir_all(&target_dir).unwrap();

        let mut db = HistoryDatabase::open(&default_dir.join(DB_FILENAME)).unwrap();
        let img_root = default_dir.join("resources").join("clipboard-images");
        let png = b"\x89PNG\r\n\x1a\nsource-must-remain-intact";
        let rel = clipboard::store_image(&img_root, png, "png").unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "rec-keep-1".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-12-04T00:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(rel.clone()),
            fingerprint: clipboard::fingerprint("image", png),
        })
        .unwrap();

        let failed = migrate_database_and_images_with_hook(
            &db,
            &default_dir,
            &target_dir,
            &default_dir,
            &[],
            |target_db_path| {
                // Inject an integrity violation after rename so HistoryDatabase::open succeeds
                // and PRAGMA quick_check catches the corruption before pointer persistence.
                let conn = rusqlite::Connection::open(target_db_path).unwrap();
                conn.execute_batch(
                    "PRAGMA ignore_check_constraints = ON;
                     UPDATE clipboard_records SET text_subtype = 'invalid_subtype' WHERE id = 'rec-keep-1';",
                )
                .unwrap();
                Ok(())
            },
        );

        assert_eq!(failed.err().as_deref(), Some("storage_corrupt"));
        // Pointer must NOT be written, target artifacts must be rolled back, and source stays untouched.
        assert!(!default_dir.join(LOCATION_POINTER_FILE).exists());
        assert_eq!(resolve_startup_data_dir(&default_dir), default_dir);
        assert!(!target_dir.join(DB_FILENAME).exists());
        assert!(!target_dir
            .join("resources")
            .join("clipboard-images")
            .exists());
        assert!(default_dir.join(DB_FILENAME).exists());
        assert_eq!(clipboard::read_image(&img_root, &rel).unwrap(), png);
        assert_eq!(db.clipboard_record("rec-keep-1").unwrap().id, "rec-keep-1");
    }

    #[test]
    fn resolve_startup_data_dir_cleans_leftover_migrated_trash_safely() {
        let root = TempRoot::new("trash-cleanup");
        let default_dir = root.0.join("default");
        let custom_dir = root.0.join("custom");
        fs::create_dir_all(&default_dir).unwrap();
        fs::create_dir_all(&custom_dir).unwrap();

        persist_custom_data_dir(&default_dir, Some(&custom_dir)).unwrap();

        let default_trash_file = default_dir.join("nami.sqlite3.migrated-trash-111");
        let default_trash_dir = default_dir.join("clipboard-images.migrated-trash-111");
        let default_res_trash_dir = default_dir
            .join("resources")
            .join("clipboard-images.migrated-trash-222");
        let keep_file = default_dir.join("keep.txt");
        fs::write(&default_trash_file, b"stale-db").unwrap();
        fs::create_dir_all(&default_trash_dir).unwrap();
        fs::write(default_trash_dir.join("a.png"), b"stale-img").unwrap();
        fs::create_dir_all(&default_res_trash_dir).unwrap();
        fs::write(default_res_trash_dir.join("b.png"), b"stale-img-2").unwrap();
        fs::write(&keep_file, b"keep").unwrap();

        let custom_trash_file = custom_dir.join("nami.sqlite3-wal.migrated-trash-333");
        let custom_keep_db = custom_dir.join(DB_FILENAME);
        fs::write(&custom_trash_file, b"stale-wal").unwrap();
        fs::write(&custom_keep_db, b"active-db").unwrap();

        let resolved = resolve_startup_data_dir(&default_dir);
        assert_eq!(resolved, custom_dir);
        assert!(!default_trash_file.exists());
        assert!(!default_trash_dir.exists());
        assert!(!default_res_trash_dir.exists());
        assert!(!default_dir.join("resources").exists());
        assert!(!custom_trash_file.exists());
        assert!(keep_file.exists());
        assert!(custom_keep_db.exists());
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

        // Permission restriction failure must propagate as Err("storage_dir_invalid"), not be swallowed.
        let err = ensure_private_dir_with(&target, |_| {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        })
        .unwrap_err();
        assert_eq!(err, "storage_dir_invalid");

        // Symlinked leaf must be rejected as storage_dir_invalid.
        let link = root.0.join("link-dir");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(
            ensure_private_dir(&link).unwrap_err(),
            "storage_dir_invalid"
        );
    }

    #[test]
    fn speculative_migration_detects_concurrent_wal_write_and_preserves_new_records() {
        let root = TempRoot::new("speculative-mig");
        let default_dir = root.0.join("default");
        let target_dir = root.0.join("target");
        fs::create_dir_all(&default_dir).unwrap();
        fs::create_dir_all(&target_dir).unwrap();

        let mut db = HistoryDatabase::open(&default_dir.join(DB_FILENAME)).unwrap();
        let img_root = default_dir.join("resources").join("clipboard-images");
        let png1 = b"\x89PNG\r\n\x1a\nfirst-image";
        let rel1 = clipboard::store_image(&img_root, png1, "png").unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "rec-1".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-12-04T01:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(rel1.clone()),
            fingerprint: clipboard::fingerprint("image", png1),
        })
        .unwrap();

        // Phase 1: capture pre_version + speculative DB snapshot BEFORE off-lock precopy begins,
        // and simulate a concurrent write + new image file committed during precopy (e.g. into
        // an already-scanned bucket) before the locked swap.
        let target = validate_migration_target(&default_dir, &target_dir, &[]).unwrap();
        let temp_db = target.join(".nami-migrate-spec.sqlite3");
        let spec = prepare_speculative_migration_db(&default_dir, &target, &temp_db)
            .expect("speculative snapshot should succeed in WAL mode");
        assert_eq!(
            sqlite_data_version(&spec.ro_conn),
            Some(spec.pre_version),
            "data_version must stay unchanged when no write happens"
        );

        let mut copied_images = false;
        let target_images = target.join("resources").join("clipboard-images");
        copy_images_tree_with(&img_root, &target_images, &mut copied_images, false, true).unwrap();
        assert!(copied_images);

        // Concurrent write + new image saved into source AFTER speculative snapshot and precopy
        // scanned the existing buckets, BEFORE acquiring clipboard_writes.
        let png2 = b"\x89PNG\r\n\x1a\nsecond-image-during-copy";
        let rel2 = clipboard::store_image(&img_root, png2, "png").unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "rec-2".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-12-04T01:01:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(rel2.clone()),
            fingerprint: clipboard::fingerprint("image", png2),
        })
        .unwrap();

        assert_ne!(
            sqlite_data_version(&spec.ro_conn),
            Some(spec.pre_version),
            "PRAGMA data_version must detect concurrent write from live DB"
        );
        drop(spec);

        // Fallback delta-copy + VACUUM INTO captures rec-2 and rel2 cleanly.
        let _ = fs::remove_file(target.join(DB_FILENAME));
        let _ = fs::remove_file(target.join(format!("{DB_FILENAME}-wal")));
        let _ = fs::remove_file(target.join(format!("{DB_FILENAME}-shm")));
        copy_images_tree_with(&img_root, &target_images, &mut copied_images, true, false).unwrap();
        db.vacuum_into(&temp_db).unwrap();
        fs::rename(&temp_db, target.join(DB_FILENAME)).unwrap();
        sync_dir(&target, "storage_migrate_failed").unwrap();
        let new_db = HistoryDatabase::open(&target.join(DB_FILENAME)).unwrap();
        new_db.quick_check().unwrap();
        assert!(new_db.clipboard_record("rec-1").is_ok());
        assert!(new_db.clipboard_record("rec-2").is_ok());
        assert_eq!(clipboard::read_image(&target_images, &rel1).unwrap(), png1);
        assert_eq!(clipboard::read_image(&target_images, &rel2).unwrap(), png2);

        drop(db);
        let trash = stage_migrated_source_trash(&default_dir);
        assert!(!default_dir.join(DB_FILENAME).exists());
        assert!(!img_root.exists());
        remove_migrated_trash_paths(trash);
        assert!(!default_dir.join("resources").exists());
        drop(new_db);
    }

    #[test]
    fn speculative_migration_detects_write_between_pre_version_open_and_vacuum_into() {
        let root = TempRoot::new("speculative-toctou");
        let default_dir = root.0.join("default");
        let target_dir = root.0.join("target");
        fs::create_dir_all(&default_dir).unwrap();
        fs::create_dir_all(&target_dir).unwrap();

        let mut db = HistoryDatabase::open(&default_dir.join(DB_FILENAME)).unwrap();
        let img_root = default_dir.join("resources").join("clipboard-images");
        let png1 = b"\x89PNG\r\n\x1a\ntoic-first";
        let rel1 = clipboard::store_image(&img_root, png1, "png").unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "toctou-1".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-12-04T02:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(rel1.clone()),
            fingerprint: clipboard::fingerprint("image", png1),
        })
        .unwrap();

        let target = validate_migration_target(&default_dir, &target_dir, &[]).unwrap();
        let target_images = target.join("resources").join("clipboard-images");

        // Open ro_conn and read pre_version BEFORE copy_images_tree_with starts.
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let ro_conn =
            rusqlite::Connection::open_with_flags(default_dir.join(DB_FILENAME), flags).unwrap();
        let pre_version = sqlite_data_version(&ro_conn).unwrap();

        // Precopy scans existing bucket(s) and finishes copying rel1.
        let mut copied_images = false;
        copy_images_tree_with(&img_root, &target_images, &mut copied_images, false, true).unwrap();
        assert!(copied_images);

        // Concurrent capture writes rel2 into source and commits DB row AFTER precopy scanned
        // source_images and BEFORE VACUUM INTO runs.
        let png2 = b"\x89PNG\r\n\x1a\ntoic-race-second";
        let rel2 = clipboard::store_image(&img_root, png2, "png").unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "toctou-2".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-12-04T02:01:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(rel2.clone()),
            fingerprint: clipboard::fingerprint("image", png2),
        })
        .unwrap();

        // Even if VACUUM INTO ran now on ro_conn, pre_version != data_version MUST catch the race!
        let temp_db = target.join(".nami-migrate-toctou.sqlite3");
        ro_conn
            .execute("VACUUM INTO ?1", [temp_db.to_str().unwrap()])
            .unwrap();
        assert_ne!(
            sqlite_data_version(&ro_conn),
            Some(pre_version),
            "ro_conn opened before copy_images_tree_with must detect concurrent commit before VACUUM INTO"
        );
        drop(ro_conn);

        // Locked delta path copies rel2 and produces a complete target DB + image tree.
        let _ = fs::remove_file(&temp_db);
        copy_images_tree_with(&img_root, &target_images, &mut copied_images, true, false).unwrap();
        db.vacuum_into(&temp_db).unwrap();
        fs::rename(&temp_db, target.join(DB_FILENAME)).unwrap();
        sync_dir(&target, "storage_migrate_failed").unwrap();
        let new_db = HistoryDatabase::open(&target.join(DB_FILENAME)).unwrap();
        new_db.quick_check().unwrap();
        assert!(new_db.clipboard_record("toctou-2").is_ok());
        assert_eq!(clipboard::read_image(&target_images, &rel1).unwrap(), png1);
        assert_eq!(clipboard::read_image(&target_images, &rel2).unwrap(), png2);
    }

    #[test]
    fn migrated_trash_accounting_and_age_filtered_cleanup_reclaim_exact_bytes() {
        let root = TempRoot::new("migrated-trash-bytes");
        let dir = root.0.join("data");
        let resources = dir.join("resources");
        fs::create_dir_all(&resources).unwrap();

        let trash_file = dir.join("nami.sqlite3.migrated-trash-111");
        fs::write(&trash_file, vec![b'a'; 1200]).unwrap();

        let trash_dir = dir.join("clipboard-images.migrated-trash-222");
        fs::create_dir_all(trash_dir.join("origin").join("ab")).unwrap();
        fs::write(
            trash_dir.join("origin").join("ab").join("sample.png"),
            vec![b'b'; 3400],
        )
        .unwrap();

        let nested_trash = resources.join("clipboard-blobs.migrated-trash-333");
        fs::create_dir_all(&nested_trash).unwrap();
        fs::write(nested_trash.join("blob.bin"), vec![b'c'; 560]).unwrap();

        // Live file must never be counted or removed.
        let live_file = dir.join("nami.sqlite3");
        fs::write(&live_file, vec![b'z'; 900]).unwrap();

        // Symlinked trash entry must be ignored for both accounting and deletion.
        #[cfg(unix)]
        {
            let external = root.0.join("external.txt");
            fs::write(&external, vec![b'x'; 777]).unwrap();
            std::os::unix::fs::symlink(&external, dir.join("link.migrated-trash-444")).unwrap();
        }

        let expected = 1200 + 3400 + 560;
        assert_eq!(migrated_trash_bytes_in(&dir), expected);

        // Fresh entries within the grace window are skipped by age-filtered background cleanup.
        let (skipped_count, skipped_bytes) =
            cleanup_migrated_trash_in_with_age(&dir, Some(Duration::from_secs(600)));
        assert_eq!((skipped_count, skipped_bytes), (0, 0));
        assert_eq!(migrated_trash_bytes_in(&dir), expected);

        // Immediate cleanup (min_age = None) removes all real trash entries and reports exact bytes.
        let (removed_count, removed_bytes) = cleanup_migrated_trash_in_with_age(&dir, None);
        assert_eq!(removed_count, 3);
        assert_eq!(removed_bytes, expected);
        assert_eq!(migrated_trash_bytes_in(&dir), 0);
        assert!(live_file.exists());
        #[cfg(unix)]
        assert!(root.0.join("external.txt").exists());
    }
}
