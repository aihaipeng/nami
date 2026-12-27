#[allow(unused_imports)]
use super::*;
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn clipboard_query(
    window: Webview,
    app: AppHandle,
    query: String,
    favorites_only: bool,
    bookmark_id: Option<String>,
    kind: Option<String>,
    cursor: Option<nami::clipboard::ClipboardCursor>,
    direction: Option<nami::clipboard::ClipboardPageDirection>,
    ordinary_offset: Option<usize>,
) -> Result<nami::clipboard::ClipboardQueryResult<nami::clipboard::ClipboardKeysetPage>, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let search = nami::lock_or_recover(&app.state::<AppState>().clipboard_options).search;
    crate::clipboard_runtime::database_read(&app, move |database| {
        let source_hooks = nami::database::SourceAppMetaHooks {
            lookup: &crate::media::lookup_cached_source_app_meta,
            store: &crate::media::cache_rewritten_source_app_meta,
        };
        let page = database.clipboard_keyset_page_with_source_cache(
            &query,
            favorites_only,
            bookmark_id.as_deref(),
            kind.as_deref(),
            cursor.as_ref(),
            crate::database::PAGE_SIZE,
            search,
            direction.unwrap_or_default(),
            ordinary_offset,
            Some(&source_hooks),
        )?;
        Ok(nami::clipboard::ClipboardQueryResult {
            page,
            alternate: None,
        })
    })
    .await
}

static DETAIL_FS_SEMAPHORE: std::sync::OnceLock<tokio::sync::Semaphore> =
    std::sync::OnceLock::new();

pub(super) fn detail_fs_semaphore() -> &'static tokio::sync::Semaphore {
    DETAIL_FS_SEMAPHORE.get_or_init(|| tokio::sync::Semaphore::new(4))
}

static IMAGE_META_BACKFILL_SEMAPHORE: std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>> =
    std::sync::OnceLock::new();

fn image_meta_backfill_semaphore() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    IMAGE_META_BACKFILL_SEMAPHORE
        .get_or_init(|| std::sync::Arc::new(tokio::sync::Semaphore::new(2)))
}

pub(super) fn is_detail_record_request_stale(
    windows: &nami::model::WindowState,
    record_id: &str,
) -> bool {
    windows.clipboard_visible
        && windows.clipboard_detail_visible
        && !windows.records_editor_open
        && windows
            .clipboard_detail_id
            .as_deref()
            .is_some_and(|active| active != record_id)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardDetailResponse {
    #[serde(flatten)]
    pub detail: nami::clipboard::ClipboardDetail,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_preview: Option<crate::link_preview::CachedDetailLinkPreview>,
}

#[tauri::command]
pub async fn clipboard_record_detail(
    window: Webview,
    app: AppHandle,
    record_id: String,
    for_preview: Option<bool>,
) -> Result<ClipboardDetailResponse, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let should_check_stale = for_preview == Some(true)
        || (for_preview.is_none() && window.label() == "clipboard-detail");
    let check_stale = |app: &AppHandle, record_id: &str| -> bool {
        should_check_stale
            && is_detail_record_request_stale(
                &nami::lock_or_recover(&app.state::<AppState>().windows),
                record_id,
            )
    };
    if check_stale(&app, &record_id) {
        return Err("preview_stale".into());
    }
    let record_id_for_db = record_id.clone();
    let record_id_for_backfill = record_id.clone();
    let (
        mut detail,
        source_app_id,
        needs_image_index_status,
        measure_files,
        image_file_paths,
        directory_paths,
    ) = crate::clipboard_runtime::database_read(&app, move |database| {
        let (mut detail, source_app_id) =
            database.clipboard_detail_with_source_id(&record_id_for_db)?;
        let directory_paths = if detail.kind == "files" {
            database.clipboard_directory_paths(&record_id_for_db)?
        } else {
            Vec::new()
        };
        let is_ocr_target = detail.kind == "image"
            || (detail.kind == "files"
                && detail.is_image_file
                && nami::clipboard::single_raster_image_file_path_with_dirs(
                    &detail.text,
                    &directory_paths,
                )
                .is_some());
        let mut needs_image_index_status = false;
        if is_ocr_target && platform::capabilities().image_ocr {
            match database.clipboard_ocr_text(&record_id_for_db)? {
                Some(text) if text.trim().is_empty() => {
                    detail.image_index_status = Some("empty");
                }
                Some(text) => {
                    detail.image_index_status = Some("indexed");
                    detail.ocr_text = Some(text);
                }
                None => {
                    needs_image_index_status = true;
                }
            }
        }
        let representation = if detail.kind != "text" {
            database.clipboard_file_representation_for_fields(
                &record_id_for_db,
                &detail.kind,
                &detail.text,
                detail.image_path.as_deref(),
            )?
        } else {
            None
        };
        let measure_files = representation.is_none();
        let image_file_paths = (detail.kind == "image")
            .then(|| representation.map(|value| value.paths))
            .flatten();
        Ok((
            detail,
            source_app_id,
            needs_image_index_status,
            measure_files,
            image_file_paths,
            directory_paths,
        ))
    })
    .await?;
    if check_stale(&app, &record_id) {
        return Err("preview_stale".into());
    }
    if needs_image_index_status {
        let state = app.state::<AppState>();
        let jobs = nami::lock_or_recover(&state.image_index_jobs);
        detail.image_index_status = Some(jobs.status(&record_id));
    }
    let root = crate::clipboard_runtime::image_root(&app)?;
    let state = app.state::<AppState>();
    let verified_cache = state.verified_image_cache.clone();
    let (image_file_preview, file_preview, link_preview_enabled) = {
        let options = nami::lock_or_recover(&state.clipboard_options);
        (
            options.effective_image_file_preview_enabled(),
            options.effective_file_preview_enabled(),
            options.effective_link_preview_enabled(),
        )
    };
    let link_preview_lookup = (for_preview == Some(true)
        && link_preview_enabled
        && detail.kind == "text"
        && detail.text_subtype.as_deref() == Some("link"))
    .then(|| {
        crate::link_preview::cache_root(&app)
            .map(|lp_root| (lp_root, state.link_preview.cache_ticket()))
    })
    .flatten();
    let initial_image_meta = (detail.width, detail.height, detail.size);
    let resolve_open_target = platform::capabilities().clipboard_open_target;
    let (detail, link_preview, updated_dirs) = {
        let _fs_permit = detail_fs_semaphore()
            .acquire()
            .await
            .map_err(|_| "storage_worker".to_owned())?;
        if check_stale(&app, &record_id) {
            return Err("preview_stale".into());
        }
        tauri::async_runtime::spawn_blocking(move || {
            let (mut detail, file_metas) =
                crate::clipboard_detail::enrich_with_preview_options_and_meta(
                    detail,
                    &root,
                    measure_files,
                    image_file_paths,
                    &directory_paths,
                    Some(&verified_cache),
                    resolve_open_target,
                    crate::clipboard_detail::DetailPreviewOptions {
                        image_file_preview,
                        file_preview,
                    },
                )?;
            let updated_dirs = if detail.kind == "files" {
                nami::clipboard::merge_observed_directory_paths(&directory_paths, &detail.files)
            } else {
                None
            };
            if !detail.files.is_empty() {
                attach_file_entry_icons(&mut detail.files, &file_metas, 0, image_file_preview);
            }
            if let (Some(id), Some(source)) = (source_app_id, detail.source_app.as_mut()) {
                crate::media::rewrite_source_app_icon(id, source);
            }
            if let Some(source) = detail.source_app.as_mut().and_then(|v| v.as_object_mut()) {
                let missing_icon = source
                    .get("iconDataUrl")
                    .and_then(|v| v.as_str())
                    .is_none_or(|url| url.trim().is_empty());
                if missing_icon {
                    if let Some(bundle_id) = source
                        .get("bundleId")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|id| !id.is_empty() && *id != nami::APP_BUNDLE_ID)
                        .map(str::to_owned)
                    {
                        if let Some(icon) = platform::application_icon_data_url(&bundle_id) {
                            source.insert("iconDataUrl".into(), serde_json::Value::String(icon));
                        }
                    }
                }
            }
            let link_preview = link_preview_lookup.and_then(|(lp_root, ticket)| {
                crate::link_preview::lookup_cached_detail_preview(&lp_root, &detail.text, &ticket)
            });
            Ok::<_, String>((detail, link_preview, updated_dirs))
        })
        .await
        .map_err(|_| "storage_worker")??
    };
    if let Some(updated_dirs) = updated_dirs {
        let dir_record_id = record_id_for_backfill.clone();
        let _ = crate::clipboard_runtime::database(&app, move |database| {
            database.clipboard_set_directory_paths(&dir_record_id, &updated_dirs)
        })
        .await;
    }
    let next_image_meta = (detail.width, detail.height, detail.size);
    if detail.kind == "image"
        && next_image_meta != initial_image_meta
        && (detail.size.is_some() || detail.width.is_some() || detail.height.is_some())
        && !check_stale(&app, &record_id)
    {
        if let Ok(backfill_permit) =
            std::sync::Arc::clone(image_meta_backfill_semaphore()).try_acquire_owned()
        {
            let backfill_app = app.clone();
            let (width, height, size) = next_image_meta;
            drop(tauri::async_runtime::spawn(async move {
                let _permit = backfill_permit;
                let _ = crate::clipboard_runtime::database(&backfill_app, move |database| {
                    database
                        .clipboard_set_image_dimensions(
                            &record_id_for_backfill,
                            width,
                            height,
                            size,
                        )
                        .map(|_| ())
                })
                .await;
            }));
        }
    }
    Ok(ClipboardDetailResponse {
        detail,
        link_preview,
    })
}

#[tauri::command]
pub async fn clipboard_image_palette_set(
    window: Webview,
    app: AppHandle,
    record_id: String,
    palette: Vec<String>,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    let normalized = nami::clipboard::validate_image_palette(&palette)?;
    crate::clipboard_runtime::database(&app, move |database| {
        database
            .clipboard_set_image_palette(&record_id, &normalized)
            .map(|_| ())
    })
    .await
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
fn resolve_file_icon_ext_url(ext: &str) -> (Option<String>, bool) {
    if let Some(url) = crate::media::file_icon_ext_media_url(ext) {
        return (Some(url), false);
    }
    let normalized = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let key = {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(b"file-ext\0");
        hasher.update(normalized.as_bytes());
        format!("{:x}", hasher.finalize())
    };
    if crate::media::has_file_icon_png(&key) {
        return (Some(crate::media::file_icon_item_media_url(&key)), false);
    }
    match platform::file_icon_png_for_extension(&normalized, false) {
        Some(png) => {
            crate::media::store_file_icon_png(key.clone(), png);
            (Some(crate::media::file_icon_item_media_url(&key)), true)
        }
        None => (None, false),
    }
}

pub(super) fn resolve_file_icon_url(
    path: &str,
    exists: bool,
    is_dir: bool,
    metadata: Option<&std::fs::Metadata>,
    extension_only: bool,
) -> (Option<String>, bool) {
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    {
        if extension_only {
            if is_dir {
                return (Some(crate::media::file_icon_dir_media_url()), false);
            }
            let ext = std::path::Path::new(path)
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            return resolve_file_icon_ext_url(ext);
        }
        if let Some(route) = platform::file_icon_ext_route(path, exists, is_dir, metadata) {
            return match route {
                None => (Some(crate::media::file_icon_dir_media_url()), false),
                Some(ext) => resolve_file_icon_ext_url(&ext),
            };
        }
        let key = crate::media::file_icon_media_key(path, exists, is_dir, metadata);
        if crate::media::has_file_icon_png(&key) {
            return (Some(crate::media::file_icon_item_media_url(&key)), false);
        }
        match platform::file_icon_png_with_metadata(path, exists, is_dir, metadata) {
            Some(png) => {
                crate::media::store_file_icon_png(key.clone(), png);
                (Some(crate::media::file_icon_item_media_url(&key)), true)
            }
            None => (None, false),
        }
    }
    #[cfg(any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ))]
    {
        let _ = (path, exists, is_dir, metadata, extension_only);
        (None, false)
    }
}

fn attach_file_entry_icons(
    entries: &mut [nami::clipboard::FileEntry],
    metas: &[Option<std::fs::Metadata>],
    base_index: usize,
    image_file_preview: bool,
) {
    const PER_FILE_ICON_LIMIT: usize = 48;
    let mut rendered_any = false;
    for (offset, entry) in entries.iter_mut().enumerate() {
        let index = base_index.saturating_add(offset);
        let extension_only = index >= PER_FILE_ICON_LIMIT
            || (!image_file_preview && entry.is_image && !entry.is_dir);
        let meta = metas.get(offset).and_then(Option::as_ref);
        let (url, rendered) = resolve_file_icon_url(
            &entry.path,
            entry.exists,
            entry.is_dir,
            meta,
            extension_only,
        );
        entry.icon_data_url = url;
        rendered_any |= rendered;
    }
    if rendered_any {
        platform::release_allocator_memory();
    }
}

#[tauri::command]
pub async fn clipboard_record_files_page(
    window: Webview,
    app: AppHandle,
    record_id: String,
    offset: usize,
    limit: Option<usize>,
) -> Result<nami::clipboard::FileEntriesPage, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let bounded_limit = limit
        .unwrap_or(nami::clipboard::DETAIL_FILES_PAGE_SIZE)
        .clamp(1, nami::clipboard::DETAIL_FILES_MAX_PAGE_SIZE);
    let record_id_for_db = record_id.clone();
    let record_id_for_backfill = record_id;
    let (kind, paths, directory_paths) =
        crate::clipboard_runtime::database_read(&app, move |database| {
            let (kind, text) = database.clipboard_kind_and_text(&record_id_for_db)?;
            match kind.as_str() {
                "files" => {
                    let paths = nami::clipboard::parse_file_paths(&text)?;
                    let directory_paths = database.clipboard_directory_paths(&record_id_for_db)?;
                    Ok((kind, paths, directory_paths))
                }
                "image" => {
                    let paths = database
                        .clipboard_file_representation(&record_id_for_db)?
                        .map(|value| value.paths)
                        .unwrap_or_default();
                    Ok((kind, paths, Vec::new()))
                }
                _ => Err("invalid_argument".into()),
            }
        })
        .await?;
    if paths.is_empty() {
        return Ok(nami::clipboard::FileEntriesPage {
            entries: Vec::new(),
            total_count: 0,
            has_more: false,
        });
    }
    let image_file_preview = nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_image_file_preview_enabled();
    let (page, updated_dirs) = {
        let _fs_permit = detail_fs_semaphore()
            .acquire()
            .await
            .map_err(|_| "storage_worker".to_owned())?;
        tauri::async_runtime::spawn_blocking(move || {
            let (mut page, file_metas) = nami::clipboard::file_entries_page_from_paths_with_meta(
                &paths,
                offset,
                bounded_limit,
                &directory_paths,
            )?;
            let updated_dirs = if kind == "files" && !page.entries.is_empty() {
                nami::clipboard::merge_observed_directory_paths(&directory_paths, &page.entries)
            } else {
                None
            };
            if !page.entries.is_empty() {
                attach_file_entry_icons(&mut page.entries, &file_metas, offset, image_file_preview);
            }
            Ok::<_, String>((page, updated_dirs))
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
    Ok(page)
}

async fn resolve_single_text_file_path(
    app: &AppHandle,
    record_id: String,
) -> Result<String, String> {
    let (kind, text) = crate::clipboard_runtime::database_read(app, move |database| {
        database.clipboard_kind_and_text(&record_id)
    })
    .await?;
    if kind != "files" {
        return Err("invalid_argument".into());
    }
    let paths: Vec<String> =
        serde_json::from_str(&text).map_err(|_| "storage_corrupt".to_owned())?;
    let [path]: [String; 1] = paths
        .try_into()
        .map_err(|_| "clipboard_file_unpreviewable".to_owned())?;
    if path.contains('\0') || !std::path::Path::new(&path).is_absolute() {
        return Err("storage_corrupt".into());
    }
    Ok(path)
}

#[tauri::command]
pub async fn clipboard_file_text_preview(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<nami::clipboard::FileTextPreview, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .effective_file_preview_enabled()
    {
        return Err("clipboard_file_unpreviewable".into());
    }
    let path = resolve_single_text_file_path(&app, record_id).await?;
    let _fs_permit = detail_fs_semaphore()
        .acquire()
        .await
        .map_err(|_| "storage_worker".to_owned())?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::clipboard_detail::read_single_file_text_preview(std::path::Path::new(&path))
    })
    .await
    .map_err(|_| "storage_worker".to_owned())?
}

async fn load_single_file_text_for_action(
    window: &Webview,
    app: &AppHandle,
    record_id: &str,
    fallback_feedback: &'static str,
) -> Result<Result<String, OperationResult>, String> {
    let path = match resolve_single_text_file_path(app, record_id.to_owned()).await {
        Ok(path) => path,
        Err(_) => {
            emit_clipboard_feedback(app, window, fallback_feedback);
            return Ok(Err(OperationResult::failed(
                "clipboard_file_unpreviewable",
                None,
                platform::clipboard_version(),
            )));
        }
    };
    match tauri::async_runtime::spawn_blocking(move || {
        crate::clipboard_detail::read_single_file_text_full(std::path::Path::new(&path))
    })
    .await
    .map_err(|_| "storage_worker".to_owned())?
    {
        Ok(text) => Ok(Ok(text)),
        Err(code) => {
            let (feedback, static_code) = match code.as_str() {
                "clipboard_file_missing" => {
                    emit_clipboard_file_status_changed(app, Some(window), record_id);
                    ("copyFileMissing", "clipboard_file_missing")
                }
                "clipboard_file_denied" => {
                    emit_clipboard_file_status_changed(app, Some(window), record_id);
                    ("copyFileDenied", "clipboard_file_denied")
                }
                "clipboard_file_too_large" => ("copyFileTooLarge", "clipboard_file_too_large"),
                _ => (fallback_feedback, "clipboard_file_unpreviewable"),
            };
            emit_clipboard_feedback(app, window, feedback);
            Ok(Err(OperationResult::failed(
                static_code,
                None,
                platform::clipboard_version(),
            )))
        }
    }
}

#[tauri::command]
pub async fn clipboard_file_text_copy(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    let text =
        match load_single_file_text_for_action(&window, &app, &record_id, "copyFailed").await? {
            Ok(text) => text,
            Err(failed) => return Ok(failed),
        };
    match clipboard_text_copy_inner(&app, text, Some(record_id)).await {
        Ok(()) => {
            emit_clipboard_feedback(&app, &window, "copiedFileContent");
            Ok(OperationResult {
                status: "dispatched",
                copy_status: "current",
                code: None,
            })
        }
        Err(_) => {
            emit_clipboard_feedback(&app, &window, "copyFailed");
            Ok(OperationResult::failed(
                "copy_failed",
                None,
                platform::clipboard_version(),
            ))
        }
    }
}

#[tauri::command]
pub async fn clipboard_file_text_paste(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<OperationResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let caps = platform::capabilities();
    if !caps.auto_paste || !caps.clipboard_write {
        return Err("platform_unavailable".into());
    }
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    let text =
        match load_single_file_text_for_action(&window, &app, &record_id, "pasteFailed").await? {
            Ok(text) => text,
            Err(failed) => return Ok(failed),
        };
    clipboard_payload_paste_inner(
        &window,
        &app,
        platform::ClipboardPayload::Text(text),
        Some(record_id),
        nami::model::WindowKind::Clipboard,
        "pastedFileContent",
    )
    .await
}

#[tauri::command]
pub async fn clipboard_record_drag(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().clipboard_drag {
        return Err("platform_unavailable".into());
    }
    app.state::<AppState>()
        .operation
        .fetch_add(1, Ordering::SeqCst);
    let drag_record_id = record_id.clone();
    let (item, skipped_missing) =
        match crate::clipboard_runtime::prepare_drag_item(&app, record_id).await {
            Ok(resolved) => resolved,
            Err(error) => {
                if error == "clipboard_file_missing" {
                    emit_clipboard_file_status_changed(&app, Some(&window), &drag_record_id);
                    emit_clipboard_feedback(&app, &window, "copyFileMissing");
                } else if error == "clipboard_file_denied" {
                    emit_clipboard_file_status_changed(&app, Some(&window), &drag_record_id);
                    emit_clipboard_feedback(&app, &window, "copyFileDenied");
                }
                return Err(error);
            }
        };
    if skipped_missing {
        emit_clipboard_file_status_changed(&app, None, &drag_record_id);
    }
    let drag_view = window.clone();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let dispatched = on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if state.clipboard_dragging.swap(true, Ordering::SeqCst) {
            return Err("cancelled".into());
        }
        let end_app = app.clone();
        let fail_app = app.clone();
        let result = platform::start_clipboard_drag(
            &drag_view,
            item,
            move || {
                let state = end_app.state::<AppState>();
                state.clipboard_dragging.store(false, Ordering::SeqCst);
                if !platform::app_is_active() {
                    let _ = windows::blur_unpinned_windows(&end_app);
                }
            },
            move |outcome| {
                if outcome.is_err() {
                    fail_app
                        .state::<AppState>()
                        .clipboard_dragging
                        .store(false, Ordering::SeqCst);
                }
                let _ = sender.send(outcome);
            },
        );
        if result.is_err() {
            state.clipboard_dragging.store(false, Ordering::SeqCst);
        }
        result
    })
    .await?;
    dispatched?;
    receiver.await.map_err(|_| "clipboard_drag_failed")?
}

#[tauri::command]
pub async fn clipboard_image_qr_codes(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<Vec<String>, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().image_ocr
        || !nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
            .effective_image_qr_enabled()
    {
        return Ok(Vec::new());
    }
    crate::clipboard_text::detail_qr_codes(&app, record_id).await
}

#[tauri::command]
pub async fn clipboard_image_text_extract(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<String, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    crate::clipboard_text::extract_for_detail(&app, record_id).await
}

pub(super) const ENLARGED_IMAGE_MAX_PIXELS: u32 = 3840;

async fn resolve_enlarged_decode_budget(
    app: &AppHandle,
    host_window: tauri::Window,
) -> platform::EnlargedDecodeBudget {
    on_main(app, move |_| {
        platform::enlarged_preview_decode_budget(Some(&host_window), ENLARGED_IMAGE_MAX_PIXELS)
    })
    .await
    .unwrap_or_else(|_| platform::EnlargedDecodeBudget::edge_only(ENLARGED_IMAGE_MAX_PIXELS))
}

#[derive(Clone, Debug)]
struct EnlargedPreviewTicket {
    op: u64,
    session: u64,
    record_id: Option<String>,
}

fn begin_enlarged_preview_ticket(
    app: &AppHandle,
    expected_record_id: Option<&str>,
) -> Option<EnlargedPreviewTicket> {
    let state = app.state::<AppState>();
    let op = state
        .enlarged_preview_operation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let regions = nami::lock_or_recover(&state.windows);
    if !regions.clipboard_visible
        || !regions.clipboard_detail_visible
        || regions.records_editor_open
        || regions.clipboard_detail_translate
    {
        return None;
    }
    if let Some(expected) = expected_record_id {
        if regions.clipboard_detail_id.as_deref() != Some(expected) {
            return None;
        }
    }
    Some(EnlargedPreviewTicket {
        op,
        session: regions.records_session,
        record_id: expected_record_id
            .map(str::to_owned)
            .or_else(|| regions.clipboard_detail_id.clone()),
    })
}

fn is_enlarged_preview_ticket_current(app: &AppHandle, ticket: &EnlargedPreviewTicket) -> bool {
    let state = app.state::<AppState>();
    if state.enlarged_preview_operation.load(Ordering::SeqCst) != ticket.op {
        return false;
    }
    let regions = nami::lock_or_recover(&state.windows);
    regions.clipboard_visible
        && regions.clipboard_detail_visible
        && !regions.records_editor_open
        && !regions.clipboard_detail_translate
        && regions.records_session == ticket.session
        && regions.clipboard_detail_id == ticket.record_id
}

pub(super) fn should_blur_host_on_enlarged_dismiss(
    clicked_outside: bool,
    pinned: bool,
    host_is_key: bool,
) -> bool {
    clicked_outside && !pinned && !host_is_key
}

const ENLARGED_PREVIEW_HOST_CLIPBOARD: u8 = 1;
const ENLARGED_PREVIEW_HOST_TRANSLATION: u8 = 2;

pub(crate) fn dismiss_translation_enlarged_preview(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.enlarged_preview_host.load(Ordering::SeqCst) != ENLARGED_PREVIEW_HOST_TRANSLATION {
        return;
    }
    state
        .enlarged_preview_operation
        .fetch_add(1, Ordering::SeqCst);
    state.enlarged_preview_host.store(0, Ordering::SeqCst);
    if platform::enlarged_qr_visible() {
        let _ = app.run_on_main_thread(platform::hide_enlarged_qr);
    }
}

fn restore_enlarged_preview_host_focus(
    app: AppHandle,
    window_label: &'static str,
    webview_labels: &'static [&'static str],
) {
    platform::defer_on_main(move || {
        if let Some(win) = app.get_window(window_label) {
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            platform::activate_window_foreground(&win);
            let _ = win.set_focus();
        }
        if let Some(view) = webview_labels
            .iter()
            .find_map(|label| app.get_webview(label))
        {
            let _ = view.set_focus();
        }
    });
}

fn translation_enlarged_preview_dismiss_callback(
    app: AppHandle,
) -> impl Fn(bool) + Send + Sync + 'static {
    move |clicked_outside| {
        let state = app.state::<AppState>();
        let _ = state.enlarged_preview_host.compare_exchange(
            ENLARGED_PREVIEW_HOST_TRANSLATION,
            0,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        if !clicked_outside {
            restore_enlarged_preview_host_focus(app.clone(), "translation", &["translation"]);
            return;
        }
        let app_for_main = app.clone();
        platform::defer_on_main(move || {
            if platform::enlarged_qr_visible() {
                return;
            }
            let state = app_for_main.state::<AppState>();
            let pinned = nami::lock_or_recover(&state.windows).translation_pinned;
            let app_active = platform::app_is_active();
            if should_blur_host_on_enlarged_dismiss(true, pinned, app_active) {
                let _ = windows::blur_unpinned_windows(&app_for_main);
            }
        });
    }
}

fn enlarged_preview_dismiss_callback(app: AppHandle) -> impl Fn(bool) + Send + Sync + 'static {
    move |clicked_outside| {
        let state = app.state::<AppState>();
        let _ = state.enlarged_preview_host.compare_exchange(
            ENLARGED_PREVIEW_HOST_CLIPBOARD,
            0,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        if !clicked_outside {
            restore_enlarged_preview_host_focus(
                app.clone(),
                "clipboard",
                &["clipboard-detail", "clipboard"],
            );
            return;
        }
        let app_for_main = app.clone();
        // Defer strictly to the next main-queue turn so AppKit finishes transitioning
        // key window (resignKeyWindow -> becomeKeyWindow / applicationDidResignActive)
        // before we inspect whether Nami remained active.
        platform::defer_on_main(move || {
            if platform::enlarged_qr_visible() {
                return;
            }
            let state = app_for_main.state::<AppState>();
            let pinned = nami::lock_or_recover(&state.windows).clipboard_pinned;
            let app_active = platform::app_is_active();
            if should_blur_host_on_enlarged_dismiss(true, pinned, app_active) {
                let _ = windows::blur_unpinned_windows(&app_for_main);
            }
        });
    }
}

#[tauri::command]
pub async fn clipboard_image_enlarge(
    window: Webview,
    app: AppHandle,
    record_id: String,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().enlarged_preview {
        return Err("platform_unavailable".into());
    }
    if record_id.is_empty() || record_id.len() > 160 {
        return Err("invalid_argument".into());
    }
    let Some(ticket) = begin_enlarged_preview_ticket(&app, Some(&record_id)) else {
        return Ok(());
    };
    let host_window = window.window();
    let budget = resolve_enlarged_decode_budget(&app, host_window.clone()).await;
    let decoded = crate::media::load_enlarged_image(&app, record_id, budget).await?;
    let options = platform::EnlargedImageOptions {
        natural_width: f64::from(decoded.pixel_width),
        natural_height: f64::from(decoded.pixel_height),
        vector: false,
        backdrop: if decoded.has_transparency {
            platform::EnlargedPreviewBackdrop::Checkerboard
        } else {
            platform::EnlargedPreviewBackdrop::AdaptiveNeutral
        },
    };
    let dismiss = enlarged_preview_dismiss_callback(app.clone());
    on_main(&app, move |app| {
        if !is_enlarged_preview_ticket_current(&app, &ticket) {
            return Ok(());
        }
        app.state::<AppState>()
            .enlarged_preview_host
            .store(ENLARGED_PREVIEW_HOST_CLIPBOARD, Ordering::SeqCst);
        platform::show_enlarged_image(&decoded.image, options, Some(&host_window), dismiss)
    })
    .await?
}

#[tauri::command]
pub async fn clipboard_data_image_enlarge(
    window: Webview,
    app: AppHandle,
    image_base64: String,
    natural_width: Option<u32>,
    natural_height: Option<u32>,
    vector: bool,
) -> Result<(), String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    if !platform::capabilities().enlarged_preview {
        return Err("platform_unavailable".into());
    }
    if image_base64.is_empty() {
        return Err("invalid_argument".into());
    }
    let Some(ticket) = begin_enlarged_preview_ticket(&app, None) else {
        return Ok(());
    };
    let host_window = window.window();
    let budget = resolve_enlarged_decode_budget(&app, host_window.clone()).await;
    let decoded = tauri::async_runtime::spawn_blocking(move || {
        let bytes =
            crate::media::decode_base64_bounded(&image_base64, nami::clipboard::MAX_IMAGE_BYTES)
                .ok_or("invalid_argument")?;
        if bytes.is_empty() {
            return Err("invalid_argument".to_owned());
        }
        platform::clipboard_image_enlarge_from_bytes(&bytes, budget).map_err(str::to_owned)
    })
    .await
    .map_err(|_| "image_enlarge_failed")??;
    let (logical_w, logical_h) = match (vector, natural_width, natural_height) {
        (true, Some(w), Some(h)) if w > 0 && h > 0 => (f64::from(w), f64::from(h)),
        _ => (
            f64::from(decoded.pixel_width),
            f64::from(decoded.pixel_height),
        ),
    };
    let options = platform::EnlargedImageOptions {
        natural_width: logical_w,
        natural_height: logical_h,
        vector,
        backdrop: if decoded.has_transparency {
            platform::EnlargedPreviewBackdrop::Checkerboard
        } else {
            platform::EnlargedPreviewBackdrop::AdaptiveNeutral
        },
    };
    let dismiss = enlarged_preview_dismiss_callback(app.clone());
    on_main(&app, move |app| {
        if !is_enlarged_preview_ticket_current(&app, &ticket) {
            return Ok(());
        }
        app.state::<AppState>()
            .enlarged_preview_host
            .store(ENLARGED_PREVIEW_HOST_CLIPBOARD, Ordering::SeqCst);
        platform::show_enlarged_image(&decoded.image, options, Some(&host_window), dismiss)
    })
    .await?
}

#[tauri::command]
pub async fn translation_screenshot_clear(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["translation"])?;
    crate::selection::clear_screenshot_session(&app);
    Ok(())
}

#[tauri::command]
pub async fn translation_screenshot_enlarge(
    window: Webview,
    app: AppHandle,
    screenshot_id: String,
) -> Result<(), String> {
    authorize(&window, &["translation"])?;
    if !platform::capabilities().enlarged_preview {
        return Err("platform_unavailable".into());
    }
    if screenshot_id.is_empty() || screenshot_id.len() > 64 {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let op = state
        .enlarged_preview_operation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let bytes = {
        let windows = nami::lock_or_recover(&state.windows);
        if !windows.standalone_translation_visible {
            return Ok(());
        }
        let guard = nami::lock_or_recover(&state.translation_screenshot);
        guard
            .as_ref()
            .filter(|session| session.id == screenshot_id)
            .map(|session| std::sync::Arc::clone(&session.bytes))
    };
    let Some(bytes) = bytes else {
        return Err("not_found".into());
    };
    let host_window = window.window();
    let budget = resolve_enlarged_decode_budget(&app, host_window.clone()).await;
    let decoded = tauri::async_runtime::spawn_blocking(move || {
        platform::clipboard_image_enlarge_from_bytes(&bytes, budget).map_err(str::to_owned)
    })
    .await
    .map_err(|_| "image_enlarge_failed")??;
    let options = platform::EnlargedImageOptions {
        natural_width: f64::from(decoded.pixel_width),
        natural_height: f64::from(decoded.pixel_height),
        vector: false,
        backdrop: if decoded.has_transparency {
            platform::EnlargedPreviewBackdrop::Checkerboard
        } else {
            platform::EnlargedPreviewBackdrop::AdaptiveNeutral
        },
    };
    let dismiss = translation_enlarged_preview_dismiss_callback(app.clone());
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if state.enlarged_preview_operation.load(Ordering::SeqCst) != op {
            return Ok(());
        }
        let visible = nami::lock_or_recover(&state.windows).standalone_translation_visible;
        let current = nami::lock_or_recover(&state.translation_screenshot)
            .as_ref()
            .is_some_and(|session| session.id == screenshot_id);
        if !visible || !current {
            return Ok(());
        }
        state
            .enlarged_preview_host
            .store(ENLARGED_PREVIEW_HOST_TRANSLATION, Ordering::SeqCst);
        platform::show_enlarged_image(&decoded.image, options, Some(&host_window), dismiss)
    })
    .await?
}

#[tauri::command]
pub async fn translation_screenshot_copy(
    window: Webview,
    app: AppHandle,
    screenshot_id: String,
) -> Result<(), String> {
    authorize(&window, &["translation"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    if screenshot_id.is_empty() || screenshot_id.len() > 64 {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let (bytes, ocr_text) = {
        let guard = nami::lock_or_recover(&state.translation_screenshot);
        let Some(session) = guard.as_ref().filter(|item| item.id == screenshot_id) else {
            return Err("not_found".into());
        };
        (session.bytes.as_ref().clone(), session.ocr_text.clone())
    };
    let payload_bytes = bytes.clone();
    on_main(&app, move |app| {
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
    .await??;
    if let Err(error) =
        crate::clipboard_runtime::persist_screenshot_image_copy(&app, bytes, ocr_text).await
    {
        eprintln!("Nami clipboard history after screenshot copy: {error}");
    }
    Ok(())
}

#[tauri::command]
pub async fn translation_screenshot_paste(
    window: Webview,
    app: AppHandle,
    screenshot_id: String,
) -> Result<OperationResult, String> {
    authorize(&window, &["translation"])?;
    let caps = platform::capabilities();
    if !caps.auto_paste || !caps.clipboard_write {
        return Err("platform_unavailable".into());
    }
    if screenshot_id.is_empty() || screenshot_id.len() > 64 {
        return Err("invalid_argument".into());
    }
    let operation = on_main(&app, |app| {
        let state = app.state::<AppState>();
        let operation = state.operation.fetch_add(1, Ordering::SeqCst) + 1;
        state.image_text_operation.fetch_add(1, Ordering::SeqCst);
        operation
    })
    .await?;
    let state = app.state::<AppState>();
    let write = state.clipboard_writes.lock().await;
    let bytes = {
        let guard = nami::lock_or_recover(&state.translation_screenshot);
        let Some(session) = guard.as_ref().filter(|item| item.id == screenshot_id) else {
            return Err("not_found".into());
        };
        session.bytes.as_ref().clone()
    };
    let payload = platform::prepare_image_paste(platform::ClipboardPayload::Image {
        bytes,
        extension: "png".into(),
    });
    let initial = on_main(&app, move |app| {
        let state = app.state::<AppState>();
        if state.operation.load(Ordering::SeqCst) != operation {
            return Err(OperationResult::failed(
                "cancelled",
                None,
                platform::clipboard_version(),
            ));
        }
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
        let return_session = if window_focused_for_paste(&window.window()) {
            pinned_paste_session_for(
                &nami::lock_or_recover(&state.windows),
                nami::model::WindowKind::Translation,
            )
        } else {
            None
        };
        let pinned = nami::lock_or_recover(&state.windows).translation_pinned;
        if !pinned {
            let _ = windows::hide_after_translation_use(&app);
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
    let (target, version, written_at, return_session) = match initial {
        Ok(values) => values,
        Err(result) => {
            drop(write);
            return Ok(result);
        }
    };
    drop(write);
    let result = deliver_pasted_keys(
        &app,
        target,
        version,
        written_at,
        false,
        operation,
        return_session,
    )
    .await?;
    Ok(result)
}
