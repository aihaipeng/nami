use crate::{
    clipboard_runtime::{changed_immediate, database, image_root},
    commands::{authorize, on_main},
    platform, AppState,
};
use nami::{
    clipboard::{CleanupPreview, ClipboardSearchOptions, HistoryPolicy},
    database::{ClipboardStorageBreakdown, HistoryDatabase},
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
use tauri::{AppHandle, Emitter, Manager, Webview};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExcludedApp {
    pub bundle_id: String,
    pub name: String,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub icon_data_url: Option<String>,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordsOpenFocus {
    Search,
    #[default]
    List,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardLeftClickAction {
    #[default]
    ClickPaste,
    DoubleClickPaste,
    ClickCopy,
    DoubleClickCopy,
    None,
}

impl ClipboardLeftClickAction {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ClickPaste => "clickPaste",
            Self::DoubleClickPaste => "doubleClickPaste",
            Self::ClickCopy => "clickCopy",
            Self::DoubleClickCopy => "doubleClickCopy",
            Self::None => "none",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "clickPaste" | "paste" => Some(Self::ClickPaste),
            "doubleClickPaste" => Some(Self::DoubleClickPaste),
            "clickCopy" | "copy" => Some(Self::ClickCopy),
            "doubleClickCopy" => Some(Self::DoubleClickCopy),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardMiddleClickAction {
    Paste,
    Copy,
    ToggleDetail,
    #[default]
    None,
}

impl ClipboardMiddleClickAction {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Paste => "paste",
            Self::Copy => "copy",
            Self::ToggleDetail => "toggleDetail",
            Self::None => "none",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "paste" => Some(Self::Paste),
            "copy" => Some(Self::Copy),
            "toggleDetail" => Some(Self::ToggleDetail),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DeleteConfirmPolicy {
    #[default]
    Marked,
    Always,
    Never,
}

impl DeleteConfirmPolicy {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Marked => "marked",
            Self::Always => "always",
            Self::Never => "never",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "marked" => Some(Self::Marked),
            "always" => Some(Self::Always),
            "never" => Some(Self::Never),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize)]
struct RecordPreviewLines {
    clipboard: u8,
}

impl Default for RecordPreviewLines {
    fn default() -> Self {
        Self { clipboard: 3 }
    }
}

impl RecordPreviewLines {
    fn load(db: &HistoryDatabase) -> Result<u8, String> {
        Ok(db
            .preference("clipboard_preview_lines")?
            .and_then(|value| value.parse().ok())
            .filter(|lines| (1..=3).contains(lines))
            .unwrap_or(3))
    }
}

pub(crate) const DEFAULT_HOVER_PREVIEW_DELAY_MS: u32 = 1000;
pub(crate) const MAX_HOVER_PREVIEW_DELAY_MS: u32 = 5000;
pub(crate) const MIN_IMAGE_HEIGHT: u16 = 32;
pub(crate) const DEFAULT_IMAGE_HEIGHT: u16 = 64;
pub(crate) const MAX_IMAGE_HEIGHT: u16 = 200;
pub(crate) const DEFAULT_QUICK_PASTE_SLOT_COUNT: u8 = 9;
pub(crate) const MAX_QUICK_PASTE_SLOT_COUNT: u8 = 9;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClipboardOptions {
    excluded_apps: Vec<ExcludedApp>,
    ignored_pasteboard_types: Vec<String>,
    ignored_regexps: Vec<String>,
    ignore_secrets: bool,
    #[serde(skip)]
    compiled_regexps: Vec<regex::Regex>,
    pub history_policy: HistoryPolicy,
    pub paste_as_plain_text: bool,
    pub left_click_action: ClipboardLeftClickAction,
    pub middle_click_action: ClipboardMiddleClickAction,
    pub hover_preview_enabled: bool,
    pub hover_preview_delay_ms: u32,
    pub link_preview_enabled: bool,
    pub promote_on_paste: bool,
    pub delete_confirm_policy: DeleteConfirmPolicy,
    pub keep_search_on_hide: bool,
    pub keep_filter_on_hide: bool,
    pub quick_paste_slot_count: u8,
    pub clear_on_quit: bool,
    pub clear_system_clipboard_on_history_clear: bool,
    pub sound_feedback_enabled: bool,
    pub show_invisible_characters: bool,
    pub max_text_size_mb: u32,
    pub max_image_size_mb: u32,
    pub search: ClipboardSearchOptions,
    pub(crate) records_open_focus: RecordsOpenFocus,
    preview_lines: RecordPreviewLines,
    pub image_height: u16,
    pub record_shortcuts: nami::shortcuts::ClipboardRecordShortcuts,
}

impl Default for ClipboardOptions {
    fn default() -> Self {
        Self {
            excluded_apps: [
                ("com.apple.Passwords", "Passwords"),
                ("com.apple.keychainaccess", "Keychain Access"),
            ]
            .into_iter()
            .map(|(bundle_id, name)| ExcludedApp {
                bundle_id: bundle_id.into(),
                name: name.into(),
                icon_data_url: None,
            })
            .collect(),
            ignored_pasteboard_types: nami::clipboard::DEFAULT_IGNORED_PASTEBOARD_TYPES
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ignored_regexps: Vec::new(),
            ignore_secrets: false,
            compiled_regexps: Vec::new(),
            history_policy: HistoryPolicy::default(),
            paste_as_plain_text: false,
            left_click_action: ClipboardLeftClickAction::ClickPaste,
            middle_click_action: ClipboardMiddleClickAction::None,
            hover_preview_enabled: false,
            hover_preview_delay_ms: DEFAULT_HOVER_PREVIEW_DELAY_MS,
            link_preview_enabled: true,
            promote_on_paste: true,
            delete_confirm_policy: DeleteConfirmPolicy::Marked,
            keep_search_on_hide: false,
            keep_filter_on_hide: false,
            quick_paste_slot_count: DEFAULT_QUICK_PASTE_SLOT_COUNT,
            clear_on_quit: false,
            clear_system_clipboard_on_history_clear: false,
            sound_feedback_enabled: false,
            show_invisible_characters: false,
            max_text_size_mb: nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB,
            max_image_size_mb: nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB,
            search: ClipboardSearchOptions::default(),
            records_open_focus: RecordsOpenFocus::default(),
            preview_lines: Default::default(),
            image_height: DEFAULT_IMAGE_HEIGHT,
            record_shortcuts: Default::default(),
        }
    }
}

impl ClipboardOptions {
    pub(crate) fn load(db: &HistoryDatabase) -> Result<Self, String> {
        let mut options = Self::default();
        if let Some(apps) = db
            .preference("clipboard_excluded_apps")?
            .and_then(|value| serde_json::from_str::<Vec<ExcludedApp>>(&value).ok())
            .filter(|apps| apps.len() <= 256 && apps.iter().all(valid_app))
        {
            options.excluded_apps = apps;
        }
        if let Some(types) = db
            .preference("clipboard_ignored_pasteboard_types")?
            .and_then(|value| serde_json::from_str::<Vec<String>>(&value).ok())
            .filter(|types| {
                types.len() <= nami::clipboard::MAX_IGNORED_PASTEBOARD_TYPES
                    && types
                        .iter()
                        .all(|kind| nami::clipboard::valid_pasteboard_type(kind))
            })
        {
            options.ignored_pasteboard_types = types;
        }
        if let Some(patterns) = db
            .preference("clipboard_ignored_regexps")?
            .and_then(|value| serde_json::from_str::<Vec<String>>(&value).ok())
            .filter(|patterns| patterns.len() <= nami::clipboard::MAX_IGNORED_REGEXPS)
        {
            let mut valid = Vec::with_capacity(patterns.len());
            let mut compiled = Vec::with_capacity(patterns.len());
            for pattern in patterns {
                if let Ok(regex) = nami::clipboard::compile_ignored_regex(&pattern) {
                    valid.push(pattern);
                    compiled.push(regex);
                }
            }
            options.ignored_regexps = valid;
            options.compiled_regexps = compiled;
        }
        options.ignore_secrets = db
            .preference("clipboard_ignore_secrets")?
            .is_some_and(|value| value == "true");
        options.history_policy = db.clipboard_history_policy()?;
        options.paste_as_plain_text = db
            .preference("clipboard_paste_as_plain_text")?
            .is_some_and(|value| value == "true");
        options.left_click_action = db
            .preference("clipboard_left_click_action")?
            .as_deref()
            .and_then(ClipboardLeftClickAction::parse)
            .unwrap_or(ClipboardLeftClickAction::ClickPaste);
        options.middle_click_action = db
            .preference("clipboard_middle_click_action")?
            .as_deref()
            .and_then(ClipboardMiddleClickAction::parse)
            .unwrap_or(ClipboardMiddleClickAction::None);
        options.hover_preview_enabled = db
            .preference("clipboard_hover_preview_enabled")?
            .is_some_and(|value| value == "true");
        options.hover_preview_delay_ms = db
            .preference("clipboard_hover_preview_delay_ms")?
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|delay| *delay <= MAX_HOVER_PREVIEW_DELAY_MS)
            .unwrap_or(DEFAULT_HOVER_PREVIEW_DELAY_MS);
        options.link_preview_enabled =
            db.preference("clipboard_link_preview_enabled")?.as_deref() != Some("false");
        options.promote_on_paste =
            db.preference("clipboard_promote_on_paste")?.as_deref() != Some("false");
        options.delete_confirm_policy = db
            .preference("clipboard_delete_confirm_policy")?
            .as_deref()
            .and_then(DeleteConfirmPolicy::parse)
            .unwrap_or(DeleteConfirmPolicy::Marked);
        options.keep_search_on_hide = db
            .preference("clipboard_keep_search_on_hide")?
            .is_some_and(|value| value == "true");
        options.keep_filter_on_hide = db
            .preference("clipboard_keep_filter_on_hide")?
            .is_some_and(|value| value == "true");
        options.quick_paste_slot_count = db
            .preference("clipboard_quick_paste_slot_count")?
            .and_then(|value| value.parse::<u8>().ok())
            .filter(|count| *count <= MAX_QUICK_PASTE_SLOT_COUNT)
            .unwrap_or(DEFAULT_QUICK_PASTE_SLOT_COUNT);
        options.clear_on_quit = db
            .preference("clipboard_clear_on_quit")?
            .is_some_and(|value| value == "true");
        options.clear_system_clipboard_on_history_clear = db
            .preference("clipboard_clear_system_clipboard")?
            .is_some_and(|value| value == "true");
        options.sound_feedback_enabled = db
            .preference("clipboard_sound_feedback_enabled")?
            .is_some_and(|value| value == "true");
        options.show_invisible_characters = db
            .preference("clipboard_show_invisible_characters")?
            .is_some_and(|value| value == "true");
        options.max_text_size_mb = db
            .preference("clipboard_max_text_size_mb")?
            .and_then(|value| value.parse::<u32>().ok())
            .and_then(|mb| match mb {
                0 => Some(nami::clipboard::MAX_TEXT_CAPTURE_MB),
                mb if (nami::clipboard::MIN_TEXT_CAPTURE_MB
                    ..=nami::clipboard::MAX_TEXT_CAPTURE_MB)
                    .contains(&mb) =>
                {
                    Some(mb)
                }
                _ => None,
            })
            .unwrap_or(nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB);
        options.max_image_size_mb = db
            .preference("clipboard_max_image_size_mb")?
            .and_then(|value| value.parse::<u32>().ok())
            .and_then(|mb| match mb {
                0 => Some(nami::clipboard::MAX_IMAGE_CAPTURE_MB),
                mb if (nami::clipboard::MIN_IMAGE_CAPTURE_MB
                    ..=nami::clipboard::MAX_IMAGE_CAPTURE_MB)
                    .contains(&mb) =>
                {
                    Some(mb)
                }
                _ => None,
            })
            .unwrap_or(nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB);
        options.search = db
            .preference("clipboard_search_options")?
            .and_then(|value| serde_json::from_str::<ClipboardSearchOptions>(&value).ok())
            .filter(|search| search.has_scope())
            .unwrap_or_default();
        options.records_open_focus = db
            .preference("records_open_focus")?
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default();
        options.preview_lines = RecordPreviewLines {
            clipboard: RecordPreviewLines::load(db)?,
        };
        options.image_height = db
            .preference("clipboard_image_height")?
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|height| (MIN_IMAGE_HEIGHT..=MAX_IMAGE_HEIGHT).contains(height))
            .unwrap_or(DEFAULT_IMAGE_HEIGHT);
        options.record_shortcuts = nami::shortcuts::ClipboardRecordShortcuts::from_store(
            db.preference("clipboard_record_shortcuts")?,
        );
        Ok(options)
    }

    pub(crate) fn excludes(&self, bundle_id: &str) -> bool {
        self.excluded_apps
            .iter()
            .any(|app| app.bundle_id.eq_ignore_ascii_case(bundle_id))
    }

    pub(crate) fn ignores_pasteboard_type(&self, kind: &str) -> bool {
        self.ignored_pasteboard_types
            .iter()
            .any(|entry| entry == kind)
    }

    pub(crate) fn text_filter_snapshot(&self) -> (bool, Vec<regex::Regex>) {
        (self.ignore_secrets, self.compiled_regexps.clone())
    }

    #[cfg(test)]
    pub(crate) fn ignores_text(&self, text: &str) -> bool {
        matches_text_filter(self.ignore_secrets, &self.compiled_regexps, text)
    }

    pub(crate) fn capture_size_limits(&self) -> nami::clipboard::CaptureSizeLimits {
        nami::clipboard::CaptureSizeLimits::from_mb(self.max_text_size_mb, self.max_image_size_mb)
    }

    pub(crate) fn apply_capture_reset(&mut self) {
        self.max_text_size_mb = nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB;
        self.max_image_size_mb = nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB;
    }

    pub(crate) fn apply_behavior_reset(&mut self, clipboard_write: bool, sound_feedback: bool) {
        self.records_open_focus = RecordsOpenFocus::List;
        self.image_height = DEFAULT_IMAGE_HEIGHT;
        self.search = ClipboardSearchOptions::default();
        if clipboard_write {
            self.paste_as_plain_text = false;
        }
        self.left_click_action = ClipboardLeftClickAction::ClickPaste;
        self.middle_click_action = ClipboardMiddleClickAction::None;
        self.hover_preview_enabled = false;
        self.hover_preview_delay_ms = DEFAULT_HOVER_PREVIEW_DELAY_MS;
        self.link_preview_enabled = true;
        self.promote_on_paste = true;
        self.delete_confirm_policy = DeleteConfirmPolicy::Marked;
        self.keep_search_on_hide = false;
        self.keep_filter_on_hide = false;
        self.quick_paste_slot_count = DEFAULT_QUICK_PASTE_SLOT_COUNT;
        if sound_feedback {
            self.sound_feedback_enabled = false;
        }
        self.show_invisible_characters = false;
    }

    pub(crate) fn apply_storage_retention_reset(
        &mut self,
        clipboard_write: bool,
        reset_policy: bool,
    ) {
        self.clear_on_quit = false;
        if clipboard_write {
            self.clear_system_clipboard_on_history_clear = false;
        }
        if reset_policy {
            self.history_policy = HistoryPolicy::default();
        }
    }
}

pub(crate) fn capture_reset_entries() -> Vec<(&'static str, String)> {
    vec![
        (
            "clipboard_recording_types",
            serde_json::to_string(&nami::clipboard::RecordingTypes::default())
                .unwrap_or_else(|_| r#"{"text":true,"image":true,"files":true}"#.into()),
        ),
        (
            "clipboard_max_text_size_mb",
            nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB.to_string(),
        ),
        (
            "clipboard_max_image_size_mb",
            nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB.to_string(),
        ),
    ]
}

pub(crate) fn behavior_reset_entries(
    clipboard_write: bool,
    sound_feedback: bool,
) -> Vec<(&'static str, String)> {
    let mut entries = vec![
        (
            "records_open_focus",
            serde_json::to_string(&RecordsOpenFocus::List).unwrap_or_else(|_| r#""list""#.into()),
        ),
        ("clipboard_image_height", DEFAULT_IMAGE_HEIGHT.to_string()),
        (
            "clipboard_search_options",
            serde_json::to_string(&ClipboardSearchOptions::default()).unwrap_or_else(|_| {
                r#"{"mode":"exact","body":true,"note":true,"imageText":true}"#.into()
            }),
        ),
        (
            "clipboard_left_click_action",
            ClipboardLeftClickAction::ClickPaste.as_str().to_owned(),
        ),
        (
            "clipboard_middle_click_action",
            ClipboardMiddleClickAction::None.as_str().to_owned(),
        ),
        ("clipboard_hover_preview_enabled", "false".into()),
        (
            "clipboard_hover_preview_delay_ms",
            DEFAULT_HOVER_PREVIEW_DELAY_MS.to_string(),
        ),
        ("clipboard_link_preview_enabled", "true".into()),
        ("clipboard_promote_on_paste", "true".into()),
        (
            "clipboard_delete_confirm_policy",
            DeleteConfirmPolicy::Marked.as_str().to_owned(),
        ),
        ("clipboard_keep_search_on_hide", "false".into()),
        ("clipboard_keep_filter_on_hide", "false".into()),
        (
            "clipboard_quick_paste_slot_count",
            DEFAULT_QUICK_PASTE_SLOT_COUNT.to_string(),
        ),
        ("clipboard_show_invisible_characters", "false".into()),
    ];
    if clipboard_write {
        entries.push(("clipboard_paste_as_plain_text", "false".into()));
    }
    if sound_feedback {
        entries.push(("clipboard_sound_feedback_enabled", "false".into()));
    }
    entries
}

pub(crate) fn storage_retention_toggle_entries(
    clipboard_write: bool,
) -> Vec<(&'static str, String)> {
    let mut entries = vec![("clipboard_clear_on_quit", "false".into())];
    if clipboard_write {
        entries.push(("clipboard_clear_system_clipboard", "false".into()));
    }
    entries
}

const MAX_IGNORE_REGEX_SCAN_BYTES: usize = 256 * 1024;

fn bounded_regex_haystack(text: &str) -> &str {
    if text.len() <= MAX_IGNORE_REGEX_SCAN_BYTES {
        return text;
    }
    let mut end = MAX_IGNORE_REGEX_SCAN_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(crate) fn matches_text_filter(
    ignore_secrets: bool,
    regexps: &[regex::Regex],
    text: &str,
) -> bool {
    if ignore_secrets && nami::clipboard::matches_secret_pattern(text) {
        return true;
    }
    if regexps.is_empty() {
        return false;
    }
    let haystack = bounded_regex_haystack(text);
    regexps.iter().any(|regex| regex.is_match(haystack))
}

fn valid_bundle_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
}

fn valid_app(app: &ExcludedApp) -> bool {
    valid_bundle_id(&app.bundle_id) && !app.name.trim().is_empty() && app.name.len() <= 512
}

#[tauri::command]
pub async fn clipboard_options_get(
    window: Webview,
    app: AppHandle,
) -> Result<ClipboardOptions, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    if let Some(error) = nami::lock_or_recover(&state.storage_error).clone() {
        return Err(error);
    }
    let mut options = nami::lock_or_recover(&state.clipboard_options).clone();
    options.excluded_apps = with_app_presentation(options.excluded_apps).await;
    Ok(options)
}

async fn with_app_presentation(apps: Vec<ExcludedApp>) -> Vec<ExcludedApp> {
    if apps.is_empty() {
        return apps;
    }
    let mut display = apps.clone();
    tauri::async_runtime::spawn_blocking(move || {
        for app in &mut display {
            if let Some((name, icon)) = platform::application_presentation(&app.bundle_id) {
                if let Some(name) = name {
                    app.name = name;
                }
                app.icon_data_url = icon;
            }
        }
        display
    })
    .await
    .unwrap_or(apps)
}

async fn change_exclusions(
    app: &AppHandle,
    edit: impl FnOnce(&mut Vec<ExcludedApp>) -> Result<(), String>,
) -> Result<Vec<ExcludedApp>, String> {
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut apps = nami::lock_or_recover(&state.clipboard_options)
        .excluded_apps
        .clone();
    edit(&mut apps)?;
    let value = serde_json::to_string(&apps).map_err(|_| "storage_record")?;
    database(app, move |db| {
        db.preference_set("clipboard_excluded_apps", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).excluded_apps = apps.clone();
    Ok(apps)
}

#[tauri::command]
pub async fn clipboard_excluded_app_pick(
    window: Webview,
    app: AppHandle,
) -> Result<Option<Vec<ExcludedApp>>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let parent = window.window();
    let zh =
        crate::tray_menu::is_zh_locale(&nami::lock_or_recover(&app.state::<AppState>().locale));
    let (sender, receiver) = tokio::sync::oneshot::channel();
    on_main(&app, move |_| {
        platform::pick_excluded_app(&parent, zh, move |result| {
            let _ = sender.send(result);
        })
    })
    .await??;
    let Some(selected) = receiver.await.map_err(|_| "clipboard_manage_apps")?? else {
        return Ok(None);
    };
    if !valid_app(&selected) {
        return Err("clipboard_invalid_app".into());
    }
    let apps = change_exclusions(&app, |apps| {
        if !apps
            .iter()
            .any(|app| app.bundle_id.eq_ignore_ascii_case(&selected.bundle_id))
        {
            if apps.len() >= 256 {
                return Err("clipboard_exclusions_full".into());
            }
            apps.push(selected);
        }
        Ok(())
    })
    .await?;
    Ok(Some(with_app_presentation(apps).await))
}

#[tauri::command]
pub async fn clipboard_excluded_app_remove(
    window: Webview,
    app: AppHandle,
    bundle_id: String,
) -> Result<Vec<ExcludedApp>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    if !valid_bundle_id(&bundle_id) {
        return Err("invalid_argument".into());
    }
    let apps = change_exclusions(&app, |apps| {
        apps.retain(|app| !app.bundle_id.eq_ignore_ascii_case(&bundle_id));
        Ok(())
    })
    .await?;
    Ok(with_app_presentation(apps).await)
}

#[tauri::command]
pub async fn clipboard_capture_set(
    window: Webview,
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    authorize(&window, &["settings", "clipboard", "translation"])?;
    set_recording(&app, Some(enabled)).await
}

#[tauri::command]
pub async fn clipboard_capture_limits_set(
    window: Webview,
    app: AppHandle,
    max_text_size_mb: Option<u32>,
    max_image_size_mb: Option<u32>,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    if max_text_size_mb.is_none() && max_image_size_mb.is_none() {
        return Err("invalid_argument".into());
    }
    if max_text_size_mb.is_some_and(|mb| {
        !(nami::clipboard::MIN_TEXT_CAPTURE_MB..=nami::clipboard::MAX_TEXT_CAPTURE_MB).contains(&mb)
    }) || max_image_size_mb.is_some_and(|mb| {
        !(nami::clipboard::MIN_IMAGE_CAPTURE_MB..=nami::clipboard::MAX_IMAGE_CAPTURE_MB)
            .contains(&mb)
    }) {
        return Err("invalid_argument".into());
    }
    let mut entries: Vec<(&'static str, String)> = Vec::with_capacity(2);
    if let Some(mb) = max_text_size_mb {
        entries.push(("clipboard_max_text_size_mb", mb.to_string()));
    }
    if let Some(mb) = max_image_size_mb {
        entries.push(("clipboard_max_image_size_mb", mb.to_string()));
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    database(&app, move |db| db.preferences_set_batch(&entries)).await?;
    {
        let mut options = nami::lock_or_recover(&state.clipboard_options);
        if let Some(mb) = max_text_size_mb {
            options.max_text_size_mb = mb;
        }
        if let Some(mb) = max_image_size_mb {
            options.max_image_size_mb = mb;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn clipboard_ignored_type_add(
    window: Webview,
    app: AppHandle,
    pasteboard_type: String,
) -> Result<Vec<String>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let kind = pasteboard_type.trim().to_owned();
    if !nami::clipboard::valid_pasteboard_type(&kind) {
        return Err("clipboard_invalid_pasteboard_type".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut types = nami::lock_or_recover(&state.clipboard_options)
        .ignored_pasteboard_types
        .clone();
    if !types.iter().any(|existing| existing == &kind) {
        if types.len() >= nami::clipboard::MAX_IGNORED_PASTEBOARD_TYPES {
            return Err("clipboard_exclusions_full".into());
        }
        types.push(kind);
    }
    let value = serde_json::to_string(&types).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_ignored_pasteboard_types", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).ignored_pasteboard_types = types.clone();
    Ok(types)
}

#[tauri::command]
pub async fn clipboard_ignored_type_remove(
    window: Webview,
    app: AppHandle,
    pasteboard_type: String,
) -> Result<Vec<String>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut types = nami::lock_or_recover(&state.clipboard_options)
        .ignored_pasteboard_types
        .clone();
    types.retain(|existing| existing != &pasteboard_type);
    let value = serde_json::to_string(&types).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_ignored_pasteboard_types", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).ignored_pasteboard_types = types.clone();
    Ok(types)
}

#[tauri::command]
pub async fn clipboard_ignored_type_update(
    window: Webview,
    app: AppHandle,
    old_pasteboard_type: String,
    new_pasteboard_type: String,
) -> Result<Vec<String>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let next_kind = new_pasteboard_type.trim().to_owned();
    if !nami::clipboard::valid_pasteboard_type(&next_kind) {
        return Err("clipboard_invalid_pasteboard_type".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut types = nami::lock_or_recover(&state.clipboard_options)
        .ignored_pasteboard_types
        .clone();
    let Some(index) = types
        .iter()
        .position(|existing| existing == &old_pasteboard_type)
    else {
        return Ok(types);
    };
    if types
        .iter()
        .enumerate()
        .any(|(i, existing)| i != index && existing == &next_kind)
    {
        types.remove(index);
    } else {
        types[index] = next_kind;
    }
    let value = serde_json::to_string(&types).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_ignored_pasteboard_types", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).ignored_pasteboard_types = types.clone();
    Ok(types)
}

fn reset_ignored_pasteboard_types_list(current: &[String]) -> Vec<String> {
    let mut types: Vec<String> = nami::clipboard::DEFAULT_IGNORED_PASTEBOARD_TYPES
        .into_iter()
        .map(str::to_owned)
        .collect();
    if current
        .iter()
        .any(|existing| existing == nami::clipboard::UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE)
    {
        types.push(nami::clipboard::UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE.to_owned());
    }
    types
}

#[tauri::command]
pub async fn clipboard_ignored_types_reset(
    window: Webview,
    app: AppHandle,
) -> Result<Vec<String>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let current = nami::lock_or_recover(&state.clipboard_options)
        .ignored_pasteboard_types
        .clone();
    let types = reset_ignored_pasteboard_types_list(&current);
    let value = serde_json::to_string(&types).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_ignored_pasteboard_types", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).ignored_pasteboard_types = types.clone();
    Ok(types)
}

#[tauri::command]
pub async fn clipboard_ignore_secrets_set(
    window: Webview,
    app: AppHandle,
    enabled: bool,
) -> Result<bool, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let value = enabled.to_string();
    database(&app, move |db| {
        db.preference_set("clipboard_ignore_secrets", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).ignore_secrets = enabled;
    Ok(enabled)
}

#[tauri::command]
pub async fn clipboard_ignored_regex_add(
    window: Webview,
    app: AppHandle,
    pattern: String,
) -> Result<Vec<String>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let compiled = nami::clipboard::compile_ignored_regex(&pattern)?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut patterns = nami::lock_or_recover(&state.clipboard_options)
        .ignored_regexps
        .clone();
    let added = !patterns.iter().any(|existing| existing == &pattern);
    if added {
        if patterns.len() >= nami::clipboard::MAX_IGNORED_REGEXPS {
            return Err("clipboard_exclusions_full".into());
        }
        patterns.push(pattern);
    }
    let value = serde_json::to_string(&patterns).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_ignored_regexps", &value)
    })
    .await?;
    {
        let mut options = nami::lock_or_recover(&state.clipboard_options);
        options.ignored_regexps = patterns.clone();
        if added {
            options.compiled_regexps.push(compiled);
        }
    }
    Ok(patterns)
}

#[tauri::command]
pub async fn clipboard_ignored_regex_remove(
    window: Webview,
    app: AppHandle,
    pattern: String,
) -> Result<Vec<String>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut patterns = nami::lock_or_recover(&state.clipboard_options)
        .ignored_regexps
        .clone();
    patterns.retain(|existing| existing != &pattern);
    let compiled = patterns
        .iter()
        .filter_map(|entry| nami::clipboard::compile_ignored_regex(entry).ok())
        .collect::<Vec<_>>();
    let value = serde_json::to_string(&patterns).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_ignored_regexps", &value)
    })
    .await?;
    {
        let mut options = nami::lock_or_recover(&state.clipboard_options);
        options.ignored_regexps = patterns.clone();
        options.compiled_regexps = compiled;
    }
    Ok(patterns)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClipboardControls {
    search: ClipboardSearchOptions,
    records_open_focus: RecordsOpenFocus,
    preview_lines: RecordPreviewLines,
    image_height: u16,
    left_click_action: ClipboardLeftClickAction,
    middle_click_action: ClipboardMiddleClickAction,
    hover_preview_enabled: bool,
    hover_preview_delay_ms: u32,
    link_preview_enabled: bool,
    promote_on_paste: bool,
    delete_confirm_policy: DeleteConfirmPolicy,
    keep_search_on_hide: bool,
    keep_filter_on_hide: bool,
    quick_paste_slot_count: u8,
    clear_on_quit: bool,
    clear_system_clipboard_on_history_clear: bool,
    sound_feedback_enabled: bool,
    show_invisible_characters: bool,
    shortcuts: nami::shortcuts::ClipboardRecordShortcuts,
}

impl ClipboardOptions {
    pub(crate) fn controls(&self) -> ClipboardControls {
        ClipboardControls {
            search: self.search,
            records_open_focus: self.records_open_focus,
            preview_lines: self.preview_lines.clone(),
            image_height: self.image_height,
            left_click_action: self.left_click_action,
            middle_click_action: self.middle_click_action,
            hover_preview_enabled: self.hover_preview_enabled,
            hover_preview_delay_ms: self.hover_preview_delay_ms,
            link_preview_enabled: self.link_preview_enabled,
            promote_on_paste: self.promote_on_paste,
            delete_confirm_policy: self.delete_confirm_policy,
            keep_search_on_hide: self.keep_search_on_hide,
            keep_filter_on_hide: self.keep_filter_on_hide,
            quick_paste_slot_count: self.quick_paste_slot_count,
            clear_on_quit: self.clear_on_quit,
            clear_system_clipboard_on_history_clear: self.clear_system_clipboard_on_history_clear,
            sound_feedback_enabled: self.sound_feedback_enabled,
            show_invisible_characters: self.show_invisible_characters,
            shortcuts: self.record_shortcuts.clone(),
        }
    }
}

pub(crate) fn publish_controls(app: &AppHandle, state: &AppState) {
    let controls = nami::lock_or_recover(&state.clipboard_options).controls();
    let _ = app.emit("clipboard_controls_changed", controls);
}

#[tauri::command]
pub async fn clipboard_record_shortcut_set(
    window: Webview,
    app: AppHandle,
    action: nami::shortcuts::ClipboardRecordAction,
    binding: Option<nami::shortcuts::KeyBinding>,
    enabled: Option<bool>,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let clipboard = nami::lock_or_recover(&state.clipboard_shortcut)
        .binding
        .clone();
    let preferences = nami::lock_or_recover(&state.translation_preferences)
        .shortcuts
        .clone();
    let reserved = std::iter::once(clipboard.as_ref())
        .chain(preferences.bindings_for_record(action).map(Some))
        .collect::<Vec<_>>();
    let (mut shortcuts, slot_count) = {
        let options = nami::lock_or_recover(&state.clipboard_options);
        (
            options.record_shortcuts.clone(),
            options.quick_paste_slot_count,
        )
    };
    shortcuts.set_for_slots(action, binding, enabled, &reserved, slot_count)?;
    let value = serde_json::to_string(&shortcuts).map_err(|_| "storage_record")?;
    let letters_changed = database(&app, move |db| {
        db.preference_set("clipboard_record_shortcuts", &value)?;
        db.reconcile_pin_paste_keys()
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).record_shortcuts = shortcuts;
    publish_controls(&app, &state);
    if letters_changed {
        changed_immediate(&app)?;
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum BehaviorUpdate {
    PasteAsPlainText(bool),
    HoverPreviewEnabled(bool),
    HoverPreviewDelayMs(u32),
    LeftClickAction(ClipboardLeftClickAction),
    MiddleClickAction(ClipboardMiddleClickAction),
    PromoteOnPaste(bool),
    DeleteConfirmPolicy(DeleteConfirmPolicy),
    KeepSearchOnHide(bool),
    KeepFilterOnHide(bool),
    QuickPasteSlotCount(u8),
    ClearOnQuit(bool),
    ClearSystemClipboardOnHistoryClear(bool),
    SoundFeedbackEnabled(bool),
    ShowInvisibleCharacters(bool),
}

#[allow(clippy::too_many_arguments)]
fn resolve_behavior_update(
    paste_as_plain_text: Option<bool>,
    hover_preview_enabled: Option<bool>,
    hover_preview_delay_ms: Option<u32>,
    left_click_action: Option<ClipboardLeftClickAction>,
    middle_click_action: Option<ClipboardMiddleClickAction>,
    promote_on_paste: Option<bool>,
    delete_confirm_policy: Option<DeleteConfirmPolicy>,
    keep_search_on_hide: Option<bool>,
    keep_filter_on_hide: Option<bool>,
    quick_paste_slot_count: Option<u8>,
    clear_on_quit: Option<bool>,
    clear_system_clipboard_on_history_clear: Option<bool>,
    sound_feedback_enabled: Option<bool>,
    show_invisible_characters: Option<bool>,
) -> Result<(&'static str, String, bool, BehaviorUpdate), String> {
    let mut selected: Option<(&'static str, String, bool, BehaviorUpdate)> = None;
    let mut push = |entry: (&'static str, String, bool, BehaviorUpdate)| -> Result<(), String> {
        if selected.is_some() {
            return Err("invalid_argument".into());
        }
        selected = Some(entry);
        Ok(())
    };

    if let Some(plain) = paste_as_plain_text {
        push((
            "clipboard_paste_as_plain_text",
            plain.to_string(),
            false,
            BehaviorUpdate::PasteAsPlainText(plain),
        ))?;
    }
    if let Some(enabled) = hover_preview_enabled {
        push((
            "clipboard_hover_preview_enabled",
            enabled.to_string(),
            true,
            BehaviorUpdate::HoverPreviewEnabled(enabled),
        ))?;
    }
    if let Some(delay_ms) = hover_preview_delay_ms {
        if delay_ms > MAX_HOVER_PREVIEW_DELAY_MS {
            return Err("invalid_argument".into());
        }
        push((
            "clipboard_hover_preview_delay_ms",
            delay_ms.to_string(),
            true,
            BehaviorUpdate::HoverPreviewDelayMs(delay_ms),
        ))?;
    }
    if let Some(action) = left_click_action {
        push((
            "clipboard_left_click_action",
            action.as_str().to_owned(),
            true,
            BehaviorUpdate::LeftClickAction(action),
        ))?;
    }
    if let Some(action) = middle_click_action {
        push((
            "clipboard_middle_click_action",
            action.as_str().to_owned(),
            true,
            BehaviorUpdate::MiddleClickAction(action),
        ))?;
    }
    if let Some(promote) = promote_on_paste {
        push((
            "clipboard_promote_on_paste",
            promote.to_string(),
            true,
            BehaviorUpdate::PromoteOnPaste(promote),
        ))?;
    }
    if let Some(policy) = delete_confirm_policy {
        push((
            "clipboard_delete_confirm_policy",
            policy.as_str().to_owned(),
            true,
            BehaviorUpdate::DeleteConfirmPolicy(policy),
        ))?;
    }
    if let Some(keep_search) = keep_search_on_hide {
        push((
            "clipboard_keep_search_on_hide",
            keep_search.to_string(),
            true,
            BehaviorUpdate::KeepSearchOnHide(keep_search),
        ))?;
    }
    if let Some(keep_filter) = keep_filter_on_hide {
        push((
            "clipboard_keep_filter_on_hide",
            keep_filter.to_string(),
            true,
            BehaviorUpdate::KeepFilterOnHide(keep_filter),
        ))?;
    }
    if let Some(slot_count) = quick_paste_slot_count {
        if slot_count > MAX_QUICK_PASTE_SLOT_COUNT {
            return Err("invalid_argument".into());
        }
        push((
            "clipboard_quick_paste_slot_count",
            slot_count.to_string(),
            true,
            BehaviorUpdate::QuickPasteSlotCount(slot_count),
        ))?;
    }
    if let Some(clear_quit) = clear_on_quit {
        push((
            "clipboard_clear_on_quit",
            clear_quit.to_string(),
            true,
            BehaviorUpdate::ClearOnQuit(clear_quit),
        ))?;
    }
    if let Some(clear_sys) = clear_system_clipboard_on_history_clear {
        push((
            "clipboard_clear_system_clipboard",
            clear_sys.to_string(),
            true,
            BehaviorUpdate::ClearSystemClipboardOnHistoryClear(clear_sys),
        ))?;
    }
    if let Some(sound) = sound_feedback_enabled {
        push((
            "clipboard_sound_feedback_enabled",
            sound.to_string(),
            true,
            BehaviorUpdate::SoundFeedbackEnabled(sound),
        ))?;
    }
    if let Some(show_invis) = show_invisible_characters {
        push((
            "clipboard_show_invisible_characters",
            show_invis.to_string(),
            true,
            BehaviorUpdate::ShowInvisibleCharacters(show_invis),
        ))?;
    }

    selected.ok_or_else(|| "invalid_argument".into())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn clipboard_behavior_set(
    window: Webview,
    app: AppHandle,
    paste_as_plain_text: Option<bool>,
    hover_preview_enabled: Option<bool>,
    hover_preview_delay_ms: Option<u32>,
    left_click_action: Option<ClipboardLeftClickAction>,
    middle_click_action: Option<ClipboardMiddleClickAction>,
    promote_on_paste: Option<bool>,
    delete_confirm_policy: Option<DeleteConfirmPolicy>,
    keep_search_on_hide: Option<bool>,
    keep_filter_on_hide: Option<bool>,
    quick_paste_slot_count: Option<u8>,
    clear_on_quit: Option<bool>,
    clear_system_clipboard_on_history_clear: Option<bool>,
    sound_feedback_enabled: Option<bool>,
    show_invisible_characters: Option<bool>,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let caps = platform::capabilities();
    if (paste_as_plain_text.is_some() || clear_system_clipboard_on_history_clear.is_some())
        && !caps.clipboard_write
    {
        return Err("platform_unavailable".into());
    }
    if sound_feedback_enabled.is_some() && !caps.sound_feedback {
        return Err("platform_unavailable".into());
    }
    let (key, value, broadcast, update) = resolve_behavior_update(
        paste_as_plain_text,
        hover_preview_enabled,
        hover_preview_delay_ms,
        left_click_action,
        middle_click_action,
        promote_on_paste,
        delete_confirm_policy,
        keep_search_on_hide,
        keep_filter_on_hide,
        quick_paste_slot_count,
        clear_on_quit,
        clear_system_clipboard_on_history_clear,
        sound_feedback_enabled,
        show_invisible_characters,
    )?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    database(&app, move |db| db.preference_set(key, &value)).await?;
    {
        let mut options = nami::lock_or_recover(&state.clipboard_options);
        match update {
            BehaviorUpdate::PasteAsPlainText(plain) => options.paste_as_plain_text = plain,
            BehaviorUpdate::HoverPreviewEnabled(enabled) => options.hover_preview_enabled = enabled,
            BehaviorUpdate::HoverPreviewDelayMs(delay_ms) => {
                options.hover_preview_delay_ms = delay_ms
            }
            BehaviorUpdate::LeftClickAction(action) => options.left_click_action = action,
            BehaviorUpdate::MiddleClickAction(action) => options.middle_click_action = action,
            BehaviorUpdate::PromoteOnPaste(promote) => options.promote_on_paste = promote,
            BehaviorUpdate::DeleteConfirmPolicy(policy) => options.delete_confirm_policy = policy,
            BehaviorUpdate::KeepSearchOnHide(keep_search) => {
                options.keep_search_on_hide = keep_search
            }
            BehaviorUpdate::KeepFilterOnHide(keep_filter) => {
                options.keep_filter_on_hide = keep_filter
            }
            BehaviorUpdate::QuickPasteSlotCount(slot_count) => {
                options.quick_paste_slot_count = slot_count
            }
            BehaviorUpdate::ClearOnQuit(clear_quit) => options.clear_on_quit = clear_quit,
            BehaviorUpdate::ClearSystemClipboardOnHistoryClear(clear_sys) => {
                options.clear_system_clipboard_on_history_clear = clear_sys
            }
            BehaviorUpdate::SoundFeedbackEnabled(sound) => options.sound_feedback_enabled = sound,
            BehaviorUpdate::ShowInvisibleCharacters(show_invis) => {
                options.show_invisible_characters = show_invis
            }
        }
    }
    if broadcast {
        publish_controls(&app, &state);
    }
    Ok(())
}

#[tauri::command]
pub async fn clipboard_link_preview_set(
    window: Webview,
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let value = enabled.to_string();
    database(&app, move |db| {
        db.preference_set("clipboard_link_preview_enabled", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).link_preview_enabled = enabled;
    if enabled {
        state.link_preview.reset_favicon_state();
    } else {
        state.link_preview.on_clipboard_hidden();
        crate::link_preview::clear_http_clients();
    }
    publish_controls(&app, &state);
    Ok(())
}

#[tauri::command]
pub async fn clipboard_search_set(
    window: Webview,
    app: AppHandle,
    search: ClipboardSearchOptions,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !search.has_scope() {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let value = serde_json::to_string(&search).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_search_options", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).search = search;
    publish_controls(&app, &state);
    Ok(())
}

#[tauri::command]
pub async fn records_open_focus_set(
    window: Webview,
    app: AppHandle,
    focus: RecordsOpenFocus,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let value = serde_json::to_string(&focus).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("records_open_focus", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).records_open_focus = focus;
    publish_controls(&app, &state);
    Ok(())
}

#[tauri::command]
pub async fn records_preview_lines_set(
    window: Webview,
    app: AppHandle,
    lines: u8,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !(1..=3).contains(&lines) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    database(&app, move |db| {
        db.preference_set("clipboard_preview_lines", &lines.to_string())
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options)
        .preview_lines
        .clipboard = lines;
    publish_controls(&app, &state);
    Ok(())
}

#[tauri::command]
pub async fn records_image_height_set(
    window: Webview,
    app: AppHandle,
    height: u16,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !(MIN_IMAGE_HEIGHT..=MAX_IMAGE_HEIGHT).contains(&height) {
        return Err("invalid_argument".into());
    }
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    database(&app, move |db| {
        db.preference_set("clipboard_image_height", &height.to_string())
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).image_height = height;
    publish_controls(&app, &state);
    Ok(())
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StorageUsageSnapshot {
    pub bytes: u64,
    pub breakdown: ClipboardStorageBreakdown,
    pub cache_bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StorageInfo {
    bytes: u64,
    breakdown: ClipboardStorageBreakdown,
    cache_bytes: u64,
    limit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_age_days: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_storage_mb: Option<u32>,
    auto_cleanup_interval_hours: u32,
}

// Size of the image store, including files left behind by a failed cleanup. No external file paths.
fn image_bytes(root: &Path) -> Result<u64, String> {
    use std::fs::{read_dir, symlink_metadata};
    use std::io::ErrorKind;
    for directory in [root.to_path_buf(), root.join("origin")] {
        match symlink_metadata(directory) {
            Ok(info) if info.is_dir() => (),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
            _ => return Err("storage_path".into()),
        }
    }
    let read_error = |_| "storage_unavailable";
    let mut bytes = 0u64;
    for bucket in read_dir(root.join("origin")).map_err(read_error)? {
        let bucket = bucket.map_err(read_error)?;
        if !bucket.file_type().map_err(read_error)?.is_dir() {
            continue;
        }
        for file in read_dir(bucket.path()).map_err(read_error)? {
            let file = file.map_err(read_error)?;
            if file.file_type().map_err(read_error)?.is_file() {
                match file.metadata() {
                    Ok(info) => bytes = bytes.saturating_add(info.len()),
                    Err(error) if error.kind() == ErrorKind::NotFound => (),
                    Err(error) => return Err(read_error(error).into()),
                }
            }
        }
    }
    Ok(bytes)
}

impl StorageInfo {
    fn from_parts(usage: StorageUsageSnapshot, policy: HistoryPolicy) -> Self {
        Self {
            bytes: usage.bytes,
            breakdown: usage.breakdown,
            cache_bytes: usage.cache_bytes,
            limit: policy.limit,
            max_age_days: policy.max_age_days,
            max_storage_mb: policy.max_storage_mb,
            auto_cleanup_interval_hours: policy.auto_cleanup_interval_hours,
        }
    }
}

async fn build_storage_usage(
    app: &AppHandle,
    mut breakdown: ClipboardStorageBreakdown,
) -> Result<StorageUsageSnapshot, String> {
    let root = image_root(app)?;
    let app_for_cache = app.clone();
    let (media, cache_bytes) = tauri::async_runtime::spawn_blocking(move || {
        Ok::<_, String>((
            image_bytes(&root)?,
            crate::media::app_cache_bytes(&app_for_cache),
        ))
    })
    .await
    .map_err(|_| "storage_worker")??;
    breakdown.image.bytes = breakdown.image.bytes.saturating_add(media);
    Ok(StorageUsageSnapshot {
        bytes: breakdown.total_bytes().saturating_add(cache_bytes),
        breakdown,
        cache_bytes,
    })
}

pub(crate) async fn storage_usage_snapshot(
    app: &AppHandle,
) -> Result<StorageUsageSnapshot, String> {
    let breakdown = database(app, |db| db.clipboard_storage_breakdown()).await?;
    build_storage_usage(app, breakdown).await
}

async fn publish_storage_usage(app: &AppHandle, usage: StorageUsageSnapshot) {
    let state = app.state::<AppState>();
    let revision = state.clipboard_revision.load(Ordering::SeqCst);
    *nami::lock_or_recover(&state.tray_storage_snapshot) = Some(usage);
    state.tray_disk_revision.store(revision, Ordering::SeqCst);
    let _ = app.emit("records_storage_changed", usage);
    let sync_app = app.clone();
    let _ = on_main(app, move |_| crate::tray_menu::sync(&sync_app)).await;
}

#[tauri::command]
pub async fn records_storage_info(window: Webview, app: AppHandle) -> Result<StorageInfo, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let current_rev = state.clipboard_revision.load(Ordering::SeqCst);
    let cached = if state.tray_disk_revision.load(Ordering::SeqCst) == current_rev {
        *nami::lock_or_recover(&state.tray_storage_snapshot)
    } else {
        None
    };
    if let Some(mut usage) = cached {
        let app_for_cache = app.clone();
        let (policy, cache_bytes) = tokio::join!(
            database(&app, |db| db.clipboard_history_policy()),
            async move {
                tauri::async_runtime::spawn_blocking(move || {
                    crate::media::app_cache_bytes(&app_for_cache)
                })
                .await
                .unwrap_or(usage.cache_bytes)
            }
        );
        let policy = policy?;
        let cache_changed = cache_bytes != usage.cache_bytes;
        usage.cache_bytes = cache_bytes;
        usage.bytes = usage.breakdown.total_bytes().saturating_add(cache_bytes);
        if cache_changed && state.clipboard_revision.load(Ordering::SeqCst) == current_rev {
            *nami::lock_or_recover(&state.tray_storage_snapshot) = Some(usage);
            let sync_app = app.clone();
            let _ = on_main(&app, move |_| crate::tray_menu::sync(&sync_app)).await;
        }
        return Ok(StorageInfo::from_parts(usage, policy));
    }
    let generation = state
        .tray_disk_refresh_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let revision = state.clipboard_revision.load(Ordering::SeqCst);
    let (breakdown, policy) = database(&app, move |db| {
        Ok((
            db.clipboard_storage_breakdown()?,
            db.clipboard_history_policy()?,
        ))
    })
    .await?;
    let usage = build_storage_usage(&app, breakdown).await?;
    if state.tray_disk_refresh_generation.load(Ordering::SeqCst) == generation
        && state.clipboard_revision.load(Ordering::SeqCst) == revision
    {
        *nami::lock_or_recover(&state.tray_storage_snapshot) = Some(usage);
        state.tray_disk_revision.store(revision, Ordering::SeqCst);
        let sync_app = app.clone();
        let _ = on_main(&app, move |_| crate::tray_menu::sync(&sync_app)).await;
    }
    Ok(StorageInfo::from_parts(usage, policy))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CleanupResult {
    removed: usize,
    reclaimed_bytes: u64,
    cache_cleared: bool,
    media_cleanup_failed: bool,
}

#[tauri::command]
pub async fn records_cleanup_preview(
    window: Webview,
    app: AppHandle,
    policy: Option<HistoryPolicy>,
) -> Result<CleanupPreview, String> {
    authorize(&window, &["settings"])?;
    let _task_guard = crate::StorageTaskGuard::new(&app);
    let root = image_root(&app).ok();
    let mut preview = database(&app, move |db| {
        db.records_cleanup_preview_with_media(policy, root.as_deref())
    })
    .await?;
    if policy.is_none() {
        let app_for_cache = app.clone();
        let cache_bytes = tauri::async_runtime::spawn_blocking(move || {
            crate::media::app_cache_bytes(&app_for_cache)
        })
        .await
        .unwrap_or(0);
        preview.cache_bytes = Some(cache_bytes);
    }
    Ok(preview)
}

#[tauri::command]
pub async fn records_cleanup_apply(
    window: Webview,
    app: AppHandle,
    policy: Option<HistoryPolicy>,
    categories: Option<u8>,
    clear_cache: Option<bool>,
    token: String,
) -> Result<CleanupResult, String> {
    authorize(&window, &["settings"])?;
    let categories = categories.unwrap_or(0);
    let clear_cache = clear_cache.unwrap_or(false);
    if (policy.is_some() && (categories != 0 || clear_cache))
        || (policy.is_none() && categories == 0 && !clear_cache)
    {
        return Err("invalid_argument".into());
    }
    if (policy.is_some() || categories > 0)
        && (token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err("invalid_argument".into());
    }
    let _task_guard = crate::StorageTaskGuard::new(&app);
    if policy.is_none() && categories == 0 && clear_cache {
        let cleared_bytes = crate::media::clear_all_app_caches(&app).await;
        if let Ok(after_usage) = storage_usage_snapshot(&app).await {
            publish_storage_usage(&app, after_usage).await;
        } else {
            crate::tray_menu::refresh_disk_usage(&app, 100);
        }
        return Ok(CleanupResult {
            removed: 0,
            reclaimed_bytes: cleared_bytes,
            cache_cleared: true,
            media_cleanup_failed: false,
        });
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let result = cleanup_locked(&app, policy, categories, clear_cache, Some(token), true).await?;
    if let Some(policy) = policy {
        nami::lock_or_recover(&state.clipboard_options).history_policy = policy;
        *nami::lock_or_recover(&state.last_heavy_retention_sweep) = None;
        state.cleanup_schedule_notify.notify_one();
    }
    Ok(result)
}

async fn finalize_cleanup_usage<F, Fut>(
    notify: bool,
    removed: usize,
    has_images: bool,
    clear_cache: bool,
    before_bytes: Option<u64>,
    cleared_cache_bytes: u64,
    fetch_and_publish: F,
) -> u64
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Option<u64>>,
{
    if !notify || (removed == 0 && !has_images && !clear_cache) {
        return cleared_cache_bytes;
    }
    if let Some(after_bytes) = fetch_and_publish().await {
        if let Some(before) = before_bytes {
            return before.saturating_sub(after_bytes).max(cleared_cache_bytes);
        }
    }
    cleared_cache_bytes
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CleanupClipboardAction {
    None,
    RefreshVersion,
    ClearAndSync,
}

pub(crate) fn decide_cleanup_clipboard_action(
    policy: Option<HistoryPolicy>,
    categories: u8,
    removed: usize,
    clear_system_clipboard_on_history_clear: bool,
    clipboard_write_capable: bool,
) -> CleanupClipboardAction {
    if removed == 0 || !clipboard_write_capable {
        return CleanupClipboardAction::None;
    }
    if policy.is_none() && categories > 0 && clear_system_clipboard_on_history_clear {
        CleanupClipboardAction::ClearAndSync
    } else {
        CleanupClipboardAction::RefreshVersion
    }
}

pub(crate) fn should_play_clipboard_feedback_sound(enabled: bool, supported: bool) -> bool {
    enabled && supported
}

pub(crate) fn maybe_play_clipboard_feedback_sound(app: &AppHandle) {
    let enabled =
        nami::lock_or_recover(&app.state::<AppState>().clipboard_options).sound_feedback_enabled;
    if should_play_clipboard_feedback_sound(enabled, platform::capabilities().sound_feedback) {
        platform::play_clipboard_feedback_sound();
    }
}

pub(crate) fn run_quit_history_cleanup(
    database: &std::sync::Mutex<Option<HistoryDatabase>>,
    image_root: &Path,
    thumb_cache_dir: Option<&Path>,
    backup_image_gate: &crate::backup_runtime::BackupImageGate,
) -> Result<usize, String> {
    if backup_image_gate.defer_pending_deletion_if_exporting() {
        return Ok(0);
    }
    let (removed, removed_files, pending) = {
        let mut guard = nami::lock_or_recover(database);
        let Some(db) = guard.as_mut() else {
            return Ok(0);
        };
        let preview = db.records_cleanup_preview_with_media(None, Some(image_root))?;
        let (removed, images, removed_files) =
            db.clipboard_cleanup_with_media_info(None, 1, Some(&preview.token), Some(image_root))?;
        let pending = if removed > 0 || !images.is_empty() {
            db.pending_clipboard_image_deletions()?
        } else {
            Vec::new()
        };
        (removed, removed_files, pending)
    };
    if !pending.is_empty() && !backup_image_gate.defer_pending_deletion_if_exporting() {
        let (complete, _failed) =
            nami::database::unlink_pending_clipboard_images(image_root, pending);
        if !complete.is_empty() {
            if let Some(thumbs) = thumb_cache_dir {
                crate::media::remove_thumbs_for_image_paths_in(thumbs, &complete);
            }
            let mut guard = nami::lock_or_recover(database);
            if let Some(db) = guard.as_mut() {
                db.acknowledge_clipboard_image_deletions(&complete)?;
            }
        }
    }
    if removed_files {
        if let Some(thumbs) = thumb_cache_dir {
            crate::media::remove_file_thumbs_in(thumbs);
        }
    }
    Ok(removed)
}

pub(crate) async fn cleanup_locked(
    app: &AppHandle,
    policy: Option<HistoryPolicy>,
    categories: u8,
    clear_cache: bool,
    token: Option<String>,
    notify: bool,
) -> Result<CleanupResult, String> {
    if policy.is_none() && categories == 0 && clear_cache {
        let cleared_bytes = crate::media::clear_all_app_caches(app).await;
        if notify {
            if let Ok(after_usage) = storage_usage_snapshot(app).await {
                publish_storage_usage(app, after_usage).await;
            } else {
                crate::tray_menu::refresh_disk_usage(app, 100);
            }
        }
        return Ok(CleanupResult {
            removed: 0,
            reclaimed_bytes: cleared_bytes,
            cache_cleared: true,
            media_cleanup_failed: false,
        });
    }

    let before_bytes = if notify {
        storage_usage_snapshot(app)
            .await
            .ok()
            .map(|usage| usage.bytes)
    } else {
        None
    };
    let root = image_root(app)?;
    let root_for_db = root.clone();
    let (removed, images, removed_files) = database(app, move |db| {
        db.clipboard_cleanup_with_media_info(
            policy,
            categories,
            token.as_deref(),
            Some(&root_for_db),
        )
    })
    .await?;
    // The transaction is committed. Notify records even if the filesystem is temporarily inaccessible.
    let cleared_cache_bytes = if clear_cache {
        crate::media::clear_all_app_caches(app).await
    } else {
        if !images.is_empty() {
            app.state::<AppState>().verified_image_cache.clear();
        }
        if removed_files {
            crate::media::remove_file_thumbs_async(app).await;
        }
        if notify && removed > 0 {
            let root = crate::link_preview::cache_root(app);
            let app_for_lp = app.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                app_for_lp
                    .state::<AppState>()
                    .link_preview
                    .clear_all_caches(root.as_deref())
            })
            .await;
            crate::link_preview::emit_cache_cleared(app);
        }
        0
    };
    if notify && removed > 0 {
        let _ = changed_immediate(app);
    }
    let clear_system_clipboard = nami::lock_or_recover(&app.state::<AppState>().clipboard_options)
        .clear_system_clipboard_on_history_clear;
    let clipboard_sync = match decide_cleanup_clipboard_action(
        policy,
        categories,
        removed,
        clear_system_clipboard,
        platform::capabilities().clipboard_write,
    ) {
        CleanupClipboardAction::ClearAndSync => Some(true),
        CleanupClipboardAction::RefreshVersion => Some(false),
        CleanupClipboardAction::None => None,
    };
    if let Some(should_clear) = clipboard_sync {
        let _ = on_main(app, move |app| {
            let version = if should_clear {
                platform::clear_clipboard().unwrap_or_else(|_| platform::clipboard_version())
            } else {
                platform::clipboard_version()
            };
            app.state::<AppState>()
                .clipboard_version
                .store(version, Ordering::SeqCst);
        })
        .await;
    }
    let media_cleanup_failed = if notify || !images.is_empty() {
        retry_image_deletions_locked(app, root)
            .await
            .unwrap_or(true)
    } else {
        false
    };
    let reclaimed_bytes = finalize_cleanup_usage(
        notify,
        removed,
        !images.is_empty(),
        clear_cache,
        before_bytes,
        cleared_cache_bytes,
        || async {
            if let Ok(after_usage) = storage_usage_snapshot(app).await {
                let bytes = after_usage.bytes;
                publish_storage_usage(app, after_usage).await;
                Some(bytes)
            } else {
                crate::tray_menu::refresh_disk_usage(app, 100);
                None
            }
        },
    )
    .await;
    Ok(CleanupResult {
        removed,
        reclaimed_bytes,
        cache_cleared: clear_cache,
        media_cleanup_failed,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ImageDeletionRetry {
    pub(crate) unlinked: usize,
    pub(crate) failed: bool,
    pub(crate) deferred: bool,
}

// Keep clipboard_writes held across the reference check and unlink, but not the database mutex.
pub(crate) async fn retry_image_deletions_detailed_locked(
    app: &AppHandle,
    root: PathBuf,
) -> Result<ImageDeletionRetry, String> {
    if app
        .state::<AppState>()
        .backup_image_gate
        .defer_pending_deletion_if_exporting()
    {
        return Ok(ImageDeletionRetry {
            unlinked: 0,
            failed: false,
            deferred: true,
        });
    }
    let pending = database(app, |db| db.pending_clipboard_image_deletions()).await?;
    if pending.is_empty() {
        return Ok(ImageDeletionRetry::default());
    }
    let (complete, failed) = tauri::async_runtime::spawn_blocking(move || {
        nami::database::unlink_pending_clipboard_images(&root, pending)
    })
    .await
    .map_err(|_| "storage_worker")?;
    let unlinked = complete.len();
    if !complete.is_empty() {
        crate::media::remove_thumbs_for_image_paths_async(app, complete.clone()).await;
        database(app, move |db| {
            db.acknowledge_clipboard_image_deletions(&complete)
        })
        .await?;
    }
    Ok(ImageDeletionRetry {
        unlinked,
        failed,
        deferred: false,
    })
}

pub(crate) async fn retry_image_deletions_locked(
    app: &AppHandle,
    root: PathBuf,
) -> Result<bool, String> {
    Ok(retry_image_deletions_detailed_locked(app, root)
        .await?
        .failed)
}

const LIVE_CAPTURE_HEAVY_RETENTION_INTERVAL: std::time::Duration =
    std::time::Duration::from_secs(30);

pub(crate) async fn enforce_history_live_capture_locked(app: &AppHandle) {
    let state = app.state::<AppState>();
    let policy = nami::lock_or_recover(&state.clipboard_options).history_policy;
    let has_heavy = policy.max_age_days.is_some() || policy.max_storage_mb.is_some();
    let effective_policy = if has_heavy {
        let now = std::time::Instant::now();
        let mut last = nami::lock_or_recover(&state.last_heavy_retention_sweep);
        let run_heavy = last.is_none_or(|previous| {
            now.duration_since(previous) >= LIVE_CAPTURE_HEAVY_RETENTION_INTERVAL
        });
        if run_heavy {
            *last = Some(now);
            policy
        } else if policy.limit > 0 {
            HistoryPolicy {
                limit: policy.limit,
                max_age_days: None,
                max_storage_mb: None,
                auto_cleanup_interval_hours: policy.auto_cleanup_interval_hours,
            }
        } else {
            return;
        }
    } else {
        policy
    };
    match cleanup_locked(app, Some(effective_policy), 0, false, None, false).await {
        Ok(result) if result.media_cleanup_failed => {
            eprintln!("Nami clipboard maintenance: clipboard_cleanup_failed")
        }
        Err(error) => eprintln!("Nami clipboard maintenance: {error}"),
        _ => (),
    }
}

pub(crate) async fn enforce_history(app: &AppHandle, notify: bool) {
    let policy = nami::lock_or_recover(&app.state::<AppState>().clipboard_options).history_policy;
    if notify
        && policy.limit == 0
        && policy.max_age_days.is_none()
        && policy.max_storage_mb.is_none()
    {
        return;
    }
    match cleanup_locked(app, Some(policy), 0, false, None, notify).await {
        Ok(result) if result.media_cleanup_failed => {
            eprintln!("Nami clipboard maintenance: clipboard_cleanup_failed")
        }
        Err(error) => eprintln!("Nami clipboard maintenance: {error}"),
        _ => (),
    }
}

#[cfg(all(
    feature = "ui-tests",
    target_os = "macos",
    not(feature = "portable-ui")
))]
pub(crate) fn recording_menu_label(enabled: bool) -> &'static str {
    crate::tray_menu::recording_label(enabled, false)
}

pub(crate) async fn set_recording(app: &AppHandle, enabled: Option<bool>) -> Result<(), String> {
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let enabled = enabled.unwrap_or_else(|| !state.clipboard_enabled.load(Ordering::SeqCst));
    database(app, move |db| db.clipboard_capture_set(enabled)).await?;
    on_main(app, move |app| {
        let state = app.state::<AppState>();
        state
            .clipboard_version
            .store(platform::clipboard_version(), Ordering::SeqCst);
        state.clipboard_enabled.store(enabled, Ordering::SeqCst);
        crate::tray_menu::sync(&app);
        for label in ["clipboard", "translation", "settings"] {
            if let Some(view) = app.get_webview(label) {
                let _ = view.emit("clipboard_capture_changed", enabled);
            }
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_legacy_activation_and_preserves_paste_format() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.preference_set("clipboard_activation", r#""copy""#)
            .unwrap();
        db.preference_set("clipboard_paste_as_plain_text", "true")
            .unwrap();

        let options = ClipboardOptions::load(&db).unwrap();
        let controls = serde_json::to_value(options.controls()).unwrap();
        let options = serde_json::to_value(options).unwrap();
        assert!(controls.get("activation").is_none());
        assert!(options.get("activation").is_none());
        assert_eq!(options["pasteAsPlainText"], true);
    }

    #[test]
    fn records_open_on_the_list_unless_another_focus_was_saved() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let focus = |db: &crate::database::HistoryDatabase| match ClipboardOptions::load(db)
            .unwrap()
            .records_open_focus
        {
            RecordsOpenFocus::Search => "search",
            RecordsOpenFocus::List => "list",
        };
        assert_eq!(focus(&db), "list");
        for (stored, expected) in [
            ("\"search\"", "search"),
            ("\"list\"", "list"),
            ("\"unknown\"", "list"),
        ] {
            db.preference_set("records_open_focus", stored).unwrap();
            assert_eq!(focus(&db), expected, "stored {stored}");
        }
    }

    #[test]
    fn loads_and_matches_custom_pasteboard_types_and_ignored_regexps() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        // Unsaved preference loads the 5 built-in editable third-party UTI defaults.
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            fresh.ignored_pasteboard_types,
            nami::clipboard::DEFAULT_IGNORED_PASTEBOARD_TYPES
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        );
        assert!(fresh.ignores_pasteboard_type("Pasteboard generator type"));
        assert!(fresh.ignores_pasteboard_type("com.agilebits.onepassword"));
        assert!(
            !fresh.ignores_pasteboard_type(nami::clipboard::UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE)
        );
        assert!(!fresh.ignore_secrets);

        // Saving an explicit empty list must stay empty after reload and never resurrect defaults.
        db.preference_set("clipboard_ignored_pasteboard_types", "[]")
            .unwrap();
        let cleared = ClipboardOptions::load(&db).unwrap();
        assert!(cleared.ignored_pasteboard_types.is_empty());
        assert!(!cleared.ignores_pasteboard_type("com.agilebits.onepassword"));

        db.preference_set(
            "clipboard_ignored_pasteboard_types",
            r#"["org.example.SecretType","com.vendor.token","com.apple.is-remote-clipboard"]"#,
        )
        .unwrap();
        db.preference_set(
            "clipboard_ignored_regexps",
            r#"["^sk-[A-Za-z0-9]{6,}$","[invalid"]"#,
        )
        .unwrap();
        db.preference_set("clipboard_ignore_secrets", "true")
            .unwrap();
        let options = ClipboardOptions::load(&db).unwrap();
        assert!(options.ignores_pasteboard_type("org.example.SecretType"));
        assert!(options.ignores_pasteboard_type("com.apple.is-remote-clipboard"));
        assert!(!options.ignores_pasteboard_type("org.example.Other"));
        assert!(options.ignore_secrets);
        assert!(options.ignores_text("sk-abcdef12"));
        assert!(options.ignores_text("-----BEGIN OPENSSH PRIVATE KEY-----\nabc"));
        assert!(!options.ignores_text("plain note"));
        assert_eq!(options.ignored_regexps, vec!["^sk-[A-Za-z0-9]{6,}$"]);
    }

    #[test]
    fn reset_ignored_pasteboard_types_restores_defaults_preserving_universal_clipboard() {
        let without_universal = vec!["org.example.Custom".to_string()];
        let restored = super::reset_ignored_pasteboard_types_list(&without_universal);
        assert_eq!(
            restored,
            nami::clipboard::DEFAULT_IGNORED_PASTEBOARD_TYPES
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        );

        let with_universal = vec![
            "org.example.Custom".to_string(),
            nami::clipboard::UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE.to_string(),
        ];
        let restored_with_universal = super::reset_ignored_pasteboard_types_list(&with_universal);
        let mut expected: Vec<String> = nami::clipboard::DEFAULT_IGNORED_PASTEBOARD_TYPES
            .into_iter()
            .map(str::to_owned)
            .collect();
        expected.push(nami::clipboard::UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE.to_string());
        assert_eq!(restored_with_universal, expected);
    }

    #[test]
    fn loads_hover_preview_preferences_with_safe_defaults_and_bounds() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert!(!fresh.hover_preview_enabled);
        assert_eq!(fresh.hover_preview_delay_ms, DEFAULT_HOVER_PREVIEW_DELAY_MS);
        let controls = fresh.controls();
        assert!(!controls.hover_preview_enabled);
        assert_eq!(controls.hover_preview_delay_ms, 1000);

        for (stored, expected) in [
            ("0", 0),
            ("500", 500),
            ("5000", 5000),
            ("5001", DEFAULT_HOVER_PREVIEW_DELAY_MS),
            ("-10", DEFAULT_HOVER_PREVIEW_DELAY_MS),
            ("invalid", DEFAULT_HOVER_PREVIEW_DELAY_MS),
        ] {
            db.preference_set("clipboard_hover_preview_delay_ms", stored)
                .unwrap();
            let loaded = ClipboardOptions::load(&db).unwrap();
            assert_eq!(loaded.hover_preview_delay_ms, expected, "stored {stored}");
        }

        db.preference_set("clipboard_hover_preview_enabled", "true")
            .unwrap();
        assert!(ClipboardOptions::load(&db).unwrap().hover_preview_enabled);
        db.preference_set("clipboard_hover_preview_enabled", "false")
            .unwrap();
        assert!(!ClipboardOptions::load(&db).unwrap().hover_preview_enabled);
        db.preference_set("clipboard_hover_preview_enabled", "yes")
            .unwrap();
        assert!(!ClipboardOptions::load(&db).unwrap().hover_preview_enabled);
    }

    #[test]
    fn loads_link_preview_preferences_with_safe_defaults() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert!(fresh.link_preview_enabled);

        db.preference_set("clipboard_link_preview_enabled", "false")
            .unwrap();
        assert!(!ClipboardOptions::load(&db).unwrap().link_preview_enabled);
        db.preference_set("clipboard_link_preview_enabled", "true")
            .unwrap();
        assert!(ClipboardOptions::load(&db).unwrap().link_preview_enabled);
        db.preference_set("clipboard_link_preview_enabled", "invalid")
            .unwrap();
        assert!(ClipboardOptions::load(&db).unwrap().link_preview_enabled);
    }

    #[test]
    fn loads_image_height_preference_with_safe_default_and_bounds() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert_eq!(fresh.image_height, DEFAULT_IMAGE_HEIGHT);
        assert_eq!(fresh.controls().image_height, 64);

        for (stored, expected) in [
            ("32", 32),
            ("40", 40),
            ("64", 64),
            ("200", 200),
            ("31", DEFAULT_IMAGE_HEIGHT),
            ("201", DEFAULT_IMAGE_HEIGHT),
            ("0", DEFAULT_IMAGE_HEIGHT),
            ("-16", DEFAULT_IMAGE_HEIGHT),
            ("invalid", DEFAULT_IMAGE_HEIGHT),
        ] {
            db.preference_set("clipboard_image_height", stored).unwrap();
            let loaded = ClipboardOptions::load(&db).unwrap();
            assert_eq!(loaded.image_height, expected, "stored {stored}");
            assert_eq!(
                loaded.controls().image_height,
                expected,
                "controls {stored}"
            );
        }
    }

    #[test]
    fn loads_capture_size_limit_preferences_with_safe_defaults_and_bounds() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            fresh.max_text_size_mb,
            nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB
        );
        assert_eq!(
            fresh.max_image_size_mb,
            nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB
        );
        assert_eq!(
            fresh.capture_size_limits(),
            nami::clipboard::CaptureSizeLimits::from_mb(4, 32)
        );

        for (stored, expected) in [
            ("0", nami::clipboard::MAX_TEXT_CAPTURE_MB),
            ("1", 1),
            ("4", 4),
            ("16", 16),
            ("17", nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB),
            ("-1", nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB),
            ("invalid", nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB),
        ] {
            db.preference_set("clipboard_max_text_size_mb", stored)
                .unwrap();
            let loaded = ClipboardOptions::load(&db).unwrap();
            assert_eq!(loaded.max_text_size_mb, expected, "text stored {stored}");
        }

        for (stored, expected) in [
            ("0", nami::clipboard::MAX_IMAGE_CAPTURE_MB),
            ("1", 1),
            ("32", 32),
            ("64", 64),
            ("65", nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB),
            ("-4", nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB),
            ("invalid", nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB),
        ] {
            db.preference_set("clipboard_max_image_size_mb", stored)
                .unwrap();
            let loaded = ClipboardOptions::load(&db).unwrap();
            assert_eq!(loaded.max_image_size_mb, expected, "image stored {stored}");
        }
    }

    #[test]
    fn text_filter_caps_regex_haystack_safely_at_utf8_boundary() {
        let regex = vec![regex::Regex::new("NEEDLE").unwrap()];
        // 3-byte UTF-8 characters crossing the 256 KiB boundary must not panic and must cap scanning.
        let mut oversized = "汉".repeat((MAX_IGNORE_REGEX_SCAN_BYTES / 3) + 16);
        assert!(oversized.len() > MAX_IGNORE_REGEX_SCAN_BYTES);
        oversized.push_str("NEEDLE");
        assert!(!matches_text_filter(false, &regex, &oversized));

        let mut within_cap = "汉".repeat(128);
        within_cap.push_str("NEEDLE");
        assert!(matches_text_filter(false, &regex, &within_cap));
    }

    #[tokio::test]
    async fn live_eviction_with_notify_false_skips_storage_usage_snapshot() {
        let live_reclaimed = finalize_cleanup_usage(false, 12, true, false, None, 0, || async {
            panic!("!notify live eviction must not trigger storage_usage_snapshot");
        })
        .await;
        assert_eq!(live_reclaimed, 0);

        let mut published = false;
        let explicit_reclaimed =
            finalize_cleanup_usage(true, 3, true, false, Some(1_000), 64, || async {
                published = true;
                Some(600)
            })
            .await;
        assert!(published);
        assert_eq!(explicit_reclaimed, 400);
    }

    #[test]
    fn loads_mouse_action_preferences_and_falls_back_cleanly() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            fresh.left_click_action,
            ClipboardLeftClickAction::ClickPaste
        );
        assert_eq!(fresh.middle_click_action, ClipboardMiddleClickAction::None);
        let controls = fresh.controls();
        assert_eq!(
            controls.left_click_action,
            ClipboardLeftClickAction::ClickPaste
        );
        assert_eq!(
            controls.middle_click_action,
            ClipboardMiddleClickAction::None
        );

        db.preference_set("clipboard_left_click_action", "invalid")
            .unwrap();
        db.preference_set("clipboard_middle_click_action", "invalid")
            .unwrap();
        let invalid = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            invalid.left_click_action,
            ClipboardLeftClickAction::ClickPaste
        );
        assert_eq!(
            invalid.middle_click_action,
            ClipboardMiddleClickAction::None
        );

        // Legacy values map cleanly or fall back to ClickPaste.
        db.preference_set("clipboard_left_click_action", "copy")
            .unwrap();
        let legacy_copy = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            legacy_copy.left_click_action,
            ClipboardLeftClickAction::ClickCopy
        );

        db.preference_set("clipboard_left_click_action", "toggleDetail")
            .unwrap();
        let legacy_toggle = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            legacy_toggle.left_click_action,
            ClipboardLeftClickAction::ClickPaste
        );

        db.preference_set("clipboard_left_click_action", "doubleClickPaste")
            .unwrap();
        db.preference_set("clipboard_middle_click_action", "toggleDetail")
            .unwrap();
        db.preference_set("clipboard_hover_preview_enabled", "true")
            .unwrap();
        let configured = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            configured.left_click_action,
            ClipboardLeftClickAction::DoubleClickPaste
        );
        assert_eq!(
            configured.middle_click_action,
            ClipboardMiddleClickAction::ToggleDetail
        );
        assert!(configured.hover_preview_enabled);
    }

    #[test]
    fn loads_batch1_behavior_preferences_with_safe_defaults_and_bounds() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert!(fresh.promote_on_paste);
        assert_eq!(fresh.delete_confirm_policy, DeleteConfirmPolicy::Marked);
        assert!(!fresh.keep_search_on_hide);
        assert!(!fresh.keep_filter_on_hide);
        assert_eq!(fresh.quick_paste_slot_count, 9);

        let controls = serde_json::to_value(fresh.controls()).unwrap();
        assert_eq!(controls["promoteOnPaste"], true);
        assert_eq!(controls["deleteConfirmPolicy"], "marked");
        assert_eq!(controls["keepSearchOnHide"], false);
        assert_eq!(controls["keepFilterOnHide"], false);
        assert_eq!(controls["quickPasteSlotCount"], 9);

        // Invalid DB values fall back cleanly to documented defaults.
        db.preference_set("clipboard_promote_on_paste", "invalid")
            .unwrap();
        db.preference_set("clipboard_delete_confirm_policy", "invalid")
            .unwrap();
        db.preference_set("clipboard_keep_search_on_hide", "yes")
            .unwrap();
        db.preference_set("clipboard_keep_filter_on_hide", "1")
            .unwrap();
        db.preference_set("clipboard_quick_paste_slot_count", "10")
            .unwrap();
        let fallback = ClipboardOptions::load(&db).unwrap();
        assert!(fallback.promote_on_paste);
        assert_eq!(fallback.delete_confirm_policy, DeleteConfirmPolicy::Marked);
        assert!(!fallback.keep_search_on_hide);
        assert!(!fallback.keep_filter_on_hide);
        assert_eq!(fallback.quick_paste_slot_count, 9);

        // Negative / non-numeric quick-paste slot count also falls back to 9.
        db.preference_set("clipboard_quick_paste_slot_count", "-1")
            .unwrap();
        assert_eq!(
            ClipboardOptions::load(&db).unwrap().quick_paste_slot_count,
            9
        );
        db.preference_set("clipboard_quick_paste_slot_count", "abc")
            .unwrap();
        assert_eq!(
            ClipboardOptions::load(&db).unwrap().quick_paste_slot_count,
            9
        );

        // Valid configured values persist and serialize into controls.
        db.preference_set("clipboard_promote_on_paste", "false")
            .unwrap();
        db.preference_set("clipboard_delete_confirm_policy", "always")
            .unwrap();
        db.preference_set("clipboard_keep_search_on_hide", "true")
            .unwrap();
        db.preference_set("clipboard_keep_filter_on_hide", "true")
            .unwrap();
        db.preference_set("clipboard_quick_paste_slot_count", "0")
            .unwrap();
        let configured = ClipboardOptions::load(&db).unwrap();
        assert!(!configured.promote_on_paste);
        assert_eq!(
            configured.delete_confirm_policy,
            DeleteConfirmPolicy::Always
        );
        assert!(configured.keep_search_on_hide);
        assert!(configured.keep_filter_on_hide);
        assert_eq!(configured.quick_paste_slot_count, 0);
        let controls = serde_json::to_value(configured.controls()).unwrap();
        assert_eq!(controls["promoteOnPaste"], false);
        assert_eq!(controls["deleteConfirmPolicy"], "always");
        assert_eq!(controls["keepSearchOnHide"], true);
        assert_eq!(controls["keepFilterOnHide"], true);
        assert_eq!(controls["quickPasteSlotCount"], 0);

        db.preference_set("clipboard_delete_confirm_policy", "never")
            .unwrap();
        db.preference_set("clipboard_quick_paste_slot_count", "3")
            .unwrap();
        let configured_three = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            configured_three.delete_confirm_policy,
            DeleteConfirmPolicy::Never
        );
        assert_eq!(configured_three.quick_paste_slot_count, 3);
    }

    #[test]
    fn behavior_update_validates_single_field_and_quick_paste_bounds() {
        // 0 fields -> invalid_argument
        assert_eq!(
            resolve_behavior_update(
                None, None, None, None, None, None, None, None, None, None, None, None, None, None
            ),
            Err("invalid_argument".into())
        );

        // >1 fields -> invalid_argument
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                Some(false),
                None,
                Some(true),
                None,
                None,
                None,
                None,
                None,
                None
            ),
            Err("invalid_argument".into())
        );
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(true),
                Some(true),
                None,
                None
            ),
            Err("invalid_argument".into())
        );

        // Out-of-range quick_paste_slot_count (> 9) -> invalid_argument
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(10),
                None,
                None,
                None,
                None
            ),
            Err("invalid_argument".into())
        );

        // Valid Batch 1 updates resolve to exact DB keys, values, and broadcast=true
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                Some(false),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None
            ),
            Ok((
                "clipboard_promote_on_paste",
                "false".into(),
                true,
                BehaviorUpdate::PromoteOnPaste(false)
            ))
        );
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                None,
                Some(DeleteConfirmPolicy::Never),
                None,
                None,
                None,
                None,
                None,
                None,
                None
            ),
            Ok((
                "clipboard_delete_confirm_policy",
                "never".into(),
                true,
                BehaviorUpdate::DeleteConfirmPolicy(DeleteConfirmPolicy::Never)
            ))
        );
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(true),
                None,
                None,
                None,
                None,
                None,
                None
            ),
            Ok((
                "clipboard_keep_search_on_hide",
                "true".into(),
                true,
                BehaviorUpdate::KeepSearchOnHide(true)
            ))
        );
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(true),
                None,
                None,
                None,
                None,
                None
            ),
            Ok((
                "clipboard_keep_filter_on_hide",
                "true".into(),
                true,
                BehaviorUpdate::KeepFilterOnHide(true)
            ))
        );
        for count in 0..=9 {
            assert_eq!(
                resolve_behavior_update(
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(count),
                    None,
                    None,
                    None,
                    None
                ),
                Ok((
                    "clipboard_quick_paste_slot_count",
                    count.to_string(),
                    true,
                    BehaviorUpdate::QuickPasteSlotCount(count)
                ))
            );
        }

        // Valid Batch 2 updates resolve to exact DB keys, values, and broadcast=true
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(true),
                None,
                None,
                None
            ),
            Ok((
                "clipboard_clear_on_quit",
                "true".into(),
                true,
                BehaviorUpdate::ClearOnQuit(true)
            ))
        );
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(true),
                None,
                None
            ),
            Ok((
                "clipboard_clear_system_clipboard",
                "true".into(),
                true,
                BehaviorUpdate::ClearSystemClipboardOnHistoryClear(true)
            ))
        );
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(true),
                None
            ),
            Ok((
                "clipboard_sound_feedback_enabled",
                "true".into(),
                true,
                BehaviorUpdate::SoundFeedbackEnabled(true)
            ))
        );
        assert_eq!(
            resolve_behavior_update(
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(true)
            ),
            Ok((
                "clipboard_show_invisible_characters",
                "true".into(),
                true,
                BehaviorUpdate::ShowInvisibleCharacters(true)
            ))
        );
    }

    #[test]
    fn loads_batch2_preferences_with_safe_defaults_and_controls_mapping() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert!(!fresh.clear_on_quit);
        assert!(!fresh.clear_system_clipboard_on_history_clear);
        assert!(!fresh.sound_feedback_enabled);
        assert!(!fresh.show_invisible_characters);

        let controls = serde_json::to_value(fresh.controls()).unwrap();
        assert_eq!(controls["clearOnQuit"], false);
        assert_eq!(controls["clearSystemClipboardOnHistoryClear"], false);
        assert_eq!(controls["soundFeedbackEnabled"], false);
        assert_eq!(controls["showInvisibleCharacters"], false);

        // Non-"true" values fall back safely to false.
        for key in [
            "clipboard_clear_on_quit",
            "clipboard_clear_system_clipboard",
            "clipboard_sound_feedback_enabled",
            "clipboard_show_invisible_characters",
        ] {
            db.preference_set(key, "yes").unwrap();
        }
        let invalid = ClipboardOptions::load(&db).unwrap();
        assert!(!invalid.clear_on_quit);
        assert!(!invalid.clear_system_clipboard_on_history_clear);
        assert!(!invalid.sound_feedback_enabled);
        assert!(!invalid.show_invisible_characters);

        for key in [
            "clipboard_clear_on_quit",
            "clipboard_clear_system_clipboard",
            "clipboard_sound_feedback_enabled",
            "clipboard_show_invisible_characters",
        ] {
            db.preference_set(key, "true").unwrap();
        }
        let enabled = ClipboardOptions::load(&db).unwrap();
        assert!(enabled.clear_on_quit);
        assert!(enabled.clear_system_clipboard_on_history_clear);
        assert!(enabled.sound_feedback_enabled);
        assert!(enabled.show_invisible_characters);
        let controls = serde_json::to_value(enabled.controls()).unwrap();
        assert_eq!(controls["clearOnQuit"], true);
        assert_eq!(controls["clearSystemClipboardOnHistoryClear"], true);
        assert_eq!(controls["soundFeedbackEnabled"], true);
        assert_eq!(controls["showInvisibleCharacters"], true);
    }

    #[test]
    fn cleanup_clipboard_action_distinguishes_manual_clear_from_retention_and_zero_removed() {
        let policy = Some(HistoryPolicy::default());
        // Manual clear with removed > 0 and toggle ON -> ClearAndSync
        assert_eq!(
            decide_cleanup_clipboard_action(None, 1, 3, true, true),
            CleanupClipboardAction::ClearAndSync
        );
        // Manual clear with removed > 0 and toggle OFF -> RefreshVersion
        assert_eq!(
            decide_cleanup_clipboard_action(None, 1, 3, false, true),
            CleanupClipboardAction::RefreshVersion
        );
        // Manual clear with removed == 0 and toggle ON -> None (must not wipe system clipboard)
        assert_eq!(
            decide_cleanup_clipboard_action(None, 1, 0, true, true),
            CleanupClipboardAction::None
        );
        // Automatic retention policy with toggle ON -> RefreshVersion (not ClearAndSync)
        assert_eq!(
            decide_cleanup_clipboard_action(policy, 0, 5, true, true),
            CleanupClipboardAction::RefreshVersion
        );
        // Cache-only clear (categories == 0, policy == None) -> None / not ClearAndSync
        assert_eq!(
            decide_cleanup_clipboard_action(None, 0, 1, true, true),
            CleanupClipboardAction::RefreshVersion
        );
        // Platform without clipboard_write -> None
        assert_eq!(
            decide_cleanup_clipboard_action(None, 1, 5, true, false),
            CleanupClipboardAction::None
        );
    }

    #[tokio::test]
    async fn quit_history_cleanup_preserves_pinned_and_bookmarked_and_deletes_regular_media() {
        use nami::clipboard::{
            fingerprint, store_image, ClipboardFileRepresentation, ClipboardRecord,
        };
        use std::sync::Arc;

        let root = std::env::temp_dir().join(format!("nami-quit-cleanup-{}", uuid::Uuid::new_v4()));
        let image_root = root.join("images");
        let thumb_dir = root.join("clipboard-thumbs");
        std::fs::create_dir_all(&image_root).unwrap();
        std::fs::create_dir_all(&thumb_dir).unwrap();

        let png_regular = vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08,
            0xD7, 0x63, 0xF8, 0xFF, 0xFF, 0x3F, 0x00, 0x05, 0xFE, 0x02, 0xFE, 0xDC, 0xCC, 0x59,
            0xE7, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
        ];
        let mut png_bookmarked = png_regular.clone();
        png_bookmarked[20] ^= 0x01;

        let regular_rel = store_image(&image_root, &png_regular, "png").unwrap();
        let bookmarked_rel = store_image(&image_root, &png_bookmarked, "png").unwrap();
        let reg_hash = regular_rel
            .rsplit('/')
            .next()
            .unwrap()
            .split('.')
            .next()
            .unwrap();
        let bm_hash = bookmarked_rel
            .rsplit('/')
            .next()
            .unwrap()
            .split('.')
            .next()
            .unwrap();
        let reg_thumb = thumb_dir.join(format!("img_{reg_hash}_64.png"));
        let bm_thumb = thumb_dir.join(format!("img_{bm_hash}_64.png"));
        let file_thumb = thumb_dir.join("file_deadbeef.png");
        std::fs::write(&reg_thumb, b"thumb-reg").unwrap();
        std::fs::write(&bm_thumb, b"thumb-bm").unwrap();
        std::fs::write(&file_thumb, b"thumb-file").unwrap();

        let mut db = HistoryDatabase::open(&root.join("nami.sqlite3")).unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "reg-text".into(),
            kind: "text".into(),
            text: "regular text".into(),
            date: "2026-12-06T10:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: fingerprint("text", b"regular text"),
        })
        .unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "reg-img".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-12-06T10:01:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(regular_rel.clone()),
            fingerprint: fingerprint("image", &png_regular),
        })
        .unwrap();
        let files_json = serde_json::to_string(&vec!["/tmp/quit-cleanup-dummy.txt"]).unwrap();
        db.clipboard_insert_capture(
            &ClipboardRecord {
                id: "reg-files".into(),
                kind: "files".into(),
                text: files_json.clone(),
                date: "2026-12-06T10:02:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: fingerprint("files", files_json.as_bytes()),
            },
            Some(&ClipboardFileRepresentation {
                paths: vec!["/tmp/quit-cleanup-dummy.txt".into()],
                image_path: regular_rel.clone(),
            }),
            None,
        )
        .unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "pin-text".into(),
            kind: "text".into(),
            text: "pinned text".into(),
            date: "2026-12-06T10:03:00Z".into(),
            is_favorite: false,
            is_pinned: true,
            source_app: None,
            image_path: None,
            fingerprint: fingerprint("text", b"pinned text"),
        })
        .unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "bm-img".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-12-06T10:04:00Z".into(),
            is_favorite: true,
            is_pinned: false,
            source_app: None,
            image_path: Some(bookmarked_rel.clone()),
            fingerprint: fingerprint("image", &png_bookmarked),
        })
        .unwrap();

        let db_mutex = std::sync::Mutex::new(Some(db));
        let gate = Arc::new(crate::backup_runtime::BackupImageGate::default());

        // Active backup export guard skips quit cleanup safely without deleting anything.
        {
            let _export = gate.acquire_export().await;
            let skipped =
                run_quit_history_cleanup(&db_mutex, &image_root, Some(&thumb_dir), &gate).unwrap();
            assert_eq!(skipped, 0);
            assert!(image_root.join(&regular_rel).exists());
        }

        // Once idle, quit cleanup removes the 3 regular records + orphaned regular image/thumbs,
        // while preserving pinned & bookmarked records and bookmarked media.
        let removed =
            run_quit_history_cleanup(&db_mutex, &image_root, Some(&thumb_dir), &gate).unwrap();
        assert_eq!(removed, 3);
        assert!(!image_root.join(&regular_rel).exists());
        assert!(!reg_thumb.exists());
        assert!(!file_thumb.exists());
        assert!(image_root.join(&bookmarked_rel).exists());
        assert!(bm_thumb.exists());

        {
            let guard = db_mutex.lock().unwrap();
            let db = guard.as_ref().unwrap();
            assert!(db.clipboard_record("reg-text").is_err());
            assert!(db.clipboard_record("reg-img").is_err());
            assert!(db.clipboard_record("reg-files").is_err());
            assert!(db.clipboard_record("pin-text").is_ok());
            assert!(db.clipboard_record("bm-img").is_ok());
            assert!(db.pending_clipboard_image_deletions().unwrap().is_empty());
        }

        drop(db_mutex);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn sound_feedback_gate_requires_both_enabled_and_capability() {
        assert!(!should_play_clipboard_feedback_sound(false, false));
        assert!(!should_play_clipboard_feedback_sound(false, true));
        assert!(!should_play_clipboard_feedback_sound(true, false));
        assert!(should_play_clipboard_feedback_sound(true, true));
    }

    #[test]
    fn clipboard_options_round_trips_through_backup_replace_and_defaults_for_legacy_backups() {
        let root = std::env::temp_dir().join(format!("nami-prefs-backup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let src_images = root.join("src_images");
        let dst_images = root.join("dst_images");
        std::fs::create_dir_all(&src_images).unwrap();
        std::fs::create_dir_all(&dst_images).unwrap();

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        src.preferences_set_batch(&[
            ("clipboard_promote_on_paste", "false".into()),
            ("clipboard_delete_confirm_policy", "never".into()),
            ("clipboard_keep_search_on_hide", "true".into()),
            ("clipboard_keep_filter_on_hide", "true".into()),
            ("clipboard_quick_paste_slot_count", "3".into()),
            ("clipboard_clear_on_quit", "true".into()),
            ("clipboard_clear_system_clipboard", "true".into()),
            ("clipboard_sound_feedback_enabled", "true".into()),
            ("clipboard_show_invisible_characters", "true".into()),
        ])
        .unwrap();
        let backup_path = root.join("prefs.namibak");
        src.export_backup(&src_images, &backup_path).unwrap();

        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        dst.import_backup(
            &backup_path,
            &dst_images,
            nami::database::BackupImportMode::Replace,
        )
        .unwrap();
        let restored = ClipboardOptions::load(&dst).unwrap();
        assert!(!restored.promote_on_paste);
        assert_eq!(restored.delete_confirm_policy, DeleteConfirmPolicy::Never);
        assert!(restored.keep_search_on_hide);
        assert!(restored.keep_filter_on_hide);
        assert_eq!(restored.quick_paste_slot_count, 3);
        assert!(restored.clear_on_quit);
        assert!(restored.clear_system_clipboard_on_history_clear);
        assert!(restored.sound_feedback_enabled);
        assert!(restored.show_invisible_characters);

        // Legacy backup without Batch 1 / Batch 2 keys falls back to defaults cleanly.
        let legacy_src = HistoryDatabase::open(&root.join("legacy.sqlite3")).unwrap();
        let legacy_path = root.join("legacy.namibak");
        legacy_src.export_backup(&src_images, &legacy_path).unwrap();
        dst.import_backup(
            &legacy_path,
            &dst_images,
            nami::database::BackupImportMode::Replace,
        )
        .unwrap();
        let legacy_loaded = ClipboardOptions::load(&dst).unwrap();
        assert!(legacy_loaded.promote_on_paste);
        assert_eq!(
            legacy_loaded.delete_confirm_policy,
            DeleteConfirmPolicy::Marked
        );
        assert!(!legacy_loaded.keep_search_on_hide);
        assert!(!legacy_loaded.keep_filter_on_hide);
        assert_eq!(legacy_loaded.quick_paste_slot_count, 9);
        assert!(!legacy_loaded.clear_on_quit);
        assert!(!legacy_loaded.clear_system_clipboard_on_history_clear);
        assert!(!legacy_loaded.sound_feedback_enabled);
        assert!(!legacy_loaded.show_invisible_characters);

        drop(src);
        drop(legacy_src);
        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn section_reset_helpers_reset_capture_behavior_storage_and_protect_user_data() {
        use nami::clipboard::{ClipboardRecord, ClipboardSearchMode, RecordingTypes};

        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let excluded_json =
            r#"[{"bundleId":"com.example.Secret","name":"Secret App"}]"#.to_string();
        let ignored_types_json = r#"["org.example.CustomSecret"]"#.to_string();
        let ignored_regexps_json = r#"["^secret-.*$"]"#.to_string();
        let custom_shortcuts_json =
            r#"{"delete":{"binding":{"code":"KeyX","modifiers":["meta"]},"enabled":true}}"#
                .to_string();
        let custom_search_json = serde_json::to_string(&ClipboardSearchOptions {
            mode: ClipboardSearchMode::Regex,
            body: false,
            note: true,
            image_text: false,
        })
        .unwrap();
        let custom_types_json = serde_json::to_string(&RecordingTypes {
            text: false,
            image: true,
            files: false,
        })
        .unwrap();

        db.clipboard_capture_set(true).unwrap();
        db.preferences_set_batch(&[
            ("clipboard_recording_types", custom_types_json),
            ("clipboard_max_text_size_mb", "12".into()),
            ("clipboard_max_image_size_mb", "48".into()),
            ("records_open_focus", r#""search""#.into()),
            ("clipboard_image_height", "128".into()),
            ("clipboard_search_options", custom_search_json),
            ("clipboard_paste_as_plain_text", "true".into()),
            ("clipboard_left_click_action", "doubleClickCopy".into()),
            ("clipboard_middle_click_action", "toggleDetail".into()),
            ("clipboard_hover_preview_enabled", "true".into()),
            ("clipboard_hover_preview_delay_ms", "2500".into()),
            ("clipboard_link_preview_enabled", "false".into()),
            ("clipboard_promote_on_paste", "false".into()),
            ("clipboard_delete_confirm_policy", "never".into()),
            ("clipboard_keep_search_on_hide", "true".into()),
            ("clipboard_keep_filter_on_hide", "true".into()),
            ("clipboard_quick_paste_slot_count", "3".into()),
            ("clipboard_sound_feedback_enabled", "true".into()),
            ("clipboard_show_invisible_characters", "true".into()),
            ("clipboard_clear_on_quit", "true".into()),
            ("clipboard_clear_system_clipboard", "true".into()),
            ("clipboard_excluded_apps", excluded_json.clone()),
            (
                "clipboard_ignored_pasteboard_types",
                ignored_types_json.clone(),
            ),
            ("clipboard_ignored_regexps", ignored_regexps_json.clone()),
            ("clipboard_ignore_secrets", "true".into()),
            ("clipboard_record_shortcuts", custom_shortcuts_json),
        ])
        .unwrap();

        // Insert a protected record and bookmark group.
        let group = db.bookmark_group_create("Work", "azure").unwrap();
        db.clipboard_insert(&ClipboardRecord {
            id: "rec-1".into(),
            kind: "text".into(),
            text: "keep me".into(),
            date: "2026-12-06T12:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: nami::clipboard::fingerprint("text", b"keep me"),
        })
        .unwrap();

        let mut options = ClipboardOptions::load(&db).unwrap();
        assert_eq!(options.max_text_size_mb, 12);
        assert_eq!(options.max_image_size_mb, 48);
        assert!(options.paste_as_plain_text);
        assert!(options.sound_feedback_enabled);
        assert!(options.clear_on_quit);
        assert!(options.clear_system_clipboard_on_history_clear);

        // 1. Capture reset without clipboard_write capability preserves clipboard_capture=true.
        let capture_entries = capture_reset_entries();
        db.preferences_set_batch(&capture_entries).unwrap();
        options.apply_capture_reset();
        assert!(db.clipboard_capture_enabled().unwrap());
        assert_eq!(options.max_text_size_mb, 4);
        assert_eq!(options.max_image_size_mb, 32);
        assert_eq!(
            serde_json::from_str::<RecordingTypes>(
                &db.preference("clipboard_recording_types").unwrap().unwrap()
            )
            .unwrap(),
            RecordingTypes::default()
        );

        // Capture reset with clipboard_write disables clipboard_capture.
        db.clipboard_capture_set(false).unwrap();
        assert!(!db.clipboard_capture_enabled().unwrap());

        // 2. Behavior reset with capability gating (sound_feedback = false leaves sound_feedback_enabled untouched).
        let behavior_no_sound = behavior_reset_entries(true, false);
        db.preferences_set_batch(&behavior_no_sound).unwrap();
        options.apply_behavior_reset(true, false);
        let reloaded = ClipboardOptions::load(&db).unwrap();
        assert!(!reloaded.paste_as_plain_text);
        assert!(reloaded.sound_feedback_enabled);
        assert_eq!(reloaded.image_height, DEFAULT_IMAGE_HEIGHT);
        assert_eq!(reloaded.search, ClipboardSearchOptions::default());
        assert_eq!(
            reloaded.left_click_action,
            ClipboardLeftClickAction::ClickPaste
        );
        assert_eq!(
            reloaded.middle_click_action,
            ClipboardMiddleClickAction::None
        );
        assert!(!reloaded.hover_preview_enabled);
        assert_eq!(
            reloaded.hover_preview_delay_ms,
            DEFAULT_HOVER_PREVIEW_DELAY_MS
        );
        assert!(reloaded.link_preview_enabled);
        assert!(reloaded.promote_on_paste);
        assert_eq!(reloaded.delete_confirm_policy, DeleteConfirmPolicy::Marked);
        assert!(!reloaded.keep_search_on_hide);
        assert!(!reloaded.keep_filter_on_hide);
        assert_eq!(
            reloaded.quick_paste_slot_count,
            DEFAULT_QUICK_PASTE_SLOT_COUNT
        );
        assert!(!reloaded.show_invisible_characters);
        assert!(matches!(
            reloaded.records_open_focus,
            RecordsOpenFocus::List
        ));

        // Behavior reset with all capabilities enabled also resets sound_feedback_enabled.
        let behavior_all = behavior_reset_entries(true, true);
        db.preferences_set_batch(&behavior_all).unwrap();
        options.apply_behavior_reset(true, true);
        assert!(!options.sound_feedback_enabled);

        // 3. Storage & retention reset resets quit toggles while protecting records & bookmarks.
        let storage_entries = storage_retention_toggle_entries(true);
        db.preferences_set_batch(&storage_entries).unwrap();
        options.apply_storage_retention_reset(true, true);
        let after_storage = ClipboardOptions::load(&db).unwrap();
        assert!(!after_storage.clear_on_quit);
        assert!(!after_storage.clear_system_clipboard_on_history_clear);
        assert_eq!(after_storage.history_policy, HistoryPolicy::default());

        // Verify strictly protected user data remained completely untouched.
        assert_eq!(
            db.preference("clipboard_excluded_apps").unwrap(),
            Some(excluded_json)
        );
        assert_eq!(
            db.preference("clipboard_ignored_pasteboard_types").unwrap(),
            Some(ignored_types_json)
        );
        assert_eq!(
            db.preference("clipboard_ignored_regexps").unwrap(),
            Some(ignored_regexps_json)
        );
        assert_eq!(
            db.preference("clipboard_ignore_secrets")
                .unwrap()
                .as_deref(),
            Some("true")
        );
        assert!(db.clipboard_record("rec-1").is_ok());
        assert_eq!(db.bookmark_groups().unwrap().len(), 1);
        assert_eq!(db.bookmark_groups().unwrap()[0].id, group.id);
    }
}
