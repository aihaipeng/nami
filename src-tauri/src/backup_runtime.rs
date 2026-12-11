use crate::{
    clipboard_preferences, clipboard_runtime,
    commands::{authorize, on_main},
    load_clipboard_shortcut, parse_show_in_menu_bar, parse_ui_locale, platform,
    sync_global_shortcuts, AppState,
};
use nami::{
    clipboard::RecordingTypes,
    database::{self, BackupImportMode, BackupImportReport, BackupSummary},
    model::{AppearanceMode, WindowPositionMode},
    translation,
};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{atomic::Ordering, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager, Webview};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};
use zeroize::Zeroizing;

const IMPORT_CONFIRM_TTL: Duration = Duration::from_secs(300);

static ACTIVE_STAGING_FILES: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

fn active_staging_files() -> &'static Mutex<HashSet<PathBuf>> {
    ACTIVE_STAGING_FILES.get_or_init(|| Mutex::new(HashSet::new()))
}

struct StagingFileGuard(PathBuf);

impl StagingFileGuard {
    fn register(path: PathBuf) -> Self {
        nami::lock_or_recover(active_staging_files()).insert(path.clone());
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagingFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut sidecar = self.0.as_os_str().to_os_string();
            sidecar.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(sidecar));
        }
        nami::lock_or_recover(active_staging_files()).remove(&self.0);
    }
}

fn ensure_backup_staging_dir(cache_dir: &Path) -> Result<PathBuf, String> {
    if std::fs::symlink_metadata(cache_dir)
        .ok()
        .is_some_and(|meta| meta.file_type().is_symlink())
    {
        return Err("storage_unavailable".into());
    }
    let dir = cache_dir.join("backup-staging");
    if std::fs::symlink_metadata(&dir)
        .ok()
        .is_some_and(|meta| meta.file_type().is_symlink())
    {
        return Err("storage_dir_invalid".into());
    }
    std::fs::create_dir_all(&dir).map_err(|_| "storage_unavailable")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| "storage_dir_invalid")?;
    }
    Ok(dir)
}

fn is_active_staging_entry(path: &Path, active: &HashSet<PathBuf>) -> bool {
    if active.contains(path) {
        return true;
    }
    if let Some(raw) = path.to_str() {
        for suffix in ["-wal", "-shm", "-journal"] {
            if let Some(base) = raw.strip_suffix(suffix) {
                if active.contains(Path::new(base)) {
                    return true;
                }
            }
        }
    }
    false
}

fn entry_regular_bytes(path: &Path, depth: usize) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() || depth >= 8 {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        total = total.saturating_add(entry_regular_bytes(&entry.path(), depth + 1));
    }
    total
}

fn entry_meets_min_age(meta: &std::fs::Metadata, min_age: Option<Duration>) -> bool {
    let Some(min_age) = min_age.filter(|d| !d.is_zero()) else {
        return true;
    };
    let now = std::time::SystemTime::now();
    meta.modified()
        .ok()
        .and_then(|modified| now.duration_since(modified).ok())
        .is_some_and(|age| age >= min_age)
}

pub(crate) fn stale_backup_staging_bytes(cache_dir: &Path) -> u64 {
    let staging_dir = cache_dir.join("backup-staging");
    let Ok(dir_meta) = std::fs::symlink_metadata(&staging_dir) else {
        return 0;
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(&staging_dir) else {
        return 0;
    };
    let active = nami::lock_or_recover(active_staging_files()).clone();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if is_active_staging_entry(&path, &active) {
            continue;
        }
        total = total.saturating_add(entry_regular_bytes(&path, 0));
    }
    total
}

fn cleanup_stale_staging_files_in(staging_dir: &Path, min_age: Option<Duration>) -> (usize, u64) {
    let Ok(dir_meta) = std::fs::symlink_metadata(staging_dir) else {
        return (0, 0);
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return (0, 0);
    }
    let Ok(entries) = std::fs::read_dir(staging_dir) else {
        return (0, 0);
    };
    let active = nami::lock_or_recover(active_staging_files()).clone();
    let mut removed = 0usize;
    let mut bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if is_active_staging_entry(&path, &active) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_symlink() && !entry_meets_min_age(&meta, min_age) {
            continue;
        }
        let size = entry_regular_bytes(&path, 0);
        let ok = if meta.file_type().is_symlink() {
            std::fs::remove_file(&path).is_ok()
        } else if meta.is_dir() {
            std::fs::remove_dir_all(&path).is_ok()
        } else if meta.is_file() {
            std::fs::remove_file(&path).is_ok()
        } else {
            false
        };
        if ok {
            removed += 1;
            bytes = bytes.saturating_add(size);
        }
    }
    (removed, bytes)
}

pub(crate) fn cleanup_stale_backup_staging(
    cache_dir: &Path,
    min_age: Option<Duration>,
) -> (usize, u64) {
    cleanup_stale_staging_files_in(&cache_dir.join("backup-staging"), min_age)
}

fn cleanup_stale_staging_files(staging_dir: &Path) {
    let _ = cleanup_stale_staging_files_in(staging_dir, None);
}

fn prepare_app_staging_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let cache_dir = app
        .path()
        .app_cache_dir()
        .map_err(|_| "storage_unavailable")?;
    let staging_dir = ensure_backup_staging_dir(&cache_dir)?;
    cleanup_stale_staging_files(&staging_dir);
    Ok(staging_dir)
}

#[derive(Default)]
struct BackupImageGateState {
    active_exports: usize,
    active_migrations: usize,
    deferred_pending_deletions: bool,
    deferred_orphan_cleanup: bool,
}

impl BackupImageGateState {
    fn is_pinned(&self) -> bool {
        self.active_exports > 0 || self.active_migrations > 0
    }

    fn take_deferred_if_unpinned(&mut self) -> DeferredImageCleanup {
        if self.is_pinned() {
            DeferredImageCleanup::default()
        } else {
            DeferredImageCleanup {
                pending_deletions: std::mem::take(&mut self.deferred_pending_deletions),
                orphan_cleanup: std::mem::take(&mut self.deferred_orphan_cleanup),
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeferredImageCleanup {
    pub(crate) pending_deletions: bool,
    pub(crate) orphan_cleanup: bool,
}

impl DeferredImageCleanup {
    pub(crate) fn any(self) -> bool {
        self.pending_deletions || self.orphan_cleanup
    }
}

/// Coordinates off-lock backup image streaming and restoration against concurrent physical image
/// deletions and storage-directory migrations without holding `clipboard_writes`.
///
/// Lock order: `migration_lock` -> `clipboard_writes` -> `database`.
/// `state` is a leaf mutex never held across `.await` or I/O.
#[derive(Default)]
pub(crate) struct BackupImageGate {
    migration_lock: Arc<RwLock<()>>,
    state: Mutex<BackupImageGateState>,
}

pub(crate) struct BackupImageReadGuard {
    gate: Arc<BackupImageGate>,
    read_guard: Option<OwnedRwLockReadGuard<()>>,
}

pub(crate) struct BackupImageMigrationGuard {
    gate: Arc<BackupImageGate>,
    write_guard: Option<OwnedRwLockWriteGuard<()>>,
}

impl BackupImageGate {
    pub(crate) async fn acquire_export(self: &Arc<Self>) -> BackupImageReadGuard {
        let read_guard = self.migration_lock.clone().read_owned().await;
        nami::lock_or_recover(&self.state).active_exports += 1;
        BackupImageReadGuard {
            gate: Arc::clone(self),
            read_guard: Some(read_guard),
        }
    }

    pub(crate) async fn lock_migration(self: &Arc<Self>) -> BackupImageMigrationGuard {
        let write_guard = self.migration_lock.clone().write_owned().await;
        nami::lock_or_recover(&self.state).active_migrations += 1;
        BackupImageMigrationGuard {
            gate: Arc::clone(self),
            write_guard: Some(write_guard),
        }
    }

    pub(crate) fn defer_pending_deletion_if_exporting(&self) -> bool {
        let mut state = nami::lock_or_recover(&self.state);
        if state.is_pinned() {
            state.deferred_pending_deletions = true;
            true
        } else {
            false
        }
    }

    pub(crate) fn defer_orphan_cleanup_if_exporting(&self) -> bool {
        let mut state = nami::lock_or_recover(&self.state);
        if state.is_pinned() {
            state.deferred_orphan_cleanup = true;
            true
        } else {
            false
        }
    }

    pub(crate) fn rearm_deferred_if_exporting(&self, deferred: DeferredImageCleanup) -> bool {
        let mut state = nami::lock_or_recover(&self.state);
        if state.is_pinned() {
            state.deferred_pending_deletions |= deferred.pending_deletions;
            state.deferred_orphan_cleanup |= deferred.orphan_cleanup;
            true
        } else {
            false
        }
    }
}

impl BackupImageReadGuard {
    pub(crate) fn release(&mut self) -> DeferredImageCleanup {
        let Some(read_guard) = self.read_guard.take() else {
            return DeferredImageCleanup::default();
        };
        let deferred = {
            let mut state = nami::lock_or_recover(&self.gate.state);
            state.active_exports = state.active_exports.saturating_sub(1);
            state.take_deferred_if_unpinned()
        };
        drop(read_guard);
        deferred
    }
}

impl Drop for BackupImageReadGuard {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

impl BackupImageMigrationGuard {
    pub(crate) fn release(&mut self) -> DeferredImageCleanup {
        let Some(write_guard) = self.write_guard.take() else {
            return DeferredImageCleanup::default();
        };
        let deferred = {
            let mut state = nami::lock_or_recover(&self.gate.state);
            state.active_migrations = state.active_migrations.saturating_sub(1);
            state.take_deferred_if_unpinned()
        };
        drop(write_guard);
        deferred
    }
}

impl Drop for BackupImageMigrationGuard {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

struct AppBackupImageGuard {
    app: AppHandle,
    guard: BackupImageReadGuard,
}

impl AppBackupImageGuard {
    async fn acquire(app: &AppHandle, gate: Arc<BackupImageGate>) -> Self {
        let guard = gate.acquire_export().await;
        Self {
            app: app.clone(),
            guard,
        }
    }
}

impl Drop for AppBackupImageGuard {
    fn drop(&mut self) {
        let deferred = self.guard.release();
        spawn_deferred_image_cleanup(self.app.clone(), deferred);
    }
}

pub(crate) struct AppBackupMigrationGuard {
    app: AppHandle,
    guard: BackupImageMigrationGuard,
}

impl AppBackupMigrationGuard {
    pub(crate) async fn acquire(app: &AppHandle, gate: Arc<BackupImageGate>) -> Self {
        let guard = gate.lock_migration().await;
        Self {
            app: app.clone(),
            guard,
        }
    }

    pub(crate) fn release(&mut self) {
        let deferred = self.guard.release();
        spawn_deferred_image_cleanup(self.app.clone(), deferred);
    }
}

impl Drop for AppBackupMigrationGuard {
    fn drop(&mut self) {
        self.release();
    }
}

fn spawn_deferred_image_cleanup(app: AppHandle, deferred: DeferredImageCleanup) {
    if !deferred.any() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let _write = state.clipboard_writes.lock().await;
        if state
            .backup_image_gate
            .rearm_deferred_if_exporting(deferred)
        {
            if deferred.orphan_cleanup {
                state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
            }
            return;
        }
        if deferred.orphan_cleanup {
            state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
            crate::storage_location::run_auto_cache_cleanup_locked(&app).await;
            return;
        }
        if deferred.pending_deletions {
            let result = match clipboard_runtime::image_root(&app) {
                Ok(root) => {
                    clipboard_preferences::retry_image_deletions_detailed_locked(&app, root).await
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(outcome) if outcome.failed => {
                    eprintln!("Nami clipboard maintenance: clipboard_cleanup_failed")
                }
                Err(error) => eprintln!("Nami clipboard maintenance: {error}"),
                Ok(outcome) if !outcome.deferred && outcome.unlinked > 0 => {
                    crate::tray_menu::refresh_disk_usage(&app, 0);
                }
                Ok(_) => (),
            }
        }
    });
}

#[derive(Clone)]
pub(crate) struct PendingBackupImport {
    token: String,
    path: PathBuf,
    file_size: u64,
    modified: Option<SystemTime>,
    encrypted: bool,
    created_at: Instant,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupImportPreview {
    pub token: String,
    pub file_name: String,
    pub encrypted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<BackupSummary>,
}

fn validate_export_destination(app_data: &Path, destination: &Path) -> Result<PathBuf, String> {
    let app_data = app_data.canonicalize().map_err(|_| "storage_unavailable")?;
    let parent = destination.parent().ok_or("backup_export_failed")?;
    let parent = parent.canonicalize().map_err(|_| "backup_export_failed")?;
    if parent.starts_with(&app_data) {
        return Err("backup_inside_data_dir".into());
    }
    let file_name = destination.file_name().ok_or("backup_export_failed")?;
    let resolved = parent.join(file_name);
    match resolved.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => (),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        _ => return Err("backup_export_failed".into()),
    }
    Ok(resolved)
}

fn atomic_publish_file(staging: &Path, destination: &Path) -> Result<(), String> {
    let parent = destination.parent().ok_or("backup_export_failed")?;
    let temp = parent.join(format!(
        ".nami-backup-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let copy_result = (|| -> Result<(), String> {
        let mut src = std::fs::File::open(staging).map_err(|_| "backup_export_failed")?;
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|_| "backup_export_failed")?;
        std::io::copy(&mut src, &mut dst).map_err(|_| "backup_export_failed")?;
        dst.sync_all().map_err(|_| "backup_export_failed")?;
        std::fs::rename(&temp, destination).map_err(|_| "backup_export_failed")?;
        Ok(())
    })();
    if copy_result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    copy_result
}

#[tauri::command]
pub async fn backup_export(
    window: Webview,
    app: AppHandle,
    password: Option<String>,
) -> Result<Option<BackupSummary>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().local_backup {
        return Err("platform_unavailable".into());
    }
    let password = password
        .filter(|value| !value.is_empty())
        .map(Zeroizing::new);
    if password
        .as_ref()
        .is_some_and(|value| value.len() > database::MAX_BACKUP_PASSWORD_BYTES)
    {
        return Err("invalid_argument".into());
    }
    let _ = crate::storage_location::active_data_dir(&app)?;
    let parent = window.window();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    on_main(&app, move |_| {
        platform::pick_backup_save_path(&parent, move |result| {
            let _ = sender.send(result);
        })
    })
    .await??;
    let Some(destination) = receiver.await.map_err(|_| "backup_dialog_failed")?? else {
        return Ok(None);
    };

    let _task_guard = crate::StorageTaskGuard::new(&app);
    let app_for_staging = app.clone();
    let staging_dir =
        tauri::async_runtime::spawn_blocking(move || prepare_app_staging_dir(&app_for_staging))
            .await
            .map_err(|_| "storage_worker")??;
    let staging = StagingFileGuard::register(staging_dir.join(format!(
        "nami-backup-staging-{}.namibak",
        uuid::Uuid::new_v4().simple()
    )));

    // Pin the image tree against concurrent physical deletions and storage migrations BEFORE
    // acquiring clipboard_writes. Hold clipboard_writes and the database lock ONLY for the SQLite
    // VACUUM INTO snapshot, then release clipboard_writes before streaming images and encrypting.
    let state = app.state::<AppState>();
    let image_read_guard =
        AppBackupImageGuard::acquire(&app, Arc::clone(&state.backup_image_gate)).await;
    let (resolved_dest, image_root) = {
        let _clipboard_lock = state.clipboard_writes.lock().await;
        let app_data = crate::storage_location::active_data_dir(&app)?;
        let resolved_dest = validate_export_destination(&app_data, &destination)?;
        let image_root = clipboard_runtime::image_root(&app)?;
        let staging_for_db = staging.path().to_path_buf();
        clipboard_runtime::database(&app, move |db| db.snapshot_for_backup(&staging_for_db))
            .await?;
        (resolved_dest, image_root)
    };

    let summary = tauri::async_runtime::spawn_blocking(move || -> Result<BackupSummary, String> {
        let staging = staging;
        // Drop image_read_guard immediately after finalize_backup_snapshot so PBKDF2/AES
        // encryption and disk publish never delay pending deletions or storage migrations.
        let mut summary = {
            let _image_guard = image_read_guard;
            database::finalize_backup_snapshot(staging.path(), &image_root)?
        };
        if let Some(password) = password {
            let encrypted_staging = StagingFileGuard::register(staging_dir.join(format!(
                "nami-backup-enc-{}.namibak",
                uuid::Uuid::new_v4().simple()
            )));
            let size =
                database::encrypt_backup_file(staging.path(), encrypted_staging.path(), &password)?;
            atomic_publish_file(encrypted_staging.path(), &resolved_dest)?;
            summary.file_size = size;
        } else {
            atomic_publish_file(staging.path(), &resolved_dest)?;
        }
        Ok(summary)
    })
    .await
    .map_err(|_| "storage_worker")??;

    Ok(Some(summary))
}

#[tauri::command]
pub async fn backup_import_pick(
    window: Webview,
    app: AppHandle,
) -> Result<Option<BackupImportPreview>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().local_backup {
        return Err("platform_unavailable".into());
    }
    let app_data = crate::storage_location::active_data_dir(&app)?;
    let parent = window.window();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    on_main(&app, move |_| {
        platform::pick_backup_open_path(&parent, move |result| {
            let _ = sender.send(result);
        })
    })
    .await??;
    let Some(selected) = receiver.await.map_err(|_| "backup_dialog_failed")?? else {
        return Ok(None);
    };

    let app_for_inspect = app.clone();
    let inspected = tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        let _ = prepare_app_staging_dir(&app_for_inspect);
        let app_data = app_data.canonicalize().map_err(|_| "storage_unavailable")?;
        let canonical = selected.canonicalize().map_err(|_| "backup_invalid")?;
        if canonical.starts_with(&app_data) {
            return Err("backup_inside_data_dir".into());
        }
        let meta = std::fs::symlink_metadata(&canonical).map_err(|_| "backup_invalid")?;
        if !meta.is_file() {
            return Err("backup_invalid".into());
        }
        let encrypted = database::is_encrypted_backup(&canonical)?;
        let summary = if encrypted {
            None
        } else {
            Some(database::inspect_backup(&canonical)?)
        };
        let file_name = canonical
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "backup.namibak".into());
        Ok((
            canonical,
            meta.len(),
            meta.modified().ok(),
            file_name,
            encrypted,
            summary,
        ))
    })
    .await
    .map_err(|_| "storage_worker")??;

    let (canonical, file_size, modified, file_name, encrypted, summary) = inspected;
    let token = uuid::Uuid::new_v4().to_string();
    *nami::lock_or_recover(&app.state::<AppState>().pending_backup_import) =
        Some(PendingBackupImport {
            token: token.clone(),
            path: canonical,
            file_size,
            modified,
            encrypted,
            created_at: Instant::now(),
        });
    Ok(Some(BackupImportPreview {
        token,
        file_name,
        encrypted,
        summary,
    }))
}

#[tauri::command]
pub async fn backup_import_unlock(
    window: Webview,
    app: AppHandle,
    token: String,
    password: String,
) -> Result<BackupSummary, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().local_backup {
        return Err("platform_unavailable".into());
    }
    let password = Zeroizing::new(password);
    if password.is_empty() {
        return Err("backup_password_required".into());
    }
    if password.len() > database::MAX_BACKUP_PASSWORD_BYTES {
        return Err("backup_wrong_password".into());
    }
    let pending = {
        let state = app.state::<AppState>();
        let slot = nami::lock_or_recover(&state.pending_backup_import);
        valid_pending_slot(&slot, &token)?.clone()
    };
    if !pending.encrypted {
        return Err("invalid_argument".into());
    }

    let app_for_unlock = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<BackupSummary, String> {
        let staging_dir = prepare_app_staging_dir(&app_for_unlock)?;
        let current_len = ensure_backup_meta_unchanged(&pending)?;
        if !database::is_encrypted_backup(&pending.path)? {
            return Err("backup_invalid".into());
        }
        let staging = StagingFileGuard::register(staging_dir.join(format!(
            "nami-backup-inspect-{}.sqlite3",
            uuid::Uuid::new_v4().simple()
        )));
        database::decrypt_backup_file(&pending.path, staging.path(), &password)?;
        let mut summary = database::inspect_backup(staging.path())?;
        summary.file_size = current_len;
        Ok(summary)
    })
    .await
    .map_err(|_| "storage_worker")?
}

fn valid_pending_slot<'a>(
    slot: &'a Option<PendingBackupImport>,
    token: &str,
) -> Result<&'a PendingBackupImport, String> {
    let Some(pending) = slot.as_ref() else {
        return Err("backup_token_expired".into());
    };
    if pending.token != token || pending.created_at.elapsed() > IMPORT_CONFIRM_TTL {
        return Err("backup_token_expired".into());
    }
    Ok(pending)
}

fn ensure_backup_meta_unchanged(pending: &PendingBackupImport) -> Result<u64, String> {
    let current_meta = std::fs::symlink_metadata(&pending.path).map_err(|_| "backup_invalid")?;
    if !current_meta.is_file()
        || current_meta.len() != pending.file_size
        || current_meta.modified().ok() != pending.modified
    {
        return Err("backup_changed".into());
    }
    Ok(current_meta.len())
}

fn validate_pending_import(
    slot: &Mutex<Option<PendingBackupImport>>,
    token: &str,
    password: Option<&str>,
) -> Result<PendingBackupImport, String> {
    let slot = nami::lock_or_recover(slot);
    let pending = valid_pending_slot(&slot, token)?;
    if pending.encrypted && password.is_none_or(str::is_empty) {
        return Err("backup_password_required".into());
    }
    Ok(pending.clone())
}

fn consume_pending_import(
    slot: &Mutex<Option<PendingBackupImport>>,
    token: &str,
) -> Result<PendingBackupImport, String> {
    let mut slot = nami::lock_or_recover(slot);
    valid_pending_slot(&slot, token)?;
    slot.take().ok_or_else(|| "backup_token_expired".into())
}

fn prepare_import_from_pending(
    pending: &PendingBackupImport,
    password: Option<&str>,
    staging_dir: &Path,
) -> Result<(database::PreparedBackupImport, Option<StagingFileGuard>), String> {
    ensure_backup_meta_unchanged(pending)?;
    if database::is_encrypted_backup(&pending.path)? {
        let pwd = password
            .filter(|value| !value.is_empty())
            .ok_or("backup_password_required")?;
        let staging = StagingFileGuard::register(staging_dir.join(format!(
            "nami-backup-import-{}.sqlite3",
            uuid::Uuid::new_v4().simple()
        )));
        database::decrypt_backup_file(&pending.path, staging.path(), pwd)?;
        let prepared = database::prepare_backup_import(staging.path(), None)?;
        Ok((prepared, Some(staging)))
    } else {
        let prepared = database::prepare_backup_import(&pending.path, None)?;
        Ok((prepared, None))
    }
}

#[tauri::command]
pub async fn backup_import_apply(
    window: Webview,
    app: AppHandle,
    token: String,
    mode: BackupImportMode,
    password: Option<String>,
) -> Result<BackupImportReport, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().local_backup {
        return Err("platform_unavailable".into());
    }
    let password = password
        .filter(|value| !value.is_empty())
        .map(Zeroizing::new);
    let pending = validate_pending_import(
        &app.state::<AppState>().pending_backup_import,
        &token,
        password.as_deref().map(String::as_str),
    )?;

    let _task_guard = crate::StorageTaskGuard::new(&app);
    let app_for_prepare = app.clone();

    // Run PBKDF2/AES decryption (into private 0700 backup-staging), PRAGMA quick_check, and
    // SHA-256 image validation completely outside clipboard_writes, shortcut_writes, and the live
    // SQLite mutex without touching the live image root. Keep the pending token intact until
    // password verification and backup preparation succeed so wrong-password attempts can retry.
    let (prepared, decrypted_staging) =
        tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
            let staging_dir = prepare_app_staging_dir(&app_for_prepare)?;
            prepare_import_from_pending(
                &pending,
                password.as_deref().map(String::as_str),
                &staging_dir,
            )
        })
        .await
        .map_err(|_| "storage_worker")??;

    let state = app.state::<AppState>();
    consume_pending_import(&state.pending_backup_import, &token)?;
    let pre_import_clipboard_version = state.clipboard_version.load(Ordering::SeqCst);

    // Pin the image tree via backup_image_gate BEFORE restoring images so storage migration and
    // orphan/pending-deletion cleanups defer cleanly while clipboard_writes remains unlocked for
    // live clipboard capture during multi-hundred-MB image restoration.
    let mut migration_guard =
        AppBackupMigrationGuard::acquire(&app, Arc::clone(&state.backup_image_gate)).await;
    let image_root = clipboard_runtime::image_root(&app)?;
    let image_root_for_restore = image_root.clone();
    let prepared = tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
        let mut prepared = prepared;
        prepared.restore_images(&image_root_for_restore)?;
        Ok(prepared)
    })
    .await
    .map_err(|_| "storage_worker")??;

    let _clipboard_lock = state.clipboard_writes.lock().await;
    let _shortcut_lock = state.shortcut_writes.lock().await;

    let primary_modifier = platform::capabilities().primary_modifier;

    let (report, reloaded_groups, reloaded_prefs) = clipboard_runtime::database(&app, move |db| {
        let report = db.commit_prepared_backup_import(prepared, mode)?;
        let groups = db.bookmark_groups()?;
        drop(decrypted_staging);
        let reloaded = if mode == BackupImportMode::Replace {
            let ui_locale = parse_ui_locale(db.preference("ui_locale")?.as_deref());
            let show_in_menu_bar =
                parse_show_in_menu_bar(db.preference("show_in_menu_bar")?.as_deref());
            let appearance = AppearanceMode::parse(db.preference("appearance")?.as_deref());
            let theme = nami::theme::ThemeId::parse(db.preference("theme")?.as_deref());
            let window_position_mode =
                WindowPositionMode::parse(db.preference("window_position_mode")?.as_deref());
            let capture = db.clipboard_capture_enabled()?;
            let mut preferences = translation::Preferences::from_store(
                |key| db.preference(key).ok().flatten(),
                primary_modifier,
            );
            let recording_types = db
                .preference("clipboard_recording_types")?
                .and_then(|value| serde_json::from_str::<RecordingTypes>(&value).ok())
                .unwrap_or_default();
            let mut clipboard_options = clipboard_preferences::ClipboardOptions::load(db)?;
            let mut clipboard_shortcut = load_clipboard_shortcut(db, &preferences.shortcuts)?;
            nami::shortcuts::upgrade_legacy_translate_defaults(
                &mut clipboard_options.record_shortcuts,
                &mut preferences.shortcuts,
                clipboard_shortcut.binding.as_ref(),
            );
            nami::shortcuts::upgrade_legacy_pin_defaults(
                &mut clipboard_options.record_shortcuts,
                &mut preferences.shortcuts,
                clipboard_shortcut.binding.as_ref(),
            );
            nami::shortcuts::reconcile_fixed_shortcut_collisions(
                &mut clipboard_options.record_shortcuts,
                &mut preferences.shortcuts,
                &mut clipboard_shortcut.binding,
            );
            Some((
                ui_locale,
                show_in_menu_bar,
                appearance,
                theme,
                window_position_mode,
                capture,
                preferences,
                recording_types,
                clipboard_options,
                clipboard_shortcut,
            ))
        } else {
            None
        };
        Ok((report, groups, reloaded))
    })
    .await?;

    let _ = clipboard_runtime::sync_bookmark_groups(&app, reloaded_groups);
    let _ = clipboard_runtime::changed_immediate(&app);

    if let Some((
        ui_locale,
        show_in_menu_bar,
        appearance,
        theme,
        window_position_mode,
        capture,
        preferences,
        recording_types,
        clipboard_options,
        clipboard_shortcut,
    )) = reloaded_prefs
    {
        let capture_active = capture && platform::capabilities().clipboard_write;
        let show_in_menu_bar = show_in_menu_bar || !platform::capabilities().menu_bar_toggle;
        let controls = clipboard_options.controls();
        let restored_binding = clipboard_shortcut.binding.clone();
        let restored_enabled = clipboard_shortcut.enabled;
        *nami::lock_or_recover(&state.locale) = ui_locale.clone();
        state
            .show_in_menu_bar
            .store(show_in_menu_bar, Ordering::SeqCst);
        *nami::lock_or_recover(&state.appearance) = appearance;
        *nami::lock_or_recover(&state.theme) = theme;
        *nami::lock_or_recover(&state.window_position_mode) = window_position_mode;
        *nami::lock_or_recover(&state.translation_engine) = preferences.engine.clone();
        *nami::lock_or_recover(&state.translation_preferences) = preferences.clone();
        *nami::lock_or_recover(&state.clipboard_recording_types) = recording_types;
        *nami::lock_or_recover(&state.clipboard_options) = clipboard_options;
        *nami::lock_or_recover(&state.clipboard_shortcut) = clipboard_shortcut;
        state
            .clipboard_enabled
            .store(capture_active, Ordering::SeqCst);
        if state.clipboard_version.load(Ordering::SeqCst) != pre_import_clipboard_version {
            // Live capture recorded an item while Replace import was restoring images off-lock;
            // reset the acknowledged pasteboard changeCount so clipboard_runtime re-captures it.
            state.clipboard_version.store(-1, Ordering::SeqCst);
        }
        state.image_index_epoch.fetch_add(1, Ordering::SeqCst);
        state.verified_image_cache.clear();
        crate::media::clear_runtime_media_caches();
        crate::clipboard_text::clear_image_text_cache();
        crate::media::remove_file_thumbs(&app);

        let sync_app = app.clone();
        let _ = on_main(&app, move |_| {
            platform::apply_app_appearance(appearance);
            platform::apply_app_theme(theme);
            crate::windows::sync_theme(&sync_app);
            crate::windows::sync_settings_background(&sync_app);
            sync_global_shortcuts(&sync_app);
            crate::tray_menu::sync(&sync_app);
            let _ = crate::tray_menu::set_visible(&sync_app, show_in_menu_bar);
            crate::windows::sync_settings_title(&sync_app);
        })
        .await;

        let binding_payload = serde_json::json!({
            "binding": restored_binding,
            "enabled": restored_enabled,
            "shortcutErrors": nami::lock_or_recover(&state.shortcut_errors).clone(),
        });

        for label in crate::ALL_WEBVIEWS {
            if let Some(view) = app.get_webview(label) {
                let _ = view.emit("locale_changed", &ui_locale);
                let _ = view.emit("show_in_menu_bar_changed", show_in_menu_bar);
                let _ = view.emit("appearance_changed", appearance);
                let _ = view.emit("theme_changed", theme);
                let _ = view.emit("window_position_mode_changed", window_position_mode);
                let _ = view.emit("translation_preferences_changed", &preferences);
                let _ = view.emit("translation_engine_changed", &preferences.engine);
                let _ = view.emit("clipboard_capture_changed", capture_active);
                let _ = view.emit("clipboard_controls_changed", &controls);
                let _ = view.emit("clipboard_binding_changed", &binding_payload);
                if *label == "settings" {
                    let _ = view.emit("clipboard_recording_types_changed", recording_types);
                }
            }
        }

        migration_guard.release();
        let _ = clipboard_preferences::retry_image_deletions_locked(&app, image_root).await;
    } else {
        migration_guard.release();
    }
    crate::tray_menu::refresh_disk_usage(&app, 0);

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_destination_rejects_app_data_and_symlinks() {
        let root =
            std::env::temp_dir().join(format!("nami-backup-dest-test-{}", uuid::Uuid::new_v4()));
        let app_data = root.join("app_data");
        let outside = root.join("outside");
        std::fs::create_dir_all(&app_data).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let inside_dest = app_data.join("inside.namibak");
        assert_eq!(
            validate_export_destination(&app_data, &inside_dest).unwrap_err(),
            "backup_inside_data_dir"
        );

        let valid_dest = outside.join("valid.namibak");
        assert!(validate_export_destination(&app_data, &valid_dest).is_ok());

        #[cfg(unix)]
        {
            let target = outside.join("real.namibak");
            std::fs::write(&target, b"data").unwrap();
            let link = outside.join("link.namibak");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert_eq!(
                validate_export_destination(&app_data, &link).unwrap_err(),
                "backup_export_failed"
            );
        }

        let _ = std::fs::remove_dir_all(root);
    }

    fn sample_png() -> Vec<u8> {
        vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08,
            0xD7, 0x63, 0xF8, 0xFF, 0xFF, 0x3F, 0x00, 0x05, 0xFE, 0x02, 0xFE, 0xDC, 0xCC, 0x59,
            0xE7, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
        ]
    }

    fn image_record(id: &str, rel_path: &str, bytes: &[u8]) -> nami::clipboard::ClipboardRecord {
        nami::clipboard::ClipboardRecord {
            id: id.into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-12-01T00:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(rel_path.into()),
            fingerprint: nami::clipboard::fingerprint("image", bytes),
        }
    }

    #[tokio::test]
    async fn backup_export_gate_defers_concurrent_image_deletion_and_drains_after_finalize() {
        let root =
            std::env::temp_dir().join(format!("nami-backup-delete-race-{}", uuid::Uuid::new_v4()));
        let image_root = root.join("resources").join("clipboard-images");
        let dst_images = root.join("dst_images");
        std::fs::create_dir_all(&image_root).unwrap();
        std::fs::create_dir_all(&dst_images).unwrap();

        let mut db = database::HistoryDatabase::open(&root.join("nami.sqlite3")).unwrap();
        let png = sample_png();
        let rel_img = nami::clipboard::store_image(&image_root, &png, "png").unwrap();
        db.clipboard_insert(&image_record("race-img-1", &rel_img, &png))
            .unwrap();

        let gate = Arc::new(BackupImageGate::default());
        let clipboard_writes = Arc::new(tokio::sync::Mutex::new(()));
        let staging = database::TempFileGuard(root.join("staging.namibak"));

        // Phase 1: Pin image tree, take clipboard_writes only for VACUUM INTO, then release it.
        let mut export_guard = gate.acquire_export().await;
        {
            let _write = clipboard_writes.lock().await;
            db.snapshot_for_backup(&staging.0).unwrap();
        }

        // Concurrent delete + auto cache cleanup arrive after clipboard_writes is released.
        {
            let _write = clipboard_writes
                .try_lock()
                .expect("clipboard_writes must remain unlocked during image streaming");
            db.clipboard_update("race-img-1", "delete").unwrap();
            assert!(gate.defer_pending_deletion_if_exporting());
            assert!(gate.defer_orphan_cleanup_if_exporting());
            // Physical file stays intact while finalize_backup_snapshot streams from image_root.
            assert!(image_root.join(&rel_img).exists());
        }

        // Phase 2: Stream images lock-free and verify SQLite + image blob remain consistent.
        let summary = database::finalize_backup_snapshot(&staging.0, &image_root).unwrap();
        assert_eq!(summary.clipboard_count, 1);
        assert_eq!(summary.image_count, 1);

        let deferred = export_guard.release();
        assert_eq!(
            deferred,
            DeferredImageCleanup {
                pending_deletions: true,
                orphan_cleanup: true,
            }
        );

        // Exported backup restores the image intact even though the live record was deleted mid-export.
        let mut restored_db = database::HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        let report = restored_db
            .import_backup(&staging.0, &dst_images, BackupImportMode::Replace)
            .unwrap();
        assert_eq!(report.imported_clipboard, 1);
        assert_eq!(report.restored_images, 1);
        assert_eq!(
            nami::clipboard::read_image(&dst_images, &rel_img).unwrap(),
            png
        );

        // Phase 3: Post-export drain physically deletes the deferred pending image.
        assert!(!gate.defer_pending_deletion_if_exporting());
        assert!(!gate.defer_orphan_cleanup_if_exporting());
        let pending = db.pending_clipboard_image_deletions().unwrap();
        assert_eq!(pending.len(), 1);
        let (complete, failed) = database::unlink_pending_clipboard_images(&image_root, pending);
        assert!(!failed);
        db.acknowledge_clipboard_image_deletions(&complete).unwrap();
        assert!(!image_root.join(&rel_img).exists());
        assert!(db.pending_clipboard_image_deletions().unwrap().is_empty());

        drop(db);
        drop(restored_db);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn backup_export_gate_defers_storage_migration_without_blocking_clipboard_writes() {
        let root =
            std::env::temp_dir().join(format!("nami-backup-migrate-race-{}", uuid::Uuid::new_v4()));
        let default_dir = root.join("default");
        let target_dir = root.join("target");
        let dst_images = root.join("dst_images");
        let image_root = default_dir.join("resources").join("clipboard-images");
        std::fs::create_dir_all(&image_root).unwrap();
        std::fs::create_dir_all(&target_dir).unwrap();
        std::fs::create_dir_all(&dst_images).unwrap();

        let db_cell = Arc::new(Mutex::new(Some(
            database::HistoryDatabase::open(&default_dir.join("nami.sqlite3")).unwrap(),
        )));
        let png = sample_png();
        let rel_img = nami::clipboard::store_image(&image_root, &png, "png").unwrap();
        db_cell
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .clipboard_insert(&image_record("migrate-img-1", &rel_img, &png))
            .unwrap();

        let gate = Arc::new(BackupImageGate::default());
        let clipboard_writes = Arc::new(tokio::sync::Mutex::new(()));
        let staging = database::TempFileGuard(root.join("staging.namibak"));

        // Phase 1: Export takes read guard, snapshots DB under clipboard_writes, releases clipboard_writes.
        let mut export_guard = gate.acquire_export().await;
        {
            let _write = clipboard_writes.lock().await;
            db_cell
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .snapshot_for_backup(&staging.0)
                .unwrap();
        }

        // Concurrent storage directory migration starts while export is about to stream images.
        let gate_for_mig = Arc::clone(&gate);
        let writes_for_mig = Arc::clone(&clipboard_writes);
        let db_for_mig = Arc::clone(&db_cell);
        let src_for_mig = default_dir.clone();
        let dst_for_mig = target_dir.clone();
        let mig_started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mig_started_clone = Arc::clone(&mig_started);
        let migration_task = tokio::spawn(async move {
            mig_started_clone.store(true, Ordering::SeqCst);
            let _mig_guard = gate_for_mig.lock_migration().await;
            let _write = writes_for_mig.lock().await;
            let mut db_slot = db_for_mig.lock().unwrap();
            let (new_db, canonical_target) = crate::storage_location::migrate_database_and_images(
                db_slot.as_ref().unwrap(),
                &src_for_mig,
                &dst_for_mig,
                &src_for_mig,
                &[],
            )
            .unwrap();
            *db_slot = Some(new_db);
            drop(db_slot);
            crate::storage_location::cleanup_migrated_source(&src_for_mig);
            canonical_target
        });

        // Give migration_task time to block on gate.lock_migration().
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(mig_started.load(Ordering::SeqCst));
        assert!(!migration_task.is_finished());
        // clipboard_writes is still unlocked while export streams images and migration waits.
        assert!(clipboard_writes.try_lock().is_ok());
        assert!(image_root.join(&rel_img).exists());

        // Phase 2: finalize_backup_snapshot reads the un-relocated source image tree cleanly.
        let summary = database::finalize_backup_snapshot(&staging.0, &image_root).unwrap();
        assert_eq!(summary.clipboard_count, 1);
        assert_eq!(summary.image_count, 1);

        // Release guard BEFORE encryption/publish so migration proceeds immediately.
        let deferred = export_guard.release();
        assert!(!deferred.any());

        let canonical_target = migration_task.await.unwrap();
        assert!(!image_root.exists());
        assert_eq!(
            nami::clipboard::read_image(
                &canonical_target.join("resources").join("clipboard-images"),
                &rel_img
            )
            .unwrap(),
            png
        );

        let mut restored_db = database::HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        let report = restored_db
            .import_backup(&staging.0, &dst_images, BackupImportMode::Replace)
            .unwrap();
        assert_eq!(report.imported_clipboard, 1);
        assert_eq!(report.restored_images, 1);
        assert_eq!(
            nami::clipboard::read_image(&dst_images, &rel_img).unwrap(),
            png
        );

        db_cell.lock().unwrap().take();
        drop(restored_db);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn backup_export_gate_overlapping_exports_drain_only_after_last_release() {
        let gate = Arc::new(BackupImageGate::default());
        let mut first = gate.acquire_export().await;
        let mut second = gate.acquire_export().await;

        assert!(gate.defer_pending_deletion_if_exporting());
        // First release still has second export active; nothing drains yet.
        assert_eq!(first.release(), DeferredImageCleanup::default());
        // Repeated release / drop on already-released guard is a safe no-op.
        assert_eq!(first.release(), DeferredImageCleanup::default());
        assert!(gate.defer_pending_deletion_if_exporting());

        // Last export release returns the pending cleanup flag and re-enables immediate purges.
        assert_eq!(
            second.release(),
            DeferredImageCleanup {
                pending_deletions: true,
                orphan_cleanup: false,
            }
        );
        assert!(!gate.defer_pending_deletion_if_exporting());
    }

    #[tokio::test]
    async fn backup_export_gate_preserves_all_deferred_flags_when_rearmed_by_next_export() {
        let gate = Arc::new(BackupImageGate::default());
        let mut first = gate.acquire_export().await;
        assert!(gate.defer_pending_deletion_if_exporting());
        assert!(gate.defer_orphan_cleanup_if_exporting());
        let deferred = first.release();
        assert_eq!(
            deferred,
            DeferredImageCleanup {
                pending_deletions: true,
                orphan_cleanup: true,
            }
        );

        // Before the spawned cleanup acquires clipboard_writes, a second export starts.
        let mut second = gate.acquire_export().await;
        assert!(gate.rearm_deferred_if_exporting(deferred));

        // Both deferred flags survive re-arming and surface intact when the second export ends.
        assert_eq!(second.release(), deferred);
        assert!(!gate.rearm_deferred_if_exporting(deferred));
    }

    #[tokio::test]
    async fn backup_export_gate_preserves_snapshot_images_during_concurrent_replace_import() {
        let root =
            std::env::temp_dir().join(format!("nami-backup-replace-race-{}", uuid::Uuid::new_v4()));
        let image_root = root.join("resources").join("clipboard-images");
        let import_src_images = root.join("import_src_images");
        let export_verify_images = root.join("export_verify_images");
        std::fs::create_dir_all(&image_root).unwrap();
        std::fs::create_dir_all(&import_src_images).unwrap();
        std::fs::create_dir_all(&export_verify_images).unwrap();

        // Build an incoming backup containing a distinct replacement PNG (2x1).
        let replacement_png: Vec<u8> = vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x7D, 0xD4, 0x95, 0xA2, 0x00, 0x00, 0x00, 0x0F, b'I', b'D', b'A', b'T', 0x08,
            0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0x02, 0x01, 0xFF,
            0x9C, 0x3D, 0x2A, 0x39, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42,
            0x60, 0x82,
        ];
        let incoming_backup = database::TempFileGuard(root.join("incoming.namibak"));
        let rel_new =
            nami::clipboard::store_image(&import_src_images, &replacement_png, "png").unwrap();
        {
            let mut src_db =
                database::HistoryDatabase::open(&root.join("incoming.sqlite3")).unwrap();
            src_db
                .clipboard_insert(&image_record("new-img", &rel_new, &replacement_png))
                .unwrap();
            src_db
                .export_backup(&import_src_images, &incoming_backup.0)
                .unwrap();
        }

        // Live database starts with the original PNG.
        let mut live_db = database::HistoryDatabase::open(&root.join("live.sqlite3")).unwrap();
        let original_png = sample_png();
        let rel_old = nami::clipboard::store_image(&image_root, &original_png, "png").unwrap();
        assert_ne!(rel_old, rel_new);
        live_db
            .clipboard_insert(&image_record("old-img", &rel_old, &original_png))
            .unwrap();

        let gate = Arc::new(BackupImageGate::default());
        let clipboard_writes = Arc::new(tokio::sync::Mutex::new(()));
        let export_staging = database::TempFileGuard(root.join("export.namibak"));

        // Phase 1: Export pins image tree and snapshots live_db under clipboard_writes.
        let mut export_guard = gate.acquire_export().await;
        {
            let _write = clipboard_writes.lock().await;
            live_db.snapshot_for_backup(&export_staging.0).unwrap();
        }

        // Concurrent Replace import runs while clipboard_writes is unlocked during image streaming.
        {
            let _write = clipboard_writes
                .try_lock()
                .expect("clipboard_writes must stay unlocked during export image streaming");
            let mut prepared = database::prepare_backup_import(&incoming_backup.0, None).unwrap();
            prepared.restore_images(&image_root).unwrap();
            let report = live_db
                .commit_prepared_backup_import(prepared, BackupImportMode::Replace)
                .unwrap();
            assert_eq!(report.imported_clipboard, 1);
            assert_eq!(report.restored_images, 1);
            // Replace queued rel_old for deletion, which must be deferred while export is active.
            assert!(gate.defer_pending_deletion_if_exporting());
            assert!(image_root.join(&rel_old).exists());
            assert!(image_root.join(&rel_new).exists());
        }

        // Phase 2: Export streams rel_old cleanly and releases guard.
        let summary = database::finalize_backup_snapshot(&export_staging.0, &image_root).unwrap();
        assert_eq!(summary.clipboard_count, 1);
        assert_eq!(summary.image_count, 1);
        let deferred = export_guard.release();
        assert!(deferred.pending_deletions);

        // Verify exported backup contains original_png intact.
        let mut verify_db = database::HistoryDatabase::open(&root.join("verify.sqlite3")).unwrap();
        let verify_report = verify_db
            .import_backup(
                &export_staging.0,
                &export_verify_images,
                BackupImportMode::Replace,
            )
            .unwrap();
        assert_eq!(verify_report.imported_clipboard, 1);
        assert_eq!(verify_report.restored_images, 1);
        assert_eq!(
            nami::clipboard::read_image(&export_verify_images, &rel_old).unwrap(),
            original_png
        );

        // Phase 3: Post-export drain deletes rel_old while preserving the newly imported rel_new.
        assert!(!gate.defer_pending_deletion_if_exporting());
        let pending = live_db.pending_clipboard_image_deletions().unwrap();
        assert_eq!(pending.len(), 1);
        let (complete, failed) = database::unlink_pending_clipboard_images(&image_root, pending);
        assert!(!failed);
        live_db
            .acknowledge_clipboard_image_deletions(&complete)
            .unwrap();
        assert!(!image_root.join(&rel_old).exists());
        assert!(image_root.join(&rel_new).exists());
        assert_eq!(
            nami::clipboard::read_image(&image_root, &rel_new).unwrap(),
            replacement_png
        );

        drop(live_db);
        drop(verify_db);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_staging_dir_enforces_0700_and_cleans_stale_skipping_active_files() {
        let root =
            std::env::temp_dir().join(format!("nami-backup-staging-test-{}", uuid::Uuid::new_v4()));
        let cache_dir = root.join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();

        let staging_dir = ensure_backup_staging_dir(&cache_dir).unwrap();
        assert_eq!(staging_dir, cache_dir.join("backup-staging"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::symlink_metadata(&staging_dir)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }

        let active_path = staging_dir.join("active-export.namibak");
        let active_guard = StagingFileGuard::register(active_path.clone());
        std::fs::write(&active_path, b"active-db").unwrap();
        let active_wal = staging_dir.join("active-export.namibak-wal");
        std::fs::write(&active_wal, b"active-wal").unwrap();

        let stale_file = staging_dir.join("stale-import.sqlite3");
        let stale_wal = staging_dir.join("stale-import.sqlite3-wal");
        let stale_dir = staging_dir.join("stale-subdir");
        std::fs::write(&stale_file, b"stale").unwrap();
        std::fs::write(&stale_wal, b"stale-wal").unwrap();
        std::fs::create_dir_all(&stale_dir).unwrap();
        std::fs::write(stale_dir.join("nested.tmp"), b"nested").unwrap();

        cleanup_stale_staging_files(&staging_dir);

        assert!(active_path.exists());
        assert!(active_wal.exists());
        assert!(!stale_file.exists());
        assert!(!stale_wal.exists());
        assert!(!stale_dir.exists());

        drop(active_guard);
        assert!(!active_path.exists());
        assert!(!active_wal.exists());

        #[cfg(unix)]
        {
            let target_dir = root.join("real-target");
            std::fs::create_dir_all(&target_dir).unwrap();
            let link_cache = root.join("link-cache");
            std::os::unix::fs::symlink(&target_dir, &link_cache).unwrap();
            assert_eq!(
                ensure_backup_staging_dir(&link_cache).unwrap_err(),
                "storage_unavailable"
            );
        }

        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn backup_import_gate_keeps_clipboard_writes_unlocked_during_restore_and_defers_cleanup()
    {
        let root =
            std::env::temp_dir().join(format!("nami-backup-import-gate-{}", uuid::Uuid::new_v4()));
        let src_images = root.join("src_images");
        let dst_images = root.join("dst_images");
        std::fs::create_dir_all(&src_images).unwrap();
        std::fs::create_dir_all(&dst_images).unwrap();

        let mut src_db = database::HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        let png = sample_png();
        let rel_img = nami::clipboard::store_image(&src_images, &png, "png").unwrap();
        src_db
            .clipboard_insert(&image_record("imp-img", &rel_img, &png))
            .unwrap();
        let backup_file = database::TempFileGuard(root.join("export.namibak"));
        src_db.export_backup(&src_images, &backup_file.0).unwrap();

        let gate = Arc::new(BackupImageGate::default());
        let clipboard_writes = Arc::new(tokio::sync::Mutex::new(()));

        let mut migration_guard = gate.lock_migration().await;
        let mut prepared = database::prepare_backup_import(&backup_file.0, None).unwrap();
        {
            let _live_capture = clipboard_writes
                .try_lock()
                .expect("clipboard_writes must remain unlocked while restoring images");
            assert!(gate.defer_orphan_cleanup_if_exporting());
            assert!(gate.defer_pending_deletion_if_exporting());
            assert_eq!(prepared.restore_images(&dst_images).unwrap(), 1);
        }

        {
            let _commit_lock = clipboard_writes.lock().await;
            let mut dst_db = database::HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
            let report = dst_db
                .commit_prepared_backup_import(prepared, BackupImportMode::Replace)
                .unwrap();
            assert_eq!(report.imported_clipboard, 1);
            assert_eq!(report.restored_images, 1);
        }

        let deferred = migration_guard.release();
        assert_eq!(
            deferred,
            DeferredImageCleanup {
                pending_deletions: true,
                orphan_cleanup: true,
            }
        );
        assert!(!gate.defer_orphan_cleanup_if_exporting());
        assert!(!gate.defer_pending_deletion_if_exporting());

        drop(src_db);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_import_wrong_password_keeps_token_valid_for_retry() {
        let root =
            std::env::temp_dir().join(format!("nami-backup-retry-token-{}", uuid::Uuid::new_v4()));
        let src_images = root.join("src_images");
        let cache_dir = root.join("cache");
        std::fs::create_dir_all(&src_images).unwrap();
        std::fs::create_dir_all(&cache_dir).unwrap();
        let staging_dir = ensure_backup_staging_dir(&cache_dir).unwrap();

        let mut src_db = database::HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        let png = sample_png();
        let rel_img = nami::clipboard::store_image(&src_images, &png, "png").unwrap();
        src_db
            .clipboard_insert(&image_record("retry-img", &rel_img, &png))
            .unwrap();
        let plain_backup = database::TempFileGuard(root.join("plain.namibak"));
        src_db.export_backup(&src_images, &plain_backup.0).unwrap();
        let encrypted_backup = root.join("encrypted.namibak");
        database::encrypt_backup_file(&plain_backup.0, &encrypted_backup, "correct-password")
            .unwrap();

        let meta = std::fs::symlink_metadata(&encrypted_backup).unwrap();
        let token = "retry-token-1".to_string();
        let slot = Mutex::new(Some(PendingBackupImport {
            token: token.clone(),
            path: encrypted_backup,
            file_size: meta.len(),
            modified: meta.modified().ok(),
            encrypted: true,
            created_at: Instant::now(),
        }));

        // 1. Missing password fails before prepare and keeps token intact.
        assert_eq!(
            validate_pending_import(&slot, &token, None).err(),
            Some("backup_password_required".into())
        );
        assert!(slot.lock().unwrap().is_some());

        // 2. Wrong password fails during decrypt/prepare and keeps token valid for retry.
        let pending = validate_pending_import(&slot, &token, Some("wrong-password")).unwrap();
        let err = match prepare_import_from_pending(&pending, Some("wrong-password"), &staging_dir)
        {
            Ok(_) => panic!("wrong password should fail"),
            Err(err) => err,
        };
        assert_eq!(err, "backup_wrong_password");
        assert!(
            slot.lock().unwrap().is_some(),
            "pending backup import token must survive wrong password"
        );

        // 3. Retry with the right password succeeds and then consumes the token.
        let pending = validate_pending_import(&slot, &token, Some("correct-password")).unwrap();
        let (prepared, _staging) =
            prepare_import_from_pending(&pending, Some("correct-password"), &staging_dir).unwrap();
        drop(prepared);
        consume_pending_import(&slot, &token).unwrap();
        assert!(slot.lock().unwrap().is_none());

        // 4. Reusing the consumed token fails with backup_token_expired.
        assert_eq!(
            validate_pending_import(&slot, &token, Some("correct-password")).err(),
            Some("backup_token_expired".into())
        );

        drop(src_db);
        let _ = std::fs::remove_dir_all(root);
    }
}
