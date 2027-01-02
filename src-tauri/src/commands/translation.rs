#[allow(unused_imports)]
use super::*;
#[tauri::command]
pub fn selection_take(
    window: Webview,
    app: AppHandle,
) -> Result<Option<crate::selection::SelectionContext>, String> {
    authorize(&window, &["translation"])?;
    let state = app.state::<AppState>();
    Ok(crate::selection::take_selection(&state))
}

#[tauri::command]
pub async fn selection_present(
    window: Webview,
    app: AppHandle,
    presentation_id: u64,
) -> Result<(), String> {
    authorize(&window, &["translation"])?;
    on_main(&app, move |app| {
        crate::selection::present(&app, presentation_id)
    })
    .await?
}

#[tauri::command]
pub fn translation_cancel(
    window: Webview,
    app: AppHandle,
    scope: Option<nami::model::TranslationScope>,
    clear_session: Option<bool>,
    lane: Option<nami::model::TranslationLane>,
) -> Result<(), String> {
    authorize(&window, crate::FLOATING_WEBVIEWS)?;
    let state = app.state::<AppState>();
    let scope = scope.unwrap_or(nami::model::TranslationScope::Standalone);
    let slot = state.translation_slot(scope);
    if clear_session.unwrap_or(false) {
        slot.clear();
    } else {
        slot.bump_lane(lane.unwrap_or_default());
    }
    Ok(())
}

async fn store_preferences(
    app: &AppHandle,
    preferences: crate::translation::Preferences,
) -> Result<(), String> {
    let entries = preferences.entries();
    crate::clipboard_runtime::database(app, move |database| {
        database.preferences_set_batch(&entries)
    })
    .await
}

fn publish_preferences(
    app: &AppHandle,
    preferences: &crate::translation::Preferences,
) -> Result<(), String> {
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("translation_preferences_changed", preferences)
                .map_err(|_| "event_emit")?;
            view.emit("translation_engine_changed", &preferences.engine)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

// Keep the active key registered until macOS accepts the replacement and storage succeeds.
pub(super) async fn stage_global_shortcuts(
    app: &AppHandle,
    next: impl IntoIterator<Item = tauri_plugin_global_shortcut::Shortcut>,
) -> Result<Vec<tauri_plugin_global_shortcut::Shortcut>, String> {
    let next: Vec<_> = next.into_iter().collect();
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    on_main(app, move |app| {
        let mut staged = Vec::new();
        for shortcut in next {
            if app.global_shortcut().is_registered(shortcut) {
                continue;
            }
            if app.global_shortcut().register(shortcut).is_err() {
                for shortcut in staged {
                    let _ = app.global_shortcut().unregister(shortcut);
                }
                return Err("shortcut_registration".into());
            }
            staged.push(shortcut);
        }
        Ok(staged)
    })
    .await?
}

pub(crate) fn emit_clipboard_binding_changed(app: &AppHandle) {
    let state = app.state::<AppState>();
    let clipboard = nami::lock_or_recover(&state.clipboard_shortcut).clone();
    let _ = app.emit(
        "clipboard_binding_changed",
        serde_json::json!({
            "binding": clipboard.binding,
            "enabled": clipboard.enabled,
            "shortcutErrors": nami::lock_or_recover(&state.shortcut_errors).clone(),
        }),
    );
}

async fn commit_preferences(
    app: &AppHandle,
    preferences: crate::translation::Preferences,
    engine_changed: bool,
    sync_shortcuts: bool,
) -> Result<(), String> {
    store_preferences(app, preferences.clone()).await?;
    on_main(app, move |app| {
        let state = app.state::<AppState>();
        *nami::lock_or_recover(&state.translation_engine) = preferences.engine.clone();
        *nami::lock_or_recover(&state.translation_preferences) = preferences.clone();
        if engine_changed {
            state.standalone_translation.bump_revision();
            state.clipboard_side_translation.bump_revision();
        }
        publish_preferences(&app, &preferences)?;
        if sync_shortcuts {
            crate::sync_global_shortcuts(&app);
            emit_clipboard_binding_changed(&app);
        }
        Ok(())
    })
    .await?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn translation_preferences_set(
    window: Webview,
    app: AppHandle,
    engine: Option<String>,
    auto_fallback: Option<bool>,
    source_language: Option<String>,
    primary_language: Option<String>,
    secondary_language: Option<String>,
    quick_translate_enabled: Option<bool>,
    screenshot_translate_enabled: Option<bool>,
    autofill_selected_text: Option<bool>,
    window_position_mode: Option<nami::model::WindowPositionMode>,
    result_order: Option<Vec<crate::translation::TranslationResultItem>>,
) -> Result<(), String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    let patch = crate::translation::PreferencePatch {
        engine,
        auto_fallback,
        source_language,
        primary_language,
        secondary_language,
        quick_translate_enabled,
        screenshot_translate_enabled,
        autofill_selected_text,
        window_position_mode,
        result_order,
    };
    if window.label() != "settings" && patch.has_settings_only_fields() {
        return Err("forbidden".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let mut preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    let previous_quick_translate_enabled = preferences.quick_translate_enabled;
    let previous_screenshot_translate_enabled = preferences.screenshot_translate_enabled;
    let engine_changed = preferences.apply(patch)?;
    let sync_shortcuts = preferences.quick_translate_enabled != previous_quick_translate_enabled
        || preferences.screenshot_translate_enabled != previous_screenshot_translate_enabled;
    commit_preferences(&app, preferences, engine_changed, sync_shortcuts).await
}

#[tauri::command]
pub async fn translation_shortcut_set(
    window: Webview,
    app: AppHandle,
    action: String,
    binding: Option<crate::shortcuts::KeyBinding>,
    enabled: Option<bool>,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let mut preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    let shortcut_action = crate::shortcuts::ShortcutAction::parse(&action)?;
    if !shortcut_action.is_customizable() || enabled.is_some() {
        return Err("invalid_argument".into());
    }
    if binding.as_ref().is_some_and(|binding| {
        nami::lock_or_recover(&state.clipboard_options)
            .record_shortcuts
            .conflicts_with_translation(shortcut_action, binding)
    }) {
        return Err("shortcut_clipboard_panel".into());
    }
    let clipboard = nami::lock_or_recover(&state.clipboard_shortcut)
        .binding
        .clone();
    preferences.shortcuts = crate::shortcuts::assign_shortcut(
        &preferences.shortcuts,
        shortcut_action,
        binding,
        clipboard.as_ref(),
    )?;
    if !shortcut_action.is_global() || !platform::capabilities().global_shortcuts {
        commit_preferences(&app, preferences, false, false).await?;
        return Ok(());
    }
    let next = preferences
        .global_binding(shortcut_action)
        .map(crate::binding_shortcut)
        .transpose()?;
    let staged = stage_global_shortcuts(&app, next).await?;
    if let Err(error) = store_preferences(&app, preferences.clone()).await {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let _ = on_main(&app, move |app| {
            for shortcut in staged {
                let _ = app.global_shortcut().unregister(shortcut);
            }
        })
        .await;
        return Err(error);
    }
    on_main(&app, move |app| {
        let state = app.state::<AppState>();
        nami::lock_or_recover(&state.registered_shortcuts).extend(staged);
        *nami::lock_or_recover(&state.translation_preferences) = preferences.clone();
        crate::sync_global_shortcuts(&app);
        publish_preferences(&app, &preferences)?;
        emit_clipboard_binding_changed(&app);
        Ok::<(), String>(())
    })
    .await??;
    Ok(())
}

#[tauri::command]
pub async fn translation_shortcuts_restore(
    window: Webview,
    app: AppHandle,
    general: Option<bool>,
    group: Option<nami::shortcuts::ShortcutRestoreGroup>,
) -> Result<(), String> {
    use crate::shortcuts::{
        clipboard_binding, is_general_window_action, validate_clipboard_binding,
        validate_quick_paste_reservation, ShortcutAction, ShortcutRestoreGroup,
    };
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let primary = platform::capabilities().primary_modifier;
    let current_preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    let current_records = nami::lock_or_recover(&state.clipboard_options)
        .record_shortcuts
        .clone();
    let current_clipboard = nami::lock_or_recover(&state.clipboard_shortcut).clone();

    let mut next_clipboard: Option<crate::ClipboardShortcut> = None;
    let mut sync_globals = false;
    let mut stage_bindings = Vec::new();

    let next_preferences = match group {
        Some(ShortcutRestoreGroup::Global) => {
            if !platform::capabilities().global_shortcuts {
                return Err("platform_unavailable".into());
            }
            let default_clipboard = clipboard_binding();
            let mut preferences = current_preferences.clone();
            preferences.shortcuts = preferences.shortcuts.restore_actions(
                &[
                    ShortcutAction::OpenTranslation,
                    ShortcutAction::ScreenshotTranslation,
                ],
                primary,
                Some(&default_clipboard),
            )?;
            validate_clipboard_binding(default_clipboard.clone(), &preferences.shortcuts)?;
            validate_quick_paste_reservation(&default_clipboard)?;
            preferences
                .disabled_shortcuts
                .retain(|action| !action.is_global_translation());
            if preferences
                .shortcuts
                .conflicts_with_records(&current_records)
                || current_records.conflicts(&default_clipboard, None)
            {
                return Err("shortcut_clipboard_panel".into());
            }
            stage_bindings.push(crate::binding_shortcut(&default_clipboard)?);
            if let Some(binding) = preferences.global_binding(ShortcutAction::OpenTranslation) {
                stage_bindings.push(crate::binding_shortcut(binding)?);
            }
            if platform::capabilities().screenshot_translation {
                if let Some(binding) =
                    preferences.global_binding(ShortcutAction::ScreenshotTranslation)
                {
                    stage_bindings.push(crate::binding_shortcut(binding)?);
                }
            }
            next_clipboard = Some(crate::ClipboardShortcut {
                binding: Some(default_clipboard),
                enabled: true,
            });
            sync_globals = true;
            preferences
        }
        Some(ShortcutRestoreGroup::Window) | Some(ShortcutRestoreGroup::Records) => {
            // Window and clipboard record shortcuts are fixed to their defaults and always enabled.
            return Ok(());
        }
        None => {
            let general = general.unwrap_or(false);
            let mut preferences = current_preferences.clone();
            preferences.shortcuts = preferences.shortcuts.restore_group(
                general,
                primary,
                current_clipboard.binding.as_ref(),
            )?;
            preferences
                .disabled_shortcuts
                .retain(|action| is_general_window_action(*action) != general);
            if !general {
                sync_globals = true;
            }
            if preferences
                .shortcuts
                .conflicts_with_records(&current_records)
                || current_clipboard
                    .binding
                    .as_ref()
                    .is_some_and(|binding| current_records.conflicts(binding, None))
            {
                return Err("shortcut_clipboard_panel".into());
            }
            if !general && platform::capabilities().global_shortcuts {
                if let Some(binding) = preferences.global_binding(ShortcutAction::OpenTranslation) {
                    stage_bindings.push(crate::binding_shortcut(binding)?);
                }
                if platform::capabilities().screenshot_translation {
                    if let Some(binding) =
                        preferences.global_binding(ShortcutAction::ScreenshotTranslation)
                    {
                        stage_bindings.push(crate::binding_shortcut(binding)?);
                    }
                }
            }
            preferences
        }
    };

    let json =
        |value: Result<String, serde_json::Error>| value.map_err(|_| "storage_record".to_owned());
    let bindings_json = json(serde_json::to_string(&next_preferences.shortcuts))?;
    let disabled_json = json(serde_json::to_string(&next_preferences.disabled_shortcuts))?;
    let clipboard_json = next_clipboard
        .as_ref()
        .map(|value| json(serde_json::to_string(&value.binding)))
        .transpose()?;

    let staged = stage_global_shortcuts(&app, stage_bindings).await?;
    let saved = crate::clipboard_runtime::database(&app, move |db| {
        db.reset_shortcut_group(&bindings_json, &disabled_json, clipboard_json.as_deref())
    })
    .await;
    let published_clipboard = next_clipboard.clone();
    on_main(&app, move |app| {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        let state = app.state::<AppState>();
        if let Err(error) = saved {
            for shortcut in staged {
                let _ = app.global_shortcut().unregister(shortcut);
            }
            return Err(error);
        }
        nami::lock_or_recover(&state.registered_shortcuts).extend(staged);
        if let Some(clipboard) = next_clipboard {
            *nami::lock_or_recover(&state.clipboard_shortcut) = clipboard;
        }
        *nami::lock_or_recover(&state.translation_preferences) = next_preferences.clone();
        if sync_globals {
            crate::sync_global_shortcuts(&app);
        } else {
            crate::tray_menu::sync(&app);
        }
        publish_preferences(&app, &next_preferences)?;
        Ok(())
    })
    .await??;
    if published_clipboard.is_some() || sync_globals {
        emit_clipboard_binding_changed(&app);
    }
    Ok(())
}

#[tauri::command]
pub async fn translation_shortcut_capture(
    window: Webview,
    app: AppHandle,
    active: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    on_main(&app, move |app| {
        #[cfg(target_os = "macos")]
        crate::shortcut_capture::set_active(&app, active);
        #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
        crate::platform::set_shortcut_capture_active(active);
        app.state::<AppState>()
            .shortcuts_suspended
            .store(active, Ordering::SeqCst);
        crate::sync_global_shortcuts(&app);
        if !active {
            emit_clipboard_binding_changed(&app);
        }
        Ok(())
    })
    .await?
}

pub(crate) async fn set_shortcuts_disabled(
    app: &AppHandle,
    disabled: Option<bool>,
) -> Result<bool, String> {
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let next = disabled.unwrap_or_else(|| !state.shortcuts_disabled.load(Ordering::SeqCst));
    on_main(app, move |app| {
        app.state::<AppState>()
            .shortcuts_disabled
            .store(next, Ordering::SeqCst);
        crate::sync_global_shortcuts(&app);
        emit_clipboard_binding_changed(&app);
        for label in crate::ALL_WEBVIEWS {
            if let Some(view) = app.get_webview(label) {
                let _ = view.emit("shortcuts_disabled_changed", next);
            }
        }
        Ok::<_, String>(next)
    })
    .await?
}

#[tauri::command]
pub async fn shortcuts_disabled_set(
    window: Webview,
    app: AppHandle,
    disabled: bool,
) -> Result<bool, String> {
    authorize(&window, &["settings"])?;
    set_shortcuts_disabled(&app, Some(disabled)).await
}

#[tauri::command]
pub fn translation_language_settings_open(window: Webview) -> Result<(), String> {
    authorize(&window, crate::ALL_WEBVIEWS)?;
    platform::open_translation_language_settings()
}

#[tauri::command]
pub async fn translation_engine_set(
    window: Webview,
    app: AppHandle,
    engine: String,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !crate::translation::engine_available(&engine) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let mut preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    preferences.engine = engine.clone();
    store_preferences(&app, preferences.clone()).await?;
    *nami::lock_or_recover(&state.translation_preferences) = preferences;
    *nami::lock_or_recover(&state.translation_engine) = engine.clone();
    state.standalone_translation.bump_revision();
    state.clipboard_side_translation.bump_revision();
    for label in crate::ALL_WEBVIEWS {
        if let Some(view) = app.get_webview(label) {
            view.emit("translation_engine_changed", &engine)
                .map_err(|_| "event_emit")?;
        }
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum TranslationRunOutput {
    Complete(Box<crate::model::TranslationOutput>),
    Partial { partial: PartialTranslationView },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartialTranslationView {
    pub(super) id: String,
    pub(super) translations: Vec<String>,
    pub(super) source_language: String,
    pub(super) errors: Vec<Option<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) target_engines: Vec<String>,
}

pub(super) const MAX_TRANSLATION_SESSION_CACHE_ENTRIES: usize = 12;
pub(super) const MAX_TRANSLATION_SESSION_CACHE_BYTES: usize = 256 * 1024;
pub(super) const TRANSLATION_SESSION_CACHE_TTL: std::time::Duration =
    std::time::Duration::from_secs(15 * 60);
const TRANSLATION_CACHE_ENTRY_OVERHEAD: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct TranslationCacheKey {
    pub(super) engine: String,
    pub(super) requested_source: String,
    pub(super) target: String,
    pub(super) strategy_version: u32,
    pub(super) table_format: Option<crate::translation::TableFormat>,
    pub(super) text: String,
}

#[derive(Clone, Debug)]
pub(super) struct CachedTargetTranslation {
    pub(super) translated_text: String,
    pub(super) actual_engine: String,
    pub(super) resolved_source: String,
    pub(super) detections: Vec<nami::model::LanguageDetection>,
}

fn estimate_cache_entry_bytes(key: &TranslationCacheKey, value: &CachedTargetTranslation) -> usize {
    let detections_bytes: usize = value
        .detections
        .iter()
        .map(|item| 32 + item.raw_language.len() + item.language.len())
        .sum();
    TRANSLATION_CACHE_ENTRY_OVERHEAD
        + key.engine.len()
        + key.requested_source.len()
        + key.target.len()
        + key.text.len()
        + value.translated_text.len()
        + value.actual_engine.len()
        + value.resolved_source.len()
        + detections_bytes
}

#[derive(Default)]
pub(crate) struct TranslationSessionCache {
    pub(super) entries: std::collections::VecDeque<(
        TranslationCacheKey,
        CachedTargetTranslation,
        usize,
        std::time::Instant,
    )>,
    pub(super) total_bytes: usize,
}

impl TranslationSessionCache {
    pub(super) fn get(&mut self, key: &TranslationCacheKey) -> Option<CachedTargetTranslation> {
        self.get_at(key, std::time::Instant::now())
    }

    pub(super) fn get_at(
        &mut self,
        key: &TranslationCacheKey,
        now: std::time::Instant,
    ) -> Option<CachedTargetTranslation> {
        let pos = self
            .entries
            .iter()
            .position(|(existing, _, _, _)| existing == key)?;
        if self.entries[pos].3 <= now {
            if let Some((_, _, old_bytes, _)) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
            }
            return None;
        }
        let entry = self.entries.remove(pos)?;
        let value = entry.1.clone();
        self.entries.push_back(entry);
        Some(value)
    }

    pub(super) fn insert(&mut self, key: TranslationCacheKey, value: CachedTargetTranslation) {
        self.insert_at(key, value, std::time::Instant::now());
    }

    pub(super) fn insert_at(
        &mut self,
        key: TranslationCacheKey,
        value: CachedTargetTranslation,
        now: std::time::Instant,
    ) {
        let bytes = estimate_cache_entry_bytes(&key, &value);
        if bytes > MAX_TRANSLATION_SESSION_CACHE_BYTES {
            return;
        }
        self.prune_expired_at(now);
        if let Some(pos) = self
            .entries
            .iter()
            .position(|(existing, _, _, _)| existing == &key)
        {
            if let Some((_, _, old_bytes, _)) = self.entries.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
            }
        }
        while self.entries.len() >= MAX_TRANSLATION_SESSION_CACHE_ENTRIES
            || self.total_bytes.saturating_add(bytes) > MAX_TRANSLATION_SESSION_CACHE_BYTES
        {
            let Some((_, _, evicted_bytes, _)) = self.entries.pop_front() else {
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(evicted_bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries
            .push_back((key, value, bytes, now + TRANSLATION_SESSION_CACHE_TTL));
    }

    pub(crate) fn prune_expired(&mut self) -> usize {
        self.prune_expired_at(std::time::Instant::now())
    }

    pub(super) fn prune_expired_at(&mut self, now: std::time::Instant) -> usize {
        let mut removed = 0usize;
        let mut idx = 0usize;
        while idx < self.entries.len() {
            if self.entries[idx].3 <= now {
                if let Some((_, _, old_bytes, _)) = self.entries.remove(idx) {
                    self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
                    removed += 1;
                }
            } else {
                idx += 1;
            }
        }
        removed
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

fn cache_target_translation(
    cache: &mut TranslationSessionCache,
    requested_source: &str,
    target: &str,
    table_format: Option<crate::translation::TableFormat>,
    text: &str,
    entry: CachedTargetTranslation,
) {
    let make_key = |source: &str| TranslationCacheKey {
        engine: entry.actual_engine.clone(),
        requested_source: source.to_owned(),
        target: target.to_owned(),
        strategy_version: crate::translation::STRATEGY_VERSION,
        table_format,
        text: text.to_owned(),
    };
    let concrete_source = (requested_source == "auto"
        && !matches!(entry.resolved_source.as_str(), "" | "auto" | "und" | "mul"))
    .then(|| entry.resolved_source.clone());

    cache.insert(make_key(requested_source), entry.clone());
    if let Some(resolved) = concrete_source.as_deref() {
        cache.insert(make_key(resolved), entry);
    }
}

fn lookup_cached_target(
    cache: &mut TranslationSessionCache,
    engine: &str,
    source: &str,
    target: &str,
    table_format: Option<crate::translation::TableFormat>,
    text: &str,
    effective_auto_fallback: bool,
) -> Option<CachedTargetTranslation> {
    let target_owned = target.to_owned();
    let make_key = |candidate: &str| TranslationCacheKey {
        engine: candidate.to_owned(),
        requested_source: source.to_owned(),
        target: target_owned.clone(),
        strategy_version: crate::translation::STRATEGY_VERSION,
        table_format,
        text: text.to_owned(),
    };
    if let Some(hit) = cache.get(&make_key(engine)) {
        return Some(hit);
    }
    if !effective_auto_fallback {
        return None;
    }
    if crate::translation::validate_options(engine, source, std::slice::from_ref(&target_owned))
        .is_ok()
    {
        return None;
    }
    let primary = crate::translation::EngineId::parse(engine)?;
    let fallback = primary.fallback_chain().into_iter().find(|candidate| {
        let code = candidate.as_str();
        code != engine
            && crate::translation::validate_options(
                code,
                source,
                std::slice::from_ref(&target_owned),
            )
            .is_ok()
    })?;
    cache.get(&make_key(fallback.as_str()))
}

fn record_output_in_cache(
    cache: &mut TranslationSessionCache,
    output: &crate::model::TranslationOutput,
    errors: &[Option<String>],
    table_format: Option<crate::translation::TableFormat>,
) {
    for (index, target) in output.target_languages.iter().enumerate() {
        if errors.get(index).is_some_and(Option::is_some) {
            continue;
        }
        let Some(translated_text) = output
            .translations
            .get(index)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        let actual_engine = output
            .translation
            .target_engines
            .get(index)
            .unwrap_or(&output.translation.engine)
            .clone();
        cache_target_translation(
            cache,
            &output.translation.requested_source,
            target,
            table_format,
            &output.text,
            CachedTargetTranslation {
                translated_text: translated_text.clone(),
                actual_engine,
                resolved_source: output.source_language.clone(),
                detections: output.translation.detections.clone(),
            },
        );
    }
}

#[derive(Clone)]
pub(crate) struct PendingTranslation {
    pub(crate) output: crate::model::TranslationOutput,
    pub(super) errors: Vec<Option<String>>,
    pub(super) revision: u64,
    pub(crate) retrying: bool,
}

impl PendingTranslation {
    pub(super) fn copy_part(&self, part: &str) -> Option<&str> {
        let index = match part {
            "primary" => 0,
            "secondary" => 1,
            _ => return None,
        };
        if self.errors.get(index)?.is_some() {
            return None;
        }
        self.output
            .translations
            .get(index)
            .map(String::as_str)
            .filter(|text| !text.is_empty())
    }
}

pub(super) fn validate_table_translation_request(
    scope: nami::model::TranslationScope,
    reuse_target_index: Option<usize>,
    retry_id: Option<&str>,
    has_table: bool,
) -> Result<(), String> {
    if has_table
        && (scope != nami::model::TranslationScope::Clipboard
            || retry_id.is_some()
            || reuse_target_index.is_some())
    {
        return Err("invalid_argument".into());
    }
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn translation_run(
    window: Webview,
    app: AppHandle,
    text: String,
    source: String,
    targets: Vec<String>,
    scope: Option<nami::model::TranslationScope>,
    reuse_target_index: Option<usize>,
    retry_id: Option<String>,
    retry_engine: Option<String>,
    allow_fallback: Option<bool>,
    lane: Option<nami::model::TranslationLane>,
    skip_cache: Option<bool>,
    table: Option<crate::translation::TableTranslationInput>,
) -> Result<TranslationRunOutput, String> {
    authorize(&window, crate::FLOATING_WEBVIEWS)?;
    let lane = lane.unwrap_or_default();
    if retry_id.is_some()
        && (reuse_target_index.is_some() || lane != nami::model::TranslationLane::All)
    {
        return Err("invalid_argument".into());
    }
    let scope = scope.unwrap_or(nami::model::TranslationScope::Standalone);
    validate_table_translation_request(
        scope,
        reuse_target_index,
        retry_id.as_deref(),
        table.is_some(),
    )?;
    match scope {
        nami::model::TranslationScope::Standalone => authorize(&window, &["translation"])?,
        nami::model::TranslationScope::Clipboard => authorize(&window, crate::CLIPBOARD_WEBVIEWS)?,
    }
    run_translation(
        app,
        scope,
        text,
        source,
        targets,
        reuse_target_index,
        retry_id,
        retry_engine,
        allow_fallback,
        lane,
        skip_cache.unwrap_or(false),
        table,
    )
    .await
}

#[cfg(test)]
pub(super) fn reserve_translation(
    counter: &std::sync::atomic::AtomicU64,
    expected: Option<u64>,
) -> Result<u64, String> {
    match expected {
        Some(revision) => counter
            .compare_exchange(revision, revision + 1, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| revision + 1)
            .map_err(|_| "cancelled".into()),
        None => Ok(counter.fetch_add(1, Ordering::SeqCst) + 1),
    }
}

struct RetryDraftGuard<'a> {
    slot: &'a crate::TranslationSlot,
    revision: u64,
    armed: bool,
}

impl<'a> RetryDraftGuard<'a> {
    fn new(slot: &'a crate::TranslationSlot, revision: u64) -> Self {
        Self {
            slot,
            revision,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RetryDraftGuard<'_> {
    fn drop(&mut self) {
        if !self.armed || self.slot.revision() != self.revision {
            return;
        }
        let mut pending = nami::lock_or_recover(&self.slot.pending);
        if self.slot.revision() == self.revision {
            if let Some(draft) = pending
                .as_mut()
                .filter(|draft| draft.revision == self.revision)
            {
                draft.retrying = false;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_translation(
    app: AppHandle,
    scope: nami::model::TranslationScope,
    text: String,
    source: String,
    targets: Vec<String>,
    reuse_target_index: Option<usize>,
    retry_id: Option<String>,
    retry_engine: Option<String>,
    allow_fallback: Option<bool>,
    lane: nami::model::TranslationLane,
    skip_cache: bool,
    table: Option<crate::translation::TableTranslationInput>,
) -> Result<TranslationRunOutput, String> {
    crate::translation::validate_text(&text)?;
    let table_format = table
        .as_ref()
        .map(crate::translation::validate_table_input)
        .transpose()?
        .map(|layout| layout.format);
    let table = table.map(std::sync::Arc::new);
    #[cfg(feature = "ui-tests")]
    let local_fixture = if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
        if app.config().identifier != "dev.local.nami.ui-tests" {
            return Err("translation_network_disabled_in_tests".into());
        }
        match std::env::var("NAMI_UI_TEST_CASE").as_deref() {
            Ok(
                "translation-controls"
                | "translation-partial"
                | "clipboard-translate-shortcut"
                | "clipboard-translate",
            ) => true,
            // Only the explicit on-device engine may run outside the synthetic fixture.
            Ok("apple-translate") if retry_engine.as_deref() == Some("apple") => false,
            _ => return Err("translation_network_disabled_in_tests".into()),
        }
    } else {
        false
    };
    let state = app.state::<AppState>();
    let slot = state.translation_slot(scope);
    let preferences = nami::lock_or_recover(&state.translation_preferences).clone();
    let effective_auto_fallback = allow_fallback.unwrap_or(preferences.auto_fallback);
    run_translation_with_slot(
        slot,
        &preferences,
        text,
        source,
        targets,
        reuse_target_index,
        retry_id,
        retry_engine,
        allow_fallback,
        lane,
        skip_cache,
        table_format,
        |run_engine, run_targets, is_fallback, text_owned, source_owned, batch_deadline| {
            let table_owned = table.clone();
            async move {
                #[cfg(feature = "ui-tests")]
                if local_fixture {
                    if is_fallback {
                        return Err("Synthetic service unavailable".into());
                    }
                    return partial_translation_fixture(&run_engine, &text_owned, &run_targets)
                        .await;
                }
                #[cfg(not(feature = "ui-tests"))]
                let _ = is_fallback;
                let retry_limit = if effective_auto_fallback {
                    0
                } else {
                    crate::translation::TRANSLATION_RETRY_LIMIT
                };
                crate::translation::translate_with_policy_and_table(
                    &run_engine,
                    &text_owned,
                    &source_owned,
                    &run_targets,
                    batch_deadline,
                    retry_limit,
                    table_owned.as_deref(),
                )
                .await
            }
        },
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_translation_with_slot<F, Fut>(
    slot: &crate::TranslationSlot,
    preferences: &crate::translation::Preferences,
    text: String,
    source: String,
    targets: Vec<String>,
    reuse_target_index: Option<usize>,
    retry_id: Option<String>,
    retry_engine: Option<String>,
    allow_fallback: Option<bool>,
    lane: nami::model::TranslationLane,
    skip_cache: bool,
    table_format: Option<crate::translation::TableFormat>,
    mut translate_batch: F,
) -> Result<TranslationRunOutput, String>
where
    F: FnMut(String, Vec<String>, bool, String, String, tokio::time::Instant) -> Fut,
    Fut: std::future::Future<Output = Result<crate::translation::TranslationResult, String>>,
{
    let effective_auto_fallback = allow_fallback.unwrap_or(preferences.auto_fallback);
    let (engine, ticket, retried, previous_completed) = {
        let mut pending = nami::lock_or_recover(&slot.pending);
        let completed = nami::lock_or_recover(&slot.completed).clone();
        let (engine, ticket, draft) = if let Some(id) = retry_id.as_deref() {
            if lane != nami::model::TranslationLane::All {
                return Err("invalid_argument".into());
            }
            let draft = pending
                .as_mut()
                .filter(|draft| {
                    let record = &draft.output;
                    !draft.retrying
                        && record.id == id
                        && record.text == text
                        && record.target_languages == targets
                        && record.translation.requested_source == source
                })
                .ok_or("invalid_argument")?;
            let engine = retry_engine.unwrap_or_else(|| draft.output.translation.engine.clone());
            let missing = targets
                .iter()
                .zip(&draft.errors)
                .filter_map(|(target, error)| error.as_ref().map(|_| target.clone()))
                .collect::<Vec<_>>();
            crate::translation::validate_options_with_fallback(
                &engine,
                &source,
                &missing,
                effective_auto_fallback,
            )?;
            let ticket = slot.reserve_lane(lane, Some(draft.revision))?;
            draft.revision = ticket.epoch;
            draft.retrying = true;
            (engine, ticket, Some(draft.clone()))
        } else {
            let engine = retry_engine.unwrap_or_else(|| preferences.engine.clone());
            crate::translation::validate_options_with_fallback(
                &engine,
                &source,
                &targets,
                effective_auto_fallback,
            )?;
            let ticket = slot.reserve_lane(lane, None)?;
            if lane == nami::model::TranslationLane::All {
                pending.take();
            }
            (engine, ticket, None)
        };
        (engine, ticket, draft, completed)
    };
    let mut retry_guard = retried
        .as_ref()
        .map(|_| RetryDraftGuard::new(slot, ticket.epoch));
    let previous = retried
        .as_ref()
        .map(|draft| &draft.output)
        .or(previous_completed.as_ref());
    let retained: Vec<Option<CachedTargetTranslation>> = if let Some(draft) = &retried {
        draft
            .output
            .translations
            .iter()
            .enumerate()
            .zip(&draft.errors)
            .map(|((index, translated_text), error)| {
                error.is_none().then(|| CachedTargetTranslation {
                    translated_text: translated_text.clone(),
                    actual_engine: draft
                        .output
                        .translation
                        .target_engines
                        .get(index)
                        .unwrap_or(&draft.output.translation.engine)
                        .clone(),
                    resolved_source: draft.output.source_language.clone(),
                    detections: draft.output.translation.detections.clone(),
                })
            })
            .collect()
    } else if skip_cache {
        vec![None; targets.len()]
    } else {
        let fallback_reusable =
            if lane == nami::model::TranslationLane::All && table_format.is_none() {
                crate::translation::reusable_results(
                    &engine,
                    &text,
                    &source,
                    &targets,
                    previous,
                    reuse_target_index,
                )
            } else {
                vec![None; targets.len()]
            };
        let mut cache = nami::lock_or_recover(&slot.cache);
        targets
            .iter()
            .enumerate()
            .zip(fallback_reusable)
            .map(|((index, target), direct)| {
                if let Some(hit) = lookup_cached_target(
                    &mut cache,
                    &engine,
                    &source,
                    target,
                    table_format,
                    &text,
                    effective_auto_fallback,
                ) {
                    return Some(hit);
                }
                direct.map(|translated_text| {
                    let metadata = previous.map(|record| &record.translation);
                    CachedTargetTranslation {
                        translated_text,
                        actual_engine: metadata
                            .and_then(|meta| meta.target_engines.get(index).or(Some(&meta.engine)))
                            .cloned()
                            .unwrap_or_else(|| engine.clone()),
                        resolved_source: previous
                            .map(|record| record.source_language.clone())
                            .unwrap_or_else(|| source.clone()),
                        detections: metadata
                            .map(|meta| meta.detections.clone())
                            .unwrap_or_default(),
                    }
                })
            })
            .collect()
    };
    let missing: Vec<String> = targets
        .iter()
        .zip(&retained)
        .filter(|(_, result)| result.is_none())
        .map(|(target, _)| target.clone())
        .collect();
    let batch = if missing.is_empty() {
        crate::translation::ResolvedTranslationBatch {
            translations: Vec::new(),
            errors: Vec::new(),
            engines: Vec::new(),
            source_language: source.clone(),
            detections: Vec::new(),
        }
    } else {
        let text_ref = &text;
        let source_ref = &source;
        let primary_engine = engine.as_str();
        crate::translation::translate_with_fallback(
            primary_engine,
            source_ref,
            &missing,
            effective_auto_fallback,
            |run_engine, run_targets| {
                let run_engine = run_engine.to_string();
                let is_fallback = run_engine != primary_engine;
                let run_targets = run_targets.to_vec();
                let text_owned = text_ref.clone();
                let source_owned = source_ref.clone();
                let engine_deadline = tokio::time::Instant::now()
                    + crate::translation::budget_for_engine(&run_engine);
                let request = translate_batch(
                    run_engine,
                    run_targets,
                    is_fallback,
                    text_owned,
                    source_owned,
                    engine_deadline,
                );
                async move {
                    tokio::pin!(request);
                    loop {
                        let notified = slot.revision_notify.notified();
                        tokio::pin!(notified);
                        notified.as_mut().enable();
                        if !slot.is_active(ticket) {
                            return Err("cancelled".into());
                        }
                        tokio::select! {
                            biased;
                            _ = &mut notified => {
                                if !slot.is_active(ticket) {
                                    return Err("cancelled".into());
                                }
                            }
                            result = &mut request => break result,
                        }
                    }
                }
            },
        )
        .await?
    };
    let retained_detection = retained.first().and_then(Option::as_ref).or_else(|| {
        (missing.is_empty() || batch.errors.iter().all(Option::is_some))
            .then(|| retained.iter().flatten().next())
            .flatten()
    });
    let detections = if let Some(hit) = retained_detection {
        hit.detections.clone()
    } else {
        batch.detections
    };
    let resolved_source = if let Some(hit) = retained_detection {
        hit.resolved_source.clone()
    } else {
        batch.source_language
    };
    let mut fresh_engines = batch.engines.into_iter();
    let mut target_engines = retained
        .iter()
        .map(|result| {
            if let Some(hit) = result {
                hit.actual_engine.clone()
            } else {
                fresh_engines.next().unwrap_or_else(|| engine.clone())
            }
        })
        .collect::<Vec<_>>();
    let partial_target_engines = target_engines.clone();
    let effective_engine = if let Some(first) = target_engines.first() {
        if target_engines
            .iter()
            .all(|target_engine| target_engine == first)
        {
            let uniform = first.clone();
            target_engines.clear();
            uniform
        } else {
            engine.clone()
        }
    } else {
        engine.clone()
    };
    let mut fresh = batch.translations.into_iter().zip(batch.errors);
    let (translated, errors): (Vec<String>, Vec<Option<String>>) = retained
        .into_iter()
        .map(|cached| {
            if let Some(hit) = cached {
                Ok((hit.translated_text, None))
            } else {
                fresh.next().ok_or("translation_result")
            }
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .unzip();
    let output = crate::model::TranslationOutput {
        id: uuid::Uuid::new_v4().to_string(),
        text,
        source_language: resolved_source,
        translation: crate::model::TranslationMetadata {
            requested_source: source,
            engine: effective_engine,
            target_engines,
            strategy_version: crate::translation::STRATEGY_VERSION,
            detections,
        },
        target_languages: targets,
        translations: translated,
    };
    if let Some(error) = errors.iter().flatten().next() {
        if errors.iter().all(Option::is_some) {
            return Err(error.clone());
        }
        if !slot.is_active(ticket) {
            return Err("cancelled".into());
        }
        {
            let mut cache = nami::lock_or_recover(&slot.cache);
            record_output_in_cache(&mut cache, &output, &errors, table_format);
        }
        let partial = PartialTranslationView {
            id: output.id.clone(),
            translations: output.translations.clone(),
            source_language: output.source_language.clone(),
            errors: errors.clone(),
            target_engines: partial_target_engines,
        };
        if lane == nami::model::TranslationLane::All && table_format.is_none() {
            let mut pending = nami::lock_or_recover(&slot.pending);
            if !slot.is_active(ticket) {
                return Err("cancelled".into());
            }
            *pending = Some(PendingTranslation {
                output,
                errors,
                revision: ticket.epoch,
                retrying: false,
            });
        }
        if let Some(mut guard) = retry_guard.take() {
            guard.disarm();
        }
        return Ok(TranslationRunOutput::Partial { partial });
    }
    if lane == nami::model::TranslationLane::All {
        let mut pending = nami::lock_or_recover(&slot.pending);
        if !slot.is_active(ticket) {
            return Err("cancelled".into());
        }
        pending.take();
        if table_format.is_none() {
            *nami::lock_or_recover(&slot.completed) = Some(output.clone());
        } else {
            nami::lock_or_recover(&slot.completed).take();
        }
        {
            let mut cache = nami::lock_or_recover(&slot.cache);
            record_output_in_cache(&mut cache, &output, &errors, table_format);
        }
        if let Some(mut guard) = retry_guard.take() {
            guard.disarm();
        }
    } else {
        if !slot.is_active(ticket) {
            return Err("cancelled".into());
        }
        let mut cache = nami::lock_or_recover(&slot.cache);
        record_output_in_cache(&mut cache, &output, &errors, table_format);
    }
    Ok(TranslationRunOutput::Complete(Box::new(output)))
}

#[cfg(feature = "ui-tests")]
async fn partial_translation_fixture(
    engine: &str,
    text: &str,
    targets: &[String],
) -> Result<crate::translation::TranslationResult, String> {
    let failed = match text {
        "Synthetic split primary" | "Synthetic held retry" => Some("ja"),
        "Synthetic split secondary" => Some("en"),
        "Synthetic split total failure" | "Synthetic clipboard Command-T" => None,
        _ => return Err("unexpected_fixture_request".into()),
    };
    if targets.len() == 1 && failed.is_some() {
        if failed != targets.first().map(String::as_str) {
            return Err("retry_requested_wrong_column".into());
        }
        if text == "Synthetic held retry" {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    let (translations, errors) = targets
        .iter()
        .map(|target| {
            if engine == "edge"
                && (text == "Synthetic split total failure"
                    || (targets.len() == 2 && Some(target.as_str()) == failed))
            {
                (String::new(), Some("Synthetic service unavailable".into()))
            } else {
                (
                    format!(
                        "Synthetic {}translation {target}",
                        if engine == "google" { "Google " } else { "" }
                    ),
                    None,
                )
            }
        })
        .unzip();
    Ok(crate::translation::TranslationResult {
        translations,
        errors,
        source_language: "en".into(),
        detections: Vec::new(),
    })
}
