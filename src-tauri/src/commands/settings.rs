#[allow(unused_imports)]
use super::*;
#[tauri::command]
pub async fn locale_set(window: Webview, app: AppHandle, locale: String) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !["zh-CN", "en"].contains(&locale.as_str()) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let stored = locale.clone();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("ui_locale", &stored)
    })
    .await?;
    *nami::lock_or_recover(&state.locale) = locale.clone();
    on_main(&app, |app| {
        crate::tray_menu::sync(&app);
        windows::sync_settings_title(&app);
    })
    .await?;
    for label in crate::ALL_WEBVIEWS {
        if let Some(window) = app.get_webview(label) {
            window
                .emit("locale_changed", &locale)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn appearance_set(
    window: Webview,
    app: AppHandle,
    mode: nami::model::AppearanceMode,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let stored = mode.as_str().to_owned();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("appearance", &stored)
    })
    .await?;
    *nami::lock_or_recover(&state.appearance) = mode;
    on_main(&app, move |app| {
        platform::apply_app_appearance(mode);
        windows::sync_settings_background(&app);
    })
    .await?;
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("appearance_changed", mode)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

fn emit_wallpaper_state_to(
    app: &AppHandle,
    state: &AppState,
    labels: &[&str],
) -> Result<(), String> {
    let payload = crate::wallpaper::WallpaperStatePayload {
        wallpapers: nami::lock_or_recover(&state.wallpapers).clone(),
        active_wallpaper_id: nami::lock_or_recover(&state.active_wallpaper_id).clone(),
    };
    for label in labels {
        if let Some(view) = app.get_webview(label) {
            view.emit("wallpaper_state_changed", &payload)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

fn emit_wallpaper_state(app: &AppHandle, state: &AppState) -> Result<(), String> {
    emit_wallpaper_state_to(app, state, crate::ALL_WEBVIEWS)
}

async fn activate_builtin_theme(
    app: &AppHandle,
    state: &AppState,
    theme: nami::theme::ThemeId,
) -> Result<(), String> {
    let next_opacity = {
        let map = nami::lock_or_recover(&state.theme_opacities);
        nami::theme::opacity_for_builtin(&map, theme)
    };
    let stored = theme.as_str().to_owned();
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&[
            ("theme", stored),
            ("active_wallpaper", String::new()),
            ("window_opacity", next_opacity.to_string()),
        ])
    })
    .await?;
    *nami::lock_or_recover(&state.theme) = theme;
    *nami::lock_or_recover(&state.active_wallpaper_id) = None;
    state.window_opacity.store(next_opacity, Ordering::SeqCst);
    crate::wallpaper::set_active_wallpaper_path(None);
    nami::theme::set_active_window_opacity(next_opacity);
    let sync_app = app.clone();
    on_main(app, move |_| {
        platform::apply_app_theme(theme);
        crate::windows::sync_theme(&sync_app);
    })
    .await?;
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("theme_changed", theme)
                .map_err(|_| "event_emit")?;
            view.emit("window_opacity_changed", next_opacity)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

async fn activate_wallpaper_runtime(
    app: &AppHandle,
    state: &AppState,
    id: String,
    opacity: u8,
    full_path: std::path::PathBuf,
) -> Result<(), String> {
    *nami::lock_or_recover(&state.active_wallpaper_id) = Some(id);
    state.window_opacity.store(opacity, Ordering::SeqCst);
    nami::theme::set_active_window_opacity(opacity);
    crate::wallpaper::set_active_wallpaper_path(Some(full_path.clone()));
    let _ = tauri::async_runtime::spawn_blocking(move || {
        crate::wallpaper::preload_active_wallpaper_surface(&full_path);
    })
    .await;
    let effective_theme = nami::theme::ThemeId::default();
    let sync_app = app.clone();
    on_main(app, move |_| {
        platform::apply_app_theme(effective_theme);
        crate::windows::sync_theme(&sync_app);
    })
    .await?;
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("window_opacity_changed", opacity)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

async fn stage_wallpaper_file(
    state: &AppState,
    file_path: std::path::PathBuf,
) -> Result<crate::wallpaper::StagedWallpaperPreview, String> {
    let generation = state
        .wallpaper_drop_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let (staged, preview) = tauri::async_runtime::spawn_blocking(move || {
        crate::wallpaper::stage_wallpaper_from_path(&file_path)
    })
    .await
    .map_err(|_| "wallpaper_decode_failed".to_owned())??;
    if state.wallpaper_drop_generation.load(Ordering::SeqCst) == generation {
        *nami::lock_or_recover(&state.staged_wallpaper) = Some(staged);
    }
    Ok(preview)
}

#[tauri::command]
pub async fn theme_set(
    window: Webview,
    app: AppHandle,
    theme: nami::theme::ThemeId,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let was_builtin = *nami::lock_or_recover(&state.theme);
    let had_wallpaper = nami::lock_or_recover(&state.active_wallpaper_id).is_some();
    if was_builtin == theme && !had_wallpaper {
        return Ok(());
    }
    activate_builtin_theme(&app, &state, theme).await?;
    if had_wallpaper {
        emit_wallpaper_state(&app, &state)?;
    }
    Ok(())
}

async fn apply_window_opacity_live(app: &AppHandle, opacity: u8) -> Result<(), String> {
    nami::theme::set_active_window_opacity(opacity);
    if platform::capabilities().native_material {
        let sync_app = app.clone();
        on_main(app, move |_| {
            crate::windows::sync_window_opacity(&sync_app);
        })
        .await?;
    } else {
        #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
        {
            let sync_app = app.clone();
            let _ = on_main(app, move |_| {
                crate::windows::sync_window_opacity(&sync_app);
            })
            .await;
        }
        for label in ["clipboard", "translation"] {
            if let Some(view) = app.get_webview(label) {
                view.emit("window_opacity_changed", opacity)
                    .map_err(|_| "event_emit")?;
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn window_opacity_preview(
    window: Webview,
    app: AppHandle,
    opacity: u8,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if opacity > nami::theme::MAX_WINDOW_OPACITY {
        return Err("invalid_argument".into());
    }
    apply_window_opacity_live(&app, opacity).await
}

#[tauri::command]
pub async fn window_opacity_set(
    window: Webview,
    app: AppHandle,
    opacity: u8,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if opacity > nami::theme::MAX_WINDOW_OPACITY {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let previous = state.window_opacity.load(Ordering::SeqCst);
    let active_wp_id = nami::lock_or_recover(&state.active_wallpaper_id).clone();

    let is_wallpaper = active_wp_id.is_some();
    if let Some(wp_id) = active_wp_id {
        let updated_manifest = {
            let mut items = nami::lock_or_recover(&state.wallpapers);
            let Some(item) = items.iter_mut().find(|item| item.id == wp_id) else {
                return Err("not_found".into());
            };
            if item.opacity == opacity && previous == opacity {
                None
            } else {
                item.opacity = opacity;
                Some(items.clone())
            }
        };
        let Some(updated_manifest) = updated_manifest else {
            apply_window_opacity_live(&app, opacity).await?;
            return Ok(());
        };
        let wp_dir = crate::wallpaper::wallpaper_dir(&app)?;
        let save_result = tauri::async_runtime::spawn_blocking(move || {
            crate::wallpaper::save_manifest(&wp_dir, &updated_manifest)
        })
        .await
        .map_err(|_| "wallpaper_io_failed".to_owned())
        .and_then(|res| res);
        if let Err(err) = save_result {
            {
                let mut items = nami::lock_or_recover(&state.wallpapers);
                if let Some(item) = items.iter_mut().find(|item| item.id == wp_id) {
                    item.opacity = previous;
                }
            }
            let _ = apply_window_opacity_live(&app, previous).await;
            return Err(err);
        }
    } else {
        let active_builtin = *nami::lock_or_recover(&state.theme);
        let next_map_json = {
            let mut map = nami::lock_or_recover(&state.theme_opacities).clone();
            map.insert(active_builtin.as_str().to_owned(), opacity);
            nami::theme::serialize_theme_opacities(&map)
        };
        let stored = opacity.to_string();
        if let Err(error) = crate::clipboard_runtime::database(&app, move |database| {
            database.preferences_set_batch(&[
                ("theme_opacities", next_map_json),
                ("window_opacity", stored),
            ])
        })
        .await
        {
            let _ = apply_window_opacity_live(&app, previous).await;
            return Err(error);
        }
        nami::lock_or_recover(&state.theme_opacities)
            .insert(active_builtin.as_str().to_owned(), opacity);
    }

    state.window_opacity.store(opacity, Ordering::SeqCst);
    nami::theme::set_active_window_opacity(opacity);
    let native_material = platform::capabilities().native_material;
    if native_material {
        let sync_app = app.clone();
        on_main(&app, move |_| {
            crate::windows::sync_window_opacity(&sync_app);
        })
        .await?;
    }
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if !native_material {
        let sync_app = app.clone();
        let _ = on_main(&app, move |_| {
            crate::windows::sync_window_opacity(&sync_app);
        })
        .await;
    }
    let targets: &[&str] = if native_material {
        &["settings"]
    } else {
        crate::ALL_WEBVIEWS
    };
    for label in targets {
        if let Some(view) = app.get_webview(label) {
            view.emit("window_opacity_changed", opacity)
                .map_err(|_| "event_emit")?;
        }
    }
    if is_wallpaper {
        emit_wallpaper_state_to(&app, &state, targets)?;
    }
    Ok(())
}

#[cfg_attr(
    any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ),
    allow(dead_code)
)]
pub(crate) fn emit_wallpaper_drop_event<T: serde::Serialize + Clone>(
    app: &AppHandle,
    event: &str,
    payload: T,
) {
    if let Some(view) = app.get_webview("settings") {
        let _ = view.emit(event, payload);
    }
}

#[cfg_attr(
    any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ),
    allow(dead_code)
)]
pub(crate) fn finish_native_wallpaper_drop(
    app: AppHandle,
    generation: u64,
    path: std::path::PathBuf,
    owned_temp_dir: Option<std::path::PathBuf>,
) {
    tauri::async_runtime::spawn(async move {
        let cleanup = |dir: Option<std::path::PathBuf>| {
            if let Some(dir) = dir {
                let _ = std::fs::remove_dir_all(dir);
            }
        };
        let state = app.state::<AppState>();
        let is_current = || {
            state.settings_wallpaper_drop_active.load(Ordering::SeqCst)
                && state.wallpaper_drop_generation.load(Ordering::SeqCst) == generation
        };
        if !is_current() {
            cleanup(owned_temp_dir);
            return;
        }
        if nami::lock_or_recover(&state.wallpapers).len() >= crate::wallpaper::MAX_WALLPAPERS {
            cleanup(owned_temp_dir);
            emit_wallpaper_drop_event(&app, "wallpaper_drop_error", "wallpaper_limit");
            return;
        }
        let temp_for_err = owned_temp_dir.clone();
        let outcome = tauri::async_runtime::spawn_blocking(move || {
            crate::wallpaper::stage_wallpaper_from_path_with_temp(&path, owned_temp_dir)
        })
        .await;
        match outcome {
            Ok(Ok((staged, preview))) => {
                if !is_current() {
                    drop(staged);
                    return;
                }
                *nami::lock_or_recover(&state.staged_wallpaper) = Some(staged);
                emit_wallpaper_drop_event(&app, "wallpaper_drop_staged", preview);
            }
            Ok(Err(code)) => {
                if is_current() {
                    emit_wallpaper_drop_event(&app, "wallpaper_drop_error", code);
                }
            }
            Err(_) => {
                cleanup(temp_for_err);
                if is_current() {
                    emit_wallpaper_drop_event(
                        &app,
                        "wallpaper_drop_error",
                        "wallpaper_decode_failed",
                    );
                }
            }
        }
    });
}

#[tauri::command]
pub async fn wallpaper_drop_active_set(
    window: Webview,
    app: AppHandle,
    active: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    state
        .settings_wallpaper_drop_active
        .store(active, Ordering::SeqCst);
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if active {
        let sync_app = app.clone();
        let _ = on_main(&app, move |_| {
            crate::windows::sync_settings_wallpaper_drop(&sync_app);
        })
        .await;
    }
    if !active {
        state
            .wallpaper_drop_generation
            .fetch_add(1, Ordering::SeqCst);
        *nami::lock_or_recover(&state.staged_wallpaper) = None;
        platform::release_allocator_memory();
    }
    Ok(())
}

#[tauri::command]
pub async fn wallpaper_pick(
    window: Webview,
    app: AppHandle,
) -> Result<Option<crate::wallpaper::StagedWallpaperPreview>, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    if nami::lock_or_recover(&state.wallpapers).len() >= crate::wallpaper::MAX_WALLPAPERS {
        return Err("wallpaper_limit".into());
    }
    let zh = nami::lock_or_recover(&state.locale).starts_with("zh");
    let parent = window.window();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    on_main(&app, move |_| {
        platform::pick_wallpaper_open_path(&parent, zh, move |result| {
            let _ = sender.send(result);
        })
    })
    .await??;
    let Some(selected) = receiver.await.map_err(|_| "wallpaper_dialog_failed")?? else {
        return Ok(None);
    };
    Ok(Some(stage_wallpaper_file(&state, selected).await?))
}

#[tauri::command]
pub async fn wallpaper_stage_path(
    window: Webview,
    app: AppHandle,
    path: String,
) -> Result<crate::wallpaper::StagedWallpaperPreview, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    if nami::lock_or_recover(&state.wallpapers).len() >= crate::wallpaper::MAX_WALLPAPERS {
        return Err("wallpaper_limit".into());
    }
    stage_wallpaper_file(&state, std::path::PathBuf::from(path)).await
}

#[tauri::command]
pub async fn wallpaper_stage_clear(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    state
        .wallpaper_drop_generation
        .fetch_add(1, Ordering::SeqCst);
    *nami::lock_or_recover(&state.staged_wallpaper) = None;
    platform::release_allocator_memory();
    Ok(())
}

#[tauri::command]
pub async fn wallpaper_commit(
    window: Webview,
    app: AppHandle,
    token: String,
    crop: Option<crate::wallpaper::WallpaperCropRect>,
) -> Result<crate::wallpaper::WallpaperItem, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    if nami::lock_or_recover(&state.wallpapers).len() >= crate::wallpaper::MAX_WALLPAPERS {
        return Err("wallpaper_limit".into());
    }
    state
        .wallpaper_drop_generation
        .fetch_add(1, Ordering::SeqCst);
    let staged = {
        let mut slot = nami::lock_or_recover(&state.staged_wallpaper);
        if slot.as_ref().is_none_or(|item| item.token != token) {
            return Err("wallpaper_stage_missing".into());
        }
        slot.take().unwrap()
    };
    let wp_dir = crate::wallpaper::wallpaper_dir(&app)?;
    let existing = nami::lock_or_recover(&state.wallpapers).clone();
    let wp_dir_for_write = wp_dir.clone();
    let (new_item, next_list, full_path) = tauri::async_runtime::spawn_blocking(move || {
        let item = crate::wallpaper::commit_staged_wallpaper(&wp_dir_for_write, &staged, crop)?;
        let mut list = existing;
        list.push(item.clone());
        if let Err(err) = crate::wallpaper::save_manifest(&wp_dir_for_write, &list) {
            crate::wallpaper::delete_wallpaper_files(&wp_dir_for_write, &item.id);
            return Err(err);
        }
        let full_path = crate::wallpaper::wallpaper_full_path(&wp_dir_for_write, &item.id);
        Ok((item, list, full_path))
    })
    .await
    .map_err(|_| "wallpaper_io_failed".to_owned())??;

    let active_id = new_item.id.clone();
    let next_opacity = new_item.opacity;
    if let Err(err) = crate::clipboard_runtime::database(&app, move |database| {
        database.preferences_set_batch(&[
            ("active_wallpaper", active_id),
            ("window_opacity", next_opacity.to_string()),
        ])
    })
    .await
    {
        let cleanup_dir = wp_dir;
        let cleanup_id = new_item.id.clone();
        let prev_list = nami::lock_or_recover(&state.wallpapers).clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            crate::wallpaper::delete_wallpaper_files(&cleanup_dir, &cleanup_id);
            let _ = crate::wallpaper::save_manifest(&cleanup_dir, &prev_list);
        })
        .await;
        return Err(err);
    }

    *nami::lock_or_recover(&state.wallpapers) = next_list;
    activate_wallpaper_runtime(&app, &state, new_item.id.clone(), next_opacity, full_path).await?;
    emit_wallpaper_state(&app, &state)?;
    platform::release_allocator_memory();
    Ok(new_item)
}

#[tauri::command]
pub async fn wallpaper_select(window: Webview, app: AppHandle, id: String) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !crate::wallpaper::is_valid_wallpaper_id(&id) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let target = nami::lock_or_recover(&state.wallpapers)
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or("not_found")?;
    if nami::lock_or_recover(&state.active_wallpaper_id).as_deref() == Some(id.as_str()) {
        return Ok(());
    }
    let wp_dir = crate::wallpaper::wallpaper_dir(&app)?;
    let full_path = crate::wallpaper::wallpaper_full_path(&wp_dir, &id);
    if !full_path.is_file() {
        return Err("not_found".into());
    }
    let next_opacity = target.opacity;
    let stored_id = id.clone();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preferences_set_batch(&[
            ("active_wallpaper", stored_id),
            ("window_opacity", next_opacity.to_string()),
        ])
    })
    .await?;
    activate_wallpaper_runtime(&app, &state, id, next_opacity, full_path).await?;
    emit_wallpaper_state(&app, &state)?;
    platform::release_allocator_memory();
    Ok(())
}

#[tauri::command]
pub async fn wallpaper_delete(window: Webview, app: AppHandle, id: String) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !crate::wallpaper::is_valid_wallpaper_id(&id) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let (removed_index, next_list) = {
        let items = nami::lock_or_recover(&state.wallpapers);
        let Some(index) = items.iter().position(|item| item.id == id) else {
            return Err("not_found".into());
        };
        let remaining = items
            .iter()
            .filter(|item| item.id != id)
            .cloned()
            .collect::<Vec<_>>();
        (index, remaining)
    };
    let was_active =
        nami::lock_or_recover(&state.active_wallpaper_id).as_deref() == Some(id.as_str());
    let wp_dir = crate::wallpaper::wallpaper_dir(&app)?;
    let list_for_save = next_list.clone();
    let id_for_delete = id.clone();
    let fallback_wallpaper = tauri::async_runtime::spawn_blocking(move || {
        crate::wallpaper::save_manifest(&wp_dir, &list_for_save)?;
        crate::wallpaper::delete_wallpaper_files(&wp_dir, &id_for_delete);
        let fallback = if was_active {
            crate::wallpaper::fallback_wallpaper_after_delete(&list_for_save, removed_index)
                .and_then(|candidate| {
                    let full_path = crate::wallpaper::wallpaper_full_path(&wp_dir, &candidate.id);
                    full_path.is_file().then_some((candidate, full_path))
                })
        } else {
            None
        };
        Ok::<Option<(crate::wallpaper::WallpaperItem, std::path::PathBuf)>, String>(fallback)
    })
    .await
    .map_err(|_| "wallpaper_io_failed".to_owned())??;

    *nami::lock_or_recover(&state.wallpapers) = next_list;
    if was_active {
        if let Some((next_wp, full_path)) = fallback_wallpaper {
            let next_id = next_wp.id.clone();
            let next_opacity = next_wp.opacity;
            let stored_id = next_id.clone();
            crate::clipboard_runtime::database(&app, move |database| {
                database.preferences_set_batch(&[
                    ("active_wallpaper", stored_id),
                    ("window_opacity", next_opacity.to_string()),
                ])
            })
            .await?;
            activate_wallpaper_runtime(&app, &state, next_id, next_opacity, full_path).await?;
        } else {
            activate_builtin_theme(&app, &state, nami::theme::ThemeId::default()).await?;
        }
    }
    emit_wallpaper_state(&app, &state)?;
    platform::release_allocator_memory();
    Ok(())
}

#[tauri::command]
pub async fn window_position_mode_set(
    window: Webview,
    app: AppHandle,
    mode: nami::model::WindowPositionMode,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let stored = mode.as_str().to_owned();
    crate::clipboard_runtime::database(&app, move |database| {
        database.preference_set("window_position_mode", &stored)
    })
    .await?;
    *nami::lock_or_recover(&state.window_position_mode) = mode;
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("window_position_mode_changed", mode)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsSectionId {
    ClipboardPasteActions,
    ClipboardDisplayPreview,
    ClipboardWindowSearch,
    StorageRetention,
}

pub(super) fn is_valid_cleanup_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

async fn reset_clipboard_paste_actions(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let _write = state.shortcut_writes.lock().await;
    let caps = platform::capabilities();
    let entries = crate::clipboard_preferences::paste_actions_reset_entries(caps.clipboard_write);
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&entries)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).apply_paste_actions_reset(caps.clipboard_write);
    crate::clipboard_preferences::publish_controls(app, state);
    Ok(())
}

async fn reset_clipboard_display_preview(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let _write = state.shortcut_writes.lock().await;
    let entries = crate::clipboard_preferences::display_preview_reset_entries();
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&entries)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).apply_display_preview_reset();
    crate::clipboard_preferences::publish_controls(app, state);
    Ok(())
}

async fn reset_clipboard_window_search(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let _write = state.shortcut_writes.lock().await;
    let entries = crate::clipboard_preferences::window_search_reset_entries();
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&entries)
    })
    .await?;
    let default_window_position = nami::model::WindowPositionMode::Mouse;
    *nami::lock_or_recover(&state.window_position_mode) = default_window_position;
    nami::lock_or_recover(&state.clipboard_options).apply_window_search_reset();
    crate::clipboard_preferences::publish_controls(app, state);
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit("window_position_mode_changed", default_window_position);
        }
    }
    Ok(())
}

pub(super) fn reset_storage_retention_to_policy_without_token_db(
    database: &mut nami::database::HistoryDatabase,
    options: &mut crate::clipboard_preferences::ClipboardOptions,
    target_policy: nami::clipboard::HistoryPolicy,
    image_root: Option<&std::path::Path>,
) -> Result<(), String> {
    if options.history_policy != target_policy {
        let preview =
            database.records_cleanup_preview_with_media(Some(target_policy), image_root)?;
        if preview.count > 0 {
            return Err("clipboard_cleanup_changed".into());
        }
        database.clipboard_cleanup_with_media_info(
            Some(target_policy),
            0,
            Some(&preview.token),
            image_root,
        )?;
    }
    database.preference_set("clipboard_clear_on_quit", "false")?;
    options.apply_storage_retention_reset();
    Ok(())
}

pub(super) fn reset_storage_retention_without_token_db(
    database: &mut nami::database::HistoryDatabase,
    options: &mut crate::clipboard_preferences::ClipboardOptions,
    image_root: Option<&std::path::Path>,
) -> Result<(), String> {
    reset_storage_retention_to_policy_without_token_db(
        database,
        options,
        nami::clipboard::HistoryPolicy::default(),
        image_root,
    )
}

async fn reset_storage_retention(
    app: &AppHandle,
    state: &AppState,
    cleanup_token: Option<String>,
) -> Result<(), String> {
    let default_policy = nami::clipboard::HistoryPolicy::default();
    let _task_guard = crate::StorageTaskGuard::new(app);
    let _clipboard_write = state.clipboard_writes.lock().await;
    let _shortcut_write = state.shortcut_writes.lock().await;
    if let Some(token) = cleanup_token {
        crate::clipboard_preferences::cleanup_locked(
            app,
            Some(default_policy),
            0,
            false,
            Some(token),
            true,
        )
        .await?;
        crate::clipboard_runtime::database(app, |database| {
            database.preference_set("clipboard_clear_on_quit", "false")
        })
        .await?;
        nami::lock_or_recover(&state.clipboard_options).apply_storage_retention_reset();
    } else {
        let root = crate::clipboard_runtime::image_root(app).ok();
        let mut next_options = nami::lock_or_recover(&state.clipboard_options).clone();
        next_options = crate::clipboard_runtime::database(app, move |database| {
            reset_storage_retention_without_token_db(database, &mut next_options, root.as_deref())?;
            Ok(next_options)
        })
        .await?;
        *nami::lock_or_recover(&state.clipboard_options) = next_options;
    }
    *nami::lock_or_recover(&state.last_heavy_retention_sweep) = None;
    crate::clipboard_preferences::publish_controls(app, state);
    Ok(())
}

#[tauri::command]
pub async fn settings_section_reset(
    window: Webview,
    app: AppHandle,
    section: SettingsSectionId,
    cleanup_token: Option<String>,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if cleanup_token.is_some() && section != SettingsSectionId::StorageRetention {
        return Err("invalid_argument".into());
    }
    if let Some(ref token) = cleanup_token {
        if !is_valid_cleanup_token(token) {
            return Err("invalid_argument".into());
        }
    }
    let state = app.state::<AppState>();
    match section {
        SettingsSectionId::ClipboardPasteActions => {
            reset_clipboard_paste_actions(&app, &state).await
        }
        SettingsSectionId::ClipboardDisplayPreview => {
            reset_clipboard_display_preview(&app, &state).await
        }
        SettingsSectionId::ClipboardWindowSearch => {
            reset_clipboard_window_search(&app, &state).await
        }
        SettingsSectionId::StorageRetention => {
            reset_storage_retention(&app, &state, cleanup_token).await
        }
    }
}

#[tauri::command]
pub fn permission_request(window: Webview, permission: Option<String>) -> Result<bool, String> {
    authorize(&window, &["settings"])?;
    let caps = platform::capabilities();
    match permission.as_deref().unwrap_or("accessibility") {
        "accessibility" => {
            if !caps.accessibility_permission {
                return Err("platform_unavailable".into());
            }
            Ok(platform::request_accessibility())
        }
        "screenRecording" => {
            if !caps.screen_recording_permission {
                return Err("platform_unavailable".into());
            }
            Ok(platform::request_screen_recording(true))
        }
        "fullDiskAccess" => {
            if !caps.full_disk_access_permission {
                return Err("platform_unavailable".into());
            }
            Ok(platform::request_full_disk_access())
        }
        _ => Err("invalid_argument".into()),
    }
}

const PROJECT_WEBSITE_URL: &str = "https://namipaste.com";
const PROJECT_GITHUB_URL: &str = "https://github.com/atheboron/nami";
const PROJECT_SUPPORT_EMAIL_URL: &str = "mailto:support@namipaste.com";
const PROJECT_RELEASES_URL: &str = "https://github.com/atheboron/nami/releases/latest";

async fn open_fixed_settings_link(
    window: &Webview,
    app: &AppHandle,
    raw_url: &str,
) -> Result<(), String> {
    use nami::clipboard::open_target::OpenExecution;
    authorize(window, &["settings"])?;
    if !platform::capabilities().clipboard_open_target {
        return Err("platform_unavailable".into());
    }
    let url = reqwest::Url::parse(raw_url).map_err(|_| "invalid_argument".to_owned())?;
    on_main(app, move |_| {
        platform::open_clipboard_target(OpenExecution::Link(url))
    })
    .await?
}

#[tauri::command]
pub async fn settings_open_website(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    open_fixed_settings_link(&window, &app, PROJECT_WEBSITE_URL).await
}

#[tauri::command]
pub async fn settings_open_github(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    open_fixed_settings_link(&window, &app, PROJECT_GITHUB_URL).await
}

#[tauri::command]
pub async fn settings_open_releases(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    open_fixed_settings_link(&window, &app, PROJECT_RELEASES_URL).await
}

#[tauri::command]
pub async fn settings_open_support_email(window: Webview, app: AppHandle) -> Result<(), String> {
    use nami::clipboard::open_target::OpenExecution;
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_open_target {
        return Err("platform_unavailable".into());
    }
    let url = reqwest::Url::parse(PROJECT_SUPPORT_EMAIL_URL)
        .map_err(|_| "invalid_argument".to_owned())?;
    on_main(&app, move |_| {
        platform::open_clipboard_target(OpenExecution::Email(url))
    })
    .await?
}

#[tauri::command]
pub async fn app_update_check(
    window: Webview,
    app: AppHandle,
) -> Result<crate::updater::UpdateCheckResult, String> {
    authorize(&window, &["settings"])?;
    crate::updater::check_for_updates(&app).await
}

#[tauri::command]
pub async fn app_update_install(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    crate::updater::install_update(&app).await
}

fn emit_to_all_webviews<T: serde::Serialize + Clone>(app: &AppHandle, event: &str, payload: T) {
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            let _ = view.emit(event, payload.clone());
        }
    }
}

#[tauri::command]
pub async fn onboarding_complete(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let db_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = db_app.state::<AppState>();
        let mut db_guard = nami::lock_or_recover(&state.database);
        if let Some(database) = db_guard.as_mut() {
            database.preference_set("onboarding_completed", "true")?;
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|_| "storage_worker".to_owned())??;
    app.state::<AppState>()
        .onboarding_completed
        .store(true, Ordering::SeqCst);
    emit_to_all_webviews(&app, "onboarding_completed_changed", true);
    Ok(())
}

#[tauri::command]
pub async fn storage_open_data_dir(window: Webview, app: AppHandle) -> Result<(), String> {
    use nami::clipboard::open_target::OpenExecution;
    authorize(&window, crate::ALL_WEBVIEWS)?;
    if !platform::capabilities().clipboard_open_target {
        return Err("platform_unavailable".into());
    }
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|_| "storage_unavailable".to_owned())?;
    let execution = tauri::async_runtime::spawn_blocking(move || {
        let _ = std::fs::create_dir_all(&dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let db_path = dir.join("nami.sqlite3");
        if db_path.exists() {
            OpenExecution::RevealFiles(vec![db_path])
        } else {
            OpenExecution::OpenFile(dir)
        }
    })
    .await
    .map_err(|_| "storage_worker".to_owned())?;
    on_main(&app, move |_| platform::open_clipboard_target(execution)).await?
}

fn create_unique_backup_dir(
    backup_root: &std::path::Path,
    timestamp_secs: u64,
) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(backup_root).map_err(|_| "storage_unavailable".to_owned())?;
    for attempt in 0u32..1000 {
        let name = if attempt == 0 {
            format!("backup-{timestamp_secs}")
        } else {
            format!("backup-{timestamp_secs}-{attempt}")
        };
        let candidate = backup_root.join(name);
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("storage_unavailable".to_owned()),
        }
    }
    Err("storage_unavailable".to_owned())
}

pub(crate) fn backup_corrupt_database_files(
    dir: &std::path::Path,
    timestamp_secs: u64,
) -> Result<std::path::PathBuf, String> {
    let backup_root = dir.join("corrupt-backups");
    let backup_dir = create_unique_backup_dir(&backup_root, timestamp_secs)?;
    // Move WAL/SHM/journal sidecars BEFORE the main database file so a locked sidecar
    // cannot remain behind as an orphan and corrupt the freshly created database.
    for file_name in [
        "nami.sqlite3-wal",
        "nami.sqlite3-shm",
        "nami.sqlite3-journal",
        "nami.sqlite3",
    ] {
        let src = dir.join(file_name);
        if src.exists() {
            let dst = backup_dir.join(file_name);
            if std::fs::rename(&src, &dst).is_err() {
                std::fs::copy(&src, &dst).map_err(|_| "storage_unavailable".to_owned())?;
                std::fs::remove_file(&src).map_err(|_| "storage_unavailable".to_owned())?;
            }
        }
    }
    Ok(backup_dir)
}

struct ResetDatabaseAppearance {
    appearance: crate::model::AppearanceMode,
    theme: nami::theme::ThemeId,
    window_opacity: u8,
    bookmark_groups: Vec<nami::clipboard::BookmarkGroup>,
}

fn reset_state_from_fresh_database(
    state: &AppState,
    database: &crate::database::HistoryDatabase,
) -> Result<ResetDatabaseAppearance, String> {
    let empty_prefs = std::collections::HashMap::<String, String>::new();
    let capabilities = platform::capabilities();
    let ui_locale = crate::parse_ui_locale(None);
    let menu_bar_icon = crate::resolve_initial_menu_bar_icon(None);
    let effective_icon = if capabilities.menu_bar_toggle || menu_bar_icon.is_visible() {
        menu_bar_icon
    } else {
        crate::model::MenuBarIcon::Default
    };
    let show_recent_copy =
        crate::parse_show_recent_copy_in_menu_bar(None) && capabilities.menu_bar_recent_copy;
    let appearance = crate::model::AppearanceMode::parse(None);
    let theme = nami::theme::ThemeId::parse(None);
    let theme_opacities = nami::theme::parse_theme_opacities(None, None, theme);
    let window_opacity = nami::theme::opacity_for_builtin(&theme_opacities, theme);
    let window_position_mode = crate::model::WindowPositionMode::parse(None);
    let mut preferences =
        crate::translation::Preferences::from_store(|_| None, capabilities.primary_modifier);
    let recording_types = crate::RecordingTypes::default();
    let mut clipboard_options =
        crate::clipboard_preferences::ClipboardOptions::load_from_preferences(&empty_prefs);
    let bookmark_groups = database.bookmark_groups()?;
    let mut clipboard_shortcut =
        crate::load_clipboard_shortcut_from_preferences(&empty_prefs, &preferences.shortcuts);
    crate::shortcuts::upgrade_legacy_translate_defaults(
        &mut clipboard_options.record_shortcuts,
        &mut preferences.shortcuts,
        clipboard_shortcut.binding.as_ref(),
    );
    crate::shortcuts::upgrade_legacy_pin_defaults(
        &mut clipboard_options.record_shortcuts,
        &mut preferences.shortcuts,
        clipboard_shortcut.binding.as_ref(),
    );
    crate::shortcuts::reconcile_fixed_shortcut_collisions(
        &mut clipboard_options.record_shortcuts,
        &mut preferences.shortcuts,
        &mut clipboard_shortcut.binding,
    );

    *nami::lock_or_recover(&state.locale) = ui_locale;
    *nami::lock_or_recover(&state.menu_bar_icon) = effective_icon;
    state
        .show_in_menu_bar
        .store(effective_icon.is_visible(), Ordering::SeqCst);
    state
        .show_recent_copy_in_menu_bar
        .store(show_recent_copy, Ordering::SeqCst);
    *nami::lock_or_recover(&state.appearance) = appearance;
    *nami::lock_or_recover(&state.theme) = theme;
    *nami::lock_or_recover(&state.theme_opacities) = theme_opacities;
    *nami::lock_or_recover(&state.active_wallpaper_id) = None;
    state.window_opacity.store(window_opacity, Ordering::SeqCst);
    *nami::lock_or_recover(&state.window_position_mode) = window_position_mode;
    *nami::lock_or_recover(&state.clipboard_options) = clipboard_options;
    *nami::lock_or_recover(&state.clipboard_recording_types) = recording_types;
    *nami::lock_or_recover(&state.clipboard_shortcut) = clipboard_shortcut;
    *nami::lock_or_recover(&state.bookmark_groups) = bookmark_groups.clone();
    *nami::lock_or_recover(&state.translation_engine) = preferences.engine.clone();
    *nami::lock_or_recover(&state.translation_preferences) = preferences;

    Ok(ResetDatabaseAppearance {
        appearance,
        theme,
        window_opacity,
        bookmark_groups,
    })
}

#[tauri::command]
pub async fn storage_backup_and_reset(window: Webview, app: AppHandle) -> Result<(), String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    let _task_guard = crate::StorageTaskGuard::new(&app);
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    if nami::lock_or_recover(&state.storage_error).is_none() {
        return Err("storage_healthy".into());
    }
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|_| "storage_unavailable".to_owned())?;
    let reset_app = app.clone();
    let capture_enabled =
        crate::initial_clipboard_capture_enabled(platform::capabilities().clipboard_write);
    let reset_appearance =
        tauri::async_runtime::spawn_blocking(move || -> Result<ResetDatabaseAppearance, String> {
            let state = reset_app.state::<AppState>();
            if nami::lock_or_recover(&state.storage_error).is_none() {
                return Err("storage_healthy".into());
            }
            *nami::lock_or_recover(&state.read_database) = None;
            *nami::lock_or_recover(&state.database) = None;
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = backup_corrupt_database_files(&dir, ts)?;
            let db_path = dir.join("nami.sqlite3");
            let mut database = crate::database::HistoryDatabase::open(&db_path)?;
            let _ = database.preference_set("onboarding_completed", "true");
            let reset_appearance = reset_state_from_fresh_database(&state, &database)?;
            let read_database = crate::database::HistoryDatabase::open_read_only(&db_path).ok();
            if let Some(ro) = read_database.as_ref() {
                ro.seed_read_only_total_cache(database.clipboard_total_records());
            }
            *nami::lock_or_recover(&state.database) = Some(database);
            *nami::lock_or_recover(&state.read_database) = read_database;
            *nami::lock_or_recover(&state.storage_error) = None;
            state.onboarding_completed.store(true, Ordering::SeqCst);
            state.verified_image_cache.clear();
            crate::media::clear_runtime_media_caches();
            crate::clipboard_text::clear_image_text_cache();
            crate::clipboard_preferences::mark_storage_disk_changed();
            Ok(reset_appearance)
        })
        .await
        .map_err(|_| "storage_worker".to_owned())??;
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        crate::wallpaper::set_active_wallpaper_path(None);
        platform::apply_app_appearance(reset_appearance.appearance);
        platform::apply_app_theme(reset_appearance.theme);
        nami::theme::set_active_window_opacity(reset_appearance.window_opacity);
        state
            .clipboard_version
            .store(platform::clipboard_version(), Ordering::SeqCst);
        state
            .clipboard_enabled
            .store(capture_enabled, Ordering::SeqCst);
        if capture_enabled {
            state.capture_suspend.request_poll();
        }
        crate::sync_global_shortcuts(&app);
        crate::tray_menu::sync(&app);
        windows::sync_settings_title(&app);
        emit_to_all_webviews(&app, "storage_error", Option::<String>::None);
        emit_to_all_webviews(&app, "clipboard_capture_changed", capture_enabled);
        emit_to_all_webviews(&app, "onboarding_completed_changed", true);
        emit_to_all_webviews(
            &app,
            "bookmark_groups_changed",
            reset_appearance.bookmark_groups,
        );
        let _ = crate::clipboard_runtime::changed_immediate(&app);
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod storage_recovery_tests {
    use super::*;

    #[test]
    fn backup_corrupt_database_files_moves_sqlite_wal_shm_and_journal_siblings() {
        let dir = std::env::temp_dir().join(format!("nami-corrupt-bak-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nami.sqlite3"), b"corrupt-main").unwrap();
        std::fs::write(dir.join("nami.sqlite3-wal"), b"corrupt-wal").unwrap();
        std::fs::write(dir.join("nami.sqlite3-shm"), b"corrupt-shm").unwrap();
        std::fs::write(dir.join("nami.sqlite3-journal"), b"corrupt-journal").unwrap();

        let backup_dir = backup_corrupt_database_files(&dir, 1_700_000_000).unwrap();
        assert!(!dir.join("nami.sqlite3").exists());
        assert!(!dir.join("nami.sqlite3-wal").exists());
        assert!(!dir.join("nami.sqlite3-shm").exists());
        assert!(!dir.join("nami.sqlite3-journal").exists());
        assert_eq!(
            std::fs::read(backup_dir.join("nami.sqlite3")).unwrap(),
            b"corrupt-main"
        );
        assert_eq!(
            std::fs::read(backup_dir.join("nami.sqlite3-wal")).unwrap(),
            b"corrupt-wal"
        );
        assert_eq!(
            std::fs::read(backup_dir.join("nami.sqlite3-shm")).unwrap(),
            b"corrupt-shm"
        );
        assert_eq!(
            std::fs::read(backup_dir.join("nami.sqlite3-journal")).unwrap(),
            b"corrupt-journal"
        );

        // Same-second backup creates a distinct directory without overwriting the first backup.
        std::fs::write(dir.join("nami.sqlite3"), b"second-corrupt").unwrap();
        let second_backup = backup_corrupt_database_files(&dir, 1_700_000_000).unwrap();
        assert_ne!(backup_dir, second_backup);
        assert_eq!(
            std::fs::read(backup_dir.join("nami.sqlite3")).unwrap(),
            b"corrupt-main"
        );
        assert_eq!(
            std::fs::read(second_backup.join("nami.sqlite3")).unwrap(),
            b"second-corrupt"
        );

        // Fresh HistoryDatabase::open succeeds cleanly after backup even when WAL/SHM were absent.
        let fresh = crate::database::HistoryDatabase::open(&dir.join("nami.sqlite3")).unwrap();
        assert_eq!(fresh.clipboard_total_records(), 0);
        drop(fresh);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_state_from_fresh_database_clears_stale_runtime_state() {
        let dir = std::env::temp_dir().join(format!("nami-reset-state-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let fresh = crate::database::HistoryDatabase::open(&dir.join("nami.sqlite3")).unwrap();
        let state = AppState::default();

        // Populate non-default in-memory state as if runtime corruption occurred mid-session.
        *nami::lock_or_recover(&state.locale) = "zh-CN".into();
        *nami::lock_or_recover(&state.appearance) = crate::model::AppearanceMode::Dark;
        *nami::lock_or_recover(&state.theme) = nami::theme::ThemeId::parse(Some("sakura"));
        *nami::lock_or_recover(&state.active_wallpaper_id) = Some("wp-1".into());
        state.window_opacity.store(42, Ordering::SeqCst);
        *nami::lock_or_recover(&state.window_position_mode) =
            crate::model::WindowPositionMode::Cursor;
        nami::lock_or_recover(&state.clipboard_options).clear_on_quit = true;
        *nami::lock_or_recover(&state.bookmark_groups) = vec![nami::clipboard::BookmarkGroup {
            id: "phantom-tag".into(),
            name: "Phantom".into(),
            color: "blue".into(),
            position: 0,
            created_at: 1_700_000_000,
        }];
        *nami::lock_or_recover(&state.translation_engine) = "google".into();
        nami::lock_or_recover(&state.translation_preferences).engine = "google".into();

        let reset = reset_state_from_fresh_database(&state, &fresh).unwrap();
        assert_eq!(*nami::lock_or_recover(&state.locale), "en");
        assert_eq!(
            *nami::lock_or_recover(&state.appearance),
            crate::model::AppearanceMode::System
        );
        assert_eq!(
            *nami::lock_or_recover(&state.theme),
            nami::theme::ThemeId::default()
        );
        assert_eq!(*nami::lock_or_recover(&state.active_wallpaper_id), None);
        assert_eq!(
            *nami::lock_or_recover(&state.window_position_mode),
            crate::model::WindowPositionMode::default()
        );
        assert!(!nami::lock_or_recover(&state.clipboard_options).clear_on_quit);
        assert!(nami::lock_or_recover(&state.bookmark_groups).is_empty());
        assert!(reset.bookmark_groups.is_empty());
        assert_eq!(
            *nami::lock_or_recover(&state.translation_engine),
            nami::lock_or_recover(&state.translation_preferences).engine
        );

        drop(fresh);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
