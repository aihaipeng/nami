use crate::{
    clipboard_runtime::{changed_immediate, database, database_read, image_root},
    commands::{authorize, on_main},
    platform, AppState,
};
use nami::{
    clipboard::{CleanupPreview, ClipboardSearchOptions, HistoryPolicy},
    database::{
        validate_clipboard_clear_group, ClipboardStorageBreakdown, HistoryDatabase,
        StorageCleanupPreview, StorageCleanupTarget, StorageStatusBucket, MAX_DELETED_FILE_PATHS,
        MAX_DELETED_LINKS, MAX_DELETED_LINK_BYTES,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
use tauri::{AppHandle, Emitter, Manager, Webview};

const MAX_EXCLUDED_APPS: usize = 256;
const MAX_EXCLUSION_BATCH: usize = 512;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExcludedAppInput {
    pub bundle_id: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExcludedApp {
    pub bundle_id: String,
    pub name: String,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub icon_data_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExcludedAppCandidate {
    pub bundle_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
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
    ToggleDetail,
    None,
}

impl ClipboardLeftClickAction {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ClickPaste => "clickPaste",
            Self::DoubleClickPaste => "doubleClickPaste",
            Self::ClickCopy => "clickCopy",
            Self::DoubleClickCopy => "doubleClickCopy",
            Self::ToggleDetail => "toggleDetail",
            Self::None => "none",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "clickPaste" | "paste" => Some(Self::ClickPaste),
            "doubleClickPaste" => Some(Self::DoubleClickPaste),
            "clickCopy" | "copy" => Some(Self::ClickCopy),
            "doubleClickCopy" => Some(Self::DoubleClickCopy),
            "toggleDetail" => Some(Self::ToggleDetail),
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
    fn from_store(value: Option<&str>) -> u8 {
        value
            .and_then(|value| value.parse().ok())
            .filter(|lines| (1..=3).contains(lines))
            .unwrap_or(3)
    }
}

pub(crate) const MIN_HOVER_PREVIEW_DELAY_MS: u32 = 200;
pub(crate) const DEFAULT_HOVER_PREVIEW_DELAY_MS: u32 = 1000;
pub(crate) const MAX_HOVER_PREVIEW_DELAY_MS: u32 = 3000;
pub(crate) const HOVER_PREVIEW_DELAY_STEP_MS: u32 = 100;
pub(crate) const MIN_IMAGE_HEIGHT: u16 = 32;
pub(crate) const DEFAULT_IMAGE_HEIGHT: u16 = 50;
pub(crate) const MAX_IMAGE_HEIGHT: u16 = 200;
pub(crate) const ALLOWED_RETENTION_LIMITS: [u32; 6] = [0, 100, 500, 1000, 5000, 10000];
pub(crate) const ALLOWED_RETENTION_DAYS: [Option<u32>; 6] =
    [None, Some(1), Some(7), Some(30), Some(90), Some(365)];

fn is_valid_hover_preview_delay_ms(delay_ms: u32) -> bool {
    (MIN_HOVER_PREVIEW_DELAY_MS..=MAX_HOVER_PREVIEW_DELAY_MS).contains(&delay_ms)
        && delay_ms.is_multiple_of(HOVER_PREVIEW_DELAY_STEP_MS)
}

pub(crate) fn is_allowed_active_history_policy(policy: HistoryPolicy) -> bool {
    ALLOWED_RETENTION_LIMITS.contains(&policy.limit)
        && ALLOWED_RETENTION_DAYS.contains(&policy.max_age_days)
        && policy.max_storage_mb.is_none()
}

pub(crate) fn normalize_active_history_policy(policy: HistoryPolicy) -> HistoryPolicy {
    let defaults = HistoryPolicy::default();
    HistoryPolicy {
        limit: if ALLOWED_RETENTION_LIMITS.contains(&policy.limit) {
            policy.limit
        } else {
            defaults.limit
        },
        max_age_days: if ALLOWED_RETENTION_DAYS.contains(&policy.max_age_days) {
            policy.max_age_days
        } else {
            defaults.max_age_days
        },
        max_storage_mb: None,
    }
}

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

fn default_excluded_apps() -> Vec<ExcludedApp> {
    if cfg!(target_os = "macos") {
        [
            ("com.apple.Passwords", "Passwords"),
            ("com.apple.keychainaccess", "Keychain Access"),
        ]
        .into_iter()
        .map(|(bundle_id, name)| ExcludedApp {
            bundle_id: bundle_id.into(),
            name: name.into(),
            icon_data_url: None,
        })
        .collect()
    } else {
        Vec::new()
    }
}

impl Default for ClipboardOptions {
    fn default() -> Self {
        Self {
            excluded_apps: default_excluded_apps(),
            ignored_pasteboard_types: default_ignored_pasteboard_types(),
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
            keep_search_on_hide: true,
            keep_filter_on_hide: true,
            clear_on_quit: false,
            show_invisible_characters: false,
            max_text_size_mb: nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB,
            max_image_size_mb: nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB,
            auto_image_ocr: false,
            search: ClipboardSearchOptions::default(),
            records_open_focus: RecordsOpenFocus::default(),
            preview_lines: Default::default(),
            image_height: DEFAULT_IMAGE_HEIGHT,
            record_shortcuts: Default::default(),
        }
    }
}

impl ClipboardOptions {
    pub(crate) fn load_from_preferences(prefs: &std::collections::HashMap<String, String>) -> Self {
        let mut options = Self::default();
        let get = |key: &str| prefs.get(key).map(String::as_str);
        if let Some(apps) = get("clipboard_excluded_apps")
            .and_then(|value| serde_json::from_str::<Vec<ExcludedApp>>(value).ok())
            .filter(|apps| apps.len() <= MAX_EXCLUDED_APPS && apps.iter().all(valid_app))
        {
            options.excluded_apps = apps;
        }
        if let Some(types) = get("clipboard_ignored_pasteboard_types")
            .and_then(|value| serde_json::from_str::<Vec<String>>(value).ok())
            .filter(|types| {
                types.len() <= nami::clipboard::MAX_IGNORED_PASTEBOARD_TYPES
                    && types
                        .iter()
                        .all(|kind| nami::clipboard::valid_pasteboard_type(kind))
            })
        {
            options.ignored_pasteboard_types = types;
        }
        if let Some(patterns) = get("clipboard_ignored_regexps")
            .and_then(|value| serde_json::from_str::<Vec<String>>(value).ok())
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
        options.ignore_secrets = false;
        options.history_policy = normalize_active_history_policy(HistoryPolicy::from_store(
            get("clipboard_history_policy").map(str::to_owned),
        ));
        options.paste_as_plain_text = get("clipboard_paste_as_plain_text") == Some("true");
        options.left_click_action = get("clipboard_left_click_action")
            .and_then(ClipboardLeftClickAction::parse)
            .unwrap_or(ClipboardLeftClickAction::ClickPaste);
        options.middle_click_action = get("clipboard_middle_click_action")
            .and_then(ClipboardMiddleClickAction::parse)
            .unwrap_or(ClipboardMiddleClickAction::None);
        options.hover_preview_enabled = get("clipboard_hover_preview_enabled") != Some("false");
        options.hover_preview_delay_ms = get("clipboard_hover_preview_delay_ms")
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|delay| is_valid_hover_preview_delay_ms(*delay))
            .unwrap_or(DEFAULT_HOVER_PREVIEW_DELAY_MS);
        options.link_preview_enabled = get("clipboard_link_preview_enabled") != Some("false");
        options.smart_views = get("clipboard_smart_views")
            .and_then(|value| serde_json::from_str::<SmartViewsOptions>(value).ok())
            .unwrap_or_default();
        options.promote_on_paste = true;
        options.keep_search_on_hide = get("clipboard_keep_search_on_hide") != Some("false");
        options.keep_filter_on_hide = get("clipboard_keep_filter_on_hide") != Some("false");
        options.clear_on_quit = false;
        options.show_invisible_characters =
            get("clipboard_show_invisible_characters") == Some("true");
        options.max_text_size_mb = get("clipboard_max_text_size_mb")
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|mb| {
                (nami::clipboard::MIN_TEXT_CAPTURE_MB..=nami::clipboard::MAX_TEXT_CAPTURE_MB)
                    .contains(mb)
            })
            .unwrap_or(nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB);
        options.max_image_size_mb = get("clipboard_max_image_size_mb")
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|mb| {
                (nami::clipboard::MIN_IMAGE_CAPTURE_MB..=nami::clipboard::MAX_IMAGE_CAPTURE_MB)
                    .contains(mb)
            })
            .unwrap_or(nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB);
        options.auto_image_ocr = get("clipboard_auto_image_ocr") == Some("true");
        options.search = ClipboardSearchOptions::default();
        options.records_open_focus = get("records_open_focus")
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default();
        options.preview_lines = RecordPreviewLines {
            clipboard: RecordPreviewLines::from_store(get("clipboard_preview_lines")),
        };
        options.image_height = get("clipboard_image_height")
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|height| (MIN_IMAGE_HEIGHT..=MAX_IMAGE_HEIGHT).contains(height))
            .unwrap_or(DEFAULT_IMAGE_HEIGHT);
        options.record_shortcuts = nami::shortcuts::ClipboardRecordShortcuts::from_store(
            get("clipboard_record_shortcuts").map(str::to_owned),
        );
        options
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn load(db: &HistoryDatabase) -> Result<Self, String> {
        Ok(Self::load_from_preferences(&db.all_preferences()?))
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

fn default_ignored_pasteboard_types() -> Vec<String> {
    if cfg!(target_os = "macos") {
        nami::clipboard::DEFAULT_IGNORED_PASTEBOARD_TYPES
            .into_iter()
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    }
}

fn valid_bundle_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 255 || id != id.trim() || id.contains("..") {
        return false;
    }
    // Cross-platform: Windows excluded apps can be either `.exe` filenames (which may contain
    // spaces or non-ASCII characters) or packaged MSIX/UWP AUMIDs (`PackageFamilyName!AppId`),
    // while macOS bundle identifiers strictly follow reverse-DNS ASCII tokens.
    #[cfg(target_os = "windows")]
    {
        id.chars().all(|ch| {
            !ch.is_control() && !matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        id.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
    }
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

async fn change_exclusions_with_pin(
    app: &AppHandle,
    pin_update: Option<(Vec<String>, bool, bool)>,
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
    if let Some((pin_ids, pinned, refresh_from_catalog)) = pin_update {
        let _ = tauri::async_runtime::spawn_blocking(move || {
            platform::set_excluded_apps_pinned(&pin_ids, pinned, refresh_from_catalog);
        })
        .await;
    }
    Ok(apps)
}

fn require_ignored_pasteboard_types_capability(
    caps: &platform::Capabilities,
) -> Result<(), String> {
    if !caps.clipboard_write || !caps.ignored_pasteboard_types {
        return Err("platform_unavailable".into());
    }
    Ok(())
}

fn require_excluded_app_candidates_capability(caps: &platform::Capabilities) -> Result<(), String> {
    if !caps.clipboard_write || !caps.excluded_app_candidates {
        return Err("platform_unavailable".into());
    }
    Ok(())
}

fn normalize_excluded_app_input(
    bundle_id: &str,
    name: &str,
    windows_case_fold: bool,
) -> Result<ExcludedApp, String> {
    let trimmed_bundle = bundle_id.trim();
    let normalized_bundle = if windows_case_fold {
        trimmed_bundle.to_ascii_lowercase()
    } else {
        trimmed_bundle.to_owned()
    };
    let selected = ExcludedApp {
        bundle_id: normalized_bundle,
        name: name.trim().to_owned(),
        icon_data_url: None,
    };
    if !valid_app(&selected) {
        return Err("clipboard_invalid_app".into());
    }
    Ok(selected)
}

fn add_excluded_apps_to_list(
    apps: &mut Vec<ExcludedApp>,
    candidates: Vec<ExcludedApp>,
) -> Result<(), String> {
    let mut staged: Vec<ExcludedApp> = Vec::with_capacity(candidates.len());
    for selected in candidates {
        let duplicate = apps
            .iter()
            .chain(staged.iter())
            .any(|app| app.bundle_id.eq_ignore_ascii_case(&selected.bundle_id));
        if !duplicate {
            staged.push(selected);
        }
    }
    if apps.len().saturating_add(staged.len()) > MAX_EXCLUDED_APPS {
        return Err("clipboard_exclusions_full".into());
    }
    apps.extend(staged);
    Ok(())
}

fn add_excluded_app_to_list(
    apps: &mut Vec<ExcludedApp>,
    selected: ExcludedApp,
) -> Result<(), String> {
    add_excluded_apps_to_list(apps, vec![selected])
}

fn resolve_remove_batch(
    single: Option<String>,
    batch: Option<Vec<String>>,
    max_batch: usize,
    ascii_case_insensitive: bool,
) -> Result<Vec<String>, String> {
    let items = match (single, batch) {
        (Some(one), Some(mut many)) => {
            many.push(one);
            many
        }
        (Some(one), None) => vec![one],
        (None, Some(many)) => many,
        (None, None) => return Err("invalid_argument".into()),
    };
    if items.is_empty() || items.len() > max_batch {
        return Err("invalid_argument".into());
    }
    let mut seen = std::collections::HashSet::with_capacity(items.len());
    let mut deduped = Vec::with_capacity(items.len());
    for item in items {
        let key = if ascii_case_insensitive {
            item.to_ascii_lowercase()
        } else {
            item.clone()
        };
        if seen.insert(key) {
            deduped.push(item);
        }
    }
    Ok(deduped)
}

fn remove_excluded_apps_from_list(
    apps: &mut Vec<ExcludedApp>,
    bundle_ids: &[String],
) -> Result<(), String> {
    if bundle_ids.is_empty() || bundle_ids.len() > MAX_EXCLUDED_APPS {
        return Err("invalid_argument".into());
    }
    let mut targets = std::collections::HashSet::with_capacity(bundle_ids.len());
    for bundle_id in bundle_ids {
        if !valid_bundle_id(bundle_id) {
            return Err("invalid_argument".into());
        }
        targets.insert(bundle_id.to_ascii_lowercase());
    }
    apps.retain(|app| !targets.contains(&app.bundle_id.to_ascii_lowercase()));
    Ok(())
}

fn remove_ignored_types_from_list(types: &mut Vec<String>, targets: &[String]) {
    let remove_set: std::collections::HashSet<&str> = targets.iter().map(String::as_str).collect();
    types.retain(|existing| !remove_set.contains(existing.as_str()));
}

fn remove_ignored_regexes_from_list(
    regexps: &mut Vec<String>,
    targets: &[String],
) -> Vec<regex::Regex> {
    let remove_set: std::collections::HashSet<&str> = targets.iter().map(String::as_str).collect();
    regexps.retain(|existing| !remove_set.contains(existing.as_str()));
    regexps
        .iter()
        .filter_map(|entry| nami::clipboard::compile_ignored_regex(entry).ok())
        .collect()
}

#[cfg(test)]
fn remove_excluded_app_from_list(
    apps: &mut Vec<ExcludedApp>,
    bundle_id: &str,
) -> Result<(), String> {
    remove_excluded_apps_from_list(apps, &[bundle_id.to_owned()])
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
    let pinned_ids = vec![selected.bundle_id.clone()];
    let apps = change_exclusions_with_pin(&app, Some((pinned_ids, true, false)), |apps| {
        add_excluded_app_to_list(apps, selected)
    })
    .await?;
    Ok(Some(with_app_presentation(apps).await))
}

#[tauri::command]
pub async fn clipboard_excluded_app_candidates(
    window: Webview,
) -> Result<Vec<ExcludedAppCandidate>, String> {
    authorize(&window, &["settings"])?;
    require_excluded_app_candidates_capability(&platform::capabilities())?;
    tauri::async_runtime::spawn_blocking(platform::list_excluded_app_candidates)
        .await
        .map_err(|_| "clipboard_manage_apps".to_owned())
}

#[tauri::command]
pub async fn clipboard_excluded_app_icons(
    window: Webview,
    bundle_ids: Vec<String>,
) -> Result<std::collections::HashMap<String, String>, String> {
    authorize(&window, &["settings"])?;
    require_excluded_app_candidates_capability(&platform::capabilities())?;
    let valid_ids: Vec<String> = bundle_ids
        .into_iter()
        .filter(|id| valid_bundle_id(id.trim()))
        .take(48)
        .collect();
    if valid_ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    tauri::async_runtime::spawn_blocking(move || {
        platform::load_excluded_app_candidate_icons(&valid_ids)
    })
    .await
    .map_err(|_| "clipboard_manage_apps".to_owned())
}

#[tauri::command]
pub async fn clipboard_excluded_app_add(
    window: Webview,
    app: AppHandle,
    apps: Vec<ExcludedAppInput>,
) -> Result<Vec<ExcludedApp>, String> {
    authorize(&window, &["settings"])?;
    require_excluded_app_candidates_capability(&platform::capabilities())?;
    if apps.is_empty() || apps.len() > MAX_EXCLUSION_BATCH {
        return Err("invalid_argument".into());
    }
    let normalized = apps
        .into_iter()
        .map(|entry| {
            normalize_excluded_app_input(&entry.bundle_id, &entry.name, cfg!(target_os = "windows"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let pinned_ids: Vec<String> = normalized
        .iter()
        .map(|item| item.bundle_id.clone())
        .collect();
    let next = change_exclusions_with_pin(&app, Some((pinned_ids, true, true)), |existing| {
        add_excluded_apps_to_list(existing, normalized)
    })
    .await?;
    Ok(with_app_presentation(next).await)
}

#[tauri::command]
pub async fn clipboard_excluded_app_remove(
    window: Webview,
    app: AppHandle,
    bundle_id: Option<String>,
    bundle_ids: Option<Vec<String>>,
) -> Result<Vec<ExcludedApp>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let targets = resolve_remove_batch(bundle_id, bundle_ids, MAX_EXCLUDED_APPS, true)?;
    let apps = change_exclusions_with_pin(&app, Some((targets.clone(), false, false)), |apps| {
        remove_excluded_apps_from_list(apps, &targets)
    })
    .await?;
    Ok(with_app_presentation(apps).await)
}

#[tauri::command]
pub async fn clipboard_excluded_apps_reset(
    window: Webview,
    app: AppHandle,
) -> Result<Vec<ExcludedApp>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let defaults = default_excluded_apps();
    {
        let state = app.state::<AppState>();
        let _write = state.clipboard_writes.lock().await;
        let unpin_ids: Vec<String> = nami::lock_or_recover(&state.clipboard_options)
            .excluded_apps
            .iter()
            .map(|entry| entry.bundle_id.clone())
            .filter(|id| !defaults.iter().any(|default| default.bundle_id == *id))
            .collect();
        let value = serde_json::to_string(&defaults).map_err(|_| "storage_record")?;
        database(&app, move |db| {
            db.preference_set("clipboard_excluded_apps", &value)
        })
        .await?;
        nami::lock_or_recover(&state.clipboard_options).excluded_apps = defaults.clone();
        if !unpin_ids.is_empty() {
            let _ = tauri::async_runtime::spawn_blocking(move || {
                platform::set_excluded_apps_pinned(&unpin_ids, false, false);
            })
            .await;
        }
    }
    Ok(with_app_presentation(defaults).await)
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
    require_ignored_pasteboard_types_capability(&platform::capabilities())?;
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
    pasteboard_type: Option<String>,
    pasteboard_types: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    authorize(&window, &["settings"])?;
    require_ignored_pasteboard_types_capability(&platform::capabilities())?;
    let targets = resolve_remove_batch(
        pasteboard_type,
        pasteboard_types,
        nami::clipboard::MAX_IGNORED_PASTEBOARD_TYPES,
        false,
    )?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut types = nami::lock_or_recover(&state.clipboard_options)
        .ignored_pasteboard_types
        .clone();
    remove_ignored_types_from_list(&mut types, &targets);
    let value = serde_json::to_string(&types).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_ignored_pasteboard_types", &value)
    })
    .await?;
    nami::lock_or_recover(&state.clipboard_options).ignored_pasteboard_types = types.clone();
    Ok(types)
}

fn reset_ignored_pasteboard_types_list() -> Vec<String> {
    default_ignored_pasteboard_types()
}

#[tauri::command]
pub async fn clipboard_ignored_types_reset(
    window: Webview,
    app: AppHandle,
) -> Result<Vec<String>, String> {
    authorize(&window, &["settings"])?;
    require_ignored_pasteboard_types_capability(&platform::capabilities())?;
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
    pattern: Option<String>,
    patterns: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    authorize(&window, &["settings"])?;
    if !platform::capabilities().clipboard_write {
        return Err("platform_unavailable".into());
    }
    let targets = resolve_remove_batch(
        pattern,
        patterns,
        nami::clipboard::MAX_IGNORED_REGEXPS,
        false,
    )?;
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let mut regexps = nami::lock_or_recover(&state.clipboard_options)
        .ignored_regexps
        .clone();
    let compiled = remove_ignored_regexes_from_list(&mut regexps, &targets);
    let value = serde_json::to_string(&regexps).map_err(|_| "storage_record")?;
    database(&app, move |db| {
        db.preference_set("clipboard_ignored_regexps", &value)
    })
    .await?;
    {
        let mut options = nami::lock_or_recover(&state.clipboard_options);
        options.ignored_regexps = regexps.clone();
        options.compiled_regexps = compiled;
    }
    Ok(regexps)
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
    KeepSearchOnHide(bool),
    KeepFilterOnHide(bool),
    ShowInvisibleCharacters(bool),
}

#[allow(clippy::too_many_arguments)]
fn resolve_behavior_update(
    paste_as_plain_text: Option<bool>,
    hover_preview_enabled: Option<bool>,
    hover_preview_delay_ms: Option<u32>,
    left_click_action: Option<ClipboardLeftClickAction>,
    middle_click_action: Option<ClipboardMiddleClickAction>,
    keep_search_on_hide: Option<bool>,
    keep_filter_on_hide: Option<bool>,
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
        if !is_valid_hover_preview_delay_ms(delay_ms) {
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

fn behavior_update_disables_hover_preview(update: &BehaviorUpdate) -> bool {
    matches!(
        update,
        BehaviorUpdate::LeftClickAction(ClipboardLeftClickAction::ToggleDetail)
            | BehaviorUpdate::MiddleClickAction(ClipboardMiddleClickAction::ToggleDetail)
    )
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
    keep_search_on_hide: Option<bool>,
    keep_filter_on_hide: Option<bool>,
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
        keep_search_on_hide,
        keep_filter_on_hide,
        show_invisible_characters,
    )?;
    let disable_hover_preview = behavior_update_disables_hover_preview(&update);
    let state = app.state::<AppState>();
    let _write = state.shortcut_writes.lock().await;
    if disable_hover_preview {
        database(&app, move |db| {
            db.preferences_set_batch(&[
                (key, value),
                ("clipboard_hover_preview_enabled", "false".into()),
            ])
        })
        .await?;
    } else {
        database(&app, move |db| db.preference_set(key, &value)).await?;
    }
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
            BehaviorUpdate::KeepSearchOnHide(keep_search) => {
                options.keep_search_on_hide = keep_search
            }
            BehaviorUpdate::KeepFilterOnHide(keep_filter) => {
                options.keep_filter_on_hide = keep_filter
            }
            BehaviorUpdate::ShowInvisibleCharacters(show_invis) => {
                options.show_invisible_characters = show_invis
            }
        }
        if disable_hover_preview {
            options.hover_preview_enabled = false;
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
        crate::link_preview::clear_all_caches_async(&app, true).await;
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
        crate::link_preview::clear_all_caches_async(&app, true).await;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StorageUsageStamp {
    db: nami::database::StorageChangeStamp,
    clipboard_revision: u64,
    disk_epoch: u64,
}

pub(crate) fn mark_storage_disk_changed() {
    nami::clipboard::mark_storage_disk_changed();
}

fn current_storage_disk_epoch() -> u64 {
    nami::clipboard::storage_disk_epoch()
}

#[derive(Default)]
pub(crate) struct StorageUsageCache {
    inner: std::sync::Mutex<Option<(StorageUsageStamp, StorageUsageSnapshot)>>,
}

impl StorageUsageCache {
    pub(crate) fn get(&self, stamp: &StorageUsageStamp) -> Option<StorageUsageSnapshot> {
        let guard = nami::lock_or_recover(&self.inner);
        guard
            .as_ref()
            .filter(|(cached_stamp, _)| cached_stamp == stamp)
            .map(|(_, usage)| *usage)
    }

    pub(crate) fn store(&self, stamp: StorageUsageStamp, usage: StorageUsageSnapshot) {
        *nami::lock_or_recover(&self.inner) = Some((stamp, usage));
    }

    pub(crate) fn clear(&self) {
        nami::lock_or_recover(&self.inner).take();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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
        let policy = normalize_active_history_policy(policy);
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
    crate::media::app_cache_bytes(app)
        .saturating_add(orphan_images)
        .saturating_add(orphan_blobs)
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
    referenced_images: std::collections::HashMap<String, StorageStatusBucket>,
) -> Result<StorageUsageSnapshot, String> {
    let root = image_root(app)?;
    let (referenced_media, status_media) = tauri::async_runtime::spawn_blocking(move || {
        let (referenced_media, status_media, _orphan_images) =
            split_image_bytes_by_status(&root, &referenced_images)?;
        Ok::<_, String>((referenced_media, status_media))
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
        bytes: breakdown.total_bytes(),
        breakdown,
        cache_bytes: 0,
    })
}

enum StorageUsageRead {
    Hit(StorageUsageSnapshot),
    Miss {
        stamp: StorageUsageStamp,
        breakdown: ClipboardStorageBreakdown,
        referenced_images: std::collections::HashMap<String, StorageStatusBucket>,
    },
}

fn read_storage_usage_or_hit(
    db: &HistoryDatabase,
    cache: &StorageUsageCache,
    clipboard_revision: u64,
    disk_epoch: u64,
) -> Result<StorageUsageRead, String> {
    let db_stamp = db.storage_change_stamp()?;
    let stamp = StorageUsageStamp {
        db: db_stamp,
        clipboard_revision,
        disk_epoch,
    };
    if let Some(cached) = cache.get(&stamp) {
        return Ok(StorageUsageRead::Hit(cached));
    }
    Ok(StorageUsageRead::Miss {
        stamp,
        breakdown: db.clipboard_storage_breakdown()?,
        referenced_images: db.referenced_image_status_buckets()?,
    })
}

fn commit_storage_usage_cache(
    cache: &StorageUsageCache,
    stamp: StorageUsageStamp,
    usage: StorageUsageSnapshot,
    current_disk_epoch: u64,
) -> bool {
    if current_disk_epoch == stamp.disk_epoch {
        cache.store(stamp, usage);
        true
    } else {
        false
    }
}

async fn resolve_storage_usage_read(
    app: &AppHandle,
    read: StorageUsageRead,
) -> Result<StorageUsageSnapshot, String> {
    match read {
        StorageUsageRead::Hit(cached) => Ok(cached),
        StorageUsageRead::Miss {
            stamp,
            breakdown,
            referenced_images,
        } => {
            let usage = build_storage_usage(app, breakdown, referenced_images).await?;
            let _ = commit_storage_usage_cache(
                &app.state::<AppState>().storage_usage_cache,
                stamp,
                usage,
                current_storage_disk_epoch(),
            );
            Ok(usage)
        }
    }
}

pub(crate) async fn storage_usage_snapshot(
    app: &AppHandle,
) -> Result<StorageUsageSnapshot, String> {
    let state = app.state::<AppState>();
    let clipboard_revision = state.clipboard_revision.load(Ordering::SeqCst);
    let disk_epoch = current_storage_disk_epoch();
    let app_for_cache = app.clone();
    let read = database_read(app, move |db| {
        db.with_read_snapshot(|db| {
            read_storage_usage_or_hit(
                db,
                &app_for_cache.state::<AppState>().storage_usage_cache,
                clipboard_revision,
                disk_epoch,
            )
        })
    })
    .await?;
    resolve_storage_usage_read(app, read).await
}

async fn publish_storage_usage(app: &AppHandle, usage: StorageUsageSnapshot) {
    let _ = app.emit("records_storage_changed", usage);
}

#[tauri::command]
pub async fn records_storage_info(window: Webview, app: AppHandle) -> Result<StorageInfo, String> {
    authorize(&window, &["settings"])?;
    let state = app.state::<AppState>();
    let clipboard_revision = state.clipboard_revision.load(Ordering::SeqCst);
    let disk_epoch = current_storage_disk_epoch();
    let app_for_cache = app.clone();
    let (read, policy) = database_read(&app, move |db| {
        db.with_read_snapshot(|db| {
            let policy = db.clipboard_history_policy()?;
            let read = read_storage_usage_or_hit(
                db,
                &app_for_cache.state::<AppState>().storage_usage_cache,
                clipboard_revision,
                disk_epoch,
            )?;
            Ok((read, policy))
        })
    })
    .await?;
    let usage = resolve_storage_usage_read(&app, read).await?;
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

#[tauri::command]
pub async fn clipboard_clear_apply(
    window: Webview,
    app: AppHandle,
    kind: Option<String>,
    bookmark_id: Option<String>,
) -> Result<CleanupResult, String> {
    authorize(&window, crate::CLIPBOARD_WEBVIEWS)?;
    validate_clipboard_clear_group(kind.as_deref(), bookmark_id.as_deref())?;
    let _task_guard = crate::StorageTaskGuard::new(&app);
    let state = app.state::<AppState>();
    let _write = state.clipboard_writes.lock().await;
    let root = image_root(&app)?;
    let outcome = database(&app, move |db| {
        db.clipboard_clear_group(kind.as_deref(), bookmark_id.as_deref())
    })
    .await?;
    finish_deleted_records_locked(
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
        None,
    )
    .await
}

#[tauri::command]
pub async fn records_cleanup_preview(
    window: Webview,
    app: AppHandle,
    policy: Option<HistoryPolicy>,
) -> Result<CleanupPreview, String> {
    authorize(&window, &["settings"])?;
    if policy.is_some_and(|candidate| !is_allowed_active_history_policy(candidate)) {
        return Err("invalid_argument".into());
    }
    let _task_guard = crate::StorageTaskGuard::new(&app);
    let root = image_root(&app).ok();
    let (mut preview, refs) = database_read(&app, move |db| {
        db.with_read_snapshot(|db| {
            let preview = db.records_cleanup_preview_with_media(policy, root.as_deref())?;
            let refs = if policy.is_none() {
                Some(collect_storage_refs(db)?)
            } else {
                None
            };
            Ok((preview, refs))
        })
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
    if policy.is_some_and(|candidate| !is_allowed_active_history_policy(candidate)) {
        return Err("invalid_argument".into());
    }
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
    include_protected: Option<bool>,
    bookmark_ids: Option<Vec<Option<String>>>,
    token: String,
) -> Result<CleanupResult, String> {
    authorize(&window, &["settings"])?;
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid_argument".into());
    }
    let delete_groups = delete_groups.unwrap_or(false);
    let include_protected = include_protected.unwrap_or(false);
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
            include_protected,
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
        let record_reclaimed = before.saturating_sub(after_bytes);
        return if clear_cache {
            record_reclaimed.saturating_add(cleared_cache_bytes)
        } else {
            record_reclaimed.max(cleared_cache_bytes)
        };
    }
    cleared_cache_bytes
}

const AUTO_CACHE_DRAG_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(10 * 60);
const MAX_AUTO_CACHE_FOLLOWUP_STREAK: usize = 8;

/// Purges deleted link metadata caches, or clears all link-preview caches (including favicons)
/// when no link records remain in the database. Caller MUST hold `state.clipboard_writes`.
pub(crate) async fn purge_or_clear_link_caches_locked(
    app: &AppHandle,
    removed_links: Vec<String>,
    overflowed: bool,
) {
    if !overflowed && removed_links.is_empty() {
        return;
    }
    let has_links = database_read(app, |db| db.has_any_link_records())
        .await
        .unwrap_or(true);
    if !has_links {
        let _ = crate::link_preview::clear_all_caches_async(app, false).await;
    } else {
        crate::link_preview::purge_deleted_link_caches(app, removed_links, overflowed).await;
    }
}

/// Lossless background cache maintenance (caller holds `clipboard_writes`).
/// Always expires TTL-bounded in-memory caches and trims idle HTTP/DB pools even when a floating
/// panel stays pinned open, preserves hot thumbnails of live records, and re-arms bounded follow-up
/// sweeps whenever deferred work (young orphans, young drag exports, failed image unlinks, or
/// remaining SQLite freelist) exists.
pub(crate) async fn run_auto_cache_cleanup_locked(app: &AppHandle) {
    let state = app.state::<AppState>();
    // Always expire TTL-bounded L2 in-memory caches and trim idle HTTP/DB pools on every tick
    // even if clipboard records did not change (e.g. when a floating panel stays pinned open).
    nami::translation::clear_idle_clients();
    crate::link_preview::clear_http_clients();
    let pruned_mem = state.prune_expired_runtime_caches();
    platform::trim_icon_caches_idle();
    state.shrink_database_memory();
    if pruned_mem > 0 {
        platform::release_allocator_memory();
    }

    let current_rev = state.clipboard_revision.load(Ordering::SeqCst);
    let dirty = state.cache_cleanup_dirty.swap(false, Ordering::SeqCst);
    let link_preview_dirty = crate::link_preview::take_cache_dirty();
    let last_rev = state.cache_cleanup_revision.load(Ordering::SeqCst);
    if current_rev != last_rev {
        state
            .cache_cleanup_followup_streak
            .store(0, Ordering::SeqCst);
    }
    if !dirty && last_rev == current_rev {
        if link_preview_dirty {
            let app_for_lp = app.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                crate::link_preview::prune_caches(&app_for_lp)
            })
            .await;
        }
        return;
    }

    let Ok(root) = image_root(app) else {
        state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
        return;
    };

    let mut needs_followup = false;
    let mut made_progress = false;

    // 1. Retry any pending image deletions first.
    match retry_image_deletions_detailed_locked(app, root.clone()).await {
        Ok(retry) => {
            if retry.unlinked > 0 {
                made_progress = true;
            }
            if retry.failed {
                needs_followup = true;
            }
        }
        Err(_) => needs_followup = true,
    }

    // 2. Remove orphan stored images & external blobs older than 60s.
    let Ok((referenced, referenced_blobs, blob_root, has_links)) = database_read(app, |db| {
        db.with_read_snapshot(|db| {
            Ok((
                db.referenced_clipboard_images()?,
                db.referenced_clipboard_blobs()?,
                db.blob_root().map(Path::to_path_buf),
                db.has_any_link_records()?,
            ))
        })
    })
    .await
    else {
        state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
        return;
    };
    let referenced_for_orphans = referenced.clone();
    let root_for_orphans = root.clone();
    let (orphan_removed, has_young_orphans) = tauri::async_runtime::spawn_blocking(move || {
        let (img_files, _img_bytes, _paths, img_young) =
            nami::database::unlink_orphan_clipboard_images_with_status(
                &root_for_orphans,
                &referenced_for_orphans,
                std::time::Duration::from_secs(60),
            );
        let (blob_files, blob_young) = blob_root.map_or((0, false), |blob_dir| {
            let (removed, _, young) = nami::database::unlink_orphan_clipboard_blobs_with_status(
                &blob_dir,
                &referenced_blobs,
                std::time::Duration::from_secs(60),
            );
            (removed, young)
        });
        (img_files + blob_files, img_young || blob_young)
    })
    .await
    .unwrap_or((0, true));
    if orphan_removed > 0 {
        made_progress = true;
    }
    if has_young_orphans {
        needs_followup = true;
    }

    // 3. Single-pass prune of unreferenced/stale thumbnails (including newly orphaned images),
    //    thumb cap enforcement, expired drag exports, and link-preview caches (skipping prune_caches
    //    when no link records remain so clear_all_caches_async wipes the directory in one pass).
    let app_for_cache = app.clone();
    let stale_outcome = tauri::async_runtime::spawn_blocking(move || {
        crate::media::prune_stale_caches(
            &app_for_cache,
            &referenced,
            AUTO_CACHE_DRAG_MAX_AGE,
            has_links,
        )
    })
    .await
    .unwrap_or_default();
    if stale_outcome.removed > 0 {
        made_progress = true;
    }
    if stale_outcome.has_remaining_drag_exports {
        needs_followup = true;
    }
    if !has_links && crate::link_preview::clear_all_caches_async(app, false).await > 0 {
        made_progress = true;
    }

    // 4. Incrementally compact SQLite freelist first, then reclaim unreferenced source_apps rows
    //    and truncate WAL so newly compacted pages are checkpointed out of the WAL file.
    let (removed_sources, compacted, has_more_freelist) = database(app, |db| {
        let compacted = db.compact_if_needed(nami::database::SqliteCompactPolicy::BACKGROUND)?;
        let (sources, _) = db.reclaim_unreferenced_source_apps()?;
        let remaining_freelist = db.sqlite_freelist_bytes()?;
        Ok((
            sources,
            compacted,
            compacted > 0
                && remaining_freelist
                    >= nami::database::SqliteCompactPolicy::BACKGROUND.min_reclaimable_bytes,
        ))
    })
    .await
    .unwrap_or((0, 0, true));
    if removed_sources > 0 {
        crate::media::clear_source_icon_cache();
        made_progress = true;
    }
    if compacted > 0 {
        made_progress = true;
    }
    if has_more_freelist {
        needs_followup = true;
    }

    state
        .cache_cleanup_revision
        .store(current_rev, Ordering::SeqCst);
    if !needs_followup {
        state
            .cache_cleanup_followup_streak
            .store(0, Ordering::SeqCst);
    } else if made_progress {
        state
            .cache_cleanup_followup_streak
            .store(0, Ordering::SeqCst);
        state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
    } else {
        let streak = state
            .cache_cleanup_followup_streak
            .fetch_add(1, Ordering::SeqCst)
            + 1;
        if streak < MAX_AUTO_CACHE_FOLLOWUP_STREAK {
            state.cache_cleanup_dirty.store(true, Ordering::SeqCst);
        }
    }
}

pub(crate) fn run_quit_history_cleanup(
    database: &std::sync::Mutex<Option<HistoryDatabase>>,
    image_root: &Path,
    thumb_cache_dir: Option<&Path>,
) -> Result<usize, String> {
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
    if !unreferenced_blobs.is_empty() {
        if let Some(blob_dir) = blob_root {
            for rel in unreferenced_blobs {
                let _ = nami::clipboard::remove_blob(&blob_dir, &rel);
            }
        }
    }
    if !pending.is_empty() {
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
pub(crate) async fn unlink_blobs_locked(app: &AppHandle, blobs: Vec<String>) {
    if blobs.is_empty() {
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
/// Clears all rebuildable caches, orphan images/blobs,
/// unreferenced source_apps, and compacts SQLite freelist when needed.
pub(crate) async fn clear_caches_and_orphans_locked(app: &AppHandle) -> u64 {
    app.state::<AppState>().storage_usage_cache.clear();
    let mut reclaimed = crate::media::clear_all_app_caches(app).await;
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
                (img_bytes.saturating_add(blob_bytes), paths)
            })
            .await
            .unwrap_or((0, Vec::new()));
            reclaimed = reclaimed.saturating_add(orphan_bytes);
            if !orphan_paths.is_empty() {
                crate::media::remove_thumbs_for_image_paths_async(app, orphan_paths).await;
            }
        }
    }
    if let Ok((removed_sources, compacted_bytes)) = database(app, |db| {
        let (sources, _) = db.reclaim_unreferenced_source_apps()?;
        let compacted = db.compact_if_needed(nami::database::SqliteCompactPolicy::FORCE)?;
        Ok((sources, compacted))
    })
    .await
    {
        if removed_sources > 0 {
            crate::media::clear_source_icon_cache();
        }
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
    // Immediately unlink newly unreferenced external text/HTML/RTF blobs.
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
            purge_or_clear_link_caches_locked(app, removed_links, removed_links_overflowed).await;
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
}

// Keep clipboard_writes held across the reference check and unlink, but not the database mutex.
pub(crate) async fn retry_image_deletions_detailed_locked(
    app: &AppHandle,
    root: PathBuf,
) -> Result<ImageDeletionRetry, String> {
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

const DEFERRED_DELETE_CLEANUP_QUIET_MS: u64 = 250;
const DEFERRED_DELETE_CLEANUP_MAX_DELAY_MS: u64 = 1500;
const MAX_DEFERRED_DELETE_BLOBS: usize = 1024;

#[derive(Default)]
pub(crate) struct DeferredDeleteCleanupWork {
    pub(crate) blobs: Vec<String>,
    pub(crate) file_paths: Vec<PathBuf>,
    pub(crate) clear_all_file_thumbs: bool,
    pub(crate) removed_links: Vec<String>,
    pub(crate) links_overflowed: bool,
    pub(crate) retry_image_deletions: bool,
    pub(crate) sync_tray: bool,
}

#[derive(Default)]
struct DeferredDeleteCleanupBatch {
    blobs: std::collections::HashSet<String>,
    blobs_overflowed: bool,
    file_paths: std::collections::HashSet<PathBuf>,
    clear_all_file_thumbs: bool,
    removed_links: Vec<String>,
    removed_link_bytes: usize,
    links_overflowed: bool,
    retry_image_deletions: bool,
    sync_tray: bool,
}

impl DeferredDeleteCleanupBatch {
    fn is_empty(&self) -> bool {
        self.blobs.is_empty()
            && !self.blobs_overflowed
            && self.file_paths.is_empty()
            && !self.clear_all_file_thumbs
            && self.removed_links.is_empty()
            && !self.links_overflowed
            && !self.retry_image_deletions
            && !self.sync_tray
    }

    fn merge(&mut self, work: DeferredDeleteCleanupWork) {
        for blob in work.blobs {
            if self.blobs.len() >= MAX_DEFERRED_DELETE_BLOBS {
                self.blobs_overflowed = true;
                break;
            }
            self.blobs.insert(blob);
        }
        if work.clear_all_file_thumbs {
            self.clear_all_file_thumbs = true;
            self.file_paths.clear();
        } else if !self.clear_all_file_thumbs {
            for path in work.file_paths {
                self.file_paths.insert(path);
                if self.file_paths.len() > MAX_DELETED_FILE_PATHS {
                    self.file_paths.clear();
                    self.clear_all_file_thumbs = true;
                    break;
                }
            }
        }
        if work.links_overflowed {
            self.links_overflowed = true;
            self.removed_links.clear();
            self.removed_link_bytes = 0;
        } else if !self.links_overflowed {
            for link in work.removed_links {
                let next_bytes = self.removed_link_bytes.saturating_add(link.len());
                if self.removed_links.len() >= MAX_DELETED_LINKS
                    || next_bytes > MAX_DELETED_LINK_BYTES
                {
                    self.links_overflowed = true;
                    self.removed_links.clear();
                    self.removed_link_bytes = 0;
                    break;
                }
                self.removed_link_bytes = next_bytes;
                self.removed_links.push(link);
            }
        }
        self.retry_image_deletions |= work.retry_image_deletions;
        self.sync_tray |= work.sync_tray;
    }

    fn at_blob_capacity(&self) -> bool {
        self.blobs_overflowed || self.blobs.len() >= MAX_DEFERRED_DELETE_BLOBS
    }
}

#[derive(Default)]
struct DeferredDeleteCleanupQueue {
    batch: DeferredDeleteCleanupBatch,
    worker_running: bool,
    first_enqueued_at: Option<std::time::Instant>,
    last_enqueued_at: Option<std::time::Instant>,
}

impl DeferredDeleteCleanupQueue {
    fn next_wait(
        &self,
        now: std::time::Instant,
        quiet: std::time::Duration,
        max_delay: std::time::Duration,
    ) -> Option<std::time::Duration> {
        if self.batch.is_empty() {
            return None;
        }
        if self.batch.at_blob_capacity() {
            return Some(std::time::Duration::ZERO);
        }
        let first = self.first_enqueued_at.unwrap_or(now);
        let last = self.last_enqueued_at.unwrap_or(now);
        let deadline = (last + quiet).min(first + max_delay);
        Some(deadline.saturating_duration_since(now))
    }

    fn take_batch(&mut self) -> DeferredDeleteCleanupBatch {
        self.first_enqueued_at = None;
        self.last_enqueued_at = None;
        std::mem::take(&mut self.batch)
    }
}

struct DeferredDeleteWorkerGuard {
    queue: std::sync::Arc<std::sync::Mutex<DeferredDeleteCleanupQueue>>,
    armed: bool,
}

impl DeferredDeleteWorkerGuard {
    fn new(queue: std::sync::Arc<std::sync::Mutex<DeferredDeleteCleanupQueue>>) -> Self {
        Self { queue, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DeferredDeleteWorkerGuard {
    fn drop(&mut self) {
        if self.armed {
            let mut queue = nami::lock_or_recover(&self.queue);
            queue.worker_running = false;
        }
    }
}

/// Bounded single-worker debounced coalescer for heavy post-delete disk/cache/tray cleanup.
/// Waits for a short quiet window (capped by a max delay so continuous streams never starve)
/// to avoid contending on `clipboard_writes` during active hold-delete bursts, and re-checks
/// blob and image references under `clipboard_writes` before unlinking.
#[derive(Default)]
pub(crate) struct DeferredDeleteCleanup {
    queue: std::sync::Arc<std::sync::Mutex<DeferredDeleteCleanupQueue>>,
}

impl DeferredDeleteCleanup {
    pub(crate) fn enqueue(&self, app: &AppHandle, work: DeferredDeleteCleanupWork) {
        let app = app.clone();
        self.enqueue_with_runner(
            work,
            std::time::Duration::from_millis(DEFERRED_DELETE_CLEANUP_QUIET_MS),
            std::time::Duration::from_millis(DEFERRED_DELETE_CLEANUP_MAX_DELAY_MS),
            move |batch| {
                let app = app.clone();
                async move {
                    run_deferred_delete_cleanup_batch(&app, batch).await;
                }
            },
        );
    }

    fn enqueue_with_runner<F, Fut>(
        &self,
        work: DeferredDeleteCleanupWork,
        quiet: std::time::Duration,
        max_delay: std::time::Duration,
        mut runner: F,
    ) where
        F: FnMut(DeferredDeleteCleanupBatch) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send,
    {
        let should_spawn = {
            let mut queue = nami::lock_or_recover(&self.queue);
            let was_empty = queue.batch.is_empty();
            queue.batch.merge(work);
            if queue.batch.is_empty() {
                return;
            }
            let now = std::time::Instant::now();
            if was_empty || queue.first_enqueued_at.is_none() {
                queue.first_enqueued_at = Some(now);
            }
            queue.last_enqueued_at = Some(now);
            if queue.worker_running {
                false
            } else {
                queue.worker_running = true;
                true
            }
        };
        if !should_spawn {
            return;
        }
        let shared = std::sync::Arc::clone(&self.queue);
        let worker = async move {
            let mut guard = DeferredDeleteWorkerGuard::new(std::sync::Arc::clone(&shared));
            loop {
                let maybe_batch = {
                    let mut queue = nami::lock_or_recover(&shared);
                    match queue.next_wait(std::time::Instant::now(), quiet, max_delay) {
                        None => {
                            queue.worker_running = false;
                            guard.disarm();
                            break;
                        }
                        Some(wait) if wait.is_zero() => Ok(queue.take_batch()),
                        Some(wait) => Err(wait),
                    }
                };
                match maybe_batch {
                    Ok(batch) => runner(batch).await,
                    Err(wait) => tokio::time::sleep(wait).await,
                }
            }
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(worker);
        } else {
            tauri::async_runtime::spawn(worker);
        }
    }
}

async fn run_deferred_delete_cleanup_batch(app: &AppHandle, batch: DeferredDeleteCleanupBatch) {
    if batch.sync_tray {
        crate::tray_menu::sync_recent_copy_title_on_clipboard_change(app);
    }
    if batch.clear_all_file_thumbs {
        crate::media::remove_file_thumbs_async(app).await;
    } else if !batch.file_paths.is_empty() {
        crate::media::remove_file_thumbs_for_paths_async(
            app,
            batch.file_paths.into_iter().collect(),
        )
        .await;
    }
    if batch.blobs_overflowed {
        app.state::<AppState>()
            .cache_cleanup_dirty
            .store(true, Ordering::SeqCst);
    }
    let has_link_work = batch.links_overflowed || !batch.removed_links.is_empty();
    if has_link_work || !batch.blobs.is_empty() || batch.retry_image_deletions {
        let state = app.state::<AppState>();
        let _write = state.clipboard_writes.lock().await;
        if has_link_work {
            purge_or_clear_link_caches_locked(app, batch.removed_links, batch.links_overflowed)
                .await;
        }
        if !batch.blobs.is_empty() {
            let candidates: Vec<String> = batch.blobs.into_iter().collect();
            if let Ok(still_unreferenced) =
                database(app, move |db| db.filter_unreferenced_blobs(candidates)).await
            {
                if !still_unreferenced.is_empty() {
                    unlink_blobs_locked(app, still_unreferenced).await;
                }
            }
        }
        if batch.retry_image_deletions {
            if let Ok(root) = image_root(app) {
                match retry_image_deletions_locked(app, root).await {
                    Ok(true) => eprintln!("Nami clipboard maintenance: clipboard_cleanup_failed"),
                    Err(error) => eprintln!("Nami clipboard maintenance: {error}"),
                    Ok(false) => {}
                }
            }
        }
    }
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
    on_main(app, move |app| {
        let state = app.state::<AppState>();
        state
            .clipboard_version
            .store(platform::clipboard_version(), Ordering::SeqCst);
        state.clipboard_enabled.store(enabled, Ordering::SeqCst);
        if enabled {
            state.capture_suspend.request_poll();
        }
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
            super::default_ignored_pasteboard_types()
        );
        if cfg!(target_os = "macos") {
            assert!(fresh.ignores_pasteboard_type("Pasteboard generator type"));
            assert!(fresh.ignores_pasteboard_type("com.agilebits.onepassword"));
            assert!(
                fresh.ignores_pasteboard_type(nami::clipboard::UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE)
            );
        } else {
            assert!(fresh.ignored_pasteboard_types.is_empty());
        }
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
        // Secret-pattern filtering was removed from settings so legacy true must not take effect.
        assert!(!options.ignore_secrets);
        assert!(options.ignores_text("sk-abcdef12"));
        assert!(!options.ignores_text("-----BEGIN OPENSSH PRIVATE KEY-----\nabc"));
        assert!(!options.ignores_text("plain note"));
        assert_eq!(options.ignored_regexps, vec!["^sk-[A-Za-z0-9]{6,}$"]);
    }

    #[test]
    fn reset_ignored_pasteboard_types_restores_all_defaults_including_universal_clipboard() {
        let restored = super::reset_ignored_pasteboard_types_list();
        assert_eq!(restored, super::default_ignored_pasteboard_types());
        if cfg!(target_os = "macos") {
            assert!(restored
                .iter()
                .any(|item| item == nami::clipboard::UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE));
        }
    }

    #[test]
    fn default_excluded_apps_matches_platform_defaults_and_persists_empty_override() {
        let defaults = super::default_excluded_apps();
        let fresh = ClipboardOptions::default();
        assert_eq!(fresh.excluded_apps.len(), defaults.len());
        if cfg!(target_os = "macos") {
            let ids: Vec<&str> = defaults.iter().map(|app| app.bundle_id.as_str()).collect();
            assert_eq!(ids, vec!["com.apple.Passwords", "com.apple.keychainaccess"]);
            assert!(fresh.excludes("com.apple.Passwords"));
            assert!(fresh.excludes("com.apple.keychainaccess"));
        } else {
            assert!(defaults.is_empty());
        }

        let mut db =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        db.preference_set("clipboard_excluded_apps", "[]").unwrap();
        let cleared = ClipboardOptions::load(&db).unwrap();
        assert!(cleared.excluded_apps.is_empty());

        let serialized = serde_json::to_string(&defaults).unwrap();
        db.preference_set("clipboard_excluded_apps", &serialized)
            .unwrap();
        let restored = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            restored
                .excluded_apps
                .iter()
                .map(|app| app.bundle_id.as_str())
                .collect::<Vec<_>>(),
            defaults
                .iter()
                .map(|app| app.bundle_id.as_str())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn valid_bundle_id_accepts_platform_appropriate_app_identifiers() {
        assert!(super::valid_bundle_id("com.apple.Safari"));
        assert!(super::valid_bundle_id("notepad.exe"));
        assert!(!super::valid_bundle_id(""));
        assert!(!super::valid_bundle_id(" "));
        assert!(!super::valid_bundle_id("../evil.exe"));
        assert!(!super::valid_bundle_id("dir/app.exe"));
        if cfg!(target_os = "windows") {
            assert!(super::valid_bundle_id("my app (x64).exe"));
            assert!(super::valid_bundle_id("腾讯会议.exe"));
            assert!(!super::valid_bundle_id(r"C:\app.exe"));
            assert!(!super::valid_bundle_id("bad:name.exe"));
        }
    }

    #[test]
    fn exclusion_capability_gates_and_list_mutations_enforce_platform_rules() {
        let mut caps = crate::platform::capabilities();
        caps.clipboard_write = true;
        caps.ignored_pasteboard_types = true;
        caps.excluded_app_candidates = false;
        assert!(super::require_ignored_pasteboard_types_capability(&caps).is_ok());
        assert_eq!(
            super::require_excluded_app_candidates_capability(&caps),
            Err("platform_unavailable".to_owned())
        );

        caps.ignored_pasteboard_types = false;
        caps.excluded_app_candidates = true;
        assert_eq!(
            super::require_ignored_pasteboard_types_capability(&caps),
            Err("platform_unavailable".to_owned())
        );
        assert!(super::require_excluded_app_candidates_capability(&caps).is_ok());

        caps.clipboard_write = false;
        assert_eq!(
            super::require_excluded_app_candidates_capability(&caps),
            Err("platform_unavailable".to_owned())
        );

        let win_app =
            super::normalize_excluded_app_input("  Code.EXE ", " Visual Studio Code ", true)
                .unwrap();
        assert_eq!(win_app.bundle_id, "code.exe");
        assert_eq!(win_app.name, "Visual Studio Code");

        if cfg!(target_os = "windows") {
            let msix_app = super::normalize_excluded_app_input(
                " OpenAI.Codex_2p2nqsd0c76g0!App ",
                " ChatGPT ",
                true,
            )
            .unwrap();
            assert_eq!(msix_app.bundle_id, "openai.codex_2p2nqsd0c76g0!app");
            assert!(super::valid_bundle_id("openai.codex_2p2nqsd0c76g0!app"));
            let mut msix_list = Vec::new();
            super::add_excluded_app_to_list(&mut msix_list, msix_app).unwrap();
            super::add_excluded_app_to_list(
                &mut msix_list,
                super::ExcludedApp {
                    bundle_id: "OPENAI.CODEX_2P2NQSD0C76G0!APP".into(),
                    name: "ChatGPT".into(),
                    icon_data_url: None,
                },
            )
            .unwrap();
            assert_eq!(msix_list.len(), 1);
            let mut opts = ClipboardOptions {
                excluded_apps: msix_list,
                ..Default::default()
            };
            assert!(opts.excludes("OpenAI.Codex_2p2nqsd0c76g0!App"));
            super::remove_excluded_app_from_list(
                &mut opts.excluded_apps,
                "OpenAI.Codex_2p2nqsd0c76g0!App",
            )
            .unwrap();
            assert!(opts.excluded_apps.is_empty());
        }

        let mac_app =
            super::normalize_excluded_app_input(" com.apple.Safari ", " Safari ", false).unwrap();
        assert_eq!(mac_app.bundle_id, "com.apple.Safari");
        assert_eq!(
            super::normalize_excluded_app_input("../bad.exe", "Bad", true),
            Err("clipboard_invalid_app".to_owned())
        );
        assert_eq!(
            super::normalize_excluded_app_input("ok.exe", "   ", true),
            Err("clipboard_invalid_app".to_owned())
        );

        let mut apps = Vec::new();
        super::add_excluded_app_to_list(&mut apps, win_app).unwrap();
        super::add_excluded_app_to_list(
            &mut apps,
            super::ExcludedApp {
                bundle_id: "CODE.EXE".into(),
                name: "VS Code".into(),
                icon_data_url: None,
            },
        )
        .unwrap();
        assert_eq!(apps.len(), 1);

        for i in 1..super::MAX_EXCLUDED_APPS {
            super::add_excluded_app_to_list(
                &mut apps,
                super::ExcludedApp {
                    bundle_id: format!("app-{i}.exe"),
                    name: format!("App {i}"),
                    icon_data_url: None,
                },
            )
            .unwrap();
        }
        assert_eq!(apps.len(), super::MAX_EXCLUDED_APPS);
        assert_eq!(
            super::add_excluded_app_to_list(
                &mut apps,
                super::ExcludedApp {
                    bundle_id: "overflow.exe".into(),
                    name: "Overflow".into(),
                    icon_data_url: None,
                },
            ),
            Err("clipboard_exclusions_full".to_owned())
        );

        assert_eq!(
            super::remove_excluded_app_from_list(&mut apps, "../bad.exe"),
            Err("invalid_argument".to_owned())
        );
        super::remove_excluded_app_from_list(&mut apps, "CODE.EXE").unwrap();
        assert_eq!(apps.len(), super::MAX_EXCLUDED_APPS - 1);
        assert!(!apps.iter().any(|app| app.bundle_id == "code.exe"));

        // Batch remove validates all IDs atomically before mutating, enforces per-command caps,
        // and removes multiple entries cleanly across apps, pasteboard types, and regexes.
        assert_eq!(
            super::resolve_remove_batch(None, None, super::MAX_EXCLUDED_APPS, true),
            Err("invalid_argument".to_owned())
        );
        assert_eq!(
            super::resolve_remove_batch(None, Some(Vec::new()), super::MAX_EXCLUDED_APPS, true),
            Err("invalid_argument".to_owned())
        );
        assert_eq!(
            super::resolve_remove_batch(
                Some("solo.exe".into()),
                None,
                super::MAX_EXCLUDED_APPS,
                true,
            )
            .unwrap(),
            vec!["solo.exe".to_owned()]
        );
        assert_eq!(
            super::resolve_remove_batch(
                Some("A.EXE".into()),
                Some(vec!["a.exe".into(), "b.exe".into(), "a.exe".into()]),
                super::MAX_EXCLUDED_APPS,
                true,
            )
            .unwrap(),
            vec!["a.exe".to_owned(), "b.exe".to_owned()]
        );
        let over_cap: Vec<String> = (0..=super::MAX_EXCLUDED_APPS)
            .map(|i| format!("over-{i}.exe"))
            .collect();
        assert_eq!(
            super::resolve_remove_batch(
                None,
                Some(over_cap.clone()),
                super::MAX_EXCLUDED_APPS,
                true,
            ),
            Err("invalid_argument".to_owned())
        );
        assert_eq!(
            super::resolve_remove_batch(
                Some("extra.exe".into()),
                Some(over_cap[..super::MAX_EXCLUDED_APPS].to_vec()),
                super::MAX_EXCLUDED_APPS,
                true,
            ),
            Err("invalid_argument".to_owned())
        );
        assert_eq!(
            super::remove_excluded_apps_from_list(&mut apps, &[]),
            Err("invalid_argument".to_owned())
        );
        assert_eq!(
            super::remove_excluded_apps_from_list(&mut apps, &over_cap),
            Err("invalid_argument".to_owned())
        );
        let len_before_bad_batch = apps.len();
        assert_eq!(
            super::remove_excluded_apps_from_list(
                &mut apps,
                &["app-1.exe".into(), "../bad.exe".into()],
            ),
            Err("invalid_argument".to_owned())
        );
        assert_eq!(apps.len(), len_before_bad_batch);
        assert!(apps.iter().any(|app| app.bundle_id == "app-1.exe"));

        super::remove_excluded_apps_from_list(&mut apps, &["APP-1.EXE".into(), "app-2.exe".into()])
            .unwrap();
        assert_eq!(apps.len(), len_before_bad_batch - 2);
        assert!(!apps.iter().any(|app| app.bundle_id == "app-1.exe"));
        assert!(!apps.iter().any(|app| app.bundle_id == "app-2.exe"));
        // Restore the two entries so subsequent capacity boundary checks keep the exact expected count.
        super::add_excluded_apps_to_list(
            &mut apps,
            vec![
                super::ExcludedApp {
                    bundle_id: "app-1.exe".into(),
                    name: "App 1".into(),
                    icon_data_url: None,
                },
                super::ExcludedApp {
                    bundle_id: "app-2.exe".into(),
                    name: "App 2".into(),
                    icon_data_url: None,
                },
            ],
        )
        .unwrap();

        let mut pb_types = vec![
            "com.agilebits.onepassword".to_owned(),
            "com.typeit4me.clipping".to_owned(),
            "com.apple.is-remote-clipboard".to_owned(),
        ];
        super::remove_ignored_types_from_list(
            &mut pb_types,
            &[
                "com.agilebits.onepassword".to_owned(),
                "com.apple.is-remote-clipboard".to_owned(),
                "org.example.missing".to_owned(),
            ],
        );
        assert_eq!(pb_types, vec!["com.typeit4me.clipping".to_owned()]);

        let mut regex_list = vec![
            "^sk-[0-9]+$".to_owned(),
            "^tok-[a-z]+$".to_owned(),
            "^secret-".to_owned(),
        ];
        let compiled = super::remove_ignored_regexes_from_list(
            &mut regex_list,
            &[
                "^sk-[0-9]+$".to_owned(),
                "^secret-".to_owned(),
                "^not-present$".to_owned(),
            ],
        );
        assert_eq!(regex_list, vec!["^tok-[a-z]+$".to_owned()]);
        assert_eq!(compiled.len(), 1);
        assert!(compiled[0].is_match("tok-abc"));
        assert!(!compiled[0].is_match("sk-123"));

        // Batch add deduplicates case-insensitively within the batch and rejects overflow atomically
        // without mutating `apps` partially.
        assert_eq!(
            super::add_excluded_apps_to_list(
                &mut apps,
                vec![
                    super::ExcludedApp {
                        bundle_id: "batch-a.exe".into(),
                        name: "Batch A".into(),
                        icon_data_url: None,
                    },
                    super::ExcludedApp {
                        bundle_id: "batch-b.exe".into(),
                        name: "Batch B".into(),
                        icon_data_url: None,
                    },
                ],
            ),
            Err("clipboard_exclusions_full".to_owned())
        );
        assert_eq!(apps.len(), super::MAX_EXCLUDED_APPS - 1);
        assert!(!apps.iter().any(|app| app.bundle_id == "batch-a.exe"));

        super::add_excluded_apps_to_list(
            &mut apps,
            vec![
                super::ExcludedApp {
                    bundle_id: "batch-a.exe".into(),
                    name: "Batch A".into(),
                    icon_data_url: None,
                },
                super::ExcludedApp {
                    bundle_id: "BATCH-A.EXE".into(),
                    name: "Batch A Duplicate".into(),
                    icon_data_url: None,
                },
                super::ExcludedApp {
                    bundle_id: "app-1.exe".into(),
                    name: "Existing".into(),
                    icon_data_url: None,
                },
            ],
        )
        .unwrap();
        assert_eq!(apps.len(), super::MAX_EXCLUDED_APPS);
        assert!(apps.iter().any(|app| app.bundle_id == "batch-a.exe"));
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
            ("0", DEFAULT_HOVER_PREVIEW_DELAY_MS),
            ("100", DEFAULT_HOVER_PREVIEW_DELAY_MS),
            ("200", 200),
            ("250", DEFAULT_HOVER_PREVIEW_DELAY_MS),
            ("500", 500),
            ("3000", 3000),
            ("3001", DEFAULT_HOVER_PREVIEW_DELAY_MS),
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
            ("0", nami::clipboard::DEFAULT_MAX_TEXT_CAPTURE_MB),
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
            ("0", nami::clipboard::DEFAULT_MAX_IMAGE_CAPTURE_MB),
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

        assert!(!ClipboardOptions::default().auto_image_ocr);
        assert!(!fresh.auto_image_ocr);
        for (stored, expected) in [
            ("true", true),
            ("false", false),
            ("1", false),
            ("invalid", false),
        ] {
            db.preference_set("clipboard_auto_image_ocr", stored)
                .unwrap();
            assert_eq!(
                ClipboardOptions::load(&db).unwrap().auto_image_ocr,
                expected,
                "auto_image_ocr stored {stored}"
            );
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
        let left_toggle = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            left_toggle.left_click_action,
            ClipboardLeftClickAction::ToggleDetail
        );
        assert!(super::behavior_update_disables_hover_preview(
            &BehaviorUpdate::LeftClickAction(ClipboardLeftClickAction::ToggleDetail)
        ));
        assert!(super::behavior_update_disables_hover_preview(
            &BehaviorUpdate::MiddleClickAction(ClipboardMiddleClickAction::ToggleDetail)
        ));
        assert!(!super::behavior_update_disables_hover_preview(
            &BehaviorUpdate::LeftClickAction(ClipboardLeftClickAction::ClickPaste)
        ));
        assert!(!super::behavior_update_disables_hover_preview(
            &BehaviorUpdate::MiddleClickAction(ClipboardMiddleClickAction::Copy)
        ));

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
        assert!(fresh.keep_search_on_hide);
        assert!(fresh.keep_filter_on_hide);

        let controls = serde_json::to_value(fresh.controls()).unwrap();
        assert_eq!(controls["promoteOnPaste"], true);
        assert!(controls.get("deleteConfirmPolicy").is_none());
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
        assert!(fallback.keep_search_on_hide);
        assert!(fallback.keep_filter_on_hide);

        // Valid configured values persist and serialize into controls.
        db.preference_set("clipboard_promote_on_paste", "false")
            .unwrap();
        db.preference_set("clipboard_keep_search_on_hide", "false")
            .unwrap();
        db.preference_set("clipboard_keep_filter_on_hide", "false")
            .unwrap();
        let configured = ClipboardOptions::load(&db).unwrap();
        // promote_on_paste is fixed true regardless of legacy DB overrides.
        assert!(configured.promote_on_paste);
        assert!(!configured.keep_search_on_hide);
        assert!(!configured.keep_filter_on_hide);
        let controls = serde_json::to_value(configured.controls()).unwrap();
        assert_eq!(controls["promoteOnPaste"], true);
        assert!(controls.get("deleteConfirmPolicy").is_none());
        assert_eq!(controls["keepSearchOnHide"], false);
        assert_eq!(controls["keepFilterOnHide"], false);
    }

    #[test]
    fn active_history_policy_enforces_preset_limits_periods_and_drops_storage_cap() {
        let valid = HistoryPolicy {
            limit: 1000,
            max_age_days: Some(30),
            max_storage_mb: None,
        };
        assert!(super::is_allowed_active_history_policy(valid));
        assert_eq!(super::normalize_active_history_policy(valid), valid);

        assert!(!super::is_allowed_active_history_policy(HistoryPolicy {
            limit: 250,
            max_age_days: Some(30),
            max_storage_mb: None,
        }));
        assert!(!super::is_allowed_active_history_policy(HistoryPolicy {
            limit: 1000,
            max_age_days: Some(14),
            max_storage_mb: None,
        }));
        assert!(!super::is_allowed_active_history_policy(HistoryPolicy {
            limit: 1000,
            max_age_days: Some(30),
            max_storage_mb: Some(256),
        }));

        assert_eq!(
            super::normalize_active_history_policy(HistoryPolicy {
                limit: 250,
                max_age_days: Some(30),
                max_storage_mb: Some(256),
            }),
            HistoryPolicy {
                limit: HistoryPolicy::default().limit,
                max_age_days: Some(30),
                max_storage_mb: None,
            }
        );
        assert_eq!(
            super::normalize_active_history_policy(HistoryPolicy {
                limit: 5000,
                max_age_days: Some(14),
                max_storage_mb: Some(128),
            }),
            HistoryPolicy {
                limit: 5000,
                max_age_days: None,
                max_storage_mb: None,
            }
        );
    }

    #[test]
    fn behavior_update_validates_single_field() {
        // 0 fields -> invalid_argument
        assert_eq!(
            resolve_behavior_update(None, None, None, None, None, None, None, None),
            Err("invalid_argument".into())
        );

        // >1 fields -> invalid_argument
        assert_eq!(
            resolve_behavior_update(None, Some(true), None, None, None, Some(true), None, None),
            Err("invalid_argument".into())
        );
        assert_eq!(
            resolve_behavior_update(None, None, Some(250), None, None, None, None, None),
            Err("invalid_argument".into())
        );
        assert_eq!(
            resolve_behavior_update(None, None, Some(3100), None, None, None, None, None),
            Err("invalid_argument".into())
        );

        // Valid updates resolve to exact DB keys, values, and broadcast=true
        assert_eq!(
            resolve_behavior_update(None, None, Some(200), None, None, None, None, None),
            Ok((
                "clipboard_hover_preview_delay_ms",
                "200".into(),
                true,
                BehaviorUpdate::HoverPreviewDelayMs(200)
            ))
        );
        assert_eq!(
            resolve_behavior_update(None, None, None, None, None, Some(true), None, None),
            Ok((
                "clipboard_keep_search_on_hide",
                "true".into(),
                true,
                BehaviorUpdate::KeepSearchOnHide(true)
            ))
        );
        assert_eq!(
            resolve_behavior_update(None, None, None, None, None, None, Some(true), None),
            Ok((
                "clipboard_keep_filter_on_hide",
                "true".into(),
                true,
                BehaviorUpdate::KeepFilterOnHide(true)
            ))
        );
        assert_eq!(
            resolve_behavior_update(None, None, None, None, None, None, None, Some(true)),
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
        // clear_on_quit is fixed false regardless of legacy DB values.
        assert!(!enabled.clear_on_quit);
        assert!(enabled.show_invisible_characters);
        let controls = serde_json::to_value(enabled.controls()).unwrap();
        assert_eq!(controls["clearOnQuit"], false);
        assert_eq!(controls["showInvisibleCharacters"], true);
    }

    #[tokio::test]
    async fn quit_history_cleanup_preserves_pinned_and_bookmarked_and_deletes_regular_media() {
        use nami::clipboard::{
            fingerprint, store_image, ClipboardFileRepresentation, ClipboardRecord,
        };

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

        // Quit cleanup removes the 3 regular records + orphaned regular image/thumbs,
        // while preserving pinned & bookmarked records and bookmarked media.
        let removed = run_quit_history_cleanup(&db_mutex, &image_root, Some(&thumb_dir)).unwrap();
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
        assert!(!options.clear_on_quit);
        assert!(options.promote_on_paste);
        assert_eq!(options.search, ClipboardSearchOptions::default());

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
        assert_eq!(reloaded.search, ClipboardSearchOptions::default());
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
        assert_eq!(after_display.search, ClipboardSearchOptions::default());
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
    fn clipboard_clear_group_validates_arguments() {
        assert!(super::validate_clipboard_clear_group(None, None).is_ok());
        for kind in ["text", "image", "files", "link", "email", "color"] {
            assert!(super::validate_clipboard_clear_group(Some(kind), None).is_ok());
        }
        assert!(super::validate_clipboard_clear_group(None, Some("bm-1")).is_ok());
        assert_eq!(
            super::validate_clipboard_clear_group(Some("text"), Some("bm-1")).unwrap_err(),
            "invalid_argument"
        );
        for invalid_kind in ["", "all", "pinned", "bookmarks", "TEXT"] {
            assert_eq!(
                super::validate_clipboard_clear_group(Some(invalid_kind), None).unwrap_err(),
                "invalid_argument"
            );
        }
        assert_eq!(
            super::validate_clipboard_clear_group(None, Some("")).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            super::validate_clipboard_clear_group(None, Some("bad\0id")).unwrap_err(),
            "invalid_argument"
        );
        let overlong = "x".repeat(161);
        assert_eq!(
            super::validate_clipboard_clear_group(None, Some(&overlong)).unwrap_err(),
            "invalid_argument"
        );
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        assert_eq!(
            db.clipboard_clear_group(Some("text"), Some("bm-1"))
                .err()
                .as_deref(),
            Some("invalid_argument")
        );
        assert_eq!(
            db.clipboard_clear_group(None, Some(&overlong))
                .err()
                .as_deref(),
            Some("invalid_argument")
        );
    }

    #[test]
    fn clipboard_clear_group_covers_all_kinds_multitag_media_refs_and_bookmark_index() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let group_a = db.bookmark_group_create("Work", "azure").unwrap();
        let group_b = db.bookmark_group_create("Personal", "amber").unwrap();

        let text_ord = db.clipboard_insert_text_copy("plain note".into()).unwrap();
        let email_ord = db
            .clipboard_insert_text_copy("hello@namipaste.com".into())
            .unwrap();
        let color_ord = db.clipboard_insert_text_copy("#2988F5".into()).unwrap();
        let link_ord = db
            .clipboard_insert_text_copy("https://namipaste.com/docs".into())
            .unwrap();
        let multi_tag = db
            .clipboard_insert_text_copy("shared across tags".into())
            .unwrap();
        db.clipboard_set_bookmarks(&multi_tag.id, &[group_a.id.clone(), group_b.id.clone()])
            .unwrap();

        let img_name = format!("{}.png", "b".repeat(64));
        let img_record = nami::clipboard::ClipboardRecord {
            id: "img-ref-check".into(),
            kind: "image".into(),
            text: "img".into(),
            date: "2026-12-06T12:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(img_name.clone()),
            fingerprint: nami::clipboard::fingerprint("image", b"img-ref-check"),
        };
        db.clipboard_insert(&img_record).unwrap();

        let doc_path = std::env::temp_dir()
            .join("nami-clear-files-only.pdf")
            .to_string_lossy()
            .into_owned();
        let doc_json = serde_json::to_string(&[doc_path]).unwrap();
        let doc_record = nami::clipboard::ClipboardRecord {
            id: "files-only-ord".into(),
            kind: "files".into(),
            text: doc_json.clone(),
            date: "2026-12-06T12:02:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: nami::clipboard::fingerprint("files", doc_json.as_bytes()),
        };
        db.clipboard_insert(&doc_record).unwrap();

        // Verify exact subtype/kind clears and outcome metadata.
        let email_out = db.clipboard_clear_group(Some("email"), None).unwrap();
        assert_eq!(email_out.removed, 1);
        assert!(db.clipboard_record(&email_ord.id).is_err());

        let color_out = db.clipboard_clear_group(Some("color"), None).unwrap();
        assert_eq!(color_out.removed, 1);
        assert!(db.clipboard_record(&color_ord.id).is_err());

        let link_out = db.clipboard_clear_group(Some("link"), None).unwrap();
        assert_eq!(link_out.removed, 1);
        assert_eq!(link_out.removed_links, vec!["https://namipaste.com/docs"]);
        assert!(db.clipboard_record(&link_ord.id).is_err());

        let img_out = db.clipboard_clear_group(Some("image"), None).unwrap();
        assert_eq!(img_out.removed, 1);
        assert_eq!(img_out.unreferenced_images, vec![img_name]);

        let files_out = db.clipboard_clear_group(Some("files"), None).unwrap();
        assert_eq!(files_out.removed, 1);
        assert!(files_out.removed_files);
        assert!(db.clipboard_record(&doc_record.id).is_err());

        // Multi-tagged record cleared via group A is removed cleanly without leaving group B stale.
        let bm_a_out = db.clipboard_clear_group(None, Some(&group_a.id)).unwrap();
        assert_eq!(bm_a_out.removed, 1);
        assert!(db.clipboard_record(&multi_tag.id).is_err());
        assert_eq!(
            db.clipboard_clear_group(None, Some(&group_b.id))
                .unwrap()
                .removed,
            0
        );

        // Clear remaining text records and confirm total count reaches 0.
        let text_out = db.clipboard_clear_group(Some("text"), None).unwrap();
        assert_eq!(text_out.removed, 1);
        assert!(db.clipboard_record(&text_ord.id).is_err());
        assert_eq!(
            db.clipboard_page("", false, None, 20)
                .unwrap()
                .total_records,
            0
        );
    }

    #[test]
    fn toggle_detail_behavior_persists_hover_preview_disabled_and_allows_reenable() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        assert!(ClipboardOptions::load(&db).unwrap().hover_preview_enabled);

        // Setting left click to toggleDetail atomically persists hover_preview_enabled = false.
        let (key, value, _, update) = resolve_behavior_update(
            None,
            None,
            None,
            Some(ClipboardLeftClickAction::ToggleDetail),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert!(behavior_update_disables_hover_preview(&update));
        db.preferences_set_batch(&[
            (key, value),
            ("clipboard_hover_preview_enabled", "false".into()),
        ])
        .unwrap();
        let loaded = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            loaded.left_click_action,
            ClipboardLeftClickAction::ToggleDetail
        );
        assert!(!loaded.hover_preview_enabled);

        // User can manually re-enable hover preview afterwards.
        let (hp_key, hp_value, _, hp_update) =
            resolve_behavior_update(None, Some(true), None, None, None, None, None, None).unwrap();
        assert!(!behavior_update_disables_hover_preview(&hp_update));
        db.preference_set(hp_key, &hp_value).unwrap();
        let reloaded = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            reloaded.left_click_action,
            ClipboardLeftClickAction::ToggleDetail
        );
        assert!(reloaded.hover_preview_enabled);

        // Setting middle click to toggleDetail also persists hover_preview_enabled = false.
        let (mk, mv, _, m_update) = resolve_behavior_update(
            None,
            None,
            None,
            None,
            Some(ClipboardMiddleClickAction::ToggleDetail),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(behavior_update_disables_hover_preview(&m_update));
        db.preferences_set_batch(&[
            (mk, mv),
            ("clipboard_hover_preview_enabled", "false".into()),
        ])
        .unwrap();
        let final_loaded = ClipboardOptions::load(&db).unwrap();
        assert_eq!(
            final_loaded.middle_click_action,
            ClipboardMiddleClickAction::ToggleDetail
        );
        assert!(!final_loaded.hover_preview_enabled);
    }

    #[test]
    fn clipboard_clear_group_deletes_only_unpinned_in_target_group_and_preserves_pins_and_bookmark_groups(
    ) {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let group_a = db.bookmark_group_create("Work", "azure").unwrap();
        let group_b = db.bookmark_group_create("Personal", "amber").unwrap();

        let text_ord = db.clipboard_insert_text_copy("plain text".into()).unwrap();
        let text_pin = db.clipboard_insert_text_copy("pinned text".into()).unwrap();
        db.clipboard_update(&text_pin.id, "pin").unwrap();

        let link_ord = db
            .clipboard_insert_text_copy("https://namipaste.com".into())
            .unwrap();
        let link_pin = db
            .clipboard_insert_text_copy("https://github.com/atheboron/nami".into())
            .unwrap();
        db.clipboard_update(&link_pin.id, "pin").unwrap();

        let bm_a_ord = db.clipboard_insert_text_copy("work note".into()).unwrap();
        db.clipboard_set_bookmark(&bm_a_ord.id, Some(&group_a.id))
            .unwrap();
        let bm_a_pin = db
            .clipboard_insert_text_copy("pinned work note".into())
            .unwrap();
        db.clipboard_set_bookmark(&bm_a_pin.id, Some(&group_a.id))
            .unwrap();
        db.clipboard_update(&bm_a_pin.id, "pin").unwrap();

        let bm_b_ord = db
            .clipboard_insert_text_copy("personal note".into())
            .unwrap();
        db.clipboard_set_bookmark(&bm_b_ord.id, Some(&group_b.id))
            .unwrap();

        let img_record = nami::clipboard::ClipboardRecord {
            id: "img-ord".into(),
            kind: "image".into(),
            text: "screenshot".into(),
            date: "2026-12-06T12:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(format!("{}.png", "a".repeat(64))),
            fingerprint: nami::clipboard::fingerprint("image", b"img-ord"),
        };
        db.clipboard_insert(&img_record).unwrap();

        let img_file_path = std::env::temp_dir()
            .join("nami-clear-group-photo.png")
            .to_string_lossy()
            .into_owned();
        let img_file_json = serde_json::to_string(&[img_file_path]).unwrap();
        let img_file_record = nami::clipboard::ClipboardRecord {
            id: "img-file-ord".into(),
            kind: "files".into(),
            text: img_file_json.clone(),
            date: "2026-12-06T12:01:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: nami::clipboard::fingerprint("files", img_file_json.as_bytes()),
        };
        db.clipboard_insert(&img_file_record).unwrap();

        let doc_file_path = std::env::temp_dir()
            .join("nami-clear-group-report.pdf")
            .to_string_lossy()
            .into_owned();
        let doc_file_json = serde_json::to_string(&[doc_file_path]).unwrap();
        let doc_file_record = nami::clipboard::ClipboardRecord {
            id: "doc-file-ord".into(),
            kind: "files".into(),
            text: doc_file_json.clone(),
            date: "2026-12-06T12:02:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: nami::clipboard::fingerprint("files", doc_file_json.as_bytes()),
        };
        db.clipboard_insert(&doc_file_record).unwrap();

        // 1. Clear Link group -> removes only unpinned link, preserves pinned link and other kinds.
        let link_out = db.clipboard_clear_group(Some("link"), None).unwrap();
        assert_eq!(link_out.removed, 1);
        assert!(db.clipboard_record(&link_ord.id).is_err());
        assert!(db.clipboard_record(&link_pin.id).is_ok());
        assert!(db.clipboard_record(&text_ord.id).is_ok());

        // 2. Clear Image group -> removes both image record and image-file record, keeps non-image file.
        let img_out = db.clipboard_clear_group(Some("image"), None).unwrap();
        assert_eq!(img_out.removed, 2);
        assert!(db.clipboard_record(&img_record.id).is_err());
        assert!(db.clipboard_record(&img_file_record.id).is_err());
        assert!(db.clipboard_record(&doc_file_record.id).is_ok());

        // 3. Clear Bookmark group A -> removes unpinned record in group A, keeps pinned in group A, group B, and bookmark_groups.
        let bm_out = db.clipboard_clear_group(None, Some(&group_a.id)).unwrap();
        assert_eq!(bm_out.removed, 1);
        assert!(db.clipboard_record(&bm_a_ord.id).is_err());
        assert!(db.clipboard_record(&bm_a_pin.id).is_ok());
        assert!(db.clipboard_record(&bm_b_ord.id).is_ok());
        assert_eq!(db.bookmark_groups().unwrap().len(), 2);

        // 4. Clear All -> removes all remaining unpinned records (including unpinned bookmarked in group B and files), preserves all pinned records and bookmark groups.
        let all_out = db.clipboard_clear_group(None, None).unwrap();
        assert_eq!(all_out.removed, 3); // text_ord, bm_b_ord, doc_file_record
        assert!(db.clipboard_record(&text_ord.id).is_err());
        assert!(db.clipboard_record(&bm_b_ord.id).is_err());
        assert!(db.clipboard_record(&doc_file_record.id).is_err());
        assert!(db.clipboard_record(&text_pin.id).is_ok());
        assert!(db.clipboard_record(&link_pin.id).is_ok());
        assert!(db.clipboard_record(&bm_a_pin.id).is_ok());
        assert_eq!(db.bookmark_groups().unwrap().len(), 2);

        // 5. Clear All again when only pinned remain -> removes 0.
        let empty_out = db.clipboard_clear_group(None, None).unwrap();
        assert_eq!(empty_out.removed, 0);
    }

    #[test]
    fn storage_usage_cache_hits_on_matching_stamp_and_invalidates_on_db_or_disk_change() {
        let dir = std::env::temp_dir().join(format!("nami-storage-cache-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("history.sqlite3");
        let mut writer = HistoryDatabase::open(&db_path).unwrap();
        let reader = HistoryDatabase::open_read_only(&db_path).unwrap();
        let cache = super::StorageUsageCache::default();

        let disk_epoch = super::current_storage_disk_epoch();
        let first = super::read_storage_usage_or_hit(&reader, &cache, 1, disk_epoch).unwrap();
        let stamp = match first {
            super::StorageUsageRead::Miss { stamp, .. } => stamp,
            super::StorageUsageRead::Hit(_) => panic!("initial read must miss"),
        };
        let snapshot = super::StorageUsageSnapshot {
            bytes: 1234,
            breakdown: nami::database::ClipboardStorageBreakdown::default(),
            cache_bytes: 234,
        };
        // Concurrent disk mutation before commit must refuse storing the stale snapshot.
        assert!(!super::commit_storage_usage_cache(
            &cache,
            stamp,
            snapshot,
            disk_epoch + 1
        ));
        assert!(matches!(
            super::read_storage_usage_or_hit(&reader, &cache, 1, disk_epoch).unwrap(),
            super::StorageUsageRead::Miss { .. }
        ));

        // Matching disk epoch commits cleanly and subsequent read hits without re-scanning.
        assert!(super::commit_storage_usage_cache(
            &cache, stamp, snapshot, disk_epoch
        ));
        match super::read_storage_usage_or_hit(&reader, &cache, 1, disk_epoch).unwrap() {
            super::StorageUsageRead::Hit(hit) => assert_eq!(hit, snapshot),
            super::StorageUsageRead::Miss { .. } => panic!("matching stamp must hit cache"),
        }

        // Clipboard revision bump misses.
        assert!(matches!(
            super::read_storage_usage_or_hit(&reader, &cache, 2, disk_epoch).unwrap(),
            super::StorageUsageRead::Miss { .. }
        ));

        // Disk cache mutation misses.
        super::mark_storage_disk_changed();
        let next_disk_epoch = super::current_storage_disk_epoch();
        assert_ne!(next_disk_epoch, disk_epoch);
        assert!(matches!(
            super::read_storage_usage_or_hit(&reader, &cache, 1, next_disk_epoch).unwrap(),
            super::StorageUsageRead::Miss { .. }
        ));

        // Database commit on writer changes reader PRAGMA data_version and misses even with same revision/disk_epoch.
        writer.clipboard_insert_text_copy("hello".into()).unwrap();
        assert!(matches!(
            super::read_storage_usage_or_hit(&reader, &cache, 1, disk_epoch).unwrap(),
            super::StorageUsageRead::Miss { .. }
        ));

        // Explicit clear (deep sleep / memory pressure) drops cached snapshot.
        let fresh = super::read_storage_usage_or_hit(&reader, &cache, 1, next_disk_epoch).unwrap();
        let fresh_stamp = match fresh {
            super::StorageUsageRead::Miss { stamp, .. } => stamp,
            super::StorageUsageRead::Hit(_) => panic!("expected miss after db write"),
        };
        assert!(super::commit_storage_usage_cache(
            &cache,
            fresh_stamp,
            snapshot,
            next_disk_epoch
        ));
        cache.clear();
        assert!(matches!(
            super::read_storage_usage_or_hit(&reader, &cache, 1, next_disk_epoch).unwrap(),
            super::StorageUsageRead::Miss { .. }
        ));

        // Writable connection (read_only == false) uses total_changes() + freelist_count
        // and invalidates both on writes and on SQLite incremental vacuum compaction.
        let rw_cache = super::StorageUsageCache::default();
        let rw_epoch = super::current_storage_disk_epoch();
        let rw_stamp =
            match super::read_storage_usage_or_hit(&writer, &rw_cache, 1, rw_epoch).unwrap() {
                super::StorageUsageRead::Miss { stamp, .. } => stamp,
                super::StorageUsageRead::Hit(_) => panic!("initial writable read must miss"),
            };
        assert!(super::commit_storage_usage_cache(
            &rw_cache, rw_stamp, snapshot, rw_epoch
        ));
        assert!(matches!(
            super::read_storage_usage_or_hit(&writer, &rw_cache, 1, rw_epoch).unwrap(),
            super::StorageUsageRead::Hit(_)
        ));
        // Inserting large text then deleting + compacting changes total_changes and freelist_count.
        let large_text = "x".repeat(32_768);
        let inserted = writer.clipboard_insert_text_copy(large_text).unwrap();
        assert!(matches!(
            super::read_storage_usage_or_hit(&writer, &rw_cache, 1, rw_epoch).unwrap(),
            super::StorageUsageRead::Miss { .. }
        ));
        writer.clipboard_update(&inserted.id, "delete").unwrap();
        let pre_compact_stamp =
            match super::read_storage_usage_or_hit(&writer, &rw_cache, 1, rw_epoch).unwrap() {
                super::StorageUsageRead::Miss { stamp, .. } => stamp,
                super::StorageUsageRead::Hit(_) => panic!("expected miss after delete"),
            };
        assert!(super::commit_storage_usage_cache(
            &rw_cache,
            pre_compact_stamp,
            snapshot,
            rw_epoch
        ));
        let reclaimed = writer
            .compact_if_needed(nami::database::SqliteCompactPolicy::FORCE)
            .unwrap();
        if reclaimed > 0 {
            // Compaction does not change total_changes(), so invalidation proves freelist_count tracking.
            assert!(matches!(
                super::read_storage_usage_or_hit(&writer, &rw_cache, 1, rw_epoch).unwrap(),
                super::StorageUsageRead::Miss { .. }
            ));
        }

        // Real image store, orphan unlink, and explicit remove all advance STORAGE_DISK_EPOCH.
        let img_root = dir.join("images");
        std::fs::create_dir_all(&img_root).unwrap();
        let e0 = super::current_storage_disk_epoch();
        let rel_a =
            nami::clipboard::store_image(&img_root, b"\x89PNG\r\n\x1a\nfake-img-a", "png").unwrap();
        let e1 = super::current_storage_disk_epoch();
        assert!(e1 > e0);
        let rel_b =
            nami::clipboard::store_image(&img_root, b"\x89PNG\r\n\x1a\nfake-img-b", "png").unwrap();
        let e2 = super::current_storage_disk_epoch();
        assert!(e2 > e1);
        let mut keep = std::collections::HashSet::new();
        keep.insert(rel_a.clone());
        let (removed_files, _, _) = nami::database::unlink_orphan_clipboard_images(
            &img_root,
            &keep,
            std::time::Duration::ZERO,
        );
        assert_eq!(removed_files, 1);
        let e3 = super::current_storage_disk_epoch();
        assert!(e3 > e2);
        nami::clipboard::remove_image(&img_root, &rel_a).unwrap();
        assert!(super::current_storage_disk_epoch() > e3);
        let _ = rel_b;

        drop(reader);
        drop(writer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deferred_delete_cleanup_state_merges_deduplicates_and_enforces_bounds() {
        let mut state = super::DeferredDeleteCleanupBatch::default();
        assert!(state.is_empty());

        state.merge(super::DeferredDeleteCleanupWork {
            blobs: vec!["a.blob".into(), "a.blob".into(), "b.blob".into()],
            file_paths: vec![PathBuf::from("file-a"), PathBuf::from("file-a")],
            clear_all_file_thumbs: false,
            removed_links: vec!["https://a.example".into()],
            links_overflowed: false,
            retry_image_deletions: false,
            sync_tray: true,
        });
        assert!(!state.is_empty());
        assert_eq!(state.blobs.len(), 2);
        assert!(!state.blobs_overflowed);
        assert_eq!(state.file_paths.len(), 1);
        assert_eq!(state.removed_links.len(), 1);
        assert!(!state.clear_all_file_thumbs);
        assert!(!state.links_overflowed);
        assert!(state.sync_tray);

        // Overflow file paths collapses into clear_all_file_thumbs and drops the set.
        let many_paths: Vec<PathBuf> = (0..=nami::database::MAX_DELETED_FILE_PATHS)
            .map(|i| PathBuf::from(format!("path-{i}")))
            .collect();
        state.merge(super::DeferredDeleteCleanupWork {
            file_paths: many_paths,
            retry_image_deletions: true,
            ..Default::default()
        });
        assert!(state.clear_all_file_thumbs);
        assert!(state.file_paths.is_empty());
        assert!(state.retry_image_deletions);

        // Explicit clear_all_file_thumbs clears accumulated file_paths immediately.
        let mut explicit_clear = super::DeferredDeleteCleanupBatch::default();
        explicit_clear.merge(super::DeferredDeleteCleanupWork {
            file_paths: vec![PathBuf::from("file-b")],
            ..Default::default()
        });
        explicit_clear.merge(super::DeferredDeleteCleanupWork {
            clear_all_file_thumbs: true,
            ..Default::default()
        });
        assert!(explicit_clear.clear_all_file_thumbs);
        assert!(explicit_clear.file_paths.is_empty());

        // Link count overflow clears removed_links and flips links_overflowed.
        let many_links: Vec<String> = (0..=nami::database::MAX_DELETED_LINKS)
            .map(|i| format!("https://example.com/{i}"))
            .collect();
        state.merge(super::DeferredDeleteCleanupWork {
            removed_links: many_links,
            ..Default::default()
        });
        assert!(state.links_overflowed);
        assert!(state.removed_links.is_empty());
        assert_eq!(state.removed_link_bytes, 0);

        // Link byte budget overflow and direct work.links_overflowed propagation.
        let mut byte_overflow = super::DeferredDeleteCleanupBatch::default();
        let huge_link = format!(
            "https://example.com/{}",
            "x".repeat(nami::database::MAX_DELETED_LINK_BYTES)
        );
        byte_overflow.merge(super::DeferredDeleteCleanupWork {
            removed_links: vec!["https://keep.example".into(), huge_link],
            ..Default::default()
        });
        assert!(byte_overflow.links_overflowed);
        assert!(byte_overflow.removed_links.is_empty());
        assert_eq!(byte_overflow.removed_link_bytes, 0);

        let mut propagated = super::DeferredDeleteCleanupBatch::default();
        propagated.merge(super::DeferredDeleteCleanupWork {
            removed_links: vec!["https://before.example".into()],
            ..Default::default()
        });
        propagated.merge(super::DeferredDeleteCleanupWork {
            links_overflowed: true,
            ..Default::default()
        });
        assert!(propagated.links_overflowed);
        assert!(propagated.removed_links.is_empty());

        // Blob queue stays strictly capped and marks blobs_overflowed.
        let many_blobs: Vec<String> = (0..(super::MAX_DEFERRED_DELETE_BLOBS + 50))
            .map(|i| format!("blob-{i}"))
            .collect();
        state.merge(super::DeferredDeleteCleanupWork {
            blobs: many_blobs,
            ..Default::default()
        });
        assert_eq!(state.blobs.len(), super::MAX_DEFERRED_DELETE_BLOBS);
        assert!(state.blobs_overflowed);
        assert!(state.at_blob_capacity());
    }

    #[test]
    fn deferred_delete_cleanup_debounces_caps_max_delay_and_recovers_from_worker_panic() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            // 1. Debouncing coalesces rapid bursts into a single batch run.
            let cleanup = super::DeferredDeleteCleanup::default();
            let batches = std::sync::Arc::new(std::sync::Mutex::new(Vec::<usize>::new()));
            let quiet = std::time::Duration::from_millis(80);
            let max_delay = std::time::Duration::from_millis(500);
            for idx in 0..4 {
                let recorded = std::sync::Arc::clone(&batches);
                cleanup.enqueue_with_runner(
                    super::DeferredDeleteCleanupWork {
                        blobs: vec![format!("debounced-{idx}.blob")],
                        sync_tray: true,
                        ..Default::default()
                    },
                    quiet,
                    max_delay,
                    move |batch| {
                        let recorded = std::sync::Arc::clone(&recorded);
                        async move {
                            recorded.lock().unwrap().push(batch.blobs.len());
                        }
                    },
                );
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(160)).await;
            assert_eq!(*batches.lock().unwrap(), vec![4]);

            // 2. Max-delay cap flushes a continuous stream without starving.
            let capped = super::DeferredDeleteCleanup::default();
            let cap_runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            for idx in 0..7 {
                let runs = std::sync::Arc::clone(&cap_runs);
                capped.enqueue_with_runner(
                    super::DeferredDeleteCleanupWork {
                        blobs: vec![format!("stream-{idx}.blob")],
                        ..Default::default()
                    },
                    std::time::Duration::from_millis(90),
                    std::time::Duration::from_millis(90),
                    move |_batch| {
                        let runs = std::sync::Arc::clone(&runs);
                        async move {
                            runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }
                    },
                );
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            assert!(
                cap_runs.load(std::sync::atomic::Ordering::SeqCst) >= 1,
                "max_delay must flush continuous stream before quiet window elapses"
            );
            tokio::time::sleep(std::time::Duration::from_millis(140)).await;

            // 3. Worker panic unwinds Drop guard so subsequent enqueues recover cleanly.
            let panic_cleanup = super::DeferredDeleteCleanup::default();
            panic_cleanup.enqueue_with_runner(
                super::DeferredDeleteCleanupWork {
                    sync_tray: true,
                    ..Default::default()
                },
                std::time::Duration::from_millis(10),
                std::time::Duration::from_millis(50),
                |_batch| async {
                    panic!("simulated deferred cleanup panic");
                },
            );
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            assert!(!panic_cleanup.queue.lock().unwrap().worker_running);

            let recovered = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let recovered_flag = std::sync::Arc::clone(&recovered);
            panic_cleanup.enqueue_with_runner(
                super::DeferredDeleteCleanupWork {
                    sync_tray: true,
                    ..Default::default()
                },
                std::time::Duration::from_millis(10),
                std::time::Duration::from_millis(50),
                move |_batch| {
                    let recovered_flag = std::sync::Arc::clone(&recovered_flag);
                    async move {
                        recovered_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                },
            );
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            assert!(recovered.load(std::sync::atomic::Ordering::SeqCst));
        });
    }
}
