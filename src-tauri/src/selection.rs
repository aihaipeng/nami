use crate::{platform, windows, AppState};
use serde::Serialize;
use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotContext {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub size_bytes: usize,
    pub captured_at_ms: i64,
    pub ocr_status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocr_error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotOcrEvent {
    pub id: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct ScreenshotSession {
    pub id: String,
    pub revision: u64,
    pub bytes: Arc<Vec<u8>>,
    pub ocr_status: &'static str,
    pub ocr_text: Option<String>,
    pub ocr_error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionContext {
    pub text: String,
    pub source_app: Option<serde_json::Value>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presentation_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<ScreenshotContext>,
}

pub struct SelectionOrigin {
    target: Option<platform::Target>,
}

pub fn prepare_selected(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.selection_busy.load(Ordering::SeqCst) {
        return;
    }
    let target = platform::capture_selection_target();
    state.capture_pending_window_anchor(app, nami::model::WindowKind::Translation, true);
    *nami::lock_or_recover(&state.selection_origin) = Some(SelectionOrigin { target });
}

struct CaptureGuard(AppHandle);
impl Drop for CaptureGuard {
    fn drop(&mut self) {
        self.0
            .state::<AppState>()
            .selection_busy
            .store(false, Ordering::SeqCst);
    }
}

const AX_STABILIZE_DELAY: Duration = Duration::from_millis(150);
const COPY_POLL_INTERVAL: Duration = Duration::from_millis(10);
const COPY_ATTEMPTS: usize = 22;
const COPY_SETTLE_INTERVAL: Duration = Duration::from_millis(10);
const COPY_SETTLE_ATTEMPTS: usize = 20;
const COPY_FINISH_ATTEMPTS: usize = 3;
const CAPTURE_ATTEMPTS: usize = 2;

struct CopyGuard(AppHandle);
impl CopyGuard {
    fn new(app: &AppHandle) -> Self {
        app.state::<AppState>()
            .selection_copy_busy
            .store(true, Ordering::SeqCst);
        Self(app.clone())
    }
}
impl Drop for CopyGuard {
    fn drop(&mut self) {
        self.0
            .state::<AppState>()
            .selection_copy_busy
            .store(false, Ordering::SeqCst);
        let owned = self.0.clone();
        platform::defer_on_main(move || {
            let state = owned.state::<AppState>();
            if !state.selection_busy.load(Ordering::SeqCst)
                && !state.selection_copy_busy.load(Ordering::SeqCst)
                && !platform::app_is_active()
            {
                let _ = windows::blur_unpinned_windows(&owned);
            }
        });
    }
}

async fn selection_ax<T: Send + 'static>(
    app: &AppHandle,
    revision: u64,
    operation: impl FnOnce() -> T + Send + 'static,
) -> Result<T, &'static str> {
    crate::commands::on_main(app, move |app| {
        selection_is_current(&app.state::<AppState>(), revision)
            .then_some(())
            .ok_or("translation_cancelled")
    })
    .await
    .map_err(|_| "main_thread_unavailable")??;
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        // Guard against hung target processes blocking Windows UI Automation indefinitely
        // and locking `selection_busy` (mirrors macOS AXUIElement 250ms messaging timeout).
        tokio::time::timeout(
            std::time::Duration::from_millis(450),
            tauri::async_runtime::spawn_blocking(operation),
        )
        .await
        .map_err(|_| "selection_focus_unavailable")?
        .map_err(|_| "selection_unavailable")
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    {
        tauri::async_runtime::spawn_blocking(operation)
            .await
            .map_err(|_| "selection_unavailable")
    }
}

fn selection_is_current(state: &AppState, revision: u64) -> bool {
    state.selection_revision.load(Ordering::SeqCst) == revision
}

/// Reads the focused selection directly. When the first pass is empty, wakes
/// the application accessibility tree once and re-reads the focused element
/// from the application root.
async fn ax_capture(
    app: &AppHandle,
    target: Option<platform::Target>,
    revision: u64,
) -> Result<String, &'static str> {
    let direct = match selection_ax(app, revision, move || platform::selected_text(target)).await {
        Ok(Ok(text)) => text,
        // A missing focus or unavailable application is equivalent to an
        // empty direct read. Chromium-family applications may still expose the
        // selection after the application accessibility switch is enabled.
        Ok(Err("selection_application_unavailable" | "selection_focus_unavailable")) => {
            String::new()
        }
        Ok(Err(code)) => return Err(code),
        Err(code) => return Err(code),
    };
    if !direct.trim().is_empty() {
        return Ok(direct);
    }

    let Some(target) = target else {
        return Ok(String::new());
    };
    match selection_ax(app, revision, move || {
        platform::enable_selection_accessibility(target)
    })
    .await??
    {
        platform::ManualAccessibility::Enabled => {}
        platform::ManualAccessibility::AlreadyEnabled
        | platform::ManualAccessibility::Unsupported => {
            return Ok(String::new());
        }
    }
    if !selection_ax(app, revision, move || platform::wait_for_ax_ready(target)).await? {
        return Ok(String::new());
    }
    tokio::time::sleep(AX_STABILIZE_DELAY).await;
    let text =
        match selection_ax(app, revision, move || platform::selected_text(Some(target))).await {
            Ok(Ok(text)) => text,
            Ok(Err("selection_application_unavailable" | "selection_focus_unavailable")) => {
                String::new()
            }
            Ok(Err(code)) => return Err(code),
            Err(code) => return Err(code),
        };
    Ok(text)
}

fn copy_observed(
    initial_version: i64,
    initial_text: Option<&str>,
    initial_has_items: bool,
    payload: &platform::SelectionRead,
) -> bool {
    payload.version != initial_version
        || payload
            .text
            .as_deref()
            .is_some_and(|text| initial_text != Some(text))
        || (!initial_has_items && payload.has_items)
}

async fn wait_for_copy(
    app: &AppHandle,
    revision: u64,
    initial_version: i64,
    initial_text: Option<String>,
    initial_has_items: bool,
    initial_utf8_fingerprint: Option<(usize, u64)>,
) -> Result<i64, &'static str> {
    for _ in 0..COPY_ATTEMPTS {
        tokio::time::sleep(COPY_POLL_INTERVAL).await;
        let Some(payload) = selection_payload_if_changed(
            app,
            revision,
            initial_version,
            initial_has_items,
            initial_utf8_fingerprint,
        )
        .await?
        else {
            continue;
        };
        if copy_observed(
            initial_version,
            initial_text.as_deref(),
            initial_has_items,
            &payload,
        ) {
            return Ok(payload.version);
        }
    }
    Err("selection_copy_no_change")
}

async fn selection_payload_if_changed(
    app: &AppHandle,
    revision: u64,
    initial_version: i64,
    initial_has_items: bool,
    initial_utf8_fingerprint: Option<(usize, u64)>,
) -> Result<Option<platform::SelectionRead>, &'static str> {
    crate::commands::on_main(app, move |app| {
        if !selection_is_current(&app.state::<AppState>(), revision) {
            return Err("translation_cancelled");
        }
        Ok(platform::read_selection_payload_if_changed(
            initial_version,
            initial_has_items,
            initial_utf8_fingerprint,
        ))
    })
    .await
    .map_err(|_| "main_thread_unavailable")?
}

async fn selection_payload(
    app: &AppHandle,
    revision: u64,
) -> Result<platform::SelectionRead, &'static str> {
    crate::commands::on_main(app, move |app| {
        selection_is_current(&app.state::<AppState>(), revision)
            .then(platform::read_selection_payload)
            .ok_or("translation_cancelled")
    })
    .await
    .map_err(|_| "main_thread_unavailable")?
}

/// `changeCount` advances when a source clears the pasteboard, before it writes
/// the copied value. Wait for a text payload (or a definitive non-text payload)
/// before reading and restoring, otherwise a fast poll can mistake the gap for
/// an empty selection and restore while the source is still writing.
async fn wait_for_selection_payload(
    app: &AppHandle,
    revision: u64,
) -> Result<(String, i64), &'static str> {
    let mut settled: Option<(i64, String)> = None;
    for _ in 0..COPY_SETTLE_ATTEMPTS {
        let payload = selection_payload(app, revision).await?;
        if let Some(text) = payload.text {
            if settled
                .as_ref()
                .is_some_and(|(version, expected)| *version == payload.version && expected == &text)
            {
                return Ok((text, payload.version));
            }
            settled = Some((payload.version, text));
        } else {
            settled = None;
        }
        tokio::time::sleep(COPY_SETTLE_INTERVAL).await;
    }
    let payload = selection_payload(app, revision).await?;
    Ok((payload.text.unwrap_or_default(), payload.version))
}

struct RestoreGuard {
    app: AppHandle,
    saved: Arc<platform::CopySnapshot>,
    expected_version: Option<i64>,
    armed: bool,
}

impl RestoreGuard {
    fn new(app: &AppHandle, saved: Arc<platform::CopySnapshot>) -> Self {
        Self {
            app: app.clone(),
            saved,
            expected_version: None,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }

    async fn restore_now(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        let saved = Arc::clone(&self.saved);
        let expected_version = self.expected_version;
        let _ = crate::commands::on_main(&self.app, move |app| {
            if let Ok(Some(restored)) =
                platform::restore_selection_copy_if_changed(&saved, expected_version)
            {
                app.state::<AppState>()
                    .clipboard_version
                    .store(restored, Ordering::SeqCst);
            }
        })
        .await;
    }
}

impl Drop for RestoreGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        let owned = self.app.clone();
        let saved = Arc::clone(&self.saved);
        let expected_version = self.expected_version;
        let _ = self.app.run_on_main_thread(move || {
            if let Ok(Some(restored)) =
                platform::restore_selection_copy_if_changed(&saved, expected_version)
            {
                owned
                    .state::<AppState>()
                    .clipboard_version
                    .store(restored, Ordering::SeqCst);
            }
        });
    }
}

/// Snapshots the pasteboard, activates the captured application, sends the
/// layout-aware copy shortcut, waits for the copied payload to settle, then
/// restores the snapshot. Reuses a verified unmodified snapshot from round 1
/// on retry to avoid double deep-copying large pasteboards.
async fn copy_capture(
    app: &AppHandle,
    target: Option<platform::Target>,
    revision: u64,
    reusable_snapshot: &mut Option<Arc<platform::CopySnapshot>>,
    open_when_empty: bool,
) -> Result<String, &'static str> {
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    if !selection_is_current(&state, revision) {
        return Err("translation_cancelled");
    }
    let _guard = CopyGuard::new(app);
    let previous = reusable_snapshot.take();
    let saved = crate::commands::on_main(app, move |app| {
        if !selection_is_current(&app.state::<AppState>(), revision) {
            return Err("translation_cancelled");
        }
        let saved =
            if let Some(prev) = previous.filter(|s| platform::clipboard_version() == s.version) {
                platform::resend_selection_copy(target)?;
                prev
            } else {
                Arc::new(platform::begin_selection_copy(target)?)
            };
        Ok(saved)
    })
    .await
    .map_err(|_| "main_thread_unavailable")??;
    let mut restore_guard = RestoreGuard::new(app, Arc::clone(&saved));
    // Trigger cold translation WebView creation strictly AFTER Cmd+C is posted
    // so target focus is undisturbed while creating the hidden window in parallel
    // with wait_for_copy.
    if open_when_empty && app.get_window("translation").is_none() {
        let owned = app.clone();
        let _ = app.run_on_main_thread(move || {
            if selection_is_current(&owned.state::<AppState>(), revision)
                && owned.get_window("translation").is_none()
            {
                if let Err(code) = windows::ensure_translation_window(&owned) {
                    eprintln!("Nami translation prewarm: {code}");
                }
            }
        });
    }
    let outcome = async {
        let observed = wait_for_copy(
            app,
            revision,
            saved.version,
            saved.initial_text.clone(),
            saved.initial_has_items,
            saved.initial_utf8_fingerprint,
        )
        .await?;
        restore_guard.expected_version = Some(observed);
        let (mut text, mut observed_version) = wait_for_selection_payload(app, revision).await?;
        restore_guard.expected_version = Some(observed_version);
        for _ in 0..COPY_FINISH_ATTEMPTS {
            let saved = Arc::clone(&saved);
            let finish_text = text.clone();
            let result = crate::commands::on_main(app, move |app| {
                if !selection_is_current(&app.state::<AppState>(), revision) {
                    return Err("translation_cancelled");
                }
                let (text, restored) =
                    platform::finish_selection_copy(&saved, finish_text, observed_version)?;
                app.state::<AppState>()
                    .clipboard_version
                    .store(restored, Ordering::SeqCst);
                Ok(text)
            })
            .await
            .map_err(|_| "main_thread_unavailable")?;
            match result {
                Ok(text) => {
                    restore_guard.disarm();
                    return Ok(text);
                }
                Err("selection_copy_changed") => {
                    let (next_text, next_version) =
                        wait_for_selection_payload(app, revision).await?;
                    text = next_text;
                    observed_version = next_version;
                    restore_guard.expected_version = Some(observed_version);
                }
                Err(code) => return Err(code),
            }
        }
        Err("selection_copy_changed")
    }
    .await;
    if outcome == Err("selection_copy_no_change") && restore_guard.expected_version.is_none() {
        let expected = saved.version;
        let unchanged =
            crate::commands::on_main(app, move |_| platform::clipboard_version() == expected)
                .await
                .unwrap_or(false);
        if unchanged {
            restore_guard.disarm();
            *reusable_snapshot = Some(saved);
            return outcome;
        }
    }
    if outcome.is_err() {
        restore_guard.restore_now().await;
    }
    outcome
}

fn should_abort_capture(error: &str) -> bool {
    matches!(error, "translation_cancelled" | "selection_secure")
}

async fn capture_text(
    app: &AppHandle,
    target: Option<platform::Target>,
    revision: u64,
    open_when_empty: bool,
) -> Result<String, &'static str> {
    let mut last_error = "selection_unavailable";
    let mut reusable_snapshot: Option<Arc<platform::CopySnapshot>> = None;
    for _ in 0..CAPTURE_ATTEMPTS {
        let mut ax_error = None;
        match ax_capture(app, target, revision).await {
            Ok(text) if !text.trim().is_empty() => return Ok(text),
            Ok(_) => {}
            Err(code) if should_abort_capture(code) => return Err(code),
            Err(code) => ax_error = Some(code),
        }
        match copy_capture(
            app,
            target,
            revision,
            &mut reusable_snapshot,
            open_when_empty,
        )
        .await
        {
            Ok(text) => return Ok(text),
            Err(code) if should_abort_capture(code) => return Err(code),
            Err("selection_copy_no_change") => {
                last_error = ax_error.unwrap_or("selection_copy_no_change");
            }
            Err(code) => last_error = code,
        }
    }
    Err(last_error)
}

pub fn show_blank(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    nami::lock_or_recover(&state.selection_origin).take();
    state.capture_pending_window_anchor(app, nami::model::WindowKind::Translation, true);
    state.standalone_translation.clear();
    let revision = state.selection_revision.fetch_add(1, Ordering::SeqCst) + 1;
    queue_input(
        app,
        revision,
        platform::capture_target(),
        String::new(),
        None,
    )
}

pub(crate) fn clear_screenshot_session(app: &AppHandle) {
    let state = app.state::<AppState>();
    let had_screenshot = nami::lock_or_recover(&state.translation_screenshot)
        .take()
        .is_some();
    if had_screenshot {
        crate::commands::dismiss_translation_enlarged_preview(app);
    }
}

struct ScreenshotCaptureGuard(AppHandle);
impl Drop for ScreenshotCaptureGuard {
    fn drop(&mut self) {
        self.0
            .state::<AppState>()
            .screenshot_busy
            .store(false, Ordering::SeqCst);
    }
}

pub fn start_screenshot_translate(app: &AppHandle) -> Result<(), String> {
    if !platform::capabilities().screenshot_translation {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    if state.screenshot_busy.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let target = platform::capture_selection_target();
    state.capture_pending_window_anchor(app, nami::model::WindowKind::Translation, true);
    let has_screen_recording = platform::screen_recording();
    let hide_unpinned = {
        let windows = nami::lock_or_recover(&state.windows);
        windows.standalone_translation_visible && !windows.translation_pinned
    };
    if has_screen_recording && hide_unpinned {
        let _ = windows::hide(app, "translation");
    }
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let _guard = ScreenshotCaptureGuard(app_handle.clone());
        if !has_screen_recording {
            let _ =
                tauri::async_runtime::spawn_blocking(|| platform::request_screen_recording(false))
                    .await;
            let _ = crate::commands::on_main(&app_handle, move |app| {
                let state = app.state::<AppState>();
                state.standalone_translation.clear();
                let revision = state.selection_revision.fetch_add(1, Ordering::SeqCst) + 1;
                queue_input(
                    &app,
                    revision,
                    target,
                    String::new(),
                    Some("screen_recording_permission_required".into()),
                )
            })
            .await;
            return;
        }
        let captured =
            tauri::async_runtime::spawn_blocking(platform::capture_interactive_screenshot)
                .await
                .map_err(|_| "screenshot_capture_failed");
        let platform::CapturedScreenshot {
            bytes,
            width,
            height,
        } = match captured {
            Ok(Ok(Some(data))) => data,
            Ok(Ok(None)) => return,
            Ok(Err(code)) | Err(code) => {
                eprintln!("Nami screenshot capture: {code}");
                return;
            }
        };
        let screenshot_id = uuid::Uuid::new_v4().to_string();
        let captured_at_ms = chrono::Utc::now().timestamp_millis();
        let size_bytes = bytes.len();
        let bytes = Arc::new(bytes);
        let bytes_for_session = Arc::clone(&bytes);
        let id_for_main = screenshot_id.clone();
        let queued = crate::commands::on_main(&app_handle, move |app| {
            let state = app.state::<AppState>();
            state.standalone_translation.clear();
            let revision = state.selection_revision.fetch_add(1, Ordering::SeqCst) + 1;
            *nami::lock_or_recover(&state.translation_screenshot) = Some(ScreenshotSession {
                id: id_for_main.clone(),
                revision,
                bytes: bytes_for_session,
                ocr_status: "pending",
                ocr_text: None,
                ocr_error: None,
            });
            queue_screenshot_input(
                &app,
                revision,
                target,
                ScreenshotContext {
                    id: id_for_main,
                    width,
                    height,
                    size_bytes,
                    captured_at_ms,
                    ocr_status: "pending",
                    ocr_error: None,
                },
            )?;
            Ok::<u64, String>(revision)
        })
        .await;
        let revision = match queued {
            Ok(Ok(rev)) => rev,
            Ok(Err(code)) => {
                eprintln!("Nami screenshot dispatch: {code}");
                return;
            }
            Err(code) => {
                eprintln!("Nami screenshot dispatch: {code}");
                return;
            }
        };
        // Release screenshot_busy before waiting for OCR so user can immediately start a new capture.
        drop(_guard);
        let ocr_app = app_handle.clone();
        tauri::async_runtime::spawn(async move {
            let state = ocr_app.state::<AppState>();
            let (_explicit_guard, _vision_lock) =
                crate::clipboard_text::acquire_explicit_vision_work(&state).await;
            let still_current = {
                let state = ocr_app.state::<AppState>();
                let guard = nami::lock_or_recover(&state.translation_screenshot);
                guard.as_ref().is_some_and(|session| {
                    session.id == screenshot_id && session.revision == revision
                })
            };
            if !still_current {
                return;
            }
            let bytes_for_ocr = Arc::clone(&bytes);
            let ocr_result = tauri::async_runtime::spawn_blocking(move || {
                platform::recognize_image_text(&bytes_for_ocr)
            })
            .await
            .map_err(|_| "ocr_recognition_failed".to_owned())
            .and_then(|res| res);
            drop(_vision_lock);

            let event = {
                let state = ocr_app.state::<AppState>();
                let mut guard = nami::lock_or_recover(&state.translation_screenshot);
                let Some(session) = guard
                    .as_mut()
                    .filter(|s| s.id == screenshot_id && s.revision == revision)
                else {
                    return;
                };
                match ocr_result {
                    Ok(text) if !text.trim().is_empty() => {
                        session.ocr_status = "ready";
                        session.ocr_text = Some(text.clone());
                        session.ocr_error = None;
                        ScreenshotOcrEvent {
                            id: screenshot_id.clone(),
                            status: "ready",
                            text: Some(text),
                            error: None,
                        }
                    }
                    Ok(_) => {
                        session.ocr_status = "empty";
                        session.ocr_text = None;
                        session.ocr_error = None;
                        ScreenshotOcrEvent {
                            id: screenshot_id.clone(),
                            status: "empty",
                            text: None,
                            error: None,
                        }
                    }
                    Err(code) => {
                        session.ocr_status = "failed";
                        session.ocr_text = None;
                        session.ocr_error = Some(code.clone());
                        ScreenshotOcrEvent {
                            id: screenshot_id.clone(),
                            status: "failed",
                            text: None,
                            error: Some(code),
                        }
                    }
                }
            };
            if let Some(view) = ocr_app.get_webview("translation") {
                let _ = view.emit("translation_screenshot_ocr_ready", event);
            }
        });
    });
    Ok(())
}

fn queue_screenshot_input(
    app: &AppHandle,
    revision: u64,
    target: Option<platform::Target>,
    screenshot: ScreenshotContext,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let source_app = target.and_then(platform::target_app_info);
    *nami::lock_or_recover(&state.selection) = Some(SelectionContext {
        text: String::new(),
        source_app,
        error: None,
        presentation_id: Some(revision),
        screenshot: Some(screenshot),
    });
    *nami::lock_or_recover(&state.selection_presentation) = Some(revision);
    *nami::lock_or_recover(&state.selection_target) = target;
    dispatch(app)
}

pub(crate) fn queue_input(
    app: &AppHandle,
    revision: u64,
    target: Option<platform::Target>,
    text: String,
    error: Option<String>,
) -> Result<(), String> {
    clear_screenshot_session(app);
    let state = app.state::<AppState>();
    let source_app = if text.is_empty() {
        None
    } else {
        target.and_then(platform::target_app_info)
    };
    *nami::lock_or_recover(&state.selection) = Some(SelectionContext {
        text,
        source_app,
        error,
        presentation_id: Some(revision),
        screenshot: None,
    });
    *nami::lock_or_recover(&state.selection_presentation) = Some(revision);
    *nami::lock_or_recover(&state.selection_target) = target;
    dispatch(app)
}

pub fn show_selected(app: &AppHandle, open_when_empty: bool) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.selection_busy.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let revision = state.selection_revision.fetch_add(1, Ordering::SeqCst) + 1;
    *nami::lock_or_recover(&state.selection) = None;
    *nami::lock_or_recover(&state.selection_presentation) = None;
    let origin = nami::lock_or_recover(&state.selection_origin)
        .take()
        .unwrap_or_else(|| {
            let target = platform::capture_selection_target();
            state.capture_pending_window_anchor(app, nami::model::WindowKind::Translation, true);
            SelectionOrigin { target }
        });
    let SelectionOrigin { target } = origin;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let guard = CaptureGuard(app.clone());
        let result = if !platform::accessibility() {
            Err("permission_required")
        } else {
            capture_text(&app, target, revision, open_when_empty).await
        };
        let owned = app.clone();
        let _ = app.run_on_main_thread(move || {
            let _guard = guard;
            let state = owned.state::<AppState>();
            if !selection_is_current(&state, revision) {
                return;
            }
            let (text, error) = match result {
                Ok(text) => (text, None),
                // A completed capture with no new clipboard version means there
                // was no selection; deliver an empty context instead of an error.
                Err("selection_copy_no_change" | "selection_empty" | "selection_secure") => {
                    (String::new(), None)
                }
                Err("target_unavailable") if target.is_none() => (String::new(), None),
                Err(code) => (String::new(), Some(code.to_string())),
            };
            if text.is_empty() && !open_when_empty && error.is_none() {
                return;
            }
            state.standalone_translation.clear();
            if let Err(code) = queue_input(&owned, revision, target, text, error) {
                eprintln!("Nami selection dispatch: {code}");
            }
        });
    });
    Ok(())
}

pub(crate) fn take_selection(state: &AppState) -> Option<SelectionContext> {
    let mut context = nami::lock_or_recover(&state.selection).take()?;
    if let Some(shot) = context.screenshot.as_mut() {
        let guard = nami::lock_or_recover(&state.translation_screenshot);
        if let Some(session) = guard.as_ref().filter(|s| s.id == shot.id) {
            shot.ocr_status = session.ocr_status;
            shot.ocr_error = session.ocr_error.clone();
            if session.ocr_status == "ready" {
                if let Some(text) = session.ocr_text.as_ref() {
                    context.text = text.clone();
                }
            }
        }
    }
    Some(context)
}

pub(crate) fn dispatch(app: &AppHandle) -> Result<(), String> {
    if windows::ensure_translation_window(app)? {
        if let Some(view) = app.get_webview("translation") {
            let _ = view.emit("selection_ready", ());
        }
    }
    Ok(())
}

pub(crate) fn present(app: &AppHandle, presentation_id: u64) -> Result<(), String> {
    let state = app.state::<AppState>();
    if *nami::lock_or_recover(&state.selection_presentation) != Some(presentation_id) {
        return Ok(());
    }
    nami::lock_or_recover(&state.selection_presentation).take();
    let target = nami::lock_or_recover(&state.selection_target).take();
    *nami::lock_or_recover(&state.target) = target;
    state.operation.fetch_add(1, Ordering::SeqCst);
    windows::resume_navigation(app, "translation")
}

#[cfg(all(
    feature = "ui-tests",
    target_os = "macos",
    not(feature = "portable-ui")
))]
pub(crate) fn test_empty_summon(app: &AppHandle, open_when_empty: bool) -> Result<(), String> {
    // The UI handoff case must not depend on whichever real application happens
    // to be frontmost. Capture-empty and clipboard restore are covered by the
    // cross-app `empty` fixture; this helper exercises only empty delivery.
    if !matches!(
        app.config().identifier.as_str(),
        "dev.local.nami.ui-tests" | "dev.local.nami.ui-tests.denial"
    ) {
        return Err("permission_denied".into());
    }
    let state = app.state::<AppState>();
    if state.selection_busy.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let revision = state.selection_revision.fetch_add(1, Ordering::SeqCst) + 1;
    *nami::lock_or_recover(&state.selection_origin) = None;
    *nami::lock_or_recover(&state.selection) = None;
    *nami::lock_or_recover(&state.selection_presentation) = None;
    let owned = app.clone();
    tauri::async_runtime::spawn(async move {
        let guard = CaptureGuard(owned.clone());
        let handle = owned.clone();
        let _ = handle.run_on_main_thread(move || {
            let _guard = guard;
            let state = owned.state::<AppState>();
            if !selection_is_current(&state, revision) {
                return;
            }
            if !open_when_empty {
                return;
            }
            state.standalone_translation.clear();
            if let Err(code) = queue_input(&owned, revision, None, String::new(), None) {
                eprintln!("Nami test selection dispatch: {code}");
            }
        });
    });
    Ok(())
}

#[cfg(all(
    feature = "ui-tests",
    target_os = "macos",
    not(feature = "portable-ui")
))]
pub(crate) fn test_summon_from(
    app: &AppHandle,
    target: Option<platform::Target>,
    open_when_empty: bool,
) -> Result<(), String> {
    if !matches!(
        app.config().identifier.as_str(),
        "dev.local.nami.ui-tests" | "dev.local.nami.ui-tests.denial"
    ) {
        return Err("permission_denied".into());
    }
    *nami::lock_or_recover(&app.state::<AppState>().selection_origin) =
        Some(SelectionOrigin { target });
    show_selected(app, open_when_empty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_context_cannot_cancel_the_next_selection_capture() {
        let state = AppState::default();
        let old = state.selection_revision.fetch_add(1, Ordering::SeqCst) + 1;
        let current = state.selection_revision.fetch_add(1, Ordering::SeqCst) + 1;
        // A late context may still cancel its translation while the next AX read is running.
        state.standalone_translation.bump_revision();
        assert!(selection_is_current(&state, current));
        assert!(!selection_is_current(&state, old));
    }

    #[test]
    fn a_late_write_without_a_version_change_is_observed() {
        let payload = platform::SelectionRead {
            version: 7,
            text: Some("copied".into()),
            has_items: true,
        };
        assert!(copy_observed(7, None, false, &payload));
    }

    #[test]
    fn a_version_change_is_observed_even_for_the_same_text() {
        let payload = platform::SelectionRead {
            version: 8,
            text: Some("same".into()),
            has_items: true,
        };
        assert!(copy_observed(7, Some("same"), true, &payload));
    }

    #[test]
    fn cancelled_and_secure_errors_short_circuit_retries() {
        assert!(should_abort_capture("translation_cancelled"));
        assert!(should_abort_capture("selection_secure"));
        assert!(!should_abort_capture("selection_copy_no_change"));
        assert!(!should_abort_capture("selection_focus_unavailable"));
    }

    #[test]
    fn take_selection_merges_completed_screenshot_ocr_state() {
        let state = AppState::default();
        *nami::lock_or_recover(&state.translation_screenshot) = Some(ScreenshotSession {
            id: "shot-fast".into(),
            revision: 4,
            bytes: Arc::new(vec![1, 2, 3]),
            ocr_status: "ready",
            ocr_text: Some("Recognized text".into()),
            ocr_error: None,
        });
        *nami::lock_or_recover(&state.selection) = Some(SelectionContext {
            text: String::new(),
            source_app: None,
            error: None,
            presentation_id: Some(4),
            screenshot: Some(ScreenshotContext {
                id: "shot-fast".into(),
                width: 120,
                height: 40,
                size_bytes: 3,
                captured_at_ms: 1000,
                ocr_status: "pending",
                ocr_error: None,
            }),
        });
        let taken = take_selection(&state).expect("selection context");
        assert_eq!(taken.text, "Recognized text");
        let shot = taken.screenshot.expect("screenshot context");
        assert_eq!(shot.ocr_status, "ready");
        assert_eq!(shot.ocr_error, None);
    }
}
