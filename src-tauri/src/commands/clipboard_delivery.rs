#[allow(unused_imports)]
use super::*;
#[tauri::command]
pub async fn clipboard_record_use(
    window: Webview,
    app: AppHandle,
    record_id: String,
    action: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    use crate::clipboard_runtime::PayloadMode;
    let mode = match action.as_str() {
        "paste" | "activate" => PayloadMode::Restore {
            plain_text: nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
                .paste_as_plain_text,
        },
        "pastePlain" => PayloadMode::PlainText,
        "pastePaths" => PayloadMode::FilePaths,
        _ => return Err("invalid_argument".into()),
    };
    let operation = on_main(&app, |app| {
        let state = app.state::<AppState>();
        let operation = state.operation.fetch_add(1, Ordering::SeqCst) + 1;
        state.image_text_operation.fetch_add(1, Ordering::SeqCst);
        operation
    })
    .await?;
    let state = app.state::<AppState>();
    let used_id = record_id.clone();
    let write = state.clipboard_writes.lock().await;
    let (payload, skipped_missing) =
        match crate::clipboard_runtime::payload_for_delivery(&app, record_id, mode).await {
            Ok(resolved) => resolved,
            Err(code) if code == "clipboard_file_missing" => {
                emit_clipboard_file_status_changed(&app, Some(&window), &used_id);
                emit_clipboard_feedback(&app, &window, "copyFileMissing");
                return Ok(OperationResult::failed("clipboard_file_missing", None, 0));
            }
            Err(code) if code == "clipboard_file_denied" => {
                emit_clipboard_file_status_changed(&app, Some(&window), &used_id);
                emit_clipboard_feedback(&app, &window, "copyFileDenied");
                return Ok(OperationResult::failed("clipboard_file_denied", None, 0));
            }
            Err(code) if code == "clipboard_image_missing" => {
                emit_clipboard_feedback(&app, &window, "copyImageMissing");
                return Ok(OperationResult::failed("clipboard_image_missing", None, 0));
            }
            Err(error) => {
                emit_clipboard_feedback(&app, &window, "pasteFailed");
                return Err(error);
            }
        };
    if skipped_missing {
        emit_clipboard_file_status_changed(&app, None, &used_id);
    }
    // Transcode TIFF before taking the main thread. PNG bytes are left unchanged.
    let payload =
        tauri::async_runtime::spawn_blocking(move || platform::prepare_image_paste(payload))
            .await
            .map_err(|_| "storage_worker".to_string())?;
    let image_paste = image_history_paste(&payload);
    let feedback_window = window.clone();
    let initial = on_main(&app, move |app| {
        let state = app.state::<AppState>();
        let cancelled = state.operation.load(Ordering::SeqCst) != operation;
        if cancelled {
            return Err((
                OperationResult::failed("cancelled", None, platform::clipboard_version()),
                false,
            ));
        }
        // Fail silently without modifying the clipboard, hiding the window, or promoting
        // the record whenever auto-paste cannot be delivered to a live target.
        let Some(target) = *nami::lock_or_recover(&state.target) else {
            return Err((
                OperationResult::failed("target_unavailable", None, platform::clipboard_version()),
                false,
            ));
        };
        if let Err(code) = platform::can_deliver_to_target(target) {
            return Err((
                OperationResult::failed(code, None, platform::clipboard_version()),
                false,
            ));
        }
        if !platform::target_alive(target) {
            return Err((
                OperationResult::failed("target_unavailable", None, platform::clipboard_version()),
                false,
            ));
        }
        let version = match platform::write_clipboard_preverified(&payload) {
            Ok(version) => version,
            Err((code, version)) => {
                return Err((
                    OperationResult::failed(code, version, platform::clipboard_version()),
                    false,
                ))
            }
        };
        state.clipboard_version.store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(
            &app,
            crate::tray_menu::format_recent_copy_title_for_payload(&payload).as_deref(),
        );
        let written_at = std::time::Instant::now();
        let return_session = if window_focused_for_paste(&window.window()) {
            pinned_paste_session_for(
                &nami::lock_or_recover(&state.windows),
                nami::model::WindowKind::Clipboard,
            )
        } else {
            None
        };
        let hid_window = if !nami::lock_or_recover(&state.windows).clipboard_pinned {
            let _ = windows::hide_after_clipboard_use(&app);
            true
        } else {
            false
        };
        if !platform::activate(target) {
            return Err((
                OperationResult::failed(
                    "target_unavailable",
                    Some(version),
                    platform::clipboard_version(),
                ),
                hid_window,
            ));
        }
        Ok((target, version, written_at, return_session, hid_window))
    })
    .await?;
    let should_promote = nami::lock_or_recover(&state.clipboard_options).promote_on_paste;
    let result = finalize_clipboard_use(
        initial,
        write,
        should_promote,
        || promote_pasted_record(&app, used_id),
        |(target, version, written_at, return_session)| {
            deliver_pasted_keys(
                &app,
                target,
                version,
                written_at,
                image_paste,
                operation,
                return_session,
            )
        },
        |result, reveal_window| {
            let app = app.clone();
            async move { reveal_failure(&app, operation, &result, reveal_window).await }
        },
    )
    .await?;
    emit_paste_feedback(&app, &state, &feedback_window, &result);
    Ok(result)
}

pub(super) fn emit_clipboard_feedback(app: &AppHandle, source_window: &Webview, kind: &str) {
    if source_window.label() == "clipboard" {
        return;
    }
    if let Some(view) = app.get_webview("clipboard") {
        let _ = view.emit("clipboard_feedback", kind);
    }
}

pub(super) fn emit_clipboard_file_status_changed(
    app: &AppHandle,
    exclude_window: Option<&Webview>,
    record_id: &str,
) {
    let excluded = exclude_window.map(Webview::label);
    for label in crate::CLIPBOARD_WEBVIEWS {
        if excluded == Some(*label) {
            continue;
        }
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit("clipboard_file_status_changed", record_id);
        }
    }
}

pub(super) fn emit_paste_feedback_with_success(
    app: &AppHandle,
    state: &AppState,
    source_window: &Webview,
    result: &OperationResult,
    success_kind: &'static str,
) {
    let allow_success = nami::lock_or_recover(&state.windows).clipboard_pinned;
    let kind = if result.status == "dispatched" {
        allow_success.then_some(success_kind)
    } else {
        paste_feedback_kind(result, false)
    };
    if let Some(kind) = kind {
        emit_clipboard_feedback(app, source_window, kind);
    }
}

fn emit_paste_feedback(
    app: &AppHandle,
    state: &AppState,
    source_window: &Webview,
    result: &OperationResult,
) {
    emit_paste_feedback_with_success(app, state, source_window, result, "pasted");
}

pub(super) fn copy_feedback_kind(result: &OperationResult) -> Option<&'static str> {
    if result.copy_status == "current" {
        return Some("copied");
    }
    match result.code {
        Some("cancelled") => None,
        Some("clipboard_file_missing") => Some("copyFileMissing"),
        Some("clipboard_file_denied") => Some("copyFileDenied"),
        Some("clipboard_file_too_large") => Some("copyFileTooLarge"),
        Some("clipboard_image_missing") => Some("copyImageMissing"),
        _ => Some("copyFailed"),
    }
}

fn paste_feedback_kind(result: &OperationResult, allow_success: bool) -> Option<&'static str> {
    if result.status == "dispatched" {
        return allow_success.then_some("pasted");
    }
    match result.code {
        Some("cancelled") => None,
        Some("clipboard_file_missing") => Some("copyFileMissing"),
        Some("clipboard_file_denied") => Some("copyFileDenied"),
        Some("clipboard_file_too_large") => Some("copyFileTooLarge"),
        Some("clipboard_image_missing") => Some("copyImageMissing"),
        Some("ocr_no_text") => Some("pasteNoText"),
        Some("permission_required") => Some("pastePermissionRequired"),
        _ => Some("pasteFailed"),
    }
}

async fn clipboard_record_copy_inner(
    app: &AppHandle,
    record_id: String,
) -> Result<OperationResult, String> {
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    use crate::clipboard_runtime::PayloadMode;
    let operation = on_main(app, |app| {
        let state = app.state::<AppState>();
        let operation = state.operation.fetch_add(1, Ordering::SeqCst) + 1;
        state.image_text_operation.fetch_add(1, Ordering::SeqCst);
        operation
    })
    .await?;
    let state = app.state::<AppState>();
    let write = state.clipboard_writes.lock().await;
    let status_record_id = record_id.clone();
    let (payload, skipped_missing) = match crate::clipboard_runtime::payload_for_delivery(
        app,
        record_id,
        PayloadMode::Restore { plain_text: false },
    )
    .await
    {
        Ok(resolved) => resolved,
        Err(code) if code == "clipboard_file_missing" => {
            return Ok(OperationResult::failed("clipboard_file_missing", None, 0))
        }
        Err(code) if code == "clipboard_file_denied" => {
            return Ok(OperationResult::failed("clipboard_file_denied", None, 0))
        }
        Err(code) if code == "clipboard_image_missing" => {
            return Ok(OperationResult::failed("clipboard_image_missing", None, 0))
        }
        Err(error) => return Err(error),
    };
    if skipped_missing {
        emit_clipboard_file_status_changed(app, None, &status_record_id);
    }
    let payload =
        tauri::async_runtime::spawn_blocking(move || platform::prepare_image_paste(payload))
            .await
            .map_err(|_| "storage_worker".to_string())?;
    let written = on_main(app, move |app| {
        let state = app.state::<AppState>();
        if state.operation.load(Ordering::SeqCst) != operation {
            return Err(OperationResult::failed(
                "cancelled",
                None,
                platform::clipboard_version(),
            ));
        }
        let version = match platform::write_clipboard_preverified(&payload) {
            Ok(version) => version,
            Err((code, version)) => {
                return Err(OperationResult::failed(
                    code,
                    version,
                    platform::clipboard_version(),
                ))
            }
        };
        state.clipboard_version.store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(
            &app,
            crate::tray_menu::format_recent_copy_title_for_payload(&payload).as_deref(),
        );
        Ok(())
    })
    .await?;
    let result = match written {
        Ok(()) => OperationResult {
            status: "dispatched",
            copy_status: "current",
            code: None,
        },
        Err(result) => result,
    };
    drop(write);
    Ok(result)
}

#[tauri::command]
pub async fn clipboard_record_copy(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let missing_record_id = record_id.clone();
    match clipboard_record_copy_inner(&app, record_id).await {
        Ok(result) => {
            if matches!(
                result.code,
                Some("clipboard_file_missing" | "clipboard_file_denied")
            ) {
                emit_clipboard_file_status_changed(&app, Some(&window), &missing_record_id);
            }
            if let Some(kind) = copy_feedback_kind(&result) {
                emit_clipboard_feedback(&app, &window, kind);
            }
            Ok(result)
        }
        Err(error) => {
            emit_clipboard_feedback(&app, &window, "copyFailed");
            Err(error)
        }
    }
}

type PreparedClipboardUse<T> = (T, i64, std::time::Instant, Option<PinnedPasteSession>, bool);

pub(super) async fn finalize_clipboard_use<
    T,
    PromoteFut: std::future::Future<Output = Result<(), String>>,
    DeliverFut: std::future::Future<Output = Result<OperationResult, String>>,
    RevealFut: std::future::Future<Output = Result<(), String>>,
>(
    initial: Result<PreparedClipboardUse<T>, (OperationResult, bool)>,
    write: tokio::sync::MutexGuard<'_, ()>,
    should_promote: bool,
    promote: impl FnOnce() -> PromoteFut,
    deliver: impl FnOnce((T, i64, std::time::Instant, Option<PinnedPasteSession>)) -> DeliverFut,
    mut reveal: impl FnMut(OperationResult, bool) -> RevealFut,
) -> Result<OperationResult, String> {
    let (target, version, written_at, return_session, hid_window) = match initial {
        Ok(values) => {
            if should_promote {
                if let Err(error) = promote().await {
                    eprintln!("promote_pasted_record failed: {error}");
                }
            }
            values
        }
        Err((result, hid_window)) => {
            if should_promote && result.copy_status == "current" {
                if let Err(error) = promote().await {
                    eprintln!("promote_pasted_record failed: {error}");
                }
            }
            drop(write);
            if !matches!(
                result.code,
                Some(
                    "clipboard_file_missing"
                        | "clipboard_file_denied"
                        | "clipboard_image_missing"
                        | "ocr_no_text"
                )
            ) {
                let reveal_window = !(hid_window && result.copy_status == "current");
                reveal(result.clone(), reveal_window).await?;
            }
            return Ok(result);
        }
    };
    drop(write);
    let result = deliver((target, version, written_at, return_session)).await?;
    let reveal_window = !(hid_window && result.copy_status == "current");
    reveal(result.clone(), reveal_window).await?;
    Ok(result)
}

pub(super) async fn deliver_pasted_keys(
    app: &AppHandle,
    target: platform::Target,
    version: i64,
    written_at: std::time::Instant,
    image_paste: bool,
    operation: u64,
    return_session: Option<PinnedPasteSession>,
) -> Result<OperationResult, String> {
    let mut activation = None;
    for _ in 0..30 {
        let attempt = on_main(app, move |app| {
            let state = app.state::<AppState>();
            let current = platform::clipboard_version();
            let code = if state.operation.load(Ordering::SeqCst) != operation {
                Some("cancelled")
            } else if current != version {
                Some("clipboard_changed")
            } else if !platform::target_alive(target) {
                Some("target_unavailable")
            } else {
                None
            };
            if let Some(code) = code {
                return Some(Err(OperationResult::failed(code, Some(version), current)));
            }
            if !platform::target_focused(target) {
                return None;
            }
            // Chromium drops an image paste that arrives while its clipboard
            // notice is still in flight. The remainder waits off the main thread.
            let settle = remaining_image_settle(image_paste, written_at.elapsed());
            if !settle.is_zero() {
                return Some(Ok(PasteAttempt::Wait(settle)));
            }
            Some(match platform::paste_keys_down(target, version) {
                Ok(()) => Ok(PasteAttempt::Posted(platform::activation_epoch())),
                Err(code) => Err(OperationResult::failed(
                    code,
                    Some(version),
                    platform::clipboard_version(),
                )),
            })
        })
        .await?;
        match attempt {
            None => tokio::time::sleep(Duration::from_millis(10)).await,
            Some(Err(result)) => return Ok(result),
            Some(Ok(PasteAttempt::Wait(delay))) => tokio::time::sleep(delay).await,
            Some(Ok(PasteAttempt::Posted(epoch))) => {
                activation = Some(epoch);
                break;
            }
        }
    }
    let Some(activation) = activation else {
        return on_main(app, move |_| {
            OperationResult::failed(
                "focus_timeout",
                Some(version),
                platform::clipboard_version(),
            )
        })
        .await;
    };
    // The gap stays off the main thread. Keyup runs even if focus or the
    // clipboard changed while it was waiting.
    tokio::time::sleep(PASTE_KEY_GAP).await;
    let (released, focused, current) = on_main(app, move |_| {
        (
            platform::paste_keys_up(),
            platform::target_focused(target),
            platform::clipboard_version(),
        )
    })
    .await?;
    let result = if let Err(code) = released {
        OperationResult::failed(code, Some(version), current)
    } else {
        match paste_release_result(focused, current == version) {
            Ok(()) => OperationResult {
                status: "dispatched",
                copy_status: "current",
                code: None,
            },
            Err(code) => OperationResult::failed(code, Some(version), current),
        }
    };
    if let Some(session) = return_session.filter(|_| result.status == "dispatched") {
        let handoff = PasteFocusReturn {
            session,
            operation,
            activation,
        };
        // Let the target app consume Cmd+V before reclaiming pinned panel focus.
        tokio::time::sleep(PASTE_FOCUS_RETURN_DELAY).await;
        on_main(app, move |app| {
            let state = app.state::<AppState>();
            let owns_focus = handoff.still_owned(
                &nami::lock_or_recover(&state.windows),
                state.operation.load(Ordering::SeqCst),
                platform::activation_epoch(),
            );
            if owns_focus
                && platform::target_focused(target)
                && platform::clipboard_version() == version
            {
                let result = match session {
                    PinnedPasteSession::Clipboard(_) => windows::focus_records(&app),
                    PinnedPasteSession::StandaloneTranslation(_) => {
                        windows::focus_translation(&app)
                    }
                };
                let _ = result.inspect_err(|error| eprintln!("Nami paste focus return: {error}"));
            }
        })
        .await?;
    }
    Ok(result)
}

pub(super) async fn promote_pasted_record(app: &AppHandle, id: String) -> Result<(), String> {
    crate::clipboard_runtime::database(app, move |database| database.clipboard_promote(&id))
        .await?;
    crate::clipboard_runtime::changed_without_tray_sync(app)
}

async fn reveal_failure(
    app: &AppHandle,
    operation: u64,
    result: &OperationResult,
    reveal_window: bool,
) -> Result<(), String> {
    if result.status != "failed" || result.code == Some("cancelled") {
        return Ok(());
    }
    let failure = serde_json::json!({ "status": result.status, "copyStatus": result.copy_status, "code": result.code });
    on_main(app, move |app| {
        if app.state::<AppState>().operation.load(Ordering::SeqCst) == operation {
            if reveal_window {
                // Restore the list without recapturing the target or cancelling this operation.
                windows::reveal_clipboard_failure(&app)?;
            }
            if let Some(view) = app
                .get_webview("clipboard")
                .or_else(|| app.get_webview("clipboard-detail"))
            {
                view.emit("clipboard_use_failed", &failure)
                    .map_err(|_| "event_emit")?;
            }
        }
        Ok::<_, String>(())
    })
    .await?
}
