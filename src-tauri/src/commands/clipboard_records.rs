#[allow(unused_imports)]
use super::*;
pub(super) async fn clipboard_text_copy_inner(
    app: &AppHandle,
    text: String,
    source_record_id: Option<String>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let copied = text.clone();
    on_main(app, move |app| {
        let live_title = crate::tray_menu::format_recent_copy_title(&copied);
        let version = platform::write_clipboard(&platform::ClipboardPayload::Text(copied))
            .map_err(|(code, _)| code.to_owned())?;
        app.state::<AppState>()
            .clipboard_version
            .store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(&app, live_title.as_deref());
        Ok::<_, String>(())
    })
    .await??;
    if crate::clipboard_runtime::should_persist_internal_text_copy(&state, &text) {
        match crate::clipboard_runtime::database(app, move |database| {
            let inherited_source = source_record_id
                .as_deref()
                .and_then(|id| database.clipboard_record(id).ok())
                .and_then(|record| record.source_app);
            database
                .clipboard_insert_text_copy_with_source(text, inherited_source)
                .map(|_| ())
        })
        .await
        {
            Ok(()) => {
                crate::clipboard_preferences::enforce_history_live_capture_locked(app).await;
                let _ = crate::clipboard_runtime::changed_without_tray_sync(app);
            }
            Err(error) => eprintln!("Nami clipboard history after detail copy: {error}"),
        }
    }
    Ok(())
}

pub(super) async fn clipboard_payload_paste_inner(
    window: &Webview,
    app: &AppHandle,
    payload: platform::ClipboardPayload,
    source_record_id: Option<String>,
    caller_kind: nami::model::WindowKind,
    success_feedback_kind: &'static str,
) -> Result<OperationResult, String> {
    let operation = on_main(app, |app| {
        let state = app.state::<AppState>();
        let operation = state.operation.fetch_add(1, Ordering::SeqCst) + 1;
        state.image_text_operation.fetch_add(1, Ordering::SeqCst);
        operation
    })
    .await?;
    let state = app.state::<AppState>();
    let write = state.clipboard_writes.lock().await;
    let feedback_window = window.clone();
    let window_for_main = window.clone();
    let initial = on_main(app, move |app| {
        let state = app.state::<AppState>();
        if state.operation.load(Ordering::SeqCst) != operation {
            return Err(OperationResult::failed(
                "cancelled",
                None,
                platform::clipboard_version(),
            ));
        }
        // Fail silently without modifying the clipboard, hiding the window, or promoting
        // the source record whenever auto-paste cannot be delivered to a live target.
        let Some(target) = *nami::lock_or_recover(&state.target) else {
            return Err(OperationResult::failed(
                "target_unavailable",
                None,
                platform::clipboard_version(),
            ));
        };
        if let Err(code) = platform::can_deliver_to_target(target) {
            return Err(OperationResult::failed(
                code,
                None,
                platform::clipboard_version(),
            ));
        }
        if !platform::target_alive(target) {
            return Err(OperationResult::failed(
                "target_unavailable",
                None,
                platform::clipboard_version(),
            ));
        }
        let version = match platform::write_clipboard(&payload) {
            Ok(version) => version,
            Err((code, version)) => {
                return Err(OperationResult::failed(
                    code,
                    version,
                    platform::clipboard_version(),
                ));
            }
        };
        state.clipboard_version.store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(
            &app,
            crate::tray_menu::format_recent_copy_title_for_payload(&payload).as_deref(),
        );
        let written_at = std::time::Instant::now();
        let return_session = if window_focused_for_paste(&window_for_main.window()) {
            pinned_paste_session_for(&nami::lock_or_recover(&state.windows), caller_kind)
        } else {
            None
        };
        let pinned = {
            let windows = nami::lock_or_recover(&state.windows);
            match caller_kind {
                nami::model::WindowKind::Translation => windows.translation_pinned,
                nami::model::WindowKind::Clipboard => windows.clipboard_pinned,
            }
        };
        if !pinned {
            match caller_kind {
                nami::model::WindowKind::Translation => {
                    let _ = windows::hide_after_translation_use(&app);
                }
                nami::model::WindowKind::Clipboard => {
                    let _ = windows::hide_after_clipboard_use(&app);
                }
            }
        }
        if !platform::activate(target) {
            return Err(OperationResult::failed(
                "target_unavailable",
                Some(version),
                platform::clipboard_version(),
            ));
        }
        Ok((target, version, written_at, return_session))
    })
    .await?;
    let promote_record_id = source_record_id
        .filter(|_| nami::lock_or_recover(&state.clipboard_options).promote_on_paste);
    let (target, version, written_at, return_session) = match initial {
        Ok(values) => {
            if let Some(record_id) = promote_record_id {
                let _ = promote_pasted_record(app, record_id).await;
            }
            values
        }
        Err(result) => {
            if result.copy_status == "current" {
                if let Some(record_id) = promote_record_id {
                    let _ = promote_pasted_record(app, record_id).await;
                }
            }
            drop(write);
            if caller_kind == nami::model::WindowKind::Clipboard {
                emit_paste_feedback_with_success(
                    app,
                    &state,
                    &feedback_window,
                    &result,
                    success_feedback_kind,
                );
            }
            return Ok(result);
        }
    };
    drop(write);
    let result = deliver_pasted_keys(
        app,
        target,
        version,
        written_at,
        false,
        operation,
        return_session,
    )
    .await?;
    if caller_kind == nami::model::WindowKind::Clipboard {
        emit_paste_feedback_with_success(
            app,
            &state,
            &feedback_window,
            &result,
            success_feedback_kind,
        );
    }
    Ok(result)
}

#[tauri::command]
pub async fn clipboard_text_copy(
    window: Webview,
    app: AppHandle,
    text: String,
    source_record_id: Option<String>,
) -> Result<(), String> {
    authorize(&window, crate::FLOATING_WEBVIEWS)?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    if text.is_empty() || text.contains('\0') || text.len() > nami::clipboard::MAX_TEXT_BYTES {
        return Err("invalid_argument".into());
    }
    if source_record_id
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.len() > 160)
    {
        return Err("invalid_argument".into());
    }
    clipboard_text_copy_inner(&app, text, source_record_id).await
}

#[tauri::command]
pub async fn clipboard_text_paste(
    window: Webview,
    app: AppHandle,
    text: String,
    source_record_id: Option<String>,
) -> Result<OperationResult, String> {
    authorize(&window, crate::FLOATING_WEBVIEWS)?;
    let caller_kind = if window.label() == "translation" {
        nami::model::WindowKind::Translation
    } else {
        nami::model::WindowKind::Clipboard
    };
    let caps = platform::capabilities();
    if !caps.auto_paste || !caps.clipboard_write {
        return Err("platform_unavailable".into());
    }
    if text.is_empty() || text.contains('\0') || text.len() > nami::clipboard::MAX_TEXT_BYTES {
        return Err("invalid_argument".into());
    }
    if source_record_id
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.len() > 160)
    {
        return Err("invalid_argument".into());
    }
    clipboard_payload_paste_inner(
        &window,
        &app,
        platform::ClipboardPayload::Text(text),
        source_record_id,
        caller_kind,
        "pasted",
    )
    .await
}

async fn decode_validated_png_base64(image_base64: String) -> Result<Vec<u8>, String> {
    if image_base64.is_empty() {
        return Err("invalid_argument".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let bytes =
            crate::media::decode_base64_bounded(&image_base64, nami::clipboard::MAX_IMAGE_BYTES)
                .ok_or("invalid_argument")?;
        if bytes.is_empty() {
            return Err("invalid_argument".to_owned());
        }
        platform::clipboard_image_preview(&bytes, ENLARGED_IMAGE_MAX_PIXELS).map_err(str::to_owned)
    })
    .await
    .map_err(|_| "image_decode_failed".to_owned())?
}

#[tauri::command]
pub async fn clipboard_data_image_copy(
    window: Webview,
    app: AppHandle,
    image_base64: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let png_bytes = match decode_validated_png_base64(image_base64).await {
        Ok(bytes) => bytes,
        Err(_) => {
            emit_clipboard_feedback(&app, &window, "copyFailed");
            return Ok(OperationResult::failed(
                "invalid_argument",
                None,
                platform::clipboard_version(),
            ));
        }
    };
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let payload_bytes = png_bytes.clone();
    let written = on_main(&app, move |app| {
        let version = platform::write_clipboard(&platform::ClipboardPayload::Image {
            bytes: payload_bytes,
            extension: "png".into(),
        })
        .map_err(|(code, _)| code.to_owned())?;
        app.state::<AppState>()
            .clipboard_version
            .store(version, Ordering::SeqCst);
        crate::tray_menu::apply_live_recent_copy_title_on_main(&app, None);
        Ok::<_, String>(())
    })
    .await?;
    if written.is_err() {
        emit_clipboard_feedback(&app, &window, "copyFailed");
        return Ok(OperationResult::failed(
            "copy_failed",
            None,
            platform::clipboard_version(),
        ));
    }
    if let Err(error) =
        crate::clipboard_runtime::persist_screenshot_image_copy(&app, png_bytes, None).await
    {
        eprintln!("Nami clipboard history after preview image copy: {error}");
    }
    emit_clipboard_feedback(&app, &window, "copiedPreviewImage");
    Ok(OperationResult {
        status: "dispatched",
        copy_status: "current",
        code: None,
    })
}

#[tauri::command]
pub async fn clipboard_data_image_paste(
    window: Webview,
    app: AppHandle,
    image_base64: String,
    source_record_id: Option<String>,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let caps = platform::capabilities();
    if !caps.auto_paste || !caps.clipboard_write {
        return Err("platform_unavailable".into());
    }
    if source_record_id
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.len() > 160)
    {
        return Err("invalid_argument".into());
    }
    let png_bytes = match decode_validated_png_base64(image_base64).await {
        Ok(bytes) => bytes,
        Err(_) => {
            emit_clipboard_feedback(&app, &window, "pasteFailed");
            return Ok(OperationResult::failed(
                "invalid_argument",
                None,
                platform::clipboard_version(),
            ));
        }
    };
    let payload = platform::prepare_image_paste(platform::ClipboardPayload::Image {
        bytes: png_bytes,
        extension: "png".into(),
    });
    clipboard_payload_paste_inner(
        &window,
        &app,
        payload,
        source_record_id,
        nami::model::WindowKind::Clipboard,
        "pastedPreviewImage",
    )
    .await
}

#[tauri::command]
pub async fn clipboard_open_url(
    window: Webview,
    app: AppHandle,
    url: String,
) -> Result<(), String> {
    use nami::clipboard::open_target;
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_open_target {
        return Err("platform_unavailable".into());
    }
    let execution = match open_target::resolve_url_execution(&url) {
        Ok(execution) => execution,
        Err(error) => {
            emit_clipboard_feedback(&app, &window, "actionFailed");
            return Err(error);
        }
    };
    let result = on_main(&app, move |_| platform::open_clipboard_target(execution)).await?;
    match result {
        Ok(()) => {
            emit_clipboard_feedback(&app, &window, "opened");
            Ok(())
        }
        Err(error) => {
            emit_clipboard_feedback(&app, &window, "actionFailed");
            Err(error)
        }
    }
}

#[tauri::command]
pub async fn clipboard_open_target(
    window: Webview,
    app: AppHandle,
    record_id: String,
    file_index: Option<usize>,
    execute: bool,
) -> Result<Option<&'static str>, String> {
    use nami::clipboard::open_target::{self, OpenExecution};
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_open_target {
        return Err("platform_unavailable".into());
    }
    let missing_record_id = record_id.clone();
    let (record, image_paths) = crate::clipboard_runtime::database_read(&app, move |database| {
        let record = database.clipboard_record(&record_id)?;
        let image_paths = if record.kind == "image" {
            database
                .clipboard_file_representation_for_record(&record)?
                .map(|value| value.paths)
        } else {
            None
        };
        Ok((record, image_paths))
    })
    .await?;
    let (execution, skipped_missing) = match tauri::async_runtime::spawn_blocking(
        move || -> Result<(Option<OpenExecution>, bool), String> {
            let target = match (&record.kind[..], image_paths.as_deref()) {
                ("image", Some(paths)) => open_target::resolve_paths(paths, file_index)?,
                _ => open_target::resolve(&record.kind, &record.text, file_index)?,
            };
            let Some(target) = target else {
                return Ok((None, false));
            };
            let total_files = match &target {
                open_target::OpenTarget::Files(paths) => paths.len(),
                _ => 0,
            };
            let execution = open_target::resolve_execution(target, &record.kind, execute)?;
            let skipped = execute
                && total_files > 1
                && matches!(
                    &execution,
                    Some(OpenExecution::RevealFiles(existing)) if existing.len() < total_files
                );
            Ok((execution, skipped))
        },
    )
    .await
    .map_err(|_| "storage_worker")?
    {
        Ok(resolved) => resolved,
        Err(error) => {
            if execute {
                if error == "clipboard_file_missing" {
                    emit_clipboard_file_status_changed(&app, Some(&window), &missing_record_id);
                    emit_clipboard_feedback(&app, &window, "copyFileMissing");
                } else if error == "clipboard_file_denied" {
                    emit_clipboard_file_status_changed(&app, Some(&window), &missing_record_id);
                    emit_clipboard_feedback(&app, &window, "copyFileDenied");
                } else {
                    emit_clipboard_feedback(&app, &window, "actionFailed");
                }
            }
            return Err(error);
        }
    };
    let Some(execution) = execution else {
        return Ok(None);
    };
    let kind = execution.ui_kind();
    if execute {
        if skipped_missing {
            emit_clipboard_file_status_changed(&app, None, &missing_record_id);
        }
        let open_result = if matches!(
            execution,
            OpenExecution::OpenFile(_) | OpenExecution::RevealFiles(_)
        ) {
            // Opening or revealing via NSWorkspace can trigger AppKit event loops, which
            // must not run inside a tao window event handler callback. The platform queues
            // it to the main queue; the command returns before the target app/Finder answers.
            platform::open_clipboard_target(execution)
        } else {
            on_main(&app, |_| platform::open_clipboard_target(execution)).await?
        };
        match open_result {
            Ok(()) => emit_clipboard_feedback(&app, &window, "opened"),
            Err(error) => {
                emit_clipboard_feedback(&app, &window, "actionFailed");
                return Err(error);
            }
        }
    }
    Ok(Some(kind))
}

#[tauri::command]
pub async fn clipboard_record_has_text(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<bool, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    crate::clipboard_text::has_text(&app, record_id).await
}

#[tauri::command]
pub async fn clipboard_record_process(
    window: Webview,
    app: AppHandle,
    record_id: String,
    action: String,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    app.state::<AppState>()
        .operation
        .fetch_add(1, Ordering::SeqCst);
    if action == "translate" {
        app.state::<AppState>()
            .enlarged_preview_operation
            .fetch_add(1, Ordering::SeqCst);
        if platform::enlarged_qr_visible() {
            let _ = app.run_on_main_thread(platform::hide_enlarged_qr);
        }
    }
    crate::clipboard_text::process(&app, record_id, action).await
}

#[tauri::command]
pub fn clipboard_translation_take(
    window: Webview,
    app: AppHandle,
) -> Result<Option<crate::ClipboardTranslationContext>, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let context = nami::lock_or_recover(&state.clipboard_translation).take();
    Ok(context)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardRecordUpdateResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_pinned: Option<bool>,
}

#[derive(Default)]
struct ClipboardRecordUpdateOutcome {
    invalidated_id: Option<String>,
    deleted_kind: Option<String>,
    deleted_unreferenced_image_path: Option<String>,
    deleted_file_paths: Vec<std::path::PathBuf>,
    removed_link_text: Option<String>,
    unreferenced_blobs: Vec<String>,
    is_pinned: Option<bool>,
    feedback: Option<&'static str>,
}

async fn clipboard_record_update_inner(
    app: &AppHandle,
    record_id: String,
    action: String,
    title: Option<String>,
    text: Option<String>,
    bookmark_id: Option<String>,
    bookmark_ids: Option<Vec<String>>,
) -> Result<(ClipboardRecordUpdateResult, Option<&'static str>), String> {
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let root = crate::clipboard_runtime::image_root(app)?;
    let deleting = action == "delete";
    let outcome = crate::clipboard_runtime::database(app, move |database| {
        if action == "edit" {
            if bookmark_id.is_some() || bookmark_ids.is_some() {
                return Err("invalid_argument".into());
            }
            let edit = database.clipboard_edit_with_outcome(
                &record_id,
                title.as_deref().ok_or("invalid_argument")?,
                text.as_deref(),
            )?;
            return Ok(ClipboardRecordUpdateOutcome {
                invalidated_id: edit.text_changed.then_some(record_id),
                removed_link_text: edit.removed_link_text,
                unreferenced_blobs: edit.unreferenced_blobs,
                feedback: Some("saved"),
                ..Default::default()
            });
        }
        if action == "bookmark" {
            if title.is_some()
                || text.is_some()
                || (bookmark_id.is_some() && bookmark_ids.is_some())
            {
                return Err("invalid_argument".into());
            }
            let bookmarked = if let Some(ref ids) = bookmark_ids {
                database.clipboard_set_bookmarks(&record_id, ids)?;
                !ids.is_empty()
            } else {
                database.clipboard_set_bookmark(&record_id, bookmark_id.as_deref())?;
                bookmark_id.is_some()
            };
            return Ok(ClipboardRecordUpdateOutcome {
                feedback: Some(if bookmarked {
                    "bookmarked"
                } else {
                    "unbookmarked"
                }),
                ..Default::default()
            });
        }
        if title.is_some() || text.is_some() || bookmark_id.is_some() || bookmark_ids.is_some() {
            return Err("invalid_argument".into());
        }
        // Read lightweight metadata first so pin/favorite/delete never hydrate multi-MiB external blobs.
        let existing_meta = matches!(action.as_str(), "delete" | "pin" | "favorite")
            .then(|| database.clipboard_record_meta(&record_id).ok())
            .flatten();
        let (
            deleted_kind,
            deleted_image_path,
            deleted_file_paths,
            removed_link_text,
            is_pinned,
            feedback,
        ) = match action.as_str() {
            "delete" => {
                let kind = existing_meta.as_ref().map(|r| r.kind.clone());
                let image_path = existing_meta
                    .as_ref()
                    .filter(|r| r.kind == "image")
                    .and_then(|r| r.image_path.clone());
                let file_paths = if kind.as_deref() == Some("files") {
                    database
                        .clipboard_file_representation(&record_id)
                        .ok()
                        .flatten()
                        .map(|rep| rep.paths)
                        .or_else(|| {
                            database
                                .clipboard_record(&record_id)
                                .ok()
                                .and_then(|r| nami::clipboard::parse_file_paths(&r.text).ok())
                        })
                        .unwrap_or_default()
                        .into_iter()
                        .map(std::path::PathBuf::from)
                        .collect()
                } else {
                    Vec::new()
                };
                let text = existing_meta
                    .as_ref()
                    .filter(|r| r.kind == "text" && r.text_subtype.as_deref() == Some("link"))
                    .and_then(|_| database.clipboard_record(&record_id).ok())
                    .map(|r| r.text);
                (kind, image_path, file_paths, text, None, Some("deleted"))
            }
            "pin" => {
                let next = existing_meta.map(|r| !r.is_pinned);
                let kind = next.map(|pinned| if pinned { "pinned" } else { "unpinned" });
                (None, None, Vec::new(), None, next, kind)
            }
            "favorite" => {
                let kind = existing_meta.map(|r| {
                    if !r.is_favorite {
                        "bookmarked"
                    } else {
                        "unbookmarked"
                    }
                });
                (None, None, Vec::new(), None, None, kind)
            }
            _ => (None, None, Vec::new(), None, None, None),
        };
        let candidate_blobs = if action == "delete" {
            database.clipboard_record_blobs(&record_id)?
        } else {
            Vec::new()
        };
        database.clipboard_update(&record_id, &action)?;
        let deleted_unreferenced_image_path = deleted_image_path
            .filter(|rel| !database.clipboard_image_referenced(rel).unwrap_or(true));
        let unreferenced_blobs = if candidate_blobs.is_empty() {
            Vec::new()
        } else {
            database.filter_unreferenced_blobs(candidate_blobs)?
        };
        Ok(ClipboardRecordUpdateOutcome {
            invalidated_id: (action == "delete").then_some(record_id),
            deleted_kind,
            deleted_unreferenced_image_path,
            deleted_file_paths,
            removed_link_text,
            unreferenced_blobs,
            is_pinned,
            feedback,
        })
    })
    .await?;
    if let Some(old_text) = outcome.removed_link_text {
        crate::link_preview::purge_deleted_link_caches(app, vec![old_text], false).await;
    }
    if let Some(ref invalidated_id) = outcome.invalidated_id {
        crate::media::invalidate_preview_source(invalidated_id);
        let (active_changed, exited_translate) = {
            let mut regions = nami::lock_or_recover(&state.windows);
            regions.forget_clipboard_detail_mode(invalidated_id)
        };
        if exited_translate {
            state.clipboard_side_translation.clear();
            nami::lock_or_recover(&state.clipboard_translation).take();
        } else {
            let mut pending = nami::lock_or_recover(&state.clipboard_translation);
            if pending
                .as_ref()
                .is_some_and(|context| context.record_id == *invalidated_id)
            {
                pending.take();
            }
        }
        if active_changed {
            let _ = on_main(app, |app| windows::emit_state(&app)).await;
        }
    }
    match (deleting, outcome.invalidated_id.as_deref()) {
        (true, Some(deleted_id)) => {
            crate::clipboard_runtime::changed_record_deleted(app, deleted_id)?;
        }
        _ => crate::clipboard_runtime::changed_immediate(app)?,
    }
    if !outcome.unreferenced_blobs.is_empty() {
        crate::clipboard_preferences::unlink_blobs_locked(app, outcome.unreferenced_blobs).await;
    }
    if deleting {
        match outcome.deleted_kind.as_deref() {
            Some("text") => {
                // Deleting a text record cannot affect image verification, OCR/QR, or file thumbnails.
            }
            Some("image") => {
                if let Some(rel) = outcome.deleted_unreferenced_image_path.as_deref() {
                    state.verified_image_cache.remove(&root, rel);
                    if let Some(filename) = rel.rsplit('/').next() {
                        if let Some(fingerprint) = filename.split('.').next() {
                            crate::clipboard_text::remove_image_text_cache_key(fingerprint);
                        }
                    }
                }
                if crate::clipboard_preferences::retry_image_deletions_locked(app, root).await? {
                    return Err("clipboard_cleanup_failed".into());
                }
            }
            Some("files") => {
                state
                    .verified_image_cache
                    .remove_local_probes_for_paths(&outcome.deleted_file_paths);
                crate::media::remove_file_thumbs_for_paths(app, outcome.deleted_file_paths);
            }
            _ => {}
        }
    }
    Ok((
        ClipboardRecordUpdateResult {
            is_pinned: outcome.is_pinned,
        },
        outcome.feedback,
    ))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn clipboard_record_update(
    window: Webview,
    app: AppHandle,
    record_id: String,
    action: String,
    title: Option<String>,
    text: Option<String>,
    bookmark_id: Option<String>,
    bookmark_ids: Option<Vec<String>>,
) -> Result<ClipboardRecordUpdateResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let emit_error = action != "edit";
    match clipboard_record_update_inner(
        &app,
        record_id,
        action,
        title,
        text,
        bookmark_id,
        bookmark_ids,
    )
    .await
    {
        Ok((result, feedback)) => {
            if let Some(kind) = feedback {
                emit_clipboard_feedback(&app, &window, kind);
            }
            Ok(result)
        }
        Err(error) => {
            if emit_error {
                emit_clipboard_feedback(&app, &window, "actionFailed");
            }
            Err(error)
        }
    }
}

#[tauri::command]
pub async fn clipboard_record_reorder(
    window: Webview,
    app: AppHandle,
    scope: String,
    record_id: String,
    before_id: Option<String>,
    after_id: Option<String>,
    bookmark_id: Option<String>,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let parsed_scope = nami::clipboard::ClipboardReorderScope::parse(&scope)?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    crate::clipboard_runtime::database(&app, move |database| {
        database.clipboard_reorder_in_bookmark(
            parsed_scope,
            &record_id,
            before_id.as_deref(),
            after_id.as_deref(),
            bookmark_id.as_deref(),
        )
    })
    .await?;
    crate::clipboard_runtime::changed_immediate(&app)?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkGroupDeleteResult {
    pub removed: usize,
}

#[tauri::command]
pub async fn bookmark_group_create(
    window: Webview,
    app: AppHandle,
    name: String,
    color: String,
) -> Result<nami::clipboard::BookmarkGroup, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let (group, groups) = crate::clipboard_runtime::database(&app, move |database| {
        let group = database.bookmark_group_create(&name, &color)?;
        let groups = database.bookmark_groups()?;
        Ok((group, groups))
    })
    .await?;
    crate::clipboard_runtime::sync_bookmark_groups(&app, groups)?;
    Ok(group)
}

#[tauri::command]
pub async fn bookmark_group_update(
    window: Webview,
    app: AppHandle,
    id: String,
    name: String,
    color: String,
) -> Result<nami::clipboard::BookmarkGroup, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let (group, groups) = crate::clipboard_runtime::database(&app, move |database| {
        let group = database.bookmark_group_update(&id, &name, &color)?;
        let groups = database.bookmark_groups()?;
        Ok((group, groups))
    })
    .await?;
    crate::clipboard_runtime::sync_bookmark_groups(&app, groups)?;
    Ok(group)
}

#[tauri::command]
pub async fn bookmark_group_record_count(
    window: Webview,
    app: AppHandle,
    id: String,
) -> Result<usize, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    crate::clipboard_runtime::database_read(&app, move |database| {
        database.bookmark_group_record_count(&id)
    })
    .await
}

#[tauri::command]
pub async fn bookmark_group_delete(
    window: Webview,
    app: AppHandle,
    id: String,
    delete_records: bool,
) -> Result<BookmarkGroupDeleteResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let root = crate::clipboard_runtime::image_root(&app)?;
    let active_detail_id = nami::lock_or_recover(&state.windows)
        .clipboard_detail_id
        .clone();
    let (removed, had_files, active_detail_deleted, removed_link_texts, unreferenced_blobs, groups) =
        crate::clipboard_runtime::database(&app, move |database| {
            let candidate_blobs = if delete_records {
                database.bookmark_group_blobs(&id)?
            } else {
                Vec::new()
            };
            let (removed, had_files, active_detail_deleted, removed_link_texts) =
                database.bookmark_group_delete(&id, delete_records, active_detail_id.as_deref())?;
            let unreferenced_blobs = if candidate_blobs.is_empty() {
                Vec::new()
            } else {
                database.filter_unreferenced_blobs(candidate_blobs)?
            };
            let groups = database.bookmark_groups()?;
            Ok((
                removed,
                had_files,
                active_detail_deleted,
                removed_link_texts,
                unreferenced_blobs,
                groups,
            ))
        })
        .await?;
    if !removed_link_texts.is_empty() {
        crate::link_preview::purge_deleted_link_caches(&app, removed_link_texts, false).await;
    }
    if active_detail_deleted {
        let detail_id = {
            nami::lock_or_recover(&state.windows)
                .clipboard_detail_id
                .clone()
        };
        if let Some(detail_id) = detail_id {
            let (active_changed, exited_translate) = {
                let mut regions = nami::lock_or_recover(&state.windows);
                regions.forget_clipboard_detail_mode(&detail_id)
            };
            if exited_translate {
                state.clipboard_side_translation.clear();
                nami::lock_or_recover(&state.clipboard_translation).take();
            } else {
                let mut pending = nami::lock_or_recover(&state.clipboard_translation);
                if pending
                    .as_ref()
                    .is_some_and(|context| context.record_id == detail_id)
                {
                    pending.take();
                }
            }
            if active_changed {
                let _ = on_main(&app, |app| windows::emit_state(&app)).await;
            }
        }
    }
    crate::clipboard_runtime::sync_bookmark_groups(&app, groups)?;
    crate::clipboard_runtime::changed_immediate(&app)?;
    if delete_records && removed > 0 {
        crate::clipboard_preferences::unlink_blobs_locked(&app, unreferenced_blobs).await;
        state.verified_image_cache.clear();
        crate::media::clear_runtime_media_caches();
        crate::clipboard_text::clear_image_text_cache();
        if had_files {
            crate::media::remove_file_thumbs(&app);
        }
        if crate::clipboard_preferences::retry_image_deletions_locked(&app, root).await? {
            return Err("clipboard_cleanup_failed".into());
        }
    }
    Ok(BookmarkGroupDeleteResult { removed })
}

#[tauri::command]
pub async fn clipboard_link_favicons_prefetch(
    window: Webview,
    app: AppHandle,
    hosts: Vec<String>,
) -> Result<crate::link_preview::FaviconPrefetchResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::link_preview::prefetch_favicons(&app, hosts)
    })
    .await
    .map_err(|_| "storage_worker".to_owned())
}

#[tauri::command]
pub async fn clipboard_link_preview_get(
    window: Webview,
    app: AppHandle,
    record_id: String,
    request_id: Option<u64>,
) -> Result<crate::link_preview::LinkPreviewResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    if !nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_link_preview_enabled()
    {
        return Ok(crate::link_preview::LinkPreviewResult::default());
    }
    let request = app
        .state::<AppState>()
        .link_preview
        .begin_request(request_id);
    let id = record_id.clone();
    let Some(text) = crate::clipboard_runtime::database_read(&app, move |database| {
        database.clipboard_preview_link(&id)
    })
    .await?
    else {
        return Ok(crate::link_preview::LinkPreviewResult::default());
    };
    Ok(crate::link_preview::load_detail_preview(&app, record_id, text, request).await)
}

#[tauri::command]
pub fn clipboard_link_preview_cancel(
    window: Webview,
    app: AppHandle,
    request_id: Option<u64>,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    app.state::<AppState>()
        .link_preview
        .cancel_request(request_id);
    Ok(())
}

pub(super) const RECORDING_TYPES_TARGETS: [&str; 4] =
    ["translation", "clipboard", "clipboard-detail", "settings"];

#[tauri::command]
pub async fn clipboard_recording_type_set(
    window: Webview,
    app: AppHandle,
    kind: nami::clipboard::RecordingKind,
    enabled: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut types = *nami::lock_or_recover(&state.clipboard_recording_types);
    let was_recording_any_type = types.any();
    types.set(kind, enabled);
    let value = serde_json::to_string(&types).map_err(|_| "storage_record")?;
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("clipboard_recording_types", &value)
    })
    .await?;
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if !was_recording_any_type && types.any() {
            state
                .clipboard_version
                .store(platform::clipboard_version(), Ordering::SeqCst);
        }
        *nami::lock_or_recover(&state.clipboard_recording_types) = types;
    })
    .await?;
    for label in RECORDING_TYPES_TARGETS {
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit("clipboard_recording_types_changed", types);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn clipboard_shortcut_set(
    window: Webview,
    app: AppHandle,
    binding: Option<crate::shortcuts::KeyBinding>,
    enabled: Option<bool>,
    restore: Option<bool>,
) -> Result<(), String> {
    use crate::shortcuts::{clipboard_binding, validate_clipboard_binding};
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    authorize(&window, &["settings"])?;
    if !platform::capabilities().global_shortcuts {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let mut shortcut = nami::lock_or_recover(&state.clipboard_shortcut).clone();
    let defaults = if restore.unwrap_or(false) {
        Some(
            nami::lock_or_recover(&state.clipboard_options)
                .record_shortcuts
                .restore_clipboard()?,
        )
    } else {
        None
    };
    if enabled.is_some() || (defaults.is_some() && binding.is_some()) {
        return Err("invalid_argument".into());
    }
    let value = {
        let preferences = nami::lock_or_recover(&state.translation_preferences);
        let options = nami::lock_or_recover(&state.clipboard_options);
        shortcut.binding = defaults
            .as_ref()
            .map(|_| clipboard_binding())
            .or(binding)
            .map(|binding| {
                let binding = validate_clipboard_binding(binding, &preferences.shortcuts)?;
                crate::shortcuts::validate_quick_paste_reservation(&binding)?;
                Ok::<_, String>(binding)
            })
            .transpose()?;
        let records = defaults.as_ref().unwrap_or(&options.record_shortcuts);
        if shortcut
            .binding
            .as_ref()
            .is_some_and(|binding| records.conflicts(binding, None))
            || defaults.is_some() && preferences.shortcuts.conflicts_with_records(records)
        {
            return Err("shortcut_clipboard_panel".into());
        }
        shortcut.enabled = true;
        serde_json::to_string(&shortcut.binding).map_err(|_| "storage_record")?
    };
    let next = shortcut
        .binding
        .as_ref()
        .map(crate::binding_shortcut)
        .transpose()?;
    let defaults_json = defaults
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| "storage_record")?;
    let staged = stage_global_shortcuts(&app, next).await?;
    let saved = crate::clipboard_runtime::database(&app, move |database| {
        if let Some(records) = defaults_json {
            database.reset_clipboard_shortcuts(&value, &records)
        } else {
            database.preference_set("clipboard_shortcut", &value)?;
            database.preference_set("clipboard_shortcut_enabled", "true")
        }
    })
    .await;
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if let Err(error) = saved {
            for shortcut in staged {
                let _ = app.global_shortcut().unregister(shortcut);
            }
            return Err(error);
        }
        nami::lock_or_recover(&state.registered_shortcuts).extend(staged);
        *nami::lock_or_recover(&state.clipboard_shortcut) = shortcut;
        if let Some(defaults) = defaults {
            nami::lock_or_recover(&state.clipboard_options).record_shortcuts = defaults;
            crate::clipboard_preferences::publish_controls(&app, &state);
        }
        crate::sync_global_shortcuts(&app);
        Ok(())
    })
    .await??;
    emit_clipboard_binding_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn clipboard_files(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<nami::clipboard::FilesPreviewSummary, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let record_id_for_backfill = record_id.clone();
    let (record, directory_paths) =
        crate::clipboard_runtime::database_read(&app, move |database| {
            let record = database.clipboard_record(&record_id)?;
            let directory_paths = if record.kind == "files" {
                database.clipboard_directory_paths(&record_id)?
            } else {
                Vec::new()
            };
            Ok((record, directory_paths))
        })
        .await?;
    if record.kind != "files" {
        return Err("invalid_argument".into());
    }
    let image_file_preview = nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_image_file_preview_enabled();
    let (summary, updated_dirs) = {
        let _fs_permit = detail_fs_semaphore()
            .acquire()
            .await
            .map_err(|_| "storage_worker".to_owned())?;
        tauri::async_runtime::spawn_blocking(move || {
            let (mut summary, targets, single_meta) =
                nami::clipboard::file_preview_summary_with_options_and_meta(
                    &record.text,
                    &directory_paths,
                    image_file_preview,
                )?;
            let updated_dirs =
                nami::clipboard::merge_observed_directory_paths(&directory_paths, &summary.entries);
            let mut rendered_any = false;
            summary.stack_icons = targets
                .into_iter()
                .map(|target| {
                    let (icon_data_url, rendered) = resolve_file_icon_url(
                        &target.path,
                        target.exists,
                        target.is_dir,
                        single_meta.as_ref(),
                        target.extension_only,
                    );
                    rendered_any |= rendered;
                    nami::clipboard::FilesPreviewIcon {
                        is_dir: target.is_dir,
                        exists: target.exists,
                        icon_data_url,
                    }
                })
                .collect();
            if rendered_any {
                platform::release_allocator_memory();
            }
            Ok::<_, String>((summary, updated_dirs))
        })
        .await
        .map_err(|_| "storage_worker")??
    };
    if let Some(updated_dirs) = updated_dirs {
        let _ = crate::clipboard_runtime::database(&app, move |database| {
            database.clipboard_set_directory_paths(&record_id_for_backfill, &updated_dirs)
        })
        .await;
    }
    Ok(summary)
}

#[tauri::command]
pub async fn clipboard_image(
    window: Webview,
    app: AppHandle,
    record_id: String,
    max_pixels: Option<u32>,
) -> Result<tauri::ipc::Response, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let max_pixels = max_pixels.unwrap_or(1024);
    let bytes = crate::media::load_image_preview(&app, record_id, max_pixels, None).await?;
    Ok(tauri::ipc::Response::new(bytes))
}
