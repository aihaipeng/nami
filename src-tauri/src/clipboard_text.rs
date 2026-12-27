use crate::{clipboard_runtime, commands::on_main, platform, windows, AppState};
use nami::{clipboard::ClipboardRecord, sieve_cache::SieveCache};
use std::{
    collections::{HashSet, VecDeque},
    sync::atomic::Ordering,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};

#[cfg(test)]
const RELEASE_ALLOCATOR_THRESHOLD_BYTES: usize = 1024 * 1024;

/// Owns an encoded image buffer and triggers allocator page relief on drop for large payloads.
#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
#[repr(transparent)]
struct ManagedImageBytes(Vec<u8>);

#[cfg(test)]
impl std::ops::Deref for ManagedImageBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(test)]
impl Drop for ManagedImageBytes {
    fn drop(&mut self) {
        let large = self.0.len() >= RELEASE_ALLOCATOR_THRESHOLD_BYTES;
        // Free the Vec allocation before asking libmalloc to purge empty pages.
        self.0 = Vec::new();
        if large {
            platform::release_allocator_memory();
        }
    }
}

const MAX_OCR_CACHE_ENTRIES: usize = 16;
const MAX_OCR_CACHE_BYTES: usize = 512 * 1024;
const MAX_QR_CACHE_ENTRIES: usize = 16;
const MAX_QR_CACHE_BYTES: usize = 128 * 1024;
const IMAGE_TEXT_CACHE_TTL: Duration = Duration::from_secs(15 * 60);

pub(crate) struct ImageTextCache {
    ocr: SieveCache<String, String>,
    qr: SieveCache<String, Vec<String>>,
}

impl Default for ImageTextCache {
    fn default() -> Self {
        Self::new()
    }
}

static IMAGE_TEXT_CACHE: std::sync::Mutex<ImageTextCache> =
    std::sync::Mutex::new(ImageTextCache::new());

impl ImageTextCache {
    const fn new() -> Self {
        Self {
            ocr: SieveCache::new(MAX_OCR_CACHE_ENTRIES, Some(MAX_OCR_CACHE_BYTES)),
            qr: SieveCache::new(MAX_QR_CACHE_ENTRIES, Some(MAX_QR_CACHE_BYTES)),
        }
    }

    fn get(&mut self, key: &str) -> Option<String> {
        self.ocr.get_cloned(key)
    }

    fn insert(&mut self, key: String, text: String) {
        let bytes = text.len();
        self.ocr
            .insert(key, text, bytes, Some(IMAGE_TEXT_CACHE_TTL));
    }

    fn get_qr(&mut self, key: &str) -> Option<Vec<String>> {
        self.qr.get_cloned(key)
    }

    fn insert_qr(&mut self, key: String, codes: Vec<String>) {
        let bytes = codes.iter().map(String::len).sum();
        self.qr
            .insert(key, codes, bytes, Some(IMAGE_TEXT_CACHE_TTL));
    }

    pub(crate) fn prune_expired(&mut self) -> usize {
        self.ocr.prune_expired() + self.qr.prune_expired()
    }

    pub(crate) fn clear(&mut self) {
        self.ocr.clear();
        self.qr.clear();
    }
}

fn cache_get_ocr(key: &str) -> Option<String> {
    nami::lock_or_recover(&IMAGE_TEXT_CACHE).get(key)
}

fn cache_insert_ocr(key: String, text: String) {
    nami::lock_or_recover(&IMAGE_TEXT_CACHE).insert(key, text);
}

fn cache_get_qr(key: &str) -> Option<Vec<String>> {
    nami::lock_or_recover(&IMAGE_TEXT_CACHE).get_qr(key)
}

fn cache_insert_qr(key: String, codes: Vec<String>) {
    nami::lock_or_recover(&IMAGE_TEXT_CACHE).insert_qr(key, codes);
}

pub(crate) fn prune_expired_image_text_cache() -> usize {
    nami::lock_or_recover(&IMAGE_TEXT_CACHE).prune_expired()
}

pub(crate) fn clear_image_text_cache() {
    nami::lock_or_recover(&IMAGE_TEXT_CACHE).clear();
}

pub(crate) fn remove_image_text_cache_key(key: &str) {
    let mut cache = nami::lock_or_recover(&IMAGE_TEXT_CACHE);
    cache.ocr.remove(key);
    cache.qr.remove(key);
}

pub(crate) fn clear_qr_cache() {
    nami::lock_or_recover(&IMAGE_TEXT_CACHE).qr.clear();
}

fn image_qr_enabled(state: &AppState) -> bool {
    nami::lock_or_recover(&state.clipboard_options).effective_image_qr_enabled()
}

fn should_persist_image_index(is_ocr_target: bool, action: &str, needs_index: bool) -> bool {
    is_ocr_target && needs_index && action == "translate"
}

pub(crate) const MAX_AUTO_FILE_OCR_BYTES: u64 = 16 * 1024 * 1024;
const AUTO_OCR_SKIPPED: &str = "ocr_auto_skipped";

fn is_ocr_image_record(record: &ClipboardRecord, directory_paths: &[String]) -> bool {
    record.kind == "image"
        || (record.kind == "files"
            && nami::clipboard::single_raster_image_file_path_with_dirs(
                &record.text,
                directory_paths,
            )
            .is_some())
}

fn eligible(record: &ClipboardRecord, directory_paths: &[String]) -> Result<(), String> {
    if is_ocr_image_record(record, directory_paths) {
        return Ok(());
    }
    if record.kind == "text"
        && nami::clipboard::classify::classify_text_subtype(&record.text).is_none()
    {
        return Ok(());
    }
    Err("invalid_argument".into())
}

fn revalidate(
    record: &ClipboardRecord,
    directory_paths: &[String],
    kind: &str,
    fingerprint: &str,
) -> Result<(), String> {
    eligible(record, directory_paths)?;
    if record.kind != kind || record.fingerprint != fingerprint {
        return Err("cancelled".into());
    }
    Ok(())
}

#[cfg(test)]
fn image_bytes(
    record: &ClipboardRecord,
    root: &std::path::Path,
) -> Result<ManagedImageBytes, String> {
    if record.kind != "image" {
        return Err("invalid_argument".into());
    }
    nami::clipboard::read_image(root, record.image_path.as_deref().ok_or("storage_corrupt")?)
        .map(ManagedImageBytes)
}

fn verified_image_path_and_fingerprint(
    record: &ClipboardRecord,
    root: &std::path::Path,
    verified_cache: &crate::clipboard_detail::VerifiedImageCache,
) -> Result<(std::path::PathBuf, String), String> {
    if record.kind != "image" {
        return Err("invalid_argument".into());
    }
    let relative = record.image_path.as_deref().ok_or("storage_corrupt")?;
    let (path, _meta) = verified_cache.verify_and_cache_path(root, relative)?;
    let filename = relative.rsplit('/').next().ok_or("storage_path")?;
    let fingerprint = filename.split('.').next().ok_or("storage_path")?.to_owned();
    Ok((path, fingerprint))
}

#[cfg(all(
    feature = "ui-tests",
    target_os = "macos",
    not(feature = "portable-ui")
))]
pub(crate) static VISION_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

fn resolve_local_image_file_source(
    path: &std::path::Path,
    background: bool,
) -> Result<(std::path::PathBuf, String), String> {
    let skip_or = |manual_err: &str| {
        Err(if background {
            AUTO_OCR_SKIPPED.to_owned()
        } else {
            manual_err.to_owned()
        })
    };
    let Some(raw) = path.to_str() else {
        return skip_or("ocr_invalid_image");
    };
    if !nami::clipboard::open_target::is_safe_local_file_path(path) {
        return skip_or("ocr_invalid_image");
    }
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return skip_or("clipboard_file_missing");
        }
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            return skip_or("clipboard_file_denied");
        }
        Err(_) => return skip_or("ocr_invalid_image"),
    };
    if meta.file_type().is_symlink() || !meta.is_file() || nami::clipboard::is_dataless_file(&meta)
    {
        return skip_or("ocr_invalid_image");
    }
    let len = meta.len();
    if background {
        if len == 0 || len > MAX_AUTO_FILE_OCR_BYTES || !platform::is_local_volume_path(path) {
            return Err(AUTO_OCR_SKIPPED.into());
        }
    } else if len == 0 {
        return Err("ocr_invalid_image".into());
    } else if len > nami::clipboard::MAX_IMAGE_BYTES as u64 {
        return Err("ocr_image_limit".into());
    }
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|ts| ts.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0u128, |d| d.as_nanos());
    Ok((path.to_path_buf(), format!("file:{raw}:{len}:{mtime_ns}")))
}

async fn load_ocr_source(
    app: &AppHandle,
    record: ClipboardRecord,
    directory_paths: Vec<String>,
    background: bool,
) -> Result<(std::path::PathBuf, String), String> {
    if record.kind == "image" {
        return load_image_path_with_fingerprint(app, record).await;
    }
    let path =
        nami::clipboard::single_raster_image_file_path_with_dirs(&record.text, &directory_paths)
            .ok_or_else(|| "invalid_argument".to_owned())?;
    tauri::async_runtime::spawn_blocking(move || resolve_local_image_file_source(&path, background))
        .await
        .map_err(|_| "storage_worker")?
}

async fn load_image_path_with_fingerprint(
    app: &AppHandle,
    record: ClipboardRecord,
) -> Result<(std::path::PathBuf, String), String> {
    let root = clipboard_runtime::image_root(app)?;
    let verified_cache = std::sync::Arc::clone(&app.state::<AppState>().verified_image_cache);
    tauri::async_runtime::spawn_blocking(move || {
        verified_image_path_and_fingerprint(&record, &root, &verified_cache)
    })
    .await
    .map_err(|_| "storage_worker")?
}

struct PreviewQr {
    id: String,
    session: u64,
    revision: u64,
}

impl PreviewQr {
    fn visible_session(windows: &crate::model::WindowState, id: &str) -> Option<u64> {
        (windows.clipboard_visible
            && windows.clipboard_detail_visible
            && windows.clipboard_detail_id.as_deref() == Some(id))
        .then_some(windows.records_session)
    }

    fn begin(state: &AppState, id: String) -> Option<Self> {
        let mut windows = nami::lock_or_recover(&state.windows);
        Some(Self {
            session: Self::visible_session(&windows, &id)?,
            revision: windows.invalidate_preview_qr(),
            id,
        })
    }

    fn is_current(&self, state: &AppState) -> bool {
        let windows = nami::lock_or_recover(&state.windows);
        Self::visible_session(&windows, &self.id) == Some(self.session)
            && windows.preview_qr_revision == self.revision
    }

    async fn acquire(&self, state: &AppState) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        let turn = state.vision_work.clone().lock_owned().await;
        self.is_current(state).then_some(turn)
    }
}

pub(crate) async fn detail_qr_codes(app: &AppHandle, id: String) -> Result<Vec<String>, String> {
    let state = app.state::<AppState>();
    if !image_qr_enabled(&state) {
        return Ok(Vec::new());
    }
    let Some(request) = PreviewQr::begin(&state, id) else {
        return Ok(Vec::new());
    };
    let explicit_guard = ExplicitVisionGuard::enter();
    let Some(_turn) = request.acquire(&state).await else {
        return Ok(Vec::new());
    };
    if !image_qr_enabled(&state) {
        return Ok(Vec::new());
    }
    let id = request.id.clone();
    let record = clipboard_runtime::database_read(app, move |db| db.clipboard_record(&id)).await?;
    let root = clipboard_runtime::image_root(app)?;
    let verified_cache = std::sync::Arc::clone(&state.verified_image_cache);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Keep the Vision execution permit with the actual work even if the IPC waiter goes away.
        let _vision_turn = _turn;
        let _explicit_guard = explicit_guard;
        let state = app.state::<AppState>();
        if !image_qr_enabled(&state) || !request.is_current(&state) || record.kind != "image" {
            return Ok(Vec::new());
        }
        let Ok((path, fingerprint)) =
            verified_image_path_and_fingerprint(&record, &root, &verified_cache)
        else {
            return Ok(Vec::new());
        };
        if !image_qr_enabled(&state) || !request.is_current(&state) {
            return Ok(Vec::new());
        }
        if let Some(cached) = cache_get_qr(&fingerprint) {
            return Ok(cached);
        }
        let detected = platform::detect_image_qr_codes_from_path(&path);
        match detected {
            Ok(codes) => {
                cache_insert_qr(fingerprint, codes.clone());
                Ok(codes)
            }
            Err(_) => Ok(Vec::new()),
        }
    })
    .await
    .map_err(|_| "storage_worker".to_owned())?
}

pub(crate) const MAX_PENDING_INDEX_JOBS: usize = 64;

static ACTIVE_EXPLICIT_VISION: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static EXPLICIT_VISION_NOTIFY: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub(crate) struct ExplicitVisionGuard;

impl ExplicitVisionGuard {
    fn enter() -> Self {
        ACTIVE_EXPLICIT_VISION.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for ExplicitVisionGuard {
    fn drop(&mut self) {
        if ACTIVE_EXPLICIT_VISION.fetch_sub(1, Ordering::SeqCst) == 1 {
            EXPLICIT_VISION_NOTIFY.notify_waiters();
        }
    }
}

async fn wait_for_explicit_vision_to_drain() {
    loop {
        if ACTIVE_EXPLICIT_VISION.load(Ordering::SeqCst) == 0 {
            return;
        }
        let notified = EXPLICIT_VISION_NOTIFY.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if ACTIVE_EXPLICIT_VISION.load(Ordering::SeqCst) == 0 {
            return;
        }
        notified.await;
    }
}

pub(crate) async fn acquire_explicit_vision_work(
    state: &AppState,
) -> (ExplicitVisionGuard, tokio::sync::MutexGuard<'_, ()>) {
    let explicit = ExplicitVisionGuard::enter();
    let guard = state.vision_work.lock().await;
    (explicit, guard)
}

async fn acquire_vision_work(
    state: &AppState,
    background: bool,
) -> (Option<ExplicitVisionGuard>, tokio::sync::MutexGuard<'_, ()>) {
    if background {
        loop {
            wait_for_explicit_vision_to_drain().await;
            let guard = state.vision_work.lock().await;
            if ACTIVE_EXPLICIT_VISION.load(Ordering::SeqCst) == 0 {
                return (None, guard);
            }
            drop(guard);
            tokio::task::yield_now().await;
        }
    } else {
        let explicit = ExplicitVisionGuard::enter();
        let guard = state.vision_work.lock().await;
        (Some(explicit), guard)
    }
}

#[derive(Default)]
pub(crate) struct IndexJobs {
    pending: HashSet<String>,
    pending_order: VecDeque<String>,
    failed: VecDeque<String>,
}

impl IndexJobs {
    pub fn status(&self, id: &str) -> &'static str {
        if self.pending.contains(id) {
            "pending"
        } else if self.failed.iter().any(|failed| failed == id) {
            "failed"
        } else {
            "unindexed"
        }
    }

    pub fn start(&mut self, id: &str) -> bool {
        if self.pending.contains(id) {
            return false;
        }
        while self.pending.len() >= MAX_PENDING_INDEX_JOBS {
            let Some(oldest) = self.pending_order.pop_front() else {
                self.pending.clear();
                break;
            };
            self.pending.remove(&oldest);
        }
        let owned = id.to_owned();
        self.pending.insert(owned.clone());
        self.pending_order.push_back(owned);
        true
    }

    pub fn finish(&mut self, id: String, result: &Result<(), String>) {
        if !self.pending.remove(&id) {
            return;
        }
        self.pending_order.retain(|pending| pending != &id);
        self.failed.retain(|failed| failed != &id);
        if result.as_ref().is_err_and(|error| {
            error != "cancelled" && error != "not_found" && error != AUTO_OCR_SKIPPED
        }) {
            if self.failed.len() >= 128 {
                self.failed.pop_front();
            }
            self.failed.push_back(id);
        }
    }
}

pub(crate) async fn index_image_for_epoch(
    app: &AppHandle,
    id: String,
    epoch: u64,
) -> Result<(), String> {
    text(app, id, true, Some(epoch)).await.map(|_| ())
}

fn background_epoch_active(app: &AppHandle, expected_epoch: Option<u64>) -> bool {
    let Some(expected) = expected_epoch else {
        return true;
    };
    let state = app.state::<AppState>();
    state.image_index_epoch.load(Ordering::SeqCst) == expected
        && nami::lock_or_recover(&state.clipboard_options).auto_image_ocr
}

async fn run_ocr_and_optionally_persist<O, P, OFut, PFut>(
    state: &AppState,
    index: bool,
    run_ocr: O,
    persist: P,
) -> Result<String, String>
where
    O: FnOnce() -> OFut,
    OFut: std::future::Future<Output = Result<String, String>>,
    P: FnOnce(String) -> PFut,
    PFut: std::future::Future<Output = Result<(), String>>,
{
    // Hold vision_work strictly during OCR/cache work and release it before clipboard_writes.
    let (explicit_guard, vision_turn) = acquire_vision_work(state, index).await;
    let result = run_ocr().await?;
    drop(vision_turn);
    drop(explicit_guard);
    if index {
        let _write = state.clipboard_writes.lock().await;
        persist(result.clone()).await?;
    }
    Ok(result)
}

async fn text(
    app: &AppHandle,
    id: String,
    index: bool,
    expected_epoch: Option<u64>,
) -> Result<(ClipboardRecord, String), String> {
    if !background_epoch_active(app, expected_epoch) {
        return Err("cancelled".into());
    }
    let (record, directory_paths, persisted) = clipboard_runtime::database_read(app, move |db| {
        let record = db.clipboard_record(&id)?;
        let directory_paths = if record.kind == "files" {
            db.clipboard_directory_paths(&id)?
        } else {
            Vec::new()
        };
        let persisted = if is_ocr_image_record(&record, &directory_paths) {
            db.clipboard_ocr_text(&id)?
        } else {
            None
        };
        Ok((record, directory_paths, persisted))
    })
    .await?;
    eligible(&record, &directory_paths)?;
    let is_ocr_image = is_ocr_image_record(&record, &directory_paths);
    if index && !is_ocr_image {
        return Err("invalid_argument".into());
    }
    if record.kind == "text" {
        return Ok((record.clone(), record.text));
    }
    if !platform::capabilities().image_ocr {
        return Err("platform_unavailable".into());
    }
    if let Some(text) = persisted {
        return Ok((record, text));
    }
    let state = app.state::<AppState>();
    let record_for_ocr = record.clone();
    let record_for_persist = record.clone();
    let result = run_ocr_and_optionally_persist(
        &state,
        index,
        || async move {
            if !background_epoch_active(app, expected_epoch) {
                return Err("cancelled".into());
            }
            if is_ocr_image {
                let id = record_for_ocr.id.clone();
                if let Some(text) =
                    clipboard_runtime::database_read(app, move |db| db.clipboard_ocr_text(&id))
                        .await?
                {
                    return Ok(text);
                }
            }
            let is_auto = expected_epoch.is_some();
            let is_file_bg = index && record_for_ocr.kind == "files";
            let (path, fingerprint) =
                load_ocr_source(app, record_for_ocr, directory_paths, is_file_bg).await?;
            if !background_epoch_active(app, expected_epoch) {
                return Err("cancelled".into());
            }
            if let Some(text) = cache_get_ocr(&fingerprint) {
                return Ok(text);
            }
            let result = tauri::async_runtime::spawn_blocking(move || {
                #[cfg(all(
                    feature = "ui-tests",
                    target_os = "macos",
                    not(feature = "portable-ui")
                ))]
                VISION_CALLS.fetch_add(1, Ordering::SeqCst);
                if is_auto {
                    platform::recognize_image_text_from_path_auto(&path)
                } else {
                    platform::recognize_image_text_from_path(&path)
                }
            })
            .await
            .map_err(|_| "storage_worker")?
            .map_err(|err| {
                if is_auto && err == "ocr_image_limit" {
                    AUTO_OCR_SKIPPED.to_owned()
                } else {
                    err
                }
            })?;
            cache_insert_ocr(fingerprint, result.clone());
            Ok(result)
        },
        |ocr_text| async move {
            if !background_epoch_active(app, expected_epoch) {
                return Err("cancelled".into());
            }
            let (id, fingerprint) = (record_for_persist.id, record_for_persist.fingerprint);
            clipboard_runtime::database(app, move |db| {
                db.clipboard_index_image(&id, &fingerprint, &ocr_text)
            })
            .await
            .map(|_| ())
        },
    )
    .await?;
    Ok((record, result))
}

pub(crate) async fn extract_for_detail(app: &AppHandle, id: String) -> Result<String, String> {
    if !platform::capabilities().image_ocr {
        return Err("platform_unavailable".into());
    }
    let (record, directory_paths, persisted) = clipboard_runtime::database_read(app, move |db| {
        let record = db.clipboard_record(&id)?;
        let directory_paths = if record.kind == "files" {
            db.clipboard_directory_paths(&id)?
        } else {
            Vec::new()
        };
        if !is_ocr_image_record(&record, &directory_paths) {
            return Err("invalid_argument".into());
        }
        let persisted = db.clipboard_ocr_text(&id)?;
        Ok((record, directory_paths, persisted))
    })
    .await?;
    if let Some(text) = persisted {
        return Ok(text);
    }
    let state = app.state::<AppState>();
    let (explicit_guard, vision_turn) = acquire_vision_work(&state, false).await;
    let record_id = record.id.clone();
    if let Some(text) =
        clipboard_runtime::database_read(app, move |db| db.clipboard_ocr_text(&record_id)).await?
    {
        return Ok(text);
    }
    let (path, fingerprint) = load_ocr_source(app, record.clone(), directory_paths, false).await?;
    let ocr_text = if let Some(cached) = cache_get_ocr(&fingerprint) {
        cached
    } else {
        let recognized = tauri::async_runtime::spawn_blocking(move || {
            #[cfg(all(
                feature = "ui-tests",
                target_os = "macos",
                not(feature = "portable-ui")
            ))]
            VISION_CALLS.fetch_add(1, Ordering::SeqCst);
            platform::recognize_image_text_from_path(&path)
        })
        .await
        .map_err(|_| "storage_worker")??;
        cache_insert_ocr(fingerprint, recognized.clone());
        recognized
    };
    drop(vision_turn);
    drop(explicit_guard);
    persist_ocr_index(
        app,
        record.id.clone(),
        record.fingerprint.clone(),
        ocr_text.clone(),
    )
    .await?;
    Ok(ocr_text)
}

async fn persist_ocr_index(
    app: &AppHandle,
    id: String,
    fingerprint: String,
    text: String,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let wrote = clipboard_runtime::database(app, move |db| {
        db.clipboard_index_image(&id, &fingerprint, &text)
    })
    .await?;
    drop(_write);
    if wrote {
        let _ = clipboard_runtime::changed(app);
    }
    Ok(())
}

pub(crate) async fn has_text(app: &AppHandle, id: String) -> Result<bool, String> {
    text(app, id, false, None)
        .await
        .map(|(_, text)| !text.trim().is_empty())
}

pub(crate) async fn process(app: &AppHandle, id: String, action: String) -> Result<(), String> {
    if action == "index" {
        let state = app.state::<AppState>();
        if !nami::lock_or_recover(&state.image_index_jobs).start(&id) {
            return Ok(());
        }
        let result = text(app, id.clone(), true, None).await.map(|_| ());
        nami::lock_or_recover(&state.image_index_jobs).finish(id, &result);
        let _ = clipboard_runtime::changed(app);
        return result;
    }
    if action != "translate" {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let operation = state.image_text_operation.fetch_add(1, Ordering::SeqCst) + 1;
    let translation_revision = state.clipboard_side_translation.bump_revision();
    let (session, start_detail_revision) = {
        let regions = nami::lock_or_recover(&state.windows);
        (regions.records_session, regions.detail_selection_revision)
    };
    let (record, text) = text(app, id, false, None).await?;
    let _write = state.clipboard_writes.lock().await;
    let record_id = record.id.clone();
    let fingerprint = record.fingerprint.clone();
    let kind = record.kind.clone();
    let (text, needs_index) = clipboard_runtime::database(app, move |database| {
        let current = database.clipboard_record(&record_id)?;
        let directory_paths = if current.kind == "files" {
            database.clipboard_directory_paths(&record_id)?
        } else {
            Vec::new()
        };
        revalidate(&current, &directory_paths, &kind, &fingerprint)?;
        // Corrections can commit while this operation is waiting on Vision or the write lock.
        if is_ocr_image_record(&current, &directory_paths) {
            let existing = database.clipboard_ocr_text(&record_id)?;
            let needs_index = existing.is_none();
            Ok((existing.unwrap_or(text), needs_index))
        } else {
            Ok((text, false))
        }
    })
    .await?;
    let is_ocr_target = record.kind != "text";
    if text.trim().is_empty() {
        // An empty Vision result is a finished image, so subsequent opens skip re-running Vision.
        if should_persist_image_index(is_ocr_target, &action, needs_index) {
            let id = record.id.clone();
            let fingerprint = record.fingerprint.clone();
            let wrote = clipboard_runtime::database(app, move |database| {
                database.clipboard_index_image(&id, &fingerprint, "")
            })
            .await?;
            if wrote {
                drop(_write);
                clipboard_runtime::changed(app)?;
            }
        }
        return Err("ocr_no_text".into());
    }
    // Oversized text is intentionally allowed into the clipboard translate pane so the UI
    // displays the same `inputLimit` notice and keeps `Source` readable as standalone translation;
    // `translation_run` still enforces `validate_text` before any backend request.
    if should_persist_image_index(is_ocr_target, &action, needs_index) {
        let id = record.id.clone();
        let fingerprint = record.fingerprint.clone();
        let indexed_text = text.clone();
        let wrote = clipboard_runtime::database(app, move |database| {
            database.clipboard_index_image(&id, &fingerprint, &indexed_text)
        })
        .await?;
        drop(_write);
        if wrote {
            clipboard_runtime::changed(app)?;
        }
    } else {
        drop(_write);
    }
    let translation = crate::ClipboardTranslationContext {
        record_id: record.id.clone(),
        text,
        source_app: record.source_app.clone(),
        error: None,
    };
    on_main(app, move |app| {
        let state = app.state::<AppState>();
        {
            let regions = nami::lock_or_recover(&state.windows);
            if state.image_text_operation.load(Ordering::SeqCst) != operation
                || state.clipboard_side_translation.revision() != translation_revision
                || regions.records_session != session
                || !regions.clipboard_visible
                || state.records_dirty.load(Ordering::SeqCst)
            {
                return Err("cancelled".into());
            }
            if regions.detail_selection_revision != start_detail_revision {
                return Ok(());
            }
        }
        let translated_record_id = translation.record_id.clone();
        state.clipboard_side_translation.clear();
        *nami::lock_or_recover(&state.clipboard_translation) = Some(translation);
        let delivery =
            windows::open_clipboard_translation(&app, translated_record_id).and_then(|_| {
                let view = app
                    .get_webview("clipboard-detail")
                    .or_else(|| app.get_webview("clipboard"))
                    .ok_or("window_unavailable")?;
                view.emit("clipboard_translation_ready", ())
                    .map_err(|_| "event_emit".to_string())
            });
        if delivery.is_err() {
            nami::lock_or_recover(&state.clipboard_translation).take();
        }
        delivery?;
        Ok::<_, String>(())
    })
    .await??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_latest_visible_qr_gets_the_vision_slot_before_reading() {
        let state = AppState::default();
        {
            let mut windows = state.windows.lock().unwrap();
            windows.clipboard_visible = true;
            windows.clipboard_detail_visible = true;
            windows.clipboard_detail_id = Some("a".into());
        }
        let ocr = state.vision_work.lock().await;
        let first = PreviewQr::begin(&state, "a".into()).unwrap();
        let waiting = first.acquire(&state);
        tokio::pin!(waiting);
        tokio::select! { biased; _ = &mut waiting => panic!("started reading during OCR"), _ = std::future::ready(()) => {} }
        state.windows.lock().unwrap().clipboard_detail_id = Some("b".into());
        let middle = PreviewQr::begin(&state, "b".into()).unwrap();
        state.windows.lock().unwrap().clipboard_detail_id = Some("a".into());
        let latest = PreviewQr::begin(&state, "a".into()).unwrap();
        assert!(PreviewQr::begin(&state, "b".into()).is_none());
        drop(ocr);
        assert!(waiting.await.is_none());
        assert!(middle.acquire(&state).await.is_none());
        let turn = latest.acquire(&state).await.unwrap();
        assert!(state.vision_work.try_lock().is_err());
        state.windows.lock().unwrap().clipboard_detail_visible = false;
        assert!(!latest.is_current(&state), "dismissed during image read");
        drop(turn);
        assert!(state.vision_work.try_lock().is_ok());
    }

    #[tokio::test]
    async fn leaving_and_returning_to_a_detail_invalidates_queued_qr_before_the_next_dwell() {
        for transition in ["select", "preview", "close"] {
            let state = AppState::default();
            let ocr = state.vision_work.lock().await;
            {
                let mut w = state.windows.lock().unwrap();
                w.show_clipboard();
                w.preview_clipboard_record("image".into());
            }
            let old = PreviewQr::begin(&state, "image".into()).unwrap();
            {
                let mut w = state.windows.lock().unwrap();
                match transition {
                    "select" => {
                        // Hovering a text row never sends a QR request of its own.
                        w.select_clipboard_detail(Some("text".into()));
                        w.select_clipboard_detail(Some("image".into()));
                    }
                    "preview" => {
                        w.preview_clipboard_record("text".into());
                        w.preview_clipboard_record("image".into());
                    }
                    _ => {
                        w.toggle_clipboard_details();
                        w.toggle_clipboard_details();
                    }
                }
            }
            drop(ocr);
            assert!(
                old.acquire(&state).await.is_none(),
                "old QR revived after {transition}"
            );
            let fresh = PreviewQr::begin(&state, "image".into()).unwrap();
            state
                .windows
                .lock()
                .unwrap()
                .select_clipboard_detail(Some("image".into()));
            assert!(
                fresh.acquire(&state).await.is_some(),
                "unchanged selection invalidated QR"
            );
        }
    }

    #[tokio::test]
    async fn previous_session_cannot_scan_the_same_image_after_reopen() {
        let state = AppState::default();
        let id = "same-image";
        assert!(PreviewQr::begin(&state, id.into()).is_none());
        {
            let mut w = state.windows.lock().unwrap();
            w.clipboard_visible = true;
            w.sync_records_session();
            w.preview_clipboard_record(id.into());
        }
        let old = PreviewQr::begin(&state, id.into()).unwrap();
        {
            let mut w = state.windows.lock().unwrap();
            w.dismiss();
            w.sync_records_session();
            w.clipboard_visible = true;
            w.sync_records_session();
            w.preview_clipboard_record(id.into());
        }
        assert!(old.acquire(&state).await.is_none());
        assert!(PreviewQr::begin(&state, id.into())
            .unwrap()
            .acquire(&state)
            .await
            .is_some());
    }

    #[test]
    fn duplicate_index_jobs_do_not_start_twice() {
        let mut jobs = IndexJobs::default();
        assert!(jobs.start("image"));
        assert!(!jobs.start("image"));
        assert_eq!(jobs.status("image"), "pending");
        jobs.finish("image".into(), &Err("cancelled".into()));
        assert_eq!(jobs.status("image"), "unindexed");
        assert!(jobs.start("image"));
        jobs.finish("image".into(), &Ok(()));
        assert_eq!(jobs.status("image"), "unindexed");
        jobs.finish("image".into(), &Ok(()));
    }

    #[test]
    fn cache_retains_no_text_and_evicts_old_results_with_a_memory_bound() {
        let mut cache = ImageTextCache::default();
        cache.insert("empty".into(), String::new());
        // Mark "empty" as visited so SIEVE protects it during the incoming scan.
        assert_eq!(cache.get("empty"), Some(String::new()));
        for index in 0..MAX_OCR_CACHE_ENTRIES {
            cache.insert(index.to_string(), "recognized text".into());
        }
        assert_eq!(cache.ocr.len(), MAX_OCR_CACHE_ENTRIES);
        // Visited hot entry "empty" survives the one-hit scan while unvisited "0" is evicted first.
        assert_eq!(cache.get("empty"), Some(String::new()));
        assert_eq!(cache.get("0"), None);
        // Touching "1" protects it from the next eviction ahead of unvisited "2".
        assert!(cache.get("1").is_some());
        cache.insert("new".into(), "recognized text".into());
        assert!(cache.get("1").is_some());
        cache.insert("large".into(), "x".repeat(MAX_OCR_CACHE_BYTES));
        assert_eq!(cache.ocr.len(), 1);
        cache.insert("too-large".into(), "x".repeat(MAX_OCR_CACHE_BYTES + 1));
        assert_eq!(cache.ocr.len(), 1);
        cache.clear();
        assert!(cache.ocr.is_empty());
    }

    #[test]
    fn qr_cache_deduplicates_empty_and_nonempty_payloads() {
        let mut cache = ImageTextCache::default();
        cache.insert_qr("empty".into(), Vec::new());
        assert_eq!(cache.get_qr("empty"), Some(Vec::new()));
        cache.insert_qr("qr".into(), vec!["https://example.com".into()]);
        assert_eq!(cache.get_qr("qr"), Some(vec!["https://example.com".into()]));
    }

    #[test]
    fn actions_accept_supported_record_kinds_regardless_of_favorite() {
        let mut record = ClipboardRecord {
            id: "synthetic".into(),
            kind: "text".into(),
            text: "Synthetic text".into(),
            date: "2026-11-16T00:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: "synthetic".into(),
        };
        assert!(eligible(&record, &[]).is_ok());
        record.is_favorite = true;
        assert!(eligible(&record, &[]).is_ok());
        for excluded in ["https://example.test/docs", "team@example.test", "#ff6b00"] {
            record.text = excluded.into();
            assert_eq!(eligible(&record, &[]), Err("invalid_argument".into()));
        }
        record.text = "Synthetic text".into();
        assert!(revalidate(&record, &[], "text", "synthetic").is_ok());
        record.fingerprint = "edited-text".into();
        assert_eq!(
            revalidate(&record, &[], "text", "synthetic"),
            Err("cancelled".into())
        );
        record.kind = "image".into();
        record.is_favorite = false;
        assert!(eligible(&record, &[]).is_ok());
        assert_eq!(
            revalidate(&record, &[], "text", "edited-text"),
            Err("cancelled".into())
        );
        record.kind = "files".into();
        assert_eq!(eligible(&record, &[]), Err("invalid_argument".into()));
        let base = std::env::temp_dir().join("nami-eligible-test");
        let png_raw = base.join("shot.png").to_string_lossy().into_owned();
        record.text = serde_json::to_string(std::slice::from_ref(&png_raw)).unwrap();
        assert!(eligible(&record, &[]).is_ok());
        assert_eq!(
            eligible(&record, &[png_raw]),
            Err("invalid_argument".into())
        );
        record.text =
            serde_json::to_string(&[base.join("vector.svg").to_string_lossy().into_owned()])
                .unwrap();
        assert_eq!(eligible(&record, &[]), Err("invalid_argument".into()));
        assert_eq!(
            image_bytes(&record, std::path::Path::new("/tmp")),
            Err("invalid_argument".into())
        );
        record.kind = "unknown".into();
        assert_eq!(eligible(&record, &[]), Err("invalid_argument".into()));
        assert!(!should_persist_image_index(true, "ocr", true));
        assert!(should_persist_image_index(true, "translate", true));
        assert!(!should_persist_image_index(true, "translate", false));
        assert!(!should_persist_image_index(false, "translate", true));
        assert!(!should_persist_image_index(true, "index", true));
    }

    static IMAGE_TEXT_CACHE_TEST_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> =
        std::sync::OnceLock::new();

    fn image_text_cache_test_lock() -> &'static tokio::sync::Mutex<()> {
        IMAGE_TEXT_CACHE_TEST_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
    }

    #[tokio::test]
    async fn cache_clear_and_text_lock_ordering_prevent_vision_clipboard_deadlock() {
        let _cache_test_guard = image_text_cache_test_lock().lock().await;
        let state = std::sync::Arc::new(AppState::default());

        // 1. Clearing the image text cache must never acquire or block on vision_work or clipboard_writes.
        cache_insert_ocr("fp-ocr".into(), "cached ocr".into());
        cache_insert_qr("fp-qr".into(), vec!["https://example.test".into()]);
        {
            let _vision_guard = state.vision_work.lock().await;
            let _writes_guard = state.clipboard_writes.lock().await;
            tokio::time::timeout(
                std::time::Duration::from_millis(200),
                tokio::task::spawn_blocking(clear_image_text_cache),
            )
            .await
            .expect("clearing image text cache must not block on vision_work")
            .expect("clear task panicked");
            assert_eq!(cache_get_ocr("fp-ocr"), None);
            assert_eq!(cache_get_qr("fp-qr"), None);
        }

        // 2. text()'s OCR + persist sequence must drop vision_work BEFORE acquiring clipboard_writes.
        let writes_guard = state.clipboard_writes.lock().await;
        let (ocr_done_tx, ocr_done_rx) = tokio::sync::oneshot::channel();
        let (persist_done_tx, persist_done_rx) = tokio::sync::oneshot::channel();
        let state_for_task = std::sync::Arc::clone(&state);
        let task = tokio::spawn(async move {
            run_ocr_and_optionally_persist(
                &state_for_task,
                true,
                || async {
                    cache_insert_ocr("fp-live".into(), "live ocr".into());
                    let _ = ocr_done_tx.send(());
                    Ok("live ocr".into())
                },
                |text| async move {
                    let _ = persist_done_tx.send(text);
                    Ok(())
                },
            )
            .await
        });

        ocr_done_rx.await.expect("OCR phase should complete");
        // Yield once so run_ocr_and_optionally_persist drops vision_turn and blocks on clipboard_writes.
        tokio::task::yield_now().await;
        assert!(
            state.vision_work.try_lock().is_ok(),
            "vision_work must be released before acquiring clipboard_writes"
        );
        // Even while clipboard_writes is held by another caller AND vision_work is re-acquired,
        // clearing caches must still succeed immediately without deadlocking.
        {
            let _vision_reacquired = state.vision_work.lock().await;
            clear_image_text_cache();
            assert_eq!(cache_get_ocr("fp-live"), None);
        }
        drop(writes_guard);

        let persisted = tokio::time::timeout(std::time::Duration::from_secs(2), persist_done_rx)
            .await
            .expect("persist phase should unblock once clipboard_writes is released")
            .expect("persist channel closed");
        assert_eq!(persisted, "live ocr");
        assert_eq!(
            task.await.expect("task panicked").as_deref(),
            Ok("live ocr")
        );
    }

    #[test]
    fn index_jobs_caps_pending_queue_and_prunes_oldest_stale_entries() {
        let mut jobs = IndexJobs::default();
        for index in 0..MAX_PENDING_INDEX_JOBS {
            let id = format!("img-{index}");
            assert!(jobs.start(&id));
            assert!(!jobs.start(&id));
        }
        assert_eq!(jobs.pending.len(), MAX_PENDING_INDEX_JOBS);
        assert_eq!(jobs.status("img-0"), "pending");

        // Starting new jobs past MAX_PENDING_INDEX_JOBS prunes the oldest stale pending entries.
        assert!(jobs.start("img-overflow-1"));
        assert!(jobs.start("img-overflow-2"));
        assert_eq!(jobs.pending.len(), MAX_PENDING_INDEX_JOBS);
        assert_eq!(jobs.status("img-0"), "unindexed");
        assert_eq!(jobs.status("img-1"), "unindexed");
        assert_eq!(jobs.status("img-2"), "pending");
        assert_eq!(jobs.status("img-overflow-1"), "pending");
        assert_eq!(jobs.status("img-overflow-2"), "pending");

        // Late finish for an evicted entry must not poison failed status.
        jobs.finish("img-0".into(), &Err("ocr_timeout".into()));
        assert_eq!(jobs.status("img-0"), "unindexed");
    }

    #[tokio::test]
    async fn explicit_vision_request_yields_background_indexing_and_releases_on_error() {
        let state = std::sync::Arc::new(AppState::default());
        let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::<&'static str>::new()));

        let initial_turn = state.vision_work.lock().await;
        let bg_state = std::sync::Arc::clone(&state);
        let bg_order = std::sync::Arc::clone(&order);
        let bg_task = tokio::spawn(async move {
            run_ocr_and_optionally_persist(
                &bg_state,
                true,
                || async move {
                    nami::lock_or_recover(&bg_order).push("background");
                    Ok("bg".into())
                },
                |_| async { Ok(()) },
            )
            .await
        });

        let explicit_state = std::sync::Arc::clone(&state);
        let explicit_order = std::sync::Arc::clone(&order);
        let explicit_task = tokio::spawn(async move {
            run_ocr_and_optionally_persist(
                &explicit_state,
                false,
                || async move {
                    nami::lock_or_recover(&explicit_order).push("explicit");
                    Err("ocr_timeout".into())
                },
                |_| async { Ok(()) },
            )
            .await
        });

        // Wait until explicit has registered ACTIVE_EXPLICIT_VISION before releasing initial_turn.
        for _ in 0..50 {
            if ACTIVE_EXPLICIT_VISION.load(Ordering::SeqCst) > 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(ACTIVE_EXPLICIT_VISION.load(Ordering::SeqCst) > 0);
        drop(initial_turn);

        let explicit_result =
            tokio::time::timeout(std::time::Duration::from_secs(2), explicit_task)
                .await
                .expect("explicit task timed out")
                .expect("explicit task panicked");
        assert_eq!(explicit_result, Err("ocr_timeout".into()));

        let bg_result = tokio::time::timeout(std::time::Duration::from_secs(2), bg_task)
            .await
            .expect("background task timed out")
            .expect("background task panicked");
        assert_eq!(bg_result, Ok("bg".into()));

        assert_eq!(
            *nami::lock_or_recover(&order),
            vec!["explicit", "background"]
        );
        assert!(state.vision_work.try_lock().is_ok());
        assert_eq!(ACTIVE_EXPLICIT_VISION.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn clear_image_text_cache_clears_both_ocr_and_qr_entries() {
        let _cache_test_guard = image_text_cache_test_lock().blocking_lock();
        clear_image_text_cache();
        cache_insert_ocr("fp-test-ocr".into(), "detected text".into());
        cache_insert_qr("fp-test-qr".into(), vec!["https://example.com".into()]);
        assert_eq!(
            cache_get_ocr("fp-test-ocr").as_deref(),
            Some("detected text")
        );
        assert_eq!(
            cache_get_qr("fp-test-qr"),
            Some(vec!["https://example.com".to_string()])
        );

        clear_image_text_cache();
        assert_eq!(cache_get_ocr("fp-test-ocr"), None);
        assert_eq!(cache_get_qr("fp-test-qr"), None);
    }

    #[test]
    fn clear_qr_cache_only_evicts_qr_entries_and_preserves_ocr() {
        let _cache_test_guard = image_text_cache_test_lock().blocking_lock();
        clear_image_text_cache();
        cache_insert_ocr("fp-keep-ocr".into(), "ocr text".into());
        cache_insert_qr("fp-drop-qr".into(), vec!["https://example.org".into()]);

        clear_qr_cache();
        assert_eq!(cache_get_ocr("fp-keep-ocr").as_deref(), Some("ocr text"));
        assert_eq!(cache_get_qr("fp-drop-qr"), None);

        clear_image_text_cache();
    }

    #[test]
    fn auto_ocr_skip_does_not_mark_job_failed_and_file_source_enforces_bounds() {
        let mut jobs = IndexJobs::default();
        assert!(jobs.start("img-file"));
        assert_eq!(jobs.status("img-file"), "pending");
        jobs.finish("img-file".into(), &Err(AUTO_OCR_SKIPPED.into()));
        assert_eq!(jobs.status("img-file"), "unindexed");

        let root =
            std::env::temp_dir().join(format!("nami_ocr_file_gate_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        let small = root.join("small.png");
        {
            let f = std::fs::File::create(&small).unwrap();
            f.set_len(MAX_AUTO_FILE_OCR_BYTES).unwrap();
        }
        let (bg_path, key_small) = resolve_local_image_file_source(&small, true).unwrap();
        assert_eq!(bg_path, small);
        assert!(key_small.starts_with(&format!(
            "file:{}:{MAX_AUTO_FILE_OCR_BYTES}:",
            small.display()
        )));

        // Over 16 MiB skips background auto OCR, while allowing manual OCR up to 64 MiB.
        let medium = root.join("medium.png");
        {
            let f = std::fs::File::create(&medium).unwrap();
            f.set_len(MAX_AUTO_FILE_OCR_BYTES + 1).unwrap();
        }
        assert_eq!(
            resolve_local_image_file_source(&medium, true).unwrap_err(),
            AUTO_OCR_SKIPPED
        );
        let (_, key_before) = resolve_local_image_file_source(&medium, false).unwrap();
        {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(&medium)
                .unwrap();
            f.set_len(MAX_AUTO_FILE_OCR_BYTES + 1024).unwrap();
        }
        let (_, key_after) = resolve_local_image_file_source(&medium, false).unwrap();
        assert_ne!(key_before, key_after);

        // Over 64 MiB fails manual OCR with ocr_image_limit.
        let huge = root.join("huge.png");
        {
            let f = std::fs::File::create(&huge).unwrap();
            f.set_len(nami::clipboard::MAX_IMAGE_BYTES as u64 + 1)
                .unwrap();
        }
        assert_eq!(
            resolve_local_image_file_source(&huge, true).unwrap_err(),
            AUTO_OCR_SKIPPED
        );
        assert_eq!(
            resolve_local_image_file_source(&huge, false).unwrap_err(),
            "ocr_image_limit"
        );

        // Symlink and missing paths are rejected.
        #[cfg(unix)]
        {
            let link = root.join("link.png");
            std::os::unix::fs::symlink(&small, &link).unwrap();
            assert_eq!(
                resolve_local_image_file_source(&link, true).unwrap_err(),
                AUTO_OCR_SKIPPED
            );
            assert_eq!(
                resolve_local_image_file_source(&link, false).unwrap_err(),
                "ocr_invalid_image"
            );
        }
        let missing = root.join("missing.png");
        assert_eq!(
            resolve_local_image_file_source(&missing, true).unwrap_err(),
            AUTO_OCR_SKIPPED
        );
        assert_eq!(
            resolve_local_image_file_source(&missing, false).unwrap_err(),
            "clipboard_file_missing"
        );

        // UNC/SMB and relative paths are rejected before filesystem metadata probes.
        let unc = std::path::Path::new(r"\\attacker\share\sample.png");
        assert_eq!(
            resolve_local_image_file_source(unc, true).unwrap_err(),
            AUTO_OCR_SKIPPED
        );
        assert_eq!(
            resolve_local_image_file_source(unc, false).unwrap_err(),
            "ocr_invalid_image"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
