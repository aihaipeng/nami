pub mod classify;
pub mod open_target;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

pub const MAX_FILE_COUNT: usize = 4096;
pub const DETAIL_FILES_PAGE_SIZE: usize = 80;
pub const DETAIL_FILES_MAX_PAGE_SIZE: usize = 100;
pub const PREVIEW_FILE_LIMIT: usize = 24;
const PREVIEW_CLASSIFY_STAT_LIMIT: usize = 256;
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_RICH_TEXT_BYTES: usize = MAX_TEXT_BYTES;
pub const EXTERNAL_BLOB_THRESHOLD_BYTES: usize = 100 * 1024;
pub const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_SVG_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_FILE_TEXT_PREVIEW_BYTES: usize = 64 * 1024;
pub const FILE_TEXT_PROBE_BYTES: usize = 4 * 1024;
pub const MAX_LOCAL_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
pub const BYTES_PER_MIB: usize = 1024 * 1024;
pub const BYTES_PER_MB: usize = 1_000_000;
pub const MIN_TEXT_CAPTURE_MB: u32 = 1;
pub const DEFAULT_MAX_TEXT_CAPTURE_MB: u32 = 16;
pub const MAX_TEXT_CAPTURE_MB: u32 = (MAX_TEXT_BYTES / BYTES_PER_MIB) as u32;
pub const MIN_IMAGE_CAPTURE_MB: u32 = 1;
pub const DEFAULT_MAX_IMAGE_CAPTURE_MB: u32 = 64;
pub const MAX_IMAGE_CAPTURE_MB: u32 = (MAX_IMAGE_BYTES / BYTES_PER_MIB) as u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureSizeLimits {
    /// User-configured max size for plain text (skips record) and HTML/RTF (falls back to plain text); `None` = 0 / no custom limit.
    pub max_text_bytes: Option<usize>,
    /// User-configured max size for raw clipboard images (`None` = 0 / no custom limit).
    pub max_image_bytes: Option<usize>,
    /// When true, exceeding built-in hard limits silently skips instead of returning an error.
    pub skip_over_hard_limit: bool,
}

impl CaptureSizeLimits {
    pub const fn unbounded_strict() -> Self {
        Self {
            max_text_bytes: None,
            max_image_bytes: None,
            skip_over_hard_limit: false,
        }
    }

    pub const fn from_mb(max_text_mb: u32, max_image_mb: u32) -> Self {
        Self {
            max_text_bytes: if max_text_mb == 0 {
                None
            } else {
                Some((max_text_mb as usize).saturating_mul(BYTES_PER_MB))
            },
            max_image_bytes: if max_image_mb == 0 {
                None
            } else {
                Some((max_image_mb as usize).saturating_mul(BYTES_PER_MB))
            },
            skip_over_hard_limit: true,
        }
    }

    pub const fn exceeds_text(self, bytes: usize) -> bool {
        match self.max_text_bytes {
            Some(limit) => bytes > limit,
            None => false,
        }
    }

    pub const fn exceeds_image(self, bytes: usize) -> bool {
        match self.max_image_bytes {
            Some(limit) => bytes > limit,
            None => false,
        }
    }
}
pub const MAX_IGNORED_PASTEBOARD_TYPES: usize = 256;
pub const MAX_IGNORED_REGEXPS: usize = 128;
pub const MAX_IGNORED_REGEX_BYTES: usize = 512;
pub const MAX_IGNORED_REGEX_COMPILED_BYTES: usize = 256 * 1024;
pub const UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE: &str = "com.apple.is-remote-clipboard";
pub const DEFAULT_IGNORED_PASTEBOARD_TYPES: [&str; 6] = [
    "Pasteboard generator type",
    "com.agilebits.onepassword",
    "com.typeit4me.clipping",
    "de.petermaurer.TransientPasteboardType",
    "net.antelle.keeweb",
    UNIVERSAL_CLIPBOARD_PASTEBOARD_TYPE,
];

pub fn valid_pasteboard_type(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= 255
        && kind == kind.trim()
        && kind
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_:/ ".contains(&byte))
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

pub fn matches_secret_pattern(text: &str) -> bool {
    use std::sync::OnceLock;
    struct SecretMatcher {
        set: regex::RegexSet,
        patterns: Vec<regex::Regex>,
    }
    static MATCHER: OnceLock<SecretMatcher> = OnceLock::new();
    let matcher = MATCHER.get_or_init(|| {
        let raw = [
            r"-----BEGIN (?:RSA |DSA |EC |OPENSSH |PGP |ENCRYPTED )?PRIVATE KEY-----",
            r"(?:^|[^A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{10,}(?:$|[^A-Za-z0-9_-])",
            r"\b(?:AKIA|ASIA|ABIA|ACCA)[0-9A-Z]{16}\b",
            r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36}\b|\bgithub_pat_[A-Za-z0-9_]{22,}\b",
            r"\bsk-(?:proj-|ant-api\d{2}-|live_|test_)?[A-Za-z0-9_-]{20,}\b",
            r"\bAIza[0-9A-Za-z_-]{35}\b",
            r"\bxox[baprs]-[0-9A-Za-z-]{10,}\b",
            r"\bglpat-[A-Za-z0-9_-]{20,}\b",
            r"\bnpm_[A-Za-z0-9]{36}\b",
            r"\bhf_[A-Za-z0-9]{20,}\b",
        ];
        let set = regex::RegexSet::new(raw).expect("built-in secret regex set must compile");
        let patterns = raw
            .into_iter()
            .map(|pattern| regex::Regex::new(pattern).expect("built-in secret regex must compile"))
            .collect();
        SecretMatcher { set, patterns }
    });
    const CHUNK_SCAN_BYTES: usize = 64 * 1024;
    const CHUNK_OVERLAP_BYTES: usize = 1024;
    if text.len() <= CHUNK_SCAN_BYTES {
        return matcher.set.is_match(text);
    }
    let mut start = 0usize;
    loop {
        let end = floor_char_boundary(text, start.saturating_add(CHUNK_SCAN_BYTES).min(text.len()));
        let chunk = &text[start..end];
        if matcher.set.is_match(chunk) {
            for idx in matcher.set.matches(chunk) {
                let re = &matcher.patterns[idx];
                for m in re.find_iter(chunk) {
                    let touches_left = start > 0 && m.start() == 0;
                    let touches_right = end < text.len() && m.end() == chunk.len();
                    if !touches_left && !touches_right {
                        return true;
                    }
                    let win_start =
                        floor_char_boundary(text, (start + m.start()).saturating_sub(16));
                    let win_end = ceil_char_boundary(
                        text,
                        (start + m.end()).saturating_add(16).min(text.len()),
                    );
                    if re.is_match(&text[win_start..win_end]) {
                        return true;
                    }
                }
            }
        }
        if end >= text.len() {
            break;
        }
        let mut next_start = ceil_char_boundary(text, end.saturating_sub(CHUNK_OVERLAP_BYTES));
        if next_start <= start {
            next_start = ceil_char_boundary(text, start + 1);
        }
        start = next_start;
    }
    false
}

pub fn compile_ignored_regex(pattern: &str) -> Result<regex::Regex, String> {
    if pattern.trim().is_empty() || pattern.len() > MAX_IGNORED_REGEX_BYTES {
        return Err("clipboard_invalid_regex".into());
    }
    regex::RegexBuilder::new(pattern)
        .size_limit(MAX_IGNORED_REGEX_COMPILED_BYTES)
        .build()
        .map_err(|_| "clipboard_invalid_regex".into())
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordingKind {
    Text,
    Image,
    Files,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct RecordingTypes {
    pub text: bool,
    pub image: bool,
    pub files: bool,
}

impl Default for RecordingTypes {
    fn default() -> Self {
        Self {
            text: true,
            image: true,
            files: true,
        }
    }
}

impl RecordingTypes {
    pub fn set(&mut self, kind: RecordingKind, enabled: bool) {
        *match kind {
            RecordingKind::Text => &mut self.text,
            RecordingKind::Image => &mut self.image,
            RecordingKind::Files => &mut self.files,
        } = enabled;
    }

    pub fn any(self) -> bool {
        self.text || self.image || self.files
    }
}

pub const MAX_HISTORY_AGE_DAYS: u32 = 3650;
pub const MAX_HISTORY_STORAGE_MB: u32 = 100_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct HistoryPolicy {
    pub limit: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_storage_mb: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPreview {
    pub count: usize,
    pub token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub categories: Option<[usize; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_bytes: Option<u64>,
}

impl HistoryPolicy {
    pub fn valid(self) -> bool {
        self.limit <= 1_000_000
            && self
                .max_age_days
                .is_none_or(|days| (1..=MAX_HISTORY_AGE_DAYS).contains(&days))
            && self
                .max_storage_mb
                .is_none_or(|mb| (1..=MAX_HISTORY_STORAGE_MB).contains(&mb))
    }

    pub fn max_storage_bytes(self) -> Option<u64> {
        // Decimal MB (10^6) matches HistoryStorageSettings and tray_menu::format_storage_size.
        self.max_storage_mb.map(|mb| u64::from(mb) * 1_000_000)
    }

    pub fn from_store(value: Option<String>) -> Self {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Saved {
            limit: Option<u32>,
            max_age_days: Option<u32>,
            max_storage_mb: Option<u32>,
        }
        value
            .and_then(|value| serde_json::from_str::<Saved>(&value).ok())
            .and_then(|value| {
                value.limit.map(|limit| Self {
                    limit,
                    max_age_days: value
                        .max_age_days
                        .filter(|days| (1..=MAX_HISTORY_AGE_DAYS).contains(days)),
                    max_storage_mb: value
                        .max_storage_mb
                        .filter(|mb| (1..=MAX_HISTORY_STORAGE_MB).contains(mb)),
                })
            })
            .filter(|policy| policy.valid())
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardTextFormatting {
    pub html: Option<Vec<u8>>,
    pub rtf: Option<Vec<u8>>,
}

impl ClipboardTextFormatting {
    pub fn valid(&self) -> bool {
        (self.html.is_some() || self.rtf.is_some())
            && self
                .html
                .iter()
                .chain(&self.rtf)
                .all(|data| !data.is_empty() && data.len() <= MAX_RICH_TEXT_BYTES)
    }

    pub fn fingerprint(&self, text: &str) -> String {
        let mut hash = Sha256::new();
        hash.update(b"rich-text\0");
        for data in [
            text.as_bytes(),
            self.html.as_deref().unwrap_or_default(),
            self.rtf.as_deref().unwrap_or_default(),
        ] {
            hash.update((data.len() as u64).to_be_bytes());
            hash.update(data);
        }
        format!("{:x}", hash.finalize())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardFileRepresentation {
    pub paths: Vec<String>,
    pub image_path: String,
}

pub const MAX_BOOKMARK_GROUPS: usize = 5;
pub const MAX_RECORD_BOOKMARKS: usize = 3;
pub const MAX_BOOKMARK_NAME_CHARS: usize = 24;
pub const BOOKMARK_COLOR_IDS: [&str; 10] = [
    "crimson", "coral", "amber", "emerald", "teal", "azure", "violet", "magenta", "brown", "slate",
];

pub fn normalize_legacy_bookmark_color(color: &str) -> &str {
    match color {
        "olive" => "emerald",
        "indigo" => "azure",
        other => other,
    }
}

pub fn valid_bookmark_color(color: &str) -> bool {
    BOOKMARK_COLOR_IDS.contains(&color)
}

pub fn normalize_bookmark_name(raw: &str) -> Result<String, String> {
    if raw.chars().any(char::is_control) {
        return Err("invalid_argument".into());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("bookmark_name_empty".into());
    }
    if trimmed.chars().count() > MAX_BOOKMARK_NAME_CHARS {
        return Err("invalid_argument".into());
    }
    Ok(trimmed.to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub position: i64,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardRecord {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub date: String,
    pub is_favorite: bool,
    pub is_pinned: bool,
    pub source_app: Option<serde_json::Value>,
    pub image_path: Option<String>,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardCursor {
    pub pinned: bool,
    pub created_at: i64,
    pub sequence: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite_order: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardPageDirection {
    #[default]
    Older,
    Newer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardReorderScope {
    Pinned,
    Favorites,
}

impl ClipboardReorderScope {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "pinned" => Ok(Self::Pinned),
            "favorites" => Ok(Self::Favorites),
            _ => Err("invalid_argument".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardSearchMode {
    Exact,
    Fuzzy,
    Regex,
    #[default]
    Mixed,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClipboardSearchOptions {
    pub mode: ClipboardSearchMode,
    pub body: bool,
    pub note: bool,
    pub image_text: bool,
}

impl Default for ClipboardSearchOptions {
    fn default() -> Self {
        Self {
            mode: ClipboardSearchMode::Mixed,
            body: true,
            note: true,
            image_text: true,
        }
    }
}

impl ClipboardSearchOptions {
    pub fn has_scope(self) -> bool {
        self.body || self.note || self.image_text
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardSummary {
    pub title: String,
    pub id: String,
    pub kind: String,
    /// Detected mutually-exclusive subtype for `kind = "text"` (`link` / `email` / `color`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_subtype: Option<String>,
    pub text: String,
    pub date: String,
    pub is_favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmark_ids: Vec<String>,
    pub is_pinned: bool,
    pub source_app_id: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub image_text_match: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_file_paths: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_rich_text: bool,
    /// Image OCR finished and stored an empty original. Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub image_text_empty: bool,
    /// Single non-directory image file record (`kind = "files"`). Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_image_file: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardPage {
    pub records: Vec<ClipboardSummary>,
    pub sources: std::collections::BTreeMap<i64, serde_json::Value>,
    pub cursor: Option<ClipboardCursor>,
    pub has_more: bool,
    pub total_records: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardKeysetPage {
    #[serde(flatten)]
    pub page: ClipboardPage,
    /// First displayed non-pinned row; pass to `newer` to prepend its neighbors.
    pub first_ordinary_cursor: Option<ClipboardCursor>,
    /// Last displayed non-pinned row; pass to `older` to append its neighbors.
    pub last_ordinary_cursor: Option<ClipboardCursor>,
    /// Resolved non-pinned row offset when queried via `ordinary_offset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinary_offset: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardQueryResult<P = ClipboardPage> {
    pub page: P,
    pub alternate: Option<P>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardDetail {
    pub title: String,
    pub text: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_subtype: Option<String>,
    pub id: String,
    pub date: String,
    pub is_favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmark_ids: Vec<String>,
    pub is_pinned: bool,
    pub source_app: Option<serde_json::Value>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_palette: Option<Vec<String>>,
    pub character_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_index_status: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocr_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_target_kind: Option<Option<&'static str>>,
    pub files: Vec<FileEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files_total_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_existing_file: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_image_file: bool,
    #[serde(skip)]
    pub image_path: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntriesPage {
    pub entries: Vec<FileEntry>,
    pub total_count: usize,
    pub has_more: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub exists: bool,
    pub is_dir: bool,
    pub is_image: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previewable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_previewable: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub access_denied: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<u64>,
    pub icon_data_url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesPreviewIcon {
    pub is_dir: bool,
    pub exists: bool,
    pub icon_data_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIconTarget {
    pub path: String,
    pub exists: bool,
    pub is_dir: bool,
    pub extension_only: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesPreviewSummary {
    pub entries: Vec<FileEntry>,
    pub total_count: usize,
    pub has_files: bool,
    pub has_folders: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack_icons: Vec<FilesPreviewIcon>,
}

pub fn detect_directory_paths(paths: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut dirs = Vec::new();
    for path in paths {
        let file = Path::new(path);
        if open_target::is_safe_local_file_path(file)
            && !seen.contains(path.as_str())
            && std::fs::metadata(file).is_ok_and(|meta| meta.is_dir())
        {
            seen.insert(path.as_str());
            dirs.push(path.clone());
        }
    }
    dirs
}

pub fn merge_observed_directory_paths(
    saved: &[String],
    entries: &[FileEntry],
) -> Option<Vec<String>> {
    let mut seen = std::collections::HashSet::with_capacity(saved.len());
    let mut updated = Vec::with_capacity(saved.len());
    for path in saved {
        if seen.insert(path.as_str()) {
            updated.push(path.clone());
        }
    }
    let mut non_dirs = std::collections::HashSet::new();
    for entry in entries {
        if !entry.exists {
            continue;
        }
        if entry.is_dir {
            if seen.insert(entry.path.as_str()) {
                updated.push(entry.path.clone());
            }
        } else {
            non_dirs.insert(entry.path.as_str());
        }
    }
    if !non_dirs.is_empty() {
        updated.retain(|existing| !non_dirs.contains(existing.as_str()));
    }
    (updated != saved).then_some(updated)
}

pub fn file_preview_summary(text: &str) -> Result<FilesPreviewSummary, String> {
    file_preview_summary_with_dirs(text, &[])
}

pub fn file_preview_summary_with_dirs(
    text: &str,
    known_dirs: &[String],
) -> Result<FilesPreviewSummary, String> {
    file_preview_summary_with_targets(text, known_dirs).map(|(summary, _)| summary)
}

pub fn file_preview_summary_with_targets(
    text: &str,
    known_dirs: &[String],
) -> Result<(FilesPreviewSummary, Vec<FileIconTarget>), String> {
    file_preview_summary_with_options(text, known_dirs, true)
}

pub fn file_preview_summary_with_options(
    text: &str,
    known_dirs: &[String],
    image_file_preview: bool,
) -> Result<(FilesPreviewSummary, Vec<FileIconTarget>), String> {
    file_preview_summary_with_options_and_meta(text, known_dirs, image_file_preview)
        .map(|(summary, targets, _)| (summary, targets))
}

pub fn file_preview_summary_with_options_and_meta(
    text: &str,
    known_dirs: &[String],
    image_file_preview: bool,
) -> Result<
    (
        FilesPreviewSummary,
        Vec<FileIconTarget>,
        Option<std::fs::Metadata>,
    ),
    String,
> {
    let paths: Vec<String> = serde_json::from_str(text).map_err(|_| "storage_corrupt")?;
    if paths.is_empty() || paths.len() > MAX_FILE_COUNT {
        return Err("storage_corrupt".into());
    }
    for path in &paths {
        let file = Path::new(path);
        if !file.is_absolute() || path.contains('\0') {
            return Err("storage_corrupt".into());
        }
    }
    let known_dir_set: HashSet<&str> = known_dirs.iter().map(String::as_str).collect();
    let total_count = paths.len();
    let preview_len = total_count.min(PREVIEW_FILE_LIMIT);
    let mut entries = Vec::with_capacity(preview_len);
    let mut has_files = false;
    let mut has_folders = false;
    let mut single_meta: Option<std::fs::Metadata> = None;

    for (idx, path) in paths.iter().take(preview_len).enumerate() {
        let (entry, meta) = build_file_entry_with_meta(path.clone(), &known_dir_set)?;
        if total_count == 1 && idx == 0 {
            single_meta = meta;
        }
        if entry.is_dir {
            has_folders = true;
        } else {
            has_files = true;
        }
        entries.push(entry);
    }

    if total_count > preview_len && !(has_files && has_folders) {
        let rest = &paths[preview_len..];
        let mut probed: [Option<usize>; 2] = [None, None];
        let mut probe_count = 0usize;
        let inspect = |path: &str| {
            let file = Path::new(path);
            let metadata = open_target::is_safe_local_file_path(file)
                .then(|| std::fs::metadata(file).ok())
                .flatten();
            metadata.map_or_else(|| known_dir_set.contains(path), |meta| meta.is_dir())
        };
        let mark_probed = |is_dir: bool, files: &mut bool, folders: &mut bool| {
            *folders |= is_dir;
            *files |= !is_dir;
        };

        if !has_folders {
            if let Some((idx, path)) = rest
                .iter()
                .enumerate()
                .find(|(_, path)| known_dir_set.contains(path.as_str()))
            {
                probed[probe_count] = Some(idx);
                probe_count += 1;
                mark_probed(inspect(path), &mut has_files, &mut has_folders);
            }
        }
        if !has_files {
            if let Some((idx, path)) = rest.iter().enumerate().find(|(idx, path)| {
                !probed[..probe_count].contains(&Some(*idx))
                    && !known_dir_set.contains(path.as_str())
            }) {
                probed[probe_count] = Some(idx);
                probe_count += 1;
                mark_probed(inspect(path), &mut has_files, &mut has_folders);
            }
        }

        if !(has_files && has_folders) {
            let mut stats = 0usize;
            for (idx, path) in rest.iter().enumerate() {
                if probed[..probe_count].contains(&Some(idx)) {
                    continue;
                }
                if stats >= PREVIEW_CLASSIFY_STAT_LIMIT {
                    break;
                }
                stats += 1;
                mark_probed(inspect(path), &mut has_files, &mut has_folders);
                if has_files && has_folders {
                    break;
                }
            }
        }
    }

    let mut stack_targets = Vec::with_capacity(1);
    if total_count == 1 {
        let single = &entries[0];
        let single_previewable_image = image_file_preview
            && single.exists
            && !single.is_dir
            && single.is_image
            && single.previewable != Some(false);
        if !single_previewable_image {
            stack_targets.push(FileIconTarget {
                path: single.path.clone(),
                exists: single.exists,
                is_dir: single.is_dir,
                extension_only: !image_file_preview && single.is_image && !single.is_dir,
            });
        }
    }

    Ok((
        FilesPreviewSummary {
            entries,
            total_count,
            has_files,
            has_folders,
            stack_icons: Vec::new(),
        },
        stack_targets,
        single_meta,
    ))
}

pub fn file_entries(text: &str) -> Result<Vec<FileEntry>, String> {
    file_entries_with_dirs(text, &[])
}

pub fn file_entries_with_dirs(text: &str, known_dirs: &[String]) -> Result<Vec<FileEntry>, String> {
    file_entries_with_limit(text, 3, known_dirs)
}

pub fn all_file_entries(text: &str) -> Result<Vec<FileEntry>, String> {
    all_file_entries_with_dirs(text, &[])
}

pub fn all_file_entries_with_dirs(
    text: &str,
    known_dirs: &[String],
) -> Result<Vec<FileEntry>, String> {
    file_entries_with_limit(text, MAX_FILE_COUNT, known_dirs)
}

pub fn file_entries_from_paths(paths: Vec<String>) -> Result<Vec<FileEntry>, String> {
    file_entries_from_paths_with_limit(paths, MAX_FILE_COUNT, &[])
}

pub fn parse_file_paths(text: &str) -> Result<Vec<String>, String> {
    let paths: Vec<String> = serde_json::from_str(text).map_err(|_| "storage_corrupt")?;
    validate_file_paths(&paths)?;
    Ok(paths)
}

fn validate_file_paths(paths: &[String]) -> Result<(), String> {
    if paths.is_empty() || paths.len() > MAX_FILE_COUNT {
        return Err("storage_corrupt".into());
    }
    for path in paths {
        if path.contains('\0') || !Path::new(path).is_absolute() {
            return Err("storage_corrupt".into());
        }
    }
    Ok(())
}

pub fn file_entries_page_with_dirs(
    text: &str,
    offset: usize,
    limit: usize,
    known_dirs: &[String],
) -> Result<FileEntriesPage, String> {
    let paths = parse_file_paths(text)?;
    file_entries_page_from_paths(&paths, offset, limit, known_dirs)
}

pub fn file_entries_page_from_paths(
    paths: &[String],
    offset: usize,
    limit: usize,
    known_dirs: &[String],
) -> Result<FileEntriesPage, String> {
    file_entries_page_from_paths_with_meta(paths, offset, limit, known_dirs).map(|(page, _)| page)
}

pub fn file_entries_page_from_paths_with_meta(
    paths: &[String],
    offset: usize,
    limit: usize,
    known_dirs: &[String],
) -> Result<(FileEntriesPage, Vec<Option<std::fs::Metadata>>), String> {
    validate_file_paths(paths)?;
    let total_count = paths.len();
    let bounded_limit = limit.clamp(1, DETAIL_FILES_MAX_PAGE_SIZE);
    let start = offset.min(total_count);
    let end = start.saturating_add(bounded_limit).min(total_count);
    let known_dir_set: HashSet<&str> = known_dirs.iter().map(String::as_str).collect();
    let capacity = end.saturating_sub(start);
    let mut entries = Vec::with_capacity(capacity);
    let mut metas = Vec::with_capacity(capacity);
    for path in &paths[start..end] {
        let (entry, meta) = build_file_entry_with_meta(path.clone(), &known_dir_set)?;
        entries.push(entry);
        metas.push(meta);
    }
    Ok((
        FileEntriesPage {
            entries,
            total_count,
            has_more: end < total_count,
        },
        metas,
    ))
}

/// Early-stopping existence probe for paths beyond the initial detail page,
/// bounded by probe count and elapsed wall time so unmounted paths cannot stall detail load.
pub fn any_existing_file_after(paths: &[String], start_index: usize) -> bool {
    const MAX_TAIL_EXISTENCE_PROBES: usize = 256;
    const MAX_TAIL_EXISTENCE_BUDGET: std::time::Duration = std::time::Duration::from_millis(100);
    let started = std::time::Instant::now();
    for path in paths
        .iter()
        .skip(start_index)
        .take(MAX_TAIL_EXISTENCE_PROBES)
    {
        if started.elapsed() >= MAX_TAIL_EXISTENCE_BUDGET {
            break;
        }
        let file = Path::new(path);
        if open_target::is_safe_local_file_path(file)
            && probe_local_path_availability(file).is_accessible()
        {
            return true;
        }
    }
    false
}

fn file_entries_with_limit(
    text: &str,
    limit: usize,
    known_dirs: &[String],
) -> Result<Vec<FileEntry>, String> {
    let paths: Vec<String> = serde_json::from_str(text).map_err(|_| "storage_corrupt")?;
    file_entries_from_paths_with_limit(paths, limit, known_dirs)
}

pub const RASTER_IMAGE_FILE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "ico", "heic", "heif", "avif",
    "apng", "icns", "jp2", "jxl",
];

pub fn is_svg_extension(extension: &str) -> bool {
    extension.eq_ignore_ascii_case("svg")
}

pub fn is_raster_image_extension(extension: &str) -> bool {
    RASTER_IMAGE_FILE_EXTENSIONS
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
}

pub fn is_image_file_extension(extension: &str) -> bool {
    is_raster_image_extension(extension) || is_svg_extension(extension)
}

pub fn is_svg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(is_svg_extension)
}

pub fn is_raster_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(is_raster_image_extension)
}

pub fn is_image_file_path(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(is_image_file_extension)
}

fn single_image_file_path_matching<'a>(
    paths: &'a [String],
    directory_paths: &[String],
    matches_ext: impl FnOnce(&Path) -> bool,
) -> Option<&'a Path> {
    let [single] = paths else {
        return None;
    };
    let file = Path::new(single);
    (file.is_absolute()
        && !single.contains('\0')
        && !directory_paths.iter().any(|dir| dir == single)
        && matches_ext(file))
    .then_some(file)
}

/// Returns true when a `kind = "files"` record represents a single non-directory image file.
pub fn is_single_image_file_paths(paths: &[String], directory_paths: &[String]) -> bool {
    single_image_file_path_matching(paths, directory_paths, is_image_file_path).is_some()
}

/// Returns true when a `kind = "files"` record represents a single non-directory raster image file (excluding `.svg`).
pub fn is_single_raster_image_file_paths(paths: &[String], directory_paths: &[String]) -> bool {
    single_image_file_path_matching(paths, directory_paths, is_raster_image_path).is_some()
}

/// Parses a `kind = "files"` record's stored JSON paths and returns the single raster image file path when eligible.
pub fn single_raster_image_file_path_with_dirs(
    text: &str,
    directory_paths: &[String],
) -> Option<PathBuf> {
    if text.len() > MAX_TEXT_BYTES || text.is_empty() {
        return None;
    }
    let paths = serde_json::from_str::<Vec<String>>(text).ok()?;
    single_image_file_path_matching(&paths, directory_paths, is_raster_image_path)
        .map(Path::to_path_buf)
}

/// Parses a `kind = "files"` record's stored JSON paths and optional directory paths to
/// determine whether it represents a single non-directory image file.
pub fn is_single_image_file_record(text: &str, directory_paths_json: Option<&str>) -> bool {
    if text.len() > MAX_TEXT_BYTES || text.is_empty() {
        return false;
    }
    let Ok(paths) = serde_json::from_str::<Vec<String>>(text) else {
        return false;
    };
    let dirs = directory_paths_json
        .filter(|raw| raw.len() <= MAX_TEXT_BYTES)
        .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
        .unwrap_or_default();
    is_single_image_file_paths(&paths, &dirs)
}

pub fn file_mtime_ms(metadata: &std::fs::Metadata) -> Option<u64> {
    let modified = metadata.modified().ok()?;
    let duration = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    u64::try_from(duration.as_millis()).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalPathAvailability {
    Exists,
    Missing,
    AccessDenied,
}

impl LocalPathAvailability {
    pub fn is_accessible(self) -> bool {
        matches!(self, Self::Exists)
    }
}

fn is_open_permission_denied(path: &Path, metadata: &std::fs::Metadata) -> bool {
    if metadata.is_file() {
        if is_dataless_file(metadata) {
            return false;
        }
        matches!(
            std::fs::File::open(path),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
        )
    } else if metadata.is_dir() {
        matches!(
            std::fs::read_dir(path),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
        )
    } else {
        false
    }
}

pub fn probe_local_path_availability(path: &Path) -> LocalPathAvailability {
    if !open_target::is_safe_local_file_path(path) {
        return LocalPathAvailability::Missing;
    }
    match std::fs::metadata(path) {
        Ok(metadata) => {
            if is_open_permission_denied(path, &metadata) {
                LocalPathAvailability::AccessDenied
            } else {
                LocalPathAvailability::Exists
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            LocalPathAvailability::AccessDenied
        }
        Err(_) => LocalPathAvailability::Missing,
    }
}

pub fn retain_accessible_paths<T>(
    items: Vec<T>,
    mut as_path: impl FnMut(&T) -> &Path,
) -> Result<(Vec<T>, bool), &'static str> {
    let total = items.len();
    let mut kept = Vec::with_capacity(total);
    let mut saw_denied = false;
    for item in items {
        match probe_local_path_availability(as_path(&item)) {
            LocalPathAvailability::Exists => kept.push(item),
            LocalPathAvailability::AccessDenied => saw_denied = true,
            LocalPathAvailability::Missing => {}
        }
    }
    if kept.is_empty() {
        return Err(if saw_denied {
            "clipboard_file_denied"
        } else {
            "clipboard_file_missing"
        });
    }
    let skipped = kept.len() < total;
    Ok((kept, skipped))
}

pub fn map_local_file_io_error(error: &std::io::Error) -> &'static str {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        "clipboard_file_denied"
    } else {
        "clipboard_file_missing"
    }
}

/// Returns the browser-renderable MIME type for a verified raster image header.
/// Formats like TIFF/HEIC return `None` because Chromium/WebView2 cannot render them natively
/// without OS transcoding (handled on macOS via ImageIO).
pub fn detect_web_raster_mime(bytes: &[u8]) -> Option<&'static str> {
    match detect_raster_image_extension(bytes)? {
        "png" => Some("image/png"),
        "jpg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

/// Validates that a bounded UTF-8 byte buffer starts with an `<svg ...>` root element
/// (skipping BOM, whitespace, XML declarations, DOCTYPE, and XML comments).
pub fn is_likely_svg(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.contains(&0) {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    for _ in 0..16 {
        if let Some(after) = rest.strip_prefix("<?xml") {
            let Some(end) = after.find("?>") else {
                return false;
            };
            rest = after[end + 2..].trim_start();
        } else if rest.len() >= 9 && rest[..9].eq_ignore_ascii_case("<!doctype") {
            let Some(end) = rest.find('>') else {
                return false;
            };
            rest = rest[end + 1..].trim_start();
        } else if let Some(after) = rest.strip_prefix("<!--") {
            let Some(end) = after.find("-->") else {
                return false;
            };
            rest = after[end + 3..].trim_start();
        } else {
            break;
        }
    }
    if rest.len() < 5 || !rest[..4].eq_ignore_ascii_case("<svg") {
        return false;
    }
    matches!(
        rest.as_bytes()[4],
        b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/'
    )
}

#[cfg(all(test, unix))]
fn build_file_entry(path: String, known_dir_set: &HashSet<&str>) -> Result<FileEntry, String> {
    build_file_entry_with_meta(path, known_dir_set).map(|(entry, _)| entry)
}

fn build_file_entry_with_meta(
    path: String,
    known_dir_set: &HashSet<&str>,
) -> Result<(FileEntry, Option<std::fs::Metadata>), String> {
    let file = Path::new(&path);
    if !file.is_absolute() || path.contains('\0') {
        return Err("storage_corrupt".into());
    }
    let (metadata, access_denied) = if open_target::is_safe_local_file_path(file) {
        match std::fs::metadata(file) {
            Ok(meta) => {
                let denied = is_open_permission_denied(file, &meta);
                (Some(meta), denied)
            }
            Err(err) => (None, err.kind() == std::io::ErrorKind::PermissionDenied),
        }
    } else {
        (None, false)
    };
    let exists = metadata.is_some() && !access_denied;
    let is_dir = match &metadata {
        Some(value) => value.is_dir(),
        None => known_dir_set.contains(path.as_str()),
    };
    let is_image = !is_dir && is_image_file_path(file);
    let mtime_ms = if exists {
        metadata
            .as_ref()
            .filter(|meta| meta.is_file())
            .and_then(file_mtime_ms)
    } else {
        None
    };
    Ok((
        FileEntry {
            name: file
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or(&path)
                .to_owned(),
            path,
            exists,
            is_dir,
            is_image,
            previewable: None,
            text_previewable: None,
            access_denied,
            mtime_ms,
            icon_data_url: None,
        },
        metadata,
    ))
}

fn file_entries_from_paths_with_limit(
    paths: Vec<String>,
    limit: usize,
    known_dirs: &[String],
) -> Result<Vec<FileEntry>, String> {
    if paths.is_empty() || paths.len() > MAX_FILE_COUNT {
        return Err("storage_corrupt".into());
    }
    let known_dir_set: HashSet<&str> = known_dirs.iter().map(String::as_str).collect();
    paths
        .into_iter()
        .take(limit)
        .map(|path| build_file_entry_with_meta(path, &known_dir_set).map(|(entry, _)| entry))
        .collect()
}

fn validate_local_preview_metadata(
    is_file: bool,
    is_dataless: bool,
    len: u64,
    limit: u64,
) -> Result<(), &'static str> {
    if !is_file {
        return Err("invalid_argument");
    }
    if is_dataless {
        return Err("clipboard_file_unavailable");
    }
    if len > limit {
        return Err("clipboard_image_limit");
    }
    Ok(())
}

fn open_bounded_local_file(
    path: &Path,
    max_bytes: usize,
) -> Result<(File, std::fs::Metadata), String> {
    if !open_target::is_safe_local_file_path(path) {
        return Err("invalid_argument".into());
    }
    let limit = max_bytes.min(MAX_IMAGE_BYTES) as u64;
    let metadata = std::fs::metadata(path).map_err(|err| map_local_file_io_error(&err))?;
    validate_local_preview_metadata(
        metadata.is_file(),
        is_dataless_file(&metadata),
        metadata.len(),
        limit,
    )?;
    let file = File::open(path).map_err(|err| map_local_file_io_error(&err).to_owned())?;
    Ok((file, metadata))
}

pub fn open_file_preview(path: &Path) -> Result<File, String> {
    let (file, _) = open_bounded_local_file(path, MAX_IMAGE_BYTES)?;
    Ok(file)
}

pub fn read_file_preview(path: &Path) -> Result<Vec<u8>, String> {
    read_file_preview_bounded(path, MAX_IMAGE_BYTES)
}

pub fn read_file_preview_bounded(path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let limit = max_bytes.min(MAX_IMAGE_BYTES);
    let (file, metadata) = open_bounded_local_file(path, limit)?;
    let mut bytes = Vec::with_capacity((metadata.len() as usize).min(limit));
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| map_local_file_io_error(&err))?;
    if bytes.len() > limit {
        return Err("clipboard_image_limit".into());
    }
    Ok(bytes)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTextPreview {
    pub text: String,
    pub is_code: bool,
    pub truncated: bool,
}

#[cfg(target_os = "macos")]
pub fn is_dataless_file(metadata: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    metadata.st_flags() & SF_DATALESS != 0
}

#[cfg(target_os = "windows")]
pub fn is_dataless_file(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    is_windows_dataless_attributes(metadata.file_attributes())
}

#[cfg(target_os = "windows")]
fn is_windows_dataless_attributes(attrs: u32) -> bool {
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const MASK: u32 = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    attrs & MASK != 0
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn is_dataless_file(_metadata: &std::fs::Metadata) -> bool {
    false
}

pub fn is_known_binary_preview_extension(path: &Path) -> bool {
    if let Some(name) = path.file_name().and_then(|value| value.to_str()) {
        if name.eq_ignore_ascii_case(".DS_Store") || name.eq_ignore_ascii_case("Thumbs.db") {
            return true;
        }
    }
    let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "pdf"
            | "zip"
            | "tar"
            | "gz"
            | "tgz"
            | "bz2"
            | "xz"
            | "zst"
            | "7z"
            | "rar"
            | "dmg"
            | "pkg"
            | "iso"
            | "img"
            | "app"
            | "exe"
            | "msi"
            | "dll"
            | "so"
            | "dylib"
            | "a"
            | "o"
            | "obj"
            | "lib"
            | "wasm"
            | "class"
            | "jar"
            | "pyc"
            | "pyo"
            | "db"
            | "db-shm"
            | "db-wal"
            | "sqlite"
            | "sqlite3"
            | "sqlite-shm"
            | "sqlite-wal"
            | "trace"
            | "tvdb"
            | "mp3"
            | "wav"
            | "flac"
            | "aac"
            | "m4a"
            | "ogg"
            | "opus"
            | "wma"
            | "aiff"
            | "mp4"
            | "m4v"
            | "mov"
            | "mkv"
            | "avi"
            | "webm"
            | "wmv"
            | "flv"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "pages"
            | "numbers"
            | "key"
            | "epub"
            | "psd"
            | "ai"
            | "sketch"
            | "fig"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
            | "icns"
            | "ico"
            | "cur"
            | "parquet"
            | "arrow"
            | "bin"
    )
}

pub fn is_code_preview_file_path(path: &Path) -> bool {
    if let Some(name) = path.file_name().and_then(|value| value.to_str()) {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "makefile"
                | "gnumakefile"
                | "dockerfile"
                | "containerfile"
                | "procfile"
                | "justfile"
                | "vagrantfile"
                | "gemfile"
                | "rakefile"
                | "podfile"
                | "brewfile"
                | "cmakelists.txt"
                | ".env"
                | ".gitignore"
                | ".gitattributes"
                | ".gitmodules"
                | ".dockerignore"
                | ".editorconfig"
                | ".bashrc"
                | ".zshrc"
                | ".profile"
                | ".zprofile"
                | ".npmrc"
                | ".yarnrc"
        ) || lower.starts_with(".env.")
        {
            return true;
        }
    }
    let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "ts"
            | "tsx"
            | "mts"
            | "cts"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "html"
            | "htm"
            | "xhtml"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "json"
            | "jsonc"
            | "json5"
            | "jsonl"
            | "ndjson"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "plist"
            | "ini"
            | "conf"
            | "cfg"
            | "env"
            | "properties"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "bat"
            | "cmd"
            | "py"
            | "pyi"
            | "rb"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "m"
            | "mm"
            | "cs"
            | "php"
            | "lua"
            | "pl"
            | "r"
            | "scala"
            | "zig"
            | "ex"
            | "exs"
            | "erl"
            | "hs"
            | "ml"
            | "dart"
            | "vue"
            | "svelte"
            | "astro"
            | "sql"
            | "graphql"
            | "gql"
            | "proto"
            | "tf"
            | "hcl"
            | "dockerfile"
            | "makefile"
            | "cmake"
            | "gradle"
            | "nix"
            | "log"
            | "csv"
            | "tsv"
            | "diff"
            | "patch"
            | "lock"
            | "gitignore"
            | "gitattributes"
            | "editorconfig"
            | "npmrc"
            | "nvmrc"
            | "prettierrc"
            | "eslintrc"
            | "babelrc"
    )
}

fn is_disallowed_control_byte(byte: u8) -> bool {
    (byte < 0x20 && !matches!(byte, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B)) || byte == 0x7F
}

fn is_disallowed_control_char(ch: char) -> bool {
    let code = ch as u32;
    (code < 0x20 && !matches!(ch, '\t' | '\n' | '\r' | '\x0C' | '\x1B'))
        || (0x7F..=0x9F).contains(&code)
}

fn has_excessive_control_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let mut bad = 0usize;
    for &byte in bytes {
        if byte == 0 {
            return true;
        }
        if is_disallowed_control_byte(byte) {
            bad += 1;
        }
    }
    bad.saturating_mul(50) > bytes.len()
}

fn has_excessive_control_chars(text: &str) -> bool {
    let mut total = 0usize;
    let mut bad = 0usize;
    for ch in text.chars() {
        if ch == '\0' {
            return true;
        }
        total += 1;
        if is_disallowed_control_char(ch) {
            bad += 1;
        }
    }
    total == 0 || bad.saturating_mul(50) > total
}

fn decode_utf8_prefix(bytes: &[u8], allow_trailing_incomplete: bool) -> Option<&str> {
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(body) {
        Ok(text) => Some(text),
        Err(err) if allow_trailing_incomplete && err.error_len().is_none() => {
            std::str::from_utf8(&body[..err.valid_up_to()]).ok()
        }
        Err(_) => None,
    }
}

fn decode_utf16_bom(bytes: &[u8], allow_trailing_incomplete: bool) -> Option<String> {
    let (encoding, rest) = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        // Reject UTF-32 LE BOM (`FF FE 00 00`).
        if rest.starts_with(&[0x00, 0x00]) {
            return None;
        }
        (encoding_rs::UTF_16LE, rest)
    } else {
        let rest = bytes.strip_prefix(&[0xFE, 0xFF])?;
        (encoding_rs::UTF_16BE, rest)
    };
    let mut even_len = rest.len() & !1;
    if even_len == 0 {
        return None;
    }
    if allow_trailing_incomplete && even_len >= 2 {
        let last = if encoding == encoding_rs::UTF_16LE {
            u16::from_le_bytes([rest[even_len - 2], rest[even_len - 1]])
        } else {
            u16::from_be_bytes([rest[even_len - 2], rest[even_len - 1]])
        };
        if (0xD800..=0xDBFF).contains(&last) {
            even_len -= 2;
        }
    }
    if even_len == 0 {
        return None;
    }
    let decoded =
        encoding.decode_without_bom_handling_and_without_replacement(&rest[..even_len])?;
    if has_excessive_control_chars(&decoded) {
        return None;
    }
    Some(decoded.into_owned())
}

fn decode_gb18030_prefix(bytes: &[u8], allow_trailing_incomplete: bool) -> Option<String> {
    if has_excessive_control_bytes(bytes) {
        return None;
    }
    let max_trim = if allow_trailing_incomplete {
        bytes.len().min(3)
    } else {
        0
    };
    for trim in 0..=max_trim {
        let end = bytes.len() - trim;
        if end == 0 {
            break;
        }
        if let Some(decoded) =
            encoding_rs::GB18030.decode_without_bom_handling_and_without_replacement(&bytes[..end])
        {
            if !has_excessive_control_chars(&decoded) {
                return Some(decoded.into_owned());
            }
            return None;
        }
    }
    None
}

fn normalize_preview_text(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\u{FFFC}' => {}
            other => out.push(other),
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

pub fn looks_like_text_bytes(bytes: &[u8], truncated: bool) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return decode_utf16_bom(bytes, truncated)
            .and_then(|value| normalize_preview_text(&value))
            .is_some();
    }
    if has_excessive_control_bytes(bytes) {
        return false;
    }
    if let Some(utf8) = decode_utf8_prefix(bytes, truncated) {
        return !utf8.is_empty() && !has_excessive_control_chars(utf8);
    }
    decode_gb18030_prefix(bytes, truncated)
        .and_then(|value| normalize_preview_text(&value))
        .is_some()
}

pub fn decode_bounded_preview_text(bytes: &[u8], truncated: bool) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let decoded = decode_utf16_bom(bytes, truncated)?;
        return normalize_preview_text(&decoded);
    }
    if has_excessive_control_bytes(bytes) {
        return None;
    }
    if let Some(utf8) = decode_utf8_prefix(bytes, truncated) {
        if has_excessive_control_chars(utf8) {
            return None;
        }
        return normalize_preview_text(utf8);
    }
    let decoded = decode_gb18030_prefix(bytes, truncated)?;
    normalize_preview_text(&decoded)
}

pub fn fingerprint(kind: &str, bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(kind.as_bytes());
    hash.update([0]);
    hash.update(bytes);
    format!("{:x}", hash.finalize())
}

pub const SUPPORTED_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "tiff", "jpg", "webp", "gif", "bmp", "ico", "heic", "avif",
];

pub fn is_supported_image_extension(extension: &str) -> bool {
    SUPPORTED_IMAGE_EXTENSIONS.contains(&extension)
}

fn is_valid_bmp_header(bytes: &[u8]) -> bool {
    if bytes.len() < 18 || !bytes.starts_with(b"BM") {
        return false;
    }
    if bytes[6..10] != [0, 0, 0, 0] {
        return false;
    }
    let pixel_offset = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]);
    let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    matches!(dib_size, 12 | 40 | 52 | 56 | 108 | 124) && pixel_offset >= 14 + dib_size
}

fn detect_isobmff_image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    match &bytes[8..12] {
        b"avif" | b"avis" => Some("avif"),
        b"heic" | b"heix" | b"hevc" | b"hevx" => Some("heic"),
        b"mif1" | b"msf1" => {
            // Generic HEIF container: scan compatible brands inside the ftyp box (offset 16..,
            // 4-byte steps, capped at 64 bytes) to distinguish AVIF from HEIC.
            let declared_box_len =
                u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
            let scan_end = if declared_box_len >= 16 {
                declared_box_len.min(bytes.len()).min(64)
            } else {
                bytes.len().min(64)
            };
            let mut offset = 16;
            while offset + 4 <= scan_end {
                if matches!(&bytes[offset..offset + 4], b"avif" | b"avis") {
                    return Some("avif");
                }
                offset += 4;
            }
            Some("heic")
        }
        _ => None,
    }
}

pub fn detect_raster_image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some("tiff")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if is_valid_bmp_header(bytes) {
        Some("bmp")
    } else if bytes.starts_with(b"\0\0\x01\0") {
        Some("ico")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        detect_isobmff_image_extension(bytes)
    }
}

pub fn image_extension_from_path(relative: &str) -> Option<&'static str> {
    if !valid_image_name(relative) {
        return None;
    }
    let (_, extension) = relative.rsplit_once('.')?;
    SUPPORTED_IMAGE_EXTENSIONS
        .iter()
        .copied()
        .find(|candidate| *candidate == extension)
}

pub fn valid_image_name(relative: &str) -> bool {
    let parts: Vec<_> = relative.split('/').collect();
    if parts.len() != 3 || parts[0] != "origin" || parts[1].len() != 2 {
        return false;
    }
    let Some((hash, extension)) = parts[2].rsplit_once('.') else {
        return false;
    };
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        && &hash[..2] == parts[1]
        && is_supported_image_extension(extension)
}

fn reject_symlinks(root: &Path, relative: &str) -> Result<(), String> {
    let mut path = root.to_path_buf();
    for component in std::iter::once("").chain(relative.split('/')) {
        path.push(component);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("storage_path".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("storage_unavailable".into()),
        }
    }
    Ok(())
}

pub fn store_image(root: &Path, bytes: &[u8], extension: &str) -> Result<String, String> {
    store_image_with_status(root, bytes, extension).map(|(path, _)| path)
}

const EXISTING_FILE_EDGE_VERIFY_BYTES: usize = 4 * 1024;

/// Fast integrity pre-check when a content-addressed SHA-256 file already exists on disk.
/// Verifies symlink safety, regular file type, exact byte length, and full bytes (<= 8 KiB)
/// or both 4 KiB head/tail slices (> 8 KiB) without reading and re-hashing tens of MiB.
/// Full SHA-256 verification remains enforced on all read paths (`open_verified_image`,
/// `read_image`, `read_blob`).
fn verify_existing_hashed_file(
    root: &Path,
    relative: &str,
    expected: &[u8],
    max_bytes: usize,
) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom};

    reject_symlinks(root, relative)?;
    let path = root.join(relative);
    let metadata = std::fs::metadata(&path).map_err(|_| "storage_corrupt")?;
    if !metadata.is_file()
        || metadata.len() > max_bytes as u64
        || metadata.len() != expected.len() as u64
    {
        return Err("storage_corrupt".into());
    }
    let mut file = File::open(&path).map_err(|_| "storage_unavailable")?;
    if expected.len() <= EXISTING_FILE_EDGE_VERIFY_BYTES * 2 {
        let mut actual = vec![0u8; expected.len()];
        file.read_exact(&mut actual)
            .map_err(|_| "storage_corrupt")?;
        if actual != expected {
            return Err("storage_corrupt".into());
        }
        return Ok(());
    }
    let mut edge = [0u8; EXISTING_FILE_EDGE_VERIFY_BYTES];
    file.read_exact(&mut edge).map_err(|_| "storage_corrupt")?;
    if edge != expected[..EXISTING_FILE_EDGE_VERIFY_BYTES] {
        return Err("storage_corrupt".into());
    }
    file.seek(SeekFrom::End(-(EXISTING_FILE_EDGE_VERIFY_BYTES as i64)))
        .map_err(|_| "storage_corrupt")?;
    file.read_exact(&mut edge).map_err(|_| "storage_corrupt")?;
    if edge != expected[expected.len() - EXISTING_FILE_EDGE_VERIFY_BYTES..] {
        return Err("storage_corrupt".into());
    }
    Ok(())
}

pub fn store_image_with_status(
    root: &Path,
    bytes: &[u8],
    extension: &str,
) -> Result<(String, bool), String> {
    let format = match detect_raster_image_extension(bytes) {
        Some(detected) if detected == extension => detected,
        _ => return Err("clipboard_image_format".into()),
    };
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("clipboard_image_limit".into());
    }
    let hash = fingerprint("image", bytes);
    store_image_with_validated_hash(root, bytes, format, &hash)
}

/// Persists raster image bytes using a caller-supplied `"image"` SHA-256 fingerprint
/// to avoid hashing multi-megabyte images twice on the capture hot path.
pub fn store_image_with_hash_status(
    root: &Path,
    bytes: &[u8],
    extension: &str,
    hash: &str,
) -> Result<(String, bool), String> {
    let format = match detect_raster_image_extension(bytes) {
        Some(detected) if detected == extension => detected,
        _ => return Err("clipboard_image_format".into()),
    };
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("clipboard_image_limit".into());
    }
    if hash.len() != 64 || !is_lower_hex(hash) {
        return Err("invalid_argument".into());
    }
    debug_assert_eq!(hash, fingerprint("image", bytes));
    store_image_with_validated_hash(root, bytes, format, hash)
}

fn store_image_with_validated_hash(
    root: &Path,
    bytes: &[u8],
    format: &str,
    hash: &str,
) -> Result<(String, bool), String> {
    let relative = format!("origin/{}/{}.{}", &hash[..2], hash, format);
    reject_symlinks(root, &relative)?;
    let path = root.join(&relative);
    if path.exists() {
        verify_existing_hashed_file(root, &relative, bytes, MAX_IMAGE_BYTES)?;
        return Ok((relative, false));
    }
    std::fs::create_dir_all(path.parent().ok_or("storage_path")?)
        .map_err(|_| "storage_unavailable")?;
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<bool, String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|_| "storage_unavailable")?;
        file.write_all(bytes).map_err(|_| "storage_unavailable")?;
        file.sync_all().map_err(|_| "storage_unavailable")?;
        match std::fs::hard_link(&temporary, &path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                verify_existing_hashed_file(root, &relative, bytes, MAX_IMAGE_BYTES)?;
                Ok(false)
            }
            Err(_) => Err("storage_unavailable".into()),
        }
    })();
    let _ = std::fs::remove_file(&temporary);
    let created = result?;
    if created {
        mark_storage_disk_changed();
    }
    Ok((relative, created))
}

static STORAGE_DISK_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Increments the process-wide storage disk mutation counter so cached storage usage
/// snapshots invalidate whenever stored images, external blobs, or rebuildable cache files change.
pub fn mark_storage_disk_changed() {
    STORAGE_DISK_EPOCH.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

pub fn storage_disk_epoch() -> u64 {
    STORAGE_DISK_EPOCH.load(std::sync::atomic::Ordering::Acquire)
}

pub const MAX_IMAGE_PALETTE_COLORS: usize = 5;

pub fn validate_image_palette(palette: &[String]) -> Result<Vec<String>, String> {
    if palette.is_empty() || palette.len() > MAX_IMAGE_PALETTE_COLORS {
        return Err("invalid_argument".into());
    }
    let mut normalized = Vec::with_capacity(palette.len());
    for raw in palette {
        let bytes = raw.as_bytes();
        if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(u8::is_ascii_hexdigit) {
            return Err("invalid_argument".into());
        }
        let hex = raw.to_ascii_uppercase();
        if !normalized.contains(&hex) {
            normalized.push(hex);
        }
    }
    Ok(normalized)
}

/// Lightweight metadata check for an immutable stored clipboard image without reading
/// its full content. Verifies path format, rejects symlinks along the path, and returns
/// the regular file byte length when valid and within `MAX_IMAGE_BYTES`.
pub fn stat_stored_image_len(root: &Path, relative: &str) -> Option<u64> {
    if !valid_image_name(relative) || reject_symlinks(root, relative).is_err() {
        return None;
    }
    let meta = std::fs::symlink_metadata(root.join(relative)).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let len = meta.len();
    (len > 0 && len <= MAX_IMAGE_BYTES as u64).then_some(len)
}

pub fn verified_image_path(root: &Path, relative: &str) -> Result<std::path::PathBuf, String> {
    open_verified_image(root, relative)?;
    Ok(root.join(relative))
}

/// Returns the rewound file and the byte count covered by the verified hash.
pub fn open_verified_image(root: &Path, relative: &str) -> Result<(File, u64), String> {
    use std::io::{Read, Seek};
    if !valid_image_name(relative) {
        return Err("storage_path".into());
    }
    reject_symlinks(root, relative)?;
    let path = root.join(relative);
    let metadata = std::fs::metadata(&path).map_err(|_| "clipboard_image_missing")?;
    if !metadata.is_file() || metadata.len() > MAX_IMAGE_BYTES as u64 {
        return Err("clipboard_image_limit".into());
    }
    let filename = relative.rsplit('/').next().ok_or("storage_path")?;
    let expected = filename.split('.').next().ok_or("storage_path")?;
    let mut file = File::open(&path).map_err(|_| "storage_unavailable")?;
    let mut hasher = Sha256::new();
    hasher.update(b"image");
    hasher.update([0]);
    let mut total = 0usize;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|_| "storage_unavailable")?;
        if count == 0 {
            break;
        }
        total = total.saturating_add(count);
        if total > MAX_IMAGE_BYTES {
            return Err("clipboard_image_limit".into());
        }
        hasher.update(&buffer[..count]);
    }
    if format!("{:x}", hasher.finalize()) != expected {
        return Err("storage_corrupt".into());
    }
    file.rewind().map_err(|_| "storage_unavailable")?;
    Ok((file, total as u64))
}

pub fn read_image(root: &Path, relative: &str) -> Result<Vec<u8>, String> {
    if !valid_image_name(relative) {
        return Err("storage_path".into());
    }
    reject_symlinks(root, relative)?;
    let path = root.join(relative);
    let metadata = std::fs::metadata(&path).map_err(|_| "clipboard_image_missing")?;
    if !metadata.is_file() || metadata.len() > MAX_IMAGE_BYTES as u64 {
        return Err("clipboard_image_limit".into());
    }
    let bytes = std::fs::read(path).map_err(|_| "storage_unavailable")?;
    let filename = relative.rsplit('/').next().ok_or("storage_path")?;
    let expected = filename.split('.').next().ok_or("storage_path")?;
    if fingerprint("image", &bytes) != expected {
        return Err("storage_corrupt".into());
    }
    Ok(bytes)
}

pub fn remove_image(root: &Path, relative: &str) -> Result<(), String> {
    if !valid_image_name(relative) {
        return Err("storage_path".into());
    }
    reject_symlinks(root, relative)?;
    match std::fs::remove_file(root.join(relative)) {
        Ok(()) => {
            mark_storage_disk_changed();
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("storage_unavailable".into()),
    }
}

fn is_lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn valid_blob_name(relative: &str) -> bool {
    let mut parts = relative.split('/');
    let (Some(prefix), Some(file), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if prefix.len() != 2 || !is_lower_hex(prefix) {
        return false;
    }
    let Some(hash) = file.strip_suffix(".blob") else {
        return false;
    };
    hash.len() == 64 && hash.starts_with(prefix) && is_lower_hex(hash)
}

pub fn store_blob(root: &Path, bytes: &[u8]) -> Result<String, String> {
    store_blob_with_status(root, bytes).map(|(relative, _)| relative)
}

pub fn store_blob_with_status(root: &Path, bytes: &[u8]) -> Result<(String, bool), String> {
    if bytes.is_empty() || bytes.len() > MAX_TEXT_BYTES {
        return Err("invalid_argument".into());
    }
    let hash = fingerprint("blob", bytes);
    let relative = format!("{}/{}.blob", &hash[..2], hash);
    reject_symlinks(root, &relative)?;
    let path = root.join(&relative);
    if path.exists() {
        verify_existing_hashed_file(root, &relative, bytes, MAX_TEXT_BYTES)?;
        return Ok((relative, false));
    }
    std::fs::create_dir_all(path.parent().ok_or("storage_path")?)
        .map_err(|_| "storage_unavailable")?;
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<bool, String> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|_| "storage_unavailable")?;
        file.write_all(bytes).map_err(|_| "storage_unavailable")?;
        file.sync_all().map_err(|_| "storage_unavailable")?;
        match std::fs::hard_link(&temporary, &path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                verify_existing_hashed_file(root, &relative, bytes, MAX_TEXT_BYTES)?;
                Ok(false)
            }
            Err(_) => Err("storage_unavailable".into()),
        }
    })();
    let _ = std::fs::remove_file(&temporary);
    let created = result?;
    if created {
        mark_storage_disk_changed();
    }
    Ok((relative, created))
}

/// A valid link can be surrounded by megabytes of copy noise. Verify the full blob,
/// but keep only the single bounded token for the preview command.
pub(crate) fn read_link_blob(root: &Path, relative: &str) -> Option<String> {
    use std::io::Read;
    if !valid_blob_name(relative) {
        return None;
    }
    reject_symlinks(root, relative).ok()?;
    let path = root.join(relative);
    let metadata = std::fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_TEXT_BYTES as u64 {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut digest = Sha256::new();
    digest.update(b"blob\0");
    let mut buffer = [0u8; 32 * 1024];
    let mut carry = 0;
    let mut total = 0;
    let mut token = String::new();
    let mut ended = false;
    loop {
        let read = file.read(&mut buffer[carry..]).ok()?;
        if read == 0 {
            break;
        }
        total += read;
        if total > MAX_TEXT_BYTES {
            return None;
        }
        let end = carry + read;
        digest.update(&buffer[carry..end]);
        let chunk = match std::str::from_utf8(&buffer[..end]) {
            Ok(text) => text,
            Err(err) if err.error_len().is_none() => {
                std::str::from_utf8(&buffer[..err.valid_up_to()]).ok()?
            }
            Err(_) => return None,
        };
        let trimmed = classify::trim_classify_noise(chunk);
        if !trimmed.is_empty() {
            if ended
                || (!token.is_empty() && !chunk.starts_with(trimmed))
                || token.len() + trimmed.len() > classify::MAX_LINK_OR_EMAIL_UTF8_BYTES
            {
                return None;
            }
            token.push_str(trimmed);
            ended = !chunk.ends_with(trimmed);
        } else if !token.is_empty() && !chunk.is_empty() {
            ended = true;
        }
        let consumed = chunk.len();
        carry = end - consumed;
        buffer.copy_within(consumed..end, 0);
    }
    if carry != 0 || token.is_empty() || total as u64 != metadata.len() {
        return None;
    }
    let expected = relative.rsplit('/').next()?.strip_suffix(".blob")?;
    let hash = digest.finalize();
    let matches = hash
        .iter()
        .zip(expected.as_bytes().as_chunks::<2>().0)
        .all(|(&byte, hex)| {
            std::str::from_utf8(hex)
                .ok()
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                == Some(byte)
        });
    matches.then_some(token)
}

pub fn read_blob(root: &Path, relative: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if !valid_blob_name(relative) {
        return Err("storage_path".into());
    }
    reject_symlinks(root, relative)?;
    let path = root.join(relative);
    let metadata = std::fs::metadata(&path).map_err(|_| "storage_corrupt")?;
    if !metadata.is_file() || metadata.len() > max_bytes as u64 {
        return Err("storage_corrupt".into());
    }
    let bytes = std::fs::read(&path).map_err(|_| "storage_unavailable")?;
    let filename = relative.rsplit('/').next().ok_or("storage_path")?;
    let expected = filename.strip_suffix(".blob").ok_or("storage_path")?;
    if fingerprint("blob", &bytes) != expected {
        return Err("storage_corrupt".into());
    }
    Ok(bytes)
}

pub fn remove_blob(root: &Path, relative: &str) -> Result<(), String> {
    if !valid_blob_name(relative) {
        return Err("storage_path".into());
    }
    reject_symlinks(root, relative)?;
    match std::fs::remove_file(root.join(relative)) {
        Ok(()) => {
            mark_storage_disk_changed();
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("storage_unavailable".into()),
    }
}

fn sniff_html_charset(bytes: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let head_len = bytes.len().min(1024);
    let head = String::from_utf8_lossy(&bytes[..head_len]);
    let lower = head.to_ascii_lowercase();
    let bytes_lower = lower.as_bytes();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("charset") {
        let mut cursor = pos + rel + 7;
        while cursor < bytes_lower.len() && bytes_lower[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor < bytes_lower.len() && bytes_lower[cursor] == b'=' {
            cursor += 1;
            while cursor < bytes_lower.len()
                && (bytes_lower[cursor].is_ascii_whitespace()
                    || matches!(bytes_lower[cursor], b'"' | b'\''))
            {
                cursor += 1;
            }
            let start = cursor;
            while cursor < bytes_lower.len()
                && !bytes_lower[cursor].is_ascii_whitespace()
                && !matches!(bytes_lower[cursor], b'"' | b'\'' | b';' | b'>' | b'/')
            {
                cursor += 1;
            }
            if let Some(enc) = encoding_rs::Encoding::for_label(&bytes_lower[start..cursor]) {
                return Some(
                    if enc == encoding_rs::UTF_16LE || enc == encoding_rs::UTF_16BE {
                        encoding_rs::UTF_8
                    } else {
                        enc
                    },
                );
            }
        }
        pos = cursor.max(pos + rel + 7);
    }
    None
}

fn decode_html_entity(entity: &str) -> Option<char> {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        return u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .filter(|&ch| ch != '\0');
    }
    if let Some(dec) = entity.strip_prefix('#') {
        return dec
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .filter(|&ch| ch != '\0');
    }
    match entity {
        "nbsp" => Some(' '),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    }
}

/// Offline plain-text fallback for `public.html` when `public.utf8-plain-text` is absent.
/// Never invokes WebKit or loads external resources.
pub fn extract_plain_text_from_html(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let decoded: std::borrow::Cow<'_, str> =
        if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
            enc.decode_without_bom_handling(&bytes[bom_len..]).0
        } else {
            let enc = sniff_html_charset(bytes).unwrap_or(encoding_rs::UTF_8);
            if enc == encoding_rs::UTF_8 {
                match std::str::from_utf8(bytes) {
                    Ok(s) => std::borrow::Cow::Borrowed(s),
                    Err(_) => enc.decode_without_bom_handling(bytes).0,
                }
            } else {
                enc.decode_without_bom_handling(bytes).0
            }
        };

    let s = decoded.as_ref();
    let raw = s.as_bytes();
    let mut out = String::with_capacity(s.len().min(64 * 1024));
    let mut skip_tag: Option<&'static str> = None;
    let mut i = 0;

    while i < raw.len() {
        if raw[i] == b'<' {
            if raw[i..].starts_with(b"<!--") {
                if let Some(end) = s[i + 4..].find("-->") {
                    i = i + 4 + end + 3;
                } else {
                    break;
                }
                continue;
            }
            let Some(rel_end) = s[i + 1..].find('>') else {
                break;
            };
            let inner = s[i + 1..i + 1 + rel_end].trim();
            i = i + 1 + rel_end + 1;
            if inner.is_empty() || inner.starts_with('!') || inner.starts_with('?') {
                continue;
            }
            let (closing, rest) = match inner.strip_prefix('/') {
                Some(r) => (true, r.trim_start()),
                None => (false, inner),
            };
            let name_end = rest
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(rest.len());
            let mut tag_buf = [0u8; 16];
            let name_bytes = &rest.as_bytes()[..name_end.min(tag_buf.len())];
            for (dst, &src) in tag_buf.iter_mut().zip(name_bytes) {
                *dst = src.to_ascii_lowercase();
            }
            let tag = std::str::from_utf8(&tag_buf[..name_bytes.len()]).unwrap_or("");
            if let Some(active_skip) = skip_tag {
                if closing && tag == active_skip {
                    skip_tag = None;
                }
                continue;
            }
            if !closing {
                match tag {
                    "script" => skip_tag = Some("script"),
                    "style" => skip_tag = Some("style"),
                    "head" => skip_tag = Some("head"),
                    "noscript" => skip_tag = Some("noscript"),
                    "title" => skip_tag = Some("title"),
                    "br" | "hr" => {
                        if out.ends_with('\t') {
                            out.pop();
                        }
                        out.push('\n');
                    }
                    _ => {}
                }
            } else {
                match tag {
                    "td" | "th" => {
                        if !out.is_empty() && !out.ends_with('\n') && !out.ends_with('\t') {
                            out.push('\t');
                        }
                    }
                    "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                    | "blockquote" | "pre" => {
                        while out.ends_with('\t') {
                            out.pop();
                        }
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                    _ => {}
                }
            }
            continue;
        }

        if skip_tag.is_some() {
            let next_lt = s[i..].find('<').map_or(raw.len(), |rel| i + rel);
            i = next_lt;
            continue;
        }

        if raw[i] == b'&' {
            if let Some(rel_semi) = raw[i + 1..raw.len().min(i + 16)]
                .iter()
                .position(|&b| b == b';')
            {
                let entity = &s[i + 1..i + 1 + rel_semi];
                if let Some(ch) = decode_html_entity(entity) {
                    out.push(ch);
                    i = i + 1 + rel_semi + 1;
                    continue;
                }
            }
            out.push('&');
            i += 1;
            continue;
        }

        let next_special = s[i..]
            .find(['<', '&', '\r', '\0'])
            .map_or(raw.len(), |rel| i + rel);
        if next_special > i {
            out.push_str(&s[i..next_special]);
            i = next_special;
        } else {
            if raw[i] == b'\r' && raw.get(i + 1) != Some(&b'\n') {
                out.push('\n');
            }
            i += 1;
        }
    }

    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_storage_is_deduplicated_and_validates_paths_and_bytes() {
        let directory = std::env::temp_dir().join(format!("nami-images-{}", uuid::Uuid::new_v4()));
        let bytes = b"\x89PNG\r\n\x1a\nsynthetic";
        let relative = store_image(&directory, bytes, "png").unwrap();
        assert_eq!(store_image(&directory, bytes, "png").unwrap(), relative);
        assert_eq!(
            verified_image_path(&directory, &relative).unwrap(),
            directory.join(&relative)
        );
        assert_eq!(read_image(&directory, &relative).unwrap(), bytes);
        assert!(read_image(&directory, "../private.png").is_err());
        assert!(verified_image_path(&directory, "../private.png").is_err());
        assert!(store_image(&directory, b"invalid", "png").is_err());
        std::fs::write(directory.join(&relative), b"corrupt").unwrap();
        assert_eq!(
            verified_image_path(&directory, &relative).unwrap_err(),
            "storage_corrupt"
        );
        assert_eq!(
            read_image(&directory, &relative).unwrap_err(),
            "storage_corrupt"
        );
        remove_image(&directory, &relative).unwrap();
        remove_image(&directory, &relative).unwrap();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn image_store_reports_new_resources_without_claiming_existing_files() {
        let directory =
            std::env::temp_dir().join(format!("nami-image-status-{}", uuid::Uuid::new_v4()));
        let bytes = b"\x89PNG\r\n\x1a\nsynthetic status image";
        let (path, created) = store_image_with_status(&directory, bytes, "png").unwrap();
        assert!(created);
        let (existing, created) = store_image_with_status(&directory, bytes, "png").unwrap();
        assert!(!created);
        assert_eq!(existing, path);
        assert_eq!(read_image(&directory, &path).unwrap(), bytes);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn preview_token_stream_handles_split_unicode_and_does_not_join_separate_urls() {
        let root = std::env::temp_dir().join(format!("nami-stream-{}", uuid::Uuid::new_v4()));
        let link = "https://example.org/路径";
        for length in [32767, 32766, 32747] {
            let text = format!(
                "{}\u{feff}{link}\u{200b}{}",
                " ".repeat(length),
                " ".repeat(70000)
            );
            let path = store_blob(&root, text.as_bytes()).unwrap();
            assert_eq!(read_link_blob(&root, &path).as_deref(), Some(link));
            std::fs::write(root.join(&path), text.replace("org", "com")).unwrap();
            assert_eq!(read_link_blob(&root, &path), None);
        }
        let raw = format!("{link}{}{link}", " ".repeat(70000));
        let path = store_blob(&root, raw.as_bytes()).unwrap();
        assert_eq!(read_link_blob(&root, &path), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn duplicate_large_image_and_blob_precheck_detects_length_head_and_tail_corruption() {
        let directory =
            std::env::temp_dir().join(format!("nami-dedup-precheck-{}", uuid::Uuid::new_v4()));
        // Build payloads larger than 2 * EXISTING_FILE_EDGE_VERIFY_BYTES (8 KiB) to exercise head/tail pre-check.
        let mut png = vec![0u8; 32 * 1024];
        png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        for (i, byte) in png[8..].iter_mut().enumerate() {
            *byte = (i.wrapping_mul(17) & 0xff) as u8;
        }
        let (img_rel, created) = store_image_with_status(&directory, &png, "png").unwrap();
        assert!(created);
        let (img_rel_again, created_again) =
            store_image_with_status(&directory, &png, "png").unwrap();
        assert!(!created_again);
        assert_eq!(img_rel_again, img_rel);

        let img_path = directory.join(&img_rel);
        // Truncated file -> storage_corrupt
        std::fs::write(&img_path, &png[..png.len() - 1]).unwrap();
        assert_eq!(
            store_image_with_status(&directory, &png, "png").unwrap_err(),
            "storage_corrupt"
        );
        // Corrupted head byte -> storage_corrupt
        let mut bad_head = png.clone();
        bad_head[128] ^= 0xff;
        std::fs::write(&img_path, &bad_head).unwrap();
        assert_eq!(
            store_image_with_status(&directory, &png, "png").unwrap_err(),
            "storage_corrupt"
        );
        // Corrupted tail byte -> storage_corrupt
        let mut bad_tail = png.clone();
        let last = bad_tail.len() - 1;
        bad_tail[last] ^= 0xff;
        std::fs::write(&img_path, &bad_tail).unwrap();
        assert_eq!(
            store_image_with_status(&directory, &png, "png").unwrap_err(),
            "storage_corrupt"
        );

        // Same check for large external blobs.
        let blob_root = directory.join("blobs");
        let blob: Vec<u8> = (0..(24 * 1024)).map(|i| b'a' + (i % 26) as u8).collect();
        let blob_rel = store_blob(&blob_root, &blob).unwrap();
        assert_eq!(store_blob(&blob_root, &blob).unwrap(), blob_rel);
        let blob_path = blob_root.join(&blob_rel);
        let mut bad_blob_tail = blob.clone();
        let blob_last = bad_blob_tail.len() - 1;
        bad_blob_tail[blob_last] ^= 0x01;
        std::fs::write(&blob_path, &bad_blob_tail).unwrap();
        assert_eq!(
            store_blob(&blob_root, &blob).unwrap_err(),
            "storage_corrupt"
        );
        // Restore valid bytes and confirm read_blob full hash still passes.
        std::fs::write(&blob_path, &blob).unwrap();
        assert_eq!(
            read_blob(&blob_root, &blob_rel, MAX_TEXT_BYTES).unwrap(),
            blob
        );

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn concurrent_image_stores_report_one_new_resource() {
        let directory =
            std::env::temp_dir().join(format!("nami-image-race-{}", uuid::Uuid::new_v4()));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        #[expect(
            clippy::needless_collect,
            reason = "spawn both threads before joining so barrier.wait() runs concurrently"
        )]
        let workers: Vec<_> = (0..2)
            .map(|_| {
                let root = directory.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    store_image_with_status(
                        &root,
                        b"\x89PNG\r\n\x1a\nsynthetic concurrent image",
                        "png",
                    )
                    .unwrap()
                })
            })
            .collect();
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|(_, created)| *created).count(), 1);
        assert_eq!(results[0].0, results[1].0);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn raster_image_storage_preserves_original_formats_and_rejects_mismatched_headers() {
        let directory =
            std::env::temp_dir().join(format!("nami-raster-formats-{}", uuid::Uuid::new_v4()));
        let cases: &[(&str, &[u8])] = &[
            ("jpg", b"\xff\xd8\xff\xe0synthetic-jpeg"),
            ("webp", b"RIFF\x18\0\0\0WEBPVP8 synthetic"),
            ("gif", b"GIF89a\x01\0\x01\0synthetic"),
            ("bmp", b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0synthetic"),
            ("ico", b"\0\0\x01\0\x01\0synthetic"),
            ("heic", b"\0\0\0\x18ftypheic\0\0\0\0synthetic"),
            ("avif", b"\0\0\0\x18ftypavif\0\0\0\0synthetic"),
        ];
        for (ext, bytes) in cases {
            assert_eq!(detect_raster_image_extension(bytes), Some(*ext));
            let relative = store_image(&directory, bytes, ext).unwrap();
            assert!(relative.ends_with(&format!(".{ext}")));
            assert_eq!(image_extension_from_path(&relative), Some(*ext));
            assert_eq!(read_image(&directory, &relative).unwrap(), *bytes);
        }
        // Reject mismatched extension and magic header.
        assert_eq!(
            store_image(&directory, b"\xff\xd8\xff\xe0synthetic", "png").unwrap_err(),
            "clipboard_image_format"
        );
        assert_eq!(
            store_image(&directory, b"plain text", "jpg").unwrap_err(),
            "clipboard_image_format"
        );
        assert_eq!(image_extension_from_path("origin/00/not-a-hash.jpg"), None);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn bmp_structural_validation_and_isobmff_compatible_brands_prevent_misclassification() {
        // Plain text starting with "BM" must not be misidentified as BMP.
        assert_eq!(
            detect_raster_image_extension(b"BM25 ranking algorithm notes\n"),
            None
        );
        assert_eq!(detect_raster_image_extension(b"BM\x1e\0\0\0short"), None);
        // Non-zero reserved bytes or invalid DIB size must be rejected.
        assert_eq!(
            detect_raster_image_extension(b"BM\x3a\0\0\0\x01\0\0\0\x36\0\0\0\x28\0\0\0"),
            None
        );
        assert_eq!(
            detect_raster_image_extension(b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x27\0\0\0"),
            None
        );
        // Valid OS/2 (12), BITMAPINFOHEADER (40), and BITMAPV5HEADER (124) BMP headers pass.
        assert_eq!(
            detect_raster_image_extension(b"BM\x20\0\0\0\0\0\0\0\x1a\0\0\0\x0c\0\0\0"),
            Some("bmp")
        );
        assert_eq!(
            detect_raster_image_extension(b"BM\x8e\0\0\0\0\0\0\0\x8a\0\0\0\x7c\0\0\0"),
            Some("bmp")
        );

        // ISOBMFF mif1/msf1 with avif/avis compatible brands resolve to avif (web-renderable).
        let mif1_avif = b"\0\0\0\x1cftypmif1\0\0\0\0miafavifmdat";
        assert_eq!(detect_raster_image_extension(mif1_avif), Some("avif"));
        assert_eq!(detect_web_raster_mime(mif1_avif), Some("image/avif"));
        let msf1_avis = b"\0\0\0\x18ftypmsf1\0\0\0\0avis\0\0\0\0";
        assert_eq!(detect_raster_image_extension(msf1_avis), Some("avif"));
        // ISOBMFF mif1 with heic compatible brand stays heic.
        let mif1_heic = b"\0\0\0\x18ftypmif1\0\0\0\0heic\0\0\0\0";
        assert_eq!(detect_raster_image_extension(mif1_heic), Some("heic"));
        // Brand bytes past declared ftyp box_len must not leak into compatible brand scan.
        let mif1_bounded = b"\0\0\0\x14ftypmif1\0\0\0\0heicavif";
        assert_eq!(detect_raster_image_extension(mif1_bounded), Some("heic"));
    }

    #[cfg(unix)]
    #[test]
    fn image_storage_rejects_symlinked_resources() {
        let directory = std::env::temp_dir().join(format!("nami-images-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        std::os::unix::fs::symlink(std::env::temp_dir(), directory.join("origin")).unwrap();
        assert_eq!(
            store_image(&directory, b"\x89PNG\r\n\x1a\nsynthetic", "png").unwrap_err(),
            "storage_path"
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[cfg(test)]
mod file_display_tests {
    use super::*;
    #[test]
    fn file_list_limits_preserve_names_and_detect_missing_directories_and_images() {
        let root = std::env::temp_dir().join(format!("nami-file-display-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let image = root.join("test image.PNG");
        std::fs::write(&image, b"synthetic").unwrap();
        let missing = root.join("missing.txt");
        let paths = vec![image, root.clone(), missing, root.join("fourth.txt")];
        let entries = file_entries(&serde_json::to_string(&paths).unwrap()).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].name, "test image.PNG");
        assert!(entries[0].exists && entries[0].is_image && !entries[0].is_dir);
        assert!(entries[1].is_dir && !entries[1].is_image);
        assert!(!entries[2].exists);
        assert_eq!(entries[2].path, paths[2].to_string_lossy());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleted_directories_keep_is_dir_and_merge_observed_changes_cleanly() {
        let root = std::env::temp_dir().join(format!("nami-deleted-dir-{}", uuid::Uuid::new_v4()));
        let folder = root.join("album.png");
        let file = root.join("notes.txt");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&file, b"synthetic").unwrap();
        let folder_path = folder.to_string_lossy().into_owned();
        let file_path = file.to_string_lossy().into_owned();
        let paths = vec![folder_path, file_path];
        let text = serde_json::to_string(&paths).unwrap();

        let detected = detect_directory_paths(&paths);
        assert_eq!(detected, vec![paths[0].clone()]);

        // Simulate backfilling a legacy record that had no saved directory_paths yet.
        let live_entries = file_entries_with_dirs(&text, &[]).unwrap();
        assert!(live_entries[0].exists && live_entries[0].is_dir && !live_entries[0].is_image);
        assert_eq!(
            merge_observed_directory_paths(&[], &live_entries),
            Some(vec![paths[0].clone()])
        );
        assert_eq!(
            merge_observed_directory_paths(&detected, &live_entries),
            None
        );

        // Delete the directory and ensure saved metadata preserves is_dir = true and is_image = false.
        std::fs::remove_dir_all(&folder).unwrap();
        let after_delete = all_file_entries_with_dirs(&text, &detected).unwrap();
        assert!(!after_delete[0].exists);
        assert!(after_delete[0].is_dir);
        assert!(!after_delete[0].is_image);
        assert_eq!(
            merge_observed_directory_paths(&detected, &after_delete),
            None
        );

        // If a regular file later replaces the deleted directory at the same path, live FS wins.
        std::fs::write(&folder, b"now a file").unwrap();
        let replaced = file_entries_with_dirs(&text, &detected).unwrap();
        assert!(replaced[0].exists && !replaced[0].is_dir && replaced[0].is_image);
        assert_eq!(
            merge_observed_directory_paths(&detected, &replaced),
            Some(Vec::new())
        );

        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn preview_reads_only_regular_bounded_files_and_reports_missing_references() {
        let root = std::env::temp_dir().join(format!("nami-preview-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(read_file_preview(&root).unwrap_err(), "invalid_argument");
        let path = root.join("image.png");
        assert_eq!(
            read_file_preview(&path).unwrap_err(),
            "clipboard_file_missing"
        );
        std::fs::write(&path, b"synthetic image").unwrap();
        assert_eq!(read_file_preview(&path).unwrap(), b"synthetic image");
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(MAX_IMAGE_BYTES as u64 + 1)
            .unwrap();
        assert_eq!(
            read_file_preview(&path).unwrap_err(),
            "clipboard_image_limit"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn open_and_read_file_preview_enforce_bounds_and_reject_dataless_metadata() {
        assert_eq!(
            validate_local_preview_metadata(false, false, 16, MAX_IMAGE_BYTES as u64),
            Err("invalid_argument")
        );
        assert_eq!(
            validate_local_preview_metadata(true, true, 16, MAX_IMAGE_BYTES as u64),
            Err("clipboard_file_unavailable")
        );
        assert_eq!(
            validate_local_preview_metadata(true, false, 128, 64),
            Err("clipboard_image_limit")
        );
        assert_eq!(validate_local_preview_metadata(true, false, 64, 64), Ok(()));

        let root = std::env::temp_dir().join(format!("nami-open-preview-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let file_path = root.join("sample.png");
        std::fs::write(&file_path, b"0123456789").unwrap();
        assert!(!is_dataless_file(&std::fs::metadata(&file_path).unwrap()));
        assert!(open_file_preview(&file_path).is_ok());
        assert_eq!(
            read_file_preview_bounded(&file_path, 10).unwrap(),
            b"0123456789"
        );
        assert_eq!(
            read_file_preview_bounded(&file_path, 9).unwrap_err(),
            "clipboard_image_limit"
        );
        assert_eq!(open_file_preview(&root).unwrap_err(), "invalid_argument");
        assert_eq!(
            open_file_preview(&root.join("missing.png")).unwrap_err(),
            "clipboard_file_missing"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn file_list_rejects_invalid_storage_without_interpreting_it_as_a_path() {
        for text in [
            "not json",
            "[]",
            "[1]",
            "[\"relative.txt\"]",
            "[\"/tmp/a\\u0000\"]",
        ] {
            assert_eq!(file_entries(text).unwrap_err(), "storage_corrupt");
            assert_eq!(all_file_entries(text).unwrap_err(), "storage_corrupt");
        }
        assert_eq!(
            all_file_entries("[\"/tmp/a\",\"/tmp/b\",\"/tmp/c\",\"relative\"]").unwrap_err(),
            "storage_corrupt"
        );
        let paths = vec![std::env::temp_dir().join("a"); MAX_FILE_COUNT + 1];
        assert_eq!(
            file_entries(&serde_json::to_string(&paths).unwrap()).unwrap_err(),
            "storage_corrupt"
        );
        assert_eq!(
            file_preview_summary(&serde_json::to_string(&paths).unwrap()).unwrap_err(),
            "storage_corrupt"
        );
        let trailing_invalid = vec![
            std::env::temp_dir()
                .join("a")
                .to_string_lossy()
                .into_owned(),
            "relative.txt".into(),
        ];
        assert_eq!(
            file_preview_summary(&serde_json::to_string(&trailing_invalid).unwrap()).unwrap_err(),
            "storage_corrupt"
        );
    }

    #[test]
    fn file_preview_summary_classifies_single_multi_and_mixed_beyond_preview_limit() {
        let root = std::env::temp_dir().join(format!("nami-file-summary-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let file_a = root.join("alpha.txt");
        let file_b = root.join("beta.txt");
        let dir_a = root.join("folder-a");
        let dir_b = root.join("folder-b");
        std::fs::write(&file_a, b"a").unwrap();
        std::fs::write(&file_b, b"b").unwrap();
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        let (single_file, single_file_targets) =
            file_preview_summary_with_targets(&serde_json::to_string(&vec![&file_a]).unwrap(), &[])
                .unwrap();
        assert_eq!(single_file.total_count, 1);
        assert_eq!(single_file.entries.len(), 1);
        assert!(single_file.has_files && !single_file.has_folders);
        assert_eq!(single_file_targets.len(), 1);
        assert!(!single_file_targets[0].is_dir);

        let (single_folder, single_folder_targets) =
            file_preview_summary_with_targets(&serde_json::to_string(&vec![&dir_a]).unwrap(), &[])
                .unwrap();
        assert_eq!(single_folder.total_count, 1);
        assert!(!single_folder.has_files && single_folder.has_folders);
        assert_eq!(single_folder_targets.len(), 1);
        assert!(single_folder_targets[0].is_dir);

        let image_file = root.join("photo.png");
        std::fs::write(&image_file, b"\x89PNG\r\n\x1a\n").unwrap();
        let (_, single_image_targets) = file_preview_summary_with_targets(
            &serde_json::to_string(&vec![&image_file]).unwrap(),
            &[],
        )
        .unwrap();
        assert!(
            single_image_targets.is_empty(),
            "single previewable image file must skip NSWorkspace icon extraction"
        );
        let (_, disabled_image_targets) = file_preview_summary_with_options(
            &serde_json::to_string(&vec![&image_file]).unwrap(),
            &[],
            false,
        )
        .unwrap();
        assert_eq!(disabled_image_targets.len(), 1);
        assert!(disabled_image_targets[0].extension_only);
        assert!(!disabled_image_targets[0].is_dir);

        let missing_file = root.join("gone.txt");
        let (_, missing_targets) = file_preview_summary_with_targets(
            &serde_json::to_string(&vec![&missing_file]).unwrap(),
            &[],
        )
        .unwrap();
        assert_eq!(
            missing_targets.len(),
            1,
            "missing single file reuses its extension icon target instead of a trash icon"
        );
        assert!(!missing_targets[0].exists && !missing_targets[0].is_dir);

        let missing_dir = root.join("gone-dir");
        let missing_dir_str = missing_dir.to_string_lossy().into_owned();
        let (_, missing_dir_targets) = file_preview_summary_with_targets(
            &serde_json::to_string(&vec![&missing_dir]).unwrap(),
            std::slice::from_ref(&missing_dir_str),
        )
        .unwrap();
        assert_eq!(missing_dir_targets.len(), 1);
        assert!(!missing_dir_targets[0].exists && missing_dir_targets[0].is_dir);

        let (multi_files, multi_targets) = file_preview_summary_with_targets(
            &serde_json::to_string(&vec![&file_a, &file_b]).unwrap(),
            &[],
        )
        .unwrap();
        assert_eq!(multi_files.total_count, 2);
        assert!(multi_files.has_files && !multi_files.has_folders);
        assert!(
            multi_targets.is_empty(),
            "multi-file records render count badge without NSWorkspace icon extraction"
        );

        let multi_folders =
            file_preview_summary(&serde_json::to_string(&vec![&dir_a, &dir_b]).unwrap()).unwrap();
        assert_eq!(multi_folders.total_count, 2);
        assert!(!multi_folders.has_files && multi_folders.has_folders);

        // Mixed where the first PREVIEW_FILE_LIMIT entries are files and a folder comes later.
        let mut mixed_late_dir: Vec<String> = (0..PREVIEW_FILE_LIMIT)
            .map(|i| {
                let p = root.join(format!("f-{i}.txt"));
                std::fs::write(&p, b"x").unwrap();
                p.to_string_lossy().into_owned()
            })
            .collect();
        let late_dir_str = dir_a.to_string_lossy().into_owned();
        mixed_late_dir.push(late_dir_str.clone());
        let mixed_json = serde_json::to_string(&mixed_late_dir).unwrap();

        let (with_known, known_targets) =
            file_preview_summary_with_targets(&mixed_json, std::slice::from_ref(&late_dir_str))
                .unwrap();
        assert_eq!(with_known.total_count, PREVIEW_FILE_LIMIT + 1);
        assert_eq!(with_known.entries.len(), PREVIEW_FILE_LIMIT);
        assert!(with_known.has_files && with_known.has_folders);
        assert!(known_targets.is_empty());

        // Legacy fallback with empty known_dirs still detects the late folder on disk.
        let without_known = file_preview_summary_with_dirs(&mixed_json, &[]).unwrap();
        assert_eq!(without_known.total_count, PREVIEW_FILE_LIMIT + 1);
        assert!(without_known.has_files && without_known.has_folders);

        // Deleted late folder preserved via known_dirs still classifies as mixed.
        std::fs::remove_dir_all(&dir_a).unwrap();
        let deleted_known =
            file_preview_summary_with_dirs(&mixed_json, std::slice::from_ref(&late_dir_str))
                .unwrap();
        assert!(deleted_known.has_files && deleted_known.has_folders);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn validates_custom_pasteboard_types_and_ignored_regexps() {
        assert!(valid_pasteboard_type("org.example.SecretType"));
        assert!(valid_pasteboard_type("com.bitwarden.password:v1"));
        assert!(valid_pasteboard_type("Pasteboard generator type"));
        assert!(!valid_pasteboard_type(""));
        assert!(!valid_pasteboard_type("   "));
        assert!(!valid_pasteboard_type(" leading"));
        assert!(!valid_pasteboard_type("trailing "));
        assert!(!valid_pasteboard_type("line\nbreak"));
        assert!(!valid_pasteboard_type("tab\there"));
        assert!(!valid_pasteboard_type(&"a".repeat(256)));

        let compiled = compile_ignored_regex("^sk-[A-Za-z0-9]{8,}$").unwrap();
        assert!(compiled.is_match("sk-12345678"));
        assert!(!compiled.is_match("normal text"));
        assert_eq!(
            compile_ignored_regex("   ").unwrap_err(),
            "clipboard_invalid_regex"
        );
        assert_eq!(
            compile_ignored_regex("[unclosed").unwrap_err(),
            "clipboard_invalid_regex"
        );
        assert_eq!(
            compile_ignored_regex(&"a".repeat(MAX_IGNORED_REGEX_BYTES + 1)).unwrap_err(),
            "clipboard_invalid_regex"
        );
        assert_eq!(
            compile_ignored_regex("a{100000}").unwrap_err(),
            "clipboard_invalid_regex"
        );
    }

    #[test]
    fn built_in_secret_patterns_match_credentials_without_flagging_normal_text() {
        let samples = [
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA",
            "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
            "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE",
            "ghp_1234567890abcdefghijklmnopqrstuvwxyz",
            "sk-proj-1234567890abcdefghijklmnop",
            "AIzaSyD-1234567890abcdefghijklmnopqrstuvwxyz"[..39].as_ref(),
            "xoxb-1234567890-abcdefghij",
            "glpat-1234567890abcdefghij",
            "npm_1234567890abcdefghijklmnopqrstuvwxyz",
            "hf_1234567890abcdefghij",
        ];
        for secret in samples {
            assert!(matches_secret_pattern(secret), "expected secret: {secret}");
        }
        for benign in [
            "Hello world",
            "https://example.com/docs/auth",
            "sk-short",
            "eyJnotajwt",
            "const value = 42;",
        ] {
            assert!(
                !matches_secret_pattern(benign),
                "unexpected match: {benign}"
            );
        }
    }

    #[test]
    fn secret_pattern_scan_detects_secrets_in_middle_of_large_text_and_chunk_boundaries() {
        let padding_len = 520 * 1024;
        let tail_len = 520 * 1024;

        // Secrets placed at offset > 500 KiB inside > 1 MiB strings.
        for secret in [
            "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw",
            "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz",
            "sk-1234567890abcdefghijklmnopqrstuvwxyz",
        ] {
            let mut large = String::with_capacity(padding_len + secret.len() + tail_len + 2);
            large.push_str(&"x".repeat(padding_len));
            large.push(' ');
            large.push_str(secret);
            large.push(' ');
            large.push_str(&"y".repeat(tail_len));
            assert!(large.len() > 1024 * 1024);
            assert!(
                matches_secret_pattern(&large),
                "expected mid-text secret detection for {secret}"
            );
        }

        // Secret straddling the 64 KiB chunk boundary with multi-byte UTF-8 padding.
        let mut multibyte_boundary = "中".repeat((64 * 1024 / 3) - 2);
        multibyte_boundary.push_str(" sk-proj-boundary1234567890abcdef ");
        multibyte_boundary.push_str(&"文".repeat(30 * 1024));
        assert!(matches_secret_pattern(&multibyte_boundary));

        // Near-miss identifier ending at chunk boundary must not false-positive.
        let mut near_miss = "a".repeat(64 * 1024 - 1);
        near_miss.push('_');
        near_miss.push_str("sk-1234567890abcdefghijklmnop");
        near_miss.push_str(&"b".repeat(80 * 1024));
        assert!(!matches_secret_pattern(&near_miss));

        // > 1 MiB benign string completes quickly with zero extra full-string allocations.
        let benign_large = "normal clipboard line without credentials\n".repeat(30_000);
        assert!(benign_large.len() > 1024 * 1024);
        let started = std::time::Instant::now();
        assert!(!matches_secret_pattern(&benign_large));
        let elapsed = started.elapsed();
        eprintln!(
            "matches_secret_pattern benign scan ({} bytes): {:?}",
            benign_large.len(),
            elapsed
        );
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "unexpectedly slow secret scan: {elapsed:?}"
        );
    }

    #[test]
    fn capture_size_limits_handle_zero_unlimited_and_exact_boundaries() {
        let defaults =
            CaptureSizeLimits::from_mb(DEFAULT_MAX_TEXT_CAPTURE_MB, DEFAULT_MAX_IMAGE_CAPTURE_MB);
        assert_eq!(defaults.max_text_bytes, Some(16 * BYTES_PER_MB));
        assert_eq!(defaults.max_image_bytes, Some(64 * BYTES_PER_MB));
        assert!(defaults.skip_over_hard_limit);
        assert!(!defaults.exceeds_text(16 * BYTES_PER_MB));
        assert!(defaults.exceeds_text(16 * BYTES_PER_MB + 1));
        assert!(!defaults.exceeds_image(64 * BYTES_PER_MB));
        assert!(defaults.exceeds_image(64 * BYTES_PER_MB + 1));

        let unlimited = CaptureSizeLimits::from_mb(0, 0);
        assert_eq!(unlimited.max_text_bytes, None);
        assert_eq!(unlimited.max_image_bytes, None);
        assert!(unlimited.skip_over_hard_limit);
        assert!(!unlimited.exceeds_text(MAX_TEXT_BYTES));
        assert!(!unlimited.exceeds_image(MAX_IMAGE_BYTES));

        let strict = CaptureSizeLimits::unbounded_strict();
        assert_eq!(strict.max_text_bytes, None);
        assert_eq!(strict.max_image_bytes, None);
        assert!(!strict.skip_over_hard_limit);
    }

    #[test]
    fn extract_plain_text_from_html_decodes_offline_with_table_tabs_and_skips_scripts() {
        let html = br#"<!doctype html><html><head><title>Hidden</title><style>body{color:red}</style></head>
            <body><script>fetch('https://evil.example')</script>
            <img src="https://evil.example/tracker.png">
            <p>Hello &amp; <strong>World</strong></p>
            <table><tr><th>Col1</th><th>Col2</th></tr><tr><td>1-A</td><td>Active&nbsp;OK</td></tr></table>
            </body></html>"#;
        let extracted = extract_plain_text_from_html(html).unwrap();
        assert!(extracted.contains("Hello & World"));
        assert!(extracted.contains("Col1\tCol2\n1-A\tActive OK"));
        assert!(!extracted.contains("Hidden"));
        assert!(!extracted.contains("evil.example"));
        assert!(!extracted.contains("color:red"));

        // Non-UTF-8 GBK HTML via <meta charset="gbk">
        let (gbk_bytes, _, _) =
            encoding_rs::GBK.encode(r#"<meta charset="gbk"><p>中文测试 &#x4F60;&#22909;</p>"#);
        let gbk_text = extract_plain_text_from_html(&gbk_bytes).unwrap();
        assert_eq!(gbk_text, "中文测试 你好");

        // Empty or tag-only HTML returns None
        assert_eq!(
            extract_plain_text_from_html(b"<div><script>x()</script>   </div>"),
            None
        );
    }

    #[test]
    fn single_file_text_preview_classifies_extensions_and_decodes_bounded_encodings() {
        assert!(is_known_binary_preview_extension(Path::new("/tmp/a.pdf")));
        assert!(is_known_binary_preview_extension(Path::new("/tmp/a.zip")));
        assert!(is_known_binary_preview_extension(Path::new(
            "/tmp/a.sqlite-wal"
        )));
        assert!(is_known_binary_preview_extension(Path::new(
            "/tmp/.DS_Store"
        )));
        assert!(!is_known_binary_preview_extension(Path::new("/tmp/a.html")));
        assert!(!is_known_binary_preview_extension(Path::new(
            "/tmp/Makefile"
        )));

        assert!(is_code_preview_file_path(Path::new("/tmp/preview.html")));
        assert!(is_code_preview_file_path(Path::new("/tmp/main.rs")));
        assert!(is_code_preview_file_path(Path::new("/tmp/app.log")));
        assert!(is_code_preview_file_path(Path::new("/tmp/Dockerfile")));
        assert!(is_code_preview_file_path(Path::new("/tmp/CMakeLists.txt")));
        assert!(is_code_preview_file_path(Path::new("/tmp/.env.local")));
        assert!(!is_code_preview_file_path(Path::new("/tmp/notes.txt")));
        assert!(!is_code_preview_file_path(Path::new("/tmp/README.md")));

        // UTF-8 with BOM + CRLF + U+FFFC normalization
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice("line1\r\nline2\u{FFFC}\rline3".as_bytes());
        assert!(looks_like_text_bytes(&utf8_bom, false));
        assert_eq!(
            decode_bounded_preview_text(&utf8_bom, false).as_deref(),
            Some("line1\nline2\nline3")
        );

        // Multi-byte UTF-8 truncated mid-character cleanly strips incomplete tail
        let chinese = "你好世界".as_bytes();
        let cut = &chinese[..chinese.len() - 1];
        assert!(looks_like_text_bytes(cut, true));
        assert_eq!(
            decode_bounded_preview_text(cut, true).as_deref(),
            Some("你好世")
        );
        assert!(!looks_like_text_bytes(cut, false));

        // UTF-16 LE BOM
        let mut utf16 = vec![0xFF, 0xFE];
        for unit in "Hi中文".encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert!(looks_like_text_bytes(&utf16, false));
        assert_eq!(
            decode_bounded_preview_text(&utf16, false).as_deref(),
            Some("Hi中文")
        );

        // GB18030 fallback without BOM
        let (gb_bytes, _, _) = encoding_rs::GB18030.encode("中文配置=开启\n");
        assert!(looks_like_text_bytes(&gb_bytes, false));
        assert_eq!(
            decode_bounded_preview_text(&gb_bytes, false).as_deref(),
            Some("中文配置=开启\n")
        );

        // Binary NUL / control bytes / BOM-only / empty rejected
        assert!(!looks_like_text_bytes(b"", false));
        assert!(!looks_like_text_bytes(&[0xEF, 0xBB, 0xBF], false));
        assert!(!looks_like_text_bytes(b"hello\x00world", false));
        assert!(!looks_like_text_bytes(
            &[0x01, 0x02, 0x03, 0x04, 0x05],
            false
        ));
        assert!(!looks_like_text_bytes(
            &[0xFF, 0xFE, 0x00, 0x00, b'a', 0, 0, 0],
            false
        ));
    }

    #[test]
    fn store_image_with_hash_status_validates_and_deduplicates() {
        let root = std::env::temp_dir().join(format!("nami_p1_img_hash_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&[1u8; 64]);
        let hash = fingerprint("image", &png);

        assert_eq!(
            store_image_with_hash_status(&root, &png, "png", "invalid-hash").unwrap_err(),
            "invalid_argument"
        );
        let (path1, created1) = store_image_with_hash_status(&root, &png, "png", &hash).unwrap();
        assert!(created1);
        let (path2, created2) = store_image_with_hash_status(&root, &png, "png", &hash).unwrap();
        assert!(!created2);
        assert_eq!(path1, path2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn any_existing_file_after_stops_after_256_missing_paths() {
        let root = std::env::temp_dir().join(format!("nami_tail_probe_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        let mut paths: Vec<String> = (0..300)
            .map(|i| {
                root.join(format!("missing-{i:04}.txt"))
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let tail_existing = root.join("tail-existing.txt");
        std::fs::write(&tail_existing, b"ok").unwrap();
        paths.push(tail_existing.to_string_lossy().into_owned());

        // Existing file past the 256-probe window is ignored without erroring.
        assert!(!any_existing_file_after(&paths, 0));
        // Existing file inside the 256-probe window is still detected.
        assert!(any_existing_file_after(&paths, 200));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn probe_and_retain_accessible_paths_distinguish_denied_from_missing() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("nami_access_probe_{}", uuid::Uuid::new_v4()));
        let locked_dir = root.join("locked");
        let denied_file = locked_dir.join("secret.txt");
        let ok_file = root.join("ok.txt");
        let missing_file = root.join("missing.txt");
        std::fs::create_dir_all(&locked_dir).unwrap();
        std::fs::write(&denied_file, b"secret").unwrap();
        std::fs::write(&ok_file, b"ok").unwrap();

        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let denied_probe = probe_local_path_availability(&denied_file);
        let denied_only =
            retain_accessible_paths(vec![denied_file.clone()], std::path::PathBuf::as_path);
        let mixed = retain_accessible_paths(
            vec![denied_file, missing_file.clone(), ok_file.clone()],
            std::path::PathBuf::as_path,
        );
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        if matches!(denied_probe, LocalPathAvailability::AccessDenied) {
            assert_eq!(denied_only.unwrap_err(), "clipboard_file_denied");
            assert_eq!(mixed.unwrap(), (vec![ok_file], true));
        }
        assert_eq!(
            probe_local_path_availability(Path::new(r"\\attacker\share\sample.png")),
            LocalPathAvailability::Missing
        );
        assert_eq!(
            probe_local_path_availability(Path::new("relative/sample.png")),
            LocalPathAvailability::Missing
        );
        assert_eq!(
            probe_local_path_availability(&missing_file),
            LocalPathAvailability::Missing
        );
        assert_eq!(
            retain_accessible_paths(vec![missing_file], std::path::PathBuf::as_path).unwrap_err(),
            "clipboard_file_missing"
        );

        // File in readable directory whose open fails with PermissionDenied (mirrors macOS TCC).
        let tcc_style_file = root.join("tcc-like.db");
        let tcc_style_dir = root.join("tcc-like-dir");
        std::fs::write(&tcc_style_file, b"tcc").unwrap();
        std::fs::create_dir_all(&tcc_style_dir).unwrap();
        std::fs::set_permissions(&tcc_style_file, std::fs::Permissions::from_mode(0o000)).unwrap();
        std::fs::set_permissions(&tcc_style_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let file_open_denied = matches!(
            std::fs::File::open(&tcc_style_file),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
        );
        let dir_open_denied = matches!(
            std::fs::read_dir(&tcc_style_dir),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
        );
        let file_probe = probe_local_path_availability(&tcc_style_file);
        let dir_probe = probe_local_path_availability(&tcc_style_dir);
        let file_entry = build_file_entry(
            tcc_style_file.to_string_lossy().into_owned(),
            &std::collections::HashSet::new(),
        )
        .unwrap();
        let dir_entry = build_file_entry(
            tcc_style_dir.to_string_lossy().into_owned(),
            &std::collections::HashSet::new(),
        )
        .unwrap();
        std::fs::set_permissions(&tcc_style_file, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(&tcc_style_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        if file_open_denied {
            assert_eq!(file_probe, LocalPathAvailability::AccessDenied);
            assert!(!file_entry.exists);
            assert!(file_entry.access_denied);
            assert!(!file_entry.is_dir);
            assert!(file_entry.mtime_ms.is_none());
        }
        if dir_open_denied {
            assert_eq!(dir_probe, LocalPathAvailability::AccessDenied);
            assert!(!dir_entry.exists);
            assert!(dir_entry.access_denied);
            assert!(dir_entry.is_dir);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn single_raster_image_file_helpers_accept_raster_and_reject_svg_dirs_and_multi() {
        let base = std::env::temp_dir().join("nami-raster-helper-test");
        for ext in ["png", "JPG", "heic", "tiff", "webp"] {
            let path = base.join(format!("sample.{ext}"));
            let raw = path.to_string_lossy().into_owned();
            let json = serde_json::to_string(std::slice::from_ref(&raw)).unwrap();
            assert!(is_single_raster_image_file_paths(&[raw], &[]), "ext {ext}");
            assert_eq!(
                single_raster_image_file_path_with_dirs(&json, &[]),
                Some(path)
            );
        }

        let svg = base.join("vector.svg");
        let svg_raw = svg.to_string_lossy().into_owned();
        let svg_json = serde_json::to_string(std::slice::from_ref(&svg_raw)).unwrap();
        assert!(is_single_image_file_paths(
            std::slice::from_ref(&svg_raw),
            &[]
        ));
        assert!(!is_single_raster_image_file_paths(&[svg_raw], &[]));
        assert_eq!(
            single_raster_image_file_path_with_dirs(&svg_json, &[]),
            None
        );

        let dir_png = base.join("folder.png");
        let dir_raw = dir_png.to_string_lossy().into_owned();
        let dir_json = serde_json::to_string(std::slice::from_ref(&dir_raw)).unwrap();
        assert!(!is_single_raster_image_file_paths(
            std::slice::from_ref(&dir_raw),
            std::slice::from_ref(&dir_raw)
        ));
        assert_eq!(
            single_raster_image_file_path_with_dirs(
                &dir_json,
                &[dir_png.to_string_lossy().into_owned()]
            ),
            None
        );

        let multi = vec![
            base.join("a.png").to_string_lossy().into_owned(),
            base.join("b.png").to_string_lossy().into_owned(),
        ];
        assert!(!is_single_raster_image_file_paths(&multi, &[]));
        assert_eq!(
            single_raster_image_file_path_with_dirs(&serde_json::to_string(&multi).unwrap(), &[]),
            None
        );

        let txt = base.join("notes.txt").to_string_lossy().into_owned();
        assert!(!is_single_raster_image_file_paths(
            std::slice::from_ref(&txt),
            &[]
        ));
        assert_eq!(
            single_raster_image_file_path_with_dirs(&serde_json::to_string(&[txt]).unwrap(), &[]),
            None
        );
    }

    #[test]
    fn extract_plain_text_from_html_handles_utf8_across_entity_window_boundary() {
        let html = "<p>&aaaaaaaaaaaaaa中文</p><p>&amp;中文</p>";
        assert_eq!(
            extract_plain_text_from_html(html.as_bytes()),
            Some("&aaaaaaaaaaaaaa中文\n&中文".into())
        );
    }

    #[test]
    fn validate_image_palette_rejects_empty_and_normalizes_valid_hex() {
        assert_eq!(validate_image_palette(&[]).unwrap_err(), "invalid_argument");
        assert_eq!(
            validate_image_palette(&["#12345".into()]).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            validate_image_palette(&["1234567".into()]).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            validate_image_palette(&["#GGGGGG".into()]).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            validate_image_palette(&[
                "#000001".into(),
                "#000002".into(),
                "#000003".into(),
                "#000004".into(),
                "#000005".into(),
                "#000006".into(),
            ])
            .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            validate_image_palette(&["#1e293b".into(), "#38bdf8".into(), "#1E293B".into()])
                .unwrap(),
            vec!["#1E293B".to_string(), "#38BDF8".to_string()]
        );
    }

    #[test]
    fn stat_stored_image_len_enforces_path_size_and_symlink_guards() {
        let root = std::env::temp_dir().join(format!(
            "nami_stat_stored_img_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let valid_png = b"\x89PNG\r\n\x1a\n12345678";
        let relative = store_image(&root, valid_png, "png").unwrap();
        assert_eq!(
            stat_stored_image_len(&root, &relative),
            Some(valid_png.len() as u64)
        );
        // Reject path traversal and malformed relative paths.
        assert_eq!(stat_stored_image_len(&root, "../escape.png"), None);
        assert_eq!(stat_stored_image_len(&root, "not-origin/a.png"), None);

        // Reject 0-byte stored image file.
        let disk_path = root.join(&relative);
        std::fs::write(&disk_path, b"").unwrap();
        assert_eq!(stat_stored_image_len(&root, &relative), None);

        // Reject file exceeding MAX_IMAGE_BYTES.
        let file = std::fs::File::options()
            .write(true)
            .open(&disk_path)
            .unwrap();
        file.set_len(MAX_IMAGE_BYTES as u64 + 1).unwrap();
        drop(file);
        assert_eq!(stat_stored_image_len(&root, &relative), None);

        // Reject symlinked stored image target on Unix.
        #[cfg(unix)]
        {
            let target = root.join("outside.png");
            std::fs::write(&target, valid_png).unwrap();
            std::fs::remove_file(&disk_path).unwrap();
            std::os::unix::fs::symlink(&target, &disk_path).unwrap();
            assert_eq!(stat_stored_image_len(&root, &relative), None);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_dataless_attributes_detect_onedrive_cloud_placeholders() {
        assert!(!is_windows_dataless_attributes(0x0000_0020)); // FILE_ATTRIBUTE_ARCHIVE
        assert!(is_windows_dataless_attributes(0x0000_1000)); // FILE_ATTRIBUTE_OFFLINE
        assert!(is_windows_dataless_attributes(0x0004_0000)); // FILE_ATTRIBUTE_RECALL_ON_OPEN
        assert!(is_windows_dataless_attributes(0x0040_0000)); // FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
    }
}
