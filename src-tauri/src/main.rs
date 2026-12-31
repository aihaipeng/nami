#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard_detail;
mod clipboard_preferences;
mod clipboard_runtime;
mod clipboard_text;
mod commands;
mod link_preview;
mod media;
#[cfg(all(feature = "ui-tests", feature = "portable-ui"))]
mod portable_ui_tests;
#[cfg(target_os = "macos")]
mod shortcut_capture;
use nami::{
    clipboard::RecordingTypes,
    database, model,
    shortcuts::{self, KeyBinding},
    translation,
};
mod platform;
mod selection;
mod tray_menu;
mod updater;
mod wallpaper;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod windows;
#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
#[path = "portable_windows.rs"]
mod windows;
mod windows_common;

pub(crate) use nami::is_allowed_app_navigation;

use model::{TranslationOutput, TranslationScope, WindowState};
use serde::Serialize;
use std::str::FromStr;
use std::sync::{
    atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering},
    Mutex,
};
use tauri::{menu::MenuItem, tray::TrayIconBuilder, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

mod records_runtime;

pub(crate) const ALL_WEBVIEWS: &[&str] =
    &["translation", "clipboard", "clipboard-detail", "settings"];
pub(crate) const CLIPBOARD_WEBVIEWS: &[&str] = &["clipboard", "clipboard-detail"];
pub(crate) const FLOATING_WEBVIEWS: &[&str] = &["translation", "clipboard", "clipboard-detail"];

#[derive(Default)]
pub(crate) struct PendingWindowAnchors {
    clipboard: Option<(model::WindowPositionMode, model::PlacementAnchor)>,
    translation: Option<(model::WindowPositionMode, model::PlacementAnchor)>,
}

impl PendingWindowAnchors {
    fn slot_mut(
        &mut self,
        kind: model::WindowKind,
    ) -> &mut Option<(model::WindowPositionMode, model::PlacementAnchor)> {
        match kind {
            model::WindowKind::Clipboard => &mut self.clipboard,
            model::WindowKind::Translation => &mut self.translation,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn take(
        &mut self,
        kind: model::WindowKind,
        expected_mode: model::WindowPositionMode,
    ) -> Option<model::PlacementAnchor> {
        self.slot_mut(kind)
            .take()
            .and_then(|(captured_mode, anchor)| (captured_mode == expected_mode).then_some(anchor))
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardTranslationContext {
    pub record_id: String,
    pub text: String,
    pub source_app: Option<serde_json::Value>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LaneTicket {
    pub(crate) lane: model::TranslationLane,
    pub(crate) epoch: u64,
    pub(crate) lane_revision: u64,
}

#[derive(Default)]
pub(crate) struct TranslationSlot {
    pub(crate) revision: AtomicU64,
    pub(crate) primary_revision: AtomicU64,
    pub(crate) secondary_revision: AtomicU64,
    pub(crate) pending: Mutex<Option<commands::PendingTranslation>>,
    pub(crate) completed: Mutex<Option<TranslationOutput>>,
    pub(crate) cache: Mutex<commands::TranslationSessionCache>,
    pub(crate) revision_notify: tokio::sync::Notify,
}

impl TranslationSlot {
    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    fn lane_counter(&self, lane: model::TranslationLane) -> Option<&AtomicU64> {
        match lane {
            model::TranslationLane::All => None,
            model::TranslationLane::Primary => Some(&self.primary_revision),
            model::TranslationLane::Secondary => Some(&self.secondary_revision),
        }
    }

    pub(crate) fn reserve_lane(
        &self,
        lane: model::TranslationLane,
        expected: Option<u64>,
    ) -> Result<LaneTicket, String> {
        let ticket = if let Some(counter) = self.lane_counter(lane) {
            let epoch = self.revision.load(Ordering::SeqCst);
            let lane_revision = counter.fetch_add(1, Ordering::SeqCst) + 1;
            LaneTicket {
                lane,
                epoch,
                lane_revision,
            }
        } else {
            let next = match expected {
                Some(revision) => self
                    .revision
                    .compare_exchange(revision, revision + 1, Ordering::SeqCst, Ordering::SeqCst)
                    .map(|_| revision + 1)
                    .map_err(|_| "cancelled".to_owned()),
                None => Ok(self.revision.fetch_add(1, Ordering::SeqCst) + 1),
            }?;
            LaneTicket {
                lane,
                epoch: next,
                lane_revision: next,
            }
        };
        self.revision_notify.notify_waiters();
        Ok(ticket)
    }

    pub(crate) fn is_active(&self, ticket: LaneTicket) -> bool {
        if self.revision.load(Ordering::SeqCst) != ticket.epoch {
            return false;
        }
        self.lane_counter(ticket.lane)
            .is_none_or(|counter| counter.load(Ordering::SeqCst) == ticket.lane_revision)
    }

    pub(crate) fn bump_revision(&self) -> u64 {
        let next = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        nami::lock_or_recover(&self.pending).take();
        self.revision_notify.notify_waiters();
        next
    }

    pub(crate) fn bump_lane(&self, lane: model::TranslationLane) {
        if let Some(counter) = self.lane_counter(lane) {
            counter.fetch_add(1, Ordering::SeqCst);
            self.revision_notify.notify_waiters();
        } else {
            self.bump_revision();
        }
    }

    pub(crate) fn clear(&self) {
        self.bump_revision();
        nami::lock_or_recover(&self.completed).take();
        nami::lock_or_recover(&self.cache).clear();
    }
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
#[derive(Default)]
struct IdleTaskSlot {
    generation: AtomicU64,
    task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
impl IdleTaskSlot {
    fn cancel(&self) -> u64 {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(handle) = nami::lock_or_recover(&self.task).take() {
            handle.abort();
        }
        generation
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation
    }

    fn install(&self, generation: u64, handle: tauri::async_runtime::JoinHandle<()>) {
        let mut slot = nami::lock_or_recover(&self.task);
        if self.is_current(generation) {
            if let Some(previous) = slot.replace(handle) {
                previous.abort();
            }
        } else {
            handle.abort();
        }
    }
}

pub struct AppState {
    records_dirty: AtomicBool,
    records_editor_view: Mutex<Option<String>>,
    records_navigation: Mutex<Option<records_runtime::PendingNavigation>>,
    clipboard_enabled: AtomicBool,
    clipboard_options: Mutex<clipboard_preferences::ClipboardOptions>,
    clipboard_recording_menu: Mutex<Option<MenuItem<tauri::Wry>>>,
    tray_menu: Mutex<Option<tray_menu::TrayMenu>>,
    pending_settings_page: Mutex<Option<String>>,
    settings_ready: AtomicBool,
    settings_pending_show: AtomicBool,
    settings_show_generation: AtomicU64,
    clipboard_ready: AtomicBool,
    clipboard_pending_show: AtomicBool,
    clipboard_show_generation: AtomicU64,
    clipboard_detail_ready_seen: AtomicBool,
    clipboard_detail_pending_reveal_rev: AtomicU64,
    settings_closing: AtomicBool,
    settings_close_generation: AtomicU64,
    settings_destroying: AtomicBool,
    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    settings_wk_view: std::sync::atomic::AtomicUsize,
    settings_reopen_pending: AtomicBool,
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    clipboard_destroying: AtomicBool,
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    clipboard_reopen_pending: AtomicBool,
    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    clipboard_detail_destroying: AtomicBool,
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    translation_destroying: AtomicBool,
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    translation_reopen_pending: AtomicBool,
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    hide_reclaim: IdleTaskSlot,
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    translation_idle: IdleTaskSlot,
    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    detail_idle: IdleTaskSlot,
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    deep_sleep: IdleTaskSlot,
    clipboard_recording_types: Mutex<RecordingTypes>,
    clipboard_shortcut: Mutex<ClipboardShortcut>,
    clipboard_version: AtomicI64,
    clipboard_revision: AtomicU64,
    cache_cleanup_revision: AtomicU64,
    cache_cleanup_dirty: AtomicBool,
    storage_usage_cache: clipboard_preferences::StorageUsageCache,
    deferred_delete_cleanup: clipboard_preferences::DeferredDeleteCleanup,
    clipboard_dragging: AtomicBool,
    capture_suspend: clipboard_runtime::CaptureSuspendGate,
    clipboard_writes: tokio::sync::Mutex<()>,
    verified_image_cache: std::sync::Arc<clipboard_detail::VerifiedImageCache>,
    link_preview: link_preview::LinkPreviewRuntime,
    // The lock admits one Vision job before loading its image, for QR, OCR and indexing.
    vision_work: std::sync::Arc<tokio::sync::Mutex<()>>,
    image_text_operation: AtomicU64,
    image_index_epoch: AtomicU64,
    enlarged_preview_operation: AtomicU64,
    enlarged_preview_host: std::sync::atomic::AtomicU8,
    image_index_jobs: Mutex<clipboard_text::IndexJobs>,
    clipboard_translation: Mutex<Option<ClipboardTranslationContext>>,
    bookmark_groups: Mutex<Vec<nami::clipboard::BookmarkGroup>>,
    database: Mutex<Option<database::HistoryDatabase>>,
    read_database: Mutex<Option<database::HistoryDatabase>>,
    storage_error: Mutex<Option<String>>,
    windows: Mutex<WindowState>,
    window_position_mode: Mutex<model::WindowPositionMode>,
    pending_window_anchor: Mutex<PendingWindowAnchors>,
    window_position_memory: Mutex<model::WindowPositionMemory>,
    locale: Mutex<String>,
    show_in_menu_bar: AtomicBool,
    menu_bar_icon: Mutex<model::MenuBarIcon>,
    show_recent_copy_in_menu_bar: AtomicBool,
    onboarding_completed: AtomicBool,
    tray_title_generation: AtomicU64,
    appearance: Mutex<model::AppearanceMode>,
    theme: Mutex<nami::theme::ThemeId>,
    theme_opacities: Mutex<std::collections::BTreeMap<String, u8>>,
    wallpapers: Mutex<Vec<wallpaper::WallpaperItem>>,
    active_wallpaper_id: Mutex<Option<String>>,
    staged_wallpaper: Mutex<Option<wallpaper::StagedWallpaper>>,
    settings_wallpaper_drop_active: AtomicBool,
    wallpaper_drop_generation: AtomicU64,
    window_opacity: std::sync::atomic::AtomicU8,
    shortcut_errors: Mutex<Vec<String>>,
    target: Mutex<Option<platform::Target>>,
    operation: AtomicU64,
    standalone_translation: TranslationSlot,
    clipboard_side_translation: TranslationSlot,
    translation_engine: Mutex<String>,
    translation_preferences: Mutex<translation::Preferences>,
    shortcuts_suspended: AtomicBool,
    shortcuts_disabled: AtomicBool,
    shortcut_writes: tokio::sync::Mutex<()>,
    registered_shortcuts: Mutex<Vec<Shortcut>>,
    selection: Mutex<Option<selection::SelectionContext>>,
    selection_presentation: Mutex<Option<u64>>,
    selection_target: Mutex<Option<platform::Target>>,
    selection_revision: AtomicU64,
    selection_busy: AtomicBool,
    selection_copy_busy: AtomicBool,
    selection_origin: Mutex<Option<selection::SelectionOrigin>>,
    translation_screenshot: Mutex<Option<selection::ScreenshotSession>>,
    screenshot_busy: AtomicBool,
    storage_task_active: AtomicUsize,
    quit_cleanup_done: AtomicBool,
    last_heavy_retention_sweep: Mutex<Option<std::time::Instant>>,
}

impl AppState {
    pub(crate) fn window_position_mode_for(
        &self,
        kind: model::WindowKind,
    ) -> model::WindowPositionMode {
        match kind {
            model::WindowKind::Clipboard => *nami::lock_or_recover(&self.window_position_mode),
            model::WindowKind::Translation => {
                nami::lock_or_recover(&self.translation_preferences).window_position_mode
            }
        }
    }

    pub(crate) fn capture_pending_window_anchor(
        &self,
        app: &tauri::AppHandle,
        kind: model::WindowKind,
        overwrite_same: bool,
    ) {
        let mode = self.window_position_mode_for(kind);
        if mode == model::WindowPositionMode::LastPosition {
            return;
        }
        let label = match kind {
            model::WindowKind::Clipboard => "clipboard",
            model::WindowKind::Translation => "translation",
        };
        let visible = app
            .get_window(label)
            .and_then(|window| window.is_visible().ok())
            == Some(true);
        if visible {
            return;
        }
        let mut anchors = nami::lock_or_recover(&self.pending_window_anchor);
        let slot = anchors.slot_mut(kind);
        if !overwrite_same
            && slot
                .as_ref()
                .is_some_and(|(captured_mode, _)| *captured_mode == mode)
        {
            return;
        }
        *slot = platform::capture_window_anchor(mode).map(|anchor| (mode, anchor));
    }
}

pub(crate) struct StorageTaskGuard(tauri::AppHandle);

impl StorageTaskGuard {
    pub(crate) fn new(app: &tauri::AppHandle) -> Self {
        app.state::<AppState>()
            .storage_task_active
            .fetch_add(1, Ordering::SeqCst);
        Self(app.clone())
    }
}

impl Drop for StorageTaskGuard {
    fn drop(&mut self) {
        self.0
            .state::<AppState>()
            .storage_task_active
            .fetch_sub(1, Ordering::SeqCst);
    }
}

impl AppState {
    pub(crate) fn translation_slot(&self, scope: TranslationScope) -> &TranslationSlot {
        match scope {
            TranslationScope::Standalone => &self.standalone_translation,
            TranslationScope::Clipboard => &self.clipboard_side_translation,
        }
    }

    pub(crate) fn settings_can_present(&self) -> bool {
        !self.settings_destroying.load(Ordering::SeqCst)
            && !self.settings_closing.load(Ordering::SeqCst)
    }

    pub(crate) fn reset_settings_presentation(&self) {
        self.settings_ready.store(false, Ordering::SeqCst);
        self.settings_pending_show.store(false, Ordering::SeqCst);
        self.settings_show_generation.fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) fn clipboard_can_present(&self) -> bool {
        #[cfg(all(
            any(target_os = "macos", target_os = "windows"),
            not(feature = "portable-ui")
        ))]
        if self.clipboard_destroying.load(Ordering::SeqCst) {
            return false;
        }
        nami::lock_or_recover(&self.windows).clipboard_visible
    }

    pub(crate) fn reset_clipboard_presentation(&self) {
        self.clipboard_ready.store(false, Ordering::SeqCst);
        self.clipboard_pending_show.store(false, Ordering::SeqCst);
        self.clipboard_show_generation
            .fetch_add(1, Ordering::SeqCst);
        self.reset_clipboard_detail_presentation();
    }

    pub(crate) fn cancel_clipboard_pending_show(&self) {
        self.clipboard_pending_show.store(false, Ordering::SeqCst);
        self.clipboard_show_generation
            .fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) fn reset_clipboard_detail_presentation(&self) {
        self.clipboard_detail_ready_seen
            .store(false, Ordering::SeqCst);
        self.clipboard_detail_pending_reveal_rev
            .store(0, Ordering::SeqCst);
    }

    pub(crate) fn cancel_clipboard_detail_pending_reveal(&self) -> bool {
        self.clipboard_detail_pending_reveal_rev
            .swap(0, Ordering::SeqCst)
            != 0
    }
}

impl Default for AppState {
    fn default() -> Self {
        let mut windows = WindowState::default();
        #[cfg(feature = "ui-tests")]
        let load_saved_sizes = std::env::var_os("NAMI_UI_TEST_REPORT").is_none();
        #[cfg(not(feature = "ui-tests"))]
        let load_saved_sizes = true;
        if load_saved_sizes {
            windows.apply_saved_window_sizes(platform::saved_window_sizes());
        }
        let initial_menu_bar_icon = model::MenuBarIcon::Default;
        Self {
            records_dirty: AtomicBool::new(false),
            records_editor_view: Mutex::new(None),
            records_navigation: Mutex::new(None),
            clipboard_enabled: AtomicBool::new(false),
            clipboard_options: Mutex::new(clipboard_preferences::ClipboardOptions::default()),
            clipboard_recording_menu: Mutex::new(None),
            tray_menu: Mutex::new(None),
            pending_settings_page: Mutex::new(None),
            settings_ready: AtomicBool::new(false),
            settings_pending_show: AtomicBool::new(false),
            settings_show_generation: AtomicU64::new(0),
            clipboard_ready: AtomicBool::new(false),
            clipboard_pending_show: AtomicBool::new(false),
            clipboard_show_generation: AtomicU64::new(0),
            clipboard_detail_ready_seen: AtomicBool::new(false),
            clipboard_detail_pending_reveal_rev: AtomicU64::new(0),
            settings_closing: AtomicBool::new(false),
            settings_close_generation: AtomicU64::new(0),
            settings_destroying: AtomicBool::new(false),
            #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
            settings_wk_view: std::sync::atomic::AtomicUsize::new(0),
            settings_reopen_pending: AtomicBool::new(false),
            #[cfg(all(
                any(target_os = "macos", target_os = "windows"),
                not(feature = "portable-ui")
            ))]
            clipboard_destroying: AtomicBool::new(false),
            #[cfg(all(
                any(target_os = "macos", target_os = "windows"),
                not(feature = "portable-ui")
            ))]
            clipboard_reopen_pending: AtomicBool::new(false),
            #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
            clipboard_detail_destroying: AtomicBool::new(false),
            #[cfg(all(
                any(target_os = "macos", target_os = "windows"),
                not(feature = "portable-ui")
            ))]
            translation_destroying: AtomicBool::new(false),
            #[cfg(all(
                any(target_os = "macos", target_os = "windows"),
                not(feature = "portable-ui")
            ))]
            translation_reopen_pending: AtomicBool::new(false),
            #[cfg(all(
                any(target_os = "macos", target_os = "windows"),
                not(feature = "portable-ui")
            ))]
            hide_reclaim: IdleTaskSlot::default(),
            #[cfg(all(
                any(target_os = "macos", target_os = "windows"),
                not(feature = "portable-ui")
            ))]
            translation_idle: IdleTaskSlot::default(),
            #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
            detail_idle: IdleTaskSlot::default(),
            #[cfg(all(
                any(target_os = "macos", target_os = "windows"),
                not(feature = "portable-ui")
            ))]
            deep_sleep: IdleTaskSlot::default(),
            clipboard_recording_types: Mutex::new(RecordingTypes::default()),
            clipboard_shortcut: Mutex::new(ClipboardShortcut {
                binding: Some(shortcuts::clipboard_binding()),
                enabled: true,
            }),
            clipboard_version: AtomicI64::new(-1),
            clipboard_revision: AtomicU64::new(0),
            cache_cleanup_revision: AtomicU64::new(u64::MAX),
            cache_cleanup_dirty: AtomicBool::new(true),
            storage_usage_cache: clipboard_preferences::StorageUsageCache::default(),
            deferred_delete_cleanup: clipboard_preferences::DeferredDeleteCleanup::default(),
            clipboard_dragging: AtomicBool::new(false),
            capture_suspend: clipboard_runtime::CaptureSuspendGate::default(),
            clipboard_writes: tokio::sync::Mutex::new(()),
            verified_image_cache: std::sync::Arc::new(
                clipboard_detail::VerifiedImageCache::default(),
            ),
            link_preview: link_preview::LinkPreviewRuntime::default(),
            vision_work: Default::default(),
            image_text_operation: AtomicU64::new(0),
            image_index_epoch: AtomicU64::new(0),
            enlarged_preview_operation: AtomicU64::new(0),
            enlarged_preview_host: std::sync::atomic::AtomicU8::new(0),
            image_index_jobs: Mutex::default(),
            clipboard_translation: Mutex::new(None),
            bookmark_groups: Mutex::new(Vec::new()),
            database: Mutex::new(None),
            read_database: Mutex::new(None),
            storage_error: Mutex::new(None),
            windows: Mutex::new(windows),
            window_position_mode: Mutex::new(model::WindowPositionMode::default()),
            pending_window_anchor: Mutex::new(PendingWindowAnchors::default()),
            window_position_memory: Mutex::new(model::WindowPositionMemory::default()),
            locale: Mutex::new("en".into()),
            show_in_menu_bar: AtomicBool::new(initial_menu_bar_icon.is_visible()),
            menu_bar_icon: Mutex::new(initial_menu_bar_icon),
            show_recent_copy_in_menu_bar: AtomicBool::new(false),
            onboarding_completed: AtomicBool::new(true),
            tray_title_generation: AtomicU64::new(0),
            appearance: Mutex::new(model::AppearanceMode::default()),
            theme: Mutex::new(nami::theme::ThemeId::default()),
            theme_opacities: Mutex::new(std::collections::BTreeMap::new()),
            wallpapers: Mutex::new(Vec::new()),
            active_wallpaper_id: Mutex::new(None),
            staged_wallpaper: Mutex::new(None),
            settings_wallpaper_drop_active: AtomicBool::new(false),
            wallpaper_drop_generation: AtomicU64::new(0),
            window_opacity: std::sync::atomic::AtomicU8::new(nami::theme::DEFAULT_WINDOW_OPACITY),
            shortcut_errors: Mutex::new(Vec::new()),
            target: Mutex::new(None),
            operation: AtomicU64::new(0),
            standalone_translation: TranslationSlot::default(),
            clipboard_side_translation: TranslationSlot::default(),
            translation_engine: Mutex::new("edge".into()),
            translation_preferences: Mutex::new(translation::Preferences::defaults(
                platform::capabilities().primary_modifier,
            )),
            shortcuts_suspended: AtomicBool::new(false),
            shortcuts_disabled: AtomicBool::new(false),
            shortcut_writes: tokio::sync::Mutex::new(()),
            registered_shortcuts: Mutex::new(Vec::new()),
            selection: Mutex::new(None),
            selection_presentation: Mutex::new(None),
            selection_target: Mutex::new(None),
            selection_revision: AtomicU64::new(0),
            selection_busy: AtomicBool::new(false),
            selection_copy_busy: AtomicBool::new(false),
            selection_origin: Mutex::new(None),
            translation_screenshot: Mutex::new(None),
            screenshot_busy: AtomicBool::new(false),
            storage_task_active: AtomicUsize::new(0),
            quit_cleanup_done: AtomicBool::new(false),
            last_heavy_retention_sweep: Mutex::new(None),
        }
    }
}

#[derive(Clone)]
pub(crate) struct ClipboardShortcut {
    pub(crate) binding: Option<KeyBinding>,
    pub(crate) enabled: bool,
}

fn clipboard_shortcut(state: &AppState) -> Option<Shortcut> {
    let shortcut = nami::lock_or_recover(&state.clipboard_shortcut);
    if !shortcut.enabled {
        return None;
    }
    shortcut
        .binding
        .as_ref()
        .and_then(|binding| binding_shortcut(binding).ok())
}

fn binding_shortcut(binding: &KeyBinding) -> Result<Shortcut, String> {
    let code = Code::from_str(&binding.code).map_err(|_| "shortcut_key".to_string())?;
    let mut modifiers = Modifiers::empty();
    for name in &binding.modifiers {
        modifiers |= match name.as_str() {
            "meta" => Modifiers::SUPER,
            "control" => Modifiers::CONTROL,
            "alt" => Modifiers::ALT,
            "shift" => Modifiers::SHIFT,
            _ => return Err("shortcut_modifier".into()),
        };
    }
    Ok(Shortcut::new(Some(modifiers), code))
}

pub(crate) fn parse_ui_locale(stored: Option<&str>) -> String {
    match stored {
        Some(locale @ ("zh-CN" | "en")) => locale.to_owned(),
        _ => "en".to_owned(),
    }
}

#[cfg(test)]
pub(crate) fn parse_show_in_menu_bar(stored: Option<&str>) -> bool {
    model::MenuBarIcon::parse(stored).is_visible()
}

pub(crate) fn parse_show_recent_copy_in_menu_bar(stored: Option<&str>) -> bool {
    matches!(stored, Some("true"))
}

pub(crate) fn initial_clipboard_capture_enabled(can_write: bool) -> bool {
    can_write
}

pub(crate) fn resolve_initial_menu_bar_icon(stored: Option<&str>) -> model::MenuBarIcon {
    match stored {
        // Fresh installs show the menu bar / tray icon by default on both macOS and Windows
        // so first-time users can immediately locate Nami; explicit user opt-outs are honored.
        None => model::MenuBarIcon::Default,
        other => model::MenuBarIcon::parse(other),
    }
}

pub(crate) fn resolve_onboarding_completed(
    prefs: &std::collections::HashMap<String, String>,
    total_records: usize,
) -> bool {
    if let Some(stored) = prefs.get("onboarding_completed").map(String::as_str) {
        return stored == "true";
    }
    // Existing users upgrading with saved preferences or history skip the first-run guide.
    !prefs.is_empty() || total_records > 0
}

pub(crate) fn load_clipboard_binding(
    stored: Option<&str>,
    translation: &shortcuts::TranslationShortcuts,
) -> Option<KeyBinding> {
    let binding = stored
        .and_then(|value| serde_json::from_str::<Option<KeyBinding>>(value).ok())
        .unwrap_or_else(|| Some(shortcuts::clipboard_binding()));
    binding.and_then(|binding| shortcuts::validate_clipboard_binding(binding, translation).ok())
}

pub(crate) fn load_clipboard_shortcut_from_preferences(
    prefs: &std::collections::HashMap<String, String>,
    translation: &shortcuts::TranslationShortcuts,
) -> ClipboardShortcut {
    let legacy_clipboard_disabled =
        prefs.get("clipboard_shortcut_enabled").map(String::as_str) == Some("false");
    ClipboardShortcut {
        binding: if legacy_clipboard_disabled {
            None
        } else {
            load_clipboard_binding(
                prefs.get("clipboard_shortcut").map(String::as_str),
                translation,
            )
        },
        enabled: true,
    }
}

fn same_shortcut(left: &Shortcut, right: &Shortcut) -> bool {
    left.key == right.key && left.mods == right.mods
}

pub(crate) fn sync_global_shortcuts(app: &tauri::AppHandle) {
    if !platform::capabilities().global_shortcuts {
        tray_menu::sync(app);
        return;
    }
    let state = app.state::<AppState>();
    let suspended = state
        .shortcuts_suspended
        .load(std::sync::atomic::Ordering::SeqCst);
    let disabled = state
        .shortcuts_disabled
        .load(std::sync::atomic::Ordering::SeqCst);
    use shortcuts::ShortcutAction::{OpenTranslation, ScreenshotTranslation};
    let previous = nami::lock_or_recover(&state.registered_shortcuts).clone();
    let mut desired = Vec::new();
    if !suspended && !disabled {
        desired.extend(clipboard_shortcut(&state));
        let preferences = nami::lock_or_recover(&state.translation_preferences);
        for action in [OpenTranslation, ScreenshotTranslation] {
            if action == ScreenshotTranslation && !platform::capabilities().screenshot_translation {
                continue;
            }
            if let Some(shortcut) = preferences
                .global_binding(action)
                .and_then(|binding| binding_shortcut(binding).ok())
            {
                if !desired
                    .iter()
                    .any(|current| same_shortcut(current, &shortcut))
                {
                    desired.push(shortcut);
                }
            }
        }
    }
    for shortcut in &previous {
        if !desired
            .iter()
            .any(|current| same_shortcut(current, shortcut))
        {
            let _ = app.global_shortcut().unregister(*shortcut);
        }
    }
    let mut failures = Vec::new();
    for shortcut in &desired {
        if app.global_shortcut().is_registered(*shortcut) {
            continue;
        }
        if app.global_shortcut().register(*shortcut).is_err() {
            failures.push(shortcut.to_string());
        }
    }
    *nami::lock_or_recover(&state.shortcut_errors) = failures;
    *nami::lock_or_recover(&state.registered_shortcuts) = desired;
    tray_menu::sync(app);
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PermissionsSnapshot {
    accessibility: bool,
    screen_recording: bool,
    full_disk_access: bool,
}

fn read_permissions_snapshot() -> PermissionsSnapshot {
    PermissionsSnapshot {
        accessibility: platform::accessibility(),
        screen_recording: platform::screen_recording(),
        full_disk_access: platform::full_disk_access(),
    }
}

fn start_permission_observer(app: &tauri::AppHandle) {
    use tauri::Emitter;
    if cfg!(feature = "ui-tests") || cfg!(feature = "portable-ui") {
        return;
    }
    let handle = app.clone();
    let pending = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let generation = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    platform::install_permission_observer(move || {
        if handle.get_webview("settings").is_none() {
            return;
        }
        if pending.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let app = handle.clone();
        let pending = pending.clone();
        let generation = generation.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            let current_gen = generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            pending.store(false, std::sync::atomic::Ordering::SeqCst);
            if app.get_webview("settings").is_none() {
                return;
            }
            let Ok(first) = tauri::async_runtime::spawn_blocking(read_permissions_snapshot).await
            else {
                return;
            };
            if generation.load(std::sync::atomic::Ordering::SeqCst) != current_gen {
                return;
            }
            if let Some(settings) = app.get_webview("settings") {
                let _ = settings.emit("permissions_changed", first);
            }
            // One short follow-up read catches macOS AX trust cache lag without polling.
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            if generation.load(std::sync::atomic::Ordering::SeqCst) != current_gen
                || app.get_webview("settings").is_none()
            {
                return;
            }
            if let Ok(second) =
                tauri::async_runtime::spawn_blocking(read_permissions_snapshot).await
            {
                if generation.load(std::sync::atomic::Ordering::SeqCst) == current_gen
                    && second != first
                {
                    if let Some(settings) = app.get_webview("settings") {
                        let _ = settings.emit("permissions_changed", second);
                    }
                }
            }
        });
    });
}

fn perform_quit_cleanup(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    if state.quit_cleanup_done.swap(true, Ordering::SeqCst) {
        return;
    }
    let clear_on_quit = nami::lock_or_recover(&state.clipboard_options).clear_on_quit;
    if clear_on_quit {
        let storage_idle = state.storage_task_active.load(Ordering::SeqCst) == 0
            && nami::lock_or_recover(&state.storage_error).is_none();
        if storage_idle {
            if let Ok(_write_guard) = state.clipboard_writes.try_lock() {
                if let Ok(root) = clipboard_runtime::image_root(app) {
                    let thumb_dir = media::thumb_cache_dir(app);
                    match clipboard_preferences::run_quit_history_cleanup(
                        &state.database,
                        &root,
                        thumb_dir.as_deref(),
                    ) {
                        Ok(removed) if removed > 0 => {
                            state
                                .clipboard_version
                                .store(platform::clipboard_version(), Ordering::SeqCst);
                        }
                        Ok(_) => {}
                        Err(error) => eprintln!("Nami quit cleanup: {error}"),
                    }
                }
            }
        }
    }
}

pub(crate) fn shutdown_backend_for_exit(app: &tauri::AppHandle) {
    perform_quit_cleanup(app);
    platform::shutdown_vision_worker();
    let state = app.state::<AppState>();
    *nami::lock_or_recover(&state.read_database) = None;
    let database = nami::lock_or_recover(&state.database).take();
    if let Some(db) = database {
        db.checkpoint_truncate();
        drop(db);
    }
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    platform::release_single_instance_lock();
}

fn main() {
    if let Some(code) = platform::maybe_run_vision_worker() {
        std::process::exit(code);
    }
    #[cfg(all(
        any(target_os = "macos", target_os = "windows"),
        not(feature = "portable-ui")
    ))]
    if !platform::ensure_single_instance_or_activate() {
        return;
    }
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if std::env::var_os("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").is_none() {
        // Share a single Chromium renderer process across Nami's same-origin windows and
        // turn off unused browser background subsystems to keep active WebView2 RAM lean.
        unsafe {
            std::env::set_var(
                "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
                "--renderer-process-limit=1 --disable-background-networking --disable-features=msEdgeMouseGestureDefaultEnabled,msWebOOUI,msPdfOOUI,MediaRouter",
            );
        }
    }

    // Use a bounded, low-thread Tokio runtime instead of spawning one worker per CPU core;
    // Nami's async workload is bursty desktop IPC/HTTP and benefits from lower thread/allocator overhead.
    let _async_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(8)
        .thread_keep_alive(std::time::Duration::from_secs(10))
        .enable_all()
        .build()
        .expect("failed to build async runtime");
    tauri::async_runtime::set(_async_runtime.handle().clone());
    let builder = tauri::Builder::default()
        .manage(AppState::default())
        .register_asynchronous_uri_scheme_protocol(
            media::MEDIA_SCHEME,
            media::handle_uri_scheme_request,
        );
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    let builder = if updater::configured_updater_pubkey().is_some() {
        builder.plugin(tauri_plugin_updater::Builder::new().build())
    } else {
        builder
    };
    let builder = if platform::capabilities().global_shortcuts {
        builder.plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    let key = shortcut.key;
                    let modifiers = shortcut.mods;
                    let pressed = event.state() == ShortcutState::Pressed;
                    let owned = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        let state = owned.state::<AppState>();
                        if state
                            .shortcuts_suspended
                            .load(std::sync::atomic::Ordering::SeqCst)
                            || state
                                .shortcuts_disabled
                                .load(std::sync::atomic::Ordering::SeqCst)
                        {
                            return;
                        }
                        use shortcuts::ShortcutAction::{OpenTranslation, ScreenshotTranslation};
                        let matches = |candidate: &Shortcut| {
                            candidate.key == key && candidate.mods == modifiers
                        };
                        let (quick_translate, screenshot_translate, autofill) = {
                            let prefs = nami::lock_or_recover(&state.translation_preferences);
                            let matched_quick = prefs
                                .global_binding(OpenTranslation)
                                .and_then(|binding| binding_shortcut(binding).ok())
                                .as_ref()
                                .is_some_and(matches);
                            let matched_screenshot = platform::capabilities()
                                .screenshot_translation
                                && prefs
                                    .global_binding(ScreenshotTranslation)
                                    .and_then(|binding| binding_shortcut(binding).ok())
                                    .as_ref()
                                    .is_some_and(matches);
                            (
                                matched_quick,
                                matched_screenshot,
                                prefs.autofill_selected_text,
                            )
                        };
                        let result = if clipboard_shortcut(&state).as_ref().is_some_and(matches) {
                            if pressed {
                                records_runtime::toggle_clipboard_window(&owned)
                            } else {
                                Ok(())
                            }
                        } else if screenshot_translate {
                            if pressed {
                                selection::start_screenshot_translate(&owned)
                            } else {
                                Ok(())
                            }
                        } else if quick_translate {
                            let can_autofill = autofill && platform::capabilities().selection;
                            match (can_autofill, pressed) {
                                (true, true) => {
                                    selection::prepare_selected(&owned);
                                    Ok(())
                                }
                                (true, false) => selection::show_selected(&owned, true),
                                (false, true) => selection::show_blank(&owned),
                                (false, false) => Ok(()),
                            }
                        } else {
                            Ok(())
                        };
                        if let Err(code) = result {
                            eprintln!("Nami global shortcut dispatch: {code}");
                        }
                    });
                })
                .build(),
        )
    } else {
        builder
    };
    #[cfg(target_os = "macos")]
    let builder = {
        const MAX_RELOADS_PER_WINDOW: usize = 3;
        const RELOAD_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);
        let reload_history: std::sync::Arc<Mutex<Vec<(String, std::time::Instant)>>> =
            std::sync::Arc::new(Mutex::new(Vec::new()));
        builder.on_web_content_process_terminate(move |webview| {
            let label = webview.label().to_owned();
            let state = webview.app_handle().state::<AppState>();
            let deliberate_teardown = match label.as_str() {
                "settings" => state.settings_destroying.load(Ordering::SeqCst),
                #[cfg(not(feature = "portable-ui"))]
                "clipboard" => state.clipboard_destroying.load(Ordering::SeqCst),
                #[cfg(not(feature = "portable-ui"))]
                "clipboard-detail" => {
                    state.clipboard_detail_destroying.load(Ordering::SeqCst)
                        || state.clipboard_destroying.load(Ordering::SeqCst)
                }
                #[cfg(not(feature = "portable-ui"))]
                "translation" => state.translation_destroying.load(Ordering::SeqCst),
                _ => false,
            };
            if deliberate_teardown {
                return;
            }
            let now = std::time::Instant::now();
            let allow_reload = {
                let mut history = nami::lock_or_recover(&reload_history);
                history.retain(|(_, ts)| now.saturating_duration_since(*ts) < RELOAD_WINDOW);
                let recent = history.iter().filter(|(name, _)| name == &label).count();
                if recent < MAX_RELOADS_PER_WINDOW {
                    history.push((label, now));
                    true
                } else {
                    false
                }
            };
            if allow_reload {
                // `webViewWebContentProcessDidTerminate:` fires synchronously on the macOS main
                // thread, and with page/back-forward cache disabled `[WKWebView reload]` leaves
                // custom-scheme (`tauri://`) views stuck on `about:blank` after termination.
                // Hop off the main thread and explicitly navigate back to the app URL so WebKit
                // boots a fresh WebContent process and reloads the UI cleanly.
                let webview = webview.clone();
                tauri::async_runtime::spawn(async move {
                    let target_url = webview
                        .url()
                        .ok()
                        .filter(|url| url.scheme() != "about")
                        .or_else(|| {
                            webview
                                .app_handle()
                                .config()
                                .build
                                .dev_url
                                .as_ref()
                                .filter(|_| cfg!(dev))
                                .cloned()
                        })
                        .or_else(|| tauri::Url::parse("tauri://localhost/index.html").ok());
                    if let Some(url) = target_url {
                        let _ = webview.navigate(url);
                    } else {
                        let _ = webview.reload();
                    }
                });
            }
        })
    };
    builder
        .invoke_handler(tauri::generate_handler![
            commands::app_snapshot,
            commands::translation_run,
            commands::translation_cancel,
            commands::translation_copy,
            commands::translation_screenshot_clear,
            commands::translation_screenshot_enlarge,
            commands::translation_screenshot_copy,
            commands::translation_screenshot_paste,
            commands::translation_engine_set,
            commands::translation_language_settings_open,
            commands::translation_preferences_set,
            commands::translation_shortcut_set,
            commands::translation_shortcuts_restore,
            commands::translation_shortcut_capture,
            commands::selection_take,
            commands::selection_present,
            commands::window_show,
            commands::window_hide,
            commands::settings_ready,
            commands::settings_resize_height,
            commands::clipboard_ready,
            commands::clipboard_detail_ready,
            commands::settings_close_complete,
            commands::window_pin,
            commands::window_start_drag,
            commands::records_details_toggle,
            commands::clipboard_details_select,
            commands::clipboard_key_forward,
            commands::clipboard_note_open,
            commands::records_editor_set,
            commands::records_editor_escape,
            commands::records_navigation_resolve,
            commands::clipboard_detail_mode_exit,
            commands::clipboard_detail_view_cycle,
            commands::clipboard_detail_derived_set,
            commands::clipboard_detail_action_trigger,
            commands::clipboard_feedback_emit,
            commands::clipboard_detail_mode_forget,
            commands::clipboard_width_set,
            commands::clipboard_record_use,
            commands::clipboard_record_copy,
            commands::clipboard_query,
            commands::clipboard_record_detail,
            commands::clipboard_record_files_page,
            commands::clipboard_file_text_preview,
            commands::clipboard_file_text_copy,
            commands::clipboard_file_text_paste,
            commands::clipboard_image_qr_codes,
            commands::clipboard_image_text_extract,
            commands::clipboard_image_palette_set,
            commands::clipboard_image_enlarge,
            commands::clipboard_data_image_enlarge,
            commands::clipboard_data_image_copy,
            commands::clipboard_data_image_paste,
            commands::clipboard_text_copy,
            commands::clipboard_text_paste,
            commands::clipboard_open_url,
            commands::clipboard_open_target,
            commands::clipboard_record_has_text,
            commands::clipboard_record_drag,
            commands::clipboard_record_process,
            commands::clipboard_translation_take,
            commands::clipboard_record_update,
            commands::clipboard_records_delete_batch,
            commands::clipboard_record_reorder,
            commands::bookmark_group_create,
            commands::bookmark_group_update,
            commands::bookmark_group_record_count,
            commands::bookmark_group_delete,
            commands::clipboard_link_favicons_prefetch,
            commands::clipboard_link_preview_get,
            commands::clipboard_link_preview_cancel,
            commands::clipboard_recording_type_set,
            clipboard_preferences::clipboard_capture_set,
            clipboard_preferences::clipboard_auto_image_ocr_set,
            clipboard_preferences::clipboard_capture_limits_set,
            clipboard_preferences::clipboard_options_get,
            clipboard_preferences::clipboard_excluded_app_candidates,
            clipboard_preferences::clipboard_excluded_app_icons,
            clipboard_preferences::clipboard_excluded_app_add,
            clipboard_preferences::clipboard_excluded_app_pick,
            clipboard_preferences::clipboard_excluded_app_remove,
            clipboard_preferences::clipboard_excluded_apps_reset,
            clipboard_preferences::clipboard_ignored_type_add,
            clipboard_preferences::clipboard_ignored_type_remove,
            clipboard_preferences::clipboard_ignored_types_reset,
            clipboard_preferences::clipboard_ignored_regex_add,
            clipboard_preferences::clipboard_ignored_regex_remove,
            clipboard_preferences::clipboard_behavior_set,
            clipboard_preferences::clipboard_link_preview_set,
            clipboard_preferences::clipboard_smart_views_set,
            clipboard_preferences::records_open_focus_set,
            clipboard_preferences::records_preview_lines_set,
            clipboard_preferences::records_image_height_set,
            clipboard_preferences::clipboard_record_shortcut_set,
            clipboard_preferences::records_storage_info,
            clipboard_preferences::clipboard_clear_preview,
            clipboard_preferences::clipboard_clear_apply,
            clipboard_preferences::records_cleanup_preview,
            clipboard_preferences::records_cleanup_apply,
            clipboard_preferences::records_storage_cleanup_preview,
            clipboard_preferences::records_storage_cleanup_apply,
            commands::clipboard_shortcut_set,
            commands::clipboard_image,
            commands::clipboard_files,
            commands::locale_set,
            commands::appearance_set,
            commands::theme_set,
            commands::wallpaper_pick,
            commands::wallpaper_stage_path,
            commands::wallpaper_stage_clear,
            commands::wallpaper_drop_active_set,
            commands::wallpaper_commit,
            commands::wallpaper_select,
            commands::wallpaper_delete,
            commands::window_opacity_preview,
            commands::window_opacity_set,
            commands::window_position_mode_set,
            commands::launch_at_login_set,
            commands::menu_bar_icon_set,
            commands::show_recent_copy_in_menu_bar_set,
            commands::shortcuts_disabled_set,
            commands::settings_section_reset,
            commands::settings_open_website,
            commands::settings_open_github,
            commands::settings_open_releases,
            commands::settings_open_support_email,
            commands::app_update_check,
            commands::app_update_install,
            commands::onboarding_complete,
            commands::storage_open_data_dir,
            commands::storage_backup_and_reset,
            commands::permission_request,
        ])
        .setup(|app| {
            #[cfg(feature = "ui-tests")]
            if app.config().identifier == "dev.local.nami.ui-tests.denial"
                && !(std::env::var_os("NAMI_UI_TEST_REPORT").is_some()
                    && std::env::var("NAMI_UI_TEST_CASE").as_deref() == Ok("cross-app")
                    && std::env::var("NAMI_UI_TEST_CROSS_APP").as_deref() == Ok("denied-fresh"))
            {
                return Err(std::io::Error::other(
                    "isolated denial host requires the cross-app denial smoke",
                )
                .into());
            }
            #[cfg(target_os = "macos")]
            shortcut_capture::install_window_shortcuts(app.handle());
            #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
            platform::install_frontmost_tracker();
            #[cfg(all(
                any(target_os = "macos", target_os = "windows"),
                not(feature = "portable-ui")
            ))]
            {
                let pressure_app = app.handle().clone();
                platform::install_memory_pressure_handler(move || {
                    windows::purge_memory_pressure(&pressure_app);
                });
            }
            #[cfg(all(
                any(target_os = "macos", target_os = "windows"),
                not(feature = "portable-ui")
            ))]
            {
                let sleep_app = app.handle().clone();
                let wake_app = app.handle().clone();
                platform::install_display_sleep_observer(
                    move || {
                        sleep_app.state::<AppState>().capture_suspend.suspend();
                        windows::trim_display_sleep_runtime_memory(&sleep_app);
                        #[cfg(target_os = "windows")]
                        {
                            platform::clear_icon_caches();
                            platform::shutdown_vision_worker();
                        }
                    },
                    move || {
                        wake_app.state::<AppState>().capture_suspend.resume();
                    },
                );
            }
            #[cfg(feature = "ui-tests")]
            if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
                let database = std::thread::spawn(|| -> Result<_, String> {
                    database::HistoryDatabase::open(std::path::Path::new(":memory:"))
                })
                .join()
                .map_err(|_| std::io::Error::other("storage_worker"))?
                .map_err(std::io::Error::other)?;
                *nami::lock_or_recover(&app.state::<AppState>().database) = Some(database);
            }
            #[cfg(all(feature = "ui-tests", feature = "portable-ui"))]
            if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
                portable_ui_tests::start(app.handle()).map_err(std::io::Error::other)?;
                return Ok(());
            }
            #[cfg(all(
                feature = "ui-tests",
                target_os = "macos",
                not(feature = "portable-ui")
            ))]
            if std::env::var_os("NAMI_UI_TEST_REPORT").is_some() {
                windows::start_ui_regression(app.handle()).map_err(std::io::Error::other)?;
                return Ok(());
            }
            let directory = app.path().app_data_dir()?;
            let loaded = std::thread::spawn(move || -> Result<_, String> {
                std::fs::create_dir_all(&directory).map_err(|_| "storage_unavailable")?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
                        .map_err(|_| "storage_unavailable")?;
                }
                let db_path = directory.join("nami.sqlite3");
                let mut database = database::HistoryDatabase::open(&db_path)?;
                let read_database = database::HistoryDatabase::open_read_only(&db_path).ok();
                let total_records = database.clipboard_total_records();
                if let Some(ro) = read_database.as_ref() {
                    ro.seed_read_only_total_cache(total_records);
                }
                let prefs = database.all_preferences()?;
                let pref = |key: &str| prefs.get(key).map(String::as_str);
                let ui_locale = parse_ui_locale(pref("ui_locale"));
                let menu_bar_icon = resolve_initial_menu_bar_icon(pref("show_in_menu_bar"));
                let onboarding_completed = resolve_onboarding_completed(&prefs, total_records);
                if onboarding_completed && !prefs.contains_key("onboarding_completed") {
                    let _ = database.preference_set("onboarding_completed", "true");
                }
                let show_recent_copy_in_menu_bar =
                    parse_show_recent_copy_in_menu_bar(pref("show_recent_copy_in_menu_bar"));
                let initial_recent_copy_title = if platform::capabilities().menu_bar_recent_copy
                    && menu_bar_icon.is_visible()
                    && show_recent_copy_in_menu_bar
                {
                    database
                        .clipboard_latest_unpinned_text_summary()?
                        .as_deref()
                        .and_then(tray_menu::format_recent_copy_title)
                } else {
                    None
                };
                let appearance = model::AppearanceMode::parse(pref("appearance"));
                let theme = nami::theme::ThemeId::parse(pref("theme"));
                let theme_opacities = nami::theme::parse_theme_opacities(
                    pref("theme_opacities"),
                    pref("window_opacity"),
                    theme,
                );
                let stored_active_wallpaper = prefs.get("active_wallpaper").cloned();
                let window_opacity = nami::theme::opacity_for_builtin(&theme_opacities, theme);
                let window_position_mode =
                    model::WindowPositionMode::parse(pref("window_position_mode"));
                let mut preferences = translation::Preferences::from_store(
                    |key| prefs.get(key).cloned(),
                    platform::capabilities().primary_modifier,
                );
                let recording_types = pref("clipboard_recording_types")
                    .and_then(|value| serde_json::from_str::<RecordingTypes>(value).ok())
                    .unwrap_or_default();
                let mut clipboard_options =
                    clipboard_preferences::ClipboardOptions::load_from_preferences(&prefs);
                let bookmark_groups = database.bookmark_groups()?;
                let mut clipboard_shortcut =
                    load_clipboard_shortcut_from_preferences(&prefs, &preferences.shortcuts);
                shortcuts::upgrade_legacy_translate_defaults(
                    &mut clipboard_options.record_shortcuts,
                    &mut preferences.shortcuts,
                    clipboard_shortcut.binding.as_ref(),
                );
                shortcuts::upgrade_legacy_pin_defaults(
                    &mut clipboard_options.record_shortcuts,
                    &mut preferences.shortcuts,
                    clipboard_shortcut.binding.as_ref(),
                );
                shortcuts::reconcile_fixed_shortcut_collisions(
                    &mut clipboard_options.record_shortcuts,
                    &mut preferences.shortcuts,
                    &mut clipboard_shortcut.binding,
                );
                Ok((
                    database,
                    read_database,
                    ui_locale,
                    menu_bar_icon,
                    show_recent_copy_in_menu_bar,
                    initial_recent_copy_title,
                    appearance,
                    theme,
                    theme_opacities,
                    stored_active_wallpaper,
                    window_opacity,
                    window_position_mode,
                    preferences,
                    recording_types,
                    clipboard_shortcut,
                    clipboard_options,
                    bookmark_groups,
                    onboarding_completed,
                ))
            })
            .join()
            .map_err(|_| "storage_worker".to_owned())
            .and_then(|loaded| loaded);
            let mut startup_recent_copy_title: Option<String> = None;
            let mut should_show_onboarding = false;
            match loaded {
                Ok((
                    database,
                    read_database,
                    ui_locale,
                    menu_bar_icon,
                    show_recent_copy_in_menu_bar,
                    initial_recent_copy_title,
                    appearance,
                    theme,
                    theme_opacities,
                    stored_active_wallpaper,
                    window_opacity,
                    window_position_mode,
                    preferences,
                    recording_types,
                    clipboard_shortcut,
                    clipboard_options,
                    bookmark_groups,
                    onboarding_completed,
                )) => {
                    startup_recent_copy_title = initial_recent_copy_title;
                    should_show_onboarding = !onboarding_completed;
                    let state = app.state::<AppState>();
                    state
                        .onboarding_completed
                        .store(onboarding_completed, Ordering::SeqCst);
                    *nami::lock_or_recover(&state.locale) = ui_locale;
                    let effective_icon =
                        if platform::capabilities().menu_bar_toggle || menu_bar_icon.is_visible() {
                            menu_bar_icon
                        } else {
                            model::MenuBarIcon::Default
                        };
                    *nami::lock_or_recover(&state.menu_bar_icon) = effective_icon;
                    state
                        .show_in_menu_bar
                        .store(effective_icon.is_visible(), Ordering::SeqCst);
                    state.show_recent_copy_in_menu_bar.store(
                        show_recent_copy_in_menu_bar
                            && platform::capabilities().menu_bar_recent_copy,
                        Ordering::SeqCst,
                    );
                    let loaded_wp_dir = wallpaper::wallpaper_dir(app.handle()).ok();
                    let loaded_wallpapers = loaded_wp_dir
                        .as_deref()
                        .map(wallpaper::load_wallpapers)
                        .unwrap_or_default();
                    let active_wallpaper_id = wallpaper::reconcile_active_wallpaper(
                        &loaded_wallpapers,
                        stored_active_wallpaper.as_deref(),
                    );
                    let effective_theme = if active_wallpaper_id.is_some() {
                        nami::theme::ThemeId::default()
                    } else {
                        theme
                    };
                    let effective_opacity = active_wallpaper_id
                        .as_deref()
                        .and_then(|id| loaded_wallpapers.iter().find(|item| item.id == id))
                        .map(|item| item.opacity)
                        .unwrap_or(window_opacity);
                    let active_wallpaper_path = active_wallpaper_id
                        .as_deref()
                        .zip(loaded_wp_dir.as_deref())
                        .map(|(id, dir)| wallpaper::wallpaper_full_path(dir, id));
                    *nami::lock_or_recover(&state.appearance) = appearance;
                    *nami::lock_or_recover(&state.theme) = theme;
                    *nami::lock_or_recover(&state.theme_opacities) = theme_opacities;
                    *nami::lock_or_recover(&state.wallpapers) = loaded_wallpapers;
                    *nami::lock_or_recover(&state.active_wallpaper_id) = active_wallpaper_id;
                    state
                        .window_opacity
                        .store(effective_opacity, Ordering::SeqCst);
                    wallpaper::set_active_wallpaper_path(active_wallpaper_path);
                    platform::apply_app_appearance(appearance);
                    platform::apply_app_theme(effective_theme);
                    nami::theme::set_active_window_opacity(effective_opacity);
                    *nami::lock_or_recover(&state.window_position_mode) = window_position_mode;
                    *nami::lock_or_recover(&state.clipboard_options) = clipboard_options;
                    *nami::lock_or_recover(&state.clipboard_recording_types) = recording_types;
                    *nami::lock_or_recover(&state.clipboard_shortcut) = clipboard_shortcut;
                    *nami::lock_or_recover(&state.bookmark_groups) = bookmark_groups;
                    *nami::lock_or_recover(&state.translation_engine) = preferences.engine.clone();
                    *nami::lock_or_recover(&state.translation_preferences) = preferences;
                    state.clipboard_enabled.store(
                        initial_clipboard_capture_enabled(platform::capabilities().clipboard_write),
                        std::sync::atomic::Ordering::SeqCst,
                    );
                    *nami::lock_or_recover(&state.database) = Some(database);
                    *nami::lock_or_recover(&state.read_database) = read_database;
                    let app = app.handle().clone();
                    tauri::async_runtime::spawn(async move {
                        let state = app.state::<AppState>();
                        let _write = state.clipboard_writes.lock().await;
                        let result = match clipboard_runtime::image_root(&app) {
                            Ok(root) => {
                                clipboard_preferences::retry_image_deletions_locked(&app, root)
                                    .await
                            }
                            Err(error) => Err(error),
                        };
                        match result {
                            Ok(true) => {
                                eprintln!("Nami clipboard maintenance: clipboard_cleanup_failed")
                            }
                            Err(error) => eprintln!("Nami clipboard maintenance: {error}"),
                            Ok(false) => (),
                        }
                    });
                }
                Err(error) => {
                    *nami::lock_or_recover(&app.state::<AppState>().storage_error) = Some(error)
                }
            }
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let menu = tray_menu::build(app.handle())?;
            let tray = TrayIconBuilder::with_id(tray_menu::TRAY_ID)
                .tooltip("Nami")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle().clone();
                        #[cfg(target_os = "macos")]
                        {
                            // Dispatch on the GCD main queue outside both tao's `HANDLER.callback`
                            // mutex and tauri's `TrayManager::event_listeners` mutex.
                            platform::defer_on_main(move || {
                                if let Err(code) = records_runtime::toggle_clipboard_window(&app) {
                                    eprintln!("Nami tray toggle clipboard: {code}");
                                }
                            });
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
                            {
                                // Clicking the Windows tray icon activates Shell_TrayWnd on
                                // MouseDown, which immediately hides an unpinned clipboard window
                                // via blur before MouseUp arrives. Treat a recent blur-hide as
                                // completing the toggle-close rather than bouncing back open.
                                static LAST_TRAY_CLICK_MS: std::sync::Mutex<
                                    Option<std::time::Instant>,
                                > = std::sync::Mutex::new(None);
                                let now = std::time::Instant::now();
                                let debounced = {
                                    let mut guard = nami::lock_or_recover(&LAST_TRAY_CLICK_MS);
                                    let too_fast = guard.is_some_and(|prev| {
                                        now.duration_since(prev).as_millis() < 220
                                    });
                                    if !too_fast {
                                        *guard = Some(now);
                                    }
                                    too_fast
                                };
                                if debounced || platform::clipboard_hidden_by_blur_recently(350) {
                                    return;
                                }
                            }
                            tauri::async_runtime::spawn(async move {
                                let main_app = app.clone();
                                let _ = app.run_on_main_thread(move || {
                                    if let Err(code) =
                                        records_runtime::toggle_clipboard_window(&main_app)
                                    {
                                        eprintln!("Nami tray toggle clipboard: {code}");
                                    }
                                });
                            });
                        }
                    }
                })
                .on_menu_event(|app, event| {
                    let id = event.id().as_ref();
                    if id == "quit" {
                        app.exit(0)
                    } else if id == "shortcuts_toggle" {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Err(error) = commands::set_shortcuts_disabled(&app, None).await {
                                eprintln!("Nami shortcuts toggle: {error}");
                            }
                        });
                    } else if id == "clipboard_recording" {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Err(error) =
                                clipboard_preferences::set_recording(&app, None).await
                            {
                                eprintln!("Nami clipboard recording: {error}");
                            }
                        });
                    } else {
                        let app = app.clone();
                        let id = id.to_owned();
                        let run_menu_action = move |app: &tauri::AppHandle| {
                            if id == "quick_translate" {
                                let state = app.state::<AppState>();
                                let (enabled, autofill) = {
                                    let prefs =
                                        nami::lock_or_recover(&state.translation_preferences);
                                    (prefs.quick_translate_enabled, prefs.autofill_selected_text)
                                };
                                if enabled {
                                    if autofill && platform::capabilities().selection {
                                        selection::prepare_selected(app);
                                        if let Err(code) = selection::show_selected(app, true) {
                                            eprintln!("Nami tray quick translate: {code}");
                                        }
                                    } else if let Err(code) = selection::show_blank(app) {
                                        eprintln!("Nami tray quick translate: {code}");
                                    }
                                }
                            } else if id == "screenshot_translate" {
                                let enabled = nami::lock_or_recover(
                                    &app.state::<AppState>().translation_preferences,
                                )
                                .screenshot_translate_active();
                                if enabled && platform::capabilities().screenshot_translation {
                                    if let Err(code) = selection::start_screenshot_translate(app) {
                                        eprintln!("Nami tray screenshot translate: {code}");
                                    }
                                }
                            } else if id == "shortcut_conflict" {
                                if let Err(code) =
                                    records_runtime::open_settings_page(app, Some("shortcuts"))
                                {
                                    eprintln!("Nami tray shortcut conflict settings: {code}");
                                }
                            } else if id == "settings" {
                                if let Err(code) = records_runtime::open_settings_window(app) {
                                    eprintln!("Nami tray settings: {code}");
                                }
                            } else if let Err(code) = windows::show(app, &id) {
                                eprintln!("Nami tray show {id}: {code}");
                            }
                        };
                        #[cfg(target_os = "macos")]
                        {
                            // Dispatch UI/window actions outside tao's `HANDLER.callback` mutex
                            // and tauri's `MenuManager::global_event_listeners` mutex.
                            platform::defer_on_main(move || run_menu_action(&app));
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            tauri::async_runtime::spawn(async move {
                                let main_app = app.clone();
                                let _ = app.run_on_main_thread(move || run_menu_action(&main_app));
                            });
                        }
                    }
                });
            let startup_icon = *nami::lock_or_recover(&app.state::<AppState>().menu_bar_icon);
            #[cfg(target_os = "macos")]
            let tray = tray.icon(tray_menu::icon_image()).icon_as_template(true);
            // Cross-platform: Windows builds the tray with a DPI-exact boxed small icon
            // rather than letting Shell downscale the 32x32 `default_window_icon`.
            #[cfg(target_os = "windows")]
            let (tray, windows_tray_size) = {
                let (icon, size) =
                    tray_menu::windows_tray_icon(app.handle()).ok_or("missing app icon")?;
                (tray.icon(icon), size)
            };
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let tray = tray
                .title("N")
                .icon(app.default_window_icon().ok_or("missing app icon")?.clone());
            tray.build(app)?;
            #[cfg(target_os = "windows")]
            tray_menu::record_windows_tray_icon_size(windows_tray_size);
            if !startup_icon.is_visible() {
                if let Err(error) = tray_menu::apply_icon_mode(app.handle(), startup_icon) {
                    eprintln!("Nami tray visibility: {error}");
                }
            } else if startup_recent_copy_title.is_some() {
                if let Err(error) = tray_menu::apply_recent_copy_title(
                    app.handle(),
                    startup_recent_copy_title.as_deref(),
                ) {
                    eprintln!("Nami tray title: {error}");
                }
            }
            sync_global_shortcuts(app.handle());
            clipboard_runtime::start(app.handle());
            start_permission_observer(app.handle());
            #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
            windows::install_windows_startup(app.handle());
            let startup_shortcut_errors =
                !nami::lock_or_recover(&app.state::<AppState>().shortcut_errors).is_empty();
            let startup_settings_page = if should_show_onboarding {
                Some(None)
            } else if startup_shortcut_errors {
                Some(Some("shortcuts"))
            } else {
                None
            };
            if let Some(page) = startup_settings_page {
                if !cfg!(feature = "ui-tests")
                    && !cfg!(feature = "portable-ui")
                    && !std::env::args().any(|arg| arg == "--background")
                {
                    let startup_app = app.handle().clone();
                    #[cfg(target_os = "macos")]
                    platform::defer_on_main(move || {
                        if let Err(code) = records_runtime::open_settings_page(&startup_app, page) {
                            eprintln!("Nami startup settings: {code}");
                        }
                    });
                    #[cfg(not(target_os = "macos"))]
                    tauri::async_runtime::spawn(async move {
                        let main_app = startup_app.clone();
                        let _ = startup_app.run_on_main_thread(move || {
                            if let Err(code) = records_runtime::open_settings_page(&main_app, page)
                            {
                                eprintln!("Nami startup settings: {code}");
                            }
                        });
                    });
                }
            }
            let trim_app = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let state = trim_app.state::<AppState>();
                if let Some(db) = nami::lock_or_recover(&state.database).as_ref() {
                    db.shrink_memory();
                }
                if let Some(ro) = nami::lock_or_recover(&state.read_database).as_ref() {
                    ro.shrink_memory();
                }
                platform::release_allocator_memory();
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build Nami")
        .run(|app, event| match &event {
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => {
                if let Err(code) = records_runtime::open_settings_window(app) {
                    eprintln!("Nami reopen settings: {code}");
                }
            }
            tauri::RunEvent::ExitRequested { code, api, .. } => {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
            tauri::RunEvent::Exit => {
                perform_quit_cleanup(app);
                platform::cancel_interactive_screenshot();
                selection::clear_screenshot_session(app);
                platform::close_enlarged_qr();
                shutdown_backend_for_exit(app);
            }
            _ => {}
        });
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    #[test]
    fn clipboard_shortcut_persists_default_rebind_and_explicit_clear() {
        let directory = std::env::temp_dir().join(format!(
            "nami-clipboard-preferences-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");
        let translations = shortcuts::TranslationShortcuts::defaults("meta");
        let binding = Some(KeyBinding::new("KeyJ", &["control", "shift"]));
        let types = RecordingTypes {
            image: false,
            ..Default::default()
        };
        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            load_clipboard_binding(
                database
                    .preference("clipboard_shortcut")
                    .unwrap()
                    .as_deref(),
                &translations
            ),
            Some(shortcuts::clipboard_binding())
        );
        database
            .preference_set(
                "clipboard_recording_types",
                &serde_json::to_string(&types).unwrap(),
            )
            .unwrap();
        database
            .preference_set(
                "clipboard_shortcut",
                &serde_json::to_string(&binding).unwrap(),
            )
            .unwrap();
        drop(database);
        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            load_clipboard_binding(
                database
                    .preference("clipboard_shortcut")
                    .unwrap()
                    .as_deref(),
                &translations
            ),
            binding
        );
        assert_eq!(
            serde_json::from_str::<RecordingTypes>(
                &database
                    .preference("clipboard_recording_types")
                    .unwrap()
                    .unwrap()
            )
            .unwrap(),
            types
        );
        database
            .preference_set("clipboard_shortcut", "null")
            .unwrap();
        drop(database);
        let database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            load_clipboard_binding(
                database
                    .preference("clipboard_shortcut")
                    .unwrap()
                    .as_deref(),
                &translations
            ),
            None
        );
        assert!(database.clipboard_capture_enabled().unwrap());
        drop(database);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn clipboard_history_uses_alt_c() {
        let clipboard = binding_shortcut(&shortcuts::clipboard_binding()).unwrap();
        assert_eq!(clipboard.key, Code::KeyC);
        assert_eq!(clipboard.mods, Modifiers::ALT);
        let selection = binding_shortcut(&KeyBinding::new("KeyT", &["meta"])).unwrap();
        assert_eq!(selection, Shortcut::new(Some(Modifiers::SUPER), Code::KeyT));
    }

    #[test]
    fn ui_locale_persists_across_reopen_and_defaults_safely() {
        let directory =
            std::env::temp_dir().join(format!("nami-ui-locale-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(database.preference("ui_locale").unwrap(), None);
        assert_eq!(parse_ui_locale(None), "en");
        assert_eq!(parse_ui_locale(Some("invalid")), "en");

        database.preference_set("ui_locale", "zh-CN").unwrap();
        drop(database);

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            parse_ui_locale(database.preference("ui_locale").unwrap().as_deref()),
            "zh-CN"
        );
        assert!(database.clipboard_capture_enabled().unwrap());

        database.preference_set("ui_locale", "system").unwrap();
        drop(database);

        let database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            parse_ui_locale(database.preference("ui_locale").unwrap().as_deref()),
            "en"
        );
        drop(database);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn show_in_menu_bar_persists_across_reopen_and_defaults_false() {
        let directory =
            std::env::temp_dir().join(format!("nami-show-in-menu-bar-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(database.preference("show_in_menu_bar").unwrap(), None);
        assert!(!parse_show_in_menu_bar(None));
        assert!(!parse_show_in_menu_bar(Some("invalid")));
        assert!(parse_show_in_menu_bar(Some("true")));
        assert!(parse_show_in_menu_bar(Some("default")));
        assert!(parse_show_in_menu_bar(Some("shell")));
        assert!(parse_show_in_menu_bar(Some("fin")));
        assert!(!parse_show_in_menu_bar(Some("false")));
        assert!(!parse_show_in_menu_bar(Some("hidden")));

        database
            .preference_set("show_in_menu_bar", "false")
            .unwrap();
        drop(database);

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert!(!parse_show_in_menu_bar(
            database.preference("show_in_menu_bar").unwrap().as_deref()
        ));

        database.preference_set("show_in_menu_bar", "true").unwrap();
        drop(database);

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert!(parse_show_in_menu_bar(
            database.preference("show_in_menu_bar").unwrap().as_deref()
        ));

        for legacy in ["shell", "fin"] {
            database.preference_set("show_in_menu_bar", legacy).unwrap();
            drop(database);
            database = database::HistoryDatabase::open(&path).unwrap();
            assert_eq!(
                model::MenuBarIcon::parse(
                    database.preference("show_in_menu_bar").unwrap().as_deref()
                ),
                model::MenuBarIcon::Default
            );
        }
        drop(database);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn show_recent_copy_in_menu_bar_persists_across_reopen_and_defaults_false() {
        let directory = std::env::temp_dir().join(format!(
            "nami-show-recent-copy-menu-bar-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            database.preference("show_recent_copy_in_menu_bar").unwrap(),
            None
        );
        assert!(!parse_show_recent_copy_in_menu_bar(None));
        assert!(!parse_show_recent_copy_in_menu_bar(Some("invalid")));
        assert!(!parse_show_recent_copy_in_menu_bar(Some("false")));
        assert!(parse_show_recent_copy_in_menu_bar(Some("true")));

        database
            .preference_set("show_recent_copy_in_menu_bar", "true")
            .unwrap();
        drop(database);

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert!(parse_show_recent_copy_in_menu_bar(
            database
                .preference("show_recent_copy_in_menu_bar")
                .unwrap()
                .as_deref()
        ));

        database
            .preference_set("show_recent_copy_in_menu_bar", "false")
            .unwrap();
        drop(database);

        let database = database::HistoryDatabase::open(&path).unwrap();
        assert!(!parse_show_recent_copy_in_menu_bar(
            database
                .preference("show_recent_copy_in_menu_bar")
                .unwrap()
                .as_deref()
        ));
        drop(database);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn window_opacity_persists_across_reopen_and_defaults_72() {
        let directory =
            std::env::temp_dir().join(format!("nami-window-opacity-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(database.preference("window_opacity").unwrap(), None);
        assert_eq!(
            nami::theme::parse_window_opacity(None),
            nami::theme::DEFAULT_WINDOW_OPACITY
        );

        database.preference_set("window_opacity", "42").unwrap();
        drop(database);

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            nami::theme::parse_window_opacity(
                database.preference("window_opacity").unwrap().as_deref()
            ),
            42
        );

        database.preference_set("window_opacity", "100").unwrap();
        drop(database);

        let database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            nami::theme::parse_window_opacity(
                database.preference("window_opacity").unwrap().as_deref()
            ),
            100
        );
        drop(database);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn shortcuts_disabled_and_capture_reset_on_restart() {
        assert!(!AppState::default()
            .shortcuts_disabled
            .load(Ordering::SeqCst));
        assert!(initial_clipboard_capture_enabled(true));
        assert!(!initial_clipboard_capture_enabled(false));
    }

    #[test]
    fn window_position_mode_persists_across_reopen() {
        let directory =
            std::env::temp_dir().join(format!("nami-window-pos-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            model::WindowPositionMode::parse(
                database
                    .preference("window_position_mode")
                    .unwrap()
                    .as_deref()
            ),
            model::WindowPositionMode::Mouse
        );
        database
            .preference_set(
                "window_position_mode",
                model::WindowPositionMode::LastPosition.as_str(),
            )
            .unwrap();
        assert_eq!(
            model::WindowPositionMode::parse(
                database
                    .preference("window_position_mode")
                    .unwrap()
                    .as_deref()
            ),
            model::WindowPositionMode::LastPosition
        );
        database
            .preference_set(
                "window_position_mode",
                model::WindowPositionMode::Cursor.as_str(),
            )
            .unwrap();
        drop(database);

        let database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            model::WindowPositionMode::parse(
                database
                    .preference("window_position_mode")
                    .unwrap()
                    .as_deref()
            ),
            model::WindowPositionMode::Cursor
        );
        drop(database);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn onboarding_and_initial_menu_bar_defaults_match_fresh_and_upgrading_installs() {
        let empty = std::collections::HashMap::new();
        assert!(!resolve_onboarding_completed(&empty, 0));
        assert!(resolve_onboarding_completed(&empty, 1));
        assert_eq!(
            resolve_initial_menu_bar_icon(None),
            model::MenuBarIcon::Default
        );
        assert_eq!(
            resolve_initial_menu_bar_icon(Some("hidden")),
            model::MenuBarIcon::Hidden
        );
        assert_eq!(
            resolve_initial_menu_bar_icon(Some("false")),
            model::MenuBarIcon::Hidden
        );

        let mut existing = std::collections::HashMap::new();
        existing.insert("ui_locale".into(), "zh-CN".into());
        assert!(resolve_onboarding_completed(&existing, 0));

        existing.insert("onboarding_completed".into(), "false".into());
        assert!(!resolve_onboarding_completed(&existing, 10));
        existing.insert("onboarding_completed".into(), "true".into());
        assert!(resolve_onboarding_completed(&existing, 0));
    }

    #[test]
    fn appearance_persists_across_reopen() {
        let directory =
            std::env::temp_dir().join(format!("nami-appearance-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            model::AppearanceMode::parse(database.preference("appearance").unwrap().as_deref()),
            model::AppearanceMode::System
        );
        database
            .preference_set("appearance", model::AppearanceMode::Dark.as_str())
            .unwrap();
        drop(database);

        let database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            model::AppearanceMode::parse(database.preference("appearance").unwrap().as_deref()),
            model::AppearanceMode::Dark
        );
        drop(database);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn theme_persists_across_reopen() {
        let directory = std::env::temp_dir().join(format!("nami-theme-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");

        let mut database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            nami::theme::ThemeId::parse(database.preference("theme").unwrap().as_deref()),
            nami::theme::ThemeId::default()
        );
        let sakura = nami::theme::ThemeId::parse_exact("sakura").unwrap();
        database.preference_set("theme", sakura.as_str()).unwrap();
        drop(database);

        let database = database::HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            nami::theme::ThemeId::parse(database.preference("theme").unwrap().as_deref()),
            sakura
        );
        drop(database);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn manifest_commands_and_permissions_match_generate_handler_1_to_1() {
        use std::collections::BTreeSet;

        fn extract_bracket_body<'a>(source: &'a str, marker: &str) -> &'a str {
            let start = source
                .find(marker)
                .unwrap_or_else(|| panic!("missing marker {marker}"))
                + marker.len();
            let rest = &source[start..];
            let end = rest
                .find(']')
                .unwrap_or_else(|| panic!("missing closing ']' after {marker}"));
            &rest[..end]
        }

        fn extract_quoted_items(body: &str) -> Vec<String> {
            let mut items = Vec::new();
            let mut rest = body;
            while let Some(open) = rest.find('"') {
                let after = &rest[open + 1..];
                let close = after.find('"').expect("unterminated quoted string");
                items.push(after[..close].to_owned());
                rest = &after[close + 1..];
            }
            items
        }

        let main_src = include_str!("main.rs");
        let handler_body = extract_bracket_body(main_src, "tauri::generate_handler![");
        let handler_cmds: Vec<String> = handler_body
            .lines()
            .filter_map(|line| {
                let trimmed = line.split("//").next().unwrap_or("").trim();
                let item = trimmed.trim_end_matches(',').trim();
                if item.is_empty() {
                    None
                } else {
                    Some(item.rsplit("::").next().expect("command path").to_owned())
                }
            })
            .collect();
        let handler_set: BTreeSet<String> = handler_cmds.iter().cloned().collect();
        assert_eq!(
            handler_cmds.len(),
            handler_set.len(),
            "duplicate commands in generate_handler!"
        );

        let build_src = include_str!("../build.rs");
        let manifest_body =
            extract_bracket_body(build_src, "tauri_build::AppManifest::new().commands(&[");
        let manifest_cmds = extract_quoted_items(manifest_body);
        let manifest_set: BTreeSet<String> = manifest_cmds.iter().cloned().collect();
        assert_eq!(
            manifest_cmds.len(),
            manifest_set.len(),
            "duplicate commands in build.rs AppManifest"
        );
        assert_eq!(
            manifest_set, handler_set,
            "build.rs AppManifest::commands must match main.rs generate_handler! 1:1"
        );

        let p0_toml = include_str!("../permissions/p0.toml");
        let mut perm_set = BTreeSet::new();
        let mut cursor = p0_toml;
        while let Some(pos) = cursor.find("commands.allow = [") {
            let after = &cursor[pos + "commands.allow = [".len()..];
            let close = after.find(']').expect("closing bracket in p0.toml");
            let list = extract_quoted_items(&after[..close]);
            let unique_list: BTreeSet<String> = list.iter().cloned().collect();
            assert_eq!(
                list.len(),
                unique_list.len(),
                "duplicate command within a p0.toml permission block"
            );
            perm_set.extend(unique_list);
            cursor = &after[close + 1..];
        }
        assert_eq!(
            perm_set, handler_set,
            "permissions/p0.toml allowed commands must match main.rs generate_handler! 1:1"
        );

        let mut perm_blocks: std::collections::BTreeMap<String, BTreeSet<String>> =
            std::collections::BTreeMap::new();
        for section in p0_toml.split("[[permission]]").skip(1) {
            let id_marker = "identifier = \"";
            let id_start = section
                .find(id_marker)
                .expect("permission identifier in p0.toml")
                + id_marker.len();
            let id_end = section[id_start..]
                .find('"')
                .expect("closing quote for permission identifier");
            let id = section[id_start..id_start + id_end].to_owned();
            let body = extract_bracket_body(section, "commands.allow = [");
            let cmds: BTreeSet<String> = extract_quoted_items(body).into_iter().collect();
            perm_blocks.insert(id, cmds);
        }

        let capability_files = [
            (
                "clipboard.json",
                include_str!("../capabilities/clipboard.json"),
            ),
            (
                "translation.json",
                include_str!("../capabilities/translation.json"),
            ),
            (
                "settings.json",
                include_str!("../capabilities/settings.json"),
            ),
        ];
        let capabilities: Vec<(&str, serde_json::Value)> = capability_files
            .into_iter()
            .map(|(name, raw)| {
                let parsed: serde_json::Value = serde_json::from_str(raw)
                    .unwrap_or_else(|err| panic!("invalid capability JSON {name}: {err}"));
                (name, parsed)
            })
            .collect();

        let webview_windows = [
            ("translation", "translation"),
            ("clipboard", "clipboard"),
            ("clipboard-detail", "clipboard"),
            ("settings", "settings"),
        ];
        let mut acl_by_webview: std::collections::BTreeMap<&str, BTreeSet<String>> =
            std::collections::BTreeMap::new();
        for (webview, window) in webview_windows {
            let mut matched_any = false;
            let mut allowed = BTreeSet::new();
            for (_, cap) in &capabilities {
                let matched = if let Some(webviews) = cap.get("webviews").and_then(|v| v.as_array())
                {
                    webviews.iter().any(|item| item.as_str() == Some(webview))
                } else if let Some(windows) = cap.get("windows").and_then(|v| v.as_array()) {
                    windows.iter().any(|item| item.as_str() == Some(window))
                } else {
                    false
                };
                if matched {
                    matched_any = true;
                    if let Some(perms) = cap.get("permissions").and_then(|v| v.as_array()) {
                        for perm in perms.iter().filter_map(|v| v.as_str()) {
                            if let Some(cmds) = perm_blocks.get(perm) {
                                allowed.extend(cmds.iter().cloned());
                            }
                        }
                    }
                }
            }
            assert!(
                matched_any,
                "webview {webview:?} must be explicitly matched by src-tauri/capabilities/*.json"
            );
            acl_by_webview.insert(webview, allowed);
        }

        for required in [
            "clipboard_translation_take",
            "translation_run",
            "translation_cancel",
            "translation_preferences_set",
            "clipboard_key_forward",
            "clipboard_detail_view_cycle",
            "clipboard_detail_derived_set",
            "clipboard_detail_action_trigger",
            "clipboard_feedback_emit",
            "clipboard_file_text_copy",
            "clipboard_file_text_paste",
            "clipboard_data_image_copy",
            "clipboard_data_image_paste",
            "clipboard_clear_preview",
            "clipboard_clear_apply",
            "clipboard_records_delete_batch",
        ] {
            assert!(
                acl_by_webview["clipboard-detail"].contains(required),
                "clipboard-detail ACL missing required command {required}"
            );
            assert!(
                acl_by_webview["clipboard"].contains(required),
                "clipboard ACL missing required command {required}"
            );
        }
        for forbidden in [
            "clipboard_query",
            "clipboard_record_detail",
            "clipboard_record_update",
            "clipboard_records_delete_batch",
            "clipboard_translation_take",
            "bookmark_group_delete",
            "clipboard_clear_preview",
            "clipboard_clear_apply",
        ] {
            assert!(
                !acl_by_webview["translation"].contains(forbidden),
                "standalone translation ACL must not grant clipboard command {forbidden}"
            );
        }
    }
}
