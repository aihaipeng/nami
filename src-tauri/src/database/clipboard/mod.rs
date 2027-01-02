use super::retention::{check_cleanup, clipboard_cleanup_sequences, persist_limit, CleanupContext};
use super::{storage_error, CountCacheKey, HistoryDatabase};
use crate::clipboard::classify::{
    MAX_LINK_OR_EMAIL_UTF16 as MAX_LINK_UTF16, MAX_LINK_OR_EMAIL_UTF8_BYTES as MAX_LINK_UTF8_BYTES,
};
use crate::clipboard::{
    normalize_bookmark_name, valid_bookmark_color, valid_image_name, BookmarkGroup,
    ClipboardCursor, ClipboardFileRepresentation, ClipboardKeysetPage, ClipboardPage,
    ClipboardPageDirection, ClipboardRecord, ClipboardReorderScope, ClipboardSearchMode,
    ClipboardSearchOptions, ClipboardTextFormatting, HistoryPolicy, MAX_BOOKMARK_GROUPS,
    MAX_FILE_COUNT, MAX_RECORD_BOOKMARKS, MAX_RICH_TEXT_BYTES, MAX_TEXT_BYTES,
};
use rusqlite::{
    functions::FunctionFlags, params, Connection, OptionalExtension, Row, TransactionBehavior,
};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    cell::OnceCell,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

const TEXT_SUMMARY_MAX_CHARS: usize = 256;
const MAX_SUMMARY_SCAN_BYTES: usize = 16 * 1024;
const ORDER_GAP: i64 = 1024;
pub const MAX_DELETED_LINKS: usize = 1024;
pub const MAX_DELETED_LINK_BYTES: usize = 256 * 1024;
pub const MAX_DELETED_FILE_PATHS: usize = 2048;

fn is_deleted_link_candidate(text: &str, has_text_subtype: bool) -> bool {
    bounded_preview_link_text(text, has_text_subtype).is_some_and(|text| {
        !has_text_subtype
            || ["https://", "http://", "www."].iter().any(|prefix| {
                text.get(..prefix.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
            })
    })
}

fn bounded_preview_link_text(text: &str, has_text_subtype: bool) -> Option<&str> {
    use crate::clipboard::classify::{parse_link, trim_classify_noise};

    let trimmed = trim_classify_noise(text);
    if trimmed.is_empty()
        || trimmed.len() > MAX_LINK_UTF8_BYTES
        || (trimmed.len() > MAX_LINK_UTF16 && trimmed.encode_utf16().count() > MAX_LINK_UTF16)
    {
        return None;
    }
    (has_text_subtype || parse_link(trimmed).is_some_and(|link| link.http_previewable))
        .then_some(trimmed)
}

// Fold at bind time: rusqlite copies the value into SQLite before stepping the
// statement, so an owned lowercase buffer need not live through FTS indexing.
struct SearchProjection<'a>(&'a str);

impl rusqlite::ToSql for SearchProjection<'_> {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        let text = self.0;
        if text
            .bytes()
            .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
        {
            Ok(text.into())
        } else {
            Ok(text.to_lowercase().into())
        }
    }
}

// Exact queries are trimmed. Keep the full folded value for regex and fuzzy
// scans, but avoid millions of identical trigram positions for outer spaces.
pub(super) fn padded_core(text: &str) -> Option<&str> {
    // Bound the extra copy of the searchable core, even for multi-MiB inputs.
    const MAX_CORE_BYTES: usize = 4096;
    const BLOCK: [u8; 64] = [b' '; 64];
    let mut core = text;
    while core.as_bytes().starts_with(&BLOCK) {
        core = &core[BLOCK.len()..];
    }
    while core.as_bytes().ends_with(&BLOCK) {
        core = &core[..core.len() - BLOCK.len()];
    }
    if text.len() - core.len() < crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES {
        return None;
    }
    let core = core.trim_matches(' ');
    (core.len() <= MAX_CORE_BYTES).then_some(core)
}

pub(super) fn insert_padded_text(
    db: &Connection,
    sequence: i64,
    core: &dyn rusqlite::ToSql,
    full: &dyn rusqlite::ToSql,
    path: &str,
    bytes: i64,
    dirs: Option<&str>,
) -> Result<(), String> {
    db.execute(
        "INSERT INTO clipboard_contents(sequence,text,search_folded,padded_folded,text_blob_path,text_blob_bytes,directory_paths)
         VALUES(?1,'',?2,?3,?4,?5,?6)",
        params![sequence, core, full, path, bytes, dirs],
    ).map_err(storage_error)?;
    Ok(())
}

#[derive(Clone, Copy)]
enum LineIndent {
    Spaces(u8),
    Tab,
}

fn is_summary_line_break(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

fn is_summary_horizontal_space(ch: char) -> bool {
    ch == ' ' || ch == '\t' || (ch.is_whitespace() && !is_summary_line_break(ch))
}

fn build_files_summary(paths: &[String]) -> String {
    let mut out = String::new();
    let mut chars_written = 0usize;
    for (index, path) in paths.iter().enumerate() {
        if index > 0 {
            if chars_written >= TEXT_SUMMARY_MAX_CHARS {
                break;
            }
            out.push('\n');
            chars_written += 1;
        }
        for ch in file_search_name(path).chars() {
            if chars_written >= TEXT_SUMMARY_MAX_CHARS {
                break;
            }
            out.push(ch);
            chars_written += 1;
        }
        if chars_written >= TEXT_SUMMARY_MAX_CHARS {
            break;
        }
    }
    out
}

/// Builds a compact, display-ready summary of up to 256 Unicode scalars for list rows.
/// - Single-pass streaming over `text.chars()` with a 16 KiB raw scan cap (zero full-body clone).
/// - Skips leading blank lines/whitespace, collapses consecutive blank lines, and caps line-start
///   indentation to at most 2 spaces (or 1 tab) so heavily indented code/JSON packs maximum real
///   content into 256 scalars while preserving multiline and indentation signals for L1 detection.
fn build_text_summary(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(512));
    let mut chars_written = 0usize;
    let mut bytes_scanned = 0usize;
    let mut started = false;
    let mut truncated = false;
    let mut pending_newline = false;
    let mut line_indent = LineIndent::Spaces(0);
    let mut trailing_spaces_start: Option<usize> = None;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        bytes_scanned += ch.len_utf8();
        if bytes_scanned > MAX_SUMMARY_SCAN_BYTES {
            if !started {
                return text.chars().take(TEXT_SUMMARY_MAX_CHARS).collect();
            }
            truncated = true;
            break;
        }
        if ch == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
            bytes_scanned += 1;
        }
        if !started {
            if ch.is_whitespace() {
                continue;
            }
            started = true;
        }
        if is_summary_line_break(ch) {
            if let Some(pos) = trailing_spaces_start.take() {
                let removed = out[pos..].chars().count();
                out.truncate(pos);
                chars_written -= removed;
            }
            pending_newline = true;
            line_indent = LineIndent::Spaces(0);
            continue;
        }
        if pending_newline && is_summary_horizontal_space(ch) {
            match (&mut line_indent, ch) {
                (LineIndent::Spaces(0), '\t') => line_indent = LineIndent::Tab,
                (LineIndent::Spaces(count), ch) if ch != '\t' && *count < 2 => *count += 1,
                _ => {}
            }
            continue;
        }
        if pending_newline {
            if chars_written >= TEXT_SUMMARY_MAX_CHARS {
                truncated = true;
                break;
            }
            out.push('\n');
            chars_written += 1;
            pending_newline = false;
            match line_indent {
                LineIndent::Tab if chars_written < TEXT_SUMMARY_MAX_CHARS => {
                    out.push('\t');
                    chars_written += 1;
                }
                LineIndent::Spaces(spaces) => {
                    let emit = usize::from(spaces).min(TEXT_SUMMARY_MAX_CHARS - chars_written);
                    for _ in 0..emit {
                        out.push(' ');
                    }
                    chars_written += emit;
                }
                LineIndent::Tab => {}
            }
            line_indent = LineIndent::Spaces(0);
        }
        if chars_written >= TEXT_SUMMARY_MAX_CHARS {
            truncated = true;
            break;
        }
        if is_summary_horizontal_space(ch) {
            if trailing_spaces_start.is_none() {
                trailing_spaces_start = Some(out.len());
            }
        } else {
            trailing_spaces_start = None;
        }
        out.push(ch);
        chars_written += 1;
    }

    if !started {
        return text.chars().take(TEXT_SUMMARY_MAX_CHARS).collect();
    }
    if truncated {
        if chars_written < TEXT_SUMMARY_MAX_CHARS {
            // Preserve the 256-scalar truncation signal when >16 KiB whitespace after a line
            // hit the scan budget so list rows never misclassify truncated plain text as a link.
            if pending_newline {
                out.push('\n');
                chars_written += 1;
            }
            for _ in chars_written..TEXT_SUMMARY_MAX_CHARS {
                out.push(' ');
            }
        }
    } else if let Some(pos) = trailing_spaces_start {
        out.truncate(pos);
    }
    out
}

pub(super) fn has_table(connection: &Connection, name: &str) -> Result<bool, String> {
    connection
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")
        .map_err(storage_error)?
        .exists([name])
        .map_err(storage_error)
}

pub(super) fn has_index(connection: &Connection, name: &str) -> Result<bool, String> {
    connection
        .prepare_cached("SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1")
        .map_err(storage_error)?
        .exists([name])
        .map_err(storage_error)
}

pub(super) fn has_column(
    connection: &Connection,
    table: &str,
    column: &str,
) -> Result<bool, String> {
    connection
        .prepare_cached(&format!(
            "SELECT 1 FROM pragma_table_info('{table}') WHERE name=?1"
        ))
        .map_err(storage_error)?
        .exists([column])
        .map_err(storage_error)
}

pub(super) fn migrate(connection: &mut rusqlite::Connection) -> Result<(), String> {
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    transaction.execute_batch("CREATE TABLE clipboard_records (
        sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
        kind TEXT NOT NULL CHECK(kind IN ('text','image','files')),
        text TEXT NOT NULL, summary TEXT NOT NULL, search_folded TEXT NOT NULL, date TEXT NOT NULL,
        is_favorite INTEGER NOT NULL CHECK(is_favorite IN (0,1)),
        is_pinned INTEGER NOT NULL CHECK(is_pinned IN (0,1)),
        source_app TEXT, image_path TEXT, fingerprint TEXT NOT NULL
    );
    CREATE INDEX clipboard_order ON clipboard_records(is_pinned DESC,date DESC,sequence DESC);
    CREATE INDEX clipboard_favorites ON clipboard_records(is_favorite,is_pinned DESC,date DESC,sequence DESC);
    CREATE INDEX clipboard_fingerprint ON clipboard_records(fingerprint);
    CREATE VIRTUAL TABLE clipboard_search USING fts5(search_folded,content='clipboard_records',content_rowid='sequence',tokenize='trigram case_sensitive 1');
    CREATE TRIGGER clipboard_insert AFTER INSERT ON clipboard_records BEGIN
        INSERT INTO clipboard_search(rowid,search_folded) VALUES(new.sequence,new.search_folded);
    END;
    CREATE TRIGGER clipboard_delete AFTER DELETE ON clipboard_records BEGIN
        INSERT INTO clipboard_search(clipboard_search,rowid,search_folded) VALUES('delete',old.sequence,old.search_folded);
    END;
    CREATE TABLE preferences(key TEXT PRIMARY KEY,value TEXT NOT NULL);
    INSERT INTO preferences(key,value) VALUES('clipboard_capture','true');
    PRAGMA user_version=2;")
    .map_err(storage_error)?;
    transaction.commit().map_err(storage_error)
}

pub(super) fn migrate_v3(connection: &mut rusqlite::Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch("DROP TRIGGER clipboard_insert; DROP TRIGGER clipboard_delete; DROP TABLE clipboard_search;
        ALTER TABLE clipboard_records RENAME TO clipboard_records_v2;
        CREATE TABLE clipboard_records (
            sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL CHECK(kind IN ('text','image','files')), summary TEXT NOT NULL,
            date TEXT NOT NULL, created_at INTEGER NOT NULL,
            is_favorite INTEGER NOT NULL CHECK(is_favorite IN (0,1)),
            is_pinned INTEGER NOT NULL CHECK(is_pinned IN (0,1)),
            source_app_id INTEGER REFERENCES source_apps(id), image_path TEXT, fingerprint TEXT NOT NULL
        );
        CREATE TABLE clipboard_contents (
            sequence INTEGER PRIMARY KEY REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
            text TEXT NOT NULL, search_folded TEXT NOT NULL
        );
        INSERT OR IGNORE INTO source_apps(payload) SELECT DISTINCT source_app FROM clipboard_records_v2 WHERE source_app IS NOT NULL;
    ").map_err(storage_error)?;
    {
        let mut rows = tx.prepare("SELECT sequence,id,kind,summary,date,is_favorite,is_pinned,source_app,image_path,fingerprint FROM clipboard_records_v2").map_err(storage_error)?;
        let mut source = rows.query([]).map_err(storage_error)?;
        let mut insert = tx.prepare("INSERT INTO clipboard_records(sequence,id,kind,summary,date,created_at,is_favorite,is_pinned,source_app_id,image_path,fingerprint) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,(SELECT id FROM source_apps WHERE payload=?9),?10,?11)").map_err(storage_error)?;
        while let Some(row) = source.next().map_err(storage_error)? {
            let date: String = row.get(4).map_err(storage_error)?;
            let created = chrono::DateTime::parse_from_rfc3339(&date)
                .map_err(|_| "storage_corrupt")?
                .timestamp_millis();
            let app: Option<String> = row.get(7).map_err(storage_error)?;
            if let Some(app) = &app {
                serde_json::from_str::<serde_json::Value>(app).map_err(|_| "storage_corrupt")?;
            }
            insert
                .execute(params![
                    row.get::<_, i64>(0).map_err(storage_error)?,
                    row.get::<_, String>(1).map_err(storage_error)?,
                    row.get::<_, String>(2).map_err(storage_error)?,
                    row.get::<_, String>(3).map_err(storage_error)?,
                    date,
                    created,
                    row.get::<_, bool>(5).map_err(storage_error)?,
                    row.get::<_, bool>(6).map_err(storage_error)?,
                    app,
                    row.get::<_, Option<String>>(8).map_err(storage_error)?,
                    row.get::<_, String>(9).map_err(storage_error)?
                ])
                .map_err(storage_error)?;
        }
    }
    tx.execute_batch("INSERT INTO clipboard_contents(sequence,text,search_folded) SELECT sequence,text,search_folded FROM clipboard_records_v2;
        DROP TABLE clipboard_records_v2;
        CREATE INDEX clipboard_order ON clipboard_records(is_pinned DESC,created_at DESC,sequence DESC);
        CREATE INDEX clipboard_favorites ON clipboard_records(is_favorite,is_pinned DESC,created_at DESC,sequence DESC);
        CREATE INDEX clipboard_fingerprint ON clipboard_records(fingerprint);
        CREATE VIRTUAL TABLE clipboard_search USING fts5(search_folded,content='clipboard_contents',content_rowid='sequence',tokenize='trigram case_sensitive 1');
        INSERT INTO clipboard_search(clipboard_search) VALUES('rebuild');
        CREATE TRIGGER clipboard_insert AFTER INSERT ON clipboard_contents BEGIN
            INSERT INTO clipboard_search(rowid,search_folded) VALUES(new.sequence,new.search_folded);
        END;
        CREATE TRIGGER clipboard_delete AFTER DELETE ON clipboard_contents BEGIN
            INSERT INTO clipboard_search(clipboard_search,rowid,search_folded) VALUES('delete',old.sequence,old.search_folded);
        END;
        PRAGMA user_version=3;").map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v5(connection: &mut rusqlite::Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch(
        "CREATE TABLE clipboard_file_representations (
        sequence INTEGER PRIMARY KEY REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
        paths TEXT NOT NULL, image_path TEXT NOT NULL
    );
    CREATE INDEX clipboard_image_resources ON clipboard_records(image_path) WHERE image_path IS NOT NULL;
    CREATE INDEX clipboard_file_image_resources ON clipboard_file_representations(image_path);
    PRAGMA user_version=5;",
    )
    .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v6(connection: &mut rusqlite::Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch("CREATE TABLE clipboard_titles (
        sequence INTEGER PRIMARY KEY REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
        search_folded TEXT NOT NULL
    );
    CREATE VIRTUAL TABLE clipboard_title_search USING fts5(search_folded,content='clipboard_titles',content_rowid='sequence',tokenize='trigram case_sensitive 1');
    CREATE TRIGGER clipboard_title_insert AFTER INSERT ON clipboard_titles BEGIN
        INSERT INTO clipboard_title_search(rowid,search_folded) VALUES(new.sequence,new.search_folded);
    END;
    CREATE TRIGGER clipboard_title_delete AFTER DELETE ON clipboard_titles BEGIN
        INSERT INTO clipboard_title_search(clipboard_title_search,rowid,search_folded) VALUES('delete',old.sequence,old.search_folded);
    END;")
    .map_err(storage_error)?;
    {
        let mut source = tx
            .prepare("SELECT sequence,title FROM clipboard_records WHERE title!=''")
            .map_err(storage_error)?;
        let mut rows = source.query([]).map_err(storage_error)?;
        let mut insert = tx
            .prepare("INSERT INTO clipboard_titles(sequence,search_folded) VALUES(?1,?2)")
            .map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            insert
                .execute(params![
                    row.get::<_, i64>(0).map_err(storage_error)?,
                    row.get::<_, String>(1)
                        .map_err(storage_error)?
                        .to_lowercase()
                ])
                .map_err(storage_error)?;
        }
    }
    tx.pragma_update(None, "user_version", 6)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v7(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch("CREATE TABLE clipboard_ocr (
        sequence INTEGER PRIMARY KEY REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
        search_folded TEXT NOT NULL
    );
    CREATE VIRTUAL TABLE clipboard_ocr_search USING fts5(search_folded,content='clipboard_ocr',content_rowid='sequence',tokenize='trigram case_sensitive 1');
    CREATE TRIGGER clipboard_ocr_insert AFTER INSERT ON clipboard_ocr BEGIN
        INSERT INTO clipboard_ocr_search(rowid,search_folded) VALUES(new.sequence,new.search_folded);
    END;
    CREATE TRIGGER clipboard_ocr_delete AFTER DELETE ON clipboard_ocr BEGIN
        INSERT INTO clipboard_ocr_search(clipboard_ocr_search,rowid,search_folded) VALUES('delete',old.sequence,old.search_folded);
    END;
    CREATE TRIGGER clipboard_ocr_update AFTER UPDATE OF search_folded ON clipboard_ocr
    WHEN old.search_folded != new.search_folded BEGIN
        INSERT INTO clipboard_ocr_search(clipboard_ocr_search,rowid,search_folded) VALUES('delete',old.sequence,old.search_folded);
        INSERT INTO clipboard_ocr_search(rowid,search_folded) VALUES(new.sequence,new.search_folded);
    END;
    PRAGMA user_version=7;")
    .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v8(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch(&format!("CREATE TABLE clipboard_text_formatting (
        sequence INTEGER PRIMARY KEY REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
        html BLOB CHECK(html IS NULL OR (typeof(html)='blob' AND length(html) BETWEEN 1 AND {MAX_RICH_TEXT_BYTES})),
        rtf BLOB CHECK(rtf IS NULL OR (typeof(rtf)='blob' AND length(rtf) BETWEEN 1 AND {MAX_RICH_TEXT_BYTES})),
        CHECK(html IS NOT NULL OR rtf IS NOT NULL)
    ); PRAGMA user_version=8;")).map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

fn file_search_name(path: &str) -> &str {
    std::path::Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

pub(super) fn migrate_v9(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch("ALTER TABLE clipboard_ocr ADD COLUMN original_text TEXT;
        CREATE TRIGGER IF NOT EXISTS clipboard_search_update AFTER UPDATE OF search_folded ON clipboard_contents
        WHEN old.search_folded != new.search_folded BEGIN
            INSERT INTO clipboard_search(clipboard_search,rowid,search_folded) VALUES('delete',old.sequence,old.search_folded);
            INSERT INTO clipboard_search(rowid,search_folded) VALUES(new.sequence,new.search_folded);
        END; PRAGMA user_version=9;").map_err(storage_error)?;
    {
        let mut query = tx.prepare("SELECT r.sequence,f.paths FROM clipboard_records r JOIN clipboard_file_representations f USING(sequence) WHERE r.kind='image' AND octet_length(f.paths)<=?1").map_err(storage_error)?;
        let mut rows = query
            .query([MAX_TEXT_BYTES as i64])
            .map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            let sequence: i64 = row.get(0).map_err(storage_error)?;
            let paths: String = row.get(1).map_err(storage_error)?;
            let Ok(paths) = serde_json::from_str::<Vec<String>>(&paths) else {
                continue;
            };
            let [path] = paths.as_slice() else { continue };
            if !std::path::Path::new(path).is_absolute() || path.contains('\0') {
                continue;
            }
            tx.execute(
                "UPDATE clipboard_contents SET search_folded=?2 WHERE sequence=?1",
                params![sequence, file_search_name(path).to_lowercase()],
            )
            .map_err(storage_error)?;
        }
    }
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v10(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS clipboard_pending_image_deletions (image_path TEXT PRIMARY KEY NOT NULL);
         PRAGMA user_version=10;",
    )
    .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v16(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch(&format!(
        "CREATE TABLE clipboard_text_formatting_v16 (
            sequence INTEGER PRIMARY KEY REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
            html BLOB CHECK(html IS NULL OR (typeof(html)='blob' AND length(html) BETWEEN 1 AND {MAX_RICH_TEXT_BYTES})),
            rtf BLOB CHECK(rtf IS NULL OR (typeof(rtf)='blob' AND length(rtf) BETWEEN 1 AND {MAX_RICH_TEXT_BYTES})),
            CHECK(html IS NOT NULL OR rtf IS NOT NULL)
        );
        INSERT INTO clipboard_text_formatting_v16(sequence, html, rtf)
            SELECT sequence, html, rtf FROM clipboard_text_formatting;
        DROP TABLE clipboard_text_formatting;
        ALTER TABLE clipboard_text_formatting_v16 RENAME TO clipboard_text_formatting;
        PRAGMA user_version=16;"
    ))
    .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v17(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    if !has_column(&tx, "clipboard_records", "favorite_order")? {
        tx.execute(
            "ALTER TABLE clipboard_records ADD COLUMN favorite_order INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(storage_error)?;
    }
    tx.execute(
        "UPDATE clipboard_records SET favorite_order=created_at WHERE is_favorite=1 AND favorite_order=0",
        [],
    )
    .map_err(storage_error)?;
    tx.pragma_update(None, "user_version", 17)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v18(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS bookmark_groups (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 24),
            color TEXT NOT NULL,
            position INTEGER NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE UNIQUE INDEX IF NOT EXISTS bookmark_groups_name_nocase
            ON bookmark_groups(lower(name));",
    )
    .map_err(storage_error)?;
    let upgrading_to_v18 = !has_column(&tx, "clipboard_records", "bookmark_id")?;
    if upgrading_to_v18 {
        tx.execute(
            "ALTER TABLE clipboard_records ADD COLUMN bookmark_id TEXT",
            [],
        )
        .map_err(storage_error)?;
    }
    tx.pragma_update(None, "user_version", 18)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardRecordMeta {
    pub id: String,
    pub kind: String,
    pub text_subtype: Option<String>,
    pub is_favorite: bool,
    pub is_pinned: bool,
    pub image_path: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipboardEditOutcome {
    pub text_changed: bool,
    pub removed_link_text: Option<String>,
    pub unreferenced_blobs: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipboardBatchDeleteOutcome {
    pub deleted_ids: Vec<String>,
    pub unreferenced_image_paths: Vec<String>,
    pub deleted_file_paths: Vec<std::path::PathBuf>,
    pub deleted_file_paths_overflowed: bool,
    pub removed_link_texts: Vec<String>,
    pub removed_links_overflowed: bool,
    pub unreferenced_blobs: Vec<String>,
    pub has_pending_image_deletions: bool,
}

/// Pre-persisted external blob references computed outside SQLite transactions
/// and database mutexes so multi-megabyte hashing and `fsync` never block readers.
#[derive(Clone, Debug, Default)]
pub struct PreparedExternalBlobs {
    // A live rich-text capture already classified the body to decide whether to keep formats.
    // Some(None) is the common case: keep rich text, do not rescan it under the DB lock.
    captured_subtype: Option<Option<&'static str>>,
    pub(super) text_blob_path: Option<String>,
    pub(super) text_blob_bytes: i64,
    pub(super) text_blob_created: bool,
    pub(super) html_blob_path: Option<String>,
    pub(super) html_blob_bytes: i64,
    pub(super) html_blob_created: bool,
    pub(super) rtf_blob_path: Option<String>,
    pub(super) rtf_blob_bytes: i64,
    pub(super) rtf_blob_created: bool,
}

impl PreparedExternalBlobs {
    pub fn prepare_rich_capture(
        root: Option<&std::path::Path>,
        text: &str,
        rich: ClipboardTextFormatting,
    ) -> Result<(Self, Option<ClipboardTextFormatting>), String> {
        let subtype = crate::clipboard::classify::classify_text_subtype(text);
        let formatting = subtype.is_none().then_some(rich);
        let mut prepared = prepare_external_blobs(root, text, formatting.as_ref())?;
        prepared.captured_subtype = Some(subtype);
        Ok((prepared, formatting))
    }

    /// Removes only blob files freshly created by this preparation pass.
    /// Callers must hold `clipboard_writes` (or otherwise serialize blob writers/GC)
    /// so no concurrent writer can link a reference to the newly created hash first.
    pub fn cleanup_created(&self, blob_root: Option<&std::path::Path>) {
        let Some(root) = blob_root else {
            return;
        };
        for (created, path) in [
            (self.text_blob_created, self.text_blob_path.as_deref()),
            (self.html_blob_created, self.html_blob_path.as_deref()),
            (self.rtf_blob_created, self.rtf_blob_path.as_deref()),
        ] {
            if created {
                if let Some(rel) = path {
                    let _ = crate::clipboard::remove_blob(root, rel);
                }
            }
        }
    }
}

pub fn prepare_external_blobs(
    blob_root: Option<&std::path::Path>,
    text: &str,
    formatting: Option<&ClipboardTextFormatting>,
) -> Result<PreparedExternalBlobs, String> {
    let mut prepared = PreparedExternalBlobs::default();
    let (_, text_blob_path, text_blob_bytes, text_blob_created) =
        prepare_text_storage_with_status(blob_root, text)?;
    prepared.text_blob_path = text_blob_path;
    prepared.text_blob_bytes = text_blob_bytes;
    prepared.text_blob_created = text_blob_created;

    let html = formatting.and_then(|value| value.html.as_deref());
    let rtf = formatting.and_then(|value| value.rtf.as_deref());
    match prepare_binary_storage_with_status(blob_root, html) {
        Ok((_, path, bytes, created)) => {
            prepared.html_blob_path = path;
            prepared.html_blob_bytes = bytes;
            prepared.html_blob_created = created;
        }
        Err(error) => {
            prepared.cleanup_created(blob_root);
            return Err(error);
        }
    }
    match prepare_binary_storage_with_status(blob_root, rtf) {
        Ok((_, path, bytes, created)) => {
            prepared.rtf_blob_path = path;
            prepared.rtf_blob_bytes = bytes;
            prepared.rtf_blob_created = created;
        }
        Err(error) => {
            prepared.cleanup_created(blob_root);
            return Err(error);
        }
    }
    Ok(prepared)
}

fn prepare_text_storage_with_status<'a>(
    blob_root: Option<&std::path::Path>,
    text: &'a str,
) -> Result<(&'a str, Option<String>, i64, bool), String> {
    if let Some(root) = blob_root {
        if text.len() > crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES {
            let (rel, created) = crate::clipboard::store_blob_with_status(root, text.as_bytes())?;
            return Ok(("", Some(rel), text.len() as i64, created));
        }
    }
    Ok((text, None, 0, false))
}

pub(super) type BinaryStoragePlan<'a> = (Option<&'a [u8]>, Option<String>, i64);
type BinaryStoragePlanWithStatus<'a> = (Option<&'a [u8]>, Option<String>, i64, bool);
type FormattingMigrationRow = (i64, Option<Vec<u8>>, Option<Vec<u8>>);
type FormattingQueryRow = (
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<String>,
    Option<String>,
);

pub(super) fn prepare_binary_storage<'a>(
    blob_root: Option<&std::path::Path>,
    bytes: Option<&'a [u8]>,
) -> Result<BinaryStoragePlan<'a>, String> {
    let (stored, blob, len, _) = prepare_binary_storage_with_status(blob_root, bytes)?;
    Ok((stored, blob, len))
}

fn prepare_binary_storage_with_status<'a>(
    blob_root: Option<&std::path::Path>,
    bytes: Option<&'a [u8]>,
) -> Result<BinaryStoragePlanWithStatus<'a>, String> {
    let Some(data) = bytes else {
        return Ok((None, None, 0, false));
    };
    if let Some(root) = blob_root {
        if data.len() > crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES {
            let (rel, created) = crate::clipboard::store_blob_with_status(root, data)?;
            return Ok((None, Some(rel), data.len() as i64, created));
        }
    }
    Ok((Some(data), None, 0, false))
}

pub(super) fn hydrate_text(
    blob_root: Option<&std::path::Path>,
    inline_text: String,
    blob_path: Option<String>,
) -> Result<String, String> {
    let Some(rel) = blob_path else {
        return Ok(inline_text);
    };
    let root = blob_root.ok_or("storage_corrupt")?;
    let bytes = crate::clipboard::read_blob(root, &rel, MAX_TEXT_BYTES)?;
    String::from_utf8(bytes).map_err(|_| "storage_corrupt".into())
}

pub(super) fn hydrate_binary(
    blob_root: Option<&std::path::Path>,
    inline_bytes: Option<Vec<u8>>,
    blob_path: Option<String>,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, String> {
    if let Some(rel) = blob_path {
        let root = blob_root.ok_or("storage_corrupt")?;
        return crate::clipboard::read_blob(root, &rel, max_bytes).map(Some);
    }
    Ok(inline_bytes)
}

pub(super) fn migrate_v19(
    connection: &mut Connection,
    blob_root: Option<&std::path::Path>,
) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    if !has_column(&tx, "clipboard_contents", "text_blob_path")? {
        tx.execute(
            "ALTER TABLE clipboard_contents ADD COLUMN text_blob_path TEXT",
            [],
        )
        .map_err(storage_error)?;
    }
    if !has_column(&tx, "clipboard_contents", "text_blob_bytes")? {
        tx.execute(
            "ALTER TABLE clipboard_contents ADD COLUMN text_blob_bytes INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(storage_error)?;
    }
    if has_table(&tx, "clipboard_text_formatting")?
        && !has_column(&tx, "clipboard_text_formatting", "html_blob_path")?
    {
        tx.execute_batch(&format!(
            "CREATE TABLE clipboard_text_formatting_v19 (
                sequence INTEGER PRIMARY KEY REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
                html BLOB CHECK(html IS NULL OR (typeof(html)='blob' AND length(html) BETWEEN 1 AND {MAX_RICH_TEXT_BYTES})),
                rtf BLOB CHECK(rtf IS NULL OR (typeof(rtf)='blob' AND length(rtf) BETWEEN 1 AND {MAX_RICH_TEXT_BYTES})),
                html_blob_path TEXT,
                html_blob_bytes INTEGER NOT NULL DEFAULT 0,
                rtf_blob_path TEXT,
                rtf_blob_bytes INTEGER NOT NULL DEFAULT 0,
                CHECK(html IS NOT NULL OR html_blob_path IS NOT NULL OR rtf IS NOT NULL OR rtf_blob_path IS NOT NULL)
            );
            INSERT INTO clipboard_text_formatting_v19(sequence, html, rtf)
                SELECT sequence, html, rtf FROM clipboard_text_formatting;
            DROP TABLE clipboard_text_formatting;
            ALTER TABLE clipboard_text_formatting_v19 RENAME TO clipboard_text_formatting;"
        ))
        .map_err(storage_error)?;
    }

    if let Some(root) = blob_root {
        const MIGRATE_V19_BATCH_LIMIT: i64 = 16;
        let threshold = crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES as i64;
        // Stream large rows in bounded batches by sequence so upgrading a DB with
        // many multi-MiB rows never materializes the full table in RAM at once.
        let mut last_text_seq = i64::MIN;
        loop {
            let batch: Vec<(i64, String)> = {
                let mut stmt = tx
                    .prepare_cached(
                        "SELECT sequence, text FROM clipboard_contents
                         WHERE sequence > ?1 AND text_blob_path IS NULL AND octet_length(text) > ?2
                         ORDER BY sequence ASC LIMIT ?3",
                    )
                    .map_err(storage_error)?;
                let rows = stmt
                    .query_map(
                        params![last_text_seq, threshold, MIGRATE_V19_BATCH_LIMIT],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .map_err(storage_error)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)?
            };
            if batch.is_empty() {
                break;
            }
            let mut upd = tx
                .prepare_cached(
                    "UPDATE clipboard_contents SET text='', text_blob_path=?2, text_blob_bytes=?3 WHERE sequence=?1",
                )
                .map_err(storage_error)?;
            for (seq, text) in batch {
                last_text_seq = seq;
                let bytes_len = text.len() as i64;
                let rel = crate::clipboard::store_blob(root, text.as_bytes())?;
                upd.execute(params![seq, rel, bytes_len])
                    .map_err(storage_error)?;
            }
        }

        if has_table(&tx, "clipboard_text_formatting")? {
            let mut last_fmt_seq = i64::MIN;
            loop {
                let batch: Vec<FormattingMigrationRow> = {
                    let mut stmt = tx
                        .prepare_cached(
                            "SELECT sequence, html, rtf FROM clipboard_text_formatting
                             WHERE sequence > ?1
                               AND ((html IS NOT NULL AND html_blob_path IS NULL AND length(html) > ?2)
                                 OR (rtf IS NOT NULL AND rtf_blob_path IS NULL AND length(rtf) > ?2))
                             ORDER BY sequence ASC LIMIT ?3",
                        )
                        .map_err(storage_error)?;
                    let rows = stmt
                        .query_map(
                            params![last_fmt_seq, threshold, MIGRATE_V19_BATCH_LIMIT],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                        )
                        .map_err(storage_error)?;
                    rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)?
                };
                if batch.is_empty() {
                    break;
                }
                let mut upd = tx
                    .prepare_cached(
                        "UPDATE clipboard_text_formatting
                         SET html=?2, html_blob_path=COALESCE(?3, html_blob_path), html_blob_bytes=CASE WHEN ?3 IS NOT NULL THEN ?4 ELSE html_blob_bytes END,
                             rtf=?5, rtf_blob_path=COALESCE(?6, rtf_blob_path), rtf_blob_bytes=CASE WHEN ?6 IS NOT NULL THEN ?7 ELSE rtf_blob_bytes END
                         WHERE sequence=?1",
                    )
                    .map_err(storage_error)?;
                for (seq, html, rtf) in batch {
                    last_fmt_seq = seq;
                    let (h_inline, h_path, h_bytes) =
                        prepare_binary_storage(Some(root), html.as_deref())?;
                    let (r_inline, r_path, r_bytes) =
                        prepare_binary_storage(Some(root), rtf.as_deref())?;
                    upd.execute(params![
                        seq, h_inline, h_path, h_bytes, r_inline, r_path, r_bytes
                    ])
                    .map_err(storage_error)?;
                }
            }
        }
    }

    tx.pragma_update(None, "user_version", 19)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

/// Schema v20:
/// - Adds partial indexes for external blob paths and `source_app_id` so blob ref-checks
///   and source app reclamation avoid full table scans.
/// - Upgrades file-backed databases to `auto_vacuum = INCREMENTAL` once so routine deletions
///   reclaim freelist pages incrementally instead of triggering full-DB blocking `VACUUM`.
///   (FTS5 `trigram` keeps default `detail=full` because SQLite requires position lists for
///   >3-char trigram phrase matching.)
pub(super) fn migrate_v20(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    if has_column(&tx, "clipboard_contents", "text_blob_path")? {
        tx.execute(
            "CREATE INDEX IF NOT EXISTS clipboard_text_blob_resources ON clipboard_contents(text_blob_path) WHERE text_blob_path IS NOT NULL",
            [],
        )
        .map_err(storage_error)?;
    }
    if has_table(&tx, "clipboard_text_formatting")?
        && has_column(&tx, "clipboard_text_formatting", "html_blob_path")?
    {
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS clipboard_html_blob_resources ON clipboard_text_formatting(html_blob_path) WHERE html_blob_path IS NOT NULL;
             CREATE INDEX IF NOT EXISTS clipboard_rtf_blob_resources ON clipboard_text_formatting(rtf_blob_path) WHERE rtf_blob_path IS NOT NULL;",
        )
        .map_err(storage_error)?;
    }
    tx.execute(
        "CREATE INDEX IF NOT EXISTS clipboard_source_app_refs ON clipboard_records(source_app_id) WHERE source_app_id IS NOT NULL",
        [],
    )
    .map_err(storage_error)?;
    tx.pragma_update(None, "user_version", 20)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v27(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS clipboard_record_bookmarks (
            record_sequence INTEGER NOT NULL REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
            bookmark_id TEXT NOT NULL REFERENCES bookmark_groups(id) ON DELETE CASCADE,
            added_at INTEGER NOT NULL,
            sort_order INTEGER NOT NULL,
            PRIMARY KEY (record_sequence, bookmark_id)
        );
        CREATE INDEX IF NOT EXISTS clipboard_record_bookmarks_by_record
            ON clipboard_record_bookmarks(record_sequence, added_at ASC);
        CREATE INDEX IF NOT EXISTS clipboard_record_bookmarks_by_group_order
            ON clipboard_record_bookmarks(bookmark_id, sort_order DESC, record_sequence DESC);",
    )
    .map_err(storage_error)?;
    if has_table(&tx, "bookmark_groups")? && has_column(&tx, "clipboard_records", "bookmark_id")? {
        tx.execute(
            "INSERT OR IGNORE INTO clipboard_record_bookmarks(record_sequence, bookmark_id, added_at, sort_order)
             SELECT r.sequence, r.bookmark_id, r.created_at,
                    CASE WHEN r.favorite_order > 0 THEN r.favorite_order ELSE r.created_at END
             FROM clipboard_records r
             JOIN bookmark_groups g ON g.id = r.bookmark_id
             WHERE r.bookmark_id IS NOT NULL",
            [],
        )
        .map_err(storage_error)?;
    }
    tx.pragma_update(None, "user_version", 27)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_v28(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS clipboard_image_meta (
            sequence INTEGER PRIMARY KEY REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
            width INTEGER CHECK(width IS NULL OR width > 0),
            height INTEGER CHECK(height IS NULL OR height > 0),
            bytes INTEGER CHECK(bytes IS NULL OR bytes > 0),
            palette TEXT CHECK(palette IS NULL OR length(palette) <= 128)
        );",
    )
    .map_err(storage_error)?;
    tx.pragma_update(None, "user_version", 28)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn migrate_legacy_bookmark_colors(connection: &Connection) -> Result<(), String> {
    if !has_table(connection, "bookmark_groups")? {
        return Ok(());
    }
    connection
        .execute(
            "UPDATE bookmark_groups
             SET color = CASE color
                 WHEN 'olive' THEN 'emerald'
                 WHEN 'indigo' THEN 'azure'
                 ELSE color
             END
             WHERE color IN ('olive', 'indigo')",
            [],
        )
        .map_err(storage_error)?;
    Ok(())
}

fn save_ocr(
    connection: &Connection,
    id: &str,
    fingerprint: Option<&str>,
    text: &str,
    has_is_image_file: bool,
) -> Result<bool, String> {
    if text.contains('\0') || text.len() > MAX_TEXT_BYTES {
        return Err("invalid_argument".into());
    }
    let sql = if has_is_image_file {
        "INSERT INTO clipboard_ocr(sequence,search_folded,original_text)
         SELECT r.sequence,?3,CASE WHEN r.kind='image' OR (r.kind='files' AND r.is_image_file=1) THEN ?4 END
         FROM clipboard_records r JOIN clipboard_contents c USING(sequence)
         WHERE r.id=?1 AND (r.kind='image' OR (r.kind='files' AND r.is_image_file=1) OR (?2 IS NULL AND r.kind='files' AND json_array_length(c.text)=1))
         AND (?2 IS NULL OR (r.fingerprint=?2 AND NOT EXISTS (SELECT 1 FROM clipboard_ocr o WHERE o.sequence=r.sequence AND o.original_text IS NOT NULL)))
         ON CONFLICT(sequence) DO UPDATE SET search_folded=excluded.search_folded,original_text=excluded.original_text"
    } else {
        "INSERT INTO clipboard_ocr(sequence,search_folded,original_text)
         SELECT r.sequence,?3,CASE WHEN r.kind='image' THEN ?4 END
         FROM clipboard_records r JOIN clipboard_contents c USING(sequence)
         WHERE r.id=?1 AND (r.kind='image' OR (?2 IS NULL AND r.kind='files' AND json_array_length(c.text)=1))
         AND (?2 IS NULL OR (r.fingerprint=?2 AND NOT EXISTS (SELECT 1 FROM clipboard_ocr o WHERE o.sequence=r.sequence AND o.original_text IS NOT NULL)))
         ON CONFLICT(sequence) DO UPDATE SET search_folded=excluded.search_folded,original_text=excluded.original_text"
    };
    let updated = connection
        .execute(sql, params![id, fingerprint, SearchProjection(text), text])
        .map_err(storage_error)?;
    Ok(updated != 0)
}

fn serialize_directory_paths(
    paths: &[String],
    directory_paths: &[String],
) -> Result<Option<String>, String> {
    if directory_paths.len() > MAX_FILE_COUNT {
        return Err("invalid_argument".into());
    }
    let path_set: std::collections::HashSet<&str> = paths.iter().map(String::as_str).collect();
    let mut seen = std::collections::HashSet::with_capacity(directory_paths.len());
    let mut normalized = Vec::new();
    for dir in directory_paths {
        if !std::path::Path::new(dir).is_absolute()
            || dir.contains('\0')
            || !path_set.contains(dir.as_str())
        {
            return Err("invalid_argument".into());
        }
        if seen.insert(dir.as_str()) {
            normalized.push(dir.clone());
        }
    }
    if normalized.is_empty() {
        return Ok(None);
    }
    let serialized = serde_json::to_string(&normalized).map_err(|_| "invalid_argument")?;
    if serialized.len() > MAX_TEXT_BYTES {
        return Err("invalid_argument".into());
    }
    Ok(Some(serialized))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardPreviewSource {
    StoredImage { relative: String },
    LocalFiles { paths: Vec<String> },
}

fn valid_file_representation_fields(
    kind: &str,
    text: &str,
    record_image_path: Option<&str>,
    representation: &ClipboardFileRepresentation,
) -> bool {
    !representation.paths.is_empty()
        && representation.paths.len() <= MAX_FILE_COUNT
        && representation
            .paths
            .iter()
            .all(|path| std::path::Path::new(path).is_absolute() && !path.contains('\0'))
        && valid_image_name(&representation.image_path)
        && match kind {
            "image" => {
                representation.paths.len() == 1
                    && record_image_path == Some(representation.image_path.as_str())
            }
            "files" => serde_json::from_str::<Vec<String>>(text)
                .is_ok_and(|paths| paths == representation.paths),
            _ => false,
        }
}

fn valid_file_representation(
    record: &ClipboardRecord,
    representation: &ClipboardFileRepresentation,
) -> bool {
    valid_file_representation_fields(
        &record.kind,
        &record.text,
        record.image_path.as_deref(),
        representation,
    )
}

fn decode(row: &Row<'_>) -> rusqlite::Result<ClipboardRecord> {
    let source: Option<String> = row.get(7)?;
    let source_app = source
        .map(|source| serde_json::from_str(&source))
        .transpose()
        .map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
    Ok(ClipboardRecord {
        id: row.get(1)?,
        kind: row.get(2)?,
        text: row.get(3)?,
        date: row.get(4)?,
        is_favorite: row.get(5)?,
        is_pinned: row.get(6)?,
        source_app,
        image_path: row.get(8)?,
        fingerprint: row.get(9)?,
    })
}

const COLUMNS: &str =
    "r.sequence,r.id,r.kind,c.text,r.date,r.is_favorite,r.is_pinned,a.payload,r.image_path,r.fingerprint";

fn image_referenced(connection: &Connection, path: &str) -> Result<bool, String> {
    connection.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM clipboard_records WHERE image_path=?1 UNION ALL SELECT 1 FROM clipboard_file_representations WHERE image_path=?1)",
    ).map_err(storage_error)?.query_row([path], |row| row.get(0)).map_err(storage_error)
}

fn blob_referenced(connection: &Connection, path: &str) -> Result<bool, String> {
    connection
        .prepare_cached(
            "SELECT EXISTS(
                SELECT 1 FROM clipboard_contents WHERE text_blob_path=?1
                UNION ALL
                SELECT 1 FROM clipboard_text_formatting WHERE html_blob_path=?1 OR rtf_blob_path=?1
            )",
        )
        .map_err(storage_error)?
        .query_row([path], |row| row.get(0))
        .map_err(storage_error)
}

pub fn orphan_clipboard_blob_bytes(
    root: &std::path::Path,
    referenced: &std::collections::HashSet<String>,
) -> u64 {
    use std::fs::{read_dir, symlink_metadata};
    let Ok(root_meta) = symlink_metadata(root) else {
        return 0;
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return 0;
    }
    let Ok(buckets) = read_dir(root) else {
        return 0;
    };
    let mut total = 0u64;
    for bucket in buckets.flatten() {
        let bucket_path = bucket.path();
        let Ok(bucket_meta) = symlink_metadata(&bucket_path) else {
            continue;
        };
        if bucket_meta.file_type().is_symlink() || !bucket_meta.is_dir() {
            continue;
        }
        let bucket_name = bucket.file_name();
        let Some(bucket_name) = bucket_name.to_str() else {
            continue;
        };
        let Ok(entries) = read_dir(&bucket_path) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            let relative = format!("{bucket_name}/{file_name}");
            if !referenced.contains(&relative) {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

pub fn unlink_pending_clipboard_images(
    root: &std::path::Path,
    pending: Vec<(String, bool)>,
) -> (Vec<String>, bool) {
    let count = pending.len();
    let complete: Vec<_> = pending
        .into_iter()
        .filter_map(|(path, referenced)| {
            (referenced || crate::clipboard::remove_image(root, &path).is_ok()).then_some(path)
        })
        .collect();
    let failed = complete.len() != count;
    (complete, failed)
}

pub fn unlink_orphan_clipboard_blobs(
    root: &std::path::Path,
    referenced: &std::collections::HashSet<String>,
    min_age: std::time::Duration,
) -> (usize, u64) {
    let (removed, bytes, _) = unlink_orphan_clipboard_blobs_with_status(root, referenced, min_age);
    (removed, bytes)
}

pub fn unlink_orphan_clipboard_blobs_with_status(
    root: &std::path::Path,
    referenced: &std::collections::HashSet<String>,
    min_age: std::time::Duration,
) -> (usize, u64, bool) {
    use std::fs::{read_dir, remove_dir, remove_file, symlink_metadata};
    use std::time::SystemTime;
    let Ok(root_meta) = symlink_metadata(root) else {
        return (0, 0, false);
    };
    if !root_meta.is_dir() {
        return (0, 0, false);
    }
    let now = SystemTime::now();
    let mut removed_files = 0usize;
    let mut reclaimed_bytes = 0u64;
    let mut skipped_young_orphan = false;
    let Ok(buckets) = read_dir(root) else {
        return (0, 0, false);
    };
    for bucket in buckets.flatten() {
        let bucket_path = bucket.path();
        let Ok(bucket_meta) = symlink_metadata(&bucket_path) else {
            continue;
        };
        if !bucket_meta.is_dir() {
            continue;
        }
        let bucket_name = bucket.file_name();
        let Some(bucket_name) = bucket_name.to_str() else {
            continue;
        };
        let Ok(entries) = read_dir(&bucket_path) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            let relative = format!("{bucket_name}/{file_name}");
            if referenced.contains(&relative) {
                continue;
            }
            if !min_age.is_zero() {
                let old_enough = meta
                    .modified()
                    .ok()
                    .and_then(|modified| now.duration_since(modified).ok())
                    .is_some_and(|age| age >= min_age);
                if !old_enough {
                    skipped_young_orphan = true;
                    continue;
                }
            }
            let len = meta.len();
            if remove_file(&path).is_ok() {
                removed_files += 1;
                reclaimed_bytes = reclaimed_bytes.saturating_add(len);
            } else {
                skipped_young_orphan = true;
            }
        }
        let _ = remove_dir(&bucket_path);
    }
    if removed_files > 0 {
        crate::clipboard::mark_storage_disk_changed();
    }
    (removed_files, reclaimed_bytes, skipped_young_orphan)
}

pub fn unlink_orphan_clipboard_images(
    root: &std::path::Path,
    referenced: &std::collections::HashSet<String>,
    min_age: std::time::Duration,
) -> (usize, u64, Vec<String>) {
    let (removed, bytes, paths, _) =
        unlink_orphan_clipboard_images_with_status(root, referenced, min_age);
    (removed, bytes, paths)
}

pub fn unlink_orphan_clipboard_images_with_status(
    root: &std::path::Path,
    referenced: &std::collections::HashSet<String>,
    min_age: std::time::Duration,
) -> (usize, u64, Vec<String>, bool) {
    use std::fs::{read_dir, remove_dir, remove_file, symlink_metadata};
    use std::time::SystemTime;
    let origin = root.join("origin");
    let Ok(origin_meta) = symlink_metadata(&origin) else {
        return (0, 0, Vec::new(), false);
    };
    if !origin_meta.is_dir() {
        return (0, 0, Vec::new(), false);
    }
    let now = SystemTime::now();
    let mut removed_files = 0usize;
    let mut reclaimed_bytes = 0u64;
    let mut removed_paths = Vec::new();
    let mut skipped_young_orphan = false;
    let Ok(buckets) = read_dir(&origin) else {
        return (0, 0, Vec::new(), false);
    };
    for bucket in buckets.flatten() {
        let bucket_path = bucket.path();
        let Ok(bucket_meta) = symlink_metadata(&bucket_path) else {
            continue;
        };
        if !bucket_meta.is_dir() {
            continue;
        }
        let bucket_name = bucket.file_name();
        let Some(bucket_name) = bucket_name.to_str() else {
            continue;
        };
        let Ok(entries) = read_dir(&bucket_path) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            let relative = format!("origin/{bucket_name}/{file_name}");
            if referenced.contains(&relative) {
                continue;
            }
            if !min_age.is_zero() {
                let old_enough = meta
                    .modified()
                    .ok()
                    .and_then(|modified| now.duration_since(modified).ok())
                    .is_some_and(|age| age >= min_age);
                if !old_enough {
                    skipped_young_orphan = true;
                    continue;
                }
            }
            let len = meta.len();
            if remove_file(&path).is_ok() {
                removed_files += 1;
                reclaimed_bytes = reclaimed_bytes.saturating_add(len);
                removed_paths.push(relative);
            } else {
                skipped_young_orphan = true;
            }
        }
        if read_dir(&bucket_path)
            .ok()
            .is_some_and(|mut it| it.next().is_none())
        {
            let _ = remove_dir(&bucket_path);
        }
    }
    if removed_files > 0 {
        crate::clipboard::mark_storage_disk_changed();
    }
    (
        removed_files,
        reclaimed_bytes,
        removed_paths,
        skipped_young_orphan,
    )
}

pub(super) fn ensure_image_filter_indexes(connection: &rusqlite::Connection) -> Result<(), String> {
    if !has_column(connection, "clipboard_records", "is_image_file")? {
        return Ok(());
    }
    connection.execute_batch("CREATE INDEX IF NOT EXISTS clipboard_image_filter_order ON clipboard_records(is_pinned DESC,created_at DESC,sequence DESC) WHERE (kind='image' OR (kind='files' AND is_image_file=1));
        CREATE INDEX IF NOT EXISTS clipboard_image_filter_favorites ON clipboard_records(is_favorite,is_pinned DESC,created_at DESC,sequence DESC) WHERE (kind='image' OR (kind='files' AND is_image_file=1));").map_err(storage_error)?;
    if has_column(connection, "clipboard_records", "favorite_order")? {
        connection
            .execute_batch(
                "CREATE INDEX IF NOT EXISTS clipboard_image_filter_favorites_order ON clipboard_records(favorite_order DESC,sequence DESC) WHERE is_favorite=1 AND is_pinned=0 AND (kind='image' OR (kind='files' AND is_image_file=1));",
            )
            .map_err(storage_error)?;
    }
    Ok(())
}

pub(super) fn has_all_filter_indexes(connection: &rusqlite::Connection) -> Result<bool, String> {
    const EXPECTED_INDEX_COUNT: i64 = 15;
    let existing: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='index' AND name IN (
                'clipboard_kind_order',
                'clipboard_kind_favorites',
                'clipboard_retention_date',
                'clipboard_nonempty_titles',
                'clipboard_kind_subtype_order',
                'clipboard_kind_subtype_favorites',
                'clipboard_image_filter_order',
                'clipboard_image_filter_favorites',
                'clipboard_favorites_order',
                'clipboard_kind_favorites_order',
                'clipboard_kind_subtype_favorites_order',
                'clipboard_image_filter_favorites_order',
                'clipboard_bookmark_order',
                'clipboard_record_bookmarks_by_record',
                'clipboard_record_bookmarks_by_group_order'
            )",
            [],
            |row| row.get(0),
        )
        .map_err(storage_error)?;
    Ok(existing == EXPECTED_INDEX_COUNT)
}

pub(super) fn ensure_filter_indexes(connection: &rusqlite::Connection) -> Result<(), String> {
    connection.execute_batch("CREATE INDEX IF NOT EXISTS clipboard_kind_order ON clipboard_records(kind,is_pinned DESC,created_at DESC,sequence DESC);
        CREATE INDEX IF NOT EXISTS clipboard_kind_favorites ON clipboard_records(kind,is_favorite,is_pinned DESC,created_at DESC,sequence DESC);
        CREATE INDEX IF NOT EXISTS clipboard_retention_date ON clipboard_records(is_favorite,is_pinned,date,sequence);").map_err(storage_error)?;
    if has_column(connection, "clipboard_records", "title")? {
        connection
            .execute_batch(
                "CREATE INDEX IF NOT EXISTS clipboard_nonempty_titles ON clipboard_records(sequence) WHERE title != '';",
            )
            .map_err(storage_error)?;
    }
    if has_column(connection, "clipboard_records", "text_subtype")? {
        connection.execute_batch("CREATE INDEX IF NOT EXISTS clipboard_kind_subtype_order ON clipboard_records(kind,text_subtype,is_pinned DESC,created_at DESC,sequence DESC);
            CREATE INDEX IF NOT EXISTS clipboard_kind_subtype_favorites ON clipboard_records(kind,text_subtype,is_favorite,is_pinned DESC,created_at DESC,sequence DESC);").map_err(storage_error)?;
    }
    ensure_image_filter_indexes(connection)?;
    if has_column(connection, "clipboard_records", "favorite_order")? {
        connection.execute_batch(
            "CREATE INDEX IF NOT EXISTS clipboard_favorites_order ON clipboard_records(favorite_order DESC,sequence DESC) WHERE is_favorite=1 AND is_pinned=0;
             CREATE INDEX IF NOT EXISTS clipboard_kind_favorites_order ON clipboard_records(kind,favorite_order DESC,sequence DESC) WHERE is_favorite=1 AND is_pinned=0;",
        )
        .map_err(storage_error)?;
        if has_column(connection, "clipboard_records", "text_subtype")? {
            connection.execute_batch(
                "CREATE INDEX IF NOT EXISTS clipboard_kind_subtype_favorites_order ON clipboard_records(kind,text_subtype,favorite_order DESC,sequence DESC) WHERE is_favorite=1 AND is_pinned=0;",
            )
            .map_err(storage_error)?;
        }
        if has_column(connection, "clipboard_records", "bookmark_id")? {
            connection.execute_batch(
                "CREATE INDEX IF NOT EXISTS clipboard_bookmark_order ON clipboard_records(bookmark_id,is_pinned DESC,favorite_order DESC,sequence DESC) WHERE bookmark_id IS NOT NULL;",
            )
            .map_err(storage_error)?;
        }
    }
    if has_table(connection, "clipboard_record_bookmarks")? {
        connection
            .execute_batch(
                "CREATE INDEX IF NOT EXISTS clipboard_record_bookmarks_by_record
                    ON clipboard_record_bookmarks(record_sequence, added_at ASC);
                 CREATE INDEX IF NOT EXISTS clipboard_record_bookmarks_by_group_order
                    ON clipboard_record_bookmarks(bookmark_id, sort_order DESC, record_sequence DESC);",
            )
            .map_err(storage_error)?;
    }
    Ok(())
}

pub(super) fn sync_title_search_index(
    connection: &mut rusqlite::Connection,
) -> Result<bool, String> {
    let has_titles_table: bool = connection
        .query_row(
            "SELECT count(*) > 0 FROM sqlite_master WHERE type='table' AND name='clipboard_titles'",
            [],
            |row| row.get(0),
        )
        .map_err(storage_error)?;
    if !has_titles_table || !has_column(connection, "clipboard_records", "title")? {
        return Ok(false);
    }

    let mut to_insert: Vec<(i64, String)> = Vec::new();
    let mut to_delete: Vec<i64> = Vec::new();

    {
        let mut missing_stmt = connection
            .prepare(
                "SELECT r.sequence, r.title
                 FROM clipboard_records r
                 LEFT JOIN clipboard_titles t ON t.sequence = r.sequence
                 WHERE r.title != '' AND t.sequence IS NULL",
            )
            .map_err(storage_error)?;
        let mut rows = missing_stmt.query([]).map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            let sequence: i64 = row.get(0).map_err(storage_error)?;
            let title: String = row.get(1).map_err(storage_error)?;
            to_insert.push((sequence, title.to_lowercase()));
        }
    }

    {
        let mut orphan_stmt = connection
            .prepare(
                "SELECT t.sequence
                 FROM clipboard_titles t
                 JOIN clipboard_records r ON r.sequence = t.sequence
                 WHERE r.title = ''",
            )
            .map_err(storage_error)?;
        let mut rows = orphan_stmt.query([]).map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            to_delete.push(row.get(0).map_err(storage_error)?);
        }
    }

    {
        let mut stale_stmt = connection
            .prepare(
                "SELECT t.sequence, r.title, t.search_folded
                 FROM clipboard_titles t
                 JOIN clipboard_records r ON r.sequence = t.sequence
                 WHERE r.title != ''",
            )
            .map_err(storage_error)?;
        let mut rows = stale_stmt.query([]).map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            let sequence: i64 = row.get(0).map_err(storage_error)?;
            let title: String = row.get(1).map_err(storage_error)?;
            let existing_folded: String = row.get(2).map_err(storage_error)?;
            let expected_folded = title.to_lowercase();
            if existing_folded != expected_folded {
                to_delete.push(sequence);
                to_insert.push((sequence, expected_folded));
            }
        }
    }

    if to_delete.is_empty() && to_insert.is_empty() {
        return Ok(false);
    }

    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    {
        let mut delete_stmt = tx
            .prepare("DELETE FROM clipboard_titles WHERE sequence=?1")
            .map_err(storage_error)?;
        for sequence in to_delete {
            delete_stmt.execute([sequence]).map_err(storage_error)?;
        }
    }
    {
        let mut insert_stmt = tx
            .prepare("INSERT INTO clipboard_titles(sequence,search_folded) VALUES(?1,?2)")
            .map_err(storage_error)?;
        for (sequence, folded) in to_insert {
            insert_stmt
                .execute(params![sequence, folded])
                .map_err(storage_error)?;
        }
    }
    tx.commit().map_err(storage_error)?;
    Ok(true)
}

// Non-indexed modes use a bounded query-local matcher without retaining user input in the DB.
const ADVANCED_MATCH: &str = "clipboard_advanced_match";

mod bookmarks;
mod records;
mod search;
mod storage;

pub use search::SourceAppMetaHooks;
#[cfg(test)]
use search::{AdvancedSearchBudget, ClipboardPageScope};
pub(crate) use storage::ensure_translation_preferences;
use storage::load_record_bookmark_ids;
pub use storage::{
    validate_clipboard_clear_group, BookmarkStorageBucket, ClipboardStorageBreakdown,
    DetailedTextBreakdown, StatusStorageBreakdown, StorageCategoryUsage, StorageCleanupPreview,
    StorageCleanupTarget, StorageStatusBucket,
};

#[cfg(test)]
mod tests;
