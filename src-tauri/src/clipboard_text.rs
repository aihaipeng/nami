use crate::{clipboard_runtime, commands::on_main, platform, windows, AppState};
use nami::clipboard::ClipboardRecord;
use std::{
    collections::{HashSet, VecDeque},
    sync::atomic::Ordering,
};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub(crate) struct ImageTextCache {
    ocr: VecDeque<(String, String)>,
    qr: VecDeque<(String, Vec<String>)>,
}

impl ImageTextCache {
    fn get(&mut self, key: &str) -> Option<String> {
        let index = self.ocr.iter().position(|(stored, _)| stored == key)?;
        let entry = self.ocr.remove(index)?;
        let text = entry.1.clone();
        self.ocr.push_back(entry);
        Some(text)
    }

    fn insert(&mut self, key: String, text: String) {
        const BUDGET: usize = 4 * 1024 * 1024;
        if text.len() > BUDGET {
            return;
        }
        self.ocr.retain(|(stored, _)| stored != &key);
        while self.ocr.len() >= 64
            || self.ocr.iter().map(|(_, text)| text.len()).sum::<usize>() + text.len() > BUDGET
        {
            self.ocr.pop_front();
        }
        self.ocr.push_back((key, text));
    }

    fn get_qr(&mut self, key: &str) -> Option<Vec<String>> {
        let index = self.qr.iter().position(|(stored, _)| stored == key)?;
        let entry = self.qr.remove(index)?;
        let codes = entry.1.clone();
        self.qr.push_back(entry);
        Some(codes)
    }

    fn insert_qr(&mut self, key: String, codes: Vec<String>) {
        const BUDGET: usize = 4 * 1024 * 1024;
        let size: usize = codes.iter().map(String::len).sum();
        if size > BUDGET {
            return;
        }
        self.qr.retain(|(stored, _)| stored != &key);
        while self.qr.len() >= 64
            || self
                .qr
                .iter()
                .map(|(_, items)| items.iter().map(String::len).sum::<usize>())
                .sum::<usize>()
                + size
                > BUDGET
        {
            self.qr.pop_front();
        }
        self.qr.push_back((key, codes));
    }
}

#[cfg(all(
    feature = "ui-tests",
    target_os = "macos",
    not(feature = "portable-ui")
))]
pub(crate) static VISION_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

fn eligible(record: &ClipboardRecord) -> Result<(), String> {
    if !["text", "image"].contains(&record.kind.as_str()) {
        return Err("invalid_argument".into());
    }
    Ok(())
}

fn revalidate(record: &ClipboardRecord, kind: &str, fingerprint: &str) -> Result<(), String> {
    eligible(record)?;
    if record.kind != kind || record.fingerprint != fingerprint {
        return Err("cancelled".into());
    }
    Ok(())
}

fn image_bytes(record: &ClipboardRecord, root: &std::path::Path) -> Result<Vec<u8>, String> {
    if record.kind != "image" {
        return Err("invalid_argument".into());
    }
    nami::clipboard::read_image(root, record.image_path.as_deref().ok_or("storage_corrupt")?)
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
        let mut windows = state.windows.lock().unwrap();
        Some(Self {
            session: Self::visible_session(&windows, &id)?,
            revision: windows.invalidate_preview_qr(),
            id,
        })
    }

    fn is_current(&self, state: &AppState) -> bool {
        let windows = state.windows.lock().unwrap();
        Self::visible_session(&windows, &self.id) == Some(self.session)
            && windows.preview_qr_revision == self.revision
    }

    async fn acquire(
        &self,
        state: &AppState,
    ) -> Option<tokio::sync::OwnedMutexGuard<ImageTextCache>> {
        let turn = state.vision_work.clone().lock_owned().await;
        self.is_current(state).then_some(turn)
    }
}

pub(crate) async fn detail_qr_codes(app: &AppHandle, id: String) -> Result<Vec<String>, String> {
    let state = app.state::<AppState>();
    let Some(request) = PreviewQr::begin(&state, id) else {
        return Ok(Vec::new());
    };
    let Some(mut turn) = request.acquire(&state).await else {
        return Ok(Vec::new());
    };
    let id = request.id.clone();
    let record = clipboard_runtime::database(app, move |db| db.clipboard_record(&id)).await?;
    let root = clipboard_runtime::image_root(app)?;
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Keep the permit with the actual work even if the IPC waiter goes away.
        let state = app.state::<AppState>();
        if !request.is_current(&state) || record.kind != "image" {
            return Ok(Vec::new());
        }
        let Ok(bytes) = image_bytes(&record, &root) else {
            return Ok(Vec::new());
        };
        if !request.is_current(&state) {
            return Ok(Vec::new());
        }
        let fingerprint = nami::clipboard::fingerprint("image", &bytes);
        if let Some(cached) = turn.get_qr(&fingerprint) {
            return Ok(cached);
        }
        match platform::detect_image_qr_codes(&bytes) {
            Ok(codes) => {
                turn.insert_qr(fingerprint, codes.clone());
                Ok(codes)
            }
            Err(_) => Ok(Vec::new()),
        }
    })
    .await
    .map_err(|_| "storage_worker".to_owned())?
}

#[derive(Default)]
pub(crate) struct IndexJobs {
    pending: HashSet<String>,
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
        self.pending.insert(id.to_owned())
    }

    pub fn finish(&mut self, id: String, result: &Result<(), String>) {
        if !self.pending.remove(&id) {
            return;
        }
        self.failed.retain(|failed| failed != &id);
        if result
            .as_ref()
            .is_err_and(|error| error != "cancelled" && error != "not_found")
        {
            if self.failed.len() >= 128 {
                self.failed.pop_front();
            }
            self.failed.push_back(id);
        }
    }
}

pub(crate) async fn index_image(app: &AppHandle, id: String) -> Result<(), String> {
    text(app, id, true).await.map(|_| ())
}

async fn text(
    app: &AppHandle,
    id: String,
    index: bool,
) -> Result<(ClipboardRecord, String), String> {
    let (record, persisted) = clipboard_runtime::database(app, move |db| {
        let record = db.clipboard_record(&id)?;
        let persisted = if record.kind == "image" {
            db.clipboard_ocr_text(&id)?
        } else {
            None
        };
        Ok((record, persisted))
    })
    .await?;
    eligible(&record)?;
    if index && record.kind != "image" {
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
    // One Vision worker, shared by indexing and explicit actions; never hold the database mutex here.
    let mut cache = state.vision_work.lock().await;
    if record.kind == "image" {
        let id = record.id.clone();
        if let Some(text) =
            clipboard_runtime::database(app, move |db| db.clipboard_ocr_text(&id)).await?
        {
            return Ok((record, text));
        }
    }
    let root = clipboard_runtime::image_root(app)?;
    let source = record.clone();
    let (bytes, fingerprint) = tauri::async_runtime::spawn_blocking(move || {
        image_bytes(&source, &root).map(|bytes| {
            let fingerprint = nami::clipboard::fingerprint("image", &bytes);
            (bytes, fingerprint)
        })
    })
    .await
    .map_err(|_| "storage_worker")??;
    let result = if let Some(text) = cache.get(&fingerprint) {
        text
    } else {
        let result = tauri::async_runtime::spawn_blocking(move || {
            #[cfg(all(
                feature = "ui-tests",
                target_os = "macos",
                not(feature = "portable-ui")
            ))]
            VISION_CALLS.fetch_add(1, Ordering::SeqCst);
            platform::recognize_image_text(&bytes)
        })
        .await
        .map_err(|_| "storage_worker")??;
        cache.insert(fingerprint, result.clone());
        result
    };
    if index {
        let _write = state.clipboard_writes.lock().await;
        let (id, fingerprint, text) = (
            record.id.clone(),
            record.fingerprint.clone(),
            result.clone(),
        );
        clipboard_runtime::database(app, move |db| {
            db.clipboard_index_image(&id, &fingerprint, &text)
        })
        .await?;
    }
    Ok((record, result))
}

fn is_paste_current(app: &AppHandle, operation: u64, session: u64, started_visible: bool) -> bool {
    let state = app.state::<AppState>();
    if state.operation.load(Ordering::SeqCst) != operation {
        return false;
    }
    let regions = state.windows.lock().unwrap();
    regions.records_session == session && (!started_visible || regions.clipboard_visible)
}

fn format_qr_paste_text(codes: Vec<String>) -> Option<String> {
    let mut joined = Vec::new();
    for code in codes {
        let trimmed = code.trim();
        if !trimmed.is_empty() && !joined.iter().any(|existing| existing == trimmed) {
            joined.push(trimmed.to_owned());
        }
    }
    (!joined.is_empty()).then(|| joined.join("\n"))
}

fn valid_existing_paths(paths: &[String]) -> Option<String> {
    if paths.is_empty()
        || paths.len() > nami::clipboard::MAX_FILE_COUNT
        || paths
            .iter()
            .any(|path| !std::path::Path::new(path).is_absolute() || path.contains('\0'))
    {
        return None;
    }
    paths
        .iter()
        .all(|path| std::path::Path::new(path).exists())
        .then(|| paths.join("\n"))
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

pub(crate) async fn extract_for_paste(
    app: &AppHandle,
    id: String,
    operation: u64,
    session: u64,
    started_visible: bool,
) -> Result<Option<String>, String> {
    let (record, persisted, representation) = clipboard_runtime::database(app, move |db| {
        let record = db.clipboard_record(&id)?;
        if record.kind != "image" {
            return Err("invalid_argument".into());
        }
        let persisted = db.clipboard_ocr_text(&id)?;
        let representation = db.clipboard_file_representation(&id)?;
        Ok((record, persisted, representation))
    })
    .await?;
    if !platform::capabilities().image_ocr {
        return Err("platform_unavailable".into());
    }
    if !is_paste_current(app, operation, session, started_visible) {
        return Err("cancelled".into());
    }
    if let Some(text) = persisted.filter(|text| !text.trim().is_empty()) {
        return Ok(Some(text));
    }
    let state = app.state::<AppState>();
    let mut cache = state.vision_work.lock().await;
    if !is_paste_current(app, operation, session, started_visible) {
        return Err("cancelled".into());
    }
    let record_id = record.id.clone();
    let persisted_now =
        clipboard_runtime::database(app, move |db| db.clipboard_ocr_text(&record_id)).await?;
    if let Some(text) = persisted_now
        .as_ref()
        .filter(|text| !text.trim().is_empty())
    {
        return Ok(Some(text.clone()));
    }
    let already_indexed_empty = persisted_now.is_some();
    let root = clipboard_runtime::image_root(app)?;
    let source = record.clone();
    let (bytes, fingerprint) = tauri::async_runtime::spawn_blocking(move || {
        image_bytes(&source, &root).map(|bytes| {
            let fingerprint = nami::clipboard::fingerprint("image", &bytes);
            (bytes, fingerprint)
        })
    })
    .await
    .map_err(|_| "storage_worker")??;
    let mut bytes = Some(bytes);
    if !already_indexed_empty {
        let ocr_text = if let Some(text) = cache.get(&fingerprint) {
            text
        } else {
            let image_data = bytes.take().unwrap();
            let (image_data, recognized) = tauri::async_runtime::spawn_blocking(move || {
                #[cfg(all(
                    feature = "ui-tests",
                    target_os = "macos",
                    not(feature = "portable-ui")
                ))]
                VISION_CALLS.fetch_add(1, Ordering::SeqCst);
                let result = platform::recognize_image_text(&image_data);
                (image_data, result)
            })
            .await
            .map_err(|_| "storage_worker")?;
            bytes = Some(image_data);
            let recognized = recognized?;
            cache.insert(fingerprint.clone(), recognized.clone());
            recognized
        };
        if !ocr_text.trim().is_empty() {
            drop(cache);
            persist_ocr_index(
                app,
                record.id.clone(),
                record.fingerprint.clone(),
                ocr_text.clone(),
            )
            .await?;
            if !is_paste_current(app, operation, session, started_visible) {
                return Err("cancelled".into());
            }
            return Ok(Some(ocr_text));
        }
    }
    if !is_paste_current(app, operation, session, started_visible) {
        return Err("cancelled".into());
    }
    let qr_codes = if let Some(cached) = cache.get_qr(&fingerprint) {
        cached
    } else {
        let image_data = bytes.take().unwrap();
        let detected = tauri::async_runtime::spawn_blocking(move || {
            platform::detect_image_qr_codes(&image_data)
        })
        .await
        .map_err(|_| "storage_worker")?;
        match detected {
            Ok(codes) => {
                cache.insert_qr(fingerprint.clone(), codes.clone());
                codes
            }
            Err(_) => Vec::new(),
        }
    };
    drop(cache);
    if !already_indexed_empty {
        persist_ocr_index(
            app,
            record.id.clone(),
            record.fingerprint.clone(),
            String::new(),
        )
        .await?;
    }
    if !is_paste_current(app, operation, session, started_visible) {
        return Err("cancelled".into());
    }
    if let Some(qr_text) = format_qr_paste_text(qr_codes) {
        return Ok(Some(qr_text));
    }
    if let Some(representation) = representation {
        let fallback = tauri::async_runtime::spawn_blocking(move || {
            valid_existing_paths(&representation.paths)
        })
        .await
        .map_err(|_| "storage_worker")?;
        if !is_paste_current(app, operation, session, started_visible) {
            return Err("cancelled".into());
        }
        if let Some(paths_text) = fallback {
            return Ok(Some(paths_text));
        }
    }
    Ok(None)
}

pub(crate) async fn has_text(app: &AppHandle, id: String) -> Result<bool, String> {
    text(app, id, false)
        .await
        .map(|(_, text)| !text.trim().is_empty())
}

pub(crate) async fn process(app: &AppHandle, id: String, action: String) -> Result<(), String> {
    if action == "index" {
        let state = app.state::<AppState>();
        if !state.image_index_jobs.lock().unwrap().start(&id) {
            return Ok(());
        }
        let result = text(app, id.clone(), true).await.map(|_| ());
        state.image_index_jobs.lock().unwrap().finish(id, &result);
        let _ = clipboard_runtime::changed(app);
        return result;
    }
    if !["translate", "ocr"].contains(&action.as_str()) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    if action == "translate" {
        let toggle_close_target = {
            let regions = state.windows.lock().unwrap();
            (regions.clipboard_visible
                && regions.clipboard_translation_visible
                && regions.clipboard_translation_record_id.as_deref() == Some(id.as_str()))
            .then(|| {
                if regions.clipboard_detail_visible {
                    None
                } else {
                    Some(Some(id.clone()))
                }
            })
        };
        if let Some(return_target) = toggle_close_target {
            state.image_text_operation.fetch_add(1, Ordering::SeqCst);
            state.clipboard_side_translation.bump_revision();
            state.clipboard_translation.lock().unwrap().take();
            on_main(app, move |app| {
                let right_focused = matches!(
                    windows::clipboard_workspace_focus(&app),
                    Some(windows::ClipboardFocusPane::DetailPane)
                );
                windows::close_clipboard_translation(&app)?;
                if let Some(target) = return_target {
                    if right_focused {
                        crate::commands::restore_record_focus(&app, target)?;
                    }
                }
                Ok::<_, String>(())
            })
            .await??;
            return Ok(());
        }
    } else {
        let already_ocr = {
            let regions = state.windows.lock().unwrap();
            regions.clipboard_visible
                && regions.clipboard_detail_visible
                && regions.clipboard_detail_ocr
                && regions.clipboard_detail_id.as_deref() == Some(id.as_str())
        };
        if already_ocr {
            state.image_text_operation.fetch_add(1, Ordering::SeqCst);
            on_main(app, |app| windows::close_clipboard_ocr(&app)).await??;
            return Ok(());
        }
    }
    let operation = state.image_text_operation.fetch_add(1, Ordering::SeqCst) + 1;
    let translation_revision = if action == "translate" {
        state.clipboard_side_translation.bump_revision()
    } else {
        0
    };
    let (session, start_detail_revision) = {
        let regions = state.windows.lock().unwrap();
        (regions.records_session, regions.detail_selection_revision)
    };
    let (record, text) = text(app, id, false).await?;
    if action == "ocr" && record.kind == "text" {
        return Err("invalid_argument".into());
    }
    let _write = state.clipboard_writes.lock().await;
    let record_id = record.id.clone();
    let fingerprint = record.fingerprint.clone();
    let kind = record.kind.clone();
    let (text, needs_index) = clipboard_runtime::database(app, move |database| {
        let current = database.clipboard_record(&record_id)?;
        revalidate(&current, &kind, &fingerprint)?;
        // Corrections can commit while this operation is waiting on Vision or the write lock.
        if kind == "image" {
            let existing = database.clipboard_ocr_text(&record_id)?;
            let needs_index = existing.is_none();
            Ok((existing.unwrap_or(text), needs_index))
        } else {
            Ok((text, false))
        }
    })
    .await?;
    if text.trim().is_empty() {
        // An empty Vision result is a finished image, same as Maccy leaving the title blank.
        // Persist it so the list can drop Extract text. Translate still does not write a projection.
        if record.kind == "image" && action == "ocr" && needs_index {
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
    if action == "translate" {
        nami::translation::validate_text(&text)?;
    }
    let is_ocr = action == "ocr";
    if is_ocr && record.kind == "image" && needs_index {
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
    let translation = (!is_ocr).then(|| crate::ClipboardTranslationContext {
        record_id: record.id.clone(),
        text,
        source_app: record.source_app.clone(),
        error: None,
    });
    let ocr_record_id = is_ocr.then(|| record.id.clone());
    on_main(app, move |app| {
        let state = app.state::<AppState>();
        {
            let regions = state.windows.lock().unwrap();
            if state.image_text_operation.load(Ordering::SeqCst) != operation
                || !is_ocr && state.clipboard_side_translation.revision() != translation_revision
                || regions.records_session != session
                || !regions.clipboard_visible
                || state.records_dirty.load(Ordering::SeqCst)
            {
                return Err("cancelled".into());
            }
            if is_ocr && regions.detail_selection_revision != start_detail_revision {
                return Ok(());
            }
        }
        if let Some(record_id) = ocr_record_id {
            return windows::open_clipboard_ocr(&app, record_id);
        }
        if let Some(translation) = translation {
            let translated_record_id = translation.record_id.clone();
            *state.clipboard_translation.lock().unwrap() = Some(translation);
            let delivery = windows::open_clipboard_translation(&app, translated_record_id)
                .and_then(|_| {
                    let view = app.get_webview("translation").ok_or("window_unavailable")?;
                    view.emit("clipboard_translation_ready", ())
                        .map_err(|_| "event_emit".to_string())
                });
            if delivery.is_err() {
                state.clipboard_translation.lock().unwrap().take();
            }
            delivery?;
        }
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
        assert_eq!(cache.get("empty"), Some(String::new()));
        for index in 0..64 {
            cache.insert(index.to_string(), "recognized text".into());
        }
        assert_eq!(cache.get("empty"), None);
        assert!(cache.get("0").is_some());
        cache.insert("new".into(), "recognized text".into());
        assert!(cache.get("0").is_some());
        assert_eq!(cache.get("1"), None);
        cache.insert("large".into(), "x".repeat(4 * 1024 * 1024));
        assert_eq!(cache.ocr.len(), 1);
        cache.insert("too-large".into(), "x".repeat(4 * 1024 * 1024 + 1));
        assert_eq!(cache.ocr.len(), 1);
    }

    #[test]
    fn qr_cache_and_paste_helpers_deduplicate_and_validate_paths() {
        let mut cache = ImageTextCache::default();
        cache.insert_qr("empty".into(), Vec::new());
        assert_eq!(cache.get_qr("empty"), Some(Vec::new()));
        cache.insert_qr("qr".into(), vec!["https://example.com".into()]);
        assert_eq!(cache.get_qr("qr"), Some(vec!["https://example.com".into()]));
        assert_eq!(
            format_qr_paste_text(vec![
                "  https://example.com  ".into(),
                "".into(),
                "https://example.com".into(),
                "second".into()
            ]),
            Some("https://example.com\nsecond".into())
        );
        assert_eq!(format_qr_paste_text(vec!["   ".into()]), None);

        let root = std::env::temp_dir().join(format!("nami-qr-paths-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("exists.png");
        std::fs::write(&file, b"png").unwrap();
        let missing = root.join("missing.png");
        let existing_path = file.to_string_lossy().into_owned();
        let missing_path = missing.to_string_lossy().into_owned();
        assert_eq!(
            valid_existing_paths(std::slice::from_ref(&existing_path)),
            Some(existing_path.clone())
        );
        assert_eq!(valid_existing_paths(&[existing_path, missing_path]), None);
        let _ = std::fs::remove_dir_all(&root);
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
        assert!(eligible(&record).is_ok());
        record.is_favorite = true;
        assert!(eligible(&record).is_ok());
        assert!(revalidate(&record, "text", "synthetic").is_ok());
        record.fingerprint = "edited-text".into();
        assert_eq!(
            revalidate(&record, "text", "synthetic"),
            Err("cancelled".into())
        );
        record.kind = "image".into();
        record.is_favorite = false;
        assert!(eligible(&record).is_ok());
        assert_eq!(
            revalidate(&record, "text", "edited-text"),
            Err("cancelled".into())
        );
        record.kind = "files".into();
        assert_eq!(eligible(&record), Err("invalid_argument".into()));
        assert_eq!(
            image_bytes(&record, std::path::Path::new("/tmp")),
            Err("invalid_argument".into())
        );
        record.kind = "unknown".into();
        assert_eq!(eligible(&record), Err("invalid_argument".into()));
    }
}
