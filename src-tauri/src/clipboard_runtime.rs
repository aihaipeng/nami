use crate::{commands::on_main, platform, AppState};
use nami::{
    clipboard::{
        self, BookmarkGroup, ClipboardFileRepresentation, ClipboardRecord, ClipboardTextFormatting,
        RecordingTypes,
    },
    database::HistoryDatabase,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use tauri::{AppHandle, Emitter, Manager};

const DEFAULT_CAPTURE_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(120);
const ADAPTIVE_POLL_ACTIVE_WINDOW: std::time::Duration = std::time::Duration::from_secs(3);
const ADAPTIVE_POLL_WARM_INTERVAL: std::time::Duration = std::time::Duration::from_millis(400);
const ADAPTIVE_POLL_DEEP_IDLE_AFTER: std::time::Duration = std::time::Duration::from_secs(15);
const ADAPTIVE_POLL_IDLE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1000);

fn adaptive_poll_interval(
    base_interval: std::time::Duration,
    hid_idle: Option<std::time::Duration>,
    last_activity_elapsed: Option<std::time::Duration>,
) -> std::time::Duration {
    if base_interval != DEFAULT_CAPTURE_POLL_INTERVAL {
        return base_interval;
    }
    if last_activity_elapsed.is_some_and(|elapsed| elapsed < ADAPTIVE_POLL_ACTIVE_WINDOW) {
        return base_interval;
    }
    match hid_idle {
        Some(idle) if idle >= ADAPTIVE_POLL_DEEP_IDLE_AFTER => ADAPTIVE_POLL_IDLE_INTERVAL,
        Some(idle) if idle >= ADAPTIVE_POLL_ACTIVE_WINDOW => ADAPTIVE_POLL_WARM_INTERVAL,
        _ => base_interval,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PollWakeReason {
    Timeout,
    Requested,
    ResumedFromSleep,
}

/// Coordinates display/system sleep suspension for the 120ms clipboard capture loop.
/// Eliminates periodic timer wakeups while suspended and probes immediately upon resume.
#[derive(Default)]
pub(crate) struct CaptureSuspendGate {
    suspended: AtomicBool,
    poll_requested: AtomicBool,
    wake: tokio::sync::Notify,
}

impl CaptureSuspendGate {
    pub(crate) fn is_suspended(&self) -> bool {
        self.suspended.load(Ordering::SeqCst)
    }

    #[cfg_attr(
        any(not(target_os = "macos"), feature = "portable-ui"),
        allow(dead_code)
    )]
    pub(crate) fn suspend(&self) {
        self.suspended.store(true, Ordering::SeqCst);
    }

    pub(crate) fn resume(&self) {
        if self.suspended.swap(false, Ordering::SeqCst) {
            self.wake.notify_waiters();
        }
    }

    // One consumer: repeated opens while a capture is in progress need only one follow-up.
    pub(crate) fn request_poll(&self) {
        if !self.is_suspended() {
            self.poll_requested.store(true, Ordering::SeqCst);
            self.wake.notify_one();
        }
    }

    /// Parks with zero timer wakeups while `is_enabled()` is false.
    /// Returns `true` when the loop had to wait so callers can reset transient state.
    pub(crate) async fn wait_while_paused(&self, is_enabled: impl Fn() -> bool) -> bool {
        if is_enabled() {
            return false;
        }
        loop {
            let notified = self.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if is_enabled() {
                self.poll_requested.store(false, Ordering::SeqCst);
                return true;
            }
            notified.await;
            if is_enabled() {
                self.poll_requested.store(false, Ordering::SeqCst);
                return true;
            }
        }
    }

    /// Waits for `interval` or a poll request when active, or parks with zero timer wakeups while suspended.
    async fn wait_next_poll_outcome(&self, interval: std::time::Duration) -> PollWakeReason {
        if !self.is_suspended() {
            let outcome = tokio::time::timeout(interval, self.wake.notified()).await;
            let requested = self.poll_requested.swap(false, Ordering::SeqCst);
            if !self.is_suspended() {
                return if requested || outcome.is_ok() {
                    PollWakeReason::Requested
                } else {
                    PollWakeReason::Timeout
                };
            }
        }
        loop {
            let notified = self.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.is_suspended() {
                self.poll_requested.store(false, Ordering::SeqCst);
                return PollWakeReason::ResumedFromSleep;
            }
            notified.await;
            if !self.is_suspended() {
                self.poll_requested.store(false, Ordering::SeqCst);
                return PollWakeReason::ResumedFromSleep;
            }
        }
    }

    /// Waits for `interval` or a panel-open request when active, or parks with zero timer wakeups while suspended.
    /// Returns `true` when woken from suspension so the caller can probe immediately.
    #[cfg(test)]
    pub(crate) async fn wait_next_poll(&self, interval: std::time::Duration) -> bool {
        matches!(
            self.wait_next_poll_outcome(interval).await,
            PollWakeReason::ResumedFromSleep
        )
    }
}

pub(crate) fn sync_bookmark_groups(
    app: &AppHandle,
    groups: Vec<BookmarkGroup>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    *nami::lock_or_recover(&state.bookmark_groups) = groups.clone();
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("bookmark_groups_changed", &groups)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

fn enter_runtime_storage_corrupt(app: &AppHandle) {
    let state = app.state::<AppState>();
    let newly_entered = {
        let mut guard = nami::lock_or_recover(&state.storage_error);
        if guard.is_none() {
            *guard = Some("storage_corrupt".to_owned());
            true
        } else {
            false
        }
    };
    if !newly_entered {
        return;
    }
    state.clipboard_enabled.store(false, Ordering::SeqCst);
    *nami::lock_or_recover(&state.read_database) = None;
    *nami::lock_or_recover(&state.database) = None;
    let main_app = app.clone();
    let _ = app.run_on_main_thread(move || {
        crate::tray_menu::sync(&main_app);
        for label in crate::ALL_WEBVIEWS {
            if let Some(view) = main_app.get_webview(label) {
                let _ = view.emit("storage_error", Some("storage_corrupt"));
                let _ = view.emit("clipboard_capture_changed", false);
            }
        }
    });
}

pub(crate) async fn database<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce(&mut HistoryDatabase) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        if let Some(error) = nami::lock_or_recover(&state.storage_error).clone() {
            return Err(error);
        }
        let (result, detected_corrupt) = {
            let mut database = nami::lock_or_recover(&state.database);
            let db = database.as_mut().ok_or("storage_unavailable")?;
            let result = work(db);
            let corrupt = result
                .as_ref()
                .is_err_and(|err| err == "storage_corrupt" && db.is_database_file_corrupt());
            (result, corrupt)
        };
        if detected_corrupt {
            enter_runtime_storage_corrupt(&app);
        }
        result
    })
    .await
    .map_err(|_| "storage_worker")?
}

/// Runs read-only SQLite queries against the dedicated WAL read connection when available
/// so UI pagination, searches, details, and media lookups never wait on write transactions.
pub(crate) async fn database_read<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce(&HistoryDatabase) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        if let Some(error) = nami::lock_or_recover(&state.storage_error).clone() {
            return Err(error);
        }
        let (result, detected_corrupt) = {
            let ro_guard = nami::lock_or_recover(&state.read_database);
            if let Some(ro_db) = ro_guard.as_ref() {
                let result = work(ro_db);
                let corrupt = result
                    .as_ref()
                    .is_err_and(|err| err == "storage_corrupt" && ro_db.is_database_file_corrupt());
                (result, corrupt)
            } else {
                drop(ro_guard);
                let database = nami::lock_or_recover(&state.database);
                let db = database.as_ref().ok_or("storage_unavailable")?;
                let result = work(db);
                let corrupt = result
                    .as_ref()
                    .is_err_and(|err| err == "storage_corrupt" && db.is_database_file_corrupt());
                (result, corrupt)
            }
        };
        if detected_corrupt {
            enter_runtime_storage_corrupt(&app);
        }
        result
    })
    .await
    .map_err(|_| "storage_worker")?
}

pub(crate) fn visibility(app: &AppHandle, visible: bool) -> Result<(), String> {
    if let Some(view) = app.get_webview("clipboard") {
        view.emit(
            "window://visibility",
            serde_json::json!({"label":"clipboard","visible":visible}),
        )
        .map_err(|_| "event_emit")?;
    }
    Ok(())
}

pub(crate) fn changed(app: &AppHandle) -> Result<(), String> {
    emit_changed(app, false, true, None)
}

pub(crate) fn changed_immediate(app: &AppHandle) -> Result<(), String> {
    emit_changed(app, true, true, None)
}

pub(crate) fn changed_records_deleted(
    app: &AppHandle,
    record_ids: &[String],
) -> Result<(), String> {
    emit_changed(app, true, false, Some(record_ids))
}

pub(crate) fn changed_without_tray_sync(app: &AppHandle) -> Result<(), String> {
    emit_changed(app, false, false, None)
}

fn changed_payload(
    revision: u64,
    immediate: bool,
    deleted_record_ids: Option<&[String]>,
) -> serde_json::Value {
    if let Some(record_ids) = deleted_record_ids.filter(|ids| !ids.is_empty()) {
        if record_ids.len() == 1 {
            serde_json::json!({
                "revision": revision,
                "immediate": true,
                "recordId": record_ids[0],
                "recordIds": record_ids,
                "deleted": true,
            })
        } else {
            serde_json::json!({
                "revision": revision,
                "immediate": true,
                "recordIds": record_ids,
                "deleted": true,
            })
        }
    } else if immediate {
        serde_json::json!({ "revision": revision, "immediate": true })
    } else {
        serde_json::json!(revision)
    }
}

fn emit_changed(
    app: &AppHandle,
    immediate: bool,
    sync_tray: bool,
    deleted_record_ids: Option<&[String]>,
) -> Result<(), String> {
    if sync_tray {
        crate::tray_menu::sync_recent_copy_title_on_clipboard_change(app);
    }
    let revision = app
        .state::<AppState>()
        .clipboard_revision
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let payload = changed_payload(revision, immediate, deleted_record_ids);
    for label in crate::CLIPBOARD_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("clipboard_changed", &payload)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum PayloadMode {
    Stored,
    Restore { plain_text: bool },
    PlainText,
    FilePaths,
}

fn file_paths_payload(
    record: &ClipboardRecord,
    representation: Option<&ClipboardFileRepresentation>,
) -> Result<platform::ClipboardPayload, String> {
    let paths: Vec<String> = match record.kind.as_str() {
        "files" => serde_json::from_str(&record.text).map_err(|_| "storage_corrupt")?,
        "image" => match representation {
            Some(value) => value.paths.clone(),
            None => return Err("invalid_argument".into()),
        },
        _ => return Err("invalid_argument".into()),
    };
    if paths.is_empty()
        || paths.len() > clipboard::MAX_FILE_COUNT
        || paths
            .iter()
            .any(|path| !Path::new(path).is_absolute() || path.contains('\0'))
    {
        return Err("storage_corrupt".into());
    }
    Ok(platform::ClipboardPayload::Text(paths.join("\n")))
}

// Caller holds clipboard_writes while reading the record and its image files.
#[cfg_attr(
    any(
        not(target_os = "macos"),
        not(feature = "ui-tests"),
        feature = "portable-ui"
    ),
    allow(dead_code)
)]
pub(crate) async fn payload(
    app: &AppHandle,
    id: String,
    mode: PayloadMode,
) -> Result<platform::ClipboardPayload, String> {
    payload_for_delivery(app, id, mode)
        .await
        .map(|(payload, _)| payload)
}

// Caller holds clipboard_writes while reading the record and its image files.
// Returns the resolved payload and whether any missing files were skipped in a multi-file record.
pub(crate) async fn payload_for_delivery(
    app: &AppHandle,
    id: String,
    mode: PayloadMode,
) -> Result<(platform::ClipboardPayload, bool), String> {
    let root = image_root(app)?;
    let (record, files, formatting) = database(app, move |database| {
        let record = database.clipboard_record(&id)?;
        let files = if matches!(mode, PayloadMode::Restore { .. } | PayloadMode::FilePaths)
            && record.kind != "text"
        {
            database.clipboard_file_representation(&id)?
        } else {
            None
        };
        let formatting = if matches!(mode, PayloadMode::Restore { plain_text: false })
            && record.kind == "text"
            && clipboard::classify::classify_text_subtype(&record.text).is_none()
        {
            database.clipboard_text_formatting(&id)?
        } else {
            None
        };
        Ok((record, files, formatting))
    })
    .await?;
    match mode {
        PayloadMode::PlainText if record.kind == "text" => {
            return Ok((platform::ClipboardPayload::Text(record.text), false));
        }
        PayloadMode::FilePaths => {
            let payload = tauri::async_runtime::spawn_blocking(move || {
                file_paths_payload(&record, files.as_ref())
            })
            .await
            .map_err(|_| "storage_worker")??;
            return Ok((payload, false));
        }
        PayloadMode::PlainText => return Err("invalid_argument".into()),
        _ => (),
    }
    if let Some(formatting) = formatting {
        return Ok((
            platform::ClipboardPayload::RichText {
                text: record.text,
                formatting,
            },
            false,
        ));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut payload = record_payload(&root, record, files)?;
        let mut skipped_missing = false;
        if matches!(mode, PayloadMode::Restore { .. }) {
            match &mut payload {
                platform::ClipboardPayload::Files(paths)
                | platform::ClipboardPayload::FilesImage {
                    paths,
                    image_fallback: false,
                    ..
                } => {
                    let taken = std::mem::take(paths);
                    let (kept, skipped) = clipboard::retain_accessible_paths(taken, Path::new)
                        .map_err(str::to_owned)?;
                    *paths = kept;
                    skipped_missing = skipped;
                }
                _ => (),
            }
        }
        Ok((payload, skipped_missing))
    })
    .await
    .map_err(|_| "storage_worker")?
}

fn export_png(payload: platform::ClipboardPayload) -> Result<Vec<u8>, String> {
    let (bytes, extension) = match platform::prepare_image_paste(payload) {
        platform::ClipboardPayload::Image { bytes, extension }
        | platform::ClipboardPayload::FilesImage {
            bytes,
            extension,
            image_fallback: true,
            ..
        } => (bytes, extension),
        _ => return Err("invalid_argument".into()),
    };
    if extension != "png" || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("clipboard_image_format".into());
    }
    Ok(bytes)
}

const DRAG_EXPORT_TTL_SECS: u64 = 600;
const MAX_DRAG_EXPORT_FILES: usize = 32;
const MAX_DRAG_EXPORT_BYTES: u64 = 128 * 1024 * 1024;

fn prune_stale_drag_exports(directory: &Path) {
    prune_drag_exports_with_limits(
        directory,
        DRAG_EXPORT_TTL_SECS,
        MAX_DRAG_EXPORT_FILES,
        MAX_DRAG_EXPORT_BYTES,
    );
}

fn prune_drag_exports_with_limits(
    directory: &Path,
    ttl_secs: u64,
    max_files: usize,
    max_bytes: u64,
) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let now = std::time::SystemTime::now();
    let mut survivors: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let mut total_bytes = 0u64;
    let mut removed_any = false;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        let expired = now
            .duration_since(modified)
            .is_ok_and(|age| age.as_secs() >= ttl_secs);
        if expired {
            if std::fs::remove_file(path).is_ok() {
                removed_any = true;
            }
        } else {
            let len = meta.len();
            total_bytes = total_bytes.saturating_add(len);
            survivors.push((modified, len, path));
        }
    }
    if survivors.len() > max_files || total_bytes > max_bytes {
        survivors.sort_by_key(|(modified, _, _)| *modified);
        let mut remaining_files = survivors.len();
        for (_, len, path) in survivors {
            if remaining_files <= max_files && total_bytes <= max_bytes {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                removed_any = true;
                remaining_files = remaining_files.saturating_sub(1);
                total_bytes = total_bytes.saturating_sub(len);
            }
        }
    }
    if removed_any {
        crate::clipboard_preferences::mark_storage_disk_changed();
    }
}

#[cfg(test)]
fn prepare_drag_payload(
    cache_dir: &Path,
    payload: platform::ClipboardPayload,
) -> Result<platform::DragItem, String> {
    prepare_drag_payload_with_status(cache_dir, payload).map(|(item, _)| item)
}

fn prepare_drag_payload_with_status(
    cache_dir: &Path,
    payload: platform::ClipboardPayload,
) -> Result<(platform::DragItem, bool), String> {
    match payload {
        platform::ClipboardPayload::Text(text)
        | platform::ClipboardPayload::RichText { text, .. } => {
            if text.is_empty() {
                return Err("invalid_argument".into());
            }
            Ok((platform::DragItem::Text(text), false))
        }
        platform::ClipboardPayload::Files(paths)
        | platform::ClipboardPayload::FilesImage {
            paths,
            image_fallback: false,
            ..
        } => {
            if paths.is_empty() || paths.len() > clipboard::MAX_FILE_COUNT {
                return Err("storage_corrupt".into());
            }
            let mut candidates = Vec::with_capacity(paths.len());
            for path in paths {
                if path.contains('\0') {
                    return Err("storage_corrupt".into());
                }
                let candidate = PathBuf::from(&path);
                if !candidate.is_absolute() {
                    return Err("storage_corrupt".into());
                }
                candidates.push(candidate);
            }
            let (resolved, skipped_missing) =
                clipboard::retain_accessible_paths(candidates, PathBuf::as_path)
                    .map_err(str::to_owned)?;
            let preview_image = (resolved.len() == 1)
                .then(|| resolved[0].clone())
                .filter(|path| path.is_file() && clipboard::is_raster_image_path(path));
            let preview_png = preview_image.as_deref().and_then(|path| {
                #[cfg(all(
                    any(target_os = "macos", target_os = "windows"),
                    not(feature = "portable-ui")
                ))]
                {
                    platform::clipboard_image_preview_from_path(path, 192).ok()
                }
                #[cfg(any(
                    not(any(target_os = "macos", target_os = "windows")),
                    feature = "portable-ui"
                ))]
                {
                    let _ = path;
                    None
                }
            });
            Ok((
                platform::DragItem::Files {
                    paths: resolved,
                    preview_image,
                    preview_png,
                },
                skipped_missing,
            ))
        }
        image_payload @ (platform::ClipboardPayload::Image { .. }
        | platform::ClipboardPayload::FilesImage {
            image_fallback: true,
            ..
        }) => {
            let png = export_png(image_payload)?;
            let preview_png = platform::clipboard_image_preview(&png, 192).ok();
            let directory = cache_dir.join("drag-exports");
            std::fs::create_dir_all(&directory).map_err(|_| "clipboard_drag_failed")?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700));
            }
            prune_stale_drag_exports(&directory);
            let filename = format!(
                "Nami_{}_{}.png",
                chrono::Local::now().format("%Y-%m-%d_%H-%M-%S"),
                &uuid::Uuid::new_v4().simple().to_string()[..8]
            );
            let target = directory.join(filename);
            std::fs::write(&target, png).map_err(|_| "clipboard_drag_failed")?;
            crate::clipboard_preferences::mark_storage_disk_changed();
            Ok((
                platform::DragItem::Files {
                    paths: vec![target.clone()],
                    preview_image: Some(target),
                    preview_png,
                },
                false,
            ))
        }
    }
}

pub(crate) async fn prepare_drag_item(
    app: &AppHandle,
    id: String,
) -> Result<(platform::DragItem, bool), String> {
    let cache_dir = app
        .path()
        .app_cache_dir()
        .map_err(|_| "storage_unavailable")?;
    let payload = {
        let state = app.state::<AppState>();
        let _write = state.clipboard_writes.lock().await;
        payload_for_delivery(app, id, PayloadMode::Stored).await?.0
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        prepare_drag_payload_with_status(&cache_dir, payload)
    })
    .await
    .map_err(|_| "storage_worker")??;
    app.state::<AppState>()
        .cache_cleanup_dirty
        .store(true, Ordering::SeqCst);
    Ok(result)
}

fn record_payload(
    root: &Path,
    record: ClipboardRecord,
    representation: Option<ClipboardFileRepresentation>,
) -> Result<platform::ClipboardPayload, String> {
    if let Some(mut representation) = representation {
        let bytes = clipboard::read_image(root, &representation.image_path)?;
        let extension = clipboard::image_extension_from_path(&representation.image_path)
            .ok_or("storage_corrupt")?;
        if record.kind == "image" {
            // Image history is immutable; never let a reused screenshot path change its file payload.
            representation.paths = vec![root
                .join(&representation.image_path)
                .to_string_lossy()
                .into_owned()];
        }
        return Ok(platform::ClipboardPayload::FilesImage {
            paths: representation.paths,
            bytes,
            extension: extension.into(),
            image_fallback: record.kind == "image",
        });
    }
    match record.kind.as_str() {
        "text" => Ok(platform::ClipboardPayload::Text(record.text)),
        "files" => Ok(platform::ClipboardPayload::Files(
            serde_json::from_str(&record.text).map_err(|_| "storage_corrupt")?,
        )),
        "image" => {
            let path = record.image_path.ok_or("storage_corrupt")?;
            let bytes = clipboard::read_image(root, &path)?;
            let extension = clipboard::image_extension_from_path(&path).ok_or("storage_corrupt")?;
            Ok(platform::ClipboardPayload::Image {
                bytes,
                extension: extension.into(),
            })
        }
        _ => Err("storage_corrupt".into()),
    }
}

fn observe_pending(
    handled: &AtomicI64,
    version: i64,
    copy_busy: bool,
    read: impl FnOnce() -> Result<Option<platform::ClipboardCapture>, &'static str>,
) -> Result<Option<(i64, platform::ClipboardCapture)>, &'static str> {
    let previous = handled.load(Ordering::SeqCst);
    if copy_busy || previous == version {
        return Ok(None);
    }
    let capture = match read() {
        Ok(capture) => capture,
        Err(error) => {
            if !retryable(error) {
                acknowledge(handled, previous, version);
            }
            return Err(error);
        }
    };
    if capture.is_none() {
        acknowledge(handled, previous, version);
    }
    Ok(capture.map(|capture| (previous, capture)))
}

fn retryable(error: &str) -> bool {
    matches!(
        error,
        "storage_busy"
            | "storage_unavailable"
            | "storage_worker"
            | "clipboard_busy"
            | "clipboard_read"
            | "clipboard_changed"
            | "main_thread_unavailable"
    )
}

fn acknowledge(handled: &AtomicI64, baseline: i64, version: i64) {
    let _ = handled.compare_exchange(baseline, version, Ordering::SeqCst, Ordering::SeqCst);
}

const CAPTURE_RETRY_BASE_SECS: u64 = 1;
const CAPTURE_RETRY_MAX_SECS: u64 = 30;
const CAPTURE_RETRY_MAX_SHIFT: u32 = 5;

#[derive(Default)]
struct CaptureRetryState {
    last_error: Option<String>,
    consecutive_failures: u32,
}

impl CaptureRetryState {
    fn reset(&mut self) {
        self.last_error = None;
        self.consecutive_failures = 0;
    }

    fn delay_for_failures(consecutive_failures: u32, jitter_seed: u64) -> std::time::Duration {
        let shift = consecutive_failures.min(CAPTURE_RETRY_MAX_SHIFT);
        let base_secs = CAPTURE_RETRY_BASE_SECS
            .saturating_mul(1u64 << shift)
            .min(CAPTURE_RETRY_MAX_SECS);
        let base_ms = base_secs * 1_000;
        let jitter_span_ms = (base_ms / 4).max(1);
        let jitter_ms = jitter_seed % jitter_span_ms;
        std::time::Duration::from_millis(base_ms - jitter_ms)
    }

    fn next_delay(&mut self) -> std::time::Duration {
        let seed = uuid::Uuid::new_v4().as_u128() as u64;
        let delay = Self::delay_for_failures(self.consecutive_failures, seed);
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        delay
    }
}

async fn retry_capture(app: &AppHandle, error: String, state: &mut CaptureRetryState) {
    if state.last_error.as_ref() != Some(&error) {
        capture_error(app, &error);
        state.last_error = Some(error);
    }
    let delay = state.next_delay();
    tokio::time::sleep(delay).await;
}

struct CatchUnwindFuture<F>(F);

impl<F: std::future::Future + Unpin> std::future::Future for CatchUnwindFuture<F> {
    type Output = std::thread::Result<F::Output>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let inner = std::pin::Pin::new(&mut self.0);
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inner.poll(cx))) {
            Ok(std::task::Poll::Ready(output)) => std::task::Poll::Ready(Ok(output)),
            Ok(std::task::Poll::Pending) => std::task::Poll::Pending,
            Err(payload) => std::task::Poll::Ready(Err(payload)),
        }
    }
}

fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> &str {
    if let Some(msg) = payload.downcast_ref::<&'static str>() {
        msg
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        msg.as_str()
    } else {
        "unknown panic payload"
    }
}

pub(crate) async fn catch_unwind_future<F>(fut: F) -> Result<F::Output, String>
where
    F: std::future::Future,
{
    CatchUnwindFuture(Box::pin(fut))
        .await
        .map_err(|payload| panic_payload_message(&*payload).to_owned())
}

pub(crate) async fn supervise_loop<F, Fut>(name: &'static str, mut run: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    supervise_loop_with_base(name, std::time::Duration::from_secs(1), &mut run).await;
}

async fn supervise_loop_with_base<F, Fut>(
    name: &'static str,
    base_delay: std::time::Duration,
    run: &mut F,
) where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    const MAX_BACKOFF_SHIFT: u32 = 5;
    const HEALTHY_RESET_SECS: u64 = 60;
    let mut consecutive_panics: u32 = 0;
    loop {
        let started_at = std::time::Instant::now();
        match catch_unwind_future(run()).await {
            Ok(()) => return,
            Err(message) => {
                if started_at.elapsed() >= std::time::Duration::from_secs(HEALTHY_RESET_SECS) {
                    consecutive_panics = 0;
                }
                let shift = consecutive_panics.min(MAX_BACKOFF_SHIFT);
                let delay = base_delay
                    .saturating_mul(1u32 << shift)
                    .min(std::time::Duration::from_secs(30));
                consecutive_panics = consecutive_panics.saturating_add(1);
                eprintln!(
                    "[nami] supervised loop `{name}` panicked ({message}); restarting in {:?}",
                    delay
                );
                tokio::time::sleep(delay).await;
            }
        }
    }
}

const RICH_SETTLE_DWELL_MS: u64 = 100;
const RICH_RTF_ONLY_SETTLE_DWELL_MS: u64 = 220;
const RICH_SETTLE_MAX_WAIT_MS: u64 = 1500;

#[derive(Clone, Debug)]
struct RichSettleTracker {
    version: i64,
    first_seen: std::time::Instant,
    stable_since: std::time::Instant,
    last_probe: platform::ClipboardRichSettleProbe,
}

impl RichSettleTracker {
    fn dwell(probe: &platform::ClipboardRichSettleProbe) -> std::time::Duration {
        std::time::Duration::from_millis(if probe.has_rtf && !probe.has_html {
            RICH_RTF_ONLY_SETTLE_DWELL_MS
        } else {
            RICH_SETTLE_DWELL_MS
        })
    }

    fn next_probe_delay(
        &self,
        interval: std::time::Duration,
        now: std::time::Instant,
    ) -> std::time::Duration {
        let remaining = std::time::Duration::from_millis(RICH_SETTLE_MAX_WAIT_MS)
            .saturating_sub(now.saturating_duration_since(self.first_seen));
        let until_next = if self.last_probe.incomplete_declared_data {
            interval
        } else {
            Self::dwell(&self.last_probe)
                .saturating_sub(now.saturating_duration_since(self.stable_since))
        };
        interval.min(until_next).min(remaining)
    }

    fn ready_to_capture(
        current: Option<&Self>,
        probe: &platform::ClipboardRichSettleProbe,
        now: std::time::Instant,
    ) -> bool {
        let Some(state) = current.filter(|state| state.version == probe.version) else {
            return false;
        };
        if now.saturating_duration_since(state.first_seen)
            >= std::time::Duration::from_millis(RICH_SETTLE_MAX_WAIT_MS)
        {
            return true;
        }
        if probe.incomplete_declared_data || state.last_probe != *probe {
            return false;
        }
        now.saturating_duration_since(state.stable_since) >= Self::dwell(probe)
    }

    fn observe(
        current: &mut Option<Self>,
        probe: platform::ClipboardRichSettleProbe,
        now: std::time::Instant,
    ) {
        match current {
            Some(state) if state.version == probe.version => {
                if state.last_probe != probe {
                    state.last_probe = probe;
                    state.stable_since = now;
                }
            }
            _ => {
                *current = Some(Self {
                    version: probe.version,
                    first_seen: now,
                    stable_since: now,
                    last_probe: probe,
                });
            }
        }
    }
}

enum PollReadOutcome {
    Idle,
    WaitRich(platform::ClipboardRichSettleProbe),
    MoreFiles(i64, platform::ClipboardCapture, platform::RemainingFiles),
    Captured(i64, platform::ClipboardCapture, Option<String>),
}

fn read_next_file_batch(
    app: &AppHandle,
    baseline: i64,
    mut capture: platform::ClipboardCapture,
    mut files: platform::RemainingFiles,
) -> Result<PollReadOutcome, String> {
    let state = app.state::<AppState>();
    if !state.clipboard_enabled.load(Ordering::SeqCst)
        || state.capture_suspend.is_suspended()
        || state.selection_copy_busy.load(Ordering::SeqCst)
        || state.clipboard_version.load(Ordering::SeqCst) != baseline
    {
        return Ok(PollReadOutcome::Idle);
    }
    let custom_types = platform::capabilities().ignored_pasteboard_types;
    let options = nami::lock_or_recover(&state.clipboard_options);
    match files.read_next(&mut capture, |kind| {
        custom_types && options.ignores_pasteboard_type(kind)
    }) {
        Ok(true) => Ok(PollReadOutcome::Captured(baseline, capture, None)),
        Ok(false) => Ok(PollReadOutcome::MoreFiles(baseline, capture, files)),
        Err(error) => {
            if !retryable(error) {
                acknowledge(&state.clipboard_version, baseline, capture.version);
            }
            Err(error.to_owned())
        }
    }
}

pub(crate) fn start(app: &AppHandle) {
    start_with_poll_interval(app, std::time::Duration::from_millis(120));
}

fn text_matches_ocr_excerpt(copied: &str, ocr_text: &str) -> bool {
    fn normalize(text: &str) -> std::borrow::Cow<'_, str> {
        if text.contains('\r') {
            text.replace("\r\n", "\n").replace('\r', "\n").into()
        } else {
            text.into()
        }
    }
    let normalized_copied = normalize(copied);
    let excerpt = normalized_copied.trim();
    if excerpt.is_empty() {
        return false;
    }
    normalize(ocr_text).contains(excerpt)
}

fn resolve_ocr_source_override(
    db: &HistoryDatabase,
    record: &ClipboardRecord,
    ocr_id: Option<&str>,
) -> Option<ClipboardRecord> {
    if record.kind != "text" || record.source_app.is_some() {
        return None;
    }
    let ocr_id = ocr_id?;
    let ocr_text = db.clipboard_ocr_text(ocr_id).ok().flatten()?;
    if !text_matches_ocr_excerpt(&record.text, &ocr_text) {
        return None;
    }
    let source_app = db.clipboard_record(ocr_id).ok()?.source_app?;
    let mut updated = record.clone();
    updated.source_app = Some(source_app);
    Some(updated)
}

const MAX_IMAGE_INDEX_QUEUE: usize = 32;

fn enqueue_image_index_job(
    jobs: &std::sync::Mutex<crate::clipboard_text::IndexJobs>,
    index_tx: &tokio::sync::mpsc::Sender<(String, u64)>,
    id: &str,
    epoch: u64,
) -> bool {
    if !nami::lock_or_recover(jobs).start(id) {
        return false;
    }
    if index_tx.try_send((id.to_owned(), epoch)).is_err() {
        nami::lock_or_recover(jobs).finish(id.to_owned(), &Err("cancelled".into()));
        return false;
    }
    true
}

pub(crate) fn start_with_poll_interval(app: &AppHandle, interval: std::time::Duration) {
    if !platform::capabilities().clipboard_write {
        return;
    }
    let state = app.state::<AppState>();
    state
        .clipboard_version
        .store(platform::clipboard_version(), Ordering::SeqCst);
    let observer_app = app.clone();
    platform::set_frontmost_clipboard_observer(move |version| {
        let state = observer_app.state::<AppState>();
        if state.clipboard_enabled.load(Ordering::SeqCst)
            && version != state.clipboard_version.load(Ordering::SeqCst)
        {
            state.capture_suspend.request_poll();
        }
    });
    let maintenance = app.clone();
    tauri::async_runtime::spawn(async move {
        const INITIAL_MAINTENANCE_DELAY: std::time::Duration = std::time::Duration::from_secs(15);
        const MAINTENANCE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30 * 60);
        // Defer first maintenance sweep briefly so cold-start UI queries never contend with it.
        tokio::time::sleep(INITIAL_MAINTENANCE_DELAY).await;
        supervise_loop("clipboard-maintenance", || {
            let maintenance = maintenance.clone();
            async move {
                // Run unified retention + lossless cache maintenance every 30 minutes.
                loop {
                    {
                        let state = maintenance.state::<AppState>();
                        let _write = state.clipboard_writes.lock().await;
                        crate::clipboard_preferences::enforce_history(&maintenance, true).await;
                        crate::clipboard_preferences::run_auto_cache_cleanup_locked(&maintenance)
                            .await;
                    }
                    tokio::time::sleep(MAINTENANCE_INTERVAL).await;
                }
            }
        })
        .await;
    });
    let (index_tx, mut index_rx) =
        tokio::sync::mpsc::channel::<(String, u64)>(MAX_IMAGE_INDEX_QUEUE);
    if platform::capabilities().image_ocr {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let mut consecutive_panics: u32 = 0;
            while let Some((id, epoch)) = index_rx.recv().await {
                let step_app = app.clone();
                let step_id = id.clone();
                match catch_unwind_future(async move {
                    let result = crate::clipboard_text::index_image_for_epoch(
                        &step_app,
                        step_id.clone(),
                        epoch,
                    )
                    .await;
                    nami::lock_or_recover(&step_app.state::<AppState>().image_index_jobs)
                        .finish(step_id, &result);
                    if result.is_ok() {
                        let _ = changed(&step_app);
                    }
                })
                .await
                {
                    Ok(()) => {
                        consecutive_panics = 0;
                    }
                    Err(message) => {
                        eprintln!(
                            "[nami] image index worker panicked for `{id}` ({message}); recovering"
                        );
                        nami::lock_or_recover(&app.state::<AppState>().image_index_jobs)
                            .finish(id, &Err("ocr_failed".into()));
                        let shift = consecutive_panics.min(CAPTURE_RETRY_MAX_SHIFT);
                        let delay = std::time::Duration::from_secs(1u64 << shift)
                            .min(std::time::Duration::from_secs(CAPTURE_RETRY_MAX_SECS));
                        consecutive_panics = consecutive_panics.saturating_add(1);
                        tokio::time::sleep(delay).await;
                    }
                }
            }
        });
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        supervise_loop("clipboard-capture", || {
            let app = app.clone();
            let index_tx = index_tx.clone();
            async move {
                let mut retry_state = CaptureRetryState::default();
                let mut pending_rich: Option<RichSettleTracker> = None;
                let mut delay = interval;
                let mut last_activity: Option<std::time::Instant> = Some(std::time::Instant::now());
                'poll: loop {
                    let was_paused = app
                        .state::<AppState>()
                        .capture_suspend
                        .wait_while_paused(|| {
                            app.state::<AppState>()
                                .clipboard_enabled
                                .load(Ordering::SeqCst)
                        })
                        .await;
                    if was_paused {
                        retry_state.reset();
                        pending_rich = None;
                        last_activity = Some(std::time::Instant::now());
                        delay = interval;
                    } else {
                        let wake_reason = app
                            .state::<AppState>()
                            .capture_suspend
                            .wait_next_poll_outcome(delay)
                            .await;
                        let wake_now = std::time::Instant::now();
                        match wake_reason {
                            PollWakeReason::ResumedFromSleep => {
                                retry_state.reset();
                                pending_rich = None;
                                last_activity = Some(wake_now);
                            }
                            PollWakeReason::Requested => {
                                last_activity = Some(wake_now);
                            }
                            PollWakeReason::Timeout => {}
                        }
                        let active_elapsed =
                            last_activity.map(|at| wake_now.saturating_duration_since(at));
                        let hid_idle = (interval == DEFAULT_CAPTURE_POLL_INTERVAL
                            && !active_elapsed
                                .is_some_and(|elapsed| elapsed < ADAPTIVE_POLL_ACTIVE_WINDOW))
                        .then(platform::hid_idle_duration)
                        .flatten();
                        delay = adaptive_poll_interval(interval, hid_idle, active_elapsed);
                    }
                    if !app
                        .state::<AppState>()
                        .clipboard_enabled
                        .load(Ordering::SeqCst)
                    {
                        retry_state.reset();
                        pending_rich = None;
                        continue;
                    }
                    let state = app.state::<AppState>();
                    // Skip waking the main thread and taking clipboard_writes when NSPasteboard.changeCount is unchanged.
                    if state.selection_copy_busy.load(Ordering::SeqCst)
                        || platform::clipboard_version()
                            == state.clipboard_version.load(Ordering::SeqCst)
                    {
                        pending_rich = None;
                        continue;
                    }
                    // Keep exclusions stable from the pre-read check through persistence.
                    let _write = state.clipboard_writes.lock().await;
                    if !state.clipboard_enabled.load(Ordering::SeqCst)
                        || state.selection_copy_busy.load(Ordering::SeqCst)
                        || platform::clipboard_version()
                            == state.clipboard_version.load(Ordering::SeqCst)
                    {
                        pending_rich = None;
                        continue;
                    }
                    let settle_snapshot = pending_rich.clone();
                    let now = std::time::Instant::now();
                    last_activity = Some(now);
                    delay = interval;
                    let mut read = on_main(&app, move |app| {
                        let state = app.state::<AppState>();
                        if !state.clipboard_enabled.load(Ordering::SeqCst) {
                            return Ok(PollReadOutcome::Idle);
                        }
                        let mut sample = None;
                        if nami::lock_or_recover(&state.clipboard_recording_types).any() {
                            let probe = {
                                let custom_types =
                                    platform::capabilities().ignored_pasteboard_types;
                                let options = nami::lock_or_recover(&state.clipboard_options);
                                platform::probe_clipboard_rich_settle(
                                    |bundle_id| options.excludes(bundle_id),
                                    |kind| custom_types && options.ignores_pasteboard_type(kind),
                                    settle_snapshot.as_ref().map(|state| state.last_probe),
                                    &mut sample,
                                )
                            };
                            match probe {
                                Ok(Some(probe))
                                    if !RichSettleTracker::ready_to_capture(
                                        settle_snapshot.as_ref(),
                                        &probe,
                                        now,
                                    ) =>
                                {
                                    return Ok(PollReadOutcome::WaitRich(probe));
                                }
                                Ok(_) => {}
                                Err(error) => return Err(error.to_owned()),
                            }
                        }
                        let self_ocr_source_id = if platform::frontmost_is_self() {
                            let regions = nami::lock_or_recover(&state.windows);
                            (regions.clipboard_visible
                                && regions.clipboard_detail_visible
                                && !regions.records_editor_open)
                                .then(|| regions.clipboard_detail_id.clone())
                                .flatten()
                        } else {
                            None
                        };
                        let mut remaining = platform::RemainingFiles::default();
                        observe_pending(
                            &state.clipboard_version,
                            platform::clipboard_version(),
                            state.selection_copy_busy.load(Ordering::SeqCst),
                            || {
                                if nami::lock_or_recover(&state.clipboard_recording_types).any() {
                                    let custom_types =
                                        platform::capabilities().ignored_pasteboard_types;
                                    let options = nami::lock_or_recover(&state.clipboard_options);
                                    platform::read_clipboard_filtered(
                                        |bundle_id| options.excludes(bundle_id),
                                        |kind| {
                                            custom_types && options.ignores_pasteboard_type(kind)
                                        },
                                        options.capture_size_limits(),
                                        sample,
                                        Some(&mut remaining),
                                    )
                                } else {
                                    Ok(None)
                                }
                            },
                        )
                        .map(|pending| match pending {
                            Some((baseline, capture)) if remaining.pending() => {
                                PollReadOutcome::MoreFiles(baseline, capture, remaining)
                            }
                            Some((baseline, capture)) => {
                                PollReadOutcome::Captured(baseline, capture, self_ocr_source_id)
                            }
                            None => PollReadOutcome::Idle,
                        })
                        .map_err(str::to_owned)
                    })
                    .await;
                    let (baseline, capture, self_ocr_source_id) = loop {
                        match read {
                            Ok(Ok(PollReadOutcome::MoreFiles(baseline, capture, files))) => {
                                read = on_main(&app, move |app| {
                                    read_next_file_batch(&app, baseline, capture, files)
                                })
                                .await;
                            }
                            Ok(Ok(PollReadOutcome::Captured(
                                baseline,
                                capture,
                                self_ocr_source_id,
                            ))) => {
                                pending_rich = None;
                                break (baseline, capture, self_ocr_source_id);
                            }
                            Ok(Ok(PollReadOutcome::WaitRich(probe))) => {
                                RichSettleTracker::observe(&mut pending_rich, probe, now);
                                // An early panel-open poll must not restart the full wait.
                                if let Some(tracker) = &pending_rich {
                                    delay = tracker.next_probe_delay(interval, now);
                                }
                                retry_state.reset();
                                drop(_write);
                                continue 'poll;
                            }
                            Ok(Ok(PollReadOutcome::Idle)) => {
                                pending_rich = None;
                                retry_state.reset();
                                continue 'poll;
                            }
                            Ok(Err(error)) | Err(error) => {
                                drop(_write);
                                if error == "clipboard_changed" {
                                    pending_rich = None;
                                    retry_state.reset();
                                } else {
                                    retry_capture(&app, error, &mut retry_state).await;
                                }
                                continue 'poll;
                            }
                        }
                    };
                    if !state.clipboard_enabled.load(Ordering::SeqCst)
                        || state.clipboard_version.load(Ordering::SeqCst) != baseline
                    {
                        continue;
                    }
                    let (capture_limits, ignore_secrets, ignore_regexps) = {
                        let options = nami::lock_or_recover(&state.clipboard_options);
                        let (ignore_secrets, ignore_regexps) = options.text_filter_snapshot();
                        (
                            options.capture_size_limits(),
                            ignore_secrets,
                            ignore_regexps,
                        )
                    };
                    let mut capture = capture;
                    let captured_version = capture.version;
                    let root = match image_root(&app) {
                        Ok(root) => root,
                        Err(error) => {
                            drop(capture);
                            drop(_write);
                            retry_capture(&app, error, &mut retry_state).await;
                            continue;
                        }
                    };
                    let blobs_dir = blob_root(&app).ok();
                    let types = *nami::lock_or_recover(&state.clipboard_recording_types);
                    let worker = app.clone();
                    let auto_index = platform::capabilities().image_ocr
                        && nami::lock_or_recover(&state.clipboard_options).auto_image_ocr;
                    let index_epoch = state.image_index_epoch.load(Ordering::SeqCst);
                    let result = tauri::async_runtime::spawn_blocking(move || {
                        let capture_ignored =
                            !apply_capture_size_limits(&mut capture.payload, capture_limits)
                                || payload_ignored_by_text_rules(&capture.payload, |text| {
                                    crate::clipboard_preferences::matches_text_filter(
                                        ignore_secrets,
                                        &ignore_regexps,
                                        text,
                                    )
                                });
                        if capture_ignored {
                            return Ok::<Option<(bool, Option<String>, Option<String>)>, String>(
                                None,
                            );
                        }
                        let live_title = crate::tray_menu::format_recent_copy_title_for_payload(
                            &capture.payload,
                        );
                        let had_image =
                            matches!(capture.payload, platform::ClipboardPayload::Image { .. });
                        let mut index_job = Ok(None);
                        let saved = persist_capture_with_meta(
                            &root,
                            blobs_dir.as_deref(),
                            capture,
                            types,
                            |record,
                             representation,
                             formatting,
                             directory_paths,
                             prepared_blobs,
                             image_meta| {
                                let state = worker.state::<AppState>();
                                if let Some(error) =
                                    nami::lock_or_recover(&state.storage_error).clone()
                                {
                                    return Err(error);
                                }
                                let mut database = nami::lock_or_recover(&state.database);
                                let db = database.as_mut().ok_or("storage_unavailable")?;
                                let record_override = resolve_ocr_source_override(
                                    db,
                                    record,
                                    self_ocr_source_id.as_deref(),
                                );
                                let effective = record_override.as_ref().unwrap_or(record);
                                let usable_blobs =
                                    db.blob_root().is_some().then_some(prepared_blobs).flatten();
                                let persisted = db.clipboard_insert_capture_meta_prepared(
                                    effective,
                                    representation,
                                    formatting,
                                    directory_paths,
                                    usable_blobs,
                                )?;
                                if let Some((width, height, bytes)) = image_meta {
                                    let _ = db.clipboard_set_image_dimensions(
                                        &persisted.id,
                                        width,
                                        height,
                                        bytes,
                                    );
                                }
                                // OCR lookup happens after commit; its failure must not trigger image cleanup.
                                index_job = pending_image_index_meta(
                                    db,
                                    &persisted.id,
                                    &persisted.kind,
                                    &record.text,
                                    directory_paths.unwrap_or(&[]),
                                    auto_index,
                                );
                                Ok(())
                            },
                        )?;
                        if had_image {
                            platform::release_allocator_memory();
                        }
                        index_job.map(|job| Some((saved, job, live_title)))
                    })
                    .await
                    .map_err(|_| "storage_worker".to_owned())
                    .and_then(|result| result);
                    if matches!(result, Ok(None)) {
                        acknowledge(&state.clipboard_version, baseline, captured_version);
                        retry_state.reset();
                        continue;
                    }
                    if matches!(result, Ok(Some((true, _, _)))) {
                        crate::clipboard_preferences::enforce_history_live_capture_locked(&app)
                            .await;
                    }
                    if let Ok(Some((_, Some(id), _))) = &result {
                        enqueue_image_index_job(
                            &state.image_index_jobs,
                            &index_tx,
                            id,
                            index_epoch,
                        );
                    }
                    drop(_write);
                    match result {
                        Ok(Some((saved, _, live_title))) => {
                            // A slow save already spent the polling interval. Check the latest
                            // version next, without queueing missed ticks or overlapping captures.
                            delay = interval.saturating_sub(now.elapsed());
                            acknowledge(&state.clipboard_version, baseline, captured_version);
                            retry_state.reset();
                            if saved {
                                crate::tray_menu::sync_live_recent_copy_title(&app, live_title);
                                let _ = changed_without_tray_sync(&app);
                            }
                        }
                        Ok(None) => unreachable!("ignored captures continue above"),
                        Err(error) => {
                            if !retryable(&error) {
                                acknowledge(&state.clipboard_version, baseline, captured_version);
                            }
                            retry_capture(&app, error, &mut retry_state).await;
                        }
                    }
                }
            }
        })
        .await;
    });
}

fn pending_image_index_meta(
    db: &HistoryDatabase,
    id: &str,
    kind: &str,
    text: &str,
    directory_paths: &[String],
    auto_index: bool,
) -> Result<Option<String>, String> {
    if !auto_index {
        return Ok(None);
    }
    let eligible = kind == "image"
        || (kind == "files"
            && clipboard::single_raster_image_file_path_with_dirs(text, directory_paths).is_some());
    if !eligible {
        return Ok(None);
    }
    Ok(db.clipboard_ocr_text(id)?.is_none().then(|| id.to_owned()))
}

#[cfg(test)]
fn pending_image_index(
    db: &HistoryDatabase,
    saved: ClipboardRecord,
    directory_paths: &[String],
    auto_index: bool,
) -> Result<Option<String>, String> {
    pending_image_index_meta(
        db,
        &saved.id,
        &saved.kind,
        &saved.text,
        directory_paths,
        auto_index,
    )
}

fn payload_ignored_by_text_rules(
    payload: &platform::ClipboardPayload,
    ignores: impl FnOnce(&str) -> bool,
) -> bool {
    match payload {
        platform::ClipboardPayload::Text(text)
        | platform::ClipboardPayload::RichText { text, .. } => ignores(text),
        _ => false,
    }
}

/// Applies capture size limits in place.
/// Returns `false` when the entry itself must be skipped (oversized plain text or image);
/// for `RichText` whose plain text fits, strips any oversized HTML/RTF attachment and falls back
/// to plain text if neither rich attachment remains.
fn apply_capture_size_limits(
    payload: &mut platform::ClipboardPayload,
    limits: clipboard::CaptureSizeLimits,
) -> bool {
    match payload {
        platform::ClipboardPayload::Text(text) => !limits.exceeds_text(text.len()),
        platform::ClipboardPayload::RichText { text, formatting } => {
            if limits.exceeds_text(text.len()) {
                return false;
            }
            if formatting
                .html
                .as_deref()
                .is_some_and(|bytes| limits.exceeds_text(bytes.len()))
            {
                formatting.html = None;
            }
            if formatting
                .rtf
                .as_deref()
                .is_some_and(|bytes| limits.exceeds_text(bytes.len()))
            {
                formatting.rtf = None;
            }
            if !formatting.valid() {
                let plain = std::mem::take(text);
                *payload = platform::ClipboardPayload::Text(plain);
            }
            true
        }
        platform::ClipboardPayload::Image { bytes, .. } => !limits.exceeds_image(bytes.len()),
        platform::ClipboardPayload::Files(_) | platform::ClipboardPayload::FilesImage { .. } => {
            true
        }
    }
}

fn capture_error(app: &AppHandle, error: &str) {
    if let Some(view) = app.get_webview("clipboard") {
        let _ = view.emit("clipboard_capture_error", error);
    }
}

fn allows_internal_text_copy(
    enabled: bool,
    text_type_enabled: bool,
    capture_limits: clipboard::CaptureSizeLimits,
    ignore_secrets: bool,
    ignore_regexps: &[regex::Regex],
    text: &str,
) -> bool {
    enabled
        && text_type_enabled
        && !capture_limits.exceeds_text(text.len())
        && !crate::clipboard_preferences::matches_text_filter(ignore_secrets, ignore_regexps, text)
}

pub(crate) fn should_persist_internal_text_copy(state: &AppState, text: &str) -> bool {
    let enabled = state.clipboard_enabled.load(Ordering::SeqCst);
    let text_type_enabled = nami::lock_or_recover(&state.clipboard_recording_types).text;
    let (capture_limits, ignore_secrets, ignore_regexps) = {
        let options = nami::lock_or_recover(&state.clipboard_options);
        let (ignore_secrets, ignore_regexps) = options.text_filter_snapshot();
        (
            options.capture_size_limits(),
            ignore_secrets,
            ignore_regexps,
        )
    };
    allows_internal_text_copy(
        enabled,
        text_type_enabled,
        capture_limits,
        ignore_secrets,
        &ignore_regexps,
        text,
    )
}

pub(crate) fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|_| "storage_unavailable".into())
}

pub(crate) fn image_root(app: &AppHandle) -> Result<PathBuf, String> {
    app_data_dir(app).map(|root| root.join("resources").join("clipboard-images"))
}

pub(crate) fn blob_root(app: &AppHandle) -> Result<PathBuf, String> {
    app_data_dir(app).map(|root| root.join("resources").join("clipboard-blobs"))
}

pub(crate) async fn persist_screenshot_image_copy(
    app: &AppHandle,
    bytes: Vec<u8>,
    ocr_text: Option<String>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    if !state.clipboard_enabled.load(Ordering::SeqCst) {
        return Ok(());
    }
    let types = *nami::lock_or_recover(&state.clipboard_recording_types);
    if !types.image {
        return Ok(());
    }
    let capture_limits = nami::lock_or_recover(&state.clipboard_options).capture_size_limits();
    if capture_limits.exceeds_image(bytes.len()) {
        return Ok(());
    }
    let root = image_root(app)?;
    let worker = app.clone();
    let capture = platform::ClipboardCapture {
        version: 0,
        payload: platform::ClipboardPayload::Image {
            bytes,
            extension: "png".into(),
        },
        source_app: Some(serde_json::json!({ "name": "Nami" })),
    };
    let saved = tauri::async_runtime::spawn_blocking(move || {
        persist_capture_with_meta(
            &root,
            None,
            capture,
            types,
            |record, representation, formatting, directory_paths, _, image_meta| {
                let state = worker.state::<AppState>();
                if let Some(error) = nami::lock_or_recover(&state.storage_error).clone() {
                    return Err(error);
                }
                let mut database = nami::lock_or_recover(&state.database);
                let db = database.as_mut().ok_or("storage_unavailable")?;
                let persisted = db.clipboard_insert_capture_with_dirs(
                    record,
                    representation,
                    formatting.as_ref(),
                    directory_paths,
                )?;
                if let Some((width, height, bytes)) = image_meta {
                    let _ = db.clipboard_set_image_dimensions(&persisted.id, width, height, bytes);
                }
                if let Some(text) = ocr_text.as_deref().filter(|value| !value.trim().is_empty()) {
                    let _ = db.clipboard_index_image(&persisted.id, &persisted.fingerprint, text);
                }
                Ok(())
            },
        )
    })
    .await
    .map_err(|_| "storage_worker".to_owned())??;
    if saved {
        crate::clipboard_preferences::enforce_history_live_capture_locked(app).await;
        let _ = changed(app);
    }
    Ok(())
}

#[cfg(any(
    test,
    all(
        feature = "ui-tests",
        target_os = "macos",
        not(feature = "portable-ui")
    )
))]
pub(crate) fn persist_capture(
    database: &mut HistoryDatabase,
    root: &Path,
    capture: platform::ClipboardCapture,
) -> Result<(), String> {
    persist_capture_with_meta(
        root,
        None,
        capture,
        RecordingTypes::default(),
        |record, representation, formatting, directory_paths, _, image_meta| {
            let saved = database.clipboard_insert_capture_with_dirs(
                record,
                representation,
                formatting.as_ref(),
                directory_paths,
            )?;
            if let Some((width, height, bytes)) = image_meta {
                let _ = database.clipboard_set_image_dimensions(&saved.id, width, height, bytes);
            }
            Ok(())
        },
    )
    .map(|_| ())
}

#[cfg(test)]
fn persist_capture_with(
    root: &Path,
    capture: platform::ClipboardCapture,
    types: RecordingTypes,
    insert: impl FnOnce(
        &ClipboardRecord,
        Option<&ClipboardFileRepresentation>,
        Option<&ClipboardTextFormatting>,
        Option<&[String]>,
    ) -> Result<(), String>,
) -> Result<bool, String> {
    persist_capture_with_meta(
        root,
        None,
        capture,
        types,
        |record, representation, formatting, directory_paths, _, _| {
            insert(record, representation, formatting.as_ref(), directory_paths)
        },
    )
}

#[cfg(test)]
fn persist_capture_with_blobs(
    root: &Path,
    blob_root: Option<&Path>,
    capture: platform::ClipboardCapture,
    types: RecordingTypes,
    insert: impl FnOnce(
        &ClipboardRecord,
        Option<&ClipboardFileRepresentation>,
        Option<ClipboardTextFormatting>,
        Option<&[String]>,
        Option<&nami::database::PreparedExternalBlobs>,
    ) -> Result<(), String>,
) -> Result<bool, String> {
    persist_capture_with_meta(
        root,
        blob_root,
        capture,
        types,
        |record, representation, formatting, directory_paths, prepared_blobs, _| {
            insert(
                record,
                representation,
                formatting,
                directory_paths,
                prepared_blobs,
            )
        },
    )
}

type CapturedImageMeta = (Option<u32>, Option<u32>, Option<u64>);

fn persist_capture_with_meta(
    root: &Path,
    blob_root: Option<&Path>,
    capture: platform::ClipboardCapture,
    types: RecordingTypes,
    insert: impl FnOnce(
        &ClipboardRecord,
        Option<&ClipboardFileRepresentation>,
        Option<ClipboardTextFormatting>,
        Option<&[String]>,
        Option<&nami::database::PreparedExternalBlobs>,
        Option<CapturedImageMeta>,
    ) -> Result<(), String>,
) -> Result<bool, String> {
    let mut created_image = None;
    let mut prepared_blobs = None;
    let mut image_meta: Option<CapturedImageMeta> = None;
    let representation = None;
    let mut formatting = None;
    let mut directory_paths = None;
    let (kind, text, image_path, fingerprint) = match capture.payload {
        platform::ClipboardPayload::Text(text) => {
            if !types.text {
                return Ok(false);
            }
            let fingerprint = clipboard::fingerprint("text", text.as_bytes());
            ("text", text, None, fingerprint)
        }
        platform::ClipboardPayload::RichText {
            text,
            formatting: rich,
        } => {
            if !types.text {
                return Ok(false);
            }
            let (prepared, kept) = nami::database::PreparedExternalBlobs::prepare_rich_capture(
                blob_root, &text, rich,
            )?;
            prepared_blobs = blob_root.map(|_| prepared);
            formatting = kept;
            let fingerprint = formatting.as_ref().map_or_else(
                || clipboard::fingerprint("text", text.as_bytes()),
                |rich| rich.fingerprint(&text),
            );
            ("text", text, None, fingerprint)
        }
        platform::ClipboardPayload::Files(paths)
        | platform::ClipboardPayload::FilesImage { paths, .. } => {
            if !types.files {
                return Ok(false);
            }
            let text = serde_json::to_string(&paths).map_err(|_| "storage_unavailable")?;
            directory_paths = Some(clipboard::detect_directory_paths(&paths));
            let fingerprint = clipboard::fingerprint("files", text.as_bytes());
            ("files", text, None, fingerprint)
        }
        platform::ClipboardPayload::Image { bytes, extension } => {
            if !types.image {
                return Ok(false);
            }
            let (bytes, extension) = if extension.eq_ignore_ascii_case("tiff") {
                match platform::transcode_tiff_to_png(&bytes) {
                    Some(png) => (png, "png".to_owned()),
                    None => (bytes, extension),
                }
            } else {
                (bytes, extension)
            };
            let fingerprint = clipboard::fingerprint("image", &bytes);
            let image_size = u64::try_from(bytes.len()).ok().filter(|&len| len > 0);
            let (path, created) =
                clipboard::store_image_with_hash_status(root, &bytes, &extension, &fingerprint)?;
            if created {
                created_image = Some(path.clone());
            }
            // Probe immutable dimensions outside the SQLite write transaction.
            let dims =
                platform::image_dimensions_from_bytes_or_path(&bytes, &root.join(&path)).ok();
            let (width, height) = dims.map_or((None, None), |(w, h)| (Some(w), Some(h)));
            image_meta = Some((width, height, image_size));
            ("image", String::new(), Some(path), fingerprint)
        }
    };
    if prepared_blobs.is_none() && blob_root.is_some() {
        prepared_blobs = Some(nami::database::prepare_external_blobs(
            blob_root, &text, None,
        )?);
    }
    let record = ClipboardRecord {
        id: uuid::Uuid::new_v4().to_string(),
        kind: kind.into(),
        text,
        date: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        is_favorite: false,
        is_pinned: false,
        source_app: capture.source_app,
        image_path,
        fingerprint,
    };
    let saved = insert(
        &record,
        representation.as_ref(),
        formatting,
        directory_paths.as_deref(),
        prepared_blobs.as_ref(),
        image_meta,
    );
    if saved.is_err() {
        if let Some(prepared) = &prepared_blobs {
            prepared.cleanup_created(blob_root);
        }
        if let Some(path) = created_image {
            clipboard::remove_image(root, &path)?;
        }
    }
    saved.map(|_| true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recopy_queues_only_unindexed_images() {
        for text in ["", "Indexed text"] {
            let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
            let mut image = ClipboardRecord {
                id: "original".into(),
                kind: "image".into(),
                text: "Image".into(),
                date: "2026-11-20T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: Some("fixture.png".into()),
                fingerprint: "fixture".into(),
            };
            let original = db.clipboard_insert_capture(&image, None, None).unwrap();
            assert_eq!(
                pending_image_index(&db, original, &[], false).unwrap(),
                None
            );
            image.id = "recopy".into();
            let recopy = db.clipboard_insert_capture(&image, None, None).unwrap();
            assert_eq!(
                pending_image_index(&db, recopy.clone(), &[], true).unwrap(),
                Some("original".into())
            );
            assert_eq!(
                db.clipboard_page("", false, None, 100)
                    .unwrap()
                    .total_records,
                1
            );
            db.clipboard_index_image("original", "fixture", text)
                .unwrap();
            assert_eq!(pending_image_index(&db, recopy, &[], true).unwrap(), None);
            assert_eq!(
                db.clipboard_ocr_text("original").unwrap().as_deref(),
                Some(text)
            );
        }

        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let base = std::env::temp_dir().join("nami-pending-image-files");
        let make_files_record = |id: &str, names: &[&str]| -> ClipboardRecord {
            let paths: Vec<String> = names
                .iter()
                .map(|name| base.join(name).to_string_lossy().into_owned())
                .collect();
            let text = serde_json::to_string(&paths).unwrap();
            ClipboardRecord {
                id: id.into(),
                kind: "files".into(),
                fingerprint: clipboard::fingerprint("files", text.as_bytes()),
                text,
                date: "2026-12-18T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
            }
        };

        let png = db
            .clipboard_insert_capture(&make_files_record("file-png", &["shot.png"]), None, None)
            .unwrap();
        assert_eq!(
            pending_image_index(&db, png.clone(), &[], false).unwrap(),
            None
        );
        assert_eq!(
            pending_image_index(&db, png.clone(), &[], true).unwrap(),
            Some("file-png".into())
        );

        let dir_png_path = base.join("folder.png").to_string_lossy().into_owned();
        let dir_png = db
            .clipboard_insert_capture_with_dirs(
                &make_files_record("dir-png", &["folder.png"]),
                None,
                None,
                Some(std::slice::from_ref(&dir_png_path)),
            )
            .unwrap();
        assert_eq!(
            pending_image_index(&db, dir_png, &[dir_png_path], true).unwrap(),
            None
        );

        let svg = db
            .clipboard_insert_capture(&make_files_record("file-svg", &["icon.svg"]), None, None)
            .unwrap();
        assert_eq!(pending_image_index(&db, svg, &[], true).unwrap(), None);

        let multi = db
            .clipboard_insert_capture(
                &make_files_record("file-multi", &["a.png", "b.png"]),
                None,
                None,
            )
            .unwrap();
        assert_eq!(pending_image_index(&db, multi, &[], true).unwrap(), None);

        db.clipboard_index_image(&png.id, &png.fingerprint, "indexed")
            .unwrap();
        assert_eq!(pending_image_index(&db, png, &[], true).unwrap(), None);
    }

    #[test]
    fn recording_types_skip_unselected_items_before_saving() {
        let root = Path::new("no-media-write-expected");
        let cases = [
            (
                platform::ClipboardPayload::Text("synthetic text".into()),
                RecordingTypes {
                    text: false,
                    ..Default::default()
                },
            ),
            (
                platform::ClipboardPayload::Image {
                    bytes: vec![1, 2, 3],
                    extension: "png".into(),
                },
                RecordingTypes {
                    image: false,
                    ..Default::default()
                },
            ),
            (
                platform::ClipboardPayload::Files(vec!["/nami-synthetic.txt".into()]),
                RecordingTypes {
                    files: false,
                    ..Default::default()
                },
            ),
        ];
        for (payload, types) in cases {
            let capture = platform::ClipboardCapture {
                version: 1,
                payload,
                source_app: None,
            };
            assert!(
                !persist_capture_with(root, capture, types, |_, _, _, _| panic!(
                    "filtered copy was saved"
                ))
                .unwrap()
            );
        }
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn recording_types_keep_local_image_files_in_files_and_only_raw_images_in_image() {
        let root =
            std::env::temp_dir().join(format!("nami-recording-kinds-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let bytes = include_bytes!("../../tests/fixtures/clipboard-wide.png");
        let picture = root.join("picture.png");
        std::fs::write(&picture, bytes).unwrap();
        let picture = picture.to_string_lossy().into_owned();
        let file_capture = |paths| platform::ClipboardCapture {
            version: 1,
            source_app: None,
            payload: platform::ClipboardPayload::FilesImage {
                paths,
                bytes: bytes.to_vec(),
                extension: "png".into(),
                image_fallback: false,
            },
        };
        let raw_image_capture = || platform::ClipboardCapture {
            version: 2,
            source_app: None,
            payload: platform::ClipboardPayload::Image {
                bytes: bytes.to_vec(),
                extension: "png".into(),
            },
        };
        let files_only = RecordingTypes {
            image: false,
            ..Default::default()
        };
        let images_only = RecordingTypes {
            files: false,
            ..Default::default()
        };
        let store = root.join("images");
        // Local image files follow the files toggle and never write into images/origin/.
        assert!(persist_capture_with(
            &store,
            file_capture(vec![picture.clone()]),
            files_only,
            |record, representation, formatting, _| {
                assert_eq!(record.kind, "files");
                assert!(record.image_path.is_none());
                assert!(formatting.is_none());
                assert!(representation.is_none());
                Ok(())
            }
        )
        .unwrap());
        assert!(
            !store.exists(),
            "local image file capture must not copy bytes into private image storage"
        );
        assert!(!persist_capture_with(
            &store,
            file_capture(vec![picture]),
            images_only,
            |_, _, _, _| panic!("local file must not be saved when files recording is disabled")
        )
        .unwrap());
        assert!(!persist_capture_with(
            &store,
            raw_image_capture(),
            files_only,
            |_, _, _, _| panic!(
                "raw clipboard image must not be saved when image recording is disabled"
            )
        )
        .unwrap());
        assert!(persist_capture_with(
            &store,
            raw_image_capture(),
            images_only,
            |record, representation, formatting, _| {
                assert_eq!(record.kind, "image");
                assert!(record.image_path.is_some());
                assert!(formatting.is_none());
                assert!(representation.is_none());
                Ok(())
            }
        )
        .unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn local_image_files_stay_path_references_and_fail_cleanly_when_deleted() {
        let root = std::env::temp_dir().join(format!("nami-image-kind-{}", uuid::Uuid::new_v4()));
        let store = root.join("images");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("photo.jpg");
        let jpeg = include_bytes!("../../tests/fixtures/clipboard-wide.jpg");
        std::fs::write(&source, jpeg).unwrap();
        let paths = vec![source.to_string_lossy().into_owned()];
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for payload in [
            platform::ClipboardPayload::Files(paths.clone()),
            platform::ClipboardPayload::FilesImage {
                paths: paths.clone(),
                bytes: include_bytes!("../icons/icon.png").to_vec(),
                extension: "png".into(),
                image_fallback: false,
            },
        ] {
            persist_capture(
                &mut database,
                &store,
                platform::ClipboardCapture {
                    version: 1,
                    payload,
                    source_app: None,
                },
            )
            .unwrap();
            let page = database
                .clipboard_page_filtered("", false, Some("files"), None, 100)
                .unwrap();
            assert_eq!(page.total_records, 1);
            assert_eq!(
                database
                    .clipboard_page_filtered("", false, Some("image"), None, 100)
                    .unwrap()
                    .total_records,
                1
            );
            let id = &page.records[0].id;
            let record = database.clipboard_record(id).unwrap();
            assert_eq!(record.kind, "files");
            assert!(record.image_path.is_none());
            assert!(database
                .clipboard_file_representation(id)
                .unwrap()
                .is_none());
            assert!(
                !store.exists(),
                "local image file capture must not create images/origin files"
            );
            assert_eq!(
                record_payload(&store, record, None).unwrap(),
                platform::ClipboardPayload::Files(paths.clone())
            );
        }

        let id = database
            .clipboard_page("", false, None, 100)
            .unwrap()
            .records[0]
            .id
            .clone();
        // While the original file exists: detail reports original size & dimensions, drag uses original file path.
        let live_detail = crate::clipboard_detail::enrich(
            database.clipboard_detail(&id).unwrap(),
            &store,
            true,
            None,
            &[],
        )
        .unwrap();
        assert_eq!(live_detail.files.len(), 1);
        assert!(live_detail.files[0].exists);
        assert!(live_detail.files[0].is_image);
        assert_eq!(live_detail.size, Some(jpeg.len() as u64));
        assert_eq!(
            (live_detail.width, live_detail.height),
            platform::image_dimensions(jpeg)
                .map(|(w, h)| (Some(w), Some(h)))
                .unwrap()
        );
        let live_drag = prepare_drag_payload(
            &root.join("cache"),
            record_payload(&store, database.clipboard_record(&id).unwrap(), None).unwrap(),
        )
        .unwrap();
        match live_drag {
            platform::DragItem::Files {
                paths,
                preview_image,
                ..
            } => {
                assert_eq!(paths, vec![source.clone()]);
                assert_eq!(preview_image, Some(source.clone()));
            }
            other => panic!("expected dragged image file, got {other:?}"),
        }

        // Once the original file is removed/moved: detail cleanly drops image metadata & drag fails with missing.
        std::fs::remove_file(&source).unwrap();
        let missing_detail = crate::clipboard_detail::enrich(
            database.clipboard_detail(&id).unwrap(),
            &store,
            true,
            None,
            &[],
        )
        .unwrap();
        assert_eq!(missing_detail.files.len(), 1);
        assert!(!missing_detail.files[0].exists);
        assert_eq!(
            (
                missing_detail.width,
                missing_detail.height,
                missing_detail.size
            ),
            (None, None, None)
        );
        assert_eq!(
            prepare_drag_payload(
                &root.join("cache"),
                record_payload(&store, database.clipboard_record(&id).unwrap(), None).unwrap(),
            )
            .unwrap_err(),
            "clipboard_file_missing"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn oversized_local_image_files_capture_without_decoding_and_skip_dimensions() {
        let root = std::env::temp_dir().join(format!("nami-image-bounds-{}", uuid::Uuid::new_v4()));
        let store = root.join("images");
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("large.png");
        let png = include_bytes!("../../tests/fixtures/clipboard-oversized.png");
        assert_eq!(platform::image_dimensions(png).unwrap(), (8193, 8193));
        std::fs::write(&source, png).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&source)
            .unwrap()
            .set_len(clipboard::MAX_IMAGE_BYTES as u64 + 1)
            .unwrap();
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        persist_capture(
            &mut database,
            &store,
            platform::ClipboardCapture {
                version: 1,
                payload: platform::ClipboardPayload::Files(vec![source
                    .to_string_lossy()
                    .into_owned()]),
                source_app: None,
            },
        )
        .unwrap();
        assert!(!store.exists());
        let id = database
            .clipboard_page("", false, None, 100)
            .unwrap()
            .records[0]
            .id
            .clone();
        let detail = crate::clipboard_detail::enrich(
            database.clipboard_detail(&id).unwrap(),
            &store,
            true,
            None,
            &[],
        )
        .unwrap();
        assert_eq!(detail.kind, "files");
        assert_eq!((detail.width, detail.height), (None, None));
        assert_eq!(detail.size, Some(clipboard::MAX_IMAGE_BYTES as u64 + 1));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn raw_non_png_image_payload_is_stored_verbatim_and_converts_to_png_on_paste_and_export() {
        let root = std::env::temp_dir().join(format!("nami-jpeg-kind-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let jpeg = include_bytes!("../../tests/fixtures/clipboard-wide.jpg");
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        persist_capture(
            &mut database,
            &root,
            platform::ClipboardCapture {
                version: 1,
                payload: platform::ClipboardPayload::Image {
                    bytes: jpeg.to_vec(),
                    extension: "jpg".into(),
                },
                source_app: None,
            },
        )
        .unwrap();
        let page = database
            .clipboard_page_filtered("", false, Some("image"), None, 100)
            .unwrap();
        assert_eq!(page.total_records, 1);
        let record = database.clipboard_record(&page.records[0].id).unwrap();
        let image_path = record.image_path.as_deref().unwrap();
        assert!(
            image_path.ends_with(".jpg"),
            "non-PNG image should be stored verbatim without PNG expansion, got {image_path}"
        );
        let stored = clipboard::read_image(&root, image_path).unwrap();
        assert_eq!(stored.as_slice(), jpeg);
        let detail = crate::clipboard_detail::enrich(
            database.clipboard_detail(&record.id).unwrap(),
            &root,
            false,
            None,
            &[],
        )
        .unwrap();
        assert_eq!(detail.size, Some(jpeg.len() as u64));
        assert_eq!(
            (detail.width, detail.height),
            platform::image_dimensions(jpeg)
                .map(|(w, h)| (Some(w), Some(h)))
                .unwrap()
        );

        let stored_payload = record_payload(&root, record, None).unwrap();
        let exported = export_png(stored_payload.clone()).unwrap();
        assert!(exported.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            platform::image_dimensions(&exported).unwrap(),
            platform::image_dimensions(jpeg).unwrap()
        );

        let drag_cache = root.join("cache");
        let drag = prepare_drag_payload(&drag_cache, stored_payload).unwrap();
        match drag {
            platform::DragItem::Files {
                paths,
                preview_image,
                ..
            } => {
                assert_eq!(paths.len(), 1);
                assert_eq!(preview_image.as_ref(), Some(&paths[0]));
                let drag_bytes = std::fs::read(&paths[0]).unwrap();
                assert!(drag_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
            }
            other => panic!("expected dragged image file, got {other:?}"),
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prepared_capture_preserves_external_formats_dedup_and_failure_cleanup() {
        let root = std::env::temp_dir().join(format!("nami-formats-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&path).unwrap();
        let blobs = db.blob_root().unwrap().to_owned();
        let large = clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 1;
        for (i, (html, rtf)) in [(large, large), (large, 12), (12, large)]
            .into_iter()
            .enumerate()
        {
            let rich = ClipboardTextFormatting {
                html: Some(vec![b'h'; html]),
                rtf: Some(vec![b'r'; rtf]),
            };
            let capture = |formatting| platform::ClipboardCapture {
                payload: platform::ClipboardPayload::RichText {
                    text: "same body".into(),
                    formatting,
                },
                ..synthetic_capture(1)
            };
            let mut saved_id = None;
            for _ in 0..2 {
                persist_capture_with_blobs(
                    &root,
                    Some(&blobs),
                    capture(rich.clone()),
                    RecordingTypes::default(),
                    |r, rep, fmt, dirs, prep| {
                        assert_eq!(r.fingerprint, rich.fingerprint("same body"));
                        let meta =
                            db.clipboard_insert_capture_meta_prepared(r, rep, fmt, dirs, prep)?;
                        if let Some(id) = &saved_id {
                            assert_eq!(&meta.id, id);
                        }
                        saved_id = Some(meta.id);
                        Ok(())
                    },
                )
                .unwrap();
            }
            let reader = HistoryDatabase::open_read_only(&path).unwrap();
            assert_eq!(
                reader
                    .clipboard_page("", false, None, 10)
                    .unwrap()
                    .total_records,
                i + 1
            );
            assert_eq!(
                reader
                    .clipboard_text_formatting(&saved_id.unwrap())
                    .unwrap(),
                Some(rich)
            );
            let fresh = vec![b'z'; large];
            let hash = clipboard::fingerprint("blob", &fresh);
            let fresh_path = blobs.join(&hash[..2]).join(format!("{hash}.blob"));
            let shared = vec![b'h'; large];
            let shared_path = blobs.join(clipboard::store_blob(&blobs, &shared).unwrap());
            assert!(persist_capture_with_blobs(
                &root,
                Some(&blobs),
                capture(ClipboardTextFormatting {
                    html: Some(shared),
                    rtf: Some(fresh)
                }),
                RecordingTypes::default(),
                |_, _, _, _, _| {
                    assert!(fresh_path.exists());
                    Err("storage_unavailable".into())
                }
            )
            .is_err());
            assert!(!fresh_path.exists());
            assert!(shared_path.exists());
        }
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "isolated capture, exact search and retention soak; run one profile per process"]
    fn benchmark_clipboard_capture_soak() {
        use clipboard::{ClipboardSearchMode, ClipboardSearchOptions, HistoryPolicy};
        use std::time::Instant;

        let case = std::env::var("NAMI_CAPTURE_PROFILE").unwrap_or_else(|_| "mixed".into());
        let rounds =
            std::env::var("NAMI_CAPTURE_ROUNDS").map_or(64, |v| v.parse::<usize>().unwrap());
        assert!((3..=2048).contains(&rounds));
        let root = std::env::temp_dir().join(format!("nami-soak-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&path).unwrap();
        let reader = HistoryDatabase::open_read_only(&path).unwrap();
        let blobs = db.blob_root().unwrap().to_owned();
        let policy = HistoryPolicy {
            limit: 16,
            ..Default::default()
        };
        let mut save = Vec::new();
        let mut search = Vec::new();
        for i in 0..=rounds {
            let mut text = match case.as_str() {
                "small" => "Short daily note".into(),
                "ascii" => "Abc def ".repeat(125_000),
                "large" => "Abc def ".repeat(1_875_000),
                "spaces" => " ".repeat(15_000_000),
                "rich" => "a".repeat(4_000_000),
                "mixed" => "剪贴板 İΣ ETA 中文 测试 Abc def 1234\n".repeat(20_000),
                _ => panic!("unknown capture profile"),
            };
            let needle = format!("endmark{i:06}");
            text.replace_range(text.len() - needle.len().., &needle);
            let payload = if case == "rich" {
                platform::ClipboardPayload::RichText {
                    text,
                    formatting: ClipboardTextFormatting {
                        html: Some(vec![b'h'; 4_000_000]),
                        rtf: Some(vec![b'r'; 4_000_000]),
                    },
                }
            } else {
                platform::ClipboardPayload::Text(text)
            };
            let capture = platform::ClipboardCapture {
                version: i as i64,
                payload,
                source_app: None,
            };
            let start = Instant::now();
            assert!(persist_capture_with_blobs(
                &root,
                Some(&blobs),
                capture,
                RecordingTypes::default(),
                |r, rep, fmt, dirs, prep| {
                    db.clipboard_insert_capture_meta_prepared(r, rep, fmt, dirs, prep)
                        .map(|_| ())
                }
            )
            .unwrap());
            let saved = start.elapsed();
            let start = Instant::now();
            let page = reader
                .clipboard_page_with_search(
                    &needle,
                    false,
                    None,
                    None,
                    50,
                    ClipboardSearchOptions {
                        mode: ClipboardSearchMode::Exact,
                        ..Default::default()
                    },
                )
                .unwrap();
            let searched = start.elapsed();
            assert_eq!(page.total_records, 1);
            assert_eq!(page.records[0].has_rich_text, case == "rich");
            if i > 0 {
                save.push(saved.as_secs_f64() * 1000.);
                search.push(searched.as_secs_f64() * 1000.);
            }
            let (removed, _, _, paths) = db
                .clipboard_cleanup_with_media_and_blobs(Some(policy), 0, None, None)
                .unwrap();
            assert_eq!(removed, usize::from(i >= policy.limit as usize));
            for rel in paths {
                clipboard::remove_blob(&blobs, &rel).unwrap();
            }
        }
        for (phase, mut times) in [("save", save), ("search", search)] {
            times.sort_by(f64::total_cmp);
            println!(
                "{case} {phase} n={rounds} p50={:.4} p95={:.4} ms",
                times[(rounds - 1) / 2],
                times[(rounds * 95).div_ceil(100) - 1]
            );
        }
        assert_eq!(
            reader
                .clipboard_page("", false, None, 50)
                .unwrap()
                .total_records,
            (rounds + 1).min(16)
        );
        drop(reader);
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    #[ignore = "explicit synthetic image capture and durable-write performance measurement"]
    fn benchmark_image_file_capture() {
        let root =
            std::env::temp_dir().join(format!("nami-image-performance-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("screenshot.png");
        let bytes = include_bytes!("../../tests/fixtures/clipboard-wide.png");
        std::fs::write(&source, bytes).unwrap();
        let mut database = HistoryDatabase::open(&root.join("history.sqlite3")).unwrap();
        let mut samples = Vec::new();
        for version in 0..31 {
            let started = std::time::Instant::now();
            persist_capture(
                &mut database,
                &root,
                platform::ClipboardCapture {
                    version,
                    payload: platform::ClipboardPayload::Files(vec![source
                        .to_string_lossy()
                        .into_owned()]),
                    source_app: None,
                },
            )
            .unwrap();
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        let first = samples.remove(0);
        samples.sort_by(f64::total_cmp);
        let report = serde_json::json!({"scope":"synthetic 2048x256 PNG file; path-only files capture and SQLite FULL commit; no UI or polling interval", "firstMs":first,"p50Ms":samples[15],"p95Ms":samples[28],"samples":samples.len(),"imageBytes":bytes.len()});
        std::fs::write(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target/clipboard-image-capture-benchmark.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
        println!("{report}");
        assert_eq!(
            database
                .clipboard_page_filtered("", false, Some("files"), None, 100)
                .unwrap()
                .total_records,
            1
        );
        drop(database);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    #[ignore = "explicit synthetic JPEG path-only capture vs verbatim copy vs legacy PNG normalization measurement"]
    fn benchmark_jpeg_verbatim_vs_png_normalization() {
        let root =
            std::env::temp_dir().join(format!("nami-jpeg-benchmark-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        // Synthesize a deterministic 2560x1440 photographic-texture BMP and encode it as JPEG (q=85).
        let width: u32 = 2560;
        let height: u32 = 1440;
        let row_bytes = (width as usize) * 3;
        let pixel_bytes = row_bytes * (height as usize);
        let file_size = 54 + pixel_bytes;
        let mut bmp = Vec::with_capacity(file_size);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&(file_size as u32).to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&(width as i32).to_le_bytes());
        bmp.extend_from_slice(&(height as i32).to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&24u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
        bmp.extend_from_slice(&2835i32.to_le_bytes());
        bmp.extend_from_slice(&2835i32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        for y in 0..height {
            for x in 0..width {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let grain = (state & 0x1f) as u8;
                let r = (((x * 255) / width) as u8).saturating_add(grain);
                let g = (((y * 255) / height) as u8).saturating_add(grain >> 1);
                let b = ((((x ^ y) & 0xff) as u8) / 2).saturating_add(grain);
                bmp.push(b);
                bmp.push(g);
                bmp.push(r);
            }
        }
        let bmp_path = root.join("synthetic-2560x1440.bmp");
        let jpg_path = root.join("synthetic-2560x1440.jpg");
        std::fs::write(&bmp_path, &bmp).unwrap();
        let status = std::process::Command::new("sips")
            .args([
                "-s",
                "format",
                "jpeg",
                "-s",
                "formatOptions",
                "85",
                bmp_path.to_str().unwrap(),
                "--out",
                jpg_path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(status.status.success(), "sips jpeg encoding failed");
        let jpg_bytes = std::fs::read(&jpg_path).unwrap();

        let mut legacy_ms = Vec::new();
        let mut verbatim_ms = Vec::new();
        let mut path_only_ms = Vec::new();
        let mut legacy_png_len = 0usize;
        for round in 0..11 {
            let legacy_root = root.join(format!("legacy-{round}"));
            let t0 = std::time::Instant::now();
            let raw = clipboard::read_file_preview(&jpg_path).unwrap();
            let (w, h) = platform::image_dimensions(&raw).unwrap();
            let png = platform::clipboard_image_preview(&raw, w.max(h)).unwrap();
            legacy_png_len = png.len();
            let _ = clipboard::store_image(&legacy_root, &png, "png").unwrap();
            legacy_ms.push(t0.elapsed().as_secs_f64() * 1000.0);

            let verbatim_root = root.join(format!("verbatim-{round}"));
            let t1 = std::time::Instant::now();
            let raw = clipboard::read_file_preview(&jpg_path).unwrap();
            let _ = platform::image_dimensions(&raw).unwrap();
            let _ = clipboard::store_image(&verbatim_root, &raw, "jpg").unwrap();
            verbatim_ms.push(t1.elapsed().as_secs_f64() * 1000.0);

            let path_root = root.join(format!("path-only-{round}"));
            let mut db =
                HistoryDatabase::open(&root.join(format!("path-only-{round}.sqlite3"))).unwrap();
            let t2 = std::time::Instant::now();
            persist_capture(
                &mut db,
                &path_root,
                platform::ClipboardCapture {
                    version: round as i64,
                    payload: platform::ClipboardPayload::Files(vec![jpg_path
                        .to_string_lossy()
                        .into_owned()]),
                    source_app: None,
                },
            )
            .unwrap();
            path_only_ms.push(t2.elapsed().as_secs_f64() * 1000.0);
        }
        legacy_ms.remove(0);
        verbatim_ms.remove(0);
        path_only_ms.remove(0);
        legacy_ms.sort_by(f64::total_cmp);
        verbatim_ms.sort_by(f64::total_cmp);
        path_only_ms.sort_by(f64::total_cmp);
        let report = serde_json::json!({
            "dimensions": [width, height],
            "jpegBytes": jpg_bytes.len(),
            "legacyPngBytes": legacy_png_len,
            "pathOnlyPrivateBytes": 0,
            "sizeRatio": (legacy_png_len as f64) / (jpg_bytes.len() as f64),
            "legacyMedianMs": legacy_ms[legacy_ms.len() / 2],
            "verbatimMedianMs": verbatim_ms[verbatim_ms.len() / 2],
            "pathOnlyMedianMs": path_only_ms[path_only_ms.len() / 2],
            "rounds": legacy_ms.len(),
        });
        println!("{report}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn file_icons_multiple_images_and_text_paths_do_not_override_file_semantics() {
        let root = std::env::temp_dir().join(format!("nami-file-kind-{}", uuid::Uuid::new_v4()));
        let store = root.join("images");
        std::fs::create_dir_all(&root).unwrap();
        let ordinary = root.join("not-an-image.png");
        let picture = root.join("actual-image.txt");
        std::fs::write(&ordinary, b"a synthetic ordinary file").unwrap();
        std::fs::write(
            &picture,
            include_bytes!("../../tests/fixtures/clipboard-wide.png"),
        )
        .unwrap();
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for paths in [
            vec![ordinary.clone()],
            vec![root.clone()],
            vec![picture.clone(), ordinary],
            vec![picture.clone(), picture.clone()],
        ] {
            let paths: Vec<String> = paths
                .into_iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            persist_capture(
                &mut database,
                &store,
                platform::ClipboardCapture {
                    version: 1,
                    payload: platform::ClipboardPayload::FilesImage {
                        paths: paths.clone(),
                        bytes: include_bytes!("../icons/icon.png").to_vec(),
                        extension: "png".into(),
                        image_fallback: false,
                    },
                    source_app: None,
                },
            )
            .unwrap();
            let page = database.clipboard_page("", false, None, 100).unwrap();
            let id = &page.records[0].id;
            let record = database.clipboard_record(id).unwrap();
            assert_eq!(record.kind, "files");
            assert_eq!(
                serde_json::from_str::<Vec<String>>(&record.text).unwrap(),
                paths
            );
            assert!(database
                .clipboard_file_representation(id)
                .unwrap()
                .is_none());
            assert_eq!(
                record_payload(&store, record, None).unwrap(),
                platform::ClipboardPayload::Files(paths)
            );
        }
        assert!(!store.exists());
        persist_capture(
            &mut database,
            &store,
            platform::ClipboardCapture {
                version: 1,
                payload: platform::ClipboardPayload::Text(picture.to_string_lossy().into_owned()),
                source_app: None,
            },
        )
        .unwrap();
        assert_eq!(
            database
                .clipboard_page_filtered("", false, Some("text"), None, 100)
                .unwrap()
                .total_records,
            1
        );
        assert_eq!(
            database
                .clipboard_page_filtered("", false, Some("image"), None, 100)
                .unwrap()
                .total_records,
            1
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn raw_image_preparation_stays_outside_sql_and_cleans_up_after_failed_commit() {
        let root =
            std::env::temp_dir().join(format!("nami-image-rollback-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let bytes = include_bytes!("../../tests/fixtures/clipboard-wide.png").to_vec();
        let database = std::sync::Mutex::new(HistoryDatabase::open(Path::new(":memory:")).unwrap());
        let snapshot = std::cell::RefCell::new(String::new());
        let result = persist_capture_with(
            &root,
            platform::ClipboardCapture {
                version: 1,
                payload: platform::ClipboardPayload::Image {
                    bytes,
                    extension: "png".into(),
                },
                source_app: None,
            },
            RecordingTypes::default(),
            |record, representation, _formatting, _dirs| {
                let _guard = database
                    .try_lock()
                    .expect("file IO and image storage must precede the SQL lock");
                assert_eq!(record.kind, "image");
                assert!(representation.is_none());
                let path = record.image_path.clone().unwrap();
                assert!(root.join(&path).is_file());
                *snapshot.borrow_mut() = path;
                Err("storage_busy".into())
            },
        );
        assert_eq!(result.unwrap_err(), "storage_busy");
        assert!(!root.join(snapshot.into_inner()).exists());
        assert!(database
            .lock()
            .unwrap()
            .clipboard_page("", false, None, 100)
            .unwrap()
            .records
            .is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
    fn synthetic_capture(version: i64) -> platform::ClipboardCapture {
        platform::ClipboardCapture {
            version,
            payload: platform::ClipboardPayload::Text("Synthetic new copy".into()),
            source_app: None,
        }
    }

    #[test]
    fn read_failure_remains_pending_for_the_same_version() {
        let handled = AtomicI64::new(7);
        assert!(observe_pending(&handled, 8, false, || Err("clipboard_read")).is_err());
        let next = observe_pending(&handled, 8, false, || Ok(Some(synthetic_capture(8)))).unwrap();
        assert!(
            next.is_some(),
            "a transient read failure must not consume the copy"
        );
    }

    #[test]
    fn persistence_failure_leaves_capture_pending() {
        let handled = AtomicI64::new(7);
        let first = observe_pending(&handled, 8, false, || Ok(Some(synthetic_capture(8)))).unwrap();
        assert!(first.is_some());
        assert_eq!(
            handled.load(Ordering::SeqCst),
            7,
            "reading is not a database commit"
        );
        assert!(
            observe_pending(&handled, 8, false, || Ok(Some(synthetic_capture(8))))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn temporary_selection_copy_is_not_read_or_acknowledged() {
        let handled = AtomicI64::new(7);
        assert!(observe_pending(&handled, 8, true, || panic!(
            "temporary selection must not be captured"
        ))
        .unwrap()
        .is_none());
        assert_eq!(handled.load(Ordering::SeqCst), 7);
        assert!(
            observe_pending(&handled, 8, false, || Ok(Some(synthetic_capture(8))))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn ax_busy_does_not_pause_an_external_copy_or_consume_it_before_commit() {
        let state = AppState::default();
        state.selection_busy.store(true, Ordering::SeqCst);
        state.clipboard_version.store(7, Ordering::SeqCst);
        let (baseline, capture) = observe_pending(&state.clipboard_version, 8, false, || {
            Ok(Some(synthetic_capture(8)))
        })
        .unwrap()
        .expect("AX reads cannot block an independent external copy");
        assert_eq!(state.clipboard_version.load(Ordering::SeqCst), 7);
        assert!(state.selection_busy.load(Ordering::SeqCst));
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        persist_capture(&mut database, Path::new("unused-for-text-capture"), capture).unwrap();
        acknowledge(&state.clipboard_version, baseline, 8);
        assert_eq!(state.clipboard_version.load(Ordering::SeqCst), 8);
        assert!(state.selection_busy.load(Ordering::SeqCst));
        let records = database
            .clipboard_page("", false, None, 100)
            .unwrap()
            .records;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].text, "Synthetic new copy");
    }

    #[test]
    fn ax_only_activity_neither_reads_nor_acknowledges_an_unchanged_clipboard() {
        let state = AppState::default();
        state.clipboard_version.store(7, Ordering::SeqCst);
        for busy in [true, false] {
            state.selection_busy.store(busy, Ordering::SeqCst);
            assert!(
                observe_pending(&state.clipboard_version, 7, false, || panic!(
                    "AX activity did not change the clipboard"
                ))
                .unwrap()
                .is_none()
            );
            assert_eq!(state.clipboard_version.load(Ordering::SeqCst), 7);
        }
    }

    #[test]
    fn permanent_capture_errors_are_reported_once_without_rereading_the_payload() {
        for error in [
            "clipboard_capture_limit",
            "clipboard_text_encoding",
            "clipboard_file_url",
        ] {
            let handled = AtomicI64::new(7);
            assert!(observe_pending(&handled, 8, false, || Err(error)).is_err());
            assert_eq!(handled.load(Ordering::SeqCst), 8);
            assert!(observe_pending(&handled, 8, false, || panic!(
                "permanent payload failure must not loop"
            ))
            .unwrap()
            .is_none());
        }
        assert!(!retryable("clipboard_image_format"));
        assert!(!retryable("clipboard_image_limit"));
        assert!(retryable("storage_busy"));
        assert!(retryable("storage_unavailable"));
    }

    #[test]
    fn a_busy_database_recovers_the_same_copy_without_another_version_change() {
        let root =
            std::env::temp_dir().join(format!("nami-capture-retry-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("test.sqlite3");
        let mut database = HistoryDatabase::open(&path).unwrap();
        let lock = rusqlite::Connection::open(&path).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        let handled = AtomicI64::new(7);
        let (_, capture) = observe_pending(&handled, 8, false, || Ok(Some(synthetic_capture(8))))
            .unwrap()
            .unwrap();
        assert_eq!(
            persist_capture(&mut database, &root, capture).unwrap_err(),
            "storage_busy"
        );
        assert_eq!(handled.load(Ordering::SeqCst), 7);
        lock.execute_batch("ROLLBACK").unwrap();
        let (baseline, capture) =
            observe_pending(&handled, 8, false, || Ok(Some(synthetic_capture(8))))
                .unwrap()
                .unwrap();
        let version = capture.version;
        persist_capture(&mut database, &root, capture).unwrap();
        acknowledge(&handled, baseline, version);
        assert_eq!(handled.load(Ordering::SeqCst), 8);
        assert_eq!(
            database
                .clipboard_page("", false, None, 100)
                .unwrap()
                .records
                .len(),
            1
        );
        drop(lock);
        drop(database);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn successful_commit_acknowledges_only_its_baseline() {
        let handled = AtomicI64::new(7);
        let (baseline, capture) =
            observe_pending(&handled, 8, false, || Ok(Some(synthetic_capture(8))))
                .unwrap()
                .unwrap();
        acknowledge(&handled, baseline, capture.version);
        assert_eq!(handled.load(Ordering::SeqCst), 8);
        assert!(observe_pending(&handled, 8, false, || panic!(
            "committed copy must not be read again"
        ))
        .unwrap()
        .is_none());
        handled.store(10, Ordering::SeqCst);
        acknowledge(&handled, baseline, capture.version);
        assert_eq!(
            handled.load(Ordering::SeqCst),
            10,
            "an in-flight save must not undo app-write suppression"
        );
    }

    #[test]
    fn excluded_content_is_acknowledged_without_persistence() {
        let handled = AtomicI64::new(7);
        assert!(observe_pending(&handled, 8, false, || Ok(None))
            .unwrap()
            .is_none());
        assert_eq!(handled.load(Ordering::SeqCst), 8);
    }

    #[test]
    fn image_preparation_and_failed_commit_cleanup_surround_only_the_database_insert() {
        let root = std::env::temp_dir().join(format!("nami-capture-lock-{}", uuid::Uuid::new_v4()));
        let database = std::sync::Mutex::new(HistoryDatabase::open(Path::new(":memory:")).unwrap());
        let bytes = b"\x89PNG\r\n\x1a\nprepared outside SQL".to_vec();
        let capture = || platform::ClipboardCapture {
            version: 1,
            payload: platform::ClipboardPayload::Image {
                bytes: bytes.clone(),
                extension: "png".into(),
            },
            source_app: None,
        };
        let hash = clipboard::fingerprint("image", &bytes);
        let relative = format!("origin/{}/{}.png", &hash[..2], hash);
        let saved = std::cell::RefCell::new(None);
        persist_capture_with(
            &root,
            capture(),
            RecordingTypes::default(),
            |record, representation, formatting, directory_paths| {
                assert_eq!(clipboard::read_image(&root, &relative).unwrap(), bytes);
                let mut guard = database
                    .try_lock()
                    .expect("preparation must not hold the SQL lock");
                *saved.borrow_mut() = Some(guard.clipboard_insert_capture_with_dirs(
                    record,
                    representation,
                    formatting,
                    directory_paths,
                )?);
                Ok(())
            },
        )
        .unwrap();
        let record = saved.into_inner().unwrap();
        let guard = database.lock().unwrap();
        assert_eq!(
            record_payload(&root, record, None).unwrap(),
            platform::ClipboardPayload::Image {
                bytes: bytes.clone(),
                extension: "png".into()
            }
        );
        drop(guard);
        let fresh = b"\x89PNG\r\n\x1a\nuncommitted outside SQL".to_vec();
        let fresh_hash = clipboard::fingerprint("image", &fresh);
        let fresh_path = format!("origin/{}/{}.png", &fresh_hash[..2], fresh_hash);
        let result = persist_capture_with(
            &root,
            platform::ClipboardCapture {
                version: 2,
                payload: platform::ClipboardPayload::Image {
                    bytes: fresh,
                    extension: "png".into(),
                },
                source_app: None,
            },
            RecordingTypes::default(),
            |record, _representation, _formatting, _dirs| {
                let guard = database
                    .try_lock()
                    .expect("resource preparation must release the SQL lock");
                assert!(root.join(record.image_path.as_deref().unwrap()).is_file());
                drop(guard);
                Err("storage_busy".into())
            },
        );
        assert_eq!(result.unwrap_err(), "storage_busy");
        assert!(!root.join(fresh_path).exists());
        assert_eq!(clipboard::read_image(&root, &relative).unwrap(), bytes);
        assert_eq!(
            database
                .try_lock()
                .unwrap()
                .clipboard_page("", false, None, 100)
                .unwrap()
                .records
                .len(),
            1
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_capture_removes_only_new_images() {
        let root =
            std::env::temp_dir().join(format!("nami-capture-failure-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("test.sqlite3");
        let mut database = HistoryDatabase::open(&path).unwrap();
        let existing = b"\x89PNG\r\n\x1a\nexisting".to_vec();
        let capture = |bytes: Vec<u8>| platform::ClipboardCapture {
            version: 1,
            payload: platform::ClipboardPayload::Image {
                bytes,
                extension: "png".into(),
            },
            source_app: None,
        };
        persist_capture(&mut database, &root, capture(existing.clone())).unwrap();
        let existing_id = database
            .clipboard_page("", false, None, 100)
            .unwrap()
            .records[0]
            .id
            .clone();
        let existing_path = database
            .clipboard_record(&existing_id)
            .unwrap()
            .image_path
            .unwrap();
        let lock = rusqlite::Connection::open(&path).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        let fresh = b"\x89PNG\r\n\x1a\nnew".to_vec();
        let hash = clipboard::fingerprint("image", &fresh);
        assert_eq!(
            persist_capture(&mut database, &root, capture(fresh)).unwrap_err(),
            "storage_busy"
        );
        assert!(!root
            .join(format!("origin/{}/{}.png", &hash[..2], hash))
            .exists());
        assert_eq!(
            persist_capture(&mut database, &root, capture(existing.clone())).unwrap_err(),
            "storage_busy"
        );
        assert_eq!(
            clipboard::read_image(&root, &existing_path).unwrap(),
            existing
        );
        lock.execute_batch("ROLLBACK").unwrap();
        drop(lock);
        drop(database);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn synthetic_capture_persists_each_kind_and_preserves_file_paths() {
        let root = std::env::temp_dir().join(format!("nami-capture-{}", uuid::Uuid::new_v4()));
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let paths = vec![
            root.join("space # %.txt").to_string_lossy().into_owned(),
            root.join("new\nline").to_string_lossy().into_owned(),
        ];
        assert!(paths.iter().all(|path| Path::new(path).is_absolute()));
        let png = b"\x89PNG\r\n\x1a\nsynthetic".to_vec();
        for payload in [
            platform::ClipboardPayload::Text("full synthetic text".into()),
            platform::ClipboardPayload::Files(paths.clone()),
            platform::ClipboardPayload::Image {
                bytes: png.clone(),
                extension: "png".into(),
            },
        ] {
            persist_capture(
                &mut database,
                &root,
                platform::ClipboardCapture {
                    version: 1,
                    payload,
                    source_app: None,
                },
            )
            .unwrap();
        }
        let page = database.clipboard_page("", false, None, 100).unwrap();
        assert_eq!(page.records.len(), 3);
        let files = page
            .records
            .iter()
            .find(|record| record.kind == "files")
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Vec<String>>(
                &database.clipboard_record(&files.id).unwrap().text
            )
            .unwrap(),
            paths
        );
        let image = page
            .records
            .iter()
            .find(|record| record.kind == "image")
            .unwrap();
        assert_eq!(
            record_payload(&root, database.clipboard_record(&image.id).unwrap(), None)
                .map(|payload| match payload {
                    platform::ClipboardPayload::Image { bytes, .. } => bytes,
                    _ => panic!("expected image"),
                })
                .unwrap(),
            png
        );
        persist_capture(
            &mut database,
            &root,
            platform::ClipboardCapture {
                version: 2,
                payload: platform::ClipboardPayload::Text("full synthetic text".into()),
                source_app: None,
            },
        )
        .unwrap();
        assert_eq!(
            database
                .clipboard_page("", false, None, 100)
                .unwrap()
                .records
                .len(),
            3
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn text_regex_ignore_skips_plain_and_rich_text_without_affecting_media() {
        let regex = nami::clipboard::compile_ignored_regex("^tok-[0-9]{4}$").unwrap();
        let matches = |text: &str| regex.is_match(text);
        assert!(payload_ignored_by_text_rules(
            &platform::ClipboardPayload::Text("tok-1234".into()),
            matches
        ));
        assert!(payload_ignored_by_text_rules(
            &platform::ClipboardPayload::RichText {
                text: "tok-5678".into(),
                formatting: ClipboardTextFormatting {
                    html: Some(b"<b>tok-5678</b>".to_vec()),
                    rtf: None,
                },
            },
            matches
        ));
        assert!(!payload_ignored_by_text_rules(
            &platform::ClipboardPayload::Text("hello".into()),
            matches
        ));
        assert!(!payload_ignored_by_text_rules(
            &platform::ClipboardPayload::Files(vec!["/tmp/tok-1234".into()]),
            matches
        ));
    }

    #[test]
    fn file_paths_payload_supports_files_and_local_image_representations_only() {
        let root = std::env::temp_dir().join(format!("nami-paths-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let photo_path = root.join("photo.png");
        let first_path = root.join("a.txt");
        let second_path = root.join("b.txt");
        std::fs::write(&photo_path, b"png").unwrap();
        std::fs::write(&first_path, b"a").unwrap();
        std::fs::write(&second_path, b"b").unwrap();
        let photo = photo_path.to_string_lossy().into_owned();
        let first = first_path.to_string_lossy().into_owned();
        let second = second_path.to_string_lossy().into_owned();
        let local_image = ClipboardRecord {
            id: "local-img".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-11-25T00:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some("clipboard-images/local.png".into()),
            fingerprint: "fp-local-img".into(),
        };
        let representation = ClipboardFileRepresentation {
            paths: vec![photo.clone()],
            image_path: "clipboard-images/local.png".into(),
        };
        assert_eq!(
            file_paths_payload(&local_image, Some(&representation)).unwrap(),
            platform::ClipboardPayload::Text(photo.clone())
        );
        assert_eq!(
            file_paths_payload(&local_image, None).unwrap_err(),
            "invalid_argument"
        );
        let text_record = ClipboardRecord {
            kind: "text".into(),
            text: photo,
            ..local_image.clone()
        };
        assert_eq!(
            file_paths_payload(&text_record, None).unwrap_err(),
            "invalid_argument"
        );
        let files_record = ClipboardRecord {
            kind: "files".into(),
            text: serde_json::to_string(&[&first, &second]).unwrap(),
            image_path: None,
            ..local_image.clone()
        };
        assert_eq!(
            file_paths_payload(&files_record, None).unwrap(),
            platform::ClipboardPayload::Text(format!("{first}\n{second}"))
        );
        std::fs::remove_file(&second_path).unwrap();
        assert_eq!(
            file_paths_payload(&files_record, None).unwrap(),
            platform::ClipboardPayload::Text(format!("{first}\n{second}"))
        );
        std::fs::remove_file(&first_path).unwrap();
        assert_eq!(
            file_paths_payload(&files_record, None).unwrap(),
            platform::ClipboardPayload::Text(format!("{first}\n{second}"))
        );
        std::fs::remove_file(&photo_path).unwrap();
        assert_eq!(
            file_paths_payload(&local_image, Some(&representation)).unwrap(),
            platform::ClipboardPayload::Text(photo_path.to_string_lossy().into_owned())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn drag_payload_prepares_text_files_images_and_rejects_missing() {
        let root = std::env::temp_dir().join(format!("nami-drag-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let existing = root.join("sample.txt");
        std::fs::write(&existing, b"hello").unwrap();

        assert_eq!(
            prepare_drag_payload(&root, platform::ClipboardPayload::Text("hello drag".into()))
                .unwrap(),
            platform::DragItem::Text("hello drag".into())
        );
        assert_eq!(
            prepare_drag_payload(&root, platform::ClipboardPayload::Text(String::new()))
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            prepare_drag_payload(
                &root,
                platform::ClipboardPayload::Files(vec![existing.to_string_lossy().into_owned()])
            )
            .unwrap(),
            platform::DragItem::Files {
                paths: vec![existing.clone()],
                preview_image: None,
                preview_png: None,
            }
        );
        assert_eq!(
            prepare_drag_payload_with_status(
                &root,
                platform::ClipboardPayload::Files(vec![
                    existing.to_string_lossy().into_owned(),
                    root.join("missing.txt").to_string_lossy().into_owned(),
                ])
            )
            .unwrap(),
            (
                platform::DragItem::Files {
                    paths: vec![existing.clone()],
                    preview_image: None,
                    preview_png: None,
                },
                true,
            )
        );
        assert_eq!(
            prepare_drag_payload(
                &root,
                platform::ClipboardPayload::Files(vec![root
                    .join("missing.txt")
                    .to_string_lossy()
                    .into_owned()])
            )
            .unwrap_err(),
            "clipboard_file_missing"
        );

        let png = vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08,
            0xD7, 0x63, 0xF8, 0xFF, 0xFF, 0x3F, 0x00, 0x05, 0xFE, 0x02, 0xFE, 0xDC, 0xCC, 0x59,
            0xE7, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
        ];
        let image_item = prepare_drag_payload(
            &root,
            platform::ClipboardPayload::Image {
                bytes: png.clone(),
                extension: "png".into(),
            },
        )
        .unwrap();
        match image_item {
            platform::DragItem::Files {
                paths,
                preview_image,
                ..
            } => {
                assert_eq!(paths.len(), 1);
                assert_eq!(preview_image.as_deref(), Some(paths[0].as_path()));
                assert_eq!(std::fs::read(&paths[0]).unwrap(), png);
            }
            other => panic!("unexpected drag item: {other:?}"),
        }

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn captured_folder_retains_directory_flag_after_deletion() {
        let root =
            std::env::temp_dir().join(format!("nami-folder-capture-{}", uuid::Uuid::new_v4()));
        let folder = root.join("ArchivedFolder");
        let file = root.join("note.txt");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&file, b"synthetic").unwrap();
        let folder_path = folder.to_string_lossy().into_owned();
        let file_path = file.to_string_lossy().into_owned();

        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let capture = platform::ClipboardCapture {
            version: 1,
            payload: platform::ClipboardPayload::Files(vec![folder_path.clone(), file_path]),
            source_app: None,
        };
        let saved_id = std::cell::RefCell::new(String::new());
        persist_capture_with(
            &root,
            capture,
            RecordingTypes::default(),
            |record, representation, formatting, directory_paths| {
                let persisted = db.clipboard_insert_capture_with_dirs(
                    record,
                    representation,
                    formatting,
                    directory_paths,
                )?;
                *saved_id.borrow_mut() = persisted.id;
                Ok(())
            },
        )
        .unwrap();
        let id = saved_id.into_inner();
        assert_eq!(
            db.clipboard_directory_paths(&id).unwrap(),
            vec![folder_path.clone()]
        );

        // Delete the folder from disk (simulating Move to Trash / delete).
        std::fs::remove_dir_all(&folder).unwrap();
        let record = db.clipboard_record(&id).unwrap();
        let dirs = db.clipboard_directory_paths(&id).unwrap();
        let entries = clipboard::file_entries_with_dirs(&record.text, &dirs).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, folder_path);
        assert!(!entries[0].exists);
        assert!(entries[0].is_dir);
        assert!(entries[1].exists && !entries[1].is_dir);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn ocr_source_inheritance_requires_matching_non_empty_excerpt() {
        let ocr = "Invoice #4092\nTotal: $128.00\nPaid in full";
        assert!(text_matches_ocr_excerpt("Invoice #4092", ocr));
        assert!(text_matches_ocr_excerpt("  Total: $128.00\r\nPaid  ", ocr));
        assert!(!text_matches_ocr_excerpt("   \n\t ", ocr));
        assert!(!text_matches_ocr_excerpt(
            "Translated summary from right pane",
            ocr
        ));
    }

    #[test]
    fn capture_size_limits_skip_oversized_text_and_images_and_downgrade_oversized_rich_text() {
        let limits = clipboard::CaptureSizeLimits {
            max_text_bytes: Some(16),
            max_image_bytes: Some(8),
            skip_over_hard_limit: true,
        };
        let mut ok_text = platform::ClipboardPayload::Text("1234567890123456".into());
        assert!(apply_capture_size_limits(&mut ok_text, limits));
        let mut big_text = platform::ClipboardPayload::Text("12345678901234567".into());
        assert!(!apply_capture_size_limits(&mut big_text, limits));

        let mut big_html_only = platform::ClipboardPayload::RichText {
            text: "short".into(),
            formatting: ClipboardTextFormatting {
                html: Some(vec![b'a'; 17]),
                rtf: None,
            },
        };
        assert!(apply_capture_size_limits(&mut big_html_only, limits));
        assert_eq!(
            big_html_only,
            platform::ClipboardPayload::Text("short".into())
        );

        let mut big_rtf_keep_html = platform::ClipboardPayload::RichText {
            text: "short".into(),
            formatting: ClipboardTextFormatting {
                html: Some(b"<b>short</b>".to_vec()),
                rtf: Some(vec![b'b'; 17]),
            },
        };
        assert!(apply_capture_size_limits(&mut big_rtf_keep_html, limits));
        assert_eq!(
            big_rtf_keep_html,
            platform::ClipboardPayload::RichText {
                text: "short".into(),
                formatting: ClipboardTextFormatting {
                    html: Some(b"<b>short</b>".to_vec()),
                    rtf: None,
                },
            }
        );

        let mut small_rich = platform::ClipboardPayload::RichText {
            text: "short".into(),
            formatting: ClipboardTextFormatting {
                html: Some(b"<b>short</b>".to_vec()),
                rtf: Some(b"{\\rtf1 short}".to_vec()),
            },
        };
        assert!(apply_capture_size_limits(&mut small_rich, limits));
        assert!(matches!(
            small_rich,
            platform::ClipboardPayload::RichText { .. }
        ));

        let mut ok_img = platform::ClipboardPayload::Image {
            bytes: vec![0; 8],
            extension: "png".into(),
        };
        assert!(apply_capture_size_limits(&mut ok_img, limits));
        let mut big_img = platform::ClipboardPayload::Image {
            bytes: vec![0; 9],
            extension: "png".into(),
        };
        assert!(!apply_capture_size_limits(&mut big_img, limits));
        let mut files =
            platform::ClipboardPayload::Files(vec!["/very/long/path/to/large-image.png".into()]);
        assert!(apply_capture_size_limits(&mut files, limits));
        let mut unbounded_img = platform::ClipboardPayload::Image {
            bytes: vec![0; 1024],
            extension: "png".into(),
        };
        assert!(apply_capture_size_limits(
            &mut unbounded_img,
            clipboard::CaptureSizeLimits::from_mb(0, 0)
        ));
    }

    #[test]
    fn changed_payload_distinguishes_background_and_immediate_updates() {
        assert_eq!(changed_payload(7, false, None), serde_json::json!(7));
        assert_eq!(
            changed_payload(8, true, None),
            serde_json::json!({ "revision": 8, "immediate": true })
        );
        let single = vec!["rec-1".to_owned()];
        assert_eq!(
            changed_payload(9, true, Some(&single)),
            serde_json::json!({
                "revision": 9,
                "immediate": true,
                "recordId": "rec-1",
                "recordIds": ["rec-1"],
                "deleted": true,
            })
        );
        let batch = vec!["rec-1".to_owned(), "rec-2".to_owned()];
        assert_eq!(
            changed_payload(10, true, Some(&batch)),
            serde_json::json!({
                "revision": 10,
                "immediate": true,
                "recordIds": ["rec-1", "rec-2"],
                "deleted": true,
            })
        );
    }

    #[test]
    fn structured_text_subtypes_strip_rich_formatting_and_deduplicate_with_plain_text() {
        let dir = std::env::temp_dir().join(format!("nami-link-strip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let types = RecordingTypes::default();
        let link = "https://github.com/anomalyco/opencode";

        for (version, sample, html) in [
            (1, link, format!(r#"<a href="{link}">{link}</a>"#)),
            (
                2,
                "team@example.com",
                r#"<a href="mailto:team@example.com">team@example.com</a>"#.to_string(),
            ),
            (
                3,
                "#ff6b00",
                r#"<span style="color:#ff6b00;background:#1e1e1e">#ff6b00</span>"#.to_string(),
            ),
        ] {
            let rich_formatting = ClipboardTextFormatting {
                html: Some(html.into_bytes()),
                rtf: Some(format!(r#"{{\rtf1 {sample}}}"#).into_bytes()),
            };
            let mut captured_has_formatting = true;
            let mut captured_fingerprint = String::new();
            assert!(persist_capture_with(
                &dir,
                platform::ClipboardCapture {
                    version,
                    payload: platform::ClipboardPayload::RichText {
                        text: sample.into(),
                        formatting: rich_formatting,
                    },
                    source_app: None,
                },
                types,
                |record, _, formatting, _| {
                    captured_has_formatting = formatting.is_some();
                    captured_fingerprint = record.fingerprint.clone();
                    Ok(())
                },
            )
            .unwrap());
            assert!(
                !captured_has_formatting,
                "expected formatting stripped for {sample}"
            );
            assert_eq!(
                captured_fingerprint,
                clipboard::fingerprint("text", sample.as_bytes()),
                "expected plain-text fingerprint for {sample}"
            );
        }

        // Oversized HTML on a link/email/color does not trip capture size limits when plain text fits.
        let tiny_limit = clipboard::CaptureSizeLimits {
            max_text_bytes: Some(64),
            max_image_bytes: None,
            skip_over_hard_limit: true,
        };
        for sample in [link, "team@example.com", "rgb(14, 165, 233)"] {
            let mut payload = platform::ClipboardPayload::RichText {
                text: sample.into(),
                formatting: ClipboardTextFormatting {
                    html: Some(vec![b'a'; 256]),
                    rtf: None,
                },
            };
            assert!(apply_capture_size_limits(&mut payload, tiny_limit));
            assert_eq!(payload, platform::ClipboardPayload::Text(sample.into()));
        }

        // Hyperlink with descriptive anchor text is NOT a structured subtype and preserves rich formatting.
        let mut anchor_has_formatting = false;
        assert!(persist_capture_with(
            &dir,
            platform::ClipboardCapture {
                version: 4,
                payload: platform::ClipboardPayload::RichText {
                    text: "OpenCode Repository".into(),
                    formatting: ClipboardTextFormatting {
                        html: Some(
                            format!(r#"<a href="{link}">OpenCode Repository</a>"#).into_bytes()
                        ),
                        rtf: None,
                    },
                },
                source_app: None,
            },
            types,
            |_, _, formatting, _| {
                anchor_has_formatting = formatting.is_some();
                Ok(())
            },
        )
        .unwrap());
        assert!(anchor_has_formatting);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rich_settle_tracker_waits_for_incomplete_and_mutating_writes_with_bounded_cap() {
        let base = std::time::Instant::now();
        let mut tracker: Option<RichSettleTracker> = None;

        // 1. Mid-write WebKit state (declared HTML still nil): never ready until complete or cap.
        let incomplete = platform::ClipboardRichSettleProbe {
            version: 491,
            declared_type_count: 6,
            has_html: false,
            has_rtf: true,
            incomplete_declared_data: true,
            text_len: None,
            text_edge_hash: 0,
        };
        assert!(!RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &incomplete,
            base
        ));
        RichSettleTracker::observe(&mut tracker, incomplete, base);
        let t1 = base + std::time::Duration::from_millis(120);
        assert!(!RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &incomplete,
            t1
        ));

        // 2. HTML arrives with intermediate RTF-synthesized text: state changed -> must wait.
        let pre_string = platform::ClipboardRichSettleProbe {
            version: 491,
            declared_type_count: 6,
            has_html: true,
            has_rtf: true,
            incomplete_declared_data: false,
            text_len: Some(235_828),
            text_edge_hash: 0x1111,
        };
        let t2 = base + std::time::Duration::from_millis(240);
        assert!(!RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &pre_string,
            t2
        ));
        RichSettleTracker::observe(&mut tracker, pre_string, t2);

        // 3. Final plain text overwrites synthesized string on same changeCount -> resets stable timer.
        let final_probe = platform::ClipboardRichSettleProbe {
            text_len: Some(227_590),
            text_edge_hash: 0x2222,
            ..pre_string
        };
        let t3 = t2 + std::time::Duration::from_millis(120);
        assert!(!RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &final_probe,
            t3
        ));
        RichSettleTracker::observe(&mut tracker, final_probe, t3);
        assert!(!RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &final_probe,
            t3 + std::time::Duration::from_millis(50)
        ));
        assert!(RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &final_probe,
            t3 + std::time::Duration::from_millis(RICH_SETTLE_DWELL_MS)
        ));

        assert_eq!(
            tracker.as_ref().unwrap().next_probe_delay(
                std::time::Duration::from_millis(120),
                t3 + std::time::Duration::from_millis(90)
            ),
            std::time::Duration::from_millis(10)
        );

        // 4. RTF-only (without HTML) uses the longer dwell to catch apps adding HTML/String without declareTypes.
        let rtf_only = platform::ClipboardRichSettleProbe {
            version: 492,
            declared_type_count: 3,
            has_html: false,
            has_rtf: true,
            incomplete_declared_data: false,
            text_len: Some(128),
            text_edge_hash: 0x3333,
        };
        RichSettleTracker::observe(&mut tracker, rtf_only, base);
        assert!(!RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &rtf_only,
            base + std::time::Duration::from_millis(RICH_SETTLE_DWELL_MS)
        ));
        assert!(RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &rtf_only,
            base + std::time::Duration::from_millis(RICH_RTF_ONLY_SETTLE_DWELL_MS)
        ));

        // 5. Permanently incomplete declared type still flushes at the bounded max wait cap.
        let stuck = platform::ClipboardRichSettleProbe {
            version: 493,
            ..incomplete
        };
        RichSettleTracker::observe(&mut tracker, stuck, base);
        assert!(!RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &stuck,
            base + std::time::Duration::from_millis(RICH_SETTLE_MAX_WAIT_MS - 1)
        ));
        assert!(RichSettleTracker::ready_to_capture(
            tracker.as_ref(),
            &stuck,
            base + std::time::Duration::from_millis(RICH_SETTLE_MAX_WAIT_MS)
        ));
    }

    #[test]
    fn image_index_queue_is_bounded_and_coalesces_when_full() {
        let jobs = std::sync::Mutex::new(crate::clipboard_text::IndexJobs::default());
        let (tx, mut rx) = tokio::sync::mpsc::channel::<(String, u64)>(MAX_IMAGE_INDEX_QUEUE);

        for index in 0..MAX_IMAGE_INDEX_QUEUE {
            let id = format!("img-{index}");
            assert!(enqueue_image_index_job(&jobs, &tx, &id, 1));
            assert_eq!(nami::lock_or_recover(&jobs).status(&id), "pending");
            // Duplicate while queued is coalesced without taking another slot.
            assert!(!enqueue_image_index_job(&jobs, &tx, &id, 1));
        }

        // Once full, additional jobs are dropped without blocking and stay unindexed (not stuck pending).
        assert!(!enqueue_image_index_job(&jobs, &tx, "img-overflow", 1));
        assert_eq!(
            nami::lock_or_recover(&jobs).status("img-overflow"),
            "unindexed"
        );

        let (drained, epoch) = rx.try_recv().unwrap();
        assert_eq!(drained, "img-0");
        assert_eq!(epoch, 1);
        nami::lock_or_recover(&jobs).finish(drained, &Ok(()));
        assert!(enqueue_image_index_job(&jobs, &tx, "img-overflow", 2));
        assert_eq!(
            nami::lock_or_recover(&jobs).status("img-overflow"),
            "pending"
        );
    }

    #[test]
    fn capture_retry_backoff_progresses_to_30s_cap_with_jitter_and_resets() {
        let expected_caps_ms = [1_000u64, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000];
        for (failures, cap_ms) in expected_caps_ms.iter().enumerate() {
            assert_eq!(
                CaptureRetryState::delay_for_failures(failures as u32, 0),
                std::time::Duration::from_millis(*cap_ms)
            );
            for seed in [1u64, 17, 250, 9_999, u64::MAX] {
                let d = CaptureRetryState::delay_for_failures(failures as u32, seed);
                let min_ms = cap_ms - (cap_ms / 4).max(1) + 1;
                assert!(
                    d >= std::time::Duration::from_millis(min_ms)
                        && d <= std::time::Duration::from_millis(*cap_ms),
                    "failures={failures} seed={seed} got={d:?}"
                );
            }
        }

        let mut state = CaptureRetryState::default();
        for cap_ms in expected_caps_ms {
            let d = state.next_delay();
            assert!(d <= std::time::Duration::from_millis(cap_ms));
            assert!(d >= std::time::Duration::from_millis(cap_ms * 3 / 4));
        }
        assert!(state.consecutive_failures >= 7);
        state.reset();
        assert_eq!(state.consecutive_failures, 0);
        let after_reset = state.next_delay();
        assert!(
            after_reset >= std::time::Duration::from_millis(750)
                && after_reset <= std::time::Duration::from_secs(1)
        );
    }

    #[tokio::test]
    async fn supervise_loop_restarts_after_panic_and_exits_on_clean_completion() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let runs = std::sync::Arc::new(AtomicUsize::new(0));
        let runs_ref = runs.clone();
        supervise_loop_with_base(
            "test-loop",
            std::time::Duration::from_millis(1),
            &mut || {
                let runs = runs_ref.clone();
                async move {
                    let attempt = runs.fetch_add(1, Ordering::SeqCst);
                    if attempt < 2 {
                        panic!("simulated transient failure #{attempt}");
                    }
                }
            },
        )
        .await;
        assert_eq!(runs.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn panel_open_coalesces_poll_requests_without_resetting_rich_settle() {
        use std::time::Duration;
        let gate = CaptureSuspendGate::default();
        let long = Duration::from_secs(10);
        gate.request_poll();
        gate.request_poll();
        assert!(
            !tokio::time::timeout(Duration::from_millis(200), gate.wait_next_poll(long))
                .await
                .expect("the panel should not wait for the next timer tick")
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(10), gate.wait_next_poll(long))
                .await
                .is_err()
        );
    }

    #[test]
    fn rapid_external_copies_only_commit_observed_versions() {
        let handled = AtomicI64::new(40);
        let mut committed = Vec::new();
        // 42 and 43 both land while 41 is being saved. Only the latest is readable.
        for version in [41, 43, 43, 44] {
            if let Some((baseline, capture)) = observe_pending(&handled, version, false, || {
                Ok(Some(synthetic_capture(version)))
            })
            .unwrap()
            {
                committed.push(capture.version);
                acknowledge(&handled, baseline, capture.version);
            }
        }
        assert_eq!(committed, [41, 43, 44]);
        assert_eq!(handled.load(Ordering::SeqCst), 44);
    }

    #[tokio::test]
    async fn capture_suspend_gate_parks_with_zero_wakeups_and_probes_immediately_on_resume() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        use std::time::{Duration, Instant};

        let gate = Arc::new(CaptureSuspendGate::default());
        assert!(!gate.is_suspended());
        // Active mode sleeps for the interval and reports normal poll (`false`).
        assert!(!gate.wait_next_poll(Duration::from_millis(5)).await);

        // Suspend before spawning a simulated poll loop and ensure zero wakeups occur while parked.
        gate.suspend();
        assert!(gate.is_suspended());
        let ticks = Arc::new(AtomicUsize::new(0));
        let resumed_count = Arc::new(AtomicUsize::new(0));
        let loop_gate = Arc::clone(&gate);
        let loop_ticks = Arc::clone(&ticks);
        let loop_resumed = Arc::clone(&resumed_count);
        let handle = tokio::spawn(async move {
            loop {
                let from_sleep = loop_gate.wait_next_poll(Duration::from_millis(10)).await;
                loop_ticks.fetch_add(1, Ordering::SeqCst);
                if from_sleep {
                    loop_resumed.fetch_add(1, Ordering::SeqCst);
                    break;
                }
            }
        });

        // Stay parked for 80ms (would be ~8 polls if active); verify 0 wakeups.
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(ticks.load(Ordering::SeqCst), 0);

        // Resume and verify immediate wakeup (well under the poll interval).
        let wake_at = Instant::now();
        gate.resume();
        tokio::time::timeout(Duration::from_millis(200), handle)
            .await
            .expect("capture loop did not wake on resume")
            .unwrap();
        assert!(wake_at.elapsed() < Duration::from_millis(50));
        assert_eq!(ticks.load(Ordering::SeqCst), 1);
        assert_eq!(resumed_count.load(Ordering::SeqCst), 1);
        // Repeated resume calls are idempotent and harmless.
        gate.resume();
        assert!(!gate.is_suspended());
    }

    #[tokio::test]
    async fn capture_suspend_gate_parks_while_paused_and_wakes_on_enable() {
        use std::sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc,
        };
        use std::time::{Duration, Instant};

        let gate = Arc::new(CaptureSuspendGate::default());
        let enabled = Arc::new(AtomicBool::new(false));
        let woken = Arc::new(AtomicUsize::new(0));

        // When already enabled, returns immediately without parking.
        assert!(!gate.wait_while_paused(|| true).await);

        let loop_gate = Arc::clone(&gate);
        let loop_enabled = Arc::clone(&enabled);
        let loop_woken = Arc::clone(&woken);
        let handle = tokio::spawn(async move {
            let waited = loop_gate
                .wait_while_paused(|| loop_enabled.load(Ordering::SeqCst))
                .await;
            loop_woken.fetch_add(1, Ordering::SeqCst);
            waited
        });

        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(woken.load(Ordering::SeqCst), 0);

        // A spurious notify while still disabled must keep the loop parked.
        gate.request_poll();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(woken.load(Ordering::SeqCst), 0);

        let wake_at = Instant::now();
        enabled.store(true, Ordering::SeqCst);
        gate.request_poll();
        let waited = tokio::time::timeout(Duration::from_millis(200), handle)
            .await
            .expect("capture loop did not wake when recording resumed")
            .unwrap();
        assert!(waited);
        assert!(wake_at.elapsed() < Duration::from_millis(50));
        assert_eq!(woken.load(Ordering::SeqCst), 1);

        // The wake consumed the enable signal, so the next poll waits normally.
        assert_eq!(
            gate.wait_next_poll_outcome(Duration::from_millis(15)).await,
            PollWakeReason::Timeout
        );
    }

    #[tokio::test]
    async fn capture_suspend_gate_reports_poll_wake_reasons() {
        use std::time::Duration;

        let gate = std::sync::Arc::new(CaptureSuspendGate::default());
        assert_eq!(
            gate.wait_next_poll_outcome(Duration::from_millis(10)).await,
            PollWakeReason::Timeout
        );

        gate.request_poll();
        assert_eq!(
            gate.wait_next_poll_outcome(Duration::from_secs(10)).await,
            PollWakeReason::Requested
        );
        assert_eq!(
            gate.wait_next_poll_outcome(Duration::from_millis(10)).await,
            PollWakeReason::Timeout
        );

        gate.suspend();
        let wake_gate = std::sync::Arc::clone(&gate);
        let handle = tokio::spawn(async move {
            wake_gate
                .wait_next_poll_outcome(Duration::from_secs(10))
                .await
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        gate.resume();
        assert_eq!(
            tokio::time::timeout(Duration::from_millis(200), handle)
                .await
                .expect("capture loop did not wake on resume")
                .unwrap(),
            PollWakeReason::ResumedFromSleep
        );
    }

    #[test]
    fn adaptive_poll_interval_backs_off_on_hid_idle_and_respects_activity_and_custom_intervals() {
        use std::time::Duration;
        let base = DEFAULT_CAPTURE_POLL_INTERVAL;

        assert_eq!(adaptive_poll_interval(base, None, None), base);
        assert_eq!(
            adaptive_poll_interval(base, Some(Duration::from_millis(2999)), None),
            base
        );
        assert_eq!(
            adaptive_poll_interval(
                base,
                Some(Duration::from_secs(3)),
                Some(Duration::from_secs(3))
            ),
            Duration::from_millis(400)
        );
        assert_eq!(
            adaptive_poll_interval(
                base,
                Some(Duration::from_millis(14_999)),
                Some(Duration::from_secs(10))
            ),
            Duration::from_millis(400)
        );
        assert_eq!(
            adaptive_poll_interval(
                base,
                Some(Duration::from_secs(15)),
                Some(Duration::from_secs(20))
            ),
            Duration::from_millis(1000)
        );
        // Recent clipboard activity or poll request keeps burst responsiveness at 120ms.
        assert_eq!(
            adaptive_poll_interval(
                base,
                Some(Duration::from_secs(60)),
                Some(Duration::from_millis(2999))
            ),
            base
        );
        // Explicit custom intervals are preserved verbatim.
        assert_eq!(
            adaptive_poll_interval(
                Duration::from_millis(10),
                Some(Duration::from_secs(60)),
                Some(Duration::from_secs(60))
            ),
            Duration::from_millis(10)
        );
        assert_eq!(
            adaptive_poll_interval(
                Duration::from_millis(350),
                Some(Duration::from_secs(60)),
                Some(Duration::from_secs(60))
            ),
            Duration::from_millis(350)
        );
    }

    #[test]
    fn background_capture_only_triggers_sound_when_new_record_is_saved() {
        let root = std::env::temp_dir().join(format!("nami-cap-sound-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut db = HistoryDatabase::open(&root.join("cap.sqlite3")).unwrap();

        let capture_text = platform::ClipboardCapture {
            version: 1,
            payload: platform::ClipboardPayload::Text("hello world".into()),
            source_app: None,
        };
        // Skipped when text recording type is disabled -> saved == false.
        let skipped = persist_capture_with(
            &root,
            capture_text,
            RecordingTypes {
                text: false,
                image: true,
                files: true,
            },
            |record, rep, fmt, dirs| {
                db.clipboard_insert_capture_with_dirs(record, rep, fmt, dirs)
                    .map(|_| ())
            },
        )
        .unwrap();
        assert!(!skipped);

        // Saved when text recording type is enabled -> saved == true.
        let saved_capture = platform::ClipboardCapture {
            version: 2,
            payload: platform::ClipboardPayload::Text("hello world".into()),
            source_app: None,
        };
        let saved = persist_capture_with(
            &root,
            saved_capture,
            RecordingTypes::default(),
            |record, rep, fmt, dirs| {
                db.clipboard_insert_capture_with_dirs(record, rep, fmt, dirs)
                    .map(|_| ())
            },
        )
        .unwrap();
        assert!(saved);

        drop(db);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn internal_text_copy_respects_pause_recording_types_size_limits_and_privacy_filters() {
        let limits = clipboard::CaptureSizeLimits::from_mb(16, 64);
        let regexps = [regex::Regex::new("^INTERNAL_SKIP_").unwrap()];

        assert!(allows_internal_text_copy(
            true,
            true,
            limits,
            true,
            &regexps,
            "Translated text"
        ));
        assert!(!allows_internal_text_copy(
            false,
            true,
            limits,
            false,
            &[],
            "Translated text"
        ));
        assert!(!allows_internal_text_copy(
            true,
            false,
            limits,
            false,
            &[],
            "Translated text"
        ));
        assert!(!allows_internal_text_copy(
            true,
            true,
            limits,
            true,
            &[],
            "ghp_1234567890abcdefghijklmnopqrstuvwxyz"
        ));
        assert!(!allows_internal_text_copy(
            true,
            true,
            limits,
            false,
            &regexps,
            "INTERNAL_SKIP_value"
        ));
        let tiny_limits = clipboard::CaptureSizeLimits {
            max_text_bytes: Some(8),
            ..limits
        };
        assert!(!allows_internal_text_copy(
            true,
            true,
            tiny_limits,
            false,
            &[],
            "0123456789"
        ));
    }

    #[test]
    fn drag_export_prune_enforces_file_and_byte_caps() {
        let dir = std::env::temp_dir().join(format!("nami_p5_drag_prune_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = std::time::SystemTime::now();
        for i in 0..5u64 {
            let file = dir.join(format!("export-{i}.png"));
            std::fs::write(&file, vec![0u8; 100]).unwrap();
            let ts = now - std::time::Duration::from_secs(50 - i * 5);
            std::fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(ts)
                .unwrap();
        }
        // Cap to max 3 files / 250 bytes -> should keep only the 2 newest files (200 bytes)
        // and bump STORAGE_DISK_EPOCH.
        let epoch_before = clipboard::storage_disk_epoch();
        prune_drag_exports_with_limits(&dir, 600, 3, 250);
        assert!(clipboard::storage_disk_epoch() > epoch_before);
        let mut remaining: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        remaining.sort();
        assert_eq!(remaining, vec!["export-3.png", "export-4.png"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persist_capture_stores_image_dimensions_and_bytes_in_image_meta() {
        let root = std::env::temp_dir().join(format!(
            "nami_persist_img_meta_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let wide_png = include_bytes!("../../tests/fixtures/clipboard-wide.png");
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        persist_capture(
            &mut db,
            &root,
            platform::ClipboardCapture {
                version: 1,
                payload: platform::ClipboardPayload::Image {
                    bytes: wide_png.to_vec(),
                    extension: "png".into(),
                },
                source_app: None,
            },
        )
        .unwrap();
        let page = db.clipboard_page("", false, None, 10).unwrap();
        assert_eq!(page.records.len(), 1);
        let (detail, _) = db
            .clipboard_detail_with_source_id(&page.records[0].id)
            .unwrap();
        assert_eq!(detail.width, Some(2048));
        assert_eq!(detail.height, Some(256));
        assert_eq!(detail.size, Some(wide_png.len() as u64));
        drop(db);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn prepare_drag_payload_reports_clipboard_file_denied_when_unreadable() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("nami_drag_denied_{}", uuid::Uuid::new_v4()));
        let locked = dir.join("locked");
        let denied = locked.join("secret.txt");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(&denied, b"secret").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let enforced = matches!(
            std::fs::metadata(&denied),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
        );
        let drag_res = prepare_drag_payload_with_status(
            &dir,
            platform::ClipboardPayload::Files(vec![denied.to_string_lossy().into_owned()]),
        );
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        if enforced {
            match drag_res {
                Err(code) => assert_eq!(code, "clipboard_file_denied"),
                Ok(_) => panic!("expected clipboard_file_denied"),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
