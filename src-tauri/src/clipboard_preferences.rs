use crate::{
    clipboard_runtime::{changed_immediate, database, image_root},
    commands::{authorize, on_main},
    platform, AppState,
};
use nami::{
    clipboard::{CleanupPreview, ClipboardSearchOptions, HistoryPolicy},
    database::{
        ClipboardStorageBreakdown, HistoryDatabase, StorageCleanupPreview, StorageCleanupTarget,
        StorageStatusBucket,
    },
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
    #[default]
    Search,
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
pub(crate) const DEFAULT_IMAGE_HEIGHT: u16 = 50;
pub(crate) const MAX_IMAGE_HEIGHT: u16 = 200;

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartViewsOptions {
    #[serde(default = "default_true")]
    pub docs_utilities: bool,
    #[serde(default = "default_true")]
    pub urls: bool,
    #[serde(default = "default_true")]
    pub images_colors: bool,
    #[serde(default = "default_true")]
    pub dev_debugging: bool,
    #[serde(default = "default_true")]
    pub markdown: bool,
    #[serde(default = "default_true")]
    pub table: bool,
    #[serde(default = "default_true")]
    pub file_preview: bool,
    #[serde(default = "default_true")]
    pub date_time: bool,
    #[serde(default = "default_true")]
    pub url_params: bool,
    #[serde(default = "default_true")]
    pub image_file_preview: bool,
    #[serde(default = "default_true")]
    pub inline_image: bool,
    #[serde(default = "default_true")]
    pub image_qr: bool,
    #[serde(default = "default_true")]
    pub image_palette: bool,
    #[serde(default = "default_true")]
    pub color: bool,
    #[serde(default = "default_true")]
    pub json: bool,
    #[serde(default = "default_true")]
    pub curl: bool,
    #[serde(default = "default_true")]
    pub jwt: bool,
    #[serde(default = "default_true")]
    pub cron: bool,
    #[serde(default = "default_true")]
    pub number_base: bool,
    #[serde(default = "default_true")]
    pub identifier: bool,
    #[serde(default = "default_true")]
    pub ip_cidr: bool,
}

impl Default for SmartViewsOptions {
    fn default() -> Self {
        Self {
            docs_utilities: true,
            urls: true,
            images_colors: true,
            dev_debugging: true,
            markdown: true,
            table: true,
            file_preview: true,
            date_time: true,
            url_params: true,
            image_file_preview: true,
            inline_image: true,
            image_qr: true,
            image_palette: true,
            color: true,
            json: true,
            curl: true,
            jwt: true,
            cron: true,
            number_base: true,
            identifier: true,
            ip_cidr: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartViewsPatch {
    pub docs_utilities: Option<bool>,
    pub urls: Option<bool>,
    pub images_colors: Option<bool>,
    pub dev_debugging: Option<bool>,
    pub markdown: Option<bool>,
    pub table: Option<bool>,
    pub file_preview: Option<bool>,
    pub date_time: Option<bool>,
    pub url_params: Option<bool>,
    pub image_file_preview: Option<bool>,
    pub inline_image: Option<bool>,
    pub image_qr: Option<bool>,
    pub image_palette: Option<bool>,
    pub color: Option<bool>,
    pub json: Option<bool>,
    pub curl: Option<bool>,
    pub jwt: Option<bool>,
    pub cron: Option<bool>,
    pub number_base: Option<bool>,
    pub identifier: Option<bool>,
    pub ip_cidr: Option<bool>,
}

impl SmartViewsPatch {
    fn apply_to(&self, target: &mut SmartViewsOptions) -> bool {
        let mut changed = false;
        let mut apply = |slot: &mut bool, next: Option<bool>| {
            if let Some(value) = next {
                *slot = value;
                changed = true;
            }
        };
        apply(&mut target.docs_utilities, self.docs_utilities);
        apply(&mut target.urls, self.urls);
        apply(&mut target.images_colors, self.images_colors);
        apply(&mut target.dev_debugging, self.dev_debugging);
        apply(&mut target.markdown, self.markdown);
        apply(&mut target.table, self.table);
        apply(&mut target.file_preview, self.file_preview);
        apply(&mut target.date_time, self.date_time);
        apply(&mut target.url_params, self.url_params);
        apply(&mut target.image_file_preview, self.image_file_preview);
        apply(&mut target.inline_image, self.inline_image);
        apply(&mut target.image_qr, self.image_qr);
        apply(&mut target.image_palette, self.image_palette);
        apply(&mut target.color, self.color);
        apply(&mut target.json, self.json);
        apply(&mut target.curl, self.curl);
        apply(&mut target.jwt, self.jwt);
        apply(&mut target.cron, self.cron);
        apply(&mut target.number_base, self.number_base);
        apply(&mut target.identifier, self.identifier);
        apply(&mut target.ip_cidr, self.ip_cidr);
        changed
    }
}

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
    pub smart_views: SmartViewsOptions,
    pub promote_on_paste: bool,
    pub delete_confirm_policy: DeleteConfirmPolicy,
    pub keep_search_on_hide: bool,
    pub keep_filter_on_hide: bool,
    pub clear_on_quit: bool,
    pub show_invisible_characters: bool,
    pub max_text_size_mb: u32,
    pub max_image_size_mb: u32,
    pub auto_image_ocr: bool,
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
            hover_preview_enabled: true,
            hover_preview_delay_ms: DEFAULT_HOVER_PREVIEW_DELAY_MS,
            link_preview_enabled: true,
            smart_views: SmartViewsOptions::default(),
            promote_on_paste: true,
            delete_confirm_policy: DeleteConfirmPolicy::Marked,
            keep_search_on_hide: true,
            keep_filter_on_hide: true,
            clear_on_quit: false,
            show_invisible_characters: false,
            max_text_size_mb: nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB,
            max_image_size_mb: nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB,
            auto_image_ocr: true,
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
        options.hover_preview_enabled =
            db.preference("clipboard_hover_preview_enabled")?.as_deref() != Some("false");
        options.hover_preview_delay_ms = db
            .preference("clipboard_hover_preview_delay_ms")?
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|delay| *delay <= MAX_HOVER_PREVIEW_DELAY_MS)
            .unwrap_or(DEFAULT_HOVER_PREVIEW_DELAY_MS);
        options.link_preview_enabled =
            db.preference("clipboard_link_preview_enabled")?.as_deref() != Some("false");
        options.smart_views = db
            .preference("clipboard_smart_views")?
            .and_then(|value| serde_json::from_str::<SmartViewsOptions>(&value).ok())
            .unwrap_or_default();
        options.promote_on_paste =
            db.preference("clipboard_promote_on_paste")?.as_deref() != Some("false");
        options.delete_confirm_policy = db
            .preference("clipboard_delete_confirm_policy")?
            .as_deref()
            .and_then(DeleteConfirmPolicy::parse)
            .unwrap_or(DeleteConfirmPolicy::Marked);
        options.keep_search_on_hide =
            db.preference("clipboard_keep_search_on_hide")?.as_deref() != Some("false");
        options.keep_filter_on_hide =
            db.preference("clipboard_keep_filter_on_hide")?.as_deref() != Some("false");
        options.clear_on_quit = db
            .preference("clipboard_clear_on_quit")?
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
        options.auto_image_ocr =
            db.preference("clipboard_auto_image_ocr")?.as_deref() != Some("false");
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

    pub(crate) fn apply_paste_actions_reset(&mut self, clipboard_write: bool) {
        if clipboard_write {
            self.paste_as_plain_text = false;
        }
        self.left_click_action = ClipboardLeftClickAction::ClickPaste;
        self.middle_click_action = ClipboardMiddleClickAction::None;
        self.promote_on_paste = true;
        self.delete_confirm_policy = DeleteConfirmPolicy::Marked;
    }

    pub(crate) fn effective_link_preview_enabled(&self) -> bool {
        self.smart_views.urls && self.link_preview_enabled
    }

    pub(crate) fn effective_image_file_preview_enabled(&self) -> bool {
        self.smart_views.images_colors && self.smart_views.image_file_preview
    }

    pub(crate) fn effective_file_preview_enabled(&self) -> bool {
        self.smart_views.docs_utilities && self.smart_views.file_preview
    }

    pub(crate) fn effective_image_qr_enabled(&self) -> bool {
        self.smart_views.images_colors && self.smart_views.image_qr
    }

    pub(crate) fn apply_display_preview_reset(&mut self) {
        self.image_height = DEFAULT_IMAGE_HEIGHT;
        self.show_invisible_characters = false;
        self.hover_preview_enabled = true;
        self.hover_preview_delay_ms = DEFAULT_HOVER_PREVIEW_DELAY_MS;
    }

    pub(crate) fn apply_window_search_reset(&mut self) {
        self.records_open_focus = RecordsOpenFocus::default();
        self.search = ClipboardSearchOptions::default();
        self.keep_search_on_hide = true;
        self.keep_filter_on_hide = true;
    }

    pub(crate) fn apply_storage_retention_reset(&mut self) {
        self.history_policy = HistoryPolicy::default();
        self.clear_on_quit = false;
    }
}

pub(crate) fn paste_actions_reset_entries(clipboard_write: bool) -> Vec<(&'static str, String)> {
    let mut entries = vec![
        (
            "clipboard_left_click_action",
            ClipboardLeftClickAction::ClickPaste.as_str().to_owned(),
        ),
        (
            "clipboard_middle_click_action",
            ClipboardMiddleClickAction::None.as_str().to_owned(),
        ),
        ("clipboard_promote_on_paste", "true".into()),
        (
            "clipboard_delete_confirm_policy",
            DeleteConfirmPolicy::Marked.as_str().to_owned(),
        ),
    ];
    if clipboard_write {
        entries.push(("clipboard_paste_as_plain_text", "false".into()));
    }
    entries
}

pub(crate) fn display_preview_reset_entries() -> Vec<(&'static str, String)> {
    vec![
        ("clipboard_image_height", DEFAULT_IMAGE_HEIGHT.to_string()),
        ("clipboard_show_invisible_characters", "false".into()),
        ("clipboard_hover_preview_enabled", "true".into()),
        (
            "clipboard_hover_preview_delay_ms",
            DEFAULT_HOVER_PREVIEW_DELAY_MS.to_string(),
        ),
    ]
}

pub(crate) fn window_search_reset_entries() -> Vec<(&'static str, String)> {
    vec![
        (
            "window_position_mode",
            nami::model::WindowPositionMode::Mouse.as_str().to_owned(),
        ),
        (
            "records_open_focus",
            serde_json::to_string(&RecordsOpenFocus::default())
                .unwrap_or_else(|_| "\"search\"".into()),
        ),
        (
            "clipboard_search_options",
            serde_json::to_string(&ClipboardSearchOptions::default()).unwrap_or_else(|_| {
                "{\"mode\":\"mixed\",\"body\":true,\"note\":true,\"imageText\":true}".into()
            }),
        ),
        ("clipboard_keep_search_on_hide", "true".into()),
        ("clipboard_keep_filter_on_hide", "true".into()),
    ]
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
    if enabled {
        app.state::<AppState>().capture_suspend.resume();
    }
    set_recording(&app, Some(enabled)).await
}

#[tauri::command]
pub async fn clipboard_auto_image_ocr_set(
    window: Webview,
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().image_ocr {
        return Err("platform_unavailable".into());
    }
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let value = if enabled { "true" } else { "false" };
    database(&app, move |db| {
        db.preference_set("clipboard_auto_image_ocr", value)
    })
    .await?;
    {
        let mut options = nami::lock_or_recover(&state.clipboard_options);
        if options.auto_image_ocr != enabled {
            options.auto_image_ocr = enabled;
            state.image_index_epoch.fetch_add(1, Ordering::SeqCst);
        }
    }
    publish_controls(&app, &state);
    Ok(())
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

fn reset_ignored_pasteboard_types_list() -> Vec<String> {
    nami::clipboard::DEFAULT_IGNORED_PASTEBOARD_TYPES
        .into_iter()
        .map(str::to_owned)
        .collect()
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
    let types = reset_ignored_pasteboard_types_list();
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

fn replace_ignored_regex_in_list(
    patterns: &mut Vec<String>,
    old_pattern: &str,
    new_pattern: &str,
) -> Result<Option<Vec<regex::Regex>>, String> {
    let _compiled_new = nami::clipboard::compile_ignored_regex(new_pattern)?;
    let Some(index) = patterns.iter().position(|existing| existing == old_pattern) else {
        return Ok(None);
    };
    if patterns
        .iter()
        .enumerate()
        .any(|(i, existing)| i != index && existing == new_pattern)
    {
        patterns.remove(index);
    } else {
        patterns[index] = new_pattern.to_owned();
    }
    let compiled = patterns
        .iter()
        .map(|entry| nami::clipboard::compile_ignored_regex(entry))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(compiled))
}

#[tauri::command]
pub async fn clipboard_ignored_regex_update(
    window: Webview,
    app: AppHandle,
    old_pattern: String,
    new_pattern: String,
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
    let Some(compiled) = replace_ignored_regex_in_list(&mut patterns, &old_pattern, &new_pattern)?
    else {
        return Ok(patterns);
    };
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
    smart_views: SmartViewsOptions,
    auto_image_ocr: bool,
    promote_on_paste: bool,
    delete_confirm_policy: DeleteConfirmPolicy,
    keep_search_on_hide: bool,
    keep_filter_on_hide: bool,
    clear_on_quit: bool,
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
            smart_views: self.smart_views,
            auto_image_ocr: self.auto_image_ocr,
            promote_on_paste: self.promote_on_paste,
            delete_confirm_policy: self.delete_confirm_policy,
            keep_search_on_hide: self.keep_search_on_hide,
            keep_filter_on_hide: self.keep_filter_on_hide,
            clear_on_quit: self.clear_on_quit,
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
    _app: AppHandle,
    action: nami::shortcuts::ClipboardRecordAction,
    _binding: Option<nami::shortcuts::KeyBinding>,
    _enabled: Option<bool>,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    if !action.is_customizable() {
        return Err("invalid_argument".into());
    }
    Err("invalid_argument".into())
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
    ClearOnQuit(bool),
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
    clear_on_quit: Option<bool>,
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
    if let Some(clear_quit) = clear_on_quit {
        push((
            "clipboard_clear_on_quit",
            clear_quit.to_string(),
            true,
            BehaviorUpdate::ClearOnQuit(clear_quit),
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
    clear_on_quit: Option<bool>,
    show_invisible_characters: Option<bool>,
) -> Result<(), String> {
    authorize(&window, &["settings"])?;
    let caps = platform::capabilities();
    if paste_as_plain_text.is_some() && !caps.clipboard_write {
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
        clear_on_quit,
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
            BehaviorUpdate::ClearOnQuit(clear_quit) => options.clear_on_quit = clear_quit,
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
    let effective_enabled = {
        let mut options = nami::lock_or_recover(&state.clipboard_options);
        options.link_preview_enabled = enabled;
        options.effective_link_preview_enabled()
    };
    if effective_enabled {
        state.link_preview.reset_favicon_state();
    } else {
        state.link_preview.on_link_preview_disabled();
        crate::link_preview::clear_http_clients();
    }
    publish_controls(&app, &state);
    Ok(())
}

#[tauri::command]
pub async fn clipboard_smart_views_set(
    window: Webview,
    app: AppHandle,
    patch: SmartViewsPatch,
) -> Result<SmartViewsOptions, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    let mut next = nami::lock_or_recover(&state.clipboard_options).smart_views;
    if !patch.apply_to(&mut next) {
        return Err("invalid_argument".into());
    }
    let value = serde_json::to_string(&next).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_smart_views", &value)
    })
    .await?;
    let (
        was_effective,
        is_effective,
        was_image_file_effective,
        is_image_file_effective,
        was_image_qr_effective,
        is_image_qr_effective,
        was_file_preview_effective,
        is_file_preview_effective,
    ) = {
        let mut options = nami::lock_or_recover(&state.clipboard_options);
        let was_effective = options.effective_link_preview_enabled();
        let was_image_file_effective = options.effective_image_file_preview_enabled();
        let was_image_qr_effective = options.effective_image_qr_enabled();
        let was_file_preview_effective = options.effective_file_preview_enabled();
        options.smart_views = next;
        (
            was_effective,
            options.effective_link_preview_enabled(),
            was_image_file_effective,
            options.effective_image_file_preview_enabled(),
            was_image_qr_effective,
            options.effective_image_qr_enabled(),
            was_file_preview_effective,
            options.effective_file_preview_enabled(),
        )
    };
    if was_effective && !is_effective {
        state.link_preview.on_link_preview_disabled();
        crate::link_preview::clear_http_clients();
    } else if !was_effective && is_effective {
        state.link_preview.reset_favicon_state();
    }
    if was_image_file_effective && !is_image_file_effective {
        state.verified_image_cache.clear_local_probes();
        crate::media::clear_preview_source_cache();
        crate::media::remove_file_thumbs_async(&app).await;
        platform::clear_icon_caches();
    }
    if was_image_qr_effective && !is_image_qr_effective {
        nami::lock_or_recover(&state.windows).invalidate_preview_qr();
        crate::clipboard_text::clear_qr_cache();
    }
    if was_file_preview_effective && !is_file_preview_effective {
        state.verified_image_cache.clear_text_probes();
    }
    publish_controls(&app, &state);
    Ok(next)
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
}

// Split stored image bytes into referenced images (counted under Images) and orphan files (counted under Cache).
fn split_image_bytes_by_status(
    root: &Path,
    referenced: &std::collections::HashMap<String, StorageStatusBucket>,
) -> Result<(u64, [u64; 4], u64), String> {
    use std::fs::{read_dir, symlink_metadata};
    use std::io::ErrorKind;
    for directory in [root.to_path_buf(), root.join("origin")] {
        match symlink_metadata(directory) {
            Ok(info) if info.is_dir() => (),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok((0, [0; 4], 0)),
            _ => return Err("storage_path".into()),
        }
    }
    let read_error = |_| "storage_unavailable";
    let mut referenced_bytes = 0u64;
    let mut status_bytes = [0u64; 4];
    let mut orphan_bytes = 0u64;
    for bucket in read_dir(root.join("origin")).map_err(read_error)? {
        let bucket = bucket.map_err(read_error)?;
        if !bucket.file_type().map_err(read_error)?.is_dir() {
            continue;
        }
        let bucket_name = bucket.file_name();
        let bucket_name = bucket_name.to_str();
        for file in read_dir(bucket.path()).map_err(read_error)? {
            let file = file.map_err(read_error)?;
            if file.file_type().map_err(read_error)?.is_file() {
                let len = match file.metadata() {
                    Ok(info) => info.len(),
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    Err(error) => return Err(read_error(error).into()),
                };
                let status = bucket_name
                    .zip(file.file_name().to_str())
                    .and_then(|(b, f)| referenced.get(&format!("origin/{b}/{f}")).copied());
                if let Some(status) = status {
                    referenced_bytes = referenced_bytes.saturating_add(len);
                    status_bytes[status as usize] =
                        status_bytes[status as usize].saturating_add(len);
                } else {
                    orphan_bytes = orphan_bytes.saturating_add(len);
                }
            }
        }
    }
    Ok((referenced_bytes, status_bytes, orphan_bytes))
}

#[cfg(test)]
fn split_image_bytes(
    root: &Path,
    referenced: &std::collections::HashSet<String>,
) -> Result<(u64, u64), String> {
    let map: std::collections::HashMap<String, StorageStatusBucket> = referenced
        .iter()
        .cloned()
        .map(|path| (path, StorageStatusBucket::Ordinary))
        .collect();
    let (referenced_bytes, _, orphan_bytes) = split_image_bytes_by_status(root, &map)?;
    Ok((referenced_bytes, orphan_bytes))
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
        }
    }
}

struct StorageRefs {
    referenced_images: std::collections::HashMap<String, StorageStatusBucket>,
    referenced_blobs: std::collections::HashSet<String>,
    blob_root: Option<PathBuf>,
    sqlite_freelist_bytes: u64,
}

fn collect_storage_refs(db: &HistoryDatabase) -> Result<StorageRefs, String> {
    Ok(StorageRefs {
        referenced_images: db.referenced_image_status_buckets()?,
        referenced_blobs: db.referenced_clipboard_blobs()?,
        blob_root: db.blob_root().map(Path::to_path_buf),
        sqlite_freelist_bytes: db.sqlite_freelist_bytes()?,
    })
}

fn sum_cache_bytes_blocking(app: &AppHandle, refs: &StorageRefs, orphan_images: u64) -> u64 {
    let orphan_blobs = refs.blob_root.as_deref().map_or(0, |dir| {
        nami::database::orphan_clipboard_blob_bytes(dir, &refs.referenced_blobs)
    });
    let migrated_trash = crate::storage_location::migrated_trash_bytes(app);
    crate::media::app_cache_bytes(app)
        .saturating_add(orphan_images)
        .saturating_add(orphan_blobs)
        .saturating_add(migrated_trash)
        .saturating_add(refs.sqlite_freelist_bytes)
}

async fn compute_total_cache_bytes(app: &AppHandle, refs: StorageRefs) -> u64 {
    let root = image_root(app).ok();
    let app_for_cache = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let orphan_images = root
            .as_deref()
            .and_then(|dir| split_image_bytes_by_status(dir, &refs.referenced_images).ok())
            .map_or(0, |(_, _, orphan)| orphan);
        sum_cache_bytes_blocking(&app_for_cache, &refs, orphan_images)
    })
    .await
    .unwrap_or(0)
}

async fn build_storage_usage(
    app: &AppHandle,
    mut breakdown: ClipboardStorageBreakdown,
    refs: StorageRefs,
) -> Result<StorageUsageSnapshot, String> {
    let root = image_root(app)?;
    let app_for_cache = app.clone();
    let (referenced_media, status_media, cache_bytes) =
        tauri::async_runtime::spawn_blocking(move || {
            let (referenced_media, status_media, orphan_images) =
                split_image_bytes_by_status(&root, &refs.referenced_images)?;
            let cache_bytes = sum_cache_bytes_blocking(&app_for_cache, &refs, orphan_images);
            Ok::<_, String>((referenced_media, status_media, cache_bytes))
        })
        .await
        .map_err(|_| "storage_worker")??;
    let both_media = status_media[StorageStatusBucket::PinnedBookmarked as usize];
    breakdown.image.bytes = breakdown.image.bytes.saturating_add(referenced_media);
    breakdown.status.ordinary.bytes = breakdown
        .status
        .ordinary
        .bytes
        .saturating_add(status_media[StorageStatusBucket::Ordinary as usize]);
    breakdown.status.bookmarked.bytes = breakdown
        .status
        .bookmarked
        .bytes
        .saturating_add(status_media[StorageStatusBucket::Bookmarked as usize])
        .saturating_add(both_media);
    breakdown.status.pinned.bytes = breakdown
        .status
        .pinned
        .bytes
        .saturating_add(status_media[StorageStatusBucket::Pinned as usize])
        .saturating_add(both_media);
    breakdown.status.pinned_bookmarked.bytes = breakdown
        .status
        .pinned_bookmarked
        .bytes
        .saturating_add(both_media);
    Ok(StorageUsageSnapshot {
        bytes: breakdown.total_bytes().saturating_add(cache_bytes),
        breakdown,
        cache_bytes,
    })
}

pub(crate) async fn storage_usage_snapshot(
    app: &AppHandle,
) -> Result<StorageUsageSnapshot, String> {
    let (breakdown, refs) = database(app, |db| {
        Ok((db.clipboard_storage_breakdown()?, collect_storage_refs(db)?))
    })
    .await?;
    build_storage_usage(app, breakdown, refs).await
}

async fn publish_storage_usage(app: &AppHandle, usage: StorageUsageSnapshot) {
    let state = app.state::<AppState>();
    let revision = state.clipboard_revision.load(Ordering::SeqCst);
    *nami::lock_or_recover(&state.tray_storage_snapshot) = Some(usage);
    state.tray_disk_revision.store(revision, Ordering::SeqCst);
    let _ = app.emit("records_storage_changed", usage);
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
        let (policy, refs) = database(&app, |db| {
            Ok((db.clipboard_history_policy()?, collect_storage_refs(db)?))
        })
        .await?;
        let cache_bytes = compute_total_cache_bytes(&app, refs).await;
        let cache_changed = cache_bytes != usage.cache_bytes;
        usage.cache_bytes = cache_bytes;
        usage.bytes = usage.breakdown.total_bytes().saturating_add(cache_bytes);
        if cache_changed && state.clipboard_revision.load(Ordering::SeqCst) == current_rev {
            *nami::lock_or_recover(&state.tray_storage_snapshot) = Some(usage);
        }
        return Ok(StorageInfo::from_parts(usage, policy));
    }
    let generation = state
        .tray_disk_refresh_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let revision = state.clipboard_revision.load(Ordering::SeqCst);
    let (breakdown, policy, refs) = database(&app, move |db| {
        Ok((
            db.clipboard_storage_breakdown()?,
            db.clipboard_history_policy()?,
            collect_storage_refs(db)?,
        ))
    })
    .await?;
    let usage = build_storage_usage(&app, breakdown, refs).await?;
    if state.tray_disk_refresh_generation.load(Ordering::SeqCst) == generation
        && state.clipboard_revision.load(Ordering::SeqCst) == revision
    {
        *nami::lock_or_recover(&state.tray_storage_snapshot) = Some(usage);
        state.tray_disk_revision.store(revision, Ordering::SeqCst);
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
    deleted_groups: usize,
}

fn clipboard_clear_categories(scope: &str) -> Result<u8, String> {
    match scope {
        "ordinary" => Ok(1),
        "all" => Ok(7),
        _ => Err("invalid_argument".into()),
    }
}

#[tauri::command]
pub async fn clipboard_clear_preview(
    window: Webview,
    app: AppHandle,
) -> Result<CleanupPreview, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let _task_guard = crate::StorageTaskGuard::new(&app);
    database(&app, move |db| {
        db.records_cleanup_preview_with_media(None, None)
    })
    .await
}

#[tauri::command]
pub async fn clipboard_clear_apply(
    window: Webview,
    app: AppHandle,
    scope: String,
    token: String,
) -> Result<CleanupResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    let categories = clipboard_clear_categories(&scope)?;
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid_argument".into());
    }
    let _task_guard = crate::StorageTaskGuard::new(&app);
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    cleanup_locked(&app, None, categories, false, Some(token), true).await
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
    let (mut preview, refs) = database(&app, move |db| {
        let preview = db.records_cleanup_preview_with_media(policy, root.as_deref())?;
        let refs = if policy.is_none() {
            Some(collect_storage_refs(db)?)
        } else {
            None
        };
        Ok((preview, refs))
    })
    .await?;
    if let Some(refs) = refs {
        let cache_bytes = compute_total_cache_bytes(&app, refs).await;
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
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    if policy.is_none() && categories == 0 && clear_cache {
        let cleared_bytes = clear_caches_and_orphans_locked(&app).await;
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
            deleted_groups: 0,
        });
    }
    let result = cleanup_locked(&app, policy, categories, clear_cache, Some(token), true).await?;
    if let Some(policy) = policy {
        nami::lock_or_recover(&state.clipboard_options).history_policy = policy;
        *nami::lock_or_recover(&state.last_heavy_retention_sweep) = None;
    }
    Ok(result)
}

#[tauri::command]
pub async fn records_storage_cleanup_preview(
    window: Webview,
    app: AppHandle,
    target: StorageCleanupTarget,
) -> Result<StorageCleanupPreview, String> {
    authorize(&window, &["settings"])?;
    let _task_guard = crate::StorageTaskGuard::new(&app);
    let root = image_root(&app).ok();
    database(&app, move |db| {
        db.storage_cleanup_preview(target, root.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn records_storage_cleanup_apply(
    window: Webview,
    app: AppHandle,
    target: StorageCleanupTarget,
    delete_groups: Option<bool>,
    bookmark_ids: Option<Vec<Option<String>>>,
    token: String,
) -> Result<CleanupResult, String> {
    authorize(&window, &["settings"])?;
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid_argument".into());
    }
    let delete_groups = delete_groups.unwrap_or(false);
    let _task_guard = crate::StorageTaskGuard::new(&app);
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let before_bytes = storage_usage_snapshot(&app)
        .await
        .ok()
        .map(|usage| usage.bytes);
    let root = image_root(&app)?;
    let root_for_db = root.clone();
    let (outcome, updated_groups) = database(&app, move |db| {
        let outcome = db.storage_cleanup_apply(
            target,
            delete_groups,
            bookmark_ids.as_deref(),
            &token,
            Some(&root_for_db),
        )?;
        let updated_groups = if outcome.deleted_groups > 0 {
            Some(db.bookmark_groups()?)
        } else {
            None
        };
        Ok((outcome, updated_groups))
    })
    .await?;
    let mut result = finish_deleted_records_locked(
        &app,
        root,
        DeletedRecordsBatch {
            removed: outcome.removed,
            images: outcome.unreferenced_images,
            removed_files: outcome.removed_files,
            unreferenced_blobs: outcome.unreferenced_blobs,
            removed_links: outcome.removed_links,
            removed_links_overflowed: outcome.removed_links_overflowed,
        },
        false,
        true,
        before_bytes,
    )
    .await?;
    result.deleted_groups = outcome.deleted_groups;
    if let Some(groups) = updated_groups {
        let _ = crate::clipboard_runtime::sync_bookmark_groups(&app, groups);
        if outcome.removed == 0 {
            let _ = changed_immediate(&app);
        }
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
    let Some(before) = before_bytes else {
        return cleared_cache_bytes;
    };
    if !notify || (removed == 0 && !has_images && !clear_cache) {
        return cleared_cache_bytes;
    }
    if let Some(after_bytes) = fetch_and_publish().await {
        return before.saturating_sub(after_bytes).max(cleared_cache_bytes);
    }
    cleared_cache_bytes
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
    let (removed, removed_files, pending, unreferenced_blobs, blob_root) = {
        let mut guard = nami::lock_or_recover(database);
        let Some(db) = guard.as_mut() else {
            return Ok(0);
        };
        let preview = db.records_cleanup_preview_with_media(None, Some(image_root))?;
        let (removed, images, removed_files, unreferenced_blobs) = db
            .clipboard_cleanup_with_media_and_blobs(
                None,
                1,
                Some(&preview.token),
                Some(image_root),
            )?;
        let pending = if removed > 0 || !images.is_empty() {
            db.pending_clipboard_image_deletions()?
        } else {
            Vec::new()
        };
        let blob_root = db.blob_root().map(Path::to_path_buf);
        (
            removed,
            removed_files,
            pending,
            unreferenced_blobs,
            blob_root,
        )
    };
    if !unreferenced_blobs.is_empty() && !backup_image_gate.defer_orphan_cleanup_if_exporting() {
        if let Some(blob_dir) = blob_root {
            for rel in unreferenced_blobs {
                let _ = nami::clipboard::remove_blob(&blob_dir, &rel);
            }
        }
    }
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

/// Immediately unlink unreferenced external text/HTML/RTF blobs (caller holds `clipboard_writes`).
/// Defers safely to background orphan sweep if a backup export/migration is active.
pub(crate) async fn unlink_blobs_locked(app: &AppHandle, blobs: Vec<String>) {
    if blobs.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    if state.backup_image_gate.defer_orphan_cleanup_if_exporting() {
        state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
        return;
    }
    let Ok(Some(blob_root)) = database(app, |db| Ok(db.blob_root().map(Path::to_path_buf))).await
    else {
        return;
    };
    let _ = tauri::async_runtime::spawn_blocking(move || {
        for rel in blobs {
            let _ = nami::clipboard::remove_blob(&blob_root, &rel);
        }
    })
    .await;
}

/// Lossless full cache & orphan sweep (caller holds `clipboard_writes`).
/// Clears all rebuildable caches, stale backup staging files, orphan images/blobs, migrated trash,
/// unreferenced source_apps, and compacts SQLite freelist when needed.
pub(crate) async fn clear_caches_and_orphans_locked(app: &AppHandle) -> u64 {
    let mut reclaimed = crate::media::clear_all_app_caches(app).await;
    let state = app.state::<AppState>();
    if state.backup_image_gate.defer_orphan_cleanup_if_exporting() {
        state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
        return reclaimed;
    }
    if let Ok(root) = image_root(app) {
        if let Ok(retry) = retry_image_deletions_detailed_locked(app, root.clone()).await {
            reclaimed = reclaimed.saturating_add(retry.reclaimed_bytes);
        }
        if let Ok((referenced_images, referenced_blobs, blob_root)) = database(app, |db| {
            Ok((
                db.referenced_clipboard_images()?,
                db.referenced_clipboard_blobs()?,
                db.blob_root().map(Path::to_path_buf),
            ))
        })
        .await
        {
            let app_for_trash = app.clone();
            let (orphan_bytes, orphan_paths) = tauri::async_runtime::spawn_blocking(move || {
                let (_img_files, img_bytes, paths) = nami::database::unlink_orphan_clipboard_images(
                    &root,
                    &referenced_images,
                    std::time::Duration::ZERO,
                );
                let blob_bytes = blob_root.as_deref().map_or(0, |dir| {
                    nami::database::unlink_orphan_clipboard_blobs(
                        dir,
                        &referenced_blobs,
                        std::time::Duration::ZERO,
                    )
                    .1
                });
                let (_trash_files, trash_bytes) =
                    crate::storage_location::cleanup_all_migrated_trash(&app_for_trash);
                (
                    img_bytes
                        .saturating_add(blob_bytes)
                        .saturating_add(trash_bytes),
                    paths,
                )
            })
            .await
            .unwrap_or((0, Vec::new()));
            reclaimed = reclaimed.saturating_add(orphan_bytes);
            if !orphan_paths.is_empty() {
                crate::media::remove_thumbs_for_image_paths_async(app, orphan_paths).await;
            }
        }
    }
    if let Ok(compacted_bytes) = database(app, |db| {
        let _ = db.reclaim_unreferenced_source_apps()?;
        db.compact_if_needed(nami::database::SqliteCompactPolicy::FORCE)
    })
    .await
    {
        reclaimed = reclaimed.saturating_add(compacted_bytes);
    }
    reclaimed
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
        let cleared_bytes = clear_caches_and_orphans_locked(app).await;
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
            deleted_groups: 0,
        });
    }

    // Only a confirmed user operation reports reclaimed bytes. Periodic retention
    // must not inventory the entire history while holding the capture gate.
    let before_bytes = if notify && token.is_some() {
        storage_usage_snapshot(app)
            .await
            .ok()
            .map(|usage| usage.bytes)
    } else {
        None
    };
    let root = image_root(app)?;
    let root_for_db = root.clone();
    let outcome = database(app, move |db| {
        db.clipboard_cleanup_with_media_blobs_and_links(
            policy,
            categories,
            token.as_deref(),
            Some(&root_for_db),
        )
    })
    .await?;
    finish_deleted_records_locked(
        app,
        root,
        DeletedRecordsBatch {
            removed: outcome.removed,
            images: outcome.unreferenced_images,
            removed_files: outcome.removed_files,
            unreferenced_blobs: outcome.unreferenced_blobs,
            removed_links: outcome.removed_links,
            removed_links_overflowed: outcome.removed_links_overflowed,
        },
        clear_cache,
        notify,
        before_bytes,
    )
    .await
}

struct DeletedRecordsBatch {
    removed: usize,
    images: Vec<String>,
    removed_files: bool,
    unreferenced_blobs: Vec<String>,
    removed_links: Vec<String>,
    removed_links_overflowed: bool,
}

fn invalidate_caches_for_deleted_records(
    verified_image_cache: &crate::clipboard_detail::VerifiedImageCache,
    has_images: bool,
    removed_files: bool,
) {
    if !has_images && !removed_files {
        return;
    }
    if has_images {
        verified_image_cache.clear();
    } else {
        verified_image_cache.clear_local_probes();
    }
    crate::media::clear_runtime_media_caches();
    crate::clipboard_text::clear_image_text_cache();
}

async fn finish_deleted_records_locked(
    app: &AppHandle,
    root: PathBuf,
    batch: DeletedRecordsBatch,
    clear_cache: bool,
    notify: bool,
    before_bytes: Option<u64>,
) -> Result<CleanupResult, String> {
    let DeletedRecordsBatch {
        removed,
        images,
        removed_files,
        unreferenced_blobs,
        removed_links,
        removed_links_overflowed,
    } = batch;
    // Immediately unlink newly unreferenced external text/HTML/RTF blobs (backup-gate protected).
    unlink_blobs_locked(app, unreferenced_blobs).await;
    // The transaction is committed. Notify records even if the filesystem is temporarily inaccessible.
    let cleared_cache_bytes = if clear_cache {
        clear_caches_and_orphans_locked(app).await
    } else {
        invalidate_caches_for_deleted_records(
            &app.state::<AppState>().verified_image_cache,
            !images.is_empty(),
            removed_files,
        );
        if removed > 0 && (removed_links_overflowed || !removed_links.is_empty()) {
            crate::link_preview::purge_deleted_link_caches(
                app,
                removed_links,
                removed_links_overflowed,
            )
            .await;
        }
        if removed_files {
            crate::media::remove_file_thumbs_async(app).await;
        }
        0
    };
    if notify && removed > 0 {
        let _ = changed_immediate(app);
    }
    let media_cleanup_failed = if notify || !images.is_empty() {
        retry_image_deletions_locked(app, root)
            .await
            .unwrap_or(true)
    } else {
        false
    };
    if notify && removed > 0 && !clear_cache {
        let _ = database(app, |db| {
            let _ = db.compact_if_needed(nami::database::SqliteCompactPolicy::DEBOUNCED)?;
            Ok(())
        })
        .await;
    }
    if notify && removed > 0 && before_bytes.is_none() {
        crate::tray_menu::refresh_disk_usage(app, 100);
    }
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
        deleted_groups: 0,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ImageDeletionRetry {
    pub(crate) unlinked: usize,
    pub(crate) reclaimed_bytes: u64,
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
            reclaimed_bytes: 0,
            failed: false,
            deferred: true,
        });
    }
    let pending = database(app, |db| db.pending_clipboard_image_deletions()).await?;
    if pending.is_empty() {
        return Ok(ImageDeletionRetry::default());
    }
    let (complete, reclaimed_bytes, failed) = tauri::async_runtime::spawn_blocking(move || {
        let sizes: std::collections::HashMap<String, u64> = pending
            .iter()
            .filter_map(|(rel, _)| {
                let len = std::fs::symlink_metadata(root.join(rel))
                    .ok()
                    .filter(|meta| meta.is_file())
                    .map(|meta| meta.len())?;
                Some((rel.clone(), len))
            })
            .collect();
        let (complete, failed) = nami::database::unlink_pending_clipboard_images(&root, pending);
        let reclaimed_bytes = complete.iter().fold(0u64, |acc, rel| {
            acc.saturating_add(sizes.get(rel).copied().unwrap_or(0))
        });
        (complete, reclaimed_bytes, failed)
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
        reclaimed_bytes,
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
        for label in crate::ALL_WEBVIEWS {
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
        assert_eq!(focus(&db), "search");
        for (stored, expected) in [
            ("\"search\"", "search"),
            ("\"list\"", "list"),
            ("\"unknown\"", "search"),
        ] {
            db.preference_set("records_open_focus", stored).unwrap();
            assert_eq!(focus(&db), expected, "stored {stored}");
        }
    }

    #[test]
    fn loads_and_matches_custom_pasteboard_types_and_ignored_regexps() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        // Unsaved preference loads the 6 built-in editable pasteboard type defaults (including Universal Clipboard).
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
        assert!(fresh.ignores_pasteboard_type(nami::clipboard::UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE));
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
    fn reset_ignored_pasteboard_types_restores_all_defaults_including_universal_clipboard() {
        let restored = super::reset_ignored_pasteboard_types_list();
        assert_eq!(
            restored,
            nami::clipboard::DEFAULT_IGNORED_PASTEBOARD_TYPES
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        );
        assert!(restored
            .iter()
            .any(|item| item == nami::clipboard::UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE));
    }

    #[test]
    fn loads_hover_preview_preferences_with_safe_defaults_and_bounds() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert!(fresh.hover_preview_enabled);
        assert_eq!(fresh.hover_preview_delay_ms, DEFAULT_HOVER_PREVIEW_DELAY_MS);
        let controls = fresh.controls();
        assert!(controls.hover_preview_enabled);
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

        db.preference_set("clipboard_hover_preview_enabled", "false")
            .unwrap();
        assert!(!ClipboardOptions::load(&db).unwrap().hover_preview_enabled);
        db.preference_set("clipboard_hover_preview_enabled", "true")
            .unwrap();
        assert!(ClipboardOptions::load(&db).unwrap().hover_preview_enabled);
        db.preference_set("clipboard_hover_preview_enabled", "yes")
            .unwrap();
        assert!(ClipboardOptions::load(&db).unwrap().hover_preview_enabled);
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
    fn loads_smart_views_preferences_and_computes_effective_link_preview() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert_eq!(fresh.smart_views, SmartViewsOptions::default());
        assert!(fresh.effective_link_preview_enabled());

        // Forward-compatible partial JSON fills omitted fields with true,
        // and backward-compatible JSON ignores legacy removed keys (math, decoded).
        db.preference_set(
            "clipboard_smart_views",
            r#"{"urls":false,"json":false,"math":false,"decoded":false}"#,
        )
        .unwrap();
        let partial = ClipboardOptions::load(&db).unwrap();
        assert!(!partial.smart_views.urls);
        assert!(!partial.smart_views.json);
        assert!(partial.smart_views.docs_utilities);
        assert!(partial.smart_views.markdown);
        assert!(!partial.effective_link_preview_enabled());

        // Malformed JSON falls back to all-enabled defaults.
        db.preference_set("clipboard_smart_views", "{broken-json")
            .unwrap();
        let malformed = ClipboardOptions::load(&db).unwrap();
        assert_eq!(malformed.smart_views, SmartViewsOptions::default());
        assert!(malformed.effective_link_preview_enabled());

        // Patch helper updates only provided fields and rejects empty patches.
        let mut target = SmartViewsOptions::default();
        assert!(!SmartViewsPatch::default().apply_to(&mut target));
        let applied = SmartViewsPatch {
            dev_debugging: Some(false),
            color: Some(false),
            ..Default::default()
        }
        .apply_to(&mut target);
        assert!(applied);
        assert!(!target.dev_debugging);
        assert!(!target.color);
        assert!(target.urls);
        assert!(target.markdown);

        // Effective link preview requires both urls group and link_preview_enabled.
        let mut opts = ClipboardOptions::default();
        assert!(opts.effective_link_preview_enabled());
        assert!(opts.effective_image_file_preview_enabled());
        opts.smart_views.urls = false;
        assert!(!opts.effective_link_preview_enabled());
        opts.smart_views.urls = true;
        opts.link_preview_enabled = false;
        assert!(!opts.effective_link_preview_enabled());

        // Effective image file preview requires both images_colors group and image_file_preview.
        opts.smart_views.images_colors = false;
        assert!(!opts.effective_image_file_preview_enabled());
        opts.smart_views.images_colors = true;
        opts.smart_views.image_file_preview = false;
        assert!(!opts.effective_image_file_preview_enabled());
        opts.smart_views.image_file_preview = true;
        assert!(opts.effective_image_file_preview_enabled());

        // Effective file preview requires both docs_utilities group and file_preview.
        assert!(opts.effective_file_preview_enabled());
        opts.smart_views.docs_utilities = false;
        assert!(!opts.effective_file_preview_enabled());
        opts.smart_views.docs_utilities = true;
        opts.smart_views.file_preview = false;
        assert!(!opts.effective_file_preview_enabled());
        opts.smart_views.file_preview = true;
        assert!(opts.effective_file_preview_enabled());

        // Effective image QR requires both images_colors group and image_qr.
        assert!(opts.effective_image_qr_enabled());
        opts.smart_views.images_colors = false;
        assert!(!opts.effective_image_qr_enabled());
        opts.smart_views.images_colors = true;
        opts.smart_views.image_qr = false;
        assert!(!opts.effective_image_qr_enabled());
        opts.smart_views.image_qr = true;
        assert!(opts.effective_image_qr_enabled());
    }

    #[test]
    fn loads_image_height_preference_with_safe_default_and_bounds() {
        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let fresh = ClipboardOptions::load(&db).unwrap();
        assert_eq!(fresh.image_height, DEFAULT_IMAGE_HEIGHT);
        assert_eq!(fresh.controls().image_height, 50);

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
            nami::clipboard::CaptureSizeLimits::from_mb(16, 64)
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
        let background = finalize_cleanup_usage(true, 3, true, false, None, 0, || async {
            panic!("scheduled retention has no user-visible reclaimed byte count");
        })
        .await;
        assert_eq!(background, 0);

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
        assert!(fresh.keep_search_on_hide);
        assert!(fresh.keep_filter_on_hide);

        let controls = serde_json::to_value(fresh.controls()).unwrap();
        assert_eq!(controls["promoteOnPaste"], true);
        assert_eq!(controls["deleteConfirmPolicy"], "marked");
        assert_eq!(controls["keepSearchOnHide"], true);
        assert_eq!(controls["keepFilterOnHide"], true);

        // Invalid DB values fall back cleanly to documented defaults.
        db.preference_set("clipboard_promote_on_paste", "invalid")
            .unwrap();
        db.preference_set("clipboard_delete_confirm_policy", "invalid")
            .unwrap();
        db.preference_set("clipboard_keep_search_on_hide", "yes")
            .unwrap();
        db.preference_set("clipboard_keep_filter_on_hide", "1")
            .unwrap();
        let fallback = ClipboardOptions::load(&db).unwrap();
        assert!(fallback.promote_on_paste);
        assert_eq!(fallback.delete_confirm_policy, DeleteConfirmPolicy::Marked);
        assert!(fallback.keep_search_on_hide);
        assert!(fallback.keep_filter_on_hide);

        // Valid configured values persist and serialize into controls.
        db.preference_set("clipboard_promote_on_paste", "false")
            .unwrap();
        db.preference_set("clipboard_delete_confirm_policy", "always")
            .unwrap();
        db.preference_set("clipboard_keep_search_on_hide", "false")
            .unwrap();
        db.preference_set("clipboard_keep_filter_on_hide", "false")
            .unwrap();
        let configured = ClipboardOptions::load(&db).unwrap();
        assert!(!configured.promote_on_paste);
        assert_eq!(
            configured.delete_confirm_policy,
            DeleteConfirmPolicy::Always
        );
        assert!(!configured.keep_search_on_hide);
        assert!(!configured.keep_filter_on_hide);
        let controls = serde_json::to_value(configured.controls()).unwrap();
        assert_eq!(controls["promoteOnPaste"], false);
        assert_eq!(controls["deleteConfirmPolicy"], "always");
        assert_eq!(controls["keepSearchOnHide"], false);
        assert_eq!(controls["keepFilterOnHide"], false);

        db.preference_set("clipboard_delete_confirm_policy", "never")
            .unwrap();
        let configured_never = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            configured_never.delete_confirm_policy,
            DeleteConfirmPolicy::Never
        );
    }

    #[test]
    fn behavior_update_validates_single_field() {
        // 0 fields -> invalid_argument
        assert_eq!(
            resolve_behavior_update(
                None, None, None, None, None, None, None, None, None, None, None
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
                Some(true),
                Some(true)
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
                None
            ),
            Ok((
                "clipboard_keep_filter_on_hide",
                "true".into(),
                true,
                BehaviorUpdate::KeepFilterOnHide(true)
            ))
        );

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
                Some(true),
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
        assert!(!fresh.show_invisible_characters);

        let controls = serde_json::to_value(fresh.controls()).unwrap();
        assert_eq!(controls["clearOnQuit"], false);
        assert_eq!(controls["showInvisibleCharacters"], false);

        // Non-"true" values fall back safely to false.
        for key in [
            "clipboard_clear_on_quit",
            "clipboard_show_invisible_characters",
        ] {
            db.preference_set(key, "yes").unwrap();
        }
        let invalid = ClipboardOptions::load(&db).unwrap();
        assert!(!invalid.clear_on_quit);
        assert!(!invalid.show_invisible_characters);

        for key in [
            "clipboard_clear_on_quit",
            "clipboard_show_invisible_characters",
        ] {
            db.preference_set(key, "true").unwrap();
        }
        let enabled = ClipboardOptions::load(&db).unwrap();
        assert!(enabled.clear_on_quit);
        assert!(enabled.show_invisible_characters);
        let controls = serde_json::to_value(enabled.controls()).unwrap();
        assert_eq!(controls["clearOnQuit"], true);
        assert_eq!(controls["showInvisibleCharacters"], true);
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
        let dummy_file = root
            .join("quit-cleanup-dummy.txt")
            .to_string_lossy()
            .into_owned();
        let files_json = serde_json::to_string(&vec![&dummy_file]).unwrap();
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
                paths: vec![dummy_file],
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
            ("clipboard_clear_on_quit", "true".into()),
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
        assert!(restored.clear_on_quit);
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
        assert!(legacy_loaded.keep_search_on_hide);
        assert!(legacy_loaded.keep_filter_on_hide);
        assert!(!legacy_loaded.clear_on_quit);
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
            ("records_open_focus", r#""list""#.into()),
            ("clipboard_image_height", "128".into()),
            ("clipboard_search_options", custom_search_json),
            ("clipboard_paste_as_plain_text", "true".into()),
            ("clipboard_left_click_action", "doubleClickCopy".into()),
            ("clipboard_middle_click_action", "toggleDetail".into()),
            ("clipboard_hover_preview_enabled", "false".into()),
            ("clipboard_hover_preview_delay_ms", "2500".into()),
            ("clipboard_link_preview_enabled", "false".into()),
            ("clipboard_promote_on_paste", "false".into()),
            ("clipboard_delete_confirm_policy", "never".into()),
            ("clipboard_keep_search_on_hide", "false".into()),
            ("clipboard_keep_filter_on_hide", "false".into()),
            ("clipboard_show_invisible_characters", "true".into()),
            ("clipboard_clear_on_quit", "true".into()),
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
        assert!(options.clear_on_quit);

        // 1. Paste & Actions reset leaves Display & Preview and Window & Search untouched.
        let paste_entries = paste_actions_reset_entries(true);
        db.preferences_set_batch(&paste_entries).unwrap();
        options.apply_paste_actions_reset(true);
        let reloaded = ClipboardOptions::load(&db).unwrap();
        assert!(db.clipboard_capture_enabled().unwrap());
        assert_eq!(reloaded.max_text_size_mb, 12);
        assert_eq!(reloaded.max_image_size_mb, 48);
        assert!(!reloaded.paste_as_plain_text);
        assert_eq!(
            reloaded.left_click_action,
            ClipboardLeftClickAction::ClickPaste
        );
        assert_eq!(
            reloaded.middle_click_action,
            ClipboardMiddleClickAction::None
        );
        assert!(reloaded.promote_on_paste);
        assert_eq!(reloaded.delete_confirm_policy, DeleteConfirmPolicy::Marked);
        // Display & Preview and Window & Search remain untouched.
        assert_ne!(reloaded.image_height, DEFAULT_IMAGE_HEIGHT);
        assert!(reloaded.show_invisible_characters);
        assert!(!reloaded.hover_preview_enabled);
        assert_ne!(
            reloaded.hover_preview_delay_ms,
            DEFAULT_HOVER_PREVIEW_DELAY_MS
        );
        assert!(!reloaded.link_preview_enabled);
        assert!(matches!(
            reloaded.records_open_focus,
            RecordsOpenFocus::List
        ));
        assert_ne!(reloaded.search, ClipboardSearchOptions::default());
        assert!(!reloaded.keep_search_on_hide);
        assert!(!reloaded.keep_filter_on_hide);

        // 2. Display & Preview reset resets display/preview fields while keeping Window & Search (including window position) untouched.
        db.preference_set("window_position_mode", "center").unwrap();
        let display_entries = display_preview_reset_entries();
        db.preferences_set_batch(&display_entries).unwrap();
        options.apply_display_preview_reset();
        assert_eq!(
            db.preference("window_position_mode").unwrap().as_deref(),
            Some("center")
        );
        let after_display = ClipboardOptions::load(&db).unwrap();
        assert_eq!(after_display.image_height, DEFAULT_IMAGE_HEIGHT);
        assert!(!after_display.show_invisible_characters);
        assert!(after_display.hover_preview_enabled);
        assert_eq!(
            after_display.hover_preview_delay_ms,
            DEFAULT_HOVER_PREVIEW_DELAY_MS
        );
        assert!(!after_display.link_preview_enabled);
        assert!(matches!(
            after_display.records_open_focus,
            RecordsOpenFocus::List
        ));
        assert_ne!(after_display.search, ClipboardSearchOptions::default());
        assert!(!after_display.keep_search_on_hide);
        assert!(!after_display.keep_filter_on_hide);

        // 3. Window & Search reset restores window position, focus, search mode, and hide retention toggles.
        let window_search_entries = window_search_reset_entries();
        db.preferences_set_batch(&window_search_entries).unwrap();
        options.apply_window_search_reset();
        assert_eq!(
            db.preference("window_position_mode").unwrap().as_deref(),
            Some("mouse")
        );
        let after_window_search = ClipboardOptions::load(&db).unwrap();
        assert!(matches!(
            after_window_search.records_open_focus,
            RecordsOpenFocus::Search
        ));
        assert_eq!(
            after_window_search.search,
            ClipboardSearchOptions::default()
        );
        assert!(after_window_search.keep_search_on_hide);
        assert!(after_window_search.keep_filter_on_hide);

        // 4. Storage & retention reset restores history policy and clear_on_quit while protecting records & bookmarks.
        db.preference_set("clipboard_clear_on_quit", "false")
            .unwrap();
        options.apply_storage_retention_reset();
        let after_storage = ClipboardOptions::load(&db).unwrap();
        assert!(!after_storage.clear_on_quit);
        assert_eq!(options.history_policy, HistoryPolicy::default());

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

    #[test]
    fn split_image_bytes_separates_referenced_and_orphan_images_without_double_counting() {
        let root = std::env::temp_dir().join(format!(
            "nami-split-img-bytes-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let bucket = root.join("origin").join("ab");
        std::fs::create_dir_all(&bucket).unwrap();
        std::fs::write(bucket.join("live.png"), vec![1u8; 1200]).unwrap();
        std::fs::write(bucket.join("orphan.png"), vec![2u8; 3400]).unwrap();

        let referenced = std::collections::HashSet::from(["origin/ab/live.png".to_string()]);
        let (referenced_bytes, orphan_bytes) = split_image_bytes(&root, &referenced).unwrap();
        assert_eq!(referenced_bytes, 1200);
        assert_eq!(orphan_bytes, 3400);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn replace_ignored_regex_in_list_updates_deduplicates_and_rejects_invalid_patterns() {
        let mut patterns = vec!["^secret-".to_string(), "token=\\w+".to_string()];

        let err = super::replace_ignored_regex_in_list(&mut patterns, "^secret-", "[invalid")
            .unwrap_err();
        assert_eq!(err, "clipboard_invalid_regex");
        assert_eq!(patterns, vec!["^secret-", "token=\\w+"]);

        let missing =
            super::replace_ignored_regex_in_list(&mut patterns, "^missing$", "^updated$").unwrap();
        assert!(missing.is_none());
        assert_eq!(patterns, vec!["^secret-", "token=\\w+"]);

        let compiled =
            super::replace_ignored_regex_in_list(&mut patterns, "^secret-", "^private-[0-9]+")
                .unwrap()
                .unwrap();
        assert_eq!(patterns, vec!["^private-[0-9]+", "token=\\w+"]);
        assert_eq!(compiled.len(), 2);
        assert!(compiled[0].is_match("private-42"));

        let deduped =
            super::replace_ignored_regex_in_list(&mut patterns, "^private-[0-9]+", "token=\\w+")
                .unwrap()
                .unwrap();
        assert_eq!(patterns, vec!["token=\\w+"]);
        assert_eq!(deduped.len(), 1);
    }

    #[test]
    fn invalidate_caches_for_deleted_records_clears_expected_scopes() {
        let root = std::env::temp_dir().join(format!(
            "nami-delete-cache-invalidation-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("sample.png");
        std::fs::write(
            &file,
            include_bytes!("../../tests/fixtures/clipboard-wide.png"),
        )
        .unwrap();
        let (rel, _) = nami::clipboard::store_image_with_status(
            &root,
            include_bytes!("../../tests/fixtures/clipboard-wide.png"),
            "png",
        )
        .unwrap();
        let full = root.join(&rel);
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(5);
        for p in [&full, &file] {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(past)
                .unwrap();
        }

        let cache = crate::clipboard_detail::VerifiedImageCache::default();
        let _ = cache.verify_and_cache_path(&root, &rel).unwrap();
        cache.insert_local_image(&file, None);

        // No deleted images or files: preserves cached verified entries and local probes.
        super::invalidate_caches_for_deleted_records(&cache, false, false);
        assert!(cache.lookup(&root, &rel).is_some());
        assert!(cache.lookup_local_image(&file).is_some());

        // Deleted files only: clears local probes while preserving stored image entries.
        super::invalidate_caches_for_deleted_records(&cache, false, true);
        assert!(cache.lookup(&root, &rel).is_some());
        assert!(cache.lookup_local_image(&file).is_none());

        // Deleted images: clears both stored image entries and local probes.
        cache.insert_local_image(&file, None);
        super::invalidate_caches_for_deleted_records(&cache, true, false);
        assert!(cache.lookup(&root, &rel).is_none());
        assert!(cache.lookup_local_image(&file).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clipboard_clear_categories_accepts_only_ordinary_and_all() {
        assert_eq!(super::clipboard_clear_categories("ordinary").unwrap(), 1);
        assert_eq!(super::clipboard_clear_categories("all").unwrap(), 7);
        for invalid in ["", "pinned", "bookmarks", "1", "7", "ALL"] {
            assert_eq!(
                super::clipboard_clear_categories(invalid).unwrap_err(),
                "invalid_argument"
            );
        }
    }

    #[test]
    fn clipboard_clear_scopes_preserve_bookmark_groups() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let group = db.bookmark_group_create("Work", "azure").unwrap();
        let _ordinary_1 = db.clipboard_insert_text_copy("ordinary-1".into()).unwrap();
        let _ordinary_2 = db.clipboard_insert_text_copy("ordinary-2".into()).unwrap();
        let bookmarked = db
            .clipboard_insert_text_copy("bookmarked-1".into())
            .unwrap();
        db.clipboard_set_bookmark(&bookmarked.id, Some(&group.id))
            .unwrap();
        let pinned = db.clipboard_insert_text_copy("pinned-1".into()).unwrap();
        db.clipboard_update(&pinned.id, "pin").unwrap();
        let both = db.clipboard_insert_text_copy("both-1".into()).unwrap();
        db.clipboard_set_bookmark(&both.id, Some(&group.id))
            .unwrap();
        db.clipboard_update(&both.id, "pin").unwrap();

        let preview = db.records_cleanup_preview(None).unwrap();
        assert_eq!(preview.count, 5);
        assert_eq!(preview.categories, Some([2, 2, 2]));

        // Keep bookmarked & pinned: removes only the 2 ordinary records.
        let ordinary_removed = db
            .clipboard_cleanup_with_media_blobs_and_links(
                None,
                super::clipboard_clear_categories("ordinary").unwrap(),
                Some(&preview.token),
                None,
            )
            .unwrap();
        assert_eq!(ordinary_removed.removed, 2);
        let after_ordinary = db.records_cleanup_preview(None).unwrap();
        assert_eq!(after_ordinary.count, 3);
        assert_eq!(after_ordinary.categories, Some([0, 2, 2]));
        assert_eq!(db.bookmark_groups().unwrap().len(), 1);

        // Clear all: removes remaining bookmarked & pinned records, keeping custom bookmark groups.
        let all_removed = db
            .clipboard_cleanup_with_media_blobs_and_links(
                None,
                super::clipboard_clear_categories("all").unwrap(),
                Some(&after_ordinary.token),
                None,
            )
            .unwrap();
        assert_eq!(all_removed.removed, 3);
        let after_all = db.records_cleanup_preview(None).unwrap();
        assert_eq!(after_all.count, 0);
        assert_eq!(after_all.categories, Some([0, 0, 0]));
        assert_eq!(db.bookmark_groups().unwrap().len(), 1);
    }
}
