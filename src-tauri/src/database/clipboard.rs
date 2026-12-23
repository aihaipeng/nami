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
const MAX_DELETED_LINKS: usize = 1024;
const MAX_DELETED_LINK_BYTES: usize = 256 * 1024;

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
    use std::fs::{read_dir, remove_dir, remove_file, symlink_metadata};
    use std::time::SystemTime;
    let Ok(root_meta) = symlink_metadata(root) else {
        return (0, 0);
    };
    if !root_meta.is_dir() {
        return (0, 0);
    }
    let now = SystemTime::now();
    let mut removed_files = 0usize;
    let mut reclaimed_bytes = 0u64;
    let Ok(buckets) = read_dir(root) else {
        return (0, 0);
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
            if !min_age.is_zero() {
                let old_enough = meta
                    .modified()
                    .ok()
                    .and_then(|modified| now.duration_since(modified).ok())
                    .is_some_and(|age| age >= min_age);
                if !old_enough {
                    continue;
                }
            }
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            let relative = format!("{bucket_name}/{file_name}");
            if referenced.contains(&relative) {
                continue;
            }
            let len = meta.len();
            if remove_file(&path).is_ok() {
                removed_files += 1;
                reclaimed_bytes = reclaimed_bytes.saturating_add(len);
            }
        }
        let _ = remove_dir(&bucket_path);
    }
    (removed_files, reclaimed_bytes)
}

pub fn unlink_orphan_clipboard_images(
    root: &std::path::Path,
    referenced: &std::collections::HashSet<String>,
    min_age: std::time::Duration,
) -> (usize, u64, Vec<String>) {
    use std::fs::{read_dir, remove_dir, remove_file, symlink_metadata};
    use std::time::SystemTime;
    let origin = root.join("origin");
    let Ok(origin_meta) = symlink_metadata(&origin) else {
        return (0, 0, Vec::new());
    };
    if !origin_meta.is_dir() {
        return (0, 0, Vec::new());
    }
    let now = SystemTime::now();
    let mut removed_files = 0usize;
    let mut reclaimed_bytes = 0u64;
    let mut removed_paths = Vec::new();
    let Ok(buckets) = read_dir(&origin) else {
        return (0, 0, Vec::new());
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
            if !min_age.is_zero() {
                let old_enough = meta
                    .modified()
                    .ok()
                    .and_then(|modified| now.duration_since(modified).ok())
                    .is_some_and(|age| age >= min_age);
                if !old_enough {
                    continue;
                }
            }
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            let relative = format!("origin/{bucket_name}/{file_name}");
            if referenced.contains(&relative) {
                continue;
            }
            let len = meta.len();
            if remove_file(&path).is_ok() {
                removed_files += 1;
                reclaimed_bytes = reclaimed_bytes.saturating_add(len);
                removed_paths.push(relative);
            }
        }
        if read_dir(&bucket_path)
            .ok()
            .is_some_and(|mut it| it.next().is_none())
        {
            let _ = remove_dir(&bucket_path);
        }
    }
    (removed_files, reclaimed_bytes, removed_paths)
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
    let has_is_image_file = has_column(connection, "clipboard_records", "is_image_file")?;
    if has_is_image_file {
        connection.execute_batch("CREATE INDEX IF NOT EXISTS clipboard_image_filter_order ON clipboard_records(is_pinned DESC,created_at DESC,sequence DESC) WHERE (kind='image' OR (kind='files' AND is_image_file=1));
            CREATE INDEX IF NOT EXISTS clipboard_image_filter_favorites ON clipboard_records(is_favorite,is_pinned DESC,created_at DESC,sequence DESC) WHERE (kind='image' OR (kind='files' AND is_image_file=1));").map_err(storage_error)?;
    }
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
        if has_is_image_file {
            connection.execute_batch(
                "CREATE INDEX IF NOT EXISTS clipboard_image_filter_favorites_order ON clipboard_records(favorite_order DESC,sequence DESC) WHERE is_favorite=1 AND is_pinned=0 AND (kind='image' OR (kind='files' AND is_image_file=1));",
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

enum AdvancedMatch {
    Fuzzy(Vec<char>),
    Regex(regex::Regex),
}

impl AdvancedMatch {
    fn is_match(&self, text: &str) -> bool {
        match self {
            Self::Fuzzy(needle) => {
                let mut chars = text.chars();
                needle.iter().all(|&wanted| chars.any(|ch| ch == wanted))
            }
            Self::Regex(regex) => regex.is_match(text),
        }
    }
}

pub struct SourceAppMetaHooks<'a> {
    pub lookup: &'a dyn Fn(i64) -> Option<serde_json::Value>,
    pub store: &'a dyn Fn(i64, serde_json::Value) -> serde_json::Value,
}

#[derive(Clone, Copy)]
struct ClipboardPageScope<'a> {
    favorites_only: bool,
    bookmark_id: Option<&'a str>,
    kind: Option<&'a str>,
    direction: ClipboardPageDirection,
    cursor: Option<&'a ClipboardCursor>,
    limit: usize,
    pinned: Option<bool>,
    ordinary_offset: Option<usize>,
}

struct AdvancedSearchBudget {
    remaining: AtomicUsize,
    deadline: Instant,
    exhausted: AtomicBool,
    timed_out: AtomicBool,
}

impl Default for AdvancedSearchBudget {
    fn default() -> Self {
        Self {
            remaining: AtomicUsize::new(128 * 1024 * 1024),
            deadline: Instant::now() + Duration::from_secs(2),
            exhausted: AtomicBool::new(false),
            timed_out: AtomicBool::new(false),
        }
    }
}

struct ClipboardSearch<'a> {
    needle: &'a str,
    options: ClipboardSearchOptions,
    advanced: bool,
}

impl ClipboardSearch<'_> {
    // These identifiers and expressions are internal SQL, never user input.
    fn projections(
        &self,
        padded: bool,
    ) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
        let body = match (padded, self.options.mode) {
            (true, ClipboardSearchMode::Regex) => "CASE WHEN EXISTS (SELECT 1 FROM clipboard_records b WHERE b.sequence=p.sequence AND b.kind='text') THEN COALESCE(NULLIF(p.text,''),p.padded_folded,p.search_folded) ELSE p.search_folded END",
            (true, ClipboardSearchMode::Fuzzy) => "COALESCE(p.padded_folded,p.search_folded)",
            (_, ClipboardSearchMode::Fuzzy) => "p.search_folded",
            _ => "CASE WHEN EXISTS (SELECT 1 FROM clipboard_records b WHERE b.sequence=p.sequence AND b.kind='text') THEN COALESCE(NULLIF(p.text,''),p.search_folded) ELSE p.search_folded END",
        };
        [
            (
                self.options.body,
                "clipboard_contents",
                "clipboard_search",
                body,
            ),
            (
                self.options.note,
                "clipboard_titles",
                "clipboard_title_search",
                "(SELECT n.title FROM clipboard_records n WHERE n.sequence=p.sequence)",
            ),
            (
                self.options.image_text,
                "clipboard_ocr",
                "clipboard_ocr_search",
                "COALESCE(p.original_text,p.search_folded)",
            ),
        ]
        .into_iter()
        .filter_map(|(enabled, table, index, original)| enabled.then_some((table, index, original)))
    }

    fn predicate(&self, table: &str, original: &str) -> String {
        match self.options.mode {
            // UTF-8 is self-synchronizing, so byte-level BLOB instr matches exact codepoint
            // substrings while letting SQLite use SIMD memchr instead of scalar UTF-8 counting.
            ClipboardSearchMode::Exact => {
                "instr(CAST(p.search_folded AS BLOB),CAST(:needle AS BLOB))>0".into()
            }
            ClipboardSearchMode::Fuzzy if table != "clipboard_contents" => {
                format!("{ADVANCED_MATCH}(p.search_folded)")
            }
            ClipboardSearchMode::Fuzzy | ClipboardSearchMode::Regex => {
                format!("{ADVANCED_MATCH}({original})")
            }
            ClipboardSearchMode::Mixed => unreachable!(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCategoryUsage {
    pub bytes: u64,
    pub count: u64,
}

impl StorageCategoryUsage {
    pub fn add(&mut self, count: u64, bytes: u64) {
        self.count = self.count.saturating_add(count);
        self.bytes = self.bytes.saturating_add(bytes);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailedTextBreakdown {
    pub plain_text: StorageCategoryUsage,
    pub link: StorageCategoryUsage,
    pub email: StorageCategoryUsage,
    pub color: StorageCategoryUsage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusStorageBreakdown {
    pub ordinary: StorageCategoryUsage,
    pub bookmarked: StorageCategoryUsage,
    pub pinned: StorageCategoryUsage,
    pub pinned_bookmarked: StorageCategoryUsage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardStorageBreakdown {
    pub text: StorageCategoryUsage,
    pub image: StorageCategoryUsage,
    pub files: StorageCategoryUsage,
    pub detailed: DetailedTextBreakdown,
    pub status: StatusStorageBreakdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageStatusBucket {
    Ordinary = 0,
    Bookmarked = 1,
    Pinned = 2,
    PinnedBookmarked = 3,
}

impl StorageStatusBucket {
    pub const fn merge(self, is_pinned: bool, is_favorite: bool) -> Self {
        let bits = (self as u8) | if is_favorite { 1 } else { 0 } | if is_pinned { 2 } else { 0 };
        match bits {
            0 => Self::Ordinary,
            1 => Self::Bookmarked,
            2 => Self::Pinned,
            _ => Self::PinnedBookmarked,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StorageCleanupTarget {
    All,
    Text,
    PlainText,
    Image,
    Files,
    Link,
    Email,
    Color,
    Ordinary,
    Pinned,
    Bookmarks,
}

impl StorageCleanupTarget {
    fn tag(self) -> u8 {
        match self {
            Self::All => 11,
            Self::Text => 1,
            Self::PlainText => 2,
            Self::Image => 3,
            Self::Files => 4,
            Self::Link => 5,
            Self::Email => 6,
            Self::Color => 7,
            Self::Ordinary => 8,
            Self::Pinned => 9,
            Self::Bookmarks => 10,
        }
    }

    fn is_content_type(self) -> bool {
        matches!(
            self,
            Self::Text
                | Self::PlainText
                | Self::Image
                | Self::Files
                | Self::Link
                | Self::Email
                | Self::Color
        )
    }

    fn where_sql(self, has_text_subtype: bool) -> &'static str {
        match self {
            Self::All => "1=1",
            Self::Text => "r.kind = 'text'",
            Self::PlainText => {
                if has_text_subtype {
                    "r.kind = 'text' AND (r.text_subtype IS NULL OR r.text_subtype = '')"
                } else {
                    "r.kind = 'text'"
                }
            }
            Self::Image => "r.kind = 'image'",
            Self::Files => "r.kind = 'files'",
            Self::Link => {
                if has_text_subtype {
                    "r.kind = 'text' AND r.text_subtype = 'link'"
                } else {
                    "0"
                }
            }
            Self::Email => {
                if has_text_subtype {
                    "r.kind = 'text' AND r.text_subtype = 'email'"
                } else {
                    "0"
                }
            }
            Self::Color => {
                if has_text_subtype {
                    "r.kind = 'text' AND r.text_subtype = 'color'"
                } else {
                    "0"
                }
            }
            Self::Ordinary => "1=1",
            Self::Pinned => "r.is_pinned = 1",
            Self::Bookmarks => "r.is_favorite = 1",
        }
    }

    fn supports_protected_split(self) -> bool {
        self.is_content_type() || self == Self::Ordinary
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkStorageBucket {
    pub id: Option<String>,
    pub name: String,
    pub color: Option<String>,
    pub count: u64,
    pub bytes: u64,
}

pub struct ClipboardCleanupOutcome {
    pub removed: usize,
    pub unreferenced_images: Vec<String>,
    pub removed_files: bool,
    pub unreferenced_blobs: Vec<String>,
    pub removed_links: Vec<String>,
    pub removed_links_overflowed: bool,
}

pub struct StorageCleanupApplyOutcome {
    pub removed: usize,
    pub unreferenced_images: Vec<String>,
    pub removed_files: bool,
    pub unreferenced_blobs: Vec<String>,
    pub deleted_groups: usize,
    pub removed_links: Vec<String>,
    pub removed_links_overflowed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCleanupPreview {
    pub token: String,
    pub count: usize,
    pub bytes: u64,
    pub protected_count: usize,
    pub protected_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bookmarks: Option<Vec<BookmarkStorageBucket>>,
}

impl ClipboardStorageBreakdown {
    pub fn total_bytes(&self) -> u64 {
        self.text
            .bytes
            .saturating_add(self.image.bytes)
            .saturating_add(self.files.bytes)
    }
}

impl HistoryDatabase {
    pub fn clipboard_page(
        &self,
        query: &str,
        favorites_only: bool,
        cursor: Option<&ClipboardCursor>,
        limit: usize,
    ) -> Result<ClipboardPage, String> {
        self.clipboard_page_filtered(query, favorites_only, None, cursor, limit)
    }

    pub fn clipboard_page_filtered(
        &self,
        query: &str,
        favorites_only: bool,
        kind: Option<&str>,
        cursor: Option<&ClipboardCursor>,
        limit: usize,
    ) -> Result<ClipboardPage, String> {
        self.clipboard_page_with_search(
            query,
            favorites_only,
            kind,
            cursor,
            limit,
            ClipboardSearchOptions::default(),
        )
    }

    pub fn clipboard_page_with_search(
        &self,
        query: &str,
        favorites_only: bool,
        kind: Option<&str>,
        cursor: Option<&ClipboardCursor>,
        limit: usize,
        options: ClipboardSearchOptions,
    ) -> Result<ClipboardPage, String> {
        self.clipboard_page_with_bookmark(query, favorites_only, None, kind, cursor, limit, options)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn clipboard_page_with_bookmark(
        &self,
        query: &str,
        favorites_only: bool,
        bookmark_id: Option<&str>,
        kind: Option<&str>,
        cursor: Option<&ClipboardCursor>,
        limit: usize,
        options: ClipboardSearchOptions,
    ) -> Result<ClipboardPage, String> {
        self.clipboard_keyset_page(
            query,
            favorites_only,
            bookmark_id,
            kind,
            cursor,
            limit,
            options,
            ClipboardPageDirection::Older,
        )
        .map(|result| result.page)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn clipboard_keyset_page(
        &self,
        query: &str,
        favorites_only: bool,
        bookmark_id: Option<&str>,
        kind: Option<&str>,
        cursor: Option<&ClipboardCursor>,
        limit: usize,
        options: ClipboardSearchOptions,
        direction: ClipboardPageDirection,
    ) -> Result<ClipboardKeysetPage, String> {
        self.clipboard_keyset_page_with_offset(
            query,
            favorites_only,
            bookmark_id,
            kind,
            cursor,
            limit,
            options,
            direction,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn clipboard_keyset_page_with_offset(
        &self,
        query: &str,
        favorites_only: bool,
        bookmark_id: Option<&str>,
        kind: Option<&str>,
        cursor: Option<&ClipboardCursor>,
        limit: usize,
        options: ClipboardSearchOptions,
        direction: ClipboardPageDirection,
        ordinary_offset: Option<usize>,
    ) -> Result<ClipboardKeysetPage, String> {
        self.clipboard_keyset_page_with_source_cache(
            query,
            favorites_only,
            bookmark_id,
            kind,
            cursor,
            limit,
            options,
            direction,
            ordinary_offset,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn clipboard_keyset_page_with_source_cache(
        &self,
        query: &str,
        favorites_only: bool,
        bookmark_id: Option<&str>,
        kind: Option<&str>,
        cursor: Option<&ClipboardCursor>,
        limit: usize,
        options: ClipboardSearchOptions,
        direction: ClipboardPageDirection,
        ordinary_offset: Option<usize>,
        source_cache: Option<&SourceAppMetaHooks<'_>>,
    ) -> Result<ClipboardKeysetPage, String> {
        if direction == ClipboardPageDirection::Newer && cursor.is_none_or(|c| c.pinned) {
            return Err("invalid_argument".into());
        }
        if ordinary_offset.is_some()
            && (cursor.is_some() || direction == ClipboardPageDirection::Newer)
        {
            return Err("invalid_argument".into());
        }
        if query.chars().count() > 4096 || !(1..=200).contains(&limit) || !options.has_scope() {
            return Err("invalid_argument".into());
        }
        if kind.is_some_and(|kind| {
            !["text", "image", "files", "link", "email", "color"].contains(&kind)
        }) {
            return Err("invalid_argument".into());
        }
        if bookmark_id.is_some_and(|id| id.is_empty() || id.len() > 160 || id.contains('\0')) {
            return Err("invalid_argument".into());
        }
        let query = query.trim();
        let scope = ClipboardPageScope {
            direction,
            favorites_only,
            bookmark_id,
            kind,
            cursor,
            limit,
            pinned: None,
            ordinary_offset,
        };
        let budget = OnceCell::new();
        if options.mode != ClipboardSearchMode::Mixed || query.is_empty() {
            let mode = if query.is_empty() {
                ClipboardSearchMode::Exact
            } else {
                options.mode
            };
            return self.clipboard_page_for_mode(
                query,
                ClipboardSearchOptions { mode, ..options },
                scope,
                &budget,
                None,
                source_cache,
            );
        }

        // Check pinned record existence explicitly via covering index.
        let has_pinned_records: bool = self
            .connection
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM clipboard_records WHERE is_pinned=1)")
            .map_err(storage_error)?
            .query_row([], |row| row.get(0))
            .map_err(storage_error)?;
        // Track whether the whole-table FTS5 trigram probe already proved 0 exact matches so
        // the ordinary section does not re-run the identical empty FTS5 probe.
        let exact_fts_empty = std::cell::Cell::new(false);

        // Resolve the rule before slicing by cursor, independently for each visual section.
        let section = |scope| {
            if !exact_fts_empty.get() {
                let page = self.clipboard_page_for_mode(
                    query,
                    ClipboardSearchOptions {
                        mode: ClipboardSearchMode::Exact,
                        ..options
                    },
                    scope,
                    &budget,
                    Some(&exact_fts_empty),
                    source_cache,
                )?;
                if page.page.total_records > 0 {
                    return Ok(page);
                }
            }
            self.clipboard_page_for_mode(
                query,
                ClipboardSearchOptions {
                    mode: ClipboardSearchMode::Fuzzy,
                    ..options
                },
                scope,
                &budget,
                None,
                source_cache,
            )
        };
        let can_cache_counts = self.sync_count_cache()?;
        let pinned_key = CountCacheKey {
            favorites_only,
            bookmark_id: bookmark_id.map(str::to_owned),
            kind: kind.map(str::to_owned),
            pinned: Some(true),
            query: query.to_lowercase(),
            search_options: options,
        };
        let skip_pinned_rows =
            cursor.is_some_and(|c| !c.pinned) && direction == ClipboardPageDirection::Older;
        if ordinary_offset.is_some() || skip_pinned_rows {
            let pinned_total = if has_pinned_records {
                if let Some(cached) = can_cache_counts
                    .then(|| self.cached_count(&pinned_key))
                    .flatten()
                {
                    cached
                } else {
                    let count = section(ClipboardPageScope {
                        pinned: Some(true),
                        cursor: None,
                        limit: 1,
                        ordinary_offset: None,
                        ..scope
                    })?
                    .page
                    .total_records;
                    if can_cache_counts {
                        self.store_cached_count(pinned_key, count);
                    }
                    count
                }
            } else {
                0
            };
            let mut ordinary = section(ClipboardPageScope {
                pinned: Some(false),
                ..scope
            })?;
            ordinary.page.total_records += pinned_total;
            return Ok(ordinary);
        }
        let mut pinned = if has_pinned_records {
            let page = section(ClipboardPageScope {
                pinned: Some(true),
                ..scope
            })?;
            if can_cache_counts {
                self.store_cached_count(pinned_key, page.page.total_records);
            }
            page
        } else {
            ClipboardKeysetPage::default()
        };
        let remaining = limit - pinned.page.records.len();
        let ordinary = section(ClipboardPageScope {
            pinned: Some(false),
            limit: remaining.max(1),
            ..scope
        })?;
        pinned.page.total_records += ordinary.page.total_records;
        if remaining == 0 {
            pinned.page.has_more |= !ordinary.page.records.is_empty();
        } else {
            pinned.page.has_more |= ordinary.page.has_more;
            pinned.first_ordinary_cursor = ordinary.first_ordinary_cursor;
            pinned.last_ordinary_cursor = ordinary.last_ordinary_cursor;
            pinned.page.cursor = ordinary.page.cursor.or(pinned.page.cursor);
            pinned.page.records.extend(ordinary.page.records);
            pinned.page.sources.extend(ordinary.page.sources);
        }
        Ok(pinned)
    }

    fn clipboard_page_for_mode(
        &self,
        query: &str,
        options: ClipboardSearchOptions,
        scope: ClipboardPageScope<'_>,
        budget: &OnceCell<Arc<AdvancedSearchBudget>>,
        exact_fts_empty: Option<&std::cell::Cell<bool>>,
        source_cache: Option<&SourceAppMetaHooks<'_>>,
    ) -> Result<ClipboardKeysetPage, String> {
        let folded = (options.mode != ClipboardSearchMode::Regex).then(|| query.to_lowercase());
        let needle = folded.as_deref().unwrap_or(query);
        let search = ClipboardSearch {
            needle,
            options,
            advanced: !query.is_empty() && options.mode != ClipboardSearchMode::Exact,
        };
        if !search.advanced {
            return self.query_clipboard_page(&search, scope, exact_fts_empty, source_cache);
        }
        let matcher = match options.mode {
            ClipboardSearchMode::Fuzzy => AdvancedMatch::Fuzzy(needle.chars().collect()),
            ClipboardSearchMode::Regex => AdvancedMatch::Regex(
                regex::RegexBuilder::new(needle)
                    .size_limit(1024 * 1024)
                    .dfa_size_limit(1024 * 1024)
                    .build()
                    .map_err(|_| "clipboard_invalid_regex")?,
            ),
            ClipboardSearchMode::Exact | ClipboardSearchMode::Mixed => unreachable!(),
        };
        let budget = budget.get_or_init(|| Arc::new(AdvancedSearchBudget::default()));
        let shared_budget = Arc::clone(budget);
        self.connection
            .create_scalar_function(
                ADVANCED_MATCH,
                1,
                FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY,
                move |ctx| {
                    let text = ctx
                        .get_raw(0)
                        .as_str()
                        .map_err(|_| rusqlite::Error::InvalidQuery)?;
                    let remaining = shared_budget.remaining.load(Ordering::Relaxed);
                    if Instant::now() >= shared_budget.deadline {
                        shared_budget.timed_out.store(true, Ordering::Relaxed);
                        return Err(rusqlite::Error::InvalidQuery);
                    }
                    if text.len() > remaining {
                        shared_budget.exhausted.store(true, Ordering::Relaxed);
                        return Err(rusqlite::Error::InvalidQuery);
                    }
                    shared_budget
                        .remaining
                        .store(remaining - text.len(), Ordering::Relaxed);
                    Ok(matcher.is_match(text))
                },
            )
            .map_err(storage_error)?;
        let result = self.query_clipboard_page(&search, scope, None, source_cache);
        self.connection
            .remove_function(ADVANCED_MATCH, 1)
            .map_err(storage_error)?;
        if budget.timed_out.load(Ordering::Relaxed) {
            return Err("clipboard_search_timeout".into());
        }
        if budget.exhausted.load(Ordering::Relaxed) {
            return Err("clipboard_search_too_broad".into());
        }
        result
    }

    fn query_clipboard_page(
        &self,
        search: &ClipboardSearch<'_>,
        scope: ClipboardPageScope<'_>,
        exact_fts_empty: Option<&std::cell::Cell<bool>>,
        source_cache: Option<&SourceAppMetaHooks<'_>>,
    ) -> Result<ClipboardKeysetPage, String> {
        let ClipboardPageScope {
            direction,
            favorites_only,
            bookmark_id,
            kind,
            cursor,
            limit,
            pinned,
            ordinary_offset,
        } = scope;
        let needle = search.needle;
        let schema = self.schema_flags()?;
        let effective_favorites = favorites_only || bookmark_id.is_some();
        let is_text_subtype_filter = matches!(kind, Some("link" | "email" | "color"));
        let is_image_filter = kind == Some("image") && schema.has_is_image_file;
        let kind_filter = match kind {
            None => "",
            Some("image") if schema.has_is_image_file => {
                " AND (kind='image' OR (kind='files' AND is_image_file=1))"
            }
            Some("link" | "email" | "color") if schema.has_text_subtype => {
                " AND kind='text' AND text_subtype=:subtype"
            }
            Some("link" | "email" | "color") => " AND 0",
            Some(_) => " AND kind=:kind",
        };
        let short_literal = !search.advanced && needle.chars().nth(2).is_none();
        let indexed = !search.advanced && !short_literal && !needle.contains('\0');
        let favorite = if bookmark_id.is_some() {
            if schema.has_bookmark_groups && schema.has_record_bookmarks {
                " AND EXISTS (SELECT 1 FROM clipboard_record_bookmarks bm WHERE bm.record_sequence=clipboard_records.sequence AND bm.bookmark_id=:bookmark_id)"
            } else if schema.has_bookmark_groups {
                " AND bookmark_id=:bookmark_id"
            } else {
                " AND 0"
            }
        } else if favorites_only {
            " AND is_favorite=1"
        } else {
            ""
        };
        let pin = match pinned {
            Some(true) => " AND is_pinned=1",
            Some(false) => " AND is_pinned=0",
            None => "",
        };
        let unfiltered =
            !favorites_only && bookmark_id.is_none() && kind.is_none() && pinned.is_none();
        let matched = format!("\"{}\"", needle.replace('"', "\"\""));
        let candidates = if indexed {
            search
                .projections(schema.has_padded_folded)
                .map(|(_, index, _)| {
                    format!("SELECT rowid AS sequence FROM {index} WHERE {index} MATCH :match")
                })
                .collect::<Vec<_>>()
                .join(" UNION ALL ")
        } else {
            String::new()
        };
        // Keep probe, count and page on one WAL snapshot. Reuse only complete
        // candidate sets; a full probe still takes the broad search path.
        let _snapshot = (indexed && self.connection.is_autocommit())
            .then(|| self.connection.unchecked_transaction())
            .transpose()
            .map_err(storage_error)?;
        let hits: Option<String> = if indexed {
            let sql = format!("SELECT CASE WHEN count(*) < 1024 THEN json_group_array(sequence) END FROM ({candidates} LIMIT 1024)");
            let hits: Option<String> = self
                .connection
                .prepare_cached(&sql)
                .map_err(storage_error)?
                .query_row([&matched], |row| row.get(0))
                .map_err(storage_error)?;
            if hits.as_deref() == Some("[]") {
                if let Some(flag) = exact_fts_empty {
                    flag.set(true);
                }
                return Ok(ClipboardKeysetPage::default());
            }
            hits
        } else {
            None
        };
        let broad = indexed && hits.is_none();
        const HIT_IDS: &str = "SELECT value AS sequence FROM json_each(:hits)";
        let mut filter = String::new();
        if !needle.is_empty() {
            if hits.is_some() {
                filter.push_str(&format!(" AND sequence IN ({HIT_IDS})"));
            } else {
                let literals = search.projections(schema.has_padded_folded).map(|(table, _, original)| {
                    let predicate = search.predicate(table, original);
                    format!("EXISTS (SELECT 1 FROM {table} p WHERE p.sequence=clipboard_records.sequence AND {predicate})")
                }).collect::<Vec<_>>().join(" OR ");
                filter.push_str(&format!(" AND ({literals})"));
            }
        }
        let image_text_match = if !needle.is_empty() && search.options.image_text {
            format!(
                "EXISTS (SELECT 1 FROM clipboard_ocr p WHERE p.sequence=r.sequence AND {})",
                search.predicate("clipboard_ocr", "COALESCE(p.original_text,p.search_folded)")
            )
        } else {
            "0".into()
        };
        let hint = if is_image_filter && bookmark_id.is_none() && !(indexed && !broad) {
            if favorites_only {
                " INDEXED BY clipboard_image_filter_favorites"
            } else {
                " INDEXED BY clipboard_image_filter_order"
            }
        } else if broad && bookmark_id.is_none() {
            if is_text_subtype_filter && schema.has_text_subtype {
                if favorites_only {
                    " INDEXED BY clipboard_kind_subtype_favorites"
                } else {
                    " INDEXED BY clipboard_kind_subtype_order"
                }
            } else if kind.is_some() && favorites_only {
                " INDEXED BY clipboard_kind_favorites"
            } else if kind.is_some() {
                " INDEXED BY clipboard_kind_order"
            } else if favorites_only {
                " INDEXED BY clipboard_favorites"
            } else {
                " INDEXED BY clipboard_order"
            }
        } else {
            ""
        };
        let has_file_paths = if schema.has_file_representations {
            "r.kind='image' AND EXISTS (SELECT 1 FROM clipboard_file_representations f WHERE f.sequence=r.sequence)"
        } else {
            "0"
        };
        let has_rich_text = if schema.has_text_formatting {
            "r.kind='text' AND EXISTS (SELECT 1 FROM clipboard_text_formatting t WHERE t.sequence=r.sequence)"
        } else {
            "0"
        };
        let image_text_empty = if schema.has_ocr_original && schema.has_is_image_file {
            "(r.kind='image' OR (r.kind='files' AND r.is_image_file=1)) AND EXISTS (SELECT 1 FROM clipboard_ocr o WHERE o.sequence=r.sequence AND o.original_text IS NOT NULL AND trim(o.original_text)='')"
        } else if schema.has_ocr_original {
            "r.kind='image' AND EXISTS (SELECT 1 FROM clipboard_ocr o WHERE o.sequence=r.sequence AND o.original_text IS NOT NULL AND trim(o.original_text)='')"
        } else {
            "0"
        };
        let text_subtype_col = if schema.has_text_subtype {
            "r.text_subtype"
        } else {
            "NULL"
        };
        let is_image_file_col = if schema.has_is_image_file {
            "r.is_image_file"
        } else {
            "0"
        };
        let mut base_filters: Vec<(&str, &dyn rusqlite::ToSql)> = Vec::new();
        if let Some(ref bid) = scope.bookmark_id {
            if schema.has_bookmark_groups {
                base_filters.push((":bookmark_id", bid));
            }
        }
        if let Some(kind) = &kind {
            if is_text_subtype_filter {
                if schema.has_text_subtype {
                    base_filters.push((":subtype", kind));
                }
            } else if !is_image_filter {
                base_filters.push((":kind", kind));
            }
        }
        let mut filters = base_filters.clone();
        if !needle.is_empty() {
            let needs_needle_in_page =
                !search.advanced && (!indexed || broad || search.options.image_text);
            if needs_needle_in_page {
                filters.push((":needle", &needle));
            }
            if let Some(ids) = &hits {
                filters.push((":hits", ids));
            }
        }
        let matches = if hits.is_some() {
            Some(HIT_IDS.to_owned())
        } else if broad {
            Some(candidates)
        } else if !needle.is_empty()
            && !search.advanced
            && !(short_literal && pinned == Some(true) && search.options.body)
        {
            Some(
                search
                    .projections(schema.has_padded_folded)
                    .map(|(table, _, original)| {
                        let predicate = search.predicate(table, original);
                        format!("SELECT p.sequence FROM {table} p WHERE {predicate}")
                    })
                    .collect::<Vec<_>>()
                    .join(" UNION ALL "),
            )
        } else {
            None
        };
        let count_rows = |extra_pin: &str, count_unfiltered: bool| -> Result<usize, String> {
            let mut count_filters = base_filters.clone();
            if !needle.is_empty() && !search.advanced {
                if let Some(ids) = &hits {
                    count_filters.push((":hits", ids));
                } else if broad {
                    count_filters.push((":match", &matched));
                } else {
                    count_filters.push((":needle", &needle));
                }
            }
            let sql = match &matches {
                Some(matches) if count_unfiltered => {
                    format!("SELECT count(DISTINCT sequence) FROM ({matches})")
                }
                Some(matches) => format!(
                    "SELECT count(*) FROM clipboard_records WHERE sequence IN ({matches}){favorite}{kind_filter}{extra_pin}"
                ),
                None => format!(
                    "SELECT count(*) FROM clipboard_records WHERE 1=1{favorite}{kind_filter}{extra_pin}{filter}"
                ),
            };
            self.connection
                .prepare_cached(&sql)
                .map_err(storage_error)?
                .query_row(count_filters.as_slice(), |row| row.get::<_, i64>(0))
                .map_err(storage_error)
                .map(|count| count as usize)
        };
        let total_records = if needle.is_empty() && unfiltered && !self.read_only {
            self.clipboard_total_records
        } else {
            let can_cache_total = self.sync_count_cache()?;
            let cache_key = if needle.is_empty() {
                CountCacheKey {
                    favorites_only,
                    bookmark_id: bookmark_id.map(str::to_owned),
                    kind: kind.map(str::to_owned),
                    pinned,
                    ..CountCacheKey::unfiltered()
                }
            } else {
                CountCacheKey {
                    favorites_only,
                    bookmark_id: bookmark_id.map(str::to_owned),
                    kind: kind.map(str::to_owned),
                    pinned,
                    query: needle.to_owned(),
                    search_options: search.options,
                }
            };
            if let Some(cached) = can_cache_total
                .then(|| self.cached_count(&cache_key))
                .flatten()
            {
                cached
            } else {
                let count = count_rows(pin, unfiltered)?;
                if can_cache_total {
                    self.store_cached_count(cache_key, count);
                }
                count
            }
        };
        let newer = direction == ClipboardPageDirection::Newer;
        if total_records == 0 || (newer && pinned == Some(true)) {
            return Ok(ClipboardKeysetPage {
                page: ClipboardPage {
                    total_records,
                    ..Default::default()
                },
                ordinary_offset: ordinary_offset.map(|_| 0),
                ..Default::default()
            });
        }
        let fav_order_col = if schema.has_favorite_order {
            "r.favorite_order"
        } else {
            "0"
        };
        let bookmark_id_col = if schema.has_bookmark_groups {
            "r.bookmark_id"
        } else {
            "NULL"
        };
        let mut records = Vec::with_capacity(limit);
        let mut record_sequences = Vec::with_capacity(limit);
        let mut out_cursor = None;
        let mut has_more = false;
        let mut first_ordinary = None;
        let run_section = |hint: &str,
                           keyset_where: &str,
                           extra_where: &str,
                           order_inner: &str,
                           order_outer: &str,
                           use_favorite_cursor: bool,
                           use_bookmark_order: bool,
                           start_pinned: Option<i64>,
                           start_primary: i64,
                           start_sequence: i64,
                           section_limit: usize,
                           offset: usize,
                           records: &mut Vec<crate::clipboard::ClipboardSummary>,
                           record_sequences: &mut Vec<i64>,
                           out_cursor: &mut Option<ClipboardCursor>,
                           first_ordinary: &mut Option<ClipboardCursor>,
                           has_more: &mut bool|
         -> Result<(), String> {
            let offset_clause = if offset > 0 { " OFFSET :offset" } else { "" };
            let sql = if use_bookmark_order {
                let cmp = if newer { ">" } else { "<" };
                let dir = if newer { "ASC" } else { "DESC" };
                let extra_filter = if kind_filter.is_empty() && filter.is_empty() {
                    String::new()
                } else {
                    format!(
                        " AND r.sequence IN (SELECT sequence FROM clipboard_records WHERE 1=1{kind_filter}{filter})"
                    )
                };
                format!(
                    "SELECT r.sequence,r.id,r.kind,r.summary,r.date,r.is_favorite,r.is_pinned,r.source_app_id,r.created_at,r.title,{image_text_match},{has_file_paths},{has_rich_text},{image_text_empty},{text_subtype_col},bm.sort_order,{bookmark_id_col},{is_image_file_col} \
                     FROM clipboard_record_bookmarks bm \
                     JOIN clipboard_records r ON r.sequence=bm.record_sequence \
                     WHERE bm.bookmark_id=:bookmark_id AND r.is_pinned=0 \
                       AND (bm.sort_order,bm.record_sequence){cmp}(:created,:sequence){extra_filter} \
                     ORDER BY bm.sort_order {dir},bm.record_sequence {dir} LIMIT :limit{offset_clause}"
                )
            } else {
                format!(
                    "SELECT r.sequence,r.id,r.kind,r.summary,r.date,r.is_favorite,r.is_pinned,r.source_app_id,r.created_at,r.title,{image_text_match},{has_file_paths},{has_rich_text},{image_text_empty},{text_subtype_col},{fav_order_col},{bookmark_id_col},{is_image_file_col} FROM clipboard_records r WHERE r.sequence IN (SELECT sequence FROM clipboard_records{hint} WHERE {keyset_where}{favorite}{kind_filter}{extra_where}{filter} ORDER BY {order_inner} LIMIT :limit{offset_clause}) ORDER BY {order_outer}"
                )
            };
            let mut statement = self
                .connection
                .prepare_cached(&sql)
                .map_err(storage_error)?;
            let take = section_limit as i64 + 1;
            let offset_val = offset as i64;
            let mut bindings: Vec<(&str, &dyn rusqlite::ToSql)> =
                Vec::with_capacity(5 + filters.len());
            if let Some(ref pinned_val) = start_pinned {
                bindings.push((":pinned", pinned_val));
            }
            bindings.push((":created", &start_primary));
            bindings.push((":sequence", &start_sequence));
            bindings.push((":limit", &take));
            if offset > 0 {
                bindings.push((":offset", &offset_val));
            }
            bindings.extend_from_slice(&filters);
            let mut rows = statement
                .query(bindings.as_slice())
                .map_err(storage_error)?;
            let mut taken = 0usize;
            while let Some(row) = rows.next().map_err(storage_error)? {
                if taken == section_limit {
                    *has_more = true;
                    break;
                }
                taken += 1;
                let seq: i64 = row.get(0).map_err(storage_error)?;
                let kind: String = row.get(2).map_err(storage_error)?;
                let text_subtype = if kind == "text" {
                    row.get::<_, Option<String>>(14)
                        .map_err(storage_error)?
                        .filter(|value| !value.is_empty())
                } else {
                    None
                };
                let is_image_file =
                    kind == "files" && row.get::<_, i64>(17).map_err(storage_error)? != 0;
                let legacy_bookmark_id: Option<String> = row.get(16).map_err(storage_error)?;
                let record = crate::clipboard::ClipboardSummary {
                    title: row.get(9).map_err(storage_error)?,
                    id: row.get(1).map_err(storage_error)?,
                    kind,
                    text_subtype,
                    text: row.get(3).map_err(storage_error)?,
                    date: row.get(4).map_err(storage_error)?,
                    is_favorite: row.get(5).map_err(storage_error)?,
                    bookmark_id: legacy_bookmark_id,
                    bookmark_ids: Vec::new(),
                    is_pinned: row.get(6).map_err(storage_error)?,
                    source_app_id: row.get(7).map_err(storage_error)?,
                    image_text_match: row.get(10).map_err(storage_error)?,
                    has_file_paths: row.get(11).map_err(storage_error)?,
                    has_rich_text: row.get(12).map_err(storage_error)?,
                    image_text_empty: row.get(13).map_err(storage_error)?,
                    is_image_file,
                };
                *out_cursor = Some(ClipboardCursor {
                    pinned: record.is_pinned,
                    created_at: row.get(8).map_err(storage_error)?,
                    sequence: seq,
                    favorite_order: use_favorite_cursor
                        .then(|| row.get(15).map_err(storage_error))
                        .transpose()?,
                });
                if !record.is_pinned && first_ordinary.is_none() {
                    *first_ordinary = out_cursor.clone();
                }
                records.push(record);
                record_sequences.push(seq);
            }
            #[cfg(test)]
            {
                drop(rows);
                tests::capture_keyset_sql(&statement);
            }
            Ok(())
        };
        let mut resolved_offset = ordinary_offset.unwrap_or(0);
        let run_page_query = |offset: usize,
                              records: &mut Vec<crate::clipboard::ClipboardSummary>,
                              record_sequences: &mut Vec<i64>,
                              out_cursor: &mut Option<ClipboardCursor>,
                              first_ordinary: &mut Option<ClipboardCursor>,
                              has_more: &mut bool|
         -> Result<(), String> {
            if effective_favorites && schema.has_favorite_order {
                let use_bookmark_join = bookmark_id.is_some()
                    && schema.has_bookmark_groups
                    && schema.has_record_bookmarks;
                let fav_order_hint = if bookmark_id.is_some() || (indexed && !broad) {
                    ""
                } else if is_image_filter {
                    " INDEXED BY clipboard_image_filter_favorites_order"
                } else if is_text_subtype_filter && schema.has_text_subtype {
                    " INDEXED BY clipboard_kind_subtype_favorites_order"
                } else if kind.is_some() {
                    " INDEXED BY clipboard_kind_favorites_order"
                } else {
                    " INDEXED BY clipboard_favorites_order"
                };
                let run_pinned = ordinary_offset.is_none()
                    && !newer
                    && pinned.is_none_or(|value| value)
                    && cursor.is_none_or(|c| c.pinned);
                if run_pinned {
                    let start_created = cursor.map_or(i64::MAX, |c| c.created_at);
                    let start_seq = cursor.map_or(i64::MAX, |c| c.sequence);
                    run_section(
                        hint,
                        "(created_at,sequence)<(:created,:sequence)",
                        " AND is_pinned=1",
                        "created_at DESC,sequence DESC",
                        "r.created_at DESC,r.sequence DESC",
                        false,
                        false,
                        None,
                        start_created,
                        start_seq,
                        limit,
                        0,
                        records,
                        record_sequences,
                        out_cursor,
                        first_ordinary,
                        has_more,
                    )?;
                }
                let run_unpinned = pinned != Some(true) && !*has_more;
                if run_unpinned {
                    let remaining = limit - records.len();
                    let (start_fav, start_seq) = if let Some(c) = cursor.filter(|c| !c.pinned) {
                        (c.favorite_order.unwrap_or(c.created_at), c.sequence)
                    } else if newer {
                        (0, 0)
                    } else {
                        (i64::MAX, i64::MAX)
                    };
                    run_section(
                        fav_order_hint,
                        if newer {
                            "(favorite_order,sequence)>(:created,:sequence)"
                        } else {
                            "(favorite_order,sequence)<(:created,:sequence)"
                        },
                        " AND is_pinned=0",
                        if newer {
                            "favorite_order ASC,sequence ASC"
                        } else {
                            "favorite_order DESC,sequence DESC"
                        },
                        if newer {
                            "r.favorite_order ASC,r.sequence ASC"
                        } else {
                            "r.favorite_order DESC,r.sequence DESC"
                        },
                        true,
                        use_bookmark_join,
                        None,
                        start_fav,
                        start_seq,
                        remaining,
                        offset,
                        records,
                        record_sequences,
                        out_cursor,
                        first_ordinary,
                        has_more,
                    )?;
                }
            } else if newer {
                let anchor = cursor.ok_or("invalid_argument")?;
                run_section(
                    hint,
                    "(created_at,sequence)>(:created,:sequence)",
                    " AND is_pinned=0",
                    "created_at ASC,sequence ASC",
                    "r.created_at ASC,r.sequence ASC",
                    false,
                    false,
                    None,
                    anchor.created_at,
                    anchor.sequence,
                    limit,
                    0,
                    records,
                    record_sequences,
                    out_cursor,
                    first_ordinary,
                    has_more,
                )?;
            } else {
                let start_pinned = cursor.map_or(2i64, |c| i64::from(c.pinned));
                let start_created = cursor.map_or(i64::MAX, |c| c.created_at);
                let start_seq = cursor.map_or(i64::MAX, |c| c.sequence);
                let extra_pin = if ordinary_offset.is_some() {
                    " AND is_pinned=0"
                } else {
                    pin
                };
                run_section(
                    hint,
                    "(is_pinned,created_at,sequence)<(:pinned,:created,:sequence)",
                    extra_pin,
                    "is_pinned DESC,created_at DESC,sequence DESC",
                    "r.is_pinned DESC,r.created_at DESC,r.sequence DESC",
                    false,
                    false,
                    Some(start_pinned),
                    start_created,
                    start_seq,
                    limit,
                    offset,
                    records,
                    record_sequences,
                    out_cursor,
                    first_ordinary,
                    has_more,
                )?;
            }
            Ok(())
        };
        run_page_query(
            resolved_offset,
            &mut records,
            &mut record_sequences,
            &mut out_cursor,
            &mut first_ordinary,
            &mut has_more,
        )?;
        if ordinary_offset.is_some()
            && records.is_empty()
            && resolved_offset > 0
            && total_records > 0
        {
            let ordinary_total = count_rows(" AND is_pinned=0", false)?;
            let clamped = ordinary_total.saturating_sub(limit);
            if clamped < resolved_offset {
                resolved_offset = clamped;
                out_cursor = None;
                has_more = false;
                first_ordinary = None;
                run_page_query(
                    resolved_offset,
                    &mut records,
                    &mut record_sequences,
                    &mut out_cursor,
                    &mut first_ordinary,
                    &mut has_more,
                )?;
            }
        }
        let mut last_ordinary = out_cursor.as_ref().filter(|c| !c.pinned).cloned();
        if newer {
            // SQLite sought the nearest newer neighbors in ascending order, not display order.
            records.reverse();
            record_sequences.reverse();
            std::mem::swap(&mut first_ordinary, &mut last_ordinary);
            out_cursor = last_ordinary.clone();
        }
        if schema.has_record_bookmarks {
            let fav_seqs: Vec<i64> = records
                .iter()
                .zip(record_sequences.iter())
                .filter_map(|(rec, &seq)| rec.is_favorite.then_some(seq))
                .collect();
            if !fav_seqs.is_empty() {
                let mut map = load_record_bookmark_ids(&self.connection, &fav_seqs)?;
                for (rec, &seq) in records.iter_mut().zip(record_sequences.iter()) {
                    if let Some(ids) = map.remove(&seq) {
                        rec.bookmark_id = ids.last().cloned();
                        rec.bookmark_ids = ids;
                    } else if let Some(ref bid) = rec.bookmark_id {
                        rec.bookmark_ids = vec![bid.clone()];
                    }
                }
            }
        } else {
            for rec in &mut records {
                if let Some(ref bid) = rec.bookmark_id {
                    rec.bookmark_ids = vec![bid.clone()];
                }
            }
        }
        let mut sources = std::collections::BTreeMap::new();
        let mut source_ids: Vec<i64> = records
            .iter()
            .filter_map(|record| record.source_app_id)
            .collect();
        source_ids.sort_unstable();
        source_ids.dedup();
        let total_source_ids = source_ids.len();
        let missing_ids = if let Some(cache) = source_cache {
            let mut missing = Vec::new();
            for id in source_ids {
                if let Some(cached) = (cache.lookup)(id) {
                    sources.insert(id, cached);
                } else {
                    missing.push(id);
                }
            }
            missing
        } else {
            source_ids
        };
        if missing_ids.len() == 1 {
            let id = missing_ids[0];
            let json: String = self
                .connection
                .prepare_cached("SELECT payload FROM source_apps WHERE id=?1")
                .map_err(storage_error)?
                .query_row([id], |row| row.get(0))
                .map_err(storage_error)?;
            let value = serde_json::from_str(&json).map_err(|_| "storage_corrupt")?;
            let value = match source_cache {
                Some(cache) => (cache.store)(id, value),
                None => value,
            };
            sources.insert(id, value);
        } else if !missing_ids.is_empty() {
            let placeholders = vec!["?"; missing_ids.len()].join(",");
            let sql = format!("SELECT id, payload FROM source_apps WHERE id IN ({placeholders})");
            let mut stmt = self.connection.prepare(&sql).map_err(storage_error)?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(missing_ids.iter()), |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(storage_error)?;
            for row in rows {
                let (id, json) = row.map_err(storage_error)?;
                let value = serde_json::from_str(&json).map_err(|_| "storage_corrupt")?;
                let value = match source_cache {
                    Some(cache) => (cache.store)(id, value),
                    None => value,
                };
                sources.insert(id, value);
            }
            if sources.len() != total_source_ids {
                return Err("storage_corrupt".into());
            }
        }
        Ok(ClipboardKeysetPage {
            page: ClipboardPage {
                records,
                cursor: out_cursor,
                has_more,
                total_records,
                sources,
            },
            first_ordinary_cursor: first_ordinary,
            last_ordinary_cursor: last_ordinary,
            ordinary_offset: ordinary_offset.map(|_| resolved_offset),
        })
    }

    pub fn clipboard_record(&self, id: &str) -> Result<ClipboardRecord, String> {
        let has_blobs = self.schema_flags()?.has_external_blobs;
        let sql = if has_blobs {
            format!("SELECT {COLUMNS},c.text_blob_path FROM clipboard_records r JOIN clipboard_contents c USING(sequence) LEFT JOIN source_apps a ON a.id=r.source_app_id WHERE r.id=?1")
        } else {
            format!("SELECT {COLUMNS},NULL FROM clipboard_records r JOIN clipboard_contents c USING(sequence) LEFT JOIN source_apps a ON a.id=r.source_app_id WHERE r.id=?1")
        };
        let (mut record, blob_path): (ClipboardRecord, Option<String>) = self
            .connection
            .prepare_cached(&sql)
            .map_err(storage_error)?
            .query_row([id], |row| Ok((decode(row)?, row.get(10)?)))
            .optional()
            .map_err(storage_error)?
            .ok_or_else(|| "not_found".to_owned())?;
        record.text = hydrate_text(self.blob_root.as_deref(), record.text, blob_path)?;
        Ok(record)
    }

    /// Reads only `(kind, hydrated_text)` without joining `source_apps` or querying bookmarks.
    pub fn clipboard_kind_and_text(&self, id: &str) -> Result<(String, String), String> {
        let has_blobs = self.schema_flags()?.has_external_blobs;
        let sql = if has_blobs {
            "SELECT r.kind,c.text,c.text_blob_path FROM clipboard_records r JOIN clipboard_contents c USING(sequence) WHERE r.id=?1"
        } else {
            "SELECT r.kind,c.text,NULL FROM clipboard_records r JOIN clipboard_contents c USING(sequence) WHERE r.id=?1"
        };
        let (kind, inline_text, blob_path): (String, String, Option<String>) = self
            .connection
            .prepare_cached(sql)
            .map_err(storage_error)?
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()
            .map_err(storage_error)?
            .ok_or_else(|| "not_found".to_owned())?;
        let text = hydrate_text(self.blob_root.as_deref(), inline_text, blob_path)?;
        Ok((kind, text))
    }

    /// Lightweight media preview lookup that avoids reading or parsing `source_apps`.
    pub fn clipboard_preview_source(&self, id: &str) -> Result<ClipboardPreviewSource, String> {
        let schema = self.schema_flags()?;
        let blob_col = if schema.has_external_blobs {
            "CASE WHEN r.kind='files' THEN c.text_blob_path ELSE NULL END"
        } else {
            "NULL"
        };
        let (rep_col, join_clause) = if schema.has_file_representations {
            (
                "f.paths, f.image_path",
                "LEFT JOIN clipboard_file_representations f ON f.sequence=r.sequence",
            )
        } else {
            ("NULL, NULL", "")
        };
        let sql = format!(
            "SELECT r.kind, r.image_path, CASE WHEN r.kind='files' THEN c.text ELSE '' END, {blob_col}, {rep_col} \
             FROM clipboard_records r \
             JOIN clipboard_contents c USING(sequence) \
             {join_clause} \
             WHERE r.id=?1"
        );
        let (kind, record_image_path, inline_text, blob_path, rep_paths, rep_image_path): (
            String,
            Option<String>,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        ) = self
            .connection
            .prepare_cached(&sql)
            .map_err(storage_error)?
            .query_row([id], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .optional()
            .map_err(storage_error)?
            .ok_or_else(|| "not_found".to_owned())?;
        let rep = match (rep_paths, rep_image_path) {
            (Some(paths_json), Some(image_path)) => {
                if paths_json.len() > MAX_TEXT_BYTES {
                    return Err("storage_corrupt".into());
                }
                let paths: Vec<String> =
                    serde_json::from_str(&paths_json).map_err(|_| "storage_corrupt")?;
                Some(ClipboardFileRepresentation { paths, image_path })
            }
            (None, None) => None,
            _ => return Err("storage_corrupt".into()),
        };
        match kind.as_str() {
            "image" => {
                if let Some(representation) = rep {
                    if !valid_file_representation_fields(
                        "image",
                        "",
                        record_image_path.as_deref(),
                        &representation,
                    ) {
                        return Err("storage_corrupt".into());
                    }
                    return Ok(ClipboardPreviewSource::StoredImage {
                        relative: representation.image_path,
                    });
                }
                let relative = record_image_path.ok_or("storage_corrupt")?;
                Ok(ClipboardPreviewSource::StoredImage { relative })
            }
            "files" => {
                let text = hydrate_text(self.blob_root.as_deref(), inline_text, blob_path)?;
                if let Some(representation) = rep {
                    if !valid_file_representation_fields(
                        "files",
                        &text,
                        record_image_path.as_deref(),
                        &representation,
                    ) {
                        return Err("storage_corrupt".into());
                    }
                    return Ok(ClipboardPreviewSource::LocalFiles {
                        paths: representation.paths,
                    });
                }
                let paths: Vec<String> =
                    serde_json::from_str(&text).map_err(|_| "storage_corrupt")?;
                Ok(ClipboardPreviewSource::LocalFiles { paths })
            }
            _ => Err("invalid_argument".into()),
        }
    }

    pub fn clipboard_preview_link(&self, id: &str) -> Result<Option<String>, String> {
        // The preview IPC only reads the active, fully migrated history database.
        const SQL: &str = "SELECT c.text, c.text_blob_path FROM clipboard_records r
             JOIN clipboard_contents c USING(sequence)
             WHERE r.id=?1 AND r.kind='text' AND r.text_subtype='link' AND octet_length(c.text)<=?2";
        let row = self
            .connection
            .prepare_cached(SQL)
            .map_err(storage_error)?
            .query_row(params![id, MAX_TEXT_BYTES as i64], |row| {
                let blob_path: Option<String> = row.get(1)?;
                if blob_path.is_some() {
                    return Ok((None, blob_path));
                }
                let value = row.get_ref(0)?;
                let inline = value.as_str().map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(0, value.data_type(), Box::new(error))
                })?;
                let trimmed = bounded_preview_link_text(inline, true);
                Ok((trimmed.map(str::to_owned), None))
            })
            .optional()
            .map_err(storage_error)?;
        let Some((inline, blob_path)) = row else {
            return Ok(None);
        };
        if let Some(path) = blob_path {
            return Ok(self
                .blob_root()
                .and_then(|root| crate::clipboard::read_link_blob(root, &path))
                .filter(|text| bounded_preview_link_text(text, true).is_some()));
        }
        Ok(inline)
    }

    /// Reads lightweight record metadata without touching `clipboard_contents` or external blobs.
    pub fn clipboard_record_meta(&self, id: &str) -> Result<ClipboardRecordMeta, String> {
        let has_text_subtype = self.schema_flags()?.has_text_subtype;
        let sql = if has_text_subtype {
            "SELECT id,kind,text_subtype,is_favorite,is_pinned,image_path FROM clipboard_records WHERE id=?1"
        } else {
            "SELECT id,kind,'',is_favorite,is_pinned,image_path FROM clipboard_records WHERE id=?1"
        };
        self.connection
            .prepare_cached(sql)
            .map_err(storage_error)?
            .query_row([id], |row| {
                let raw_subtype: String = row.get(2)?;
                Ok(ClipboardRecordMeta {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    text_subtype: (!raw_subtype.is_empty()).then_some(raw_subtype),
                    is_favorite: row.get(3)?,
                    is_pinned: row.get(4)?,
                    image_path: row.get(5)?,
                })
            })
            .optional()
            .map_err(storage_error)?
            .ok_or_else(|| "not_found".to_owned())
    }

    fn clipboard_record_with_known_text(
        &self,
        id: &str,
        known_text: String,
    ) -> Result<ClipboardRecord, String> {
        let mut record = self
            .connection
            .prepare_cached(
                "SELECT r.sequence,r.id,r.kind,'',r.date,r.is_favorite,r.is_pinned,a.payload,r.image_path,r.fingerprint \
                 FROM clipboard_records r LEFT JOIN source_apps a ON a.id=r.source_app_id WHERE r.id=?1",
            )
            .map_err(storage_error)?
            .query_row([id], decode)
            .optional()
            .map_err(storage_error)?
            .ok_or_else(|| "not_found".to_owned())?;
        record.text = known_text;
        Ok(record)
    }

    pub fn clipboard_insert(
        &mut self,
        record: &ClipboardRecord,
    ) -> Result<ClipboardRecord, String> {
        self.clipboard_insert_with_file_representation(record, None)
    }

    pub fn clipboard_insert_with_file_representation(
        &mut self,
        record: &ClipboardRecord,
        representation: Option<&ClipboardFileRepresentation>,
    ) -> Result<ClipboardRecord, String> {
        self.clipboard_insert_capture(record, representation, None)
    }

    pub fn clipboard_insert_capture(
        &mut self,
        record: &ClipboardRecord,
        representation: Option<&ClipboardFileRepresentation>,
        formatting: Option<&ClipboardTextFormatting>,
    ) -> Result<ClipboardRecord, String> {
        self.clipboard_insert_capture_with_dirs(record, representation, formatting, None)
    }

    pub fn clipboard_insert_capture_with_dirs(
        &mut self,
        record: &ClipboardRecord,
        representation: Option<&ClipboardFileRepresentation>,
        formatting: Option<&ClipboardTextFormatting>,
        directory_paths: Option<&[String]>,
    ) -> Result<ClipboardRecord, String> {
        self.insert_clipboard_record(
            record,
            representation,
            formatting,
            directory_paths,
            true,
            false,
            None,
        )
    }

    pub fn clipboard_insert_capture_meta_prepared(
        &mut self,
        record: &ClipboardRecord,
        representation: Option<&ClipboardFileRepresentation>,
        formatting: Option<ClipboardTextFormatting>,
        directory_paths: Option<&[String]>,
        prepared_blobs: Option<&PreparedExternalBlobs>,
    ) -> Result<ClipboardRecordMeta, String> {
        self.insert_clipboard_record_meta(
            record,
            representation,
            formatting.map(Cow::Owned),
            directory_paths,
            true,
            false,
            None,
            prepared_blobs,
        )
    }

    pub fn clipboard_directory_paths(&self, id: &str) -> Result<Vec<String>, String> {
        if !self.schema_flags()?.has_directory_paths {
            return Ok(Vec::new());
        }
        let stored: Option<Option<String>> = self
            .connection
            .prepare_cached(
                "SELECT c.directory_paths FROM clipboard_contents c JOIN clipboard_records r USING(sequence) WHERE r.id=?1 AND r.kind='files'",
            )
            .map_err(storage_error)?
            .query_row([id], |row| row.get(0))
            .optional()
            .map_err(storage_error)?;
        let Some(Some(raw)) = stored else {
            return Ok(Vec::new());
        };
        if raw.len() > MAX_TEXT_BYTES {
            return Err("storage_corrupt".into());
        }
        let dirs: Vec<String> = serde_json::from_str(&raw).map_err(|_| "storage_corrupt")?;
        if dirs.len() > MAX_FILE_COUNT
            || dirs
                .iter()
                .any(|path| !std::path::Path::new(path).is_absolute() || path.contains('\0'))
        {
            return Err("storage_corrupt".into());
        }
        Ok(dirs)
    }

    pub fn clipboard_set_directory_paths(
        &mut self,
        id: &str,
        directory_paths: &[String],
    ) -> Result<(), String> {
        let schema = self.schema_flags()?;
        if !schema.has_directory_paths {
            return Ok(());
        }
        let has_blobs = schema.has_external_blobs;
        let has_is_image_file = schema.has_is_image_file;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let (sequence, kind, inline_text, blob_path): (i64, String, String, Option<String>) = if has_blobs {
            tx.query_row(
                "SELECT r.sequence, r.kind, c.text, c.text_blob_path FROM clipboard_records r JOIN clipboard_contents c USING(sequence) WHERE r.id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
        } else {
            tx.query_row(
                "SELECT r.sequence, r.kind, c.text, NULL FROM clipboard_records r JOIN clipboard_contents c USING(sequence) WHERE r.id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
        }
        .optional()
        .map_err(storage_error)?
        .ok_or("not_found")?;
        if kind != "files" {
            return Err("invalid_argument".into());
        }
        let text = hydrate_text(self.blob_root.as_deref(), inline_text, blob_path)?;
        let paths: Vec<String> = serde_json::from_str(&text).map_err(|_| "storage_corrupt")?;
        let serialized = serialize_directory_paths(&paths, directory_paths)?;
        tx.execute(
            "UPDATE clipboard_contents SET directory_paths=?1 WHERE sequence=?2 AND directory_paths IS NOT ?1",
            params![serialized, sequence],
        )
        .map_err(storage_error)?;
        if has_is_image_file {
            let is_image_file = i64::from(crate::clipboard::is_single_image_file_paths(
                &paths,
                directory_paths,
            ));
            tx.execute(
                "UPDATE clipboard_records SET is_image_file=?1 WHERE sequence=?2 AND is_image_file<>?1",
                params![is_image_file, sequence],
            )
            .map_err(storage_error)?;
        }
        tx.commit().map_err(storage_error)
    }

    pub fn clipboard_text_formatting(
        &self,
        id: &str,
    ) -> Result<Option<ClipboardTextFormatting>, String> {
        let has_blobs = self.schema_flags()?.has_external_blobs;
        let sql = if has_blobs {
            "SELECT f.html,f.rtf,f.html_blob_path,f.rtf_blob_path FROM clipboard_text_formatting f JOIN clipboard_records r USING(sequence) WHERE r.id=?1 AND r.kind='text'"
        } else {
            "SELECT f.html,f.rtf,NULL,NULL FROM clipboard_text_formatting f JOIN clipboard_records r USING(sequence) WHERE r.id=?1 AND r.kind='text'"
        };
        let row_data: Option<FormattingQueryRow> = self
            .connection
            .prepare_cached(sql)
            .map_err(storage_error)?
            .query_row([id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()
            .map_err(storage_error)?;
        let Some((html, rtf, html_blob, rtf_blob)) = row_data else {
            return Ok(None);
        };
        let stored = ClipboardTextFormatting {
            html: hydrate_binary(
                self.blob_root.as_deref(),
                html,
                html_blob,
                MAX_RICH_TEXT_BYTES,
            )?,
            rtf: hydrate_binary(
                self.blob_root.as_deref(),
                rtf,
                rtf_blob,
                MAX_RICH_TEXT_BYTES,
            )?,
        };
        if !stored.valid() {
            return Err("storage_corrupt".into());
        }
        Ok(Some(stored))
    }

    pub fn clipboard_ocr_text(&self, id: &str) -> Result<Option<String>, String> {
        let sql = if self.schema_flags()?.has_is_image_file {
            "SELECT o.original_text FROM clipboard_ocr o JOIN clipboard_records r USING(sequence) WHERE r.id=?1 AND (r.kind='image' OR (r.kind='files' AND r.is_image_file=1)) AND o.original_text IS NOT NULL"
        } else {
            "SELECT o.original_text FROM clipboard_ocr o JOIN clipboard_records r USING(sequence) WHERE r.id=?1 AND r.kind='image' AND o.original_text IS NOT NULL"
        };
        self.connection
            .prepare_cached(sql)
            .map_err(storage_error)?
            .query_row([id], |row| row.get(0))
            .optional()
            .map_err(storage_error)
    }

    pub fn clipboard_index_image(
        &mut self,
        id: &str,
        fingerprint: &str,
        text: &str,
    ) -> Result<bool, String> {
        let has_is_image_file = self.schema_flags()?.has_is_image_file;
        save_ocr(
            &self.connection,
            id,
            Some(fingerprint),
            text,
            has_is_image_file,
        )
    }

    /// Saves the existing extracted text record and indexes its source as one change.
    pub fn clipboard_insert_ocr_result(
        &mut self,
        source_id: &str,
        record: &ClipboardRecord,
    ) -> Result<ClipboardRecord, String> {
        if record.kind != "text" || record.text.trim().is_empty() || record.text.contains('\0') {
            return Err("invalid_argument".into());
        }
        self.insert_clipboard_record(record, None, None, None, true, false, Some(source_id))
    }

    pub fn clipboard_insert_text_copy(&mut self, text: String) -> Result<ClipboardRecord, String> {
        self.clipboard_insert_text_copy_with_source(text, None)
    }

    pub fn clipboard_insert_text_copy_with_source(
        &mut self,
        text: String,
        source_app: Option<serde_json::Value>,
    ) -> Result<ClipboardRecord, String> {
        if text.is_empty() || text.contains('\0') || text.len() > MAX_TEXT_BYTES {
            return Err("invalid_argument".into());
        }
        let has_explicit_source = source_app.is_some();
        let record = ClipboardRecord {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "text".into(),
            fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
            text,
            date: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            is_favorite: false,
            is_pinned: false,
            source_app: Some(source_app.unwrap_or_else(|| serde_json::json!({"name":"Nami"}))),
            image_path: None,
        };
        self.insert_clipboard_record(&record, None, None, None, true, !has_explicit_source, None)
    }

    pub fn clipboard_insert_translation_copy(&mut self, text: String) -> Result<(), String> {
        self.clipboard_insert_text_copy(text).map(|_| ())
    }

    pub fn clipboard_duplicate(&mut self, id: &str) -> Result<(), String> {
        self.duplicate_clipboard_record(id, false)
    }

    pub fn clipboard_duplicate_plain_text(&mut self, id: &str) -> Result<(), String> {
        self.duplicate_clipboard_record(id, true)
    }

    fn duplicate_clipboard_record(&mut self, id: &str, plain_text: bool) -> Result<(), String> {
        let mut record = self.clipboard_record(id)?;
        if plain_text && record.kind != "text" {
            return Err("invalid_argument".into());
        }
        let representation = if plain_text {
            None
        } else {
            self.clipboard_file_representation(id)?
        };
        let formatting = if plain_text {
            None
        } else {
            self.clipboard_text_formatting(id)?
        };
        let directory_paths = if !plain_text && record.kind == "files" {
            let dirs = self.clipboard_directory_paths(id)?;
            (!dirs.is_empty()).then_some(dirs)
        } else {
            None
        };
        record.id = uuid::Uuid::new_v4().to_string();
        record.date = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        record.is_favorite = false;
        record.is_pinned = false;
        if plain_text {
            record.fingerprint = crate::clipboard::fingerprint("text", record.text.as_bytes());
        }
        self.insert_clipboard_record(
            &record,
            representation.as_ref(),
            formatting.as_ref(),
            directory_paths.as_deref(),
            false,
            false,
            None,
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_clipboard_record(
        &mut self,
        record: &ClipboardRecord,
        representation: Option<&ClipboardFileRepresentation>,
        formatting: Option<&ClipboardTextFormatting>,
        directory_paths: Option<&[String]>,
        deduplicate: bool,
        preserve_duplicate_source: bool,
        ocr_source_id: Option<&str>,
    ) -> Result<ClipboardRecord, String> {
        let meta = self.insert_clipboard_record_meta(
            record,
            representation,
            formatting.map(Cow::Borrowed),
            directory_paths,
            deduplicate,
            preserve_duplicate_source,
            ocr_source_id,
            None,
        )?;
        if record.kind == "image" {
            self.clipboard_record(&meta.id)
        } else {
            self.clipboard_record_with_known_text(&meta.id, record.text.clone())
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_clipboard_record_meta(
        &mut self,
        record: &ClipboardRecord,
        representation: Option<&ClipboardFileRepresentation>,
        mut formatting: Option<Cow<'_, ClipboardTextFormatting>>,
        directory_paths: Option<&[String]>,
        deduplicate: bool,
        preserve_duplicate_source: bool,
        ocr_source_id: Option<&str>,
        prepared_blobs: Option<&PreparedExternalBlobs>,
    ) -> Result<ClipboardRecordMeta, String> {
        if record.id.is_empty()
            || !["text", "image", "files"].contains(&record.kind.as_str())
            || record.text.len() > MAX_TEXT_BYTES
            || formatting.as_deref().is_some_and(|value| {
                record.kind != "text" || record.text.trim().is_empty() || !value.valid()
            })
            || directory_paths.is_some_and(|dirs| record.kind != "files" && !dirs.is_empty())
            || record.fingerprint.is_empty()
            || chrono::DateTime::parse_from_rfc3339(&record.date).is_err()
            || (record.kind == "image") != record.image_path.is_some()
        {
            return Err("invalid_argument".into());
        }
        let paths = representation
            .map(|representation| {
                if !valid_file_representation(record, representation) {
                    return Err("invalid_argument");
                }
                let paths =
                    serde_json::to_string(&representation.paths).map_err(|_| "invalid_argument")?;
                if paths.len() > MAX_TEXT_BYTES {
                    return Err("invalid_argument");
                }
                Ok(paths)
            })
            .transpose()?;
        let (file_paths, search_text, directory_paths_json): (
            Option<Vec<String>>,
            Cow<'_, str>,
            Option<Option<String>>,
        ) = if record.kind == "files" {
            let paths: Vec<String> =
                serde_json::from_str(&record.text).map_err(|_| "invalid_argument")?;
            if paths.is_empty()
                || paths.len() > MAX_FILE_COUNT
                || paths
                    .iter()
                    .any(|path| !std::path::Path::new(path).is_absolute())
            {
                return Err("invalid_argument".into());
            }
            let dirs_json = directory_paths
                .map(|dirs| serialize_directory_paths(&paths, dirs))
                .transpose()?;
            let joined = paths.join("\n");
            (Some(paths), Cow::Owned(joined), dirs_json)
        } else {
            let search = representation
                .filter(|_| record.kind == "image")
                .map_or_else(
                    || Cow::Borrowed(record.text.as_str()),
                    |file| Cow::Owned(file_search_name(&file.paths[0]).to_owned()),
                );
            (None, search, None)
        };
        let source = record
            .source_app
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| "invalid_argument")?;
        let created = chrono::DateTime::parse_from_rfc3339(&record.date)
            .map_err(|_| "invalid_argument")?
            .timestamp_millis();
        let schema = self.schema_flags()?;
        let has_blobs = schema.has_external_blobs;
        let blob_root = has_blobs.then_some(self.blob_root.as_deref()).flatten();
        // Persist external blobs before opening `BEGIN IMMEDIATE` so SHA-256 and `fsync`
        // never hold the SQLite write lock. Clean up newly created files if the tx fails.
        let owned_prepared = if prepared_blobs.is_none() {
            Some(prepare_external_blobs(
                blob_root,
                &record.text,
                formatting.as_deref(),
            )?)
        } else {
            None
        };
        let blobs = prepared_blobs.unwrap_or_else(|| owned_prepared.as_ref().unwrap());
        // Live captures own their buffers. The fingerprint and durable blobs are
        // complete; keep only inline bytes while SQLite builds the body index.
        if has_blobs {
            if let Some(Cow::Owned(rich)) = &mut formatting {
                if blobs.html_blob_path.is_some() {
                    rich.html = None;
                }
                if blobs.rtf_blob_path.is_some() {
                    rich.rtf = None;
                }
            }
        }
        let html = formatting
            .as_deref()
            .and_then(|value| value.html.as_deref());
        let rtf = formatting.as_deref().and_then(|value| value.rtf.as_deref());
        let stored_text = if blobs.text_blob_path.is_some() {
            ""
        } else {
            record.text.as_str()
        };
        let stored_html = if blobs.html_blob_path.is_some() {
            None
        } else {
            html
        };
        let stored_rtf = if blobs.rtf_blob_path.is_some() {
            None
        } else {
            rtf
        };
        let text_blob_path = blobs.text_blob_path.as_deref();
        let text_blob_bytes = blobs.text_blob_bytes;
        let html_blob_path = blobs.html_blob_path.as_deref();
        let html_blob_bytes = blobs.html_blob_bytes;
        let rtf_blob_path = blobs.rtf_blob_path.as_deref();
        let rtf_blob_bytes = blobs.rtf_blob_bytes;
        let has_dir_paths = schema.has_directory_paths;
        let has_text_subtype = schema.has_text_subtype;
        let has_is_image_file = schema.has_is_image_file;
        let text_subtype_opt = if record.kind == "text" {
            blobs
                .captured_subtype
                .unwrap_or_else(|| crate::clipboard::classify::classify_text_subtype(&record.text))
        } else {
            None
        };
        let text_subtype = text_subtype_opt.unwrap_or("");
        let is_image_file = i64::from(file_paths.as_deref().is_some_and(|paths| {
            crate::clipboard::is_single_image_file_paths(paths, directory_paths.unwrap_or(&[]))
        }));

        let tx_result = (|| -> Result<(ClipboardRecordMeta, bool), String> {
            let transaction = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            if let Some(ocr_source_id) = ocr_source_id {
                if !save_ocr(
                    &transaction,
                    ocr_source_id,
                    None,
                    &record.text,
                    has_is_image_file,
                )? {
                    return Err("invalid_argument".into());
                }
            }
            let source_id = if let Some(source) = source {
                transaction
                    .execute(
                        "INSERT OR IGNORE INTO source_apps(payload) VALUES(?1)",
                        [&source],
                    )
                    .map_err(storage_error)?;
                Some(
                    transaction
                        .query_row(
                            "SELECT id FROM source_apps WHERE payload=?1",
                            [&source],
                            |row| row.get::<_, i64>(0),
                        )
                        .map_err(storage_error)?,
                )
            } else {
                None
            };
            let duplicate: Option<(String, i64, bool, bool)> = if deduplicate {
                if has_blobs {
                    transaction
                        .query_row(
                            "SELECT r.id,r.sequence,r.is_favorite,r.is_pinned FROM clipboard_records r LEFT JOIN clipboard_text_formatting f USING(sequence)
                             WHERE r.fingerprint=?1 AND r.kind=?2
                               AND ((r.kind='image' AND r.image_path IS ?4)
                                 OR (r.kind!='image' AND EXISTS (SELECT 1 FROM clipboard_contents c WHERE c.sequence=r.sequence AND c.text=?3 AND c.text_blob_path IS ?7)))
                               AND f.html IS ?5 AND f.html_blob_path IS ?8
                               AND f.rtf IS ?6 AND f.rtf_blob_path IS ?9
                             ORDER BY r.sequence DESC LIMIT 1",
                            params![
                                record.fingerprint,
                                record.kind,
                                stored_text,
                                record.image_path,
                                stored_html,
                                stored_rtf,
                                text_blob_path,
                                html_blob_path,
                                rtf_blob_path
                            ],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                        )
                        .optional()
                        .map_err(storage_error)?
                } else {
                    transaction
                        .query_row(
                            "SELECT r.id,r.sequence,r.is_favorite,r.is_pinned FROM clipboard_records r LEFT JOIN clipboard_text_formatting f USING(sequence) WHERE r.fingerprint=?1 AND r.kind=?2 AND ((r.kind='image' AND r.image_path IS ?4) OR (r.kind!='image' AND EXISTS (SELECT 1 FROM clipboard_contents c WHERE c.sequence=r.sequence AND c.text=?3))) AND f.html IS ?5 AND f.rtf IS ?6 ORDER BY r.sequence DESC LIMIT 1",
                            params![record.fingerprint, record.kind, record.text, record.image_path, html, rtf],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                        )
                        .optional()
                        .map_err(storage_error)?
                }
            } else {
                None
            };
            let inserted = duplicate.is_none();
            let (id, sequence, is_favorite, is_pinned) = if let Some((
                id,
                sequence,
                is_favorite,
                is_pinned,
            )) = duplicate
            {
                let update_sql = if preserve_duplicate_source {
                    "UPDATE clipboard_records SET date=?1,source_app_id=COALESCE(source_app_id,?2),created_at=CASE WHEN is_pinned THEN created_at ELSE MAX(?4,COALESCE((SELECT MAX(created_at) FROM clipboard_records WHERE is_pinned=0 AND id<>?3),0)+1) END WHERE id=?3"
                } else {
                    "UPDATE clipboard_records SET date=?1,source_app_id=COALESCE(?2,source_app_id),created_at=CASE WHEN is_pinned THEN created_at ELSE MAX(?4,COALESCE((SELECT MAX(created_at) FROM clipboard_records WHERE is_pinned=0 AND id<>?3),0)+1) END WHERE id=?3"
                };
                transaction
                    .execute(update_sql, params![record.date, source_id, id, created])
                    .map_err(storage_error)?;
                if record.kind == "image" {
                    transaction
                        .execute(
                            "UPDATE clipboard_contents SET search_folded=?2 WHERE sequence=?1 AND search_folded<>?2",
                            params![sequence, SearchProjection(&search_text)],
                        )
                        .map_err(storage_error)?;
                } else if record.kind == "files" {
                    if has_dir_paths {
                        if let Some(dirs_json) = &directory_paths_json {
                            transaction
                                .execute(
                                    "UPDATE clipboard_contents SET directory_paths=?2 WHERE sequence=?1 AND directory_paths IS NOT ?2",
                                    params![sequence, dirs_json],
                                )
                                .map_err(storage_error)?;
                        }
                    }
                    if has_is_image_file && directory_paths.is_some() {
                        transaction
                            .execute(
                                "UPDATE clipboard_records SET is_image_file=?2 WHERE sequence=?1 AND is_image_file<>?2",
                                params![sequence, is_image_file],
                            )
                            .map_err(storage_error)?;
                    }
                }
                (id, sequence, is_favorite, is_pinned)
            } else {
                let summary = if let Some(paths) = file_paths.as_deref() {
                    build_files_summary(paths)
                } else if record.kind == "text" {
                    build_text_summary(&record.text)
                } else {
                    record.text.chars().take(TEXT_SUMMARY_MAX_CHARS).collect()
                };
                let fav_order = if record.is_favorite { created } else { 0 };
                let mut cols = vec!["id", "kind"];
                let mut vals: Vec<&dyn rusqlite::ToSql> = vec![&record.id, &record.kind];
                if has_text_subtype {
                    cols.push("text_subtype");
                    vals.push(&text_subtype);
                }
                if has_is_image_file {
                    cols.push("is_image_file");
                    vals.push(&is_image_file);
                }
                cols.extend_from_slice(&["summary", "date", "created_at"]);
                vals.extend_from_slice(&[&summary, &record.date, &created]);
                if schema.has_favorite_order {
                    cols.push("favorite_order");
                    vals.push(&fav_order);
                }
                cols.extend_from_slice(&[
                    "is_favorite",
                    "is_pinned",
                    "source_app_id",
                    "image_path",
                    "fingerprint",
                ]);
                vals.extend_from_slice(&[
                    &record.is_favorite,
                    &record.is_pinned,
                    &source_id,
                    &record.image_path,
                    &record.fingerprint,
                ]);
                let placeholders = (1..=cols.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(",");
                let insert_sql = format!(
                    "INSERT INTO clipboard_records({}) VALUES({placeholders})",
                    cols.join(",")
                );
                transaction
                    .execute(&insert_sql, vals.as_slice())
                    .map_err(storage_error)?;
                let sequence = transaction.last_insert_rowid();
                let padded = text_blob_path
                    .filter(|_| schema.has_padded_folded && record.kind == "text")
                    .and_then(|path| padded_core(&search_text).map(|core| (path, core)));
                if let Some((path, core)) = padded {
                    insert_padded_text(
                        &transaction,
                        sequence,
                        &SearchProjection(core),
                        &SearchProjection(&search_text),
                        path,
                        text_blob_bytes,
                        None,
                    )?;
                } else if has_blobs && has_dir_paths {
                    let dirs_json = directory_paths_json
                        .as_ref()
                        .and_then(|value| value.as_deref());
                    transaction
                        .execute(
                            "INSERT INTO clipboard_contents(sequence,text,search_folded,directory_paths,text_blob_path,text_blob_bytes) VALUES(?1,?2,?3,?4,?5,?6)",
                            params![
                                sequence,
                                stored_text,
                                SearchProjection(&search_text),
                                dirs_json,
                                text_blob_path,
                                text_blob_bytes
                            ],
                        )
                        .map_err(storage_error)?;
                } else if has_dir_paths {
                    let dirs_json = directory_paths_json
                        .as_ref()
                        .and_then(|value| value.as_deref());
                    transaction
                        .execute(
                            "INSERT INTO clipboard_contents(sequence,text,search_folded,directory_paths) VALUES(?1,?2,?3,?4)",
                            params![sequence, record.text, SearchProjection(&search_text), dirs_json],
                        )
                        .map_err(storage_error)?;
                } else {
                    transaction
                        .execute(
                            "INSERT INTO clipboard_contents(sequence,text,search_folded) VALUES(?1,?2,?3)",
                            params![sequence, record.text, SearchProjection(&search_text)],
                        )
                        .map_err(storage_error)?;
                }
                (
                    record.id.clone(),
                    sequence,
                    record.is_favorite,
                    record.is_pinned,
                )
            };
            if let (Some(representation), Some(paths)) = (representation, paths) {
                transaction
                    .execute(
                        "INSERT INTO clipboard_file_representations(sequence,paths,image_path) VALUES(?1,?2,?3) ON CONFLICT(sequence) DO UPDATE SET paths=excluded.paths,image_path=excluded.image_path",
                        params![sequence, paths, representation.image_path],
                    )
                    .map_err(storage_error)?;
            } else if !inserted {
                transaction
                    .execute(
                        "DELETE FROM clipboard_file_representations WHERE sequence=?1",
                        [sequence],
                    )
                    .map_err(storage_error)?;
            }
            if formatting.is_some() && inserted {
                if has_blobs {
                    transaction
                        .execute(
                            "INSERT INTO clipboard_text_formatting(sequence,html,rtf,html_blob_path,html_blob_bytes,rtf_blob_path,rtf_blob_bytes) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                            params![
                                sequence,
                                stored_html,
                                stored_rtf,
                                html_blob_path,
                                html_blob_bytes,
                                rtf_blob_path,
                                rtf_blob_bytes
                            ],
                        )
                        .map_err(storage_error)?;
                } else {
                    transaction
                        .execute(
                            "INSERT INTO clipboard_text_formatting(sequence,html,rtf) VALUES(?1,?2,?3)",
                            params![sequence, html, rtf],
                        )
                        .map_err(storage_error)?;
                }
            }
            transaction.commit().map_err(storage_error)?;
            Ok((
                ClipboardRecordMeta {
                    id,
                    kind: record.kind.clone(),
                    text_subtype: text_subtype_opt.map(str::to_owned),
                    is_favorite,
                    is_pinned,
                    image_path: record.image_path.clone(),
                },
                inserted,
            ))
        })();

        match tx_result {
            Ok((meta, inserted)) => {
                if inserted {
                    self.clipboard_total_records += 1;
                    self.invalidate_count_cache();
                }
                Ok(meta)
            }
            Err(error) => {
                if let Some(owned) = &owned_prepared {
                    owned.cleanup_created(blob_root);
                }
                Err(error)
            }
        }
    }

    fn read_raw_file_representation(
        &self,
        id: &str,
    ) -> Result<Option<ClipboardFileRepresentation>, String> {
        let stored: Option<(String, String)> = self
            .connection
            .prepare_cached(
                "SELECT f.paths,f.image_path FROM clipboard_file_representations f JOIN clipboard_records r USING(sequence) WHERE r.id=?1",
            )
            .map_err(storage_error)?
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
            .map_err(storage_error)?;
        let Some((paths, image_path)) = stored else {
            return Ok(None);
        };
        if paths.len() > MAX_TEXT_BYTES {
            return Err("storage_corrupt".into());
        }
        Ok(Some(ClipboardFileRepresentation {
            paths: serde_json::from_str(&paths).map_err(|_| "storage_corrupt")?,
            image_path,
        }))
    }

    pub fn clipboard_file_representation_for_fields(
        &self,
        id: &str,
        kind: &str,
        text: &str,
        image_path: Option<&str>,
    ) -> Result<Option<ClipboardFileRepresentation>, String> {
        let Some(representation) = self.read_raw_file_representation(id)? else {
            return Ok(None);
        };
        if !valid_file_representation_fields(kind, text, image_path, &representation) {
            return Err("storage_corrupt".into());
        }
        Ok(Some(representation))
    }

    pub fn clipboard_file_representation_for_record(
        &self,
        record: &ClipboardRecord,
    ) -> Result<Option<ClipboardFileRepresentation>, String> {
        self.clipboard_file_representation_for_fields(
            &record.id,
            &record.kind,
            &record.text,
            record.image_path.as_deref(),
        )
    }

    pub fn clipboard_file_representation(
        &self,
        id: &str,
    ) -> Result<Option<ClipboardFileRepresentation>, String> {
        let Some(representation) = self.read_raw_file_representation(id)? else {
            return Ok(None);
        };
        let record = self.clipboard_record(id)?;
        if !valid_file_representation(&record, &representation) {
            return Err("storage_corrupt".into());
        }
        Ok(Some(representation))
    }

    pub fn clipboard_image_referenced(&self, path: &str) -> Result<bool, String> {
        image_referenced(&self.connection, path)
    }

    pub fn source_app_payload(&self, id: i64) -> Result<Option<String>, String> {
        self.connection
            .prepare_cached("SELECT payload FROM source_apps WHERE id=?1")
            .map_err(storage_error)?
            .query_row([id], |row| row.get::<_, String>(0))
            .optional()
            .map_err(storage_error)
    }

    pub fn pending_clipboard_image_deletions(&self) -> Result<Vec<(String, bool)>, String> {
        let mut query = self
            .connection
            .prepare("SELECT image_path FROM clipboard_pending_image_deletions")
            .map_err(storage_error)?;
        let rows = query
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(storage_error)?;
        rows.map(|row| {
            let path = row.map_err(storage_error)?;
            let referenced = self.clipboard_image_referenced(&path)?;
            Ok((path, referenced))
        })
        .collect()
    }

    pub fn acknowledge_clipboard_image_deletions(
        &mut self,
        paths: &[String],
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        {
            let mut delete = tx
                .prepare("DELETE FROM clipboard_pending_image_deletions WHERE image_path=?1")
                .map_err(storage_error)?;
            for path in paths {
                delete.execute([path]).map_err(storage_error)?;
            }
        }
        tx.commit().map_err(storage_error)
    }

    pub fn referenced_clipboard_blobs(&self) -> Result<std::collections::HashSet<String>, String> {
        let mut set = std::collections::HashSet::new();
        let schema = self.schema_flags()?;
        if !schema.has_external_blobs {
            return Ok(set);
        }
        let mut stmt = self
            .connection
            .prepare(
                "SELECT text_blob_path FROM clipboard_contents WHERE text_blob_path IS NOT NULL
                 UNION
                 SELECT html_blob_path FROM clipboard_text_formatting WHERE html_blob_path IS NOT NULL
                 UNION
                 SELECT rtf_blob_path FROM clipboard_text_formatting WHERE rtf_blob_path IS NOT NULL",
            )
            .map_err(storage_error)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(storage_error)?;
        for row in rows {
            set.insert(row.map_err(storage_error)?);
        }
        Ok(set)
    }

    pub fn referenced_clipboard_images(&self) -> Result<std::collections::HashSet<String>, String> {
        let has_files = self.schema_flags()?.has_file_representations;
        let sql = if has_files {
            "SELECT DISTINCT image_path FROM clipboard_records WHERE image_path IS NOT NULL
             UNION
             SELECT DISTINCT image_path FROM clipboard_file_representations WHERE image_path IS NOT NULL"
        } else {
            "SELECT DISTINCT image_path FROM clipboard_records WHERE image_path IS NOT NULL"
        };
        let mut stmt = self.connection.prepare(sql).map_err(storage_error)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(storage_error)?;
        let mut paths = std::collections::HashSet::new();
        for row in rows {
            paths.insert(row.map_err(storage_error)?);
        }
        Ok(paths)
    }

    pub fn reclaim_unreferenced_source_apps(&mut self) -> Result<(usize, u64), String> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let (count, bytes): (i64, i64) = tx
            .query_row(
                "SELECT count(*), COALESCE(SUM(octet_length(payload)), 0)
                 FROM source_apps
                 WHERE id NOT IN (
                     SELECT DISTINCT source_app_id
                     FROM clipboard_records
                     WHERE source_app_id IS NOT NULL
                 )",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(storage_error)?;
        let removed = if count > 0 {
            tx.execute(
                "DELETE FROM source_apps
                 WHERE id NOT IN (
                     SELECT DISTINCT source_app_id
                     FROM clipboard_records
                     WHERE source_app_id IS NOT NULL
                 )",
                [],
            )
            .map_err(storage_error)?
        } else {
            0
        };
        tx.commit().map_err(storage_error)?;
        let _ = self
            .connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        Ok((removed, u64::try_from(bytes).unwrap_or(0)))
    }

    pub fn clipboard_detail(&self, id: &str) -> Result<crate::clipboard::ClipboardDetail, String> {
        self.clipboard_detail_with_source_id(id)
            .map(|(detail, _)| detail)
    }

    pub fn clipboard_detail_with_source_id(
        &self,
        id: &str,
    ) -> Result<(crate::clipboard::ClipboardDetail, Option<i64>), String> {
        let schema = self.schema_flags()?;
        let blob_col = if schema.has_external_blobs {
            "c.text_blob_path"
        } else {
            "NULL"
        };
        let bookmark_col = if schema.has_bookmark_groups {
            "r.bookmark_id"
        } else {
            "NULL"
        };
        let image_file_col = if schema.has_is_image_file {
            "r.is_image_file"
        } else {
            "0"
        };
        let subtype_col = if schema.has_text_subtype {
            "r.text_subtype"
        } else {
            "''"
        };
        let sql = format!(
            "SELECT {COLUMNS},{blob_col},r.title,{bookmark_col},{image_file_col},{subtype_col},r.source_app_id \
             FROM clipboard_records r \
             JOIN clipboard_contents c USING(sequence) \
             LEFT JOIN source_apps a ON a.id=r.source_app_id \
             WHERE r.id=?1"
        );
        struct ClipboardDetailRow {
            sequence: i64,
            record: ClipboardRecord,
            blob_path: Option<String>,
            title: String,
            legacy_bookmark_id: Option<String>,
            is_image_file_flag: i64,
            raw_subtype: String,
            source_app_id: Option<i64>,
        }
        let ClipboardDetailRow {
            sequence,
            mut record,
            blob_path,
            title,
            legacy_bookmark_id,
            is_image_file_flag,
            raw_subtype,
            source_app_id,
        } = self
            .connection
            .prepare_cached(&sql)
            .map_err(storage_error)?
            .query_row([id], |row| {
                Ok(ClipboardDetailRow {
                    sequence: row.get(0)?,
                    record: decode(row)?,
                    blob_path: row.get(10)?,
                    title: row.get(11)?,
                    legacy_bookmark_id: row.get(12)?,
                    is_image_file_flag: row.get(13)?,
                    raw_subtype: row.get::<_, Option<String>>(14)?.unwrap_or_default(),
                    source_app_id: row.get(15)?,
                })
            })
            .optional()
            .map_err(storage_error)?
            .ok_or_else(|| "not_found".to_owned())?;
        record.text = hydrate_text(self.blob_root.as_deref(), record.text, blob_path)?;
        let bookmark_ids = if record.is_favorite && schema.has_record_bookmarks {
            let mut stmt = self
                .connection
                .prepare_cached(
                    "SELECT bookmark_id FROM clipboard_record_bookmarks WHERE record_sequence=?1 ORDER BY added_at ASC, rowid ASC",
                )
                .map_err(storage_error)?;
            let rows = stmt
                .query_map([sequence], |row| row.get::<_, String>(0))
                .map_err(storage_error)?;
            let collected = rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)?;
            if collected.is_empty() {
                legacy_bookmark_id.clone().into_iter().collect()
            } else {
                collected
            }
        } else {
            legacy_bookmark_id.clone().into_iter().collect()
        };
        let bookmark_id = bookmark_ids.last().cloned().or(legacy_bookmark_id);
        let is_image_file = record.kind == "files"
            && if schema.has_is_image_file {
                is_image_file_flag != 0
            } else {
                let dirs = self.clipboard_directory_paths(id)?;
                let dirs_json = (!dirs.is_empty())
                    .then(|| serde_json::to_string(&dirs))
                    .transpose()
                    .map_err(|_| "storage_corrupt")?;
                crate::clipboard::is_single_image_file_record(&record.text, dirs_json.as_deref())
            };
        let text_subtype = if record.kind == "text" {
            if schema.has_text_subtype {
                (!raw_subtype.is_empty()).then_some(raw_subtype)
            } else {
                crate::clipboard::classify::classify_text_subtype(&record.text).map(str::to_string)
            }
        } else {
            None
        };
        Ok((
            crate::clipboard::ClipboardDetail {
                title,
                character_count: (record.kind == "text").then(|| record.text.chars().count()),
                image_index_status: None,
                ocr_text: None,
                open_target_kind: None,
                id: record.id,
                date: record.date,
                is_favorite: record.is_favorite,
                bookmark_id,
                bookmark_ids,
                is_pinned: record.is_pinned,
                source_app: record.source_app,
                image_path: record.image_path,
                text: record.text,
                kind: record.kind,
                text_subtype,
                width: None,
                height: None,
                size: None,
                files: Vec::new(),
                files_total_count: None,
                has_existing_file: None,
                is_image_file,
            },
            source_app_id,
        ))
    }

    pub fn clipboard_edit(
        &mut self,
        id: &str,
        title: &str,
        text: Option<&str>,
    ) -> Result<(), String> {
        self.clipboard_edit_with_outcome(id, title, text)
            .map(|_| ())
    }

    pub fn clipboard_edit_with_outcome(
        &mut self,
        id: &str,
        title: &str,
        text: Option<&str>,
    ) -> Result<ClipboardEditOutcome, String> {
        if title.chars().count() > 200
            || title.contains('\0')
            || text.is_some_and(|text| text.trim().is_empty() || text.len() > MAX_TEXT_BYTES)
        {
            return Err("invalid_argument".into());
        }
        let schema = self.schema_flags()?;
        let has_text_subtype = schema.has_text_subtype;
        let has_blobs = schema.has_external_blobs;
        let blob_root = has_blobs.then_some(self.blob_root.as_deref()).flatten();
        // Pre-persist external blob outside `BEGIN IMMEDIATE` when editing into a large body.
        let prepared_new_text = if let Some(next_text) = text {
            Some(prepare_text_storage_with_status(blob_root, next_text)?)
        } else {
            None
        };
        let tx_result = (|| -> Result<ClipboardEditOutcome, String> {
            let tx = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            let (sequence, kind, old_subtype): (i64, String, String) = if has_text_subtype {
                tx.query_row(
                    "SELECT sequence,kind,text_subtype FROM clipboard_records WHERE id=?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(storage_error)?
                .ok_or("not_found")?
            } else {
                tx.query_row(
                    "SELECT sequence,kind,'' FROM clipboard_records WHERE id=?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(storage_error)?
                .ok_or("not_found")?
            };
            if text.is_some() && kind != "text" {
                return Err("invalid_argument".into());
            }
            let mut old_blobs: Vec<String> = Vec::new();
            let mut removed_link_text = None;
            let mut text_changed = false;
            if let Some(next_text) = text {
                let (existing_inline, existing_blob, existing_blob_bytes): (
                    String,
                    Option<String>,
                    i64,
                ) = if has_blobs {
                    tx.query_row(
                        "SELECT text, text_blob_path, text_blob_bytes FROM clipboard_contents WHERE sequence=?1",
                        [sequence],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .map_err(storage_error)?
                } else {
                    tx.query_row(
                        "SELECT text, NULL, 0 FROM clipboard_contents WHERE sequence=?1",
                        [sequence],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .map_err(storage_error)?
                };
                let same_text = if let Some(ref existing_rel) = existing_blob {
                    // External blobs are always >100 KiB and never a previewable link; skip
                    // disk read + SHA-256 when byte length already differs.
                    if existing_blob_bytes as usize != next_text.len() {
                        false
                    } else if let Some((_, Some(ref next_rel), _, _)) = prepared_new_text {
                        existing_rel == next_rel
                    } else {
                        hydrate_text(
                            self.blob_root.as_deref(),
                            existing_inline,
                            Some(existing_rel.clone()),
                        )? == next_text
                    }
                } else {
                    let same = existing_inline == next_text;
                    if !same
                        && !existing_inline.is_empty()
                        && (!has_text_subtype || old_subtype == "link")
                    {
                        removed_link_text = Some(existing_inline);
                    }
                    same
                };
                if !same_text {
                    text_changed = true;
                    if let Some(rel) = existing_blob {
                        old_blobs.push(rel);
                    }
                    if has_blobs {
                        if let Some((html_b, rtf_b)) = tx
                            .query_row(
                                "SELECT html_blob_path, rtf_blob_path FROM clipboard_text_formatting WHERE sequence=?1",
                                [sequence],
                                |row| {
                                    Ok((
                                        row.get::<_, Option<String>>(0)?,
                                        row.get::<_, Option<String>>(1)?,
                                    ))
                                },
                            )
                            .optional()
                            .map_err(storage_error)?
                        {
                            for rel in [html_b, rtf_b].into_iter().flatten() {
                                old_blobs.push(rel);
                            }
                        }
                    }
                    let (stored_text, text_blob_path, text_blob_bytes, _) =
                        prepared_new_text.as_ref().unwrap();
                    tx.execute(
                        "DELETE FROM clipboard_text_formatting WHERE sequence=?1",
                        [sequence],
                    )
                    .map_err(storage_error)?;
                    // Delete/insert fires the existing external-content FTS triggers atomically.
                    tx.execute(
                        "DELETE FROM clipboard_contents WHERE sequence=?1",
                        [sequence],
                    )
                    .map_err(storage_error)?;
                    let padded = text_blob_path
                        .as_deref()
                        .filter(|_| schema.has_padded_folded)
                        .and_then(|path| padded_core(next_text).map(|core| (path, core)));
                    if let Some((path, core)) = padded {
                        insert_padded_text(
                            &tx,
                            sequence,
                            &SearchProjection(core),
                            &SearchProjection(next_text),
                            path,
                            *text_blob_bytes,
                            None,
                        )?;
                    } else if has_blobs {
                        tx.execute(
                            "INSERT INTO clipboard_contents(sequence,text,search_folded,text_blob_path,text_blob_bytes) VALUES(?1,?2,?3,?4,?5)",
                            params![
                                sequence,
                                *stored_text,
                                SearchProjection(next_text),
                                text_blob_path.as_deref(),
                                *text_blob_bytes
                            ],
                        )
                        .map_err(storage_error)?;
                    } else {
                        tx.execute(
                            "INSERT INTO clipboard_contents(sequence,text,search_folded) VALUES(?1,?2,?3)",
                            params![sequence, next_text, SearchProjection(next_text)],
                        )
                        .map_err(storage_error)?;
                    }
                    let summary = build_text_summary(next_text);
                    let fingerprint = crate::clipboard::fingerprint("text", next_text.as_bytes());
                    if has_text_subtype {
                        let text_subtype =
                            crate::clipboard::classify::classify_text_subtype(next_text)
                                .unwrap_or("");
                        tx.execute(
                            "UPDATE clipboard_records SET summary=?2,fingerprint=?3,text_subtype=?4 WHERE id=?1",
                            params![id, summary, fingerprint, text_subtype],
                        )
                        .map_err(storage_error)?;
                    } else {
                        tx.execute(
                            "UPDATE clipboard_records SET summary=?2,fingerprint=?3 WHERE id=?1",
                            params![id, summary, fingerprint],
                        )
                        .map_err(storage_error)?;
                    }
                }
            }
            tx.execute("DELETE FROM clipboard_titles WHERE sequence=?1", [sequence])
                .map_err(storage_error)?;
            if !title.is_empty() {
                tx.execute(
                    "INSERT INTO clipboard_titles(sequence,search_folded) VALUES(?1,?2)",
                    params![sequence, title.to_lowercase()],
                )
                .map_err(storage_error)?;
            }
            tx.execute(
                "UPDATE clipboard_records SET title=?2 WHERE id=?1",
                params![id, title],
            )
            .map_err(storage_error)?;
            let mut unreferenced_blobs = Vec::new();
            if has_blobs {
                for blob in old_blobs {
                    if !blob_referenced(&tx, &blob)? {
                        unreferenced_blobs.push(blob);
                    }
                }
            }
            tx.commit().map_err(storage_error)?;
            Ok(ClipboardEditOutcome {
                text_changed,
                removed_link_text,
                unreferenced_blobs,
            })
        })();

        match tx_result {
            Ok(outcome) => {
                // If text didn't change, clean up any speculatively created blob file.
                if !outcome.text_changed {
                    if let (Some(root), Some((_, Some(rel), _, true))) =
                        (blob_root, &prepared_new_text)
                    {
                        let _ = crate::clipboard::remove_blob(root, rel);
                    }
                }
                Ok(outcome)
            }
            Err(error) => {
                if let (Some(root), Some((_, Some(rel), _, true))) = (blob_root, &prepared_new_text)
                {
                    let _ = crate::clipboard::remove_blob(root, rel);
                }
                Err(error)
            }
        }
    }

    pub fn bookmark_groups(&self) -> Result<Vec<BookmarkGroup>, String> {
        if !self.schema_flags()?.has_bookmark_groups {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .connection
            .prepare_cached(
                "SELECT id,name,color,position,created_at FROM bookmark_groups ORDER BY position ASC, created_at ASC",
            )
            .map_err(storage_error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BookmarkGroup {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    color: row.get(2)?,
                    position: row.get(3)?,
                    created_at: row.get(4)?,
                })
            })
            .map_err(storage_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)
    }

    pub fn bookmark_group_create(
        &mut self,
        name: &str,
        color: &str,
    ) -> Result<BookmarkGroup, String> {
        if !valid_bookmark_color(color) {
            return Err("invalid_argument".into());
        }
        let normalized = normalize_bookmark_name(name)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let count: i64 = tx
            .query_row("SELECT count(*) FROM bookmark_groups", [], |row| row.get(0))
            .map_err(storage_error)?;
        if count as usize >= MAX_BOOKMARK_GROUPS {
            return Err("bookmark_limit_reached".into());
        }
        let duplicate: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM bookmark_groups WHERE lower(name)=lower(?1))",
                [&normalized],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if duplicate {
            return Err("bookmark_name_duplicate".into());
        }
        let color_duplicate: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM bookmark_groups WHERE color=?1)",
                [color],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if color_duplicate {
            return Err("bookmark_color_duplicate".into());
        }
        let next_pos: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM bookmark_groups",
                [],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        let group = BookmarkGroup {
            id: uuid::Uuid::new_v4().to_string(),
            name: normalized,
            color: color.to_owned(),
            position: next_pos,
            created_at: chrono::Utc::now().timestamp_millis(),
        };
        tx.execute(
            "INSERT INTO bookmark_groups(id,name,color,position,created_at) VALUES(?1,?2,?3,?4,?5)",
            params![
                &group.id,
                &group.name,
                &group.color,
                group.position,
                group.created_at
            ],
        )
        .map_err(storage_error)?;
        tx.commit().map_err(storage_error)?;
        Ok(group)
    }

    pub fn bookmark_group_update(
        &mut self,
        id: &str,
        name: &str,
        color: &str,
    ) -> Result<BookmarkGroup, String> {
        if id.is_empty() || id.len() > 160 || id.contains('\0') || !valid_bookmark_color(color) {
            return Err("invalid_argument".into());
        }
        let normalized = normalize_bookmark_name(name)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let existing: (i64, i64) = tx
            .query_row(
                "SELECT position,created_at FROM bookmark_groups WHERE id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(storage_error)?
            .ok_or("not_found")?;
        let duplicate: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM bookmark_groups WHERE lower(name)=lower(?1) AND id<>?2)",
                params![&normalized, id],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if duplicate {
            return Err("bookmark_name_duplicate".into());
        }
        let color_duplicate: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM bookmark_groups WHERE color=?1 AND id<>?2)",
                params![color, id],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if color_duplicate {
            return Err("bookmark_color_duplicate".into());
        }
        tx.execute(
            "UPDATE bookmark_groups SET name=?1, color=?2 WHERE id=?3",
            params![&normalized, color, id],
        )
        .map_err(storage_error)?;
        tx.commit().map_err(storage_error)?;
        Ok(BookmarkGroup {
            id: id.to_owned(),
            name: normalized,
            color: color.to_owned(),
            position: existing.0,
            created_at: existing.1,
        })
    }

    pub fn bookmark_group_record_count(&self, id: &str) -> Result<usize, String> {
        if id.is_empty() || id.len() > 160 || id.contains('\0') {
            return Err("invalid_argument".into());
        }
        let schema = self.schema_flags()?;
        if !schema.has_bookmark_groups {
            return Err("not_found".into());
        }
        let exists: bool = self
            .connection
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM bookmark_groups WHERE id=?1)")
            .map_err(storage_error)?
            .query_row([id], |row| row.get(0))
            .map_err(storage_error)?;
        if !exists {
            return Err("not_found".into());
        }
        let count: i64 = if schema.has_record_bookmarks {
            self.connection
                .prepare_cached(
                    "SELECT count(*) FROM clipboard_record_bookmarks WHERE bookmark_id=?1",
                )
                .map_err(storage_error)?
                .query_row([id], |row| row.get(0))
                .map_err(storage_error)?
        } else {
            self.connection
                .prepare_cached("SELECT count(*) FROM clipboard_records WHERE bookmark_id=?1")
                .map_err(storage_error)?
                .query_row([id], |row| row.get(0))
                .map_err(storage_error)?
        };
        Ok(count.max(0) as usize)
    }

    pub fn bookmark_group_delete(
        &mut self,
        id: &str,
        delete_records: bool,
        active_detail_id: Option<&str>,
    ) -> Result<(usize, bool, bool, Vec<String>), String> {
        if id.is_empty() || id.len() > 160 || id.contains('\0') {
            return Err("invalid_argument".into());
        }
        let schema = self.schema_flags()?;
        let has_text_subtype = schema.has_text_subtype;
        let has_record_bookmarks = schema.has_record_bookmarks;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM bookmark_groups WHERE id=?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if !exists {
            return Err("not_found".into());
        }
        if !delete_records {
            if has_record_bookmarks {
                let affected_seqs: Vec<i64> = {
                    let mut stmt = tx
                        .prepare(
                            "SELECT record_sequence FROM clipboard_record_bookmarks WHERE bookmark_id=?1",
                        )
                        .map_err(storage_error)?;
                    let rows = stmt
                        .query_map([id], |row| row.get::<_, i64>(0))
                        .map_err(storage_error)?;
                    rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)?
                };
                tx.execute(
                    "DELETE FROM clipboard_record_bookmarks WHERE bookmark_id=?1",
                    [id],
                )
                .map_err(storage_error)?;
                tx.execute("DELETE FROM bookmark_groups WHERE id=?1", [id])
                    .map_err(storage_error)?;
                let mut next_stmt = tx
                    .prepare(
                        "SELECT bookmark_id FROM clipboard_record_bookmarks WHERE record_sequence=?1 ORDER BY added_at DESC, rowid DESC LIMIT 1",
                    )
                    .map_err(storage_error)?;
                let mut keep_stmt = tx
                    .prepare(
                        "UPDATE clipboard_records SET bookmark_id=?2,is_favorite=1 WHERE sequence=?1",
                    )
                    .map_err(storage_error)?;
                let mut clear_stmt = tx
                    .prepare(
                        "UPDATE clipboard_records SET bookmark_id=NULL,is_favorite=0,favorite_order=0 WHERE sequence=?1",
                    )
                    .map_err(storage_error)?;
                for seq in affected_seqs {
                    let remaining: Option<String> = next_stmt
                        .query_row([seq], |row| row.get(0))
                        .optional()
                        .map_err(storage_error)?;
                    if let Some(rem_bid) = remaining {
                        keep_stmt
                            .execute(params![seq, rem_bid])
                            .map_err(storage_error)?;
                    } else {
                        clear_stmt.execute([seq]).map_err(storage_error)?;
                    }
                }
            } else {
                tx.execute(
                    "UPDATE clipboard_records SET bookmark_id=NULL,is_favorite=0,favorite_order=0 WHERE bookmark_id=?1",
                    [id],
                )
                .map_err(storage_error)?;
                tx.execute("DELETE FROM bookmark_groups WHERE id=?1", [id])
                    .map_err(storage_error)?;
            }
            tx.commit().map_err(storage_error)?;
            return Ok((0, false, false, Vec::new()));
        }

        let record_predicate = if has_record_bookmarks {
            "sequence IN (SELECT record_sequence FROM clipboard_record_bookmarks WHERE bookmark_id=?1)"
        } else {
            "bookmark_id=?1"
        };
        let record_r_predicate = if has_record_bookmarks {
            "r.sequence IN (SELECT record_sequence FROM clipboard_record_bookmarks WHERE bookmark_id=?1)"
        } else {
            "r.bookmark_id=?1"
        };
        let had_files: bool = tx
            .query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM clipboard_records WHERE {record_predicate} AND kind='files')"),
                [id],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        let active_detail_deleted = match active_detail_id {
            Some(detail_id) => {
                let sql = if has_record_bookmarks {
                    "SELECT EXISTS(SELECT 1 FROM clipboard_records r JOIN clipboard_record_bookmarks bm ON bm.record_sequence=r.sequence WHERE r.id=?1 AND bm.bookmark_id=?2)"
                } else {
                    "SELECT EXISTS(SELECT 1 FROM clipboard_records WHERE id=?1 AND bookmark_id=?2)"
                };
                tx.query_row(sql, params![detail_id, id], |row| row.get(0))
                    .map_err(storage_error)?
            }
            None => false,
        };
        let removed_link_texts: Vec<String> = {
            let link_sql = if has_text_subtype {
                format!(
                    "SELECT CASE WHEN octet_length(c.text)<=?2 THEN c.text ELSE '' END
                     FROM clipboard_records r JOIN clipboard_contents c USING(sequence)
                     WHERE {record_r_predicate} AND r.kind='text' AND r.text_subtype='link'
                     LIMIT ?3"
                )
            } else {
                format!(
                    "SELECT c.text FROM clipboard_records r JOIN clipboard_contents c USING(sequence)
                     WHERE {record_r_predicate} AND r.kind='text'
                       AND octet_length(c.text) BETWEEN 1 AND ?2 LIMIT ?3"
                )
            };
            let mut stmt = tx.prepare(&link_sql).map_err(storage_error)?;
            // An empty string signals an unknown target through the caller's vector.
            let rows = stmt
                .query_map(
                    params![id, MAX_LINK_UTF8_BYTES as i64, MAX_DELETED_LINKS as i64 + 1],
                    |row| row.get::<_, String>(0),
                )
                .map_err(storage_error)?;
            let mut links = Vec::new();
            let mut collected_bytes = 0;
            for row in rows {
                let text = row.map_err(storage_error)?;
                collected_bytes += text.len();
                if text.is_empty()
                    || links.len() == MAX_DELETED_LINKS
                    || collected_bytes > MAX_DELETED_LINK_BYTES
                {
                    links.clear();
                    links.push(String::new());
                    break;
                }
                links.push(text);
            }
            links
        };
        tx.execute(
            &format!(
                "INSERT OR IGNORE INTO clipboard_pending_image_deletions(image_path)
                 SELECT image_path FROM clipboard_records WHERE {record_predicate} AND image_path IS NOT NULL
                 UNION
                 SELECT f.image_path FROM clipboard_file_representations f JOIN clipboard_records r USING(sequence) WHERE {record_r_predicate}"
            ),
            [id],
        )
        .map_err(storage_error)?;
        let removed = tx
            .execute(
                &format!("DELETE FROM clipboard_records WHERE {record_predicate}"),
                [id],
            )
            .map_err(storage_error)?;
        tx.execute("DELETE FROM bookmark_groups WHERE id=?1", [id])
            .map_err(storage_error)?;
        tx.commit().map_err(storage_error)?;
        self.clipboard_total_records = self.clipboard_total_records.saturating_sub(removed);
        self.invalidate_count_cache();
        Ok((
            removed,
            had_files,
            active_detail_deleted,
            removed_link_texts,
        ))
    }

    pub fn clipboard_set_bookmarks(
        &mut self,
        id: &str,
        bookmark_ids: &[String],
    ) -> Result<(), String> {
        let schema = self.schema_flags()?;
        if !schema.has_bookmark_groups {
            return Err("storage_version".into());
        }
        let mut deduped: Vec<&str> = Vec::with_capacity(bookmark_ids.len());
        for bid in bookmark_ids {
            if bid.is_empty() || bid.len() > 160 || bid.contains('\0') {
                return Err("invalid_argument".into());
            }
            if !deduped.contains(&bid.as_str()) {
                deduped.push(bid.as_str());
            }
        }
        if deduped.len() > MAX_RECORD_BOOKMARKS {
            return Err("bookmark_record_limit_reached".into());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let (sequence, existing_fav_order): (i64, i64) = tx
            .query_row(
                "SELECT sequence,favorite_order FROM clipboard_records WHERE id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(storage_error)?
            .ok_or("not_found")?;
        for bid in &deduped {
            let group_exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM bookmark_groups WHERE id=?1)",
                    [bid],
                    |row| row.get(0),
                )
                .map_err(storage_error)?;
            if !group_exists {
                return Err("not_found".into());
            }
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        if schema.has_record_bookmarks {
            let existing_rows: Vec<(String, i64)> = {
                let mut stmt = tx
                    .prepare(
                        "SELECT bookmark_id,added_at FROM clipboard_record_bookmarks WHERE record_sequence=?1 ORDER BY added_at ASC, rowid ASC",
                    )
                    .map_err(storage_error)?;
                let rows = stmt
                    .query_map([sequence], |row| Ok((row.get(0)?, row.get(1)?)))
                    .map_err(storage_error)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)?
            };
            let existing_set: std::collections::HashSet<&str> =
                existing_rows.iter().map(|(bid, _)| bid.as_str()).collect();
            let base_added = existing_rows
                .iter()
                .map(|(_, added)| *added)
                .max()
                .unwrap_or(0)
                .max(now_ms);
            let mut next_added = base_added;
            let existing_order: Vec<&str> = existing_rows
                .iter()
                .map(|(bid, _)| bid.as_str())
                .filter(|bid| deduped.contains(bid))
                .collect();
            let desired_retained: Vec<&str> = deduped
                .iter()
                .copied()
                .filter(|bid| existing_set.contains(bid))
                .collect();
            let reorder_added_at = existing_order != desired_retained;
            for (old_bid, _) in &existing_rows {
                if !deduped.contains(&old_bid.as_str()) {
                    tx.execute(
                        "DELETE FROM clipboard_record_bookmarks WHERE record_sequence=?1 AND bookmark_id=?2",
                        params![sequence, old_bid],
                    )
                    .map_err(storage_error)?;
                }
            }
            for bid in &deduped {
                if !existing_set.contains(bid) {
                    next_added = next_added.saturating_add(1);
                    let group_order: i64 = tx
                        .query_row(
                            "SELECT MAX(?1,COALESCE(MAX(b.sort_order),0)+?2)
                             FROM clipboard_record_bookmarks b
                             JOIN clipboard_records r ON r.sequence=b.record_sequence
                             WHERE b.bookmark_id=?3 AND r.is_pinned=0",
                            params![now_ms, ORDER_GAP, bid],
                            |row| row.get(0),
                        )
                        .map_err(storage_error)?;
                    tx.execute(
                        "INSERT INTO clipboard_record_bookmarks(record_sequence,bookmark_id,added_at,sort_order) VALUES(?1,?2,?3,?4)",
                        params![sequence, bid, next_added, group_order],
                    )
                    .map_err(storage_error)?;
                }
            }
            if reorder_added_at {
                let mut update_added = tx
                    .prepare(
                        "UPDATE clipboard_record_bookmarks SET added_at=?1 WHERE record_sequence=?2 AND bookmark_id=?3",
                    )
                    .map_err(storage_error)?;
                for (idx, bid) in deduped.iter().enumerate() {
                    update_added
                        .execute(params![
                            base_added.saturating_add(idx as i64 + 1),
                            sequence,
                            bid
                        ])
                        .map_err(storage_error)?;
                }
            }
        }
        let last_bid = deduped.last().copied();
        let is_fav = i64::from(last_bid.is_some());
        let next_fav_order = if is_fav == 0 {
            0
        } else if existing_fav_order > 0 {
            existing_fav_order
        } else {
            now_ms
        };
        tx.execute(
            "UPDATE clipboard_records SET bookmark_id=?2,is_favorite=?3,favorite_order=?4 WHERE sequence=?1",
            params![sequence, last_bid, is_fav, next_fav_order],
        )
        .map_err(storage_error)?;
        tx.commit().map_err(storage_error)
    }

    pub fn clipboard_set_bookmark(
        &mut self,
        id: &str,
        bookmark_id: Option<&str>,
    ) -> Result<(), String> {
        match bookmark_id {
            None => self.clipboard_set_bookmarks(id, &[]),
            Some(bid) => self.clipboard_set_bookmarks(id, &[bid.to_owned()]),
        }
    }

    pub fn clipboard_update(&mut self, id: &str, action: &str) -> Result<(), String> {
        let schema = self.schema_flags()?;
        let has_favorite_order = schema.has_favorite_order;
        let has_bookmark_groups = schema.has_bookmark_groups;
        let has_record_bookmarks = schema.has_record_bookmarks;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let (sequence, pinned, favorite, favorite_order): (i64, bool, bool, i64) =
            if has_favorite_order {
                transaction
                    .query_row(
                        "SELECT sequence,is_pinned,is_favorite,favorite_order FROM clipboard_records WHERE id=?1",
                        [id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .optional()
                    .map_err(storage_error)?
                    .ok_or("not_found")?
            } else {
                transaction
                    .query_row(
                        "SELECT sequence,is_pinned,is_favorite FROM clipboard_records WHERE id=?1",
                        [id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, 0)),
                    )
                    .optional()
                    .map_err(storage_error)?
                    .ok_or("not_found")?
            };
        let now_ms = chrono::Utc::now().timestamp_millis();
        match action {
            "favorite" => {
                if !has_favorite_order {
                    transaction
                        .execute(
                            "UPDATE clipboard_records SET is_favorite=NOT is_favorite WHERE id=?1",
                            [id],
                        )
                        .map_err(storage_error)?;
                } else if favorite {
                    if has_record_bookmarks {
                        transaction
                            .execute(
                                "DELETE FROM clipboard_record_bookmarks WHERE record_sequence=?1",
                                [sequence],
                            )
                            .map_err(storage_error)?;
                    }
                    if has_bookmark_groups {
                        transaction
                            .execute(
                                "UPDATE clipboard_records SET bookmark_id=NULL,is_favorite=0,favorite_order=0 WHERE id=?1",
                                [id],
                            )
                            .map_err(storage_error)?;
                    } else {
                        transaction
                            .execute(
                                "UPDATE clipboard_records SET is_favorite=0,favorite_order=0 WHERE id=?1",
                                [id],
                            )
                            .map_err(storage_error)?;
                    }
                } else {
                    let first_group: Option<String> = if has_bookmark_groups {
                        transaction
                            .query_row(
                                "SELECT id FROM bookmark_groups ORDER BY position ASC, created_at ASC LIMIT 1",
                                [],
                                |row| row.get(0),
                            )
                            .optional()
                            .map_err(storage_error)?
                    } else {
                        None
                    };
                    let order: i64 = transaction
                        .query_row(
                            "SELECT MAX(?1,COALESCE(MAX(favorite_order),0)+?2) FROM clipboard_records WHERE is_favorite=1 AND is_pinned=0",
                            params![now_ms, ORDER_GAP],
                            |row| row.get(0),
                        )
                        .map_err(storage_error)?;
                    if let Some(group_id) = first_group {
                        if has_record_bookmarks {
                            let group_order: i64 = transaction
                                .query_row(
                                    "SELECT MAX(?1,COALESCE(MAX(b.sort_order),0)+?2)
                                     FROM clipboard_record_bookmarks b
                                     JOIN clipboard_records r ON r.sequence=b.record_sequence
                                     WHERE b.bookmark_id=?3 AND r.is_pinned=0",
                                    params![now_ms, ORDER_GAP, &group_id],
                                    |row| row.get(0),
                                )
                                .map_err(storage_error)?;
                            transaction
                                .execute(
                                    "INSERT OR REPLACE INTO clipboard_record_bookmarks(record_sequence,bookmark_id,added_at,sort_order) VALUES(?1,?2,?3,?4)",
                                    params![sequence, &group_id, now_ms, group_order],
                                )
                                .map_err(storage_error)?;
                        }
                        transaction
                            .execute(
                                "UPDATE clipboard_records SET bookmark_id=?2,is_favorite=1,favorite_order=?3 WHERE id=?1",
                                params![id, group_id, order],
                            )
                            .map_err(storage_error)?;
                    } else {
                        transaction
                            .execute(
                                "UPDATE clipboard_records SET is_favorite=1,favorite_order=?2 WHERE id=?1",
                                params![id, order],
                            )
                            .map_err(storage_error)?;
                    }
                }
                transaction.commit().map_err(storage_error)?;
                Ok(())
            }
            "pin" => {
                let order = if pinned {
                    let date: String = transaction
                        .query_row(
                            "SELECT date FROM clipboard_records WHERE id=?1",
                            [id],
                            |row| row.get(0),
                        )
                        .map_err(storage_error)?;
                    chrono::DateTime::parse_from_rfc3339(&date)
                        .map_err(|_| "storage_record")?
                        .timestamp_millis()
                } else {
                    transaction
                        .query_row(
                            "SELECT MAX(?1,COALESCE(MAX(created_at),0)+?2) FROM clipboard_records WHERE is_pinned=1",
                            params![now_ms, ORDER_GAP],
                            |row| row.get::<_, i64>(0),
                        )
                        .map_err(storage_error)?
                };
                if pinned && favorite && has_record_bookmarks {
                    let zero_groups: Vec<String> = {
                        let mut stmt = transaction
                            .prepare(
                                "SELECT bookmark_id FROM clipboard_record_bookmarks WHERE record_sequence=?1 AND sort_order=0",
                            )
                            .map_err(storage_error)?;
                        let rows = stmt
                            .query_map([sequence], |row| row.get::<_, String>(0))
                            .map_err(storage_error)?;
                        rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)?
                    };
                    for bid in zero_groups {
                        let group_order: i64 = transaction
                            .query_row(
                                "SELECT MAX(?1,COALESCE(MAX(b.sort_order),0)+?2)
                                 FROM clipboard_record_bookmarks b
                                 JOIN clipboard_records r ON r.sequence=b.record_sequence
                                 WHERE b.bookmark_id=?3 AND r.is_pinned=0",
                                params![now_ms, ORDER_GAP, &bid],
                                |row| row.get(0),
                            )
                            .map_err(storage_error)?;
                        transaction
                            .execute(
                                "UPDATE clipboard_record_bookmarks SET sort_order=?1 WHERE record_sequence=?2 AND bookmark_id=?3",
                                params![group_order, sequence, &bid],
                            )
                            .map_err(storage_error)?;
                    }
                }
                if pinned && favorite && has_favorite_order && favorite_order == 0 {
                    let fav_order: i64 = transaction
                        .query_row(
                            "SELECT MAX(?1,COALESCE(MAX(favorite_order),0)+?2) FROM clipboard_records WHERE is_favorite=1 AND is_pinned=0",
                            params![now_ms, ORDER_GAP],
                            |row| row.get(0),
                        )
                        .map_err(storage_error)?;
                    transaction
                        .execute(
                            "UPDATE clipboard_records SET is_pinned=0,created_at=?2,favorite_order=?3 WHERE id=?1",
                            params![id, order, fav_order],
                        )
                        .map_err(storage_error)?;
                } else {
                    transaction
                        .execute(
                            "UPDATE clipboard_records SET is_pinned=NOT is_pinned,created_at=?2 WHERE id=?1",
                            params![id, order],
                        )
                        .map_err(storage_error)?;
                }
                transaction.commit().map_err(storage_error)?;
                Ok(())
            }
            "delete" => {
                transaction.execute(
                    "INSERT OR IGNORE INTO clipboard_pending_image_deletions(image_path)
                     SELECT image_path FROM clipboard_records WHERE id=?1 AND image_path IS NOT NULL
                     UNION
                     SELECT f.image_path FROM clipboard_file_representations f JOIN clipboard_records r USING(sequence) WHERE r.id=?1",
                    [id],
                ).map_err(storage_error)?;
                transaction
                    .execute("DELETE FROM clipboard_records WHERE id=?1", [id])
                    .map_err(storage_error)?;
                transaction.commit().map_err(storage_error)?;
                self.clipboard_total_records = self.clipboard_total_records.saturating_sub(1);
                self.invalidate_count_cache();
                Ok(())
            }
            _ => Err("invalid_argument".into()),
        }
    }

    pub fn clipboard_reorder(
        &mut self,
        scope: ClipboardReorderScope,
        record_id: &str,
        before_id: Option<&str>,
        after_id: Option<&str>,
    ) -> Result<(), String> {
        self.clipboard_reorder_in_bookmark(scope, record_id, before_id, after_id, None)
    }

    pub fn clipboard_reorder_in_bookmark(
        &mut self,
        scope: ClipboardReorderScope,
        record_id: &str,
        before_id: Option<&str>,
        after_id: Option<&str>,
        bookmark_id: Option<&str>,
    ) -> Result<(), String> {
        if (before_id.is_none() && after_id.is_none())
            || before_id == Some(record_id)
            || after_id == Some(record_id)
            || (before_id.is_some() && before_id == after_id)
            || bookmark_id
                .is_some_and(|bid| bid.is_empty() || bid.len() > 160 || bid.contains('\0'))
        {
            return Err("invalid_argument".into());
        }
        let schema = self.schema_flags()?;
        let has_favorite_order = schema.has_favorite_order;
        let has_bookmark_groups = schema.has_bookmark_groups;
        let has_record_bookmarks = schema.has_record_bookmarks;
        if scope == ClipboardReorderScope::Favorites && !has_favorite_order {
            return Err("storage_version".into());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;

        if scope == ClipboardReorderScope::Favorites && has_record_bookmarks {
            let target_bid = if let Some(bid) = bookmark_id {
                Some(bid.to_owned())
            } else {
                let mut stmt = tx
                    .prepare(
                        "SELECT bm.bookmark_id FROM clipboard_record_bookmarks bm JOIN clipboard_records r ON r.sequence=bm.record_sequence WHERE r.id=?1 ORDER BY bm.added_at ASC, bm.rowid ASC",
                    )
                    .map_err(storage_error)?;
                let bids = stmt
                    .query_map([record_id], |r| r.get::<_, String>(0))
                    .map_err(storage_error)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(storage_error)?;
                if bids.len() > 1 {
                    return Err("invalid_argument".into());
                }
                bids.into_iter().next()
            };
            if let Some(bid) = target_bid {
                let fetch_member = |target_id: &str| -> Result<(i64, i64), String> {
                    let row: Option<(bool, i64, Option<i64>)> = tx
                        .query_row(
                            "SELECT r.is_pinned, r.sequence, bm.sort_order
                             FROM clipboard_records r
                             LEFT JOIN clipboard_record_bookmarks bm
                               ON bm.record_sequence=r.sequence AND bm.bookmark_id=?2
                             WHERE r.id=?1",
                            params![target_id, &bid],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()
                        .map_err(storage_error)?;
                    let Some((is_pinned, seq, sort_order)) = row else {
                        return Err("not_found".into());
                    };
                    let Some(rank) = sort_order.filter(|_| !is_pinned) else {
                        return Err("invalid_argument".into());
                    };
                    Ok((rank, seq))
                };
                let (_, record_seq) = fetch_member(record_id)?;
                let before_meta = before_id.map(fetch_member).transpose()?;
                let after_meta = after_id.map(fetch_member).transpose()?;
                if let (Some(b), Some(a)) = (before_meta, after_meta) {
                    if b <= a {
                        return Err("invalid_argument".into());
                    }
                }
                let (upper, lower) = match (before_meta, after_meta) {
                    (Some((b_rank, _)), Some((a_rank, _))) => (Some(b_rank), Some(a_rank)),
                    (None, Some((a_rank, a_seq))) => {
                        let prev_rank: Option<i64> = tx
                            .query_row(
                                "SELECT bm.sort_order FROM clipboard_record_bookmarks bm
                                 JOIN clipboard_records r ON r.sequence=bm.record_sequence
                                 WHERE bm.bookmark_id=?4 AND r.is_pinned=0 AND r.id<>?1
                                   AND (bm.sort_order,r.sequence)>(?2,?3)
                                 ORDER BY bm.sort_order ASC,r.sequence ASC LIMIT 1",
                                params![record_id, a_rank, a_seq, &bid],
                                |r| r.get(0),
                            )
                            .optional()
                            .map_err(storage_error)?;
                        (prev_rank, Some(a_rank))
                    }
                    (Some((b_rank, b_seq)), None) => {
                        let next_rank: Option<i64> = tx
                            .query_row(
                                "SELECT bm.sort_order FROM clipboard_record_bookmarks bm
                                 JOIN clipboard_records r ON r.sequence=bm.record_sequence
                                 WHERE bm.bookmark_id=?4 AND r.is_pinned=0 AND r.id<>?1
                                   AND (bm.sort_order,r.sequence)<(?2,?3)
                                 ORDER BY bm.sort_order DESC,r.sequence DESC LIMIT 1",
                                params![record_id, b_rank, b_seq, &bid],
                                |r| r.get(0),
                            )
                            .optional()
                            .map_err(storage_error)?;
                        (Some(b_rank), next_rank)
                    }
                    (None, None) => unreachable!(),
                };
                let midpoint = match (upper, lower) {
                    (Some(hi), Some(lo)) if hi > lo && hi.saturating_sub(lo) >= 2 => {
                        Some(lo + (hi - lo) / 2)
                    }
                    (None, Some(lo)) => lo.checked_add(ORDER_GAP),
                    (Some(hi), None) => hi.checked_sub(ORDER_GAP),
                    _ => None,
                };
                if let Some(rank) = midpoint {
                    tx.execute(
                        "UPDATE clipboard_record_bookmarks SET sort_order=?1 WHERE record_sequence=?2 AND bookmark_id=?3",
                        params![rank, record_seq, &bid],
                    )
                    .map_err(storage_error)?;
                } else {
                    let mut stmt = tx
                        .prepare(
                            "SELECT r.id, r.sequence FROM clipboard_record_bookmarks bm
                             JOIN clipboard_records r ON r.sequence=bm.record_sequence
                             WHERE bm.bookmark_id=?1 AND r.is_pinned=0
                             ORDER BY bm.sort_order DESC,r.sequence DESC",
                        )
                        .map_err(storage_error)?;
                    let mut items = stmt
                        .query_map([&bid], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                        })
                        .map_err(storage_error)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(storage_error)?;
                    drop(stmt);
                    items.retain(|(existing, _)| existing != record_id);
                    let insert_at = if let Some(b_id) = before_id {
                        items
                            .iter()
                            .position(|(existing, _)| existing == b_id)
                            .map(|idx| idx + 1)
                            .ok_or("invalid_argument")?
                    } else if let Some(a_id) = after_id {
                        items
                            .iter()
                            .position(|(existing, _)| existing == a_id)
                            .ok_or("invalid_argument")?
                    } else {
                        0
                    };
                    items.insert(insert_at, (record_id.to_owned(), record_seq));
                    let floor = (items.len() as i64 + 2).saturating_mul(ORDER_GAP);
                    let base = chrono::Utc::now().timestamp_millis().max(floor);
                    let mut update = tx
                        .prepare(
                            "UPDATE clipboard_record_bookmarks SET sort_order=?1 WHERE record_sequence=?2 AND bookmark_id=?3",
                        )
                        .map_err(storage_error)?;
                    for (idx, (_, seq)) in items.iter().enumerate() {
                        let rank = base.saturating_sub((idx as i64).saturating_mul(ORDER_GAP));
                        update
                            .execute(params![rank, seq, &bid])
                            .map_err(storage_error)?;
                    }
                }
                return tx.commit().map_err(storage_error);
            }
        }
        let (where_clause, rank_col) = match scope {
            ClipboardReorderScope::Pinned => ("is_pinned=1", "created_at"),
            ClipboardReorderScope::Favorites => ("is_favorite=1 AND is_pinned=0", "favorite_order"),
        };

        let fetch_scoped = |target_id: &str| -> Result<(bool, i64, i64, Option<String>), String> {
            let sql = if has_bookmark_groups {
                format!("SELECT is_pinned,is_favorite,{rank_col},sequence,bookmark_id FROM clipboard_records WHERE id=?1")
            } else {
                format!("SELECT is_pinned,is_favorite,{rank_col},sequence,NULL FROM clipboard_records WHERE id=?1")
            };
            let row: Option<(bool, bool, i64, i64, Option<String>)> = tx
                .query_row(&sql, [target_id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .optional()
                .map_err(storage_error)?;
            let Some((is_pinned, is_favorite, rank, seq, bookmark_id)) = row else {
                return Err("not_found".into());
            };
            let in_scope = match scope {
                ClipboardReorderScope::Pinned => is_pinned,
                ClipboardReorderScope::Favorites => is_favorite && !is_pinned,
            };
            Ok((in_scope, rank, seq, bookmark_id))
        };

        let (record_in_scope, _, _, record_bookmark_id) = fetch_scoped(record_id)?;
        if !record_in_scope {
            return Err("invalid_argument".into());
        }
        let scope_bookmark_id = if scope == ClipboardReorderScope::Favorites {
            record_bookmark_id
        } else {
            None
        };
        let before_meta = before_id
            .map(|anchor| {
                let (ok, rank, seq, bid) = fetch_scoped(anchor)?;
                if !ok || (scope == ClipboardReorderScope::Favorites && bid != scope_bookmark_id) {
                    return Err("invalid_argument".to_owned());
                }
                Ok((rank, seq))
            })
            .transpose()?;
        let after_meta = after_id
            .map(|anchor| {
                let (ok, rank, seq, bid) = fetch_scoped(anchor)?;
                if !ok || (scope == ClipboardReorderScope::Favorites && bid != scope_bookmark_id) {
                    return Err("invalid_argument".to_owned());
                }
                Ok((rank, seq))
            })
            .transpose()?;
        if let (Some(b), Some(a)) = (before_meta, after_meta) {
            if b <= a {
                return Err("invalid_argument".into());
            }
        }

        let bookmark_filter = if scope_bookmark_id.is_some() {
            " AND bookmark_id=?4"
        } else {
            ""
        };
        let (upper, lower) = match (before_meta, after_meta) {
            (Some((b_rank, _)), Some((a_rank, _))) => (Some(b_rank), Some(a_rank)),
            (None, Some((a_rank, a_seq))) => {
                let sql = format!(
                    "SELECT {rank_col} FROM clipboard_records WHERE {where_clause}{bookmark_filter} AND id<>?1 AND ({rank_col},sequence)>(?2,?3) ORDER BY {rank_col} ASC,sequence ASC LIMIT 1"
                );
                let prev_rank: Option<i64> = if let Some(ref bid) = scope_bookmark_id {
                    tx.query_row(&sql, params![record_id, a_rank, a_seq, bid], |r| r.get(0))
                } else {
                    tx.query_row(&sql, params![record_id, a_rank, a_seq], |r| r.get(0))
                }
                .optional()
                .map_err(storage_error)?;
                (prev_rank, Some(a_rank))
            }
            (Some((b_rank, b_seq)), None) => {
                let sql = format!(
                    "SELECT {rank_col} FROM clipboard_records WHERE {where_clause}{bookmark_filter} AND id<>?1 AND ({rank_col},sequence)<(?2,?3) ORDER BY {rank_col} DESC,sequence DESC LIMIT 1"
                );
                let next_rank: Option<i64> = if let Some(ref bid) = scope_bookmark_id {
                    tx.query_row(&sql, params![record_id, b_rank, b_seq, bid], |r| r.get(0))
                } else {
                    tx.query_row(&sql, params![record_id, b_rank, b_seq], |r| r.get(0))
                }
                .optional()
                .map_err(storage_error)?;
                (Some(b_rank), next_rank)
            }
            (None, None) => unreachable!(),
        };

        let midpoint = match (upper, lower) {
            (Some(hi), Some(lo)) if hi > lo && hi.saturating_sub(lo) >= 2 => {
                Some(lo + (hi - lo) / 2)
            }
            (None, Some(lo)) => lo.checked_add(ORDER_GAP),
            (Some(hi), None) => hi.checked_sub(ORDER_GAP),
            _ => None,
        };

        if let Some(rank) = midpoint {
            tx.execute(
                &format!("UPDATE clipboard_records SET {rank_col}=?1 WHERE id=?2"),
                params![rank, record_id],
            )
            .map_err(storage_error)?;
        } else {
            let ids = if let Some(ref bid) = scope_bookmark_id {
                let mut stmt = tx
                    .prepare(&format!(
                        "SELECT id FROM clipboard_records WHERE {where_clause} AND bookmark_id=?1 ORDER BY {rank_col} DESC,sequence DESC"
                    ))
                    .map_err(storage_error)?;
                let collected = stmt
                    .query_map([bid], |r| r.get::<_, String>(0))
                    .map_err(storage_error)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(storage_error)?;
                collected
            } else {
                let mut stmt = tx
                    .prepare(&format!(
                        "SELECT id FROM clipboard_records WHERE {where_clause} ORDER BY {rank_col} DESC,sequence DESC"
                    ))
                    .map_err(storage_error)?;
                let collected = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(storage_error)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(storage_error)?;
                collected
            };
            let mut ids = ids;
            ids.retain(|existing| existing != record_id);
            let insert_at = if let Some(b_id) = before_id {
                ids.iter()
                    .position(|existing| existing == b_id)
                    .map(|idx| idx + 1)
                    .ok_or("invalid_argument")?
            } else if let Some(a_id) = after_id {
                ids.iter()
                    .position(|existing| existing == a_id)
                    .ok_or("invalid_argument")?
            } else {
                0
            };
            ids.insert(insert_at, record_id.to_owned());
            let floor = (ids.len() as i64 + 2).saturating_mul(ORDER_GAP);
            let base = chrono::Utc::now().timestamp_millis().max(floor);
            let mut update = tx
                .prepare(&format!(
                    "UPDATE clipboard_records SET {rank_col}=?1 WHERE id=?2"
                ))
                .map_err(storage_error)?;
            for (idx, item_id) in ids.iter().enumerate() {
                let rank = base.saturating_sub((idx as i64).saturating_mul(ORDER_GAP));
                update
                    .execute(params![rank, item_id])
                    .map_err(storage_error)?;
            }
        }
        tx.commit().map_err(storage_error)
    }

    pub fn clipboard_promote(&mut self, id: &str) -> Result<(), String> {
        let now = chrono::Utc::now();
        let date = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let created = now.timestamp_millis();
        let updated = self
            .connection
            .execute(
                "UPDATE clipboard_records SET date=?1,created_at=CASE WHEN is_pinned THEN created_at ELSE ?2 END WHERE id=?3",
                params![date, created, id],
            )
            .map_err(storage_error)?;
        if updated == 0 {
            return Err("not_found".into());
        }
        Ok(())
    }

    pub fn clipboard_latest_unpinned_text_summary(&self) -> Result<Option<String>, String> {
        let row: Option<(String, String)> = self
            .connection
            .prepare_cached(
                "SELECT kind, summary FROM clipboard_records WHERE is_pinned = 0 ORDER BY created_at DESC, sequence DESC LIMIT 1",
            )
            .map_err(storage_error)?
            .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
            .map_err(storage_error)?;
        Ok(match row {
            Some((kind, summary)) if kind == "text" || kind == "files" => Some(summary),
            _ => None,
        })
    }

    pub fn clipboard_cleanup(
        &mut self,
        policy: Option<HistoryPolicy>,
        categories: u8,
        expected: Option<&str>,
    ) -> Result<(usize, Vec<String>), String> {
        self.clipboard_cleanup_with_media(policy, categories, expected, None)
    }

    pub fn clipboard_cleanup_with_media(
        &mut self,
        policy: Option<HistoryPolicy>,
        categories: u8,
        expected: Option<&str>,
        image_root: Option<&std::path::Path>,
    ) -> Result<(usize, Vec<String>), String> {
        let out =
            self.clipboard_cleanup_internal(policy, categories, expected, image_root, None)?;
        Ok((out.removed, out.unreferenced_images))
    }

    pub fn clipboard_cleanup_with_media_info(
        &mut self,
        policy: Option<HistoryPolicy>,
        categories: u8,
        expected: Option<&str>,
        image_root: Option<&std::path::Path>,
    ) -> Result<(usize, Vec<String>, bool), String> {
        let out =
            self.clipboard_cleanup_internal(policy, categories, expected, image_root, None)?;
        Ok((out.removed, out.unreferenced_images, out.removed_files))
    }

    pub fn clipboard_cleanup_with_media_and_blobs(
        &mut self,
        policy: Option<HistoryPolicy>,
        categories: u8,
        expected: Option<&str>,
        image_root: Option<&std::path::Path>,
    ) -> Result<(usize, Vec<String>, bool, Vec<String>), String> {
        let out =
            self.clipboard_cleanup_internal(policy, categories, expected, image_root, None)?;
        Ok((
            out.removed,
            out.unreferenced_images,
            out.removed_files,
            out.unreferenced_blobs,
        ))
    }

    pub fn clipboard_cleanup_with_media_blobs_and_links(
        &mut self,
        policy: Option<HistoryPolicy>,
        categories: u8,
        expected: Option<&str>,
        image_root: Option<&std::path::Path>,
    ) -> Result<ClipboardCleanupOutcome, String> {
        self.clipboard_cleanup_internal(policy, categories, expected, image_root, None)
    }

    pub fn clipboard_record_blobs(&self, id: &str) -> Result<Vec<String>, String> {
        if !self.schema_flags()?.has_external_blobs {
            return Ok(Vec::new());
        }
        let mut blobs = Vec::new();
        let mut stmt = self
            .connection
            .prepare_cached(
                "SELECT c.text_blob_path, fmt.html_blob_path, fmt.rtf_blob_path
                 FROM clipboard_records r
                 LEFT JOIN clipboard_contents c ON c.sequence = r.sequence
                 LEFT JOIN clipboard_text_formatting fmt ON fmt.sequence = r.sequence
                 WHERE r.id = ?1",
            )
            .map_err(storage_error)?;
        if let Some((text_b, html_b, rtf_b)) = stmt
            .query_row([id], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
            .optional()
            .map_err(storage_error)?
        {
            for rel in [text_b, html_b, rtf_b].into_iter().flatten() {
                if !blobs.contains(&rel) {
                    blobs.push(rel);
                }
            }
        }
        Ok(blobs)
    }

    pub fn bookmark_group_blobs(&self, bookmark_id: &str) -> Result<Vec<String>, String> {
        let schema = self.schema_flags()?;
        if !schema.has_external_blobs {
            return Ok(Vec::new());
        }
        let mut blobs = std::collections::HashSet::new();
        let sql = if schema.has_record_bookmarks {
            "SELECT c.text_blob_path, fmt.html_blob_path, fmt.rtf_blob_path
             FROM clipboard_records r
             JOIN clipboard_record_bookmarks bm ON bm.record_sequence = r.sequence
             LEFT JOIN clipboard_contents c ON c.sequence = r.sequence
             LEFT JOIN clipboard_text_formatting fmt ON fmt.sequence = r.sequence
             WHERE bm.bookmark_id = ?1"
        } else {
            "SELECT c.text_blob_path, fmt.html_blob_path, fmt.rtf_blob_path
             FROM clipboard_records r
             LEFT JOIN clipboard_contents c ON c.sequence = r.sequence
             LEFT JOIN clipboard_text_formatting fmt ON fmt.sequence = r.sequence
             WHERE r.bookmark_id = ?1"
        };
        let mut stmt = self.connection.prepare_cached(sql).map_err(storage_error)?;
        let mut rows = stmt.query([bookmark_id]).map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            for col in 0..3 {
                if let Some(rel) = row.get::<_, Option<String>>(col).map_err(storage_error)? {
                    blobs.insert(rel);
                }
            }
        }
        Ok(blobs.into_iter().collect())
    }

    pub fn filter_unreferenced_blobs(
        &self,
        candidates: Vec<String>,
    ) -> Result<Vec<String>, String> {
        if candidates.is_empty() || !self.schema_flags()?.has_external_blobs {
            return Ok(Vec::new());
        }
        let mut unreferenced = Vec::new();
        for blob in candidates {
            if !blob_referenced(&self.connection, &blob)? {
                unreferenced.push(blob);
            }
        }
        Ok(unreferenced)
    }

    #[cfg(test)]
    pub(crate) fn clipboard_cleanup_with_budget(
        &mut self,
        policy: Option<HistoryPolicy>,
        expected: Option<&str>,
        image_root: Option<&std::path::Path>,
        storage_budget_override: Option<u64>,
    ) -> Result<(usize, Vec<String>), String> {
        let out = self.clipboard_cleanup_internal(
            policy,
            0,
            expected,
            image_root,
            storage_budget_override,
        )?;
        Ok((out.removed, out.unreferenced_images))
    }

    fn clipboard_cleanup_internal(
        &mut self,
        policy: Option<HistoryPolicy>,
        categories: u8,
        expected: Option<&str>,
        image_root: Option<&std::path::Path>,
        storage_budget_override: Option<u64>,
    ) -> Result<ClipboardCleanupOutcome, String> {
        if let (Some(policy), 0, None) = (policy, categories, expected) {
            if policy.valid()
                && policy.max_age_days.is_none()
                && policy.max_storage_mb.is_none()
                && storage_budget_override.is_none()
                && (policy.limit == 0 || self.clipboard_total_records <= policy.limit as usize)
            {
                return Ok(ClipboardCleanupOutcome {
                    removed: 0,
                    unreferenced_images: vec![],
                    removed_files: false,
                    unreferenced_blobs: vec![],
                    removed_links: vec![],
                    removed_links_overflowed: false,
                });
            }
        }
        let schema = self.schema_flags()?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        // Freeze the clock across verification and deletion so a record cannot age into the confirmed set mid-transaction.
        let ctx = CleanupContext {
            policy,
            categories,
            now: chrono::Utc::now().timestamp_millis(),
            image_root,
            storage_budget_override,
        };
        let verified_sequences = check_cleanup(&transaction, ctx, expected)?;
        let sequences = match verified_sequences {
            Some(sequences) => sequences,
            None => clipboard_cleanup_sequences(&transaction, ctx)?,
        };
        let outcome = delete_sequences_in_tx(
            &transaction,
            &sequences,
            schema.has_external_blobs,
            schema.has_text_subtype,
        )?;
        persist_limit(&transaction, policy, expected)?;
        transaction.commit().map_err(storage_error)?;
        self.clipboard_total_records = self.clipboard_total_records.saturating_sub(outcome.removed);
        self.invalidate_count_cache();
        Ok(outcome)
    }

    pub fn storage_cleanup_preview(
        &self,
        target: StorageCleanupTarget,
        image_root: Option<&std::path::Path>,
    ) -> Result<StorageCleanupPreview, String> {
        let schema = self.schema_flags()?;
        let (preview, _) =
            query_storage_cleanup_candidates(&self.connection, schema, target, image_root)?;
        Ok(preview)
    }

    pub fn storage_cleanup_apply(
        &mut self,
        target: StorageCleanupTarget,
        delete_groups: bool,
        include_protected: bool,
        bookmark_ids: Option<&[Option<String>]>,
        expected_token: &str,
        image_root: Option<&std::path::Path>,
    ) -> Result<StorageCleanupApplyOutcome, String> {
        if expected_token.len() != 64
            || !expected_token.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err("invalid_argument".into());
        }
        if target == StorageCleanupTarget::Bookmarks
            && bookmark_ids.is_none_or(|ids| ids.is_empty())
        {
            return Err("invalid_argument".into());
        }
        if target != StorageCleanupTarget::Bookmarks && bookmark_ids.is_some() {
            return Err("invalid_argument".into());
        }
        if delete_groups
            && !matches!(
                target,
                StorageCleanupTarget::Bookmarks | StorageCleanupTarget::All
            )
        {
            return Err("invalid_argument".into());
        }
        if include_protected && !target.supports_protected_split() {
            return Err("invalid_argument".into());
        }
        let schema = self.schema_flags()?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let (preview, candidates) =
            query_storage_cleanup_candidates(&transaction, schema, target, image_root)?;
        if preview.token != expected_token {
            return Err("clipboard_cleanup_changed".into());
        }
        let selected_bookmarks: Option<std::collections::HashSet<Option<&str>>> =
            bookmark_ids.map(|ids| ids.iter().map(|id| id.as_deref()).collect());
        let known_group_ids: std::collections::HashSet<String> = preview
            .bookmarks
            .as_ref()
            .map(|list| list.iter().filter_map(|item| item.id.clone()).collect())
            .unwrap_or_default();
        let sequences: Vec<i64> = candidates
            .into_iter()
            .filter(|row| match target {
                StorageCleanupTarget::All | StorageCleanupTarget::Pinned => true,
                StorageCleanupTarget::Bookmarks => {
                    let matched_ids: Vec<&str> = row
                        .bookmark_ids
                        .iter()
                        .map(String::as_str)
                        .filter(|id| known_group_ids.contains(*id))
                        .collect();
                    if matched_ids.is_empty() {
                        selected_bookmarks
                            .as_ref()
                            .is_some_and(|set| set.contains(&None))
                    } else {
                        selected_bookmarks.as_ref().is_some_and(|set| {
                            matched_ids.iter().any(|id| set.contains(&Some(*id)))
                        })
                    }
                }
                _ => include_protected || (!row.is_pinned && !row.is_favorite),
            })
            .map(|row| row.sequence)
            .collect();
        let outcome = delete_sequences_in_tx(
            &transaction,
            &sequences,
            schema.has_external_blobs,
            schema.has_text_subtype,
        )?;
        let mut deleted_groups = 0usize;
        if delete_groups && schema.has_bookmark_groups {
            match target {
                StorageCleanupTarget::All => {
                    deleted_groups = transaction
                        .execute("DELETE FROM bookmark_groups", [])
                        .map_err(storage_error)?;
                }
                StorageCleanupTarget::Bookmarks => {
                    if let Some(selected) = selected_bookmarks.as_ref() {
                        let mut del_stmt = transaction
                            .prepare_cached("DELETE FROM bookmark_groups WHERE id=?1")
                            .map_err(storage_error)?;
                        for gid in selected.iter().flatten() {
                            if known_group_ids.contains(*gid) {
                                deleted_groups += del_stmt.execute([gid]).map_err(storage_error)?;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        transaction.commit().map_err(storage_error)?;
        self.clipboard_total_records = self.clipboard_total_records.saturating_sub(outcome.removed);
        self.invalidate_count_cache();
        Ok(StorageCleanupApplyOutcome {
            removed: outcome.removed,
            unreferenced_images: outcome.unreferenced_images,
            removed_files: outcome.removed_files,
            unreferenced_blobs: outcome.unreferenced_blobs,
            deleted_groups,
            removed_links: outcome.removed_links,
            removed_links_overflowed: outcome.removed_links_overflowed,
        })
    }

    pub fn clipboard_unprotected_count(&self) -> Result<usize, String> {
        self.connection
            .query_row(
                "SELECT count(*) FROM clipboard_records WHERE is_favorite=0 AND is_pinned=0",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(storage_error)
            .and_then(|count| usize::try_from(count).map_err(|_| "storage_corrupt".into()))
    }

    pub fn clipboard_storage_breakdown(&self) -> Result<ClipboardStorageBreakdown, String> {
        let schema = self.schema_flags()?;
        let row_bytes_expr = storage_row_bytes_expr(schema);
        let subtype_expr = if schema.has_text_subtype {
            "COALESCE(r.text_subtype, '')"
        } else {
            "''"
        };
        let files_join = if schema.has_file_representations {
            "LEFT JOIN clipboard_file_representations f ON f.sequence = r.sequence"
        } else {
            ""
        };
        let fmt_join = if schema.has_text_formatting {
            "LEFT JOIN clipboard_text_formatting fmt ON fmt.sequence = r.sequence"
        } else {
            ""
        };
        let sql = format!(
            "SELECT
                r.kind,
                {subtype_expr},
                r.is_pinned,
                r.is_favorite,
                COUNT(*),
                COALESCE(SUM({row_bytes_expr}), 0)
            FROM clipboard_records r
            LEFT JOIN clipboard_contents c ON c.sequence = r.sequence
            LEFT JOIN clipboard_titles t ON t.sequence = r.sequence
            LEFT JOIN clipboard_ocr o ON o.sequence = r.sequence
            {files_join}
            {fmt_join}
            GROUP BY r.kind, {subtype_expr}, r.is_pinned, r.is_favorite"
        );
        let mut statement = self.connection.prepare(&sql).map_err(storage_error)?;
        let mut rows = statement.query([]).map_err(storage_error)?;
        let mut breakdown = ClipboardStorageBreakdown::default();
        while let Some(row) = rows.next().map_err(storage_error)? {
            let kind: String = row.get(0).map_err(storage_error)?;
            let subtype: String = row.get(1).map_err(storage_error)?;
            let is_pinned: bool = row.get(2).map_err(storage_error)?;
            let is_favorite: bool = row.get(3).map_err(storage_error)?;
            let count = u64::try_from(row.get::<_, i64>(4).map_err(storage_error)?)
                .map_err(|_| "storage_corrupt")?;
            let bytes = u64::try_from(row.get::<_, i64>(5).map_err(storage_error)?)
                .map_err(|_| "storage_corrupt")?;
            let known_kind = match kind.as_str() {
                "text" => {
                    breakdown.text.add(count, bytes);
                    match subtype.as_str() {
                        "link" => breakdown.detailed.link.add(count, bytes),
                        "email" => breakdown.detailed.email.add(count, bytes),
                        "color" => breakdown.detailed.color.add(count, bytes),
                        _ => breakdown.detailed.plain_text.add(count, bytes),
                    }
                    true
                }
                "image" => {
                    breakdown.image.add(count, bytes);
                    true
                }
                "files" => {
                    breakdown.files.add(count, bytes);
                    true
                }
                _ => false,
            };
            if known_kind {
                match (is_pinned, is_favorite) {
                    (true, true) => {
                        breakdown.status.pinned.add(count, bytes);
                        breakdown.status.bookmarked.add(count, bytes);
                        breakdown.status.pinned_bookmarked.add(count, bytes);
                    }
                    (true, false) => breakdown.status.pinned.add(count, bytes),
                    (false, true) => breakdown.status.bookmarked.add(count, bytes),
                    (false, false) => breakdown.status.ordinary.add(count, bytes),
                }
            }
        }
        Ok(breakdown)
    }

    pub fn referenced_image_status_buckets(
        &self,
    ) -> Result<std::collections::HashMap<String, StorageStatusBucket>, String> {
        let mut map = std::collections::HashMap::<String, StorageStatusBucket>::new();
        let mut record_entry = |path: String, is_pinned: bool, is_favorite: bool| {
            map.entry(path)
                .and_modify(|existing| *existing = existing.merge(is_pinned, is_favorite))
                .or_insert_with(|| StorageStatusBucket::Ordinary.merge(is_pinned, is_favorite));
        };
        {
            let mut stmt = self
                .connection
                .prepare_cached(
                    "SELECT image_path, is_pinned, is_favorite
                     FROM clipboard_records
                     WHERE image_path IS NOT NULL",
                )
                .map_err(storage_error)?;
            let mut rows = stmt.query([]).map_err(storage_error)?;
            while let Some(row) = rows.next().map_err(storage_error)? {
                let path: String = row.get(0).map_err(storage_error)?;
                let is_pinned: bool = row.get(1).map_err(storage_error)?;
                let is_favorite: bool = row.get(2).map_err(storage_error)?;
                record_entry(path, is_pinned, is_favorite);
            }
        }
        if self.schema_flags()?.has_file_representations {
            let mut stmt = self
                .connection
                .prepare_cached(
                    "SELECT f.image_path, r.is_pinned, r.is_favorite
                     FROM clipboard_file_representations f
                     JOIN clipboard_records r ON r.sequence = f.sequence
                     WHERE f.image_path IS NOT NULL",
                )
                .map_err(storage_error)?;
            let mut rows = stmt.query([]).map_err(storage_error)?;
            while let Some(row) = rows.next().map_err(storage_error)? {
                let path: String = row.get(0).map_err(storage_error)?;
                let is_pinned: bool = row.get(1).map_err(storage_error)?;
                let is_favorite: bool = row.get(2).map_err(storage_error)?;
                record_entry(path, is_pinned, is_favorite);
            }
        }
        Ok(map)
    }

    pub fn clipboard_storage_bytes(&self) -> Result<u64, String> {
        Ok(self.clipboard_storage_breakdown()?.total_bytes())
    }

    pub fn clipboard_capture_enabled(&self) -> Result<bool, String> {
        let value: String = self
            .connection
            .prepare_cached("SELECT value FROM preferences WHERE key='clipboard_capture'")
            .map_err(storage_error)?
            .query_row([], |row| row.get(0))
            .map_err(storage_error)?;
        match value.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err("storage_corrupt".into()),
        }
    }

    pub fn clipboard_capture_set(&mut self, enabled: bool) -> Result<(), String> {
        self.connection
            .execute(
                "UPDATE preferences SET value=?1 WHERE key='clipboard_capture'",
                [if enabled { "true" } else { "false" }],
            )
            .map_err(storage_error)?;
        Ok(())
    }

    pub fn preference(&self, key: &str) -> Result<Option<String>, String> {
        self.connection
            .prepare_cached("SELECT value FROM preferences WHERE key=?1")
            .map_err(storage_error)?
            .query_row([key], |row| row.get(0))
            .optional()
            .map_err(storage_error)
    }

    /// Loads all preference entries in a single query for cold-start initialization.
    pub fn all_preferences(&self) -> Result<std::collections::HashMap<String, String>, String> {
        let mut stmt = self
            .connection
            .prepare_cached("SELECT key, value FROM preferences")
            .map_err(storage_error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(storage_error)?;
        let mut prefs = std::collections::HashMap::new();
        for row in rows {
            let (key, value) = row.map_err(storage_error)?;
            prefs.insert(key, value);
        }
        Ok(prefs)
    }

    pub fn reset_shortcut_group(
        &mut self,
        bindings: &str,
        disabled: &str,
        clipboard_binding: Option<&str>,
    ) -> Result<(), String> {
        let clipboard_enabled = clipboard_binding.map(|_| "true");
        self.connection
            .execute(
                "INSERT INTO preferences(key,value)
             SELECT 'translation_shortcuts', ?1 UNION ALL
             SELECT 'translation_disabled_shortcuts', ?2 UNION ALL
             SELECT 'clipboard_shortcut', ?3 WHERE ?3 IS NOT NULL UNION ALL
             SELECT 'clipboard_shortcut_enabled', ?4 WHERE ?4 IS NOT NULL
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![bindings, disabled, clipboard_binding, clipboard_enabled],
            )
            .map_err(storage_error)?;
        Ok(())
    }

    pub fn reset_clipboard_shortcuts(
        &mut self,
        binding: &str,
        records: &str,
    ) -> Result<(), String> {
        self.connection.execute(
            "INSERT INTO preferences(key,value) VALUES
              ('clipboard_shortcut', ?1), ('clipboard_shortcut_enabled', 'true'), ('clipboard_record_shortcuts', ?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![binding, records],
        ).map_err(storage_error)?;
        Ok(())
    }

    pub fn preference_set(&mut self, key: &str, value: &str) -> Result<(), String> {
        if !Self::PREFERENCE_KEYS.contains(&key) {
            return Err("invalid_argument".into());
        }
        self.connection
            .execute(
                "INSERT INTO preferences(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
                params![key, value],
            )
            .map_err(storage_error)?;
        Ok(())
    }

    const PREFERENCE_KEYS: &[&str] = &[
        "ui_locale",
        "appearance",
        "theme",
        "theme_opacities",
        "active_wallpaper",
        "window_opacity",
        "window_position_mode",
        "show_in_menu_bar",
        "show_recent_copy_in_menu_bar",
        "launch_at_login_initialized",
        "clipboard_recording_types",
        "clipboard_auto_image_ocr",
        "clipboard_max_text_size_mb",
        "clipboard_max_image_size_mb",
        "clipboard_shortcut",
        "clipboard_shortcut_enabled",
        "clipboard_record_shortcuts",
        "clipboard_excluded_apps",
        "clipboard_ignored_pasteboard_types",
        "clipboard_ignored_regexps",
        "clipboard_ignore_secrets",
        "clipboard_activation",
        "clipboard_paste_as_plain_text",
        "clipboard_left_click_action",
        "clipboard_middle_click_action",
        "clipboard_hover_preview_enabled",
        "clipboard_hover_preview_delay_ms",
        "clipboard_link_preview_enabled",
        "clipboard_smart_views",
        "clipboard_search_options",
        "records_open_focus",
        "clipboard_preview_lines",
        "clipboard_image_height",
        "clipboard_promote_on_paste",
        "clipboard_delete_confirm_policy",
        "clipboard_keep_search_on_hide",
        "clipboard_keep_filter_on_hide",
        "clipboard_clear_on_quit",
        "clipboard_show_invisible_characters",
        "translation_preview_lines",
        "translation_engine",
        "translation_auto_fallback",
        "translation_source",
        "translation_primary",
        "translation_secondary",
        "translation_selection_enabled",
        "translation_quick_translate_enabled",
        "translation_screenshot_translate_enabled",
        "translation_autofill_selected_text",
        "translation_window_position_mode",
        "translation_shortcuts",
        "translation_disabled_shortcuts",
    ];

    pub fn preferences_set_batch(&mut self, entries: &[(&str, String)]) -> Result<(), String> {
        let tx = self.connection.transaction().map_err(storage_error)?;
        {
            let mut stmt = tx
                .prepare("INSERT INTO preferences(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2")
                .map_err(storage_error)?;
            for (key, value) in entries {
                if !Self::PREFERENCE_KEYS.contains(key) && *key != "translation_result_order" {
                    return Err("invalid_argument".into());
                }
                stmt.execute(params![key, value]).map_err(storage_error)?;
            }
        }
        tx.commit().map_err(storage_error)?;
        Ok(())
    }
}

struct StorageCleanupRow {
    sequence: i64,
    is_pinned: bool,
    is_favorite: bool,
    bookmark_id: Option<String>,
    bookmark_ids: Vec<String>,
    db_bytes: u64,
    images: Vec<String>,
}

fn load_record_bookmark_ids(
    connection: &Connection,
    sequences: &[i64],
) -> Result<std::collections::HashMap<i64, Vec<String>>, String> {
    let mut map: std::collections::HashMap<i64, Vec<String>> = std::collections::HashMap::new();
    if sequences.is_empty() {
        return Ok(map);
    }
    let mut placeholders = String::with_capacity(sequences.len() * 2);
    for idx in 0..sequences.len() {
        if idx > 0 {
            placeholders.push(',');
        }
        placeholders.push('?');
    }
    let sql = format!(
        "SELECT record_sequence, bookmark_id
         FROM clipboard_record_bookmarks
         WHERE record_sequence IN ({placeholders})
         ORDER BY record_sequence ASC, added_at ASC, rowid ASC"
    );
    let mut stmt = connection.prepare(&sql).map_err(storage_error)?;
    let params = rusqlite::params_from_iter(sequences.iter().copied());
    let mut rows = stmt.query(params).map_err(storage_error)?;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let seq: i64 = row.get(0).map_err(storage_error)?;
        let bid: String = row.get(1).map_err(storage_error)?;
        map.entry(seq).or_default().push(bid);
    }
    Ok(map)
}

fn storage_row_bytes_expr(schema: super::SchemaFlags) -> String {
    let padded_bytes = if schema.has_padded_folded {
        "+ COALESCE(octet_length(c.padded_folded),0)"
    } else {
        ""
    };
    let dir_paths_expr = if schema.has_directory_paths {
        "COALESCE(octet_length(c.directory_paths), 0)"
    } else {
        "0"
    };
    let text_blob_expr = if schema.has_external_blobs {
        "COALESCE(c.text_blob_bytes, 0)"
    } else {
        "0"
    };
    let ocr_expr = if schema.has_ocr_original {
        "COALESCE(octet_length(o.search_folded) + COALESCE(octet_length(o.original_text), 0), 0)"
    } else {
        "COALESCE(octet_length(o.search_folded), 0)"
    };
    let files_expr = if schema.has_file_representations {
        "COALESCE(octet_length(f.paths) + octet_length(f.image_path), 0)"
    } else {
        "0"
    };
    let fmt_expr = if schema.has_text_formatting && schema.has_external_blobs {
        "COALESCE(COALESCE(length(fmt.html), 0) + COALESCE(fmt.html_blob_bytes, 0) + COALESCE(length(fmt.rtf), 0) + COALESCE(fmt.rtf_blob_bytes, 0), 0)"
    } else if schema.has_text_formatting {
        "COALESCE(COALESCE(length(fmt.html), 0) + COALESCE(length(fmt.rtf), 0), 0)"
    } else {
        "0"
    };
    format!(
        "octet_length(r.id) + octet_length(r.kind) + octet_length(r.summary)
        + octet_length(r.date) + octet_length(r.title) + octet_length(r.fingerprint)
        + COALESCE(octet_length(r.image_path), 0)
        + COALESCE(octet_length(c.text) + octet_length(c.search_folded), 0)
        {padded_bytes}
        + {text_blob_expr}
        + {dir_paths_expr}
        + COALESCE(octet_length(t.search_folded), 0)
        + {ocr_expr}
        + {files_expr}
        + {fmt_expr}"
    )
}

fn disk_image_bytes(
    image_root: Option<&std::path::Path>,
    cache: &mut std::collections::HashMap<String, u64>,
    relative: &str,
) -> u64 {
    let Some(root) = image_root else {
        return 0;
    };
    if let Some(&len) = cache.get(relative) {
        return len;
    }
    let len = if valid_image_name(relative) {
        std::fs::symlink_metadata(root.join(relative))
            .ok()
            .filter(|meta| meta.is_file())
            .map_or(0, |meta| meta.len())
    } else {
        0
    };
    cache.insert(relative.to_owned(), len);
    len
}

fn query_storage_cleanup_candidates(
    connection: &Connection,
    schema: super::SchemaFlags,
    target: StorageCleanupTarget,
    image_root: Option<&std::path::Path>,
) -> Result<(StorageCleanupPreview, Vec<StorageCleanupRow>), String> {
    let row_bytes_expr = storage_row_bytes_expr(schema);
    let bookmark_col = if schema.has_bookmark_groups {
        "r.bookmark_id"
    } else {
        "NULL"
    };
    let file_image_col = if schema.has_file_representations {
        "f.image_path"
    } else {
        "NULL"
    };
    let files_join = if schema.has_file_representations {
        "LEFT JOIN clipboard_file_representations f ON f.sequence = r.sequence"
    } else {
        ""
    };
    let fmt_join = if schema.has_text_formatting {
        "LEFT JOIN clipboard_text_formatting fmt ON fmt.sequence = r.sequence"
    } else {
        ""
    };
    let where_clause = target.where_sql(schema.has_text_subtype);
    let sql = format!(
        "SELECT
            r.sequence,
            r.is_pinned,
            r.is_favorite,
            {bookmark_col},
            ({row_bytes_expr}) AS db_bytes,
            r.image_path,
            {file_image_col}
        FROM clipboard_records r
        LEFT JOIN clipboard_contents c ON c.sequence = r.sequence
        LEFT JOIN clipboard_titles t ON t.sequence = r.sequence
        LEFT JOIN clipboard_ocr o ON o.sequence = r.sequence
        {files_join}
        {fmt_join}
        WHERE {where_clause}
        ORDER BY r.sequence ASC"
    );
    let mut stmt = connection.prepare(&sql).map_err(storage_error)?;
    let mut rows = stmt.query([]).map_err(storage_error)?;
    let mut candidates = Vec::new();
    let mut hash = Sha256::new();
    hash.update(b"storage-target");
    hash.update([target.tag()]);
    while let Some(row) = rows.next().map_err(storage_error)? {
        let sequence: i64 = row.get(0).map_err(storage_error)?;
        let is_pinned: bool = row.get(1).map_err(storage_error)?;
        let is_favorite: bool = row.get(2).map_err(storage_error)?;
        let bookmark_id: Option<String> = row.get(3).map_err(storage_error)?;
        let db_bytes = u64::try_from(row.get::<_, i64>(4).map_err(storage_error)?)
            .map_err(|_| "storage_corrupt")?;
        let primary_image: Option<String> = row.get(5).map_err(storage_error)?;
        let file_image: Option<String> = row.get(6).map_err(storage_error)?;
        hash.update(sequence.to_le_bytes());
        hash.update([u8::from(is_pinned) | (u8::from(is_favorite) << 1)]);
        if let Some(ref bid) = bookmark_id {
            hash.update((bid.len() as u32).to_le_bytes());
            hash.update(bid.as_bytes());
        } else {
            hash.update(0u32.to_le_bytes());
        }
        let mut images = Vec::new();
        if let Some(path) = primary_image {
            images.push(path);
        }
        if let Some(path) = file_image {
            if !images.iter().any(|existing| existing == &path) {
                images.push(path);
            }
        }
        candidates.push(StorageCleanupRow {
            sequence,
            is_pinned,
            is_favorite,
            bookmark_id,
            bookmark_ids: Vec::new(),
            db_bytes,
            images,
        });
    }
    if schema.has_record_bookmarks && !candidates.is_empty() {
        let fav_seqs: Vec<i64> = candidates
            .iter()
            .filter_map(|row| row.is_favorite.then_some(row.sequence))
            .collect();
        if !fav_seqs.is_empty() {
            let mut bm_map = load_record_bookmark_ids(connection, &fav_seqs)?;
            for row in &mut candidates {
                if let Some(ids) = bm_map.remove(&row.sequence) {
                    hash.update(row.sequence.to_le_bytes());
                    hash.update((ids.len() as u32).to_le_bytes());
                    for bid in &ids {
                        hash.update((bid.len() as u32).to_le_bytes());
                        hash.update(bid.as_bytes());
                    }
                    row.bookmark_id = ids.last().cloned();
                    row.bookmark_ids = ids;
                } else if let Some(ref bid) = row.bookmark_id {
                    row.bookmark_ids = vec![bid.clone()];
                }
            }
        }
    } else {
        for row in &mut candidates {
            if let Some(ref bid) = row.bookmark_id {
                row.bookmark_ids = vec![bid.clone()];
            }
        }
    }
    let mut image_size_cache = std::collections::HashMap::new();
    let mut count = 0usize;
    let mut bytes = 0u64;
    let mut protected_count = 0usize;
    let mut protected_bytes = 0u64;
    let mut bookmarks = None;

    if target == StorageCleanupTarget::Bookmarks {
        let mut groups: Vec<BookmarkStorageBucket> = Vec::new();
        let mut group_index: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        if schema.has_bookmark_groups {
            let mut gstmt = connection
                .prepare_cached(
                    "SELECT id, name, color FROM bookmark_groups ORDER BY position ASC, created_at ASC",
                )
                .map_err(storage_error)?;
            let mut grows = gstmt.query([]).map_err(storage_error)?;
            while let Some(row) = grows.next().map_err(storage_error)? {
                let id: String = row.get(0).map_err(storage_error)?;
                let name: String = row.get(1).map_err(storage_error)?;
                let color: String = row.get(2).map_err(storage_error)?;
                hash.update(b"group");
                hash.update((id.len() as u32).to_le_bytes());
                hash.update(id.as_bytes());
                group_index.insert(id.clone(), groups.len());
                groups.push(BookmarkStorageBucket {
                    id: Some(id),
                    name,
                    color: Some(color),
                    count: 0,
                    bytes: 0,
                });
            }
        }
        let mut group_seen_images: Vec<std::collections::HashSet<String>> =
            vec![std::collections::HashSet::new(); groups.len()];
        let mut ungrouped = BookmarkStorageBucket {
            id: None,
            name: String::new(),
            color: None,
            count: 0,
            bytes: 0,
        };
        let mut ungrouped_seen_images = std::collections::HashSet::new();
        let mut total_seen_images = std::collections::HashSet::new();

        for row in &candidates {
            let matched_groups: Vec<usize> = row
                .bookmark_ids
                .iter()
                .filter_map(|id| group_index.get(id.as_str()).copied())
                .collect();
            count += 1;
            bytes = bytes.saturating_add(row.db_bytes);
            if matched_groups.is_empty() {
                ungrouped.count = ungrouped.count.saturating_add(1);
                ungrouped.bytes = ungrouped.bytes.saturating_add(row.db_bytes);
                for img in &row.images {
                    let len = disk_image_bytes(image_root, &mut image_size_cache, img);
                    if ungrouped_seen_images.insert(img.clone()) {
                        ungrouped.bytes = ungrouped.bytes.saturating_add(len);
                    }
                    if total_seen_images.insert(img.clone()) {
                        bytes = bytes.saturating_add(len);
                    }
                }
            } else {
                for idx in matched_groups {
                    let bucket = &mut groups[idx];
                    let seen_images = &mut group_seen_images[idx];
                    bucket.count = bucket.count.saturating_add(1);
                    bucket.bytes = bucket.bytes.saturating_add(row.db_bytes);
                    for img in &row.images {
                        let len = disk_image_bytes(image_root, &mut image_size_cache, img);
                        if seen_images.insert(img.clone()) {
                            bucket.bytes = bucket.bytes.saturating_add(len);
                        }
                    }
                }
                for img in &row.images {
                    let len = disk_image_bytes(image_root, &mut image_size_cache, img);
                    if total_seen_images.insert(img.clone()) {
                        bytes = bytes.saturating_add(len);
                    }
                }
            }
        }
        if ungrouped.count > 0 {
            groups.push(ungrouped);
        }
        bookmarks = Some(groups);
    } else {
        if target == StorageCleanupTarget::All && schema.has_bookmark_groups {
            let mut groups: Vec<BookmarkStorageBucket> = Vec::new();
            let mut gstmt = connection
                .prepare_cached(
                    "SELECT id, name, color FROM bookmark_groups ORDER BY position ASC, created_at ASC",
                )
                .map_err(storage_error)?;
            let mut grows = gstmt.query([]).map_err(storage_error)?;
            while let Some(row) = grows.next().map_err(storage_error)? {
                let id: String = row.get(0).map_err(storage_error)?;
                let name: String = row.get(1).map_err(storage_error)?;
                let color: String = row.get(2).map_err(storage_error)?;
                hash.update(b"group");
                hash.update((id.len() as u32).to_le_bytes());
                hash.update(id.as_bytes());
                groups.push(BookmarkStorageBucket {
                    id: Some(id),
                    name,
                    color: Some(color),
                    count: 0,
                    bytes: 0,
                });
            }
            bookmarks = Some(groups);
        }
        let splits_protected = target.supports_protected_split();
        let mut seen_primary_images = std::collections::HashSet::new();
        let mut seen_protected_images = std::collections::HashSet::new();
        for row in &candidates {
            if !(splits_protected && (row.is_pinned || row.is_favorite)) {
                count += 1;
                bytes = bytes.saturating_add(row.db_bytes);
                for img in &row.images {
                    if seen_primary_images.insert(img.clone()) {
                        let len = disk_image_bytes(image_root, &mut image_size_cache, img);
                        bytes = bytes.saturating_add(len);
                    }
                }
            }
        }
        if splits_protected {
            for row in &candidates {
                if row.is_pinned || row.is_favorite {
                    protected_count += 1;
                    protected_bytes = protected_bytes.saturating_add(row.db_bytes);
                    for img in &row.images {
                        if !seen_primary_images.contains(img)
                            && seen_protected_images.insert(img.clone())
                        {
                            let len = disk_image_bytes(image_root, &mut image_size_cache, img);
                            protected_bytes = protected_bytes.saturating_add(len);
                        }
                    }
                }
            }
        }
    }

    let preview = StorageCleanupPreview {
        token: format!("{:x}", hash.finalize()),
        count,
        bytes,
        protected_count,
        protected_bytes,
        bookmarks,
    };
    Ok((preview, candidates))
}

fn delete_sequences_in_tx(
    transaction: &rusqlite::Transaction<'_>,
    sequences: &[i64],
    has_blobs: bool,
    has_text_subtype: bool,
) -> Result<ClipboardCleanupOutcome, String> {
    let mut images = std::collections::HashSet::new();
    let mut blobs = std::collections::HashSet::new();
    let mut removed_links = Vec::new();
    let mut collected_bytes = 0;
    let mut removed_links_overflowed = false;
    let mut removed_files = false;
    {
        let (subtype_filter, link_text) = if has_text_subtype {
            (
                "AND r.text_subtype = 'link'",
                "CASE WHEN octet_length(c.text) <= ?3 THEN c.text ELSE '' END",
            )
        } else {
            ("", "CASE WHEN octet_length(c.text) <= ?3 THEN c.text END")
        };
        // The contents lookup is conditional and stops after the first omitted link.
        let sql = format!(
            "SELECT r.kind, r.image_path, f.image_path,
                CASE WHEN ?2 AND r.kind = 'text' {subtype_filter} THEN (
                    SELECT {link_text} FROM clipboard_contents c WHERE c.sequence = r.sequence
                ) END
             FROM clipboard_records r
             LEFT JOIN clipboard_file_representations f ON f.sequence = r.sequence
             WHERE r.sequence = ?1"
        );
        let mut record_query = transaction.prepare_cached(&sql).map_err(storage_error)?;
        for &seq in sequences {
            if let Some((kind, primary, file_rep, link)) = record_query
                .query_row(
                    params![seq, !removed_links_overflowed, MAX_LINK_UTF8_BYTES as i64],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                        ))
                    },
                )
                .optional()
                .map_err(storage_error)?
            {
                if kind == "files" {
                    removed_files = true;
                }
                if let Some(path) = primary {
                    images.insert(path);
                }
                if let Some(path) = file_rep {
                    images.insert(path);
                }
                if let Some(text) = link.filter(|text| {
                    (has_text_subtype && text.is_empty())
                        || is_deleted_link_candidate(text, has_text_subtype)
                }) {
                    collected_bytes += text.len();
                    if text.is_empty()
                        || removed_links.len() == MAX_DELETED_LINKS
                        || collected_bytes > MAX_DELETED_LINK_BYTES
                    {
                        removed_links.clear();
                        removed_links_overflowed = true;
                    } else {
                        removed_links.push(text);
                    }
                }
            }
        }
    }
    if has_blobs && !sequences.is_empty() {
        let mut blob_query = transaction
            .prepare_cached(
                "SELECT c.text_blob_path, fmt.html_blob_path, fmt.rtf_blob_path
                 FROM clipboard_records r
                 LEFT JOIN clipboard_contents c ON c.sequence = r.sequence
                 LEFT JOIN clipboard_text_formatting fmt ON fmt.sequence = r.sequence
                 WHERE r.sequence = ?1",
            )
            .map_err(storage_error)?;
        for &seq in sequences {
            if let Some((text_b, html_b, rtf_b)) = blob_query
                .query_row([seq], |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                })
                .optional()
                .map_err(storage_error)?
            {
                for rel in [text_b, html_b, rtf_b].into_iter().flatten() {
                    blobs.insert(rel);
                }
            }
        }
    }
    let mut removed = 0usize;
    {
        let mut delete_stmt = transaction
            .prepare_cached("DELETE FROM clipboard_records WHERE sequence = ?1")
            .map_err(storage_error)?;
        for &seq in sequences {
            removed += delete_stmt.execute([seq]).map_err(storage_error)?;
        }
    }
    let mut unreferenced = Vec::new();
    for image in images {
        if !image_referenced(transaction, &image)? {
            transaction
                .execute(
                    "INSERT OR IGNORE INTO clipboard_pending_image_deletions(image_path) VALUES(?1)",
                    [&image],
                )
                .map_err(storage_error)?;
            unreferenced.push(image);
        }
    }
    let mut unreferenced_blobs = Vec::new();
    if has_blobs {
        for blob in blobs {
            if !blob_referenced(transaction, &blob)? {
                unreferenced_blobs.push(blob);
            }
        }
    }
    Ok(ClipboardCleanupOutcome {
        removed,
        unreferenced_images: unreferenced,
        removed_files,
        unreferenced_blobs,
        removed_links,
        removed_links_overflowed,
    })
}

pub(super) fn ensure_translation_preferences(
    connection: &rusqlite::Connection,
) -> Result<(), String> {
    connection
        .execute_batch(
            "INSERT OR IGNORE INTO preferences(key,value) VALUES
            ('translation_engine','edge'),
            ('translation_auto_fallback','true'),
            ('translation_source','auto'),
            ('translation_primary','en'),
            ('translation_secondary','zh-CN');
            DELETE FROM preferences WHERE key IN (
                'translation_proxy_url',
                'translation_proxy_enabled',
                'translation_proxy_scopes'
            );",
        )
        .map_err(storage_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::fingerprint;

    fn record(id: &str, text: &str) -> ClipboardRecord {
        ClipboardRecord {
            id: id.into(),
            kind: "text".into(),
            text: text.into(),
            date: "2026-11-14T12:00:00.000Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: fingerprint("text", text.as_bytes()),
        }
    }

    #[test]
    fn ordinary_keyset_mixed_bookmark_ties_and_section_boundaries() {
        use ClipboardPageDirection::{Newer, Older};
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let group = db.bookmark_group_create("Work", "crimson").unwrap();
        let miss_kind_text = serde_json::to_string(&[file_path("a.b")]).unwrap();
        for (id, text, kind, pinned, bookmarked, order) in [
            ("pin", "a.b literal", "text", true, true, 0),
            ("miss-pin", "ax.yb pinned fuzzy", "text", true, true, 1),
            ("r1", "ax.yb one", "text", false, true, 8),
            ("r2", "ax.yb two", "text", false, true, 9),
            ("r3", "ax.yb three", "text", false, true, 8),
            ("r4", "ax.yb four", "text", false, true, 6),
            ("r5", "ax.yb five", "text", false, true, 9),
            ("miss-regex", "axb regex only", "text", false, true, 7),
            ("miss-bookmark", "a.b outside", "text", false, false, 8),
            (
                "miss-kind",
                miss_kind_text.as_str(),
                "files",
                false,
                true,
                9,
            ),
        ] {
            let mut item = record(id, text);
            item.kind = kind.into();
            item.fingerprint = fingerprint(kind, text.as_bytes());
            item.is_pinned = pinned;
            db.clipboard_insert(&item).unwrap();
            if bookmarked {
                db.clipboard_set_bookmark(id, Some(&group.id)).unwrap();
            }
            db.connection
                .execute(
                    "UPDATE clipboard_records SET favorite_order=?1,created_at=42 WHERE id=?2",
                    params![order, id],
                )
                .unwrap();
            db.connection
                .execute(
                    "UPDATE clipboard_record_bookmarks SET sort_order=?1 WHERE record_sequence=(SELECT sequence FROM clipboard_records WHERE id=?2)",
                    params![order, id],
                )
                .unwrap();
        }
        let page = |cursor: Option<&ClipboardCursor>, direction, limit| {
            db.clipboard_keyset_page(
                "a.b",
                false,
                Some(&group.id),
                Some("text"),
                cursor,
                limit,
                Default::default(),
                direction,
            )
            .unwrap()
        };
        let check = |p: &ClipboardKeysetPage, ids: &[&str], more| {
            assert_eq!(
                p.page
                    .records
                    .iter()
                    .map(|r| r.id.as_str())
                    .collect::<Vec<_>>(),
                ids
            );
            assert_eq!(p.page.total_records, 6);
            assert_eq!(p.page.has_more, more);
        };
        let pin = page(None, Older, 1);
        check(&pin, &["pin"], true);
        assert!(pin.page.cursor.unwrap().pinned);
        assert!(pin.first_ordinary_cursor.is_none() && pin.last_ordinary_cursor.is_none());
        let top = page(None, Older, 2);
        check(&top, &["pin", "r5"], true);
        let wire = serde_json::to_value(&top).unwrap();
        assert_eq!(wire["firstOrdinaryCursor"]["createdAt"], 42);
        assert_eq!(wire["firstOrdinaryCursor"]["favoriteOrder"], 9);
        assert_eq!(wire["cursor"], wire["lastOrdinaryCursor"]);
        let middle = page(top.last_ordinary_cursor.as_ref(), Older, 2);
        check(&middle, &["r2", "r3"], true);
        let bottom = page(middle.last_ordinary_cursor.as_ref(), Older, 2);
        check(&bottom, &["r1", "r4"], false);
        let back = page(bottom.first_ordinary_cursor.as_ref(), Newer, 2);
        check(&back, &["r2", "r3"], true);
        check(
            &page(back.last_ordinary_cursor.as_ref(), Older, 2),
            &["r1", "r4"],
            false,
        );
        let head = page(back.first_ordinary_cursor.as_ref(), Newer, 2);
        check(&head, &["r5"], false);
        let empty = page(head.first_ordinary_cursor.as_ref(), Newer, 2);
        check(&empty, &[], false);
        let wire = serde_json::to_value(empty).unwrap();
        for key in ["cursor", "firstOrdinaryCursor", "lastOrdinaryCursor"] {
            assert!(wire.get(key).unwrap().is_null());
        }
    }

    #[test]
    fn ordinary_offset_seeks_across_filters_clamps_bounds_and_keeps_keyset_sql_offset_free() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let group = db.bookmark_group_create("JumpTag", "crimson").unwrap();
        for i in 1..=20usize {
            let mut item = record(&format!("ord-{i}"), &format!("a.b item {i}"));
            if i % 4 == 0 {
                item.kind = "image".into();
                item.image_path = Some(format!("origin/ab/{i:064x}.png"));
            }
            db.clipboard_insert(&item).unwrap();
            if i <= 12 {
                db.clipboard_set_bookmark(&item.id, Some(&group.id))
                    .unwrap();
            }
        }
        for i in 1..=3usize {
            let mut pin = record(&format!("pin-{i}"), &format!("a.b pinned {i}"));
            pin.is_pinned = true;
            db.clipboard_insert(&pin).unwrap();
            db.clipboard_set_bookmark(&pin.id, Some(&group.id)).unwrap();
        }

        // Normal keyset path must never emit OFFSET and omits ordinaryOffset on the wire.
        KEYSET_SQL.set(Some(String::new()));
        let keyset_first = db
            .clipboard_keyset_page(
                "",
                false,
                None,
                None,
                None,
                5,
                Default::default(),
                ClipboardPageDirection::Older,
            )
            .unwrap();
        let sql = KEYSET_SQL.take().unwrap();
        assert!(
            !sql.contains("OFFSET"),
            "unexpected OFFSET in keyset SQL: {sql}"
        );
        assert!(keyset_first.ordinary_offset.is_none());
        let first_wire = serde_json::to_value(&keyset_first).unwrap();
        assert!(first_wire.get("ordinaryOffset").is_none());

        // Unfiltered ordinary offset skips pinned rows and reports exact cursors + offset.
        let jumped = db
            .clipboard_keyset_page_with_offset(
                "",
                false,
                None,
                None,
                None,
                4,
                Default::default(),
                ClipboardPageDirection::Older,
                Some(6),
            )
            .unwrap();
        assert_eq!(jumped.page.total_records, 23);
        assert_eq!(jumped.ordinary_offset, Some(6));
        assert!(jumped.page.has_more);
        let jumped_ids: Vec<_> = jumped.page.records.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(jumped_ids, ["ord-14", "ord-13", "ord-12", "ord-11"]);
        assert_eq!(
            jumped.first_ordinary_cursor.as_ref().map(|c| c.sequence),
            db.clipboard_record("ord-14").ok().map(|_| 14)
        );
        assert_eq!(
            jumped.last_ordinary_cursor.as_ref().map(|c| c.sequence),
            Some(11)
        );

        // Keyset continuation from the jumped page's first/last cursors works in both directions.
        let next = db
            .clipboard_keyset_page(
                "",
                false,
                None,
                None,
                jumped.last_ordinary_cursor.as_ref(),
                2,
                Default::default(),
                ClipboardPageDirection::Older,
            )
            .unwrap();
        assert_eq!(
            next.page
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["ord-10", "ord-9"]
        );
        let prev = db
            .clipboard_keyset_page(
                "",
                false,
                None,
                None,
                jumped.first_ordinary_cursor.as_ref(),
                2,
                Default::default(),
                ClipboardPageDirection::Newer,
            )
            .unwrap();
        assert_eq!(
            prev.page
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["ord-16", "ord-15"]
        );

        // Out-of-bounds offset clamps cleanly to the tail page instead of returning empty.
        let clamped = db
            .clipboard_keyset_page_with_offset(
                "",
                false,
                None,
                None,
                None,
                4,
                Default::default(),
                ClipboardPageDirection::Older,
                Some(999),
            )
            .unwrap();
        assert_eq!(clamped.ordinary_offset, Some(16));
        assert!(!clamped.page.has_more);
        assert_eq!(
            clamped
                .page
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["ord-4", "ord-3", "ord-2", "ord-1"]
        );

        // Kind-filtered offset query.
        let kind_jumped = db
            .clipboard_keyset_page_with_offset(
                "",
                false,
                None,
                Some("image"),
                None,
                2,
                Default::default(),
                ClipboardPageDirection::Older,
                Some(2),
            )
            .unwrap();
        assert_eq!(kind_jumped.page.total_records, 5);
        assert_eq!(kind_jumped.ordinary_offset, Some(2));
        assert!(kind_jumped.page.has_more);
        assert_eq!(
            kind_jumped
                .page
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["ord-12", "ord-8"]
        );

        // Bookmark-filtered offset query skips pinned rows and counts all matches.
        let bookmark_jumped = db
            .clipboard_keyset_page_with_offset(
                "",
                true,
                Some(&group.id),
                None,
                None,
                3,
                Default::default(),
                ClipboardPageDirection::Older,
                Some(4),
            )
            .unwrap();
        assert_eq!(bookmark_jumped.page.total_records, 15);
        assert_eq!(bookmark_jumped.ordinary_offset, Some(4));
        assert!(bookmark_jumped.page.has_more);
        assert_eq!(
            bookmark_jumped
                .page
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["ord-8", "ord-7", "ord-6"]
        );

        // Mixed search mode with ordinary_offset sums pinned + ordinary totalRecords and omits pinned rows.
        let mixed_jumped = db
            .clipboard_keyset_page_with_offset(
                "a.b",
                false,
                None,
                None,
                None,
                4,
                Default::default(),
                ClipboardPageDirection::Older,
                Some(5),
            )
            .unwrap();
        assert_eq!(mixed_jumped.page.total_records, 23);
        assert_eq!(mixed_jumped.ordinary_offset, Some(5));
        assert!(mixed_jumped.page.records.iter().all(|r| !r.is_pinned));
        assert_eq!(
            mixed_jumped
                .page
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["ord-15", "ord-14", "ord-13", "ord-12"]
        );

        // Invalid argument rejections.
        assert_eq!(
            db.clipboard_keyset_page_with_offset(
                "",
                false,
                None,
                None,
                jumped.last_ordinary_cursor.as_ref(),
                4,
                Default::default(),
                ClipboardPageDirection::Older,
                Some(2),
            )
            .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_keyset_page_with_offset(
                "",
                false,
                None,
                None,
                None,
                4,
                Default::default(),
                ClipboardPageDirection::Newer,
                Some(2),
            )
            .unwrap_err(),
            "invalid_argument"
        );
    }

    struct KeysetFixture(std::path::PathBuf);

    impl KeysetFixture {
        fn seed(size: usize) -> Self {
            let dir = std::env::temp_dir().join(format!("nami-keyset-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&dir).unwrap();
            let fixture = Self(dir);
            let mut db = HistoryDatabase::open(&fixture.0.join("test.sqlite3")).unwrap();
            for start in (1..=size).step_by(10_000) {
                let end = (start + 9999).min(size);
                let tx = db.connection.transaction().unwrap();
                tx.execute("WITH RECURSIVE n(i) AS (VALUES(?1) UNION ALL SELECT i+1 FROM n WHERE i<?2)
                    INSERT INTO clipboard_records(id,kind,summary,date,created_at,is_favorite,is_pinned,fingerprint)
                    SELECT CAST(i AS TEXT),'text','fixture '||i,'2026-01-01T00:00:00Z',i/80,0,i%100=0,CAST(i AS TEXT) FROM n", params![start as i64,end as i64]).unwrap();
                tx.execute("INSERT INTO clipboard_contents(sequence,text,search_folded)
                    SELECT sequence,summary,summary FROM clipboard_records WHERE sequence BETWEEN ?1 AND ?2",params![start as i64,end as i64]).unwrap();
                tx.commit().unwrap();
            }
            fixture
        }

        fn reader(&self) -> HistoryDatabase {
            HistoryDatabase::open_read_only(&self.0.join("test.sqlite3")).unwrap()
        }
    }

    impl Drop for KeysetFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    thread_local! {
        static KEYSET_SQL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) fn capture_keyset_sql(statement: &rusqlite::Statement<'_>) {
        KEYSET_SQL.with_borrow_mut(|sql| {
            if sql.is_some() {
                *sql = statement.expanded_sql();
            }
        });
    }

    #[test]
    #[ignore = "explicit 1M capacity check; only six anchored page queries"]
    fn ordinary_keyset_million_anchors_and_plans() {
        use ClipboardPageDirection::{Newer, Older};
        const SIZE: usize = 1_000_000;
        const LIMIT: usize = 50;
        let fixture = KeysetFixture::seed(SIZE);
        let root = fixture.0.clone();
        let reader = fixture.reader();
        for seq in [SIZE - 1, SIZE / 2 - 1, 1] {
            let anchor = reader.connection.query_row("SELECT created_at,sequence FROM clipboard_records WHERE sequence=?1 AND is_pinned=0", [seq as i64], |r| Ok(ClipboardCursor {pinned: false, created_at:r.get(0)?, sequence:r.get(1)?, favorite_order:None})).unwrap();
            for direction in [Older, Newer] {
                KEYSET_SQL.set(Some(String::new()));
                let start = Instant::now();
                let p = reader
                    .clipboard_keyset_page(
                        "",
                        false,
                        None,
                        None,
                        Some(&anchor),
                        LIMIT,
                        Default::default(),
                        direction,
                    )
                    .unwrap();
                let elapsed = start.elapsed();
                let mut expected: Vec<_> = if direction == Older {
                    (1..seq)
                        .rev()
                        .filter(|i| i % 100 != 0)
                        .take(LIMIT + 1)
                        .collect()
                } else {
                    (seq + 1..=SIZE)
                        .filter(|i| i % 100 != 0)
                        .take(LIMIT + 1)
                        .collect()
                };
                assert_eq!(p.page.total_records, SIZE);
                assert_eq!(p.page.has_more, expected.len() > LIMIT);
                expected.truncate(LIMIT);
                if direction == Newer {
                    expected.reverse();
                }
                assert!(p
                    .page
                    .records
                    .iter()
                    .map(|r| r.id.parse::<usize>().unwrap())
                    .eq(expected.iter().copied()));
                assert_eq!(
                    p.first_ordinary_cursor.map(|c| c.sequence as usize),
                    expected.first().copied()
                );
                assert_eq!(
                    p.last_ordinary_cursor.map(|c| c.sequence as usize),
                    expected.last().copied()
                );
                let sql = KEYSET_SQL.take().unwrap();
                let plan = reader
                    .connection
                    .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                    .unwrap()
                    .query_map([], |r| r.get::<_, String>(3))
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                assert!(
                    plan.iter().any(|line| line
                        .contains("SEARCH clipboard_records USING COVERING INDEX clipboard_order")),
                    "{plan:?}"
                );
                println!(
                    "1M seq={seq} {direction:?} rows={} hasMore={} DB={elapsed:?} plan={plan:?}",
                    expected.len(),
                    p.page.has_more
                );
            }
        }
        drop(reader);
        drop(fixture);
        assert!(
            !root.exists(),
            "synthetic DB directory and sidecars must be reclaimed"
        );
    }

    #[test]
    #[ignore = "explicit full bidirectional traversal of isolated 10k/100k synthetic databases"]
    fn ordinary_keyset_large_round_trip() {
        use ClipboardPageDirection::{Newer, Older};
        const LIMIT: usize = 50;
        for size in [10_000usize, 100_000] {
            let fixture = KeysetFixture::seed(size);
            let reader = fixture.reader();
            let pinned = (1..=size).rev().filter(|i| i % 100 == 0);
            let ordinary: Vec<_> = (1..=size).rev().filter(|i| i % 100 != 0).collect();
            let all: Vec<_> = pinned.chain(ordinary.iter().copied()).collect();
            let mut older_us = Vec::new();
            let mut newer_us = Vec::new();
            let mut fetch =
                |anchor: Option<&ClipboardCursor>, direction, expected: &[usize], more| {
                    let start = Instant::now();
                    let p = reader
                        .clipboard_keyset_page(
                            "",
                            false,
                            None,
                            None,
                            anchor,
                            LIMIT,
                            Default::default(),
                            direction,
                        )
                        .unwrap();
                    (if direction == Older {
                        &mut older_us
                    } else {
                        &mut newer_us
                    })
                    .push(start.elapsed().as_micros());
                    assert_eq!(p.page.total_records, size);
                    assert_eq!(p.page.has_more, more);
                    assert!(p
                        .page
                        .records
                        .iter()
                        .map(|r| r.id.parse::<usize>().unwrap())
                        .eq(expected.iter().copied()));
                    let edges = [
                        p.first_ordinary_cursor.as_ref(),
                        p.last_ordinary_cursor.as_ref(),
                    ];
                    let mut ord = expected.iter().copied().filter(|i| i % 100 != 0);
                    for (edge, id) in edges.into_iter().zip([ord.clone().next(), ord.next_back()]) {
                        assert_eq!(
                            edge.map(|c| (c.sequence, c.created_at)),
                            id.map(|i| (i as i64, (i / 80) as i64))
                        );
                    }
                    p
                };
            let mut p = ClipboardKeysetPage::default();
            for (i, chunk) in all.chunks(LIMIT).enumerate() {
                p = fetch(p.page.cursor.as_ref(), Older, chunk, (i + 1) * LIMIT < size);
            }
            for (i, chunk) in ordinary[..ordinary.len() - LIMIT]
                .rchunks(LIMIT)
                .enumerate()
            {
                p = fetch(
                    p.first_ordinary_cursor.as_ref(),
                    Newer,
                    chunk,
                    (i + 2) * LIMIT < ordinary.len(),
                );
            }
            fetch(p.first_ordinary_cursor.as_ref(), Newer, &[], false);
            for (direction, mut samples) in [("older", older_us), ("newer", newer_us)] {
                samples.sort_unstable();
                println!(
                    "{size} {direction}: {} pages, DB p95 {} us",
                    samples.len(),
                    samples[samples.len() * 95 / 100]
                );
            }
        }
    }

    #[test]
    fn clipboard_mixed_search_falls_back_by_section_and_keeps_cursor_stable() {
        let mut db = HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        for (id, text, pinned, favorite) in [
            ("pin-literal-old", "a.b literal older", true, false),
            ("pin-literal-new", "a.b literal newer", true, false),
            ("pin-regex", "axb pinned", true, true),
            ("regular-regex", "axb regular", false, true),
            ("regular-fuzzy", "ax.yb fallback", false, false),
            ("invalid-regex-fuzzy", "[Notebook", false, false),
            ("note-literal", "Unrelated body", false, false),
        ] {
            let mut item = record(id, text);
            item.is_pinned = pinned;
            item.is_favorite = favorite;
            db.clipboard_insert(&item).unwrap();
        }
        db.clipboard_edit("note-literal", "a.b in excluded notes", None)
            .unwrap();
        let image = image_record("image-regex");
        db.clipboard_insert(&image).unwrap();
        db.clipboard_index_image(&image.id, &image.fingerprint, "azb in OCR")
            .unwrap();
        let mixed = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Mixed,
            note: false,
            ..ClipboardSearchOptions::default()
        };
        let search = |query, favorites, kind, cursor, limit| {
            db.clipboard_page_with_search(query, favorites, kind, cursor, limit, mixed)
                .unwrap()
        };
        let full_pinned = search("a.b", false, None, None, 2);
        assert!(full_pinned.records.iter().all(|item| item.is_pinned));
        assert!(full_pinned.has_more);
        let after_pinned = search("a.b", false, None, full_pinned.cursor.as_ref(), 2);
        assert_eq!(
            after_pinned
                .records
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["regular-fuzzy"]
        );
        assert!(!after_pinned.has_more);
        let first = search("a.b", false, None, None, 1);
        assert_eq!(first.records[0].id, "pin-literal-new");
        assert_eq!(first.total_records, 3);
        assert!(first.has_more);
        let second = search("a.b", false, None, first.cursor.as_ref(), 2);
        assert_eq!(
            second
                .records
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["pin-literal-old", "regular-fuzzy"]
        );
        assert!(!second.has_more);
        let exhausted = search("a.b", false, None, second.cursor.as_ref(), 2);
        assert!(exhausted.records.is_empty());
        assert_eq!(exhausted.total_records, 3);
        assert_eq!(search("a.b", true, Some("text"), None, 20).total_records, 0);
        assert_eq!(search("^axb", false, None, None, 20).total_records, 0);
        let invalid = search("[nbk", false, None, None, 20);
        assert_eq!(invalid.total_records, 1);
        assert_eq!(invalid.records[0].id, "invalid-regex-fuzzy");
        assert_eq!(
            search("a..b", false, Some("image"), None, 20).total_records,
            0
        );
        assert_eq!(search("", false, None, None, 20).total_records, 8);
    }

    #[test]
    fn short_mixed_counts_keep_section_fallback_scope_and_ocr_origin() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut image = image_record("image");
        image.is_pinned = true;
        db.clipboard_insert(&image).unwrap();
        db.clipboard_edit("image", "海浪", None).unwrap();
        db.clipboard_index_image("image", &image.fingerprint, "海浪")
            .unwrap();
        let mut pin = record("pin", "海风浪 春细雨");
        pin.is_pinned = true;
        pin.is_favorite = true;
        db.clipboard_insert(&pin).unwrap();
        db.clipboard_insert(&record("ordinary", "海风浪 春雨"))
            .unwrap();

        let mixed = ClipboardSearchOptions::default();
        let body_only = ClipboardSearchOptions {
            note: false,
            image_text: false,
            ..mixed
        };
        let exact = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Exact,
            ..mixed
        };
        for (needle, options, favorite, kind, expected) in [
            (
                "海浪",
                mixed,
                false,
                None,
                vec![("image", true), ("ordinary", false)],
            ),
            ("海浪", exact, false, None, vec![("image", true)]),
            (
                "海浪",
                body_only,
                false,
                None,
                vec![("pin", false), ("ordinary", false)],
            ),
            ("海浪", mixed, true, Some("text"), vec![("pin", false)]),
            (
                "春雨",
                mixed,
                false,
                None,
                vec![("pin", false), ("ordinary", false)],
            ),
        ] {
            let mut cursor = None;
            for (index, row) in expected.iter().enumerate() {
                let page = db
                    .clipboard_page_with_search(needle, favorite, kind, cursor.as_ref(), 1, options)
                    .unwrap();
                assert_eq!(page.total_records, expected.len());
                assert_eq!(page.records.len(), 1);
                assert_eq!(
                    (
                        page.records[0].id.as_str(),
                        page.records[0].image_text_match
                    ),
                    *row
                );
                assert_eq!(page.has_more, index + 1 < expected.len());
                cursor = page.cursor;
            }
        }
    }

    #[test]
    fn clipboard_search_rules_scope_pagination_and_ocr_origin() {
        let mut db = HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        let mut body = record("body", "Synthetic Notebook 42");
        body.is_favorite = true;
        db.clipboard_insert(&body).unwrap();
        db.clipboard_insert(&record("note", "Plain unrelated body"))
            .unwrap();
        db.clipboard_edit("note", "Notebook 77", None).unwrap();
        let mut image = image_record("ocr");
        image.is_pinned = true;
        db.clipboard_insert(&image).unwrap();
        db.clipboard_index_image(&image.id, &image.fingerprint, "Notebook 99")
            .unwrap();
        let all = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Exact,
            ..ClipboardSearchOptions::default()
        };
        let query = |query, search| {
            db.clipboard_page_with_search(query, false, None, None, 10, search)
                .unwrap()
        };
        let exact = query("NOTEBOOK", all);
        assert_eq!(exact.total_records, 3);
        assert_eq!(
            exact
                .records
                .iter()
                .filter(|r| r.image_text_match)
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["ocr"]
        );
        assert!(query("", all).records.iter().all(|r| !r.image_text_match));
        assert_eq!(
            query(
                "NOTEB",
                ClipboardSearchOptions {
                    note: false,
                    image_text: false,
                    ..all
                }
            )
            .records[0]
                .id,
            "body"
        );
        assert_eq!(
            query(
                "NO",
                ClipboardSearchOptions {
                    body: false,
                    image_text: false,
                    ..all
                }
            )
            .records[0]
                .id,
            "note"
        );
        let fuzzy = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Fuzzy,
            ..all
        };
        assert_eq!(query("NBK", fuzzy).total_records, 3);
        assert_eq!(query("NBK", all).total_records, 0);
        assert_eq!(query("K8N", fuzzy).total_records, 0);
        let regex = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Regex,
            ..all
        };
        assert_eq!(query(r"^Notebook (77|99)$", regex).total_records, 2);
        assert_eq!(query(r"^notebook", regex).total_records, 0);
        let scoped = ClipboardSearchOptions {
            body: false,
            note: false,
            ..regex
        };
        let hits = query(r"^Notebook \d+$", scoped);
        assert_eq!(hits.total_records, 1);
        assert!(hits.records[0].image_text_match);
        assert_eq!(
            db.clipboard_page_with_search(r"\d+$", true, Some("text"), None, 1, regex)
                .unwrap()
                .records[0]
                .id,
            "body"
        );
        let first = db
            .clipboard_page_with_search(r"\d+$", false, None, None, 1, regex)
            .unwrap();
        let second = db
            .clipboard_page_with_search(r"\d+$", false, None, first.cursor.as_ref(), 2, regex)
            .unwrap();
        assert_eq!(first.records[0].id, "ocr");
        assert!(first.has_more);
        assert_eq!(second.total_records, 3);
        assert_eq!(
            second
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["note", "body"]
        );
        assert_eq!(
            db.clipboard_page_with_search("[", false, None, None, 10, regex)
                .unwrap_err(),
            "clipboard_invalid_regex"
        );
        assert_eq!(
            db.clipboard_page_with_search(
                "hello",
                false,
                None,
                None,
                10,
                ClipboardSearchOptions {
                    body: false,
                    note: false,
                    image_text: false,
                    ..all
                }
            )
            .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(query("notebook", all).total_records, 3);
    }

    #[test]
    fn clipboard_age_policy_persists_and_prunes_search_after_reopen() {
        let path =
            std::env::temp_dir().join(format!("nami-retention-{}.sqlite3", uuid::Uuid::new_v4()));
        let mut db = HistoryDatabase::open(&path).unwrap();
        let policy = Some(HistoryPolicy {
            limit: 500,
            max_age_days: Some(7),
            max_storage_mb: None,
        });
        let mut expired = record("expired", "synthetic expired searchable body");
        expired.date = "2001-01-01T00:00:00.000Z".into();
        db.clipboard_insert(&expired).unwrap();
        let mut protected = record("favorite", "synthetic favorite");
        protected.date = expired.date.clone();
        protected.is_favorite = true;
        db.clipboard_insert(&protected).unwrap();
        let mut later = record("later", "synthetic will age");
        later.date = chrono::Utc::now().to_rfc3339();
        db.clipboard_insert(&later).unwrap();
        let preview = db.records_cleanup_preview(policy).unwrap();
        assert_eq!(preview.count, 1);
        assert_eq!(
            db.clipboard_cleanup(policy, 0, Some(&preview.token))
                .unwrap()
                .0,
            1
        );
        assert_eq!(
            db.clipboard_page("searchable body", false, None, 100)
                .unwrap()
                .total_records,
            0
        );
        db.connection
            .execute(
                "UPDATE clipboard_records SET date='2001-01-01T00:00:00.000Z' WHERE id='later'",
                [],
            )
            .unwrap();
        drop(db);

        let mut db = HistoryDatabase::open(&path).unwrap();
        let saved = db.clipboard_history_policy().unwrap();
        assert_eq!(Some(saved), policy);
        assert_eq!(db.clipboard_cleanup(Some(saved), 0, None).unwrap().0, 1);
        assert_eq!(
            db.clipboard_page("", false, None, 100).unwrap().records[0].id,
            "favorite"
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn clipboard_retention_keeps_old_rows_until_count_is_exceeded_and_protects_flags() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let policy = HistoryPolicy {
            limit: 2,
            ..Default::default()
        };
        let mut old = record("old", "unique searchable body");
        old.date = "2001-01-01T00:00:00.000Z".into();
        db.clipboard_insert(&old).unwrap();
        db.clipboard_insert(&record("newer", "newer")).unwrap();
        assert_eq!(db.records_cleanup_preview(Some(policy)).unwrap().count, 0);
        db.clipboard_insert(&record("newest", "newest")).unwrap();
        for flag in ["favorite", "pin"] {
            db.clipboard_insert(&record(flag, flag)).unwrap();
            db.clipboard_update(flag, flag).unwrap();
        }
        let token = db.records_cleanup_preview(Some(policy)).unwrap().token;
        assert_eq!(
            db.clipboard_cleanup(Some(policy), 0, Some(&token)).unwrap(),
            (1, vec![])
        );
        assert!(db.clipboard_record("old").is_err());
        assert_eq!(
            db.clipboard_page("searchable", false, None, 100)
                .unwrap()
                .total_records,
            0
        );
        assert_eq!(db.clipboard_unprotected_count().unwrap(), 2);
        assert!(db.clipboard_record("favorite").unwrap().is_favorite);
        assert!(db.clipboard_record("pin").unwrap().is_pinned);
        assert_eq!(db.clipboard_history_policy().unwrap(), policy);
    }

    #[test]
    fn clipboard_retention_confirmation_rejects_a_changed_set_or_rolled_back_write() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let policy = HistoryPolicy {
            limit: 1,
            ..Default::default()
        };
        db.clipboard_insert(&record("first", "first")).unwrap();
        let original = db.records_cleanup_preview(Some(policy)).unwrap().token;
        db.clipboard_insert(&record("second", "second")).unwrap();
        let preview = db.records_cleanup_preview(Some(policy)).unwrap();
        assert_eq!(preview.count, 1);
        assert_eq!(
            db.clipboard_cleanup(Some(policy), 0, Some(&original))
                .unwrap_err(),
            "clipboard_cleanup_changed"
        );
        db.connection.execute_batch("CREATE TRIGGER refuse_history_policy BEFORE INSERT ON preferences WHEN new.key='clipboard_history_policy' BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").unwrap();
        assert!(db
            .clipboard_cleanup(Some(policy), 0, Some(&preview.token))
            .is_err());
        assert!(db.clipboard_record("first").is_ok());
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            2
        );
        assert_eq!(db.preference("clipboard_history_policy").unwrap(), None);
    }

    #[test]
    fn clipboard_clear_applies_only_the_selected_category_mask() {
        let labels = ["ordinary", "favorite", "pinned", "both"];
        for mask in 1..=7 {
            let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
            for (category, label) in labels.iter().enumerate() {
                let mut item = record(label, label);
                item.is_favorite = category & 1 != 0;
                item.is_pinned = category & 2 != 0;
                db.clipboard_insert(&item).unwrap();
            }
            let preview = db.records_cleanup_preview(None).unwrap();
            assert_eq!(preview.categories, Some([1, 2, 2]));
            assert_eq!(preview.count, 4);
            let selected = [1, 2, 4, 6].map(|flags| mask & flags != 0);
            assert_eq!(
                db.clipboard_cleanup(None, mask, Some(&preview.token))
                    .unwrap()
                    .0,
                selected.iter().filter(|&&item| item).count()
            );
            for (label, remove) in labels.iter().zip(selected) {
                assert_eq!(db.clipboard_record(label).is_err(), remove);
            }
            assert_eq!(db.preference("clipboard_history_policy").unwrap(), None);
        }
    }

    #[test]
    fn clipboard_clear_rejects_missing_selection_or_a_changed_snapshot() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.clipboard_insert(&record("first", "first")).unwrap();
        db.clipboard_insert(&record("second", "second")).unwrap();
        db.clipboard_update("first", "favorite").unwrap();
        let preview = db.records_cleanup_preview(None).unwrap();
        let token = Some(preview.token.as_str());
        assert_eq!(
            db.clipboard_cleanup(None, 0, token).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_cleanup(None, 8, token).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_cleanup(None, 1, None).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_cleanup(Some(HistoryPolicy::default()), 1, token)
                .unwrap_err(),
            "invalid_argument"
        );
        db.clipboard_update("first", "favorite").unwrap();
        db.clipboard_update("second", "favorite").unwrap();
        assert_eq!(
            db.records_cleanup_preview(None).unwrap().categories,
            preview.categories
        );
        assert_eq!(
            db.clipboard_cleanup(None, 2, token).unwrap_err(),
            "clipboard_cleanup_changed"
        );
        assert!(db.clipboard_record("first").is_ok());
        assert!(db.clipboard_record("second").is_ok());
    }

    #[test]
    fn clipboard_clear_keeps_shared_media_and_counts_only_clipboard_data() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        assert_eq!(db.clipboard_storage_bytes().unwrap(), 0);
        let image = image_record("image");
        let attachment = representation(&image, "photo.png");
        let mut files = record("files", &serde_json::to_string(&attachment.paths).unwrap());
        files.kind = "files".into();
        files.is_favorite = true;
        db.clipboard_insert(&image).unwrap();
        db.clipboard_insert_with_file_representation(&files, Some(&attachment))
            .unwrap();
        let before = db.clipboard_storage_bytes().unwrap();
        assert!(before > 0);
        let token = db.records_cleanup_preview(None).unwrap().token;
        assert_eq!(
            db.clipboard_cleanup(None, 1, Some(&token)).unwrap(),
            (1, vec![])
        );
        assert!(db.clipboard_storage_bytes().unwrap() < before);
        assert!(db
            .clipboard_image_referenced(&attachment.image_path)
            .unwrap());
        let token = db.records_cleanup_preview(None).unwrap().token;
        assert_eq!(
            db.clipboard_cleanup(None, 2, Some(&token)).unwrap(),
            (1, vec![attachment.image_path])
        );
        assert_eq!(db.clipboard_storage_bytes().unwrap(), 0);
    }

    #[test]
    fn title_search_matches_literal_unicode_and_full_body_with_paging() {
        let mut db = HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        for index in 0..103 {
            let id = format!("title-{index}");
            db.clipboard_insert(&record(&id, &format!("{} body {index}", "x".repeat(300))))
                .unwrap();
            db.clipboard_edit(&id, "PLAN 海浪 100%_literal \"quoted\"", None)
                .unwrap();
        }
        db.clipboard_update("title-0", "favorite").unwrap();
        for needle in ["plan", "海", "海浪", "100%_literal", "\"quoted\"", "body"] {
            let first = db.clipboard_page(needle, false, None, 100).unwrap();
            assert_eq!(first.total_records, 103, "{needle}");
            assert_eq!(first.records.len(), 100);
            assert!(first.has_more);
            let last = db
                .clipboard_page(needle, false, first.cursor.as_ref(), 100)
                .unwrap();
            assert_eq!(last.records.len(), 3);
            assert_eq!(last.total_records, 103);
            assert!(!last.has_more);
            assert_eq!(
                db.clipboard_page(needle, true, None, 100)
                    .unwrap()
                    .total_records,
                1
            );
        }
        assert_eq!(
            db.clipboard_page("100_other", false, None, 100)
                .unwrap()
                .total_records,
            0
        );
        let exact_search = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Exact,
            ..ClipboardSearchOptions::default()
        };
        db.clipboard_edit("title-0", "Replacement", None).unwrap();
        assert_eq!(
            db.clipboard_page_with_search("plan", true, None, None, 100, exact_search)
                .unwrap()
                .total_records,
            0
        );
        assert_eq!(
            db.clipboard_page("replacement", true, None, 100)
                .unwrap()
                .total_records,
            1
        );
        db.clipboard_edit("title-0", "", None).unwrap();
        assert_eq!(
            db.clipboard_page("replacement", true, None, 100)
                .unwrap()
                .total_records,
            0
        );
        assert!(db
            .clipboard_detail("title-0")
            .unwrap()
            .text
            .ends_with("body 0"));
    }

    #[test]
    fn title_search_migrates_v5_additively_and_reopens_without_changing_payloads() {
        let root = std::env::temp_dir().join(format!("nami-title-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&path).unwrap();
        db.clipboard_insert(&record("preserved", &"Original 🌊 body ".repeat(100)))
            .unwrap();
        db.clipboard_update("preserved", "favorite").unwrap();
        db.clipboard_update("preserved", "pin").unwrap();
        db.clipboard_edit("preserved", "ÉCOLE 海浪 \"100%_\"", None)
            .unwrap();
        let before = serde_json::to_value(db.clipboard_detail("preserved").unwrap()).unwrap();
        db.connection.execute_batch("DROP TABLE clipboard_text_formatting; DROP TABLE clipboard_ocr_search; DROP TABLE clipboard_ocr; DROP TABLE clipboard_title_search; DROP TABLE clipboard_titles; PRAGMA user_version=5;").unwrap();
        drop(db);
        for _ in 0..2 {
            let db = HistoryDatabase::open(&path).unwrap();
            assert_eq!(
                serde_json::to_value(db.clipboard_detail("preserved").unwrap()).unwrap(),
                before
            );
            for query in ["école", "ÉCOLE", "海", "\"100%_\"", "🌊 body"] {
                assert_eq!(
                    db.clipboard_page(query, true, None, 100)
                        .unwrap()
                        .total_records,
                    1,
                    "{query}"
                );
            }
            let plan: String = db.connection.query_row("EXPLAIN QUERY PLAN SELECT rowid FROM clipboard_title_search WHERE clipboard_title_search MATCH '\"école\"'", [], |row| row.get(3)).unwrap();
            assert!(plan.contains("VIRTUAL TABLE INDEX"), "{plan}");
        }
        let mut db = HistoryDatabase::open(&path).unwrap();
        db.clipboard_update("preserved", "favorite").unwrap();
        db.clipboard_update("preserved", "pin").unwrap();
        db.clipboard_update("preserved", "delete").unwrap();
        assert_eq!(
            db.connection
                .query_row("SELECT count(*) FROM clipboard_titles", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.clipboard_page("école", false, None, 100)
                .unwrap()
                .total_records,
            0
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn title_search_index_reconciles_missing_stale_and_orphan_rows_on_open() {
        let root = std::env::temp_dir().join(format!("nami-title-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&path).unwrap();
        db.clipboard_insert(&record("missing-row", "ordinary body 1"))
            .unwrap();
        db.clipboard_insert(&record("stale-unicode", "ordinary body 2"))
            .unwrap();
        db.clipboard_insert(&record("orphan-row", "ordinary body 3"))
            .unwrap();
        db.clipboard_insert(&record("clean-row", "ordinary body 4"))
            .unwrap();

        db.clipboard_edit("clean-row", "Clean 已有标题", None)
            .unwrap();
        db.clipboard_edit("stale-unicode", "Old Title", None)
            .unwrap();
        db.clipboard_edit("orphan-row", "PhantomTitle", None)
            .unwrap();

        // Simulate external SQLite seeding or drift from a pre-VERSION database so open() runs reconciliation:
        // 1) missing-row has a Chinese title in clipboard_records but no clipboard_titles row
        // 2) stale-unicode has updated Unicode title but stale search_folded
        // 3) orphan-row had title cleared directly in clipboard_records but remains in clipboard_titles
        db.connection
            .execute(
                "UPDATE clipboard_records SET title='安德森 · 备注搜索' WHERE id='missing-row'",
                [],
            )
            .unwrap();
        db.connection
            .execute(
                "UPDATE clipboard_records SET title='ÉCOLE 海浪' WHERE id='stale-unicode'",
                [],
            )
            .unwrap();
        db.connection
            .execute(
                "UPDATE clipboard_records SET title='' WHERE id='orphan-row'",
                [],
            )
            .unwrap();
        db.connection
            .pragma_update(None, "user_version", 26)
            .unwrap();
        drop(db);

        // Before reopen, verify a second reopen is a no-op once reconciled.
        let mut db = HistoryDatabase::open(&path).unwrap();
        assert!(!sync_title_search_index(&mut db.connection).unwrap());

        for mode in [
            ClipboardSearchMode::Mixed,
            ClipboardSearchMode::Exact,
            ClipboardSearchMode::Regex,
            ClipboardSearchMode::Fuzzy,
        ] {
            let options = ClipboardSearchOptions {
                mode,
                ..ClipboardSearchOptions::default()
            };
            // 2-char short literal (instr path) and 3+ char FTS5 trigram path
            for needle in ["安德", "安德森"] {
                let page = db
                    .clipboard_page_with_search(needle, false, None, None, 20, options)
                    .unwrap();
                assert_eq!(page.total_records, 1, "mode={mode:?} needle={needle}");
                assert_eq!(page.records[0].id, "missing-row");
            }
            // Non-ASCII Unicode case folding (ÉCOLE -> école) in case-folding modes,
            // and case-sensitive / (?i) regex matching against clipboard_records.title.
            let unicode_needles: &[&str] = if mode == ClipboardSearchMode::Regex {
                &["(?i)école", "ÉCOLE", "海浪"]
            } else {
                &["école", "ÉCOLE", "海浪"]
            };
            for needle in unicode_needles {
                let page = db
                    .clipboard_page_with_search(needle, false, None, None, 20, options)
                    .unwrap();
                assert_eq!(page.total_records, 1, "mode={mode:?} needle={needle}");
                assert_eq!(page.records[0].id, "stale-unicode");
            }
            // Cleared orphan title must no longer match
            let orphan_page = db
                .clipboard_page_with_search("PhantomTitle", false, None, None, 20, options)
                .unwrap();
            assert_eq!(orphan_page.total_records, 0, "mode={mode:?} orphan");
        }
        // Fuzzy match works with non-contiguous characters
        let fuzzy = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Fuzzy,
            ..ClipboardSearchOptions::default()
        };
        let fuzzy_page = db
            .clipboard_page_with_search("安搜", false, None, None, 20, fuzzy)
            .unwrap();
        assert_eq!(fuzzy_page.total_records, 1);
        assert_eq!(fuzzy_page.records[0].id, "missing-row");

        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn broad_title_search_counts_union_once_and_preserves_filters_and_cursors() {
        let mut db = HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        for index in 0..1030 {
            let id = format!("broad-title-{index}");
            db.clipboard_insert(&record(&id, &format!("shared body {index}")))
                .unwrap();
            db.clipboard_edit(&id, "Shared title", None).unwrap();
            if index % 2 == 0 {
                db.clipboard_update(&id, "favorite").unwrap();
            }
        }
        for (needle, favorite, total) in [
            ("title", false, 1030),
            ("shared", false, 1030),
            ("shared", true, 515),
        ] {
            let mut cursor = None;
            let mut ids = std::collections::HashSet::new();
            loop {
                let page = db
                    .clipboard_page_filtered(needle, favorite, Some("text"), cursor.as_ref(), 100)
                    .unwrap();
                assert_eq!(page.total_records, total);
                for record in page.records {
                    assert!(ids.insert(record.id));
                }
                if !page.has_more {
                    break;
                }
                cursor = page.cursor;
            }
            assert_eq!(ids.len(), total);
        }
    }

    #[test]
    fn clipboard_editor_migrates_v3_and_preserves_full_content_flags_and_identity() {
        let root = std::env::temp_dir().join(format!("nami-editor-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&path).unwrap();
        let original = record("edit", &"Original text ".repeat(100));
        db.clipboard_insert(&original).unwrap();
        db.clipboard_update("edit", "favorite").unwrap();
        db.connection
            .execute_batch(
                "DROP TABLE clipboard_text_formatting; DROP TABLE clipboard_ocr_search; DROP TABLE clipboard_ocr; DROP TABLE clipboard_title_search; DROP TABLE clipboard_titles; DROP TABLE clipboard_file_representations; DROP INDEX clipboard_image_resources; DROP INDEX clipboard_nonempty_titles; ALTER TABLE clipboard_records DROP COLUMN title; PRAGMA user_version=3;",
            )
            .unwrap();
        drop(db);
        let mut db = HistoryDatabase::open(&path).unwrap();
        let detail = db.clipboard_detail("edit").unwrap();
        assert!(detail.title.is_empty());
        assert_eq!(detail.text, original.text);
        assert_eq!(detail.id, original.id);
        assert!(detail.is_favorite);
        assert_eq!(detail.is_pinned, original.is_pinned);
        assert_eq!(detail.date, original.date);
        assert_eq!(detail.source_app, original.source_app);
        assert_eq!(detail.character_count, Some(original.text.chars().count()));
        let edited = "Updated 🌊\ncomplete content ".repeat(100);
        db.clipboard_edit("edit", "My title", Some(&edited))
            .unwrap();
        assert!(db
            .clipboard_page("Original", false, None, 100)
            .unwrap()
            .records
            .is_empty());
        let page = db.clipboard_page("Updated", true, None, 100).unwrap();
        assert_eq!(page.records.len(), 1);
        assert_eq!(page.records[0].title, "My title");
        assert_eq!(page.records[0].text.chars().count(), 256);
        assert_eq!(page.total_records, 1);
        assert!(db.clipboard_record("edit").unwrap().is_favorite);
        // Re-copying edited text reuses the record and its title.
        assert_eq!(
            db.clipboard_insert(&record("recopy", &edited)).unwrap().id,
            "edit"
        );
        drop(db);
        let db = HistoryDatabase::open(&path).unwrap();
        assert_eq!(db.clipboard_detail("edit").unwrap().text, edited);
        assert_eq!(db.clipboard_detail("edit").unwrap().title, "My title");
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clipboard_editor_rejects_invalid_edits_and_rolls_back_content_and_search() {
        let mut db = HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        db.clipboard_insert(&record("edit", "Original text"))
            .unwrap();
        assert_eq!(
            db.clipboard_edit("missing", "", None).unwrap_err(),
            "not_found"
        );
        assert_eq!(
            db.clipboard_edit("edit", &"x".repeat(201), None)
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_edit("edit", "bad\0title", None).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_edit("edit", "", Some(&"x".repeat(MAX_TEXT_BYTES + 1)))
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_edit("edit", "Keep title", Some(""))
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_edit("edit", "", Some(" \n\t ")).unwrap_err(),
            "invalid_argument"
        );
        db.connection.execute_batch("CREATE TRIGGER reject_title BEFORE UPDATE OF title ON clipboard_records BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").unwrap();
        assert!(db
            .clipboard_edit("edit", "New title", Some("Replacement text"))
            .is_err());
        assert_eq!(db.clipboard_record("edit").unwrap().text, "Original text");
        assert_eq!(
            db.clipboard_page("Original", false, None, 100)
                .unwrap()
                .records
                .len(),
            1
        );
        assert!(db
            .clipboard_page("Replacement", false, None, 100)
            .unwrap()
            .records
            .is_empty());
        db.connection
            .execute_batch("DROP TRIGGER reject_title")
            .unwrap();
        let mut files = record(
            "files",
            &serde_json::to_string(&vec![file_path("test.txt")]).unwrap(),
        );
        files.kind = "files".into();
        db.clipboard_insert(&files).unwrap();
        assert_eq!(
            db.clipboard_edit("files", "", Some("new text"))
                .unwrap_err(),
            "invalid_argument"
        );
        db.clipboard_edit("files", "Files title", None).unwrap();
        assert_eq!(db.clipboard_record("files").unwrap().text, files.text);
        assert_eq!(db.clipboard_detail("files").unwrap().title, "Files title");
        db.clipboard_update("files", "delete").unwrap();
        assert!(db.clipboard_detail("files").is_err());
    }

    fn file_path(relative: &str) -> String {
        let path = std::env::temp_dir().join("nami-synthetic").join(relative);
        assert!(
            path.is_absolute(),
            "file fixtures require native absolute paths"
        );
        path.to_string_lossy().into_owned()
    }

    fn image_record(id: &str) -> ClipboardRecord {
        let mut image = record(id, "");
        image.kind = "image".into();
        image.image_path = Some(format!("origin/ab/{}.png", "ab".repeat(32)));
        image.fingerprint = fingerprint("image", b"synthetic image");
        image
    }

    fn representation(image: &ClipboardRecord, file: &str) -> ClipboardFileRepresentation {
        ClipboardFileRepresentation {
            paths: vec![file_path(file)],
            image_path: image.image_path.clone().unwrap(),
        }
    }

    fn retry_clipboard_image_deletions(db: &mut HistoryDatabase, root: &Path) -> bool {
        let (complete, failed) =
            unlink_pending_clipboard_images(root, db.pending_clipboard_image_deletions().unwrap());
        db.acknowledge_clipboard_image_deletions(&complete).unwrap();
        failed
    }

    #[test]
    fn committed_clipboard_deletions_retry_after_filesystem_failure_and_restart() {
        for bulk in [false, true] {
            let root =
                std::env::temp_dir().join(format!("nami-image-retry-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).unwrap();
            let database = root.join("history.sqlite3");
            let mut db = HistoryDatabase::open(&database).unwrap();
            db.connection
                .execute_batch(
                    "DROP TABLE clipboard_pending_image_deletions; PRAGMA user_version=9;",
                )
                .unwrap();
            let image = image_record("image");
            let id = if bulk {
                let attachment = representation(&image, "photo.png");
                let mut files = record("files", &serde_json::to_string(&attachment.paths).unwrap());
                files.kind = "files".into();
                db.clipboard_insert_with_file_representation(&files, Some(&attachment))
                    .unwrap();
                files.id
            } else {
                db.clipboard_insert(&image).unwrap();
                image.id
            };
            drop(db);

            let mut db = HistoryDatabase::open(&database).unwrap();
            let path = root.join(image.image_path.as_ref().unwrap());
            // An otherwise valid cache filename occupied by a directory makes unlink fail on all platforms.
            std::fs::create_dir_all(&path).unwrap();
            if bulk {
                let token = db.records_cleanup_preview(None).unwrap().token;
                assert_eq!(db.clipboard_cleanup(None, 1, Some(&token)).unwrap().0, 1);
            } else {
                db.clipboard_update(&id, "delete").unwrap();
            }
            assert_eq!(db.clipboard_record(&id).unwrap_err(), "not_found");
            assert!(retry_clipboard_image_deletions(&mut db, &root));
            drop(db);

            std::fs::remove_dir(&path).unwrap();
            std::fs::write(&path, b"synthetic image").unwrap();
            let db = HistoryDatabase::open(&database).unwrap();
            assert_eq!(db.clipboard_record(&id).unwrap_err(), "not_found");
            let (complete, failed) = unlink_pending_clipboard_images(
                &root,
                db.pending_clipboard_image_deletions().unwrap(),
            );
            assert_eq!(complete.len(), 1);
            assert!(!failed);
            assert!(!path.exists(), "orphan survived restart, bulk={bulk}");
            // A restart between unlink and acknowledgement must treat the missing file as success.
            drop(db);
            let mut db = HistoryDatabase::open(&database).unwrap();
            assert!(!retry_clipboard_image_deletions(&mut db, &root));
            std::fs::write(&path, b"synthetic image").unwrap();
            assert!(!retry_clipboard_image_deletions(&mut db, &root));
            assert!(path.is_file(), "successful retry did not clear the queue");
            drop(db);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn pending_clipboard_image_deletion_rechecks_new_shared_references() {
        let root = std::env::temp_dir().join(format!("nami-image-shared-{}", uuid::Uuid::new_v4()));
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let image = image_record("image");
        let path = root.join(image.image_path.as_ref().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"synthetic image").unwrap();
        db.clipboard_insert(&image).unwrap();
        db.clipboard_update(&image.id, "delete").unwrap();

        let attachment = representation(&image, "photo.png");
        let mut files = record("files", &serde_json::to_string(&attachment.paths).unwrap());
        files.kind = "files".into();
        db.clipboard_insert_with_file_representation(&files, Some(&attachment))
            .unwrap();
        assert!(!retry_clipboard_image_deletions(&mut db, &root));
        assert!(path.is_file());

        db.clipboard_update(&files.id, "delete").unwrap();
        assert!(!retry_clipboard_image_deletions(&mut db, &root));
        assert!(!path.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn clipboard_image_deletion_acknowledgement_is_atomic() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.connection
            .execute_batch(
                "INSERT INTO clipboard_pending_image_deletions VALUES ('first'), ('second');
            CREATE TEMP TRIGGER abort_ack BEFORE DELETE ON clipboard_pending_image_deletions
            WHEN old.image_path='second' BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;",
            )
            .unwrap();
        let paths = ["first".to_owned(), "second".to_owned()];
        assert!(db.acknowledge_clipboard_image_deletions(&paths).is_err());
        assert_eq!(db.pending_clipboard_image_deletions().unwrap().len(), 2);
        db.connection
            .execute_batch("DROP TRIGGER abort_ack;")
            .unwrap();
        db.acknowledge_clipboard_image_deletions(&paths).unwrap();
        assert!(db.pending_clipboard_image_deletions().unwrap().is_empty());
    }

    #[test]
    fn prepared_rich_capture_reuses_positive_and_negative_subtypes() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for (id, text, expected) in [
            ("url", " https://example.org ", Some("link")),
            ("address", "name@example.org", Some("email")),
            ("hex", "#abc", Some("color")),
            ("plain", "Open the site", None),
        ] {
            let rec = record(id, text);
            let rich = ClipboardTextFormatting {
                html: Some(format!("<b>{text}</b>").into_bytes()),
                rtf: None,
            };
            let (prepared, kept) =
                PreparedExternalBlobs::prepare_rich_capture(None, text, rich).unwrap();
            assert_eq!(prepared.captured_subtype, Some(expected));
            assert_eq!(kept.is_some(), expected.is_none());
            let meta = db
                .clipboard_insert_capture_meta_prepared(
                    &rec,
                    None,
                    kept.clone(),
                    None,
                    Some(&prepared),
                )
                .unwrap();
            assert_eq!(meta.text_subtype.as_deref(), expected);
            assert_eq!(db.clipboard_text_formatting(id).unwrap(), kept);
            assert_eq!(db.clipboard_record(id).unwrap().text, text);
        }
    }

    #[test]
    fn rich_text_smoke_reopens_deduplicates_and_clears_only_after_body_changes() {
        let root = std::env::temp_dir().join(format!("nami-rich-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("history.sqlite3");
        let legacy = record("legacy", "Same body");
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            db.clipboard_insert(&legacy).unwrap();
            db.connection
                .execute_batch("DROP TABLE clipboard_text_formatting; ALTER TABLE clipboard_ocr DROP COLUMN original_text; PRAGMA user_version=7;")
                .unwrap();
        }
        let first = ClipboardTextFormatting {
            html: Some(b"<b>Same body</b>".to_vec()),
            rtf: Some(br"{\rtf1\b Same body}".to_vec()),
        };
        let second = ClipboardTextFormatting {
            html: Some(b"<i>Same body</i>".to_vec()),
            rtf: None,
        };
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            assert_eq!(db.clipboard_text_formatting("legacy").unwrap(), None);
            let mut rich = record("first", "Same body");
            rich.fingerprint = first.fingerprint(&rich.text);
            assert_ne!(rich.fingerprint, second.fingerprint(&rich.text));
            assert_eq!(
                db.clipboard_insert_capture(&rich, None, Some(&first))
                    .unwrap()
                    .id,
                "first"
            );
            // Even when hashes collide, exact format bytes are checked.
            rich.id = "second".into();
            assert_eq!(
                db.clipboard_insert_capture(&rich, None, Some(&second))
                    .unwrap()
                    .id,
                "second"
            );
            rich.id = "duplicate".into();
            assert_eq!(
                db.clipboard_insert_capture(&rich, None, Some(&first))
                    .unwrap()
                    .id,
                "first"
            );
        }
        let mut db = HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            db.clipboard_text_formatting("first").unwrap(),
            Some(first.clone())
        );
        assert_eq!(
            db.clipboard_text_formatting("second").unwrap(),
            Some(second)
        );
        assert_eq!(
            db.clipboard_page("Same body", false, None, 20)
                .unwrap()
                .total_records,
            3
        );
        db.clipboard_edit("first", "Note", Some("Same body"))
            .unwrap();
        assert_eq!(
            db.clipboard_text_formatting("first").unwrap(),
            Some(first.clone())
        );
        db.clipboard_duplicate("first").unwrap();
        let copies = db
            .clipboard_page("Same body", false, None, 20)
            .unwrap()
            .records;
        let copy = copies
            .iter()
            .find(|row| !["legacy", "first", "second"].contains(&row.id.as_str()))
            .unwrap();
        assert_eq!(db.clipboard_text_formatting(&copy.id).unwrap(), Some(first));
        db.clipboard_edit("first", "Note", Some("Edited body"))
            .unwrap();
        assert_eq!(db.clipboard_text_formatting("first").unwrap(), None);
        assert_eq!(db.clipboard_record("first").unwrap().text, "Edited body");
        db.clipboard_update(&copy.id, "delete").unwrap();
        assert_eq!(
            db.connection
                .query_row(
                    "SELECT count(*) FROM clipboard_text_formatting",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            1
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rich_text_smoke_rejects_oversized_or_empty_attachments_without_writing() {
        let mut db = HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        for html in [
            None,
            Some(vec![]),
            Some(vec![b'x'; MAX_RICH_TEXT_BYTES + 1]),
        ] {
            let formatting = ClipboardTextFormatting { html, rtf: None };
            assert_eq!(
                db.clipboard_insert_capture(&record("rejected", "Body"), None, Some(&formatting))
                    .unwrap_err(),
                "invalid_argument"
            );
        }
        assert_eq!(
            db.clipboard_page("", false, None, 20)
                .unwrap()
                .total_records,
            0
        );
    }

    #[test]
    fn migrate_v16_relaxes_rich_text_constraint_to_16_mib_without_losing_rows() {
        let root = std::env::temp_dir().join(format!("nami-migrate-v16-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("history.sqlite3");
        let existing_formatting = ClipboardTextFormatting {
            html: Some(b"<p>Existing</p>".to_vec()),
            rtf: Some(br#"{\rtf1 Existing}"#.to_vec()),
        };
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            db.clipboard_insert_capture(
                &record("legacy-rich", "Existing"),
                None,
                Some(&existing_formatting),
            )
            .unwrap();
            // Simulate a v15 database whose clipboard_text_formatting table still has the legacy 1 MiB CHECK.
            db.connection
                .execute_batch(
                    "PRAGMA foreign_keys = OFF;
                     CREATE TABLE clipboard_text_formatting_v15 (
                        sequence INTEGER PRIMARY KEY REFERENCES clipboard_records(sequence) ON DELETE CASCADE,
                        html BLOB CHECK(html IS NULL OR (typeof(html)='blob' AND length(html) BETWEEN 1 AND 1048576)),
                        rtf BLOB CHECK(rtf IS NULL OR (typeof(rtf)='blob' AND length(rtf) BETWEEN 1 AND 1048576)),
                        CHECK(html IS NOT NULL OR rtf IS NOT NULL)
                     );
                     INSERT INTO clipboard_text_formatting_v15(sequence, html, rtf)
                        SELECT sequence, html, rtf FROM clipboard_text_formatting;
                     DROP TABLE clipboard_text_formatting;
                     ALTER TABLE clipboard_text_formatting_v15 RENAME TO clipboard_text_formatting;
                     PRAGMA user_version = 15;",
                )
                .unwrap();
        }
        let mut db = HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            db.clipboard_text_formatting("legacy-rich").unwrap(),
            Some(existing_formatting)
        );
        let large_html = format!("<p>{}</p>", "a".repeat(2 * 1024 * 1024));
        let large_formatting = ClipboardTextFormatting {
            html: Some(large_html.into_bytes()),
            rtf: None,
        };
        db.clipboard_insert_capture(
            &record("large-rich", "Large body"),
            None,
            Some(&large_formatting),
        )
        .unwrap();
        assert_eq!(
            db.clipboard_text_formatting("large-rich").unwrap(),
            Some(large_formatting)
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_ocr_text_survives_restart_and_is_not_overwritten_by_indexing() {
        let root =
            std::env::temp_dir().join(format!("nami-ocr-correction-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("history.sqlite3");
        let image = image_record("ocr-corrected");
        let corrected = "NAMI-OU-016\n已核对";
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            db.clipboard_insert(&image).unwrap();
            let derived = record("previous-extraction", "NAMl-0U-016");
            db.clipboard_insert_ocr_result(&image.id, &derived).unwrap();
            db.clipboard_edit(&image.id, "Keep note", None).unwrap();
            // Seed a legacy correction without retaining the removed mutation API.
            assert!(save_ocr(&db.connection, &image.id, None, corrected, true).unwrap());
            assert!(!db
                .clipboard_index_image(&image.id, &image.fingerprint, &derived.text)
                .unwrap());
        }
        let db = HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            db.clipboard_ocr_text(&image.id).unwrap().as_deref(),
            Some(corrected)
        );
        assert_eq!(db.clipboard_detail(&image.id).unwrap().title, "Keep note");
        assert_eq!(
            db.clipboard_record(&image.id).unwrap().image_path,
            image.image_path
        );
        assert_eq!(
            db.clipboard_page("", false, None, 10)
                .unwrap()
                .total_records,
            2
        );
        assert_eq!(
            db.clipboard_page("NAMl-0U-016", false, None, 10)
                .unwrap()
                .records[0]
                .id,
            "previous-extraction"
        );
        assert_eq!(
            db.clipboard_page("已核对", false, None, 10)
                .unwrap()
                .records[0]
                .id,
            image.id
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn automatic_ocr_preserves_legacy_search_and_reuses_exact_results() {
        let root = std::env::temp_dir().join(format!("nami-ocr-v8-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("history.sqlite3");
        let image = image_record("ocr-image");
        let blank = image_record("ocr-blank");
        let raw = "Mixed CASE E247\n海浪";
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            db.clipboard_insert_with_file_representation(
                &image,
                Some(&representation(&image, "ÉCOLE E247.png")),
            )
            .unwrap();
            let mut malformed = image_record("malformed-attachment");
            malformed.fingerprint.push_str("malformed");
            db.clipboard_insert_with_file_representation(
                &malformed,
                Some(&representation(&malformed, "invalid.png")),
            )
            .unwrap();
            db.connection.execute("UPDATE clipboard_file_representations SET paths='bad JSON' WHERE sequence=(SELECT sequence FROM clipboard_records WHERE id=?1)", [&malformed.id]).unwrap();
            db.connection.execute_batch("UPDATE clipboard_contents SET search_folded='';
                INSERT INTO clipboard_ocr(sequence,search_folded) SELECT sequence,'legacy keyword' FROM clipboard_records WHERE id='ocr-image';
                ALTER TABLE clipboard_ocr DROP COLUMN original_text;
                DROP TRIGGER clipboard_search_update; PRAGMA user_version=8;").unwrap();
        }
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            assert_eq!(db.clipboard_ocr_text(&image.id).unwrap(), None);
            for term in ["legacy keyword", "école e247.png"] {
                assert_eq!(
                    db.clipboard_page(term, false, None, 10).unwrap().records[0].id,
                    image.id
                );
            }
            assert!(!db.clipboard_index_image(&image.id, "stale", raw).unwrap());
            assert!(db
                .clipboard_index_image(&image.id, &image.fingerprint, "invalid\0text")
                .is_err());
            assert_eq!(db.clipboard_ocr_text(&image.id).unwrap(), None);
            assert!(db
                .clipboard_index_image(&image.id, &image.fingerprint, raw)
                .unwrap());
            assert!(!db
                .clipboard_index_image(&image.id, &image.fingerprint, "duplicate")
                .unwrap());
            let mut blank = blank.clone();
            blank.fingerprint.push_str("blank");
            db.clipboard_insert(&blank).unwrap();
            assert!(db
                .clipboard_index_image(&blank.id, &blank.fingerprint, "")
                .unwrap());
        }
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            assert_eq!(
                db.clipboard_ocr_text(&image.id).unwrap().as_deref(),
                Some(raw)
            );
            assert_eq!(
                db.clipboard_ocr_text(&blank.id).unwrap().as_deref(),
                Some("")
            );
            let listed = db.clipboard_page("", false, None, 10).unwrap();
            assert!(listed
                .records
                .iter()
                .any(|item| item.id == blank.id && item.image_text_empty));
            assert!(listed
                .records
                .iter()
                .any(|item| item.id == image.id && !item.image_text_empty));
            for term in ["E247", "海浪", "海", "école e247.png"] {
                let page = db.clipboard_page(term, false, None, 10).unwrap();
                assert_eq!(page.total_records, 1, "term {term}");
                assert_eq!(page.records[0].id, image.id);
            }
            db.clipboard_update(&image.id, "delete").unwrap();
            assert_eq!(db.clipboard_ocr_text(&image.id).unwrap(), None);
            assert!(!db
                .clipboard_index_image(&image.id, &image.fingerprint, raw)
                .unwrap());
            assert_eq!(
                db.clipboard_page("E247", false, None, 10)
                    .unwrap()
                    .total_records,
                0
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ocr_search_migrates_v6_and_reopens_without_rewriting_originals() {
        let root = std::env::temp_dir().join(format!("nami-ocr-v6-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("history.sqlite3");
        let image = image_record("image");
        let extracted = record("extracted", "OCR \"ÉCOLE\" 海浪");
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            db.clipboard_insert(&image).unwrap();
            db.clipboard_edit("image", "OCR title", None).unwrap();
            db.clipboard_update("image", "favorite").unwrap();
            db.clipboard_insert(&extracted).unwrap();
            db.connection.execute_batch("DROP TABLE clipboard_text_formatting; DROP TABLE clipboard_ocr_search; DROP TABLE clipboard_ocr; PRAGMA user_version=6;").unwrap();
        }
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            assert_eq!(
                db.clipboard_page("ocr", false, None, 20)
                    .unwrap()
                    .total_records,
                2
            );
            assert_eq!(
                db.clipboard_page_filtered("école", false, Some("image"), None, 20)
                    .unwrap()
                    .total_records,
                0
            );
            assert_eq!(
                db.clipboard_insert_ocr_result("image", &record("repeat", &extracted.text))
                    .unwrap()
                    .id,
                "extracted"
            );
            let first = db.clipboard_page("ocr", false, None, 1).unwrap();
            let next = db
                .clipboard_page("ocr", false, first.cursor.as_ref(), 1)
                .unwrap();
            assert_eq!(first.total_records, 2);
            assert_eq!(next.records.len(), 1);
            assert_ne!(first.records[0].id, next.records[0].id);
        }
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            for query in ["\"éCoLe\"", "海浪"] {
                let page = db
                    .clipboard_page_filtered(query, true, Some("image"), None, 20)
                    .unwrap();
                assert_eq!(page.total_records, 1);
                assert_eq!(page.records[0].id, "image");
                assert!(page.records[0].text.is_empty());
            }
            let original = db.clipboard_record("image").unwrap();
            assert_eq!(original.fingerprint, image.fingerprint);
            assert_eq!(original.image_path, image.image_path);
            assert_eq!(db.clipboard_detail("image").unwrap().title, "OCR title");
            db.clipboard_update("image", "delete").unwrap();
        }
        {
            let db = HistoryDatabase::open(&path).unwrap();
            let page = db.clipboard_page("école", false, None, 20).unwrap();
            assert_eq!(page.total_records, 1);
            assert_eq!(page.records[0].id, "extracted");
            assert_eq!(db.connection.query_row("SELECT count(*) FROM clipboard_ocr_search WHERE clipboard_ocr_search MATCH 'école'", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ocr_search_replaces_single_file_snapshot_and_cascades_on_cleanup() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let paths = serde_json::to_string(&[file_path("sample.png")]).unwrap();
        let mut file = record("file", &paths);
        file.kind = "files".into();
        db.clipboard_insert(&file).unwrap();
        let before = db.clipboard_storage_bytes().unwrap();
        for (id, text) in [("old", "Old wording"), ("new", "New wording")] {
            db.clipboard_insert_ocr_result("file", &record(id, text))
                .unwrap();
        }
        for (query, count) in [("old wording", 0), ("new wording", 1), ("sample.png", 1)] {
            assert_eq!(
                db.clipboard_page_filtered(query, false, Some("files"), None, 20)
                    .unwrap()
                    .total_records,
                count
            );
        }
        assert_eq!(db.clipboard_record("file").unwrap().text, paths);
        assert!(db.clipboard_storage_bytes().unwrap() > before);
        let token = db.records_cleanup_preview(None).unwrap().token;
        assert_eq!(db.clipboard_cleanup(None, 1, Some(&token)).unwrap().0, 3);
        assert_eq!(db.clipboard_storage_bytes().unwrap(), 0);
        assert_eq!(db.connection.query_row("SELECT count(*) FROM clipboard_ocr_search WHERE clipboard_ocr_search MATCH 'wording'", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn ocr_search_rejects_invalid_input_and_rolls_back_if_extracted_text_cannot_be_saved() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.clipboard_insert(&image_record("image")).unwrap();
        db.clipboard_insert(&record("text", "Existing text"))
            .unwrap();
        let mut files = record(
            "multiple",
            &serde_json::to_string(&[file_path("a.png"), file_path("b.png")]).unwrap(),
        );
        files.kind = "files".into();
        db.clipboard_insert(&files).unwrap();
        for id in ["missing", "text", "multiple"] {
            assert_eq!(
                db.clipboard_insert_ocr_result(id, &record("new", "Rejected wording"))
                    .unwrap_err(),
                "invalid_argument"
            );
        }
        for text in [" \n", "bad\0text", &"x".repeat(MAX_TEXT_BYTES + 1)] {
            assert_eq!(
                db.clipboard_insert_ocr_result("image", &record("new", text))
                    .unwrap_err(),
                "invalid_argument"
            );
        }
        db.clipboard_insert_ocr_result("image", &record("first", "Previous wording"))
            .unwrap();
        assert!(db
            .clipboard_insert_ocr_result("image", &record("first", "Rejected wording"))
            .is_err());
        assert_eq!(
            db.clipboard_page("rejected wording", false, None, 20)
                .unwrap()
                .total_records,
            0
        );
        assert_eq!(
            db.clipboard_page("previous wording", false, None, 20)
                .unwrap()
                .total_records,
            2
        );
        assert_eq!(
            db.clipboard_page("", false, None, 20)
                .unwrap()
                .total_records,
            4
        );
    }

    #[test]
    fn file_representations_migrate_v4_without_changing_records_and_reopen() {
        let root = std::env::temp_dir().join(format!("nami-files-v4-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&path).unwrap();
        let original = record("text", &"完整正文🌊".repeat(200));
        db.clipboard_insert(&original).unwrap();
        db.clipboard_edit("text", "Preserved title", None).unwrap();
        db.clipboard_update("text", "favorite").unwrap();
        db.clipboard_capture_set(true).unwrap();
        let mut image = image_record("image");
        image.source_app = Some(serde_json::json!({"name":"Synthetic source"}));
        db.clipboard_insert(&image).unwrap();
        let paths = vec![file_path("photo.png")];
        let mut files = record("files", &serde_json::to_string(&paths).unwrap());
        files.kind = "files".into();
        db.clipboard_insert(&files).unwrap();
        db.connection
            .execute_batch("DROP TABLE clipboard_text_formatting; DROP TABLE clipboard_ocr_search; DROP TABLE clipboard_ocr; DROP TABLE clipboard_title_search; DROP TABLE clipboard_titles; DROP TABLE clipboard_file_representations; DROP INDEX clipboard_image_resources; PRAGMA user_version=4;")
            .unwrap();
        drop(db);

        let mut db = HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            db.connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            super::super::VERSION
        );
        assert_eq!(db.clipboard_record("text").unwrap().text, original.text);
        assert!(db.clipboard_record("text").unwrap().is_favorite);
        assert_eq!(
            db.clipboard_detail("text").unwrap().title,
            "Preserved title"
        );
        assert_eq!(
            db.clipboard_record("image").unwrap().source_app,
            image.source_app
        );
        assert_eq!(
            db.clipboard_record("image").unwrap().image_path,
            image.image_path
        );
        assert_eq!(db.clipboard_record("files").unwrap().text, files.text);
        assert!(db.clipboard_capture_enabled().unwrap());
        assert_eq!(db.clipboard_file_representation("image").unwrap(), None);
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            3
        );
        let attachment = representation(&image, "photo.png");
        assert_eq!(
            db.clipboard_insert_with_file_representation(&image, Some(&attachment))
                .unwrap()
                .id,
            "image"
        );
        drop(db);
        let db = HistoryDatabase::open(&path).unwrap();
        assert_eq!(
            db.clipboard_file_representation("image").unwrap(),
            Some(attachment)
        );
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            3
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn translation_copies_deduplicate_promote_and_preserve_existing_metadata_and_source() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let full_text = "Long translation\n".repeat(400);
        let safari = serde_json::json!({"bundleId": "com.apple.Safari", "name": "Safari"});
        let mut old = record("existing", &full_text);
        old.date = "2026-11-15T00:00:00.000Z".into();
        old.is_favorite = true;
        old.source_app = Some(safari.clone());
        db.clipboard_insert(&old).unwrap();
        db.clipboard_edit("existing", "Saved note", None).unwrap();

        let mut newer = record("newer", "Another entry");
        newer.date = "2026-11-16T00:00:00.000Z".into();
        db.clipboard_insert(&newer).unwrap();

        // Copying the same full text from translation reuses & promotes the existing record,
        // without creating duplicates or overwriting its external source app or favorite/note metadata.
        db.clipboard_insert_translation_copy(full_text.clone())
            .unwrap();
        db.clipboard_insert_translation_copy(full_text.clone())
            .unwrap();
        let page = db
            .clipboard_page("Long translation", false, None, 100)
            .unwrap();
        assert_eq!(page.total_records, 1);
        assert_eq!(page.records[0].id, "existing");
        let details = db.clipboard_record("existing").unwrap();
        assert_eq!(details.text, full_text);
        assert_eq!(details.source_app, Some(safari));
        assert!(details.is_favorite);
        assert_eq!(
            db.clipboard_page("", false, None, 10).unwrap().records[0].id,
            "existing"
        );

        // Copying brand-new text inserts once with Nami source; repeating it deduplicates cleanly.
        db.clipboard_insert_translation_copy("Fresh translation".into())
            .unwrap();
        db.clipboard_insert_translation_copy("Fresh translation".into())
            .unwrap();
        let fresh = db
            .clipboard_page("Fresh translation", false, None, 10)
            .unwrap();
        assert_eq!(fresh.total_records, 1);
        assert_eq!(
            db.clipboard_record(&fresh.records[0].id)
                .unwrap()
                .source_app
                .unwrap()["name"],
            "Nami"
        );
    }

    #[test]
    fn text_copies_deduplicate_strictly_by_content_and_format_and_reject_invalid_payloads() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        assert_eq!(
            db.clipboard_insert_text_copy(String::new()).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_insert_text_copy("bad\0text".into())
                .unwrap_err(),
            "invalid_argument"
        );
        let chrome = serde_json::json!({"bundleId": "com.google.Chrome", "name": "Chrome"});
        let mut original = record("existing", "/Users/apple/demo.txt");
        original.source_app = Some(chrome.clone());
        db.clipboard_insert(&original).unwrap();

        // Plain copy matching existing plain record reuses its ID and keeps Chrome source app.
        let first_copy = db
            .clipboard_insert_text_copy("/Users/apple/demo.txt".into())
            .unwrap();
        assert_eq!(first_copy.id, original.id);
        assert_eq!(first_copy.source_app, Some(chrome));

        // Distinct text inserts a new record with fallback Nami source; repeating it reuses it.
        let second_copy = db.clipboard_insert_text_copy("#38BDF8".into()).unwrap();
        assert_ne!(second_copy.id, original.id);
        assert_eq!(second_copy.source_app.unwrap()["name"], "Nami");
        assert_eq!(
            db.clipboard_insert_text_copy("#38BDF8".into()).unwrap().id,
            second_copy.id
        );

        // Rich-text record stays distinct from plain-text copy with identical plain text (strict format match).
        let formatting = ClipboardTextFormatting {
            html: Some(b"<b>Rich body</b>".to_vec()),
            rtf: None,
        };
        let mut rich = record("rich-item", "Rich body");
        rich.fingerprint = formatting.fingerprint(&rich.text);
        db.clipboard_insert_capture(&rich, None, Some(&formatting))
            .unwrap();
        let plain_same_text = db.clipboard_insert_text_copy("Rich body".into()).unwrap();
        assert_ne!(plain_same_text.id, rich.id);
        // Repeating the plain copy deduplicates against the plain record without touching the rich record.
        assert_eq!(
            db.clipboard_insert_text_copy("Rich body".into())
                .unwrap()
                .id,
            plain_same_text.id
        );

        let inherited = serde_json::json!({
            "bundleId": "com.tencent.xinWeChat",
            "name": "WeChat",
            "iconDataUrl": "data:image/png;base64,iVBORw0KGgo="
        });
        let ocr_copy = db
            .clipboard_insert_text_copy_with_source(
                "Extracted OCR text".into(),
                Some(inherited.clone()),
            )
            .unwrap();
        assert_eq!(ocr_copy.source_app, Some(inherited.clone()));
        assert_eq!(
            db.clipboard_record(&ocr_copy.id).unwrap().source_app,
            Some(inherited)
        );
        let page = db.clipboard_page("", false, None, 100).unwrap();
        assert_eq!(page.total_records, 5);
        assert!(db.clipboard_record("existing").is_ok());
    }

    #[test]
    fn duplicate_capture_with_missing_source_preserves_existing_source_app() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut initial = record("dedup-src", "Duplicate source preservation");
        let safari = serde_json::json!({"bundleId": "com.apple.Safari", "name": "Safari"});
        initial.source_app = Some(safari.clone());
        db.clipboard_insert(&initial).unwrap();

        let mut recopy_unknown = record("dedup-src-2", "Duplicate source preservation");
        recopy_unknown.date = "2026-11-16T12:00:00.000Z".into();
        recopy_unknown.source_app = None;
        db.clipboard_insert_capture(&recopy_unknown, None, None)
            .unwrap();
        assert_eq!(
            db.clipboard_record("dedup-src").unwrap().source_app,
            Some(safari),
            "re-copying without a detected source app must not erase the known source app"
        );

        let chrome = serde_json::json!({"bundleId": "com.google.Chrome", "name": "Google Chrome"});
        let mut recopy_chrome = record("dedup-src-3", "Duplicate source preservation");
        recopy_chrome.date = "2026-11-16T12:05:00.000Z".into();
        recopy_chrome.source_app = Some(chrome.clone());
        db.clipboard_insert_capture(&recopy_chrome, None, None)
            .unwrap();
        assert_eq!(
            db.clipboard_record("dedup-src").unwrap().source_app,
            Some(chrome),
            "re-copying from a newly detected source app updates the record source"
        );
    }

    #[test]
    fn clipboard_duplicate_preserves_original_and_restores_full_payload_by_new_id() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for (original, attachment) in [
            (
                record("text", &"Synthetic clipboard text ".repeat(30)),
                None,
            ),
            (
                image_record("image"),
                Some(representation(&image_record("image"), "original.png")),
            ),
        ] {
            db.clipboard_insert_with_file_representation(&original, attachment.as_ref())
                .unwrap();
            db.clipboard_edit(&original.id, "Original note", None)
                .unwrap();
            db.clipboard_update(&original.id, "favorite").unwrap();
            db.clipboard_update(&original.id, "pin").unwrap();
            let before = serde_json::to_value(db.clipboard_detail(&original.id).unwrap()).unwrap();
            db.clipboard_duplicate(&original.id).unwrap();
            db.clipboard_duplicate(&original.id).unwrap();
            let page = db
                .clipboard_page_filtered("", false, Some(&original.kind), None, 100)
                .unwrap();
            assert_eq!(page.total_records, 3);
            assert_eq!(page.records[0].id, original.id);
            assert_ne!(page.records[1].id, page.records[2].id);
            for row in &page.records[1..] {
                let copy = db.clipboard_detail(&row.id).unwrap();
                assert_eq!(copy.text, original.text);
                assert_eq!(copy.image_path, original.image_path);
                assert!(copy.title.is_empty() && !copy.is_favorite && !copy.is_pinned);
                assert_eq!(
                    db.clipboard_file_representation(&row.id).unwrap(),
                    attachment
                );
            }
            assert_eq!(
                serde_json::to_value(db.clipboard_detail(&original.id).unwrap()).unwrap(),
                before
            );
        }
        assert_eq!(
            db.clipboard_page("clipboard text", false, None, 100)
                .unwrap()
                .total_records,
            3
        );
    }

    #[test]
    fn clipboard_duplicate_plain_text_strips_rich_formatting_while_keeping_original() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let formatting = ClipboardTextFormatting {
            html: Some(b"<p><strong>Rich</strong> hello</p>".to_vec()),
            rtf: Some(br#"{\rtf1\ansi \b Rich\b0  hello}"#.to_vec()),
        };
        let mut rich = record("rich-src", "Rich hello");
        rich.fingerprint = formatting.fingerprint(&rich.text);
        db.clipboard_insert_capture(&rich, None, Some(&formatting))
            .unwrap();
        db.clipboard_edit("rich-src", "Styled note", None).unwrap();
        db.clipboard_update("rich-src", "favorite").unwrap();

        // Standard duplicate keeps rich formatting.
        db.clipboard_duplicate("rich-src").unwrap();
        // Plain-text duplicate drops HTML/RTF formatting and uses plain-text fingerprint.
        db.clipboard_duplicate_plain_text("rich-src").unwrap();

        let page = db.clipboard_page("", false, None, 100).unwrap();
        assert_eq!(page.total_records, 3);
        let plain_copy_id = &page.records[0].id;
        let rich_copy_id = &page.records[1].id;
        assert_eq!(page.records[2].id, "rich-src");

        let plain_record = db.clipboard_record(plain_copy_id).unwrap();
        let plain_detail = db.clipboard_detail(plain_copy_id).unwrap();
        assert_eq!(plain_record.text, "Rich hello");
        assert_eq!(
            plain_record.fingerprint,
            crate::clipboard::fingerprint("text", b"Rich hello")
        );
        assert_eq!(db.clipboard_text_formatting(plain_copy_id).unwrap(), None);
        assert!(
            plain_detail.title.is_empty() && !plain_detail.is_favorite && !plain_detail.is_pinned
        );

        let rich_copy_detail = db.clipboard_detail(rich_copy_id).unwrap();
        assert_eq!(rich_copy_detail.text, "Rich hello");
        assert_eq!(
            db.clipboard_text_formatting(rich_copy_id).unwrap(),
            Some(formatting.clone())
        );

        // Original rich record remains intact.
        let original_detail = db.clipboard_detail("rich-src").unwrap();
        assert_eq!(original_detail.title, "Styled note");
        assert!(original_detail.is_favorite);
        assert_eq!(
            db.clipboard_text_formatting("rich-src").unwrap(),
            Some(formatting)
        );

        // Non-text records cannot be duplicated as plain text.
        let img = image_record("img-src");
        db.clipboard_insert(&img).unwrap();
        assert_eq!(
            db.clipboard_duplicate_plain_text("img-src").unwrap_err(),
            "invalid_argument"
        );
    }

    #[test]
    fn clipboard_summary_reports_has_file_paths_for_local_images_only() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let local_image = image_record("local-image");
        let original = representation(&local_image, "original.png");
        let raw_image = ClipboardRecord {
            id: "raw-image".into(),
            image_path: Some("clipboard-images/raw.png".into()),
            fingerprint: crate::clipboard::fingerprint("image", b"raw-image"),
            ..local_image.clone()
        };
        db.clipboard_insert(&raw_image).unwrap();
        db.clipboard_insert_with_file_representation(&local_image, Some(&original))
            .unwrap();
        let page = db
            .clipboard_page_filtered("", false, Some("image"), None, 10)
            .unwrap();
        assert!(
            page.records
                .iter()
                .find(|row| row.id == local_image.id)
                .unwrap()
                .has_file_paths
        );
        assert!(
            !page
                .records
                .iter()
                .find(|row| row.id == raw_image.id)
                .unwrap()
                .has_file_paths
        );
    }

    #[test]
    fn clipboard_summary_reports_has_rich_text_and_groups_with_text_kind() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let plain = record("plain-text", "Plain text");
        let formatting = ClipboardTextFormatting {
            html: Some(b"<p><strong>Rich</strong></p>".to_vec()),
            rtf: Some(br#"{\rtf1\ansi \b Rich}"#.to_vec()),
        };
        let mut rich = record("rich-text", "Rich");
        rich.fingerprint = formatting.fingerprint(&rich.text);
        let img = image_record("img");
        db.clipboard_insert(&plain).unwrap();
        db.clipboard_insert_capture(&rich, None, Some(&formatting))
            .unwrap();
        db.clipboard_insert(&img).unwrap();

        let text_page = db
            .clipboard_page_filtered("", false, Some("text"), None, 10)
            .unwrap();
        assert_eq!(text_page.total_records, 2);
        assert!(
            text_page
                .records
                .iter()
                .find(|row| row.id == "rich-text")
                .unwrap()
                .has_rich_text
        );
        assert!(
            !text_page
                .records
                .iter()
                .find(|row| row.id == "plain-text")
                .unwrap()
                .has_rich_text
        );

        let all_page = db.clipboard_page("", false, None, 10).unwrap();
        assert!(
            !all_page
                .records
                .iter()
                .find(|row| row.id == "img")
                .unwrap()
                .has_rich_text
        );

        // Plain-text copy of a rich record appears as plain text in summaries while original stays rich.
        db.clipboard_duplicate_plain_text("rich-text").unwrap();
        let updated = db
            .clipboard_page_filtered("", false, Some("text"), None, 10)
            .unwrap();
        assert_eq!(updated.total_records, 3);
        assert!(!updated.records[0].has_rich_text);
        assert!(
            updated
                .records
                .iter()
                .find(|row| row.id == "rich-text")
                .unwrap()
                .has_rich_text
        );
    }

    #[test]
    fn file_representations_replace_deduplicated_id_and_roll_back_atomically() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let image = image_record("image");
        let original = representation(&image, "original.png");
        db.clipboard_insert_with_file_representation(&image, Some(&original))
            .unwrap();
        let mut duplicate = image.clone();
        duplicate.id = "incoming-id".into();
        duplicate.date = "2026-11-16T12:00:00.000Z".into();
        duplicate.source_app = Some(serde_json::json!({"name":"Replacement source"}));
        let replacement = representation(&image, "replacement.png");
        db.connection.execute_batch("CREATE TRIGGER reject_attachment_update BEFORE UPDATE ON clipboard_file_representations BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").unwrap();
        assert!(db
            .clipboard_insert_with_file_representation(&duplicate, Some(&replacement))
            .is_err());
        assert_eq!(db.clipboard_record("image").unwrap().date, image.date);
        assert_eq!(db.clipboard_record("image").unwrap().source_app, None);
        assert_eq!(
            db.clipboard_file_representation("image").unwrap(),
            Some(original)
        );
        assert_eq!(
            db.connection
                .query_row("SELECT count(*) FROM source_apps", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        db.connection.execute_batch("DROP TRIGGER reject_attachment_update; CREATE TRIGGER reject_attachment_insert BEFORE INSERT ON clipboard_file_representations BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").unwrap();
        let mut fresh = duplicate.clone();
        fresh.fingerprint = "new-image".into();
        assert!(db
            .clipboard_insert_with_file_representation(&fresh, Some(&replacement))
            .is_err());
        assert_eq!(db.clipboard_record("incoming-id").unwrap_err(), "not_found");
        assert_eq!(
            db.connection
                .query_row("SELECT count(*) FROM source_apps", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            1
        );
        db.connection
            .execute_batch("DROP TRIGGER reject_attachment_insert")
            .unwrap();
        assert_eq!(
            db.clipboard_insert_with_file_representation(&duplicate, Some(&replacement))
                .unwrap()
                .id,
            "image"
        );
        assert_eq!(
            db.clipboard_file_representation("image").unwrap(),
            Some(replacement)
        );
        assert_eq!(
            db.clipboard_file_representation("incoming-id").unwrap(),
            None
        );
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            1
        );
        assert_eq!(
            db.clipboard_page("replacement.png", false, None, 10)
                .unwrap()
                .records[0]
                .id,
            "image"
        );
        assert_eq!(
            db.clipboard_page("original.png", false, None, 10)
                .unwrap()
                .total_records,
            0
        );
        assert_eq!(db.clipboard_insert(&duplicate).unwrap().id, "image");
        assert_eq!(db.clipboard_file_representation("image").unwrap(), None);
        assert_eq!(
            db.clipboard_page("replacement.png", false, None, 10)
                .unwrap()
                .total_records,
            0
        );
    }

    #[test]
    fn file_representations_validate_paths_size_kind_and_stored_corruption() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let image = image_record("image");
        let valid = representation(&image, "photo.png");
        for paths in [
            Vec::new(),
            vec![file_path("first.png"), file_path("second.png")],
            vec![file_path("photo.png"); MAX_FILE_COUNT + 1],
            vec!["relative.png".into()],
            vec![file_path("bad\0.png")],
            vec![format!("/{}", "x".repeat(MAX_TEXT_BYTES))],
        ] {
            let invalid = ClipboardFileRepresentation {
                paths,
                ..valid.clone()
            };
            assert_eq!(
                db.clipboard_insert_with_file_representation(&image, Some(&invalid))
                    .unwrap_err(),
                "invalid_argument"
            );
        }
        for image_path in [
            "origin/ab/abcdef.png",
            "../outside.png",
            "origin/ab/wrong.jpg",
        ] {
            let invalid = ClipboardFileRepresentation {
                image_path: image_path.into(),
                ..valid.clone()
            };
            assert_eq!(
                db.clipboard_insert_with_file_representation(&image, Some(&invalid))
                    .unwrap_err(),
                "invalid_argument"
            );
        }
        let mismatched = ClipboardFileRepresentation {
            image_path: format!("origin/cd/{}.png", "cd".repeat(32)),
            ..valid.clone()
        };
        assert_eq!(
            db.clipboard_insert_with_file_representation(&image, Some(&mismatched))
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_insert_with_file_representation(&record("text", "text"), Some(&valid))
                .unwrap_err(),
            "invalid_argument"
        );
        let mut files = record(
            "files",
            &serde_json::to_string(&vec![file_path("other.png")]).unwrap(),
        );
        files.kind = "files".into();
        assert_eq!(
            db.clipboard_insert_with_file_representation(&files, Some(&valid))
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            0
        );
        db.clipboard_insert_with_file_representation(&image, Some(&valid))
            .unwrap();
        for corrupt in [
            "not JSON".to_owned(),
            "[]".to_owned(),
            "[\"relative.png\"]".to_owned(),
            "x".repeat(MAX_TEXT_BYTES + 1),
        ] {
            db.connection
                .execute(
                    "UPDATE clipboard_file_representations SET paths=?1",
                    [&corrupt],
                )
                .unwrap();
            assert_eq!(
                db.clipboard_file_representation("image").unwrap_err(),
                "storage_corrupt"
            );
        }
        db.connection
            .execute(
                "UPDATE clipboard_file_representations SET paths=?1,image_path='../invalid.png'",
                [serde_json::to_string(&valid.paths).unwrap()],
            )
            .unwrap();
        assert_eq!(
            db.clipboard_file_representation("image").unwrap_err(),
            "storage_corrupt"
        );
        db.connection
            .execute_batch("DROP TABLE clipboard_file_representations")
            .unwrap();
        let page = db
            .clipboard_page_filtered("", false, Some("image"), None, 100)
            .unwrap();
        assert_eq!(page.records.len(), 1);
        assert_eq!(page.records[0].kind, "image");
        assert!(db
            .clipboard_page_filtered("", false, Some("files"), None, 100)
            .unwrap()
            .records
            .is_empty());
        let started = std::time::Instant::now();
        for _ in 0..100 {
            assert_eq!(
                db.clipboard_page_filtered("", false, Some("image"), None, 100)
                    .unwrap()
                    .records
                    .len(),
                1
            );
        }
        println!(
            "isolated image first-page query, attachment table absent: 100 queries in {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn deleting_file_representations_cascades_and_preserves_shared_image_references() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let image = image_record("image");
        let attachment = representation(&image, "photo.png");
        let mut files = record("files", &serde_json::to_string(&attachment.paths).unwrap());
        files.kind = "files".into();
        db.clipboard_insert(&image).unwrap();
        db.clipboard_insert_with_file_representation(&files, Some(&attachment))
            .unwrap();
        let mut statement = db.connection.prepare("EXPLAIN QUERY PLAN SELECT EXISTS(SELECT 1 FROM clipboard_records WHERE image_path=?1 UNION ALL SELECT 1 FROM clipboard_file_representations WHERE image_path=?1)").unwrap();
        let plan = statement
            .query_map([&attachment.image_path], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join("\n");
        drop(statement);
        assert!(
            plan.contains("clipboard_image_resources")
                && plan.contains("clipboard_file_image_resources"),
            "resource cleanup must use both indexes: {plan}"
        );
        assert!(db
            .clipboard_image_referenced(&attachment.image_path)
            .unwrap());
        db.clipboard_update("image", "delete").unwrap();
        assert!(db
            .clipboard_image_referenced(&attachment.image_path)
            .unwrap());
        assert_eq!(
            db.clipboard_file_representation("files").unwrap(),
            Some(attachment.clone())
        );
        db.clipboard_update("files", "delete").unwrap();
        assert!(!db
            .clipboard_image_referenced(&attachment.image_path)
            .unwrap());
        assert_eq!(db.clipboard_file_representation("files").unwrap(), None);
        assert_eq!(
            db.connection
                .query_row(
                    "SELECT count(*) FROM clipboard_file_representations",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert!(!db
            .clipboard_image_referenced("origin/ab/absent.png")
            .unwrap());
    }

    #[test]
    fn version_two_migration_preserves_all_content_and_rolls_back_on_bad_data() {
        for corrupt in [false, true] {
            let directory =
                std::env::temp_dir().join(format!("nami-clipboard-v2-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&directory).unwrap();
            let path = directory.join("test.sqlite3");
            let mut db = HistoryDatabase::open(&path).unwrap();
            db.connection.execute_batch("DROP TABLE IF EXISTS clipboard_record_bookmarks; DROP TABLE clipboard_text_formatting; DROP TABLE clipboard_ocr_search; DROP TABLE clipboard_ocr; DROP TABLE clipboard_title_search; DROP TABLE clipboard_titles; DROP TABLE clipboard_file_representations; DROP TRIGGER clipboard_insert; DROP TRIGGER clipboard_delete; DROP TABLE clipboard_search; DROP TABLE clipboard_contents; DROP TABLE clipboard_records; DROP TABLE preferences;").unwrap();
            migrate(&mut db.connection).unwrap();
            let source =
                serde_json::json!({"name":"Synthetic","iconDataUrl":"data:image/png;base64,test"})
                    .to_string();
            for (index, kind) in ["text", "image", "files"].into_iter().enumerate() {
                let text = match kind {
                    "files" => "[\"/synthetic/a.txt\"]",
                    "image" => "",
                    _ => "完整正文\0🌊\nlast",
                };
                let date = if corrupt && index == 2 {
                    "invalid"
                } else {
                    "2026-11-15T08:00:00+08:00"
                };
                db.connection.execute("INSERT INTO clipboard_records(id,kind,text,summary,search_folded,date,is_favorite,is_pinned,source_app,image_path,fingerprint) VALUES(?1,?2,?3,?3,?3,?4,1,1,?5,?6,?7)",params![kind,kind,text,date,source,if kind=="image"{Some("origin/ab/abcdef.png")}else{None},kind]).unwrap();
            }
            db.connection
                .execute(
                    "UPDATE preferences SET value='true' WHERE key='clipboard_capture'",
                    [],
                )
                .unwrap();
            drop(db);
            if corrupt {
                assert!(
                    matches!(HistoryDatabase::open(&path), Err(error) if error=="storage_corrupt")
                );
                let check = rusqlite::Connection::open(&path).unwrap();
                assert_eq!(
                    check
                        .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                        .unwrap(),
                    2
                );
                assert_eq!(
                    check
                        .query_row(
                            "SELECT count(*) FROM clipboard_records WHERE source_app IS NOT NULL",
                            [],
                            |r| r.get::<_, i64>(0)
                        )
                        .unwrap(),
                    3
                );
                assert_eq!(
                    check
                        .query_row(
                            "SELECT count(*) FROM sqlite_master WHERE name='clipboard_contents'",
                            [],
                            |r| r.get::<_, i64>(0)
                        )
                        .unwrap(),
                    0
                );
            } else {
                let mut db = HistoryDatabase::open(&path).unwrap();
                assert!(db.clipboard_capture_enabled().unwrap());
                let page = db.clipboard_page("", true, None, 100).unwrap();
                assert_eq!(page.total_records, 3);
                assert_eq!(page.sources.len(), 1);
                assert_eq!(
                    page.records
                        .iter()
                        .map(|r| r.id.as_str())
                        .collect::<Vec<_>>(),
                    vec!["files", "image", "text"]
                );
                let restored = db.clipboard_record("text").unwrap();
                assert_eq!(restored.text, "完整正文\0🌊\nlast");
                assert!(restored.is_favorite && restored.is_pinned);
                assert_eq!(restored.source_app.unwrap()["name"], "Synthetic");
                assert_eq!(
                    db.clipboard_record("image").unwrap().image_path.as_deref(),
                    Some("origin/ab/abcdef.png")
                );
                assert_eq!(
                    db.clipboard_record("files").unwrap().text,
                    "[\"/synthetic/a.txt\"]"
                );
                db.clipboard_update("text", "favorite").unwrap();
                db.clipboard_update("text", "pin").unwrap();
                db.clipboard_update("text", "delete").unwrap();
                assert_eq!(
                    db.clipboard_page("", false, None, 100)
                        .unwrap()
                        .total_records,
                    2
                );
                assert!(db
                    .clipboard_page("last", false, None, 100)
                    .unwrap()
                    .records
                    .is_empty());
                assert_eq!(
                    db.connection
                        .query_row("SELECT count(*) FROM clipboard_contents", [], |r| r
                            .get::<_, i64>(0))
                        .unwrap(),
                    2
                );
            }
            std::fs::remove_dir_all(directory).unwrap();
        }
    }

    #[test]
    fn summary_pages_deduplicate_sources_and_count_only_successful_inserts() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let source = serde_json::json!({"name":"Synthetic","iconDataUrl":"data:image/png;base64,".to_owned()+&"A".repeat(4096)});
        for index in 0..100 {
            let mut item = record(&format!("record-{index}"), &format!("synthetic {index}"));
            item.source_app = Some(source.clone());
            db.clipboard_insert(&item).unwrap();
        }
        let page = db.clipboard_page("", false, None, 100).unwrap();
        assert_eq!(page.sources.len(), 1);
        assert_eq!(
            db.connection
                .query_row("SELECT count(*) FROM source_apps", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        let json = serde_json::to_string(&page).unwrap();
        assert_eq!(json.matches("iconDataUrl").count(), 1);
        assert!(!json.contains("fingerprint") && !json.contains("imagePath"));
        assert!(json.len() < 35_000, "summary payload {}", json.len());
        let mut duplicate = record("duplicate", "synthetic 0");
        duplicate.source_app = Some(source);
        assert_eq!(db.clipboard_insert(&duplicate).unwrap().id, "record-0");
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            100
        );
        let conflicting = record("record-0", "different text");
        assert!(db.clipboard_insert(&conflicting).is_err());
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            100
        );
        db.clipboard_update("record-0", "delete").unwrap();
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            99
        );
    }

    #[test]
    fn copying_pinned_records_updates_date_without_reordering_pinned_group() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut future = record("future", "future");
        future.date = "2099-01-01T00:00:00Z".into();
        future.is_pinned = true;
        let mut older = record("older", "older");
        older.date = "2020-01-01T00:00:00Z".into();
        older.is_pinned = true;
        db.clipboard_insert(&future).unwrap();
        db.clipboard_insert(&older).unwrap();
        db.clipboard_promote("older").unwrap();
        assert_eq!(
            db.clipboard_page("", false, None, 10)
                .unwrap()
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["future", "older"]
        );
        assert!(db.clipboard_record("older").unwrap().date.as_str() > "2020-01-01T00:00:00Z");
        db.clipboard_insert(&future).unwrap();
        assert_eq!(
            db.clipboard_page("", false, None, 10)
                .unwrap()
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["future", "older"]
        );
        assert_eq!(db.clipboard_record("future").unwrap().date, future.date);
    }

    #[test]
    fn latest_pin_precedes_older_pins_without_changing_copy_date() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut newer = record("newer", "newer");
        newer.date = "2026-11-15T12:00:00Z".into();
        let older = record("older", "older");
        db.clipboard_insert(&newer).unwrap();
        db.clipboard_insert(&older).unwrap();
        db.clipboard_update("newer", "pin").unwrap();
        db.clipboard_update("older", "pin").unwrap();
        let first = db.clipboard_page("", false, None, 1).unwrap();
        assert_eq!(first.records[0].id, "older");
        assert_eq!(first.records[0].date, older.date);
        let second = db
            .clipboard_page("", false, first.cursor.as_ref(), 1)
            .unwrap();
        assert_eq!(second.records[0].id, "newer");
        assert!(!second.has_more);
        db.clipboard_update("older", "pin").unwrap();
        db.clipboard_update("newer", "pin").unwrap();
        assert_eq!(
            db.clipboard_page("", false, None, 10)
                .unwrap()
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["newer", "older"]
        );
    }

    #[test]
    fn integer_cursor_orders_timezones_and_pinned_pages_without_duplicates() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for (id, date) in [
            ("later", "2026-11-15T01:00:00Z"),
            ("earlier", "2026-11-15T08:00:00+08:00"),
        ] {
            let mut item = record(id, id);
            item.date = date.into();
            db.clipboard_insert(&item).unwrap();
        }
        let first = db.clipboard_page("", false, None, 1).unwrap();
        assert_eq!(first.records[0].id, "later");
        let next = db
            .clipboard_page("", false, first.cursor.as_ref(), 1)
            .unwrap();
        assert_eq!(next.records[0].id, "earlier");
        assert!(!next.has_more);
    }

    #[test]
    fn copying_preserves_pinned_order_while_promoting_unpinned_records() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for (id, date, pinned) in [
            ("pin-new", "2026-11-15T03:00:00.000Z", true),
            ("pin-old", "2026-11-15T01:00:00.000Z", true),
            ("plain-new", "2026-11-15T04:00:00.000Z", false),
            ("plain-old", "2026-11-15T02:00:00.000Z", false),
        ] {
            let mut item = record(id, id);
            item.date = date.into();
            item.is_pinned = pinned;
            item.is_favorite = pinned;
            db.clipboard_insert(&item).unwrap();
        }
        let before: i64 = db
            .connection
            .query_row(
                "SELECT created_at FROM clipboard_records WHERE id='pin-old'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        db.clipboard_promote("pin-old").unwrap();
        let promoted = db.clipboard_record("pin-old").unwrap();
        assert!(promoted.is_pinned && promoted.is_favorite);
        assert_eq!(promoted.text, "pin-old");
        assert!(promoted.date.as_str() > "2026-11-15T03:00:00.000Z");
        let created: i64 = db
            .connection
            .query_row(
                "SELECT created_at FROM clipboard_records WHERE id='pin-old'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(created, before);
        assert_eq!(
            db.clipboard_page("", false, None, 10)
                .unwrap()
                .records
                .iter()
                .map(|record| record.id.as_str())
                .collect::<Vec<_>>(),
            ["pin-new", "pin-old", "plain-new", "plain-old"]
        );
        db.clipboard_promote("plain-old").unwrap();
        assert!(!db.clipboard_record("plain-old").unwrap().is_pinned);
        assert_eq!(
            db.clipboard_page("", false, None, 10)
                .unwrap()
                .records
                .iter()
                .map(|record| record.id.as_str())
                .collect::<Vec<_>>(),
            ["pin-new", "pin-old", "plain-old", "plain-new"]
        );
        assert_eq!(db.clipboard_promote("missing").unwrap_err(), "not_found");
    }

    #[test]
    fn recopying_an_image_sorts_it_ahead_of_images_copied_earlier() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut older = image_record("older");
        older.date = "2026-11-17T01:00:00.000Z".into();
        older.fingerprint = fingerprint("image", b"older-image");
        older.image_path = Some(format!("origin/aa/{}.png", "aa".repeat(32)));
        let mut newer = image_record("newer");
        newer.date = "2026-11-17T02:00:00.000Z".into();
        newer.fingerprint = fingerprint("image", b"newer-image");
        newer.image_path = Some(format!("origin/bb/{}.png", "bb".repeat(32)));
        db.clipboard_insert(&older).unwrap();
        db.clipboard_insert(&newer).unwrap();
        let mut again = older.clone();
        again.id = "older-again".into();
        again.date = "2026-11-17T03:00:00.000Z".into();
        assert_eq!(db.clipboard_insert(&again).unwrap().id, "older");
        let mut fresh = image_record("fresh");
        fresh.date = "2026-11-17T04:00:00.000Z".into();
        fresh.fingerprint = fingerprint("image", b"fresh-image");
        fresh.image_path = Some(format!("origin/cc/{}.png", "cc".repeat(32)));
        assert_eq!(db.clipboard_insert(&fresh).unwrap().id, "fresh");
        assert_eq!(
            db.clipboard_page("", false, None, 10)
                .unwrap()
                .records
                .iter()
                .map(|record| record.id.as_str())
                .collect::<Vec<_>>(),
            ["fresh", "older", "newer"]
        );
    }

    #[test]
    fn broad_search_preserves_literal_matching_and_favorite_cursor_order() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for index in 0..1100 {
            let mut item = record(
                &format!("broad-{index}"),
                &format!("common literal %_ {index}"),
            );
            item.is_favorite = index % 3 == 0;
            item.is_pinned = index % 17 == 0;
            db.clipboard_insert(&item).unwrap();
        }
        let mut cursor = None;
        let mut ids = std::collections::HashSet::new();
        loop {
            let page = db
                .clipboard_page("common", true, cursor.as_ref(), 100)
                .unwrap();
            for item in &page.records {
                assert!(item.is_favorite);
                assert!(ids.insert(item.id.clone()));
            }
            cursor = page.cursor;
            if !page.has_more {
                break;
            }
        }
        assert_eq!(ids.len(), 367);
        let exact_search = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Exact,
            ..ClipboardSearchOptions::default()
        };
        assert!(db
            .clipboard_page_with_search("common%", false, None, None, 100, exact_search)
            .unwrap()
            .records
            .is_empty());
        assert_eq!(
            db.clipboard_page("%_", false, None, 100)
                .unwrap()
                .records
                .len(),
            100
        );
    }

    #[test]
    #[ignore = "explicit isolated 10k/100k clipboard performance measurement"]
    fn benchmark_large_clipboard() {
        use crate::database::PAGE_SIZE;
        use ClipboardSearchMode::{Exact, Mixed};

        const P95_LIMIT_MS: f64 = 100.0;
        const PAGE_BYTES_LIMIT: usize = 70_000;
        fn summary(mut times: Vec<f64>) -> serde_json::Value {
            times.sort_by(f64::total_cmp);
            serde_json::json!({"p50Ms":times[times.len()/2],"p95Ms":times[times.len()*95/100],"samples":times.len()})
        }
        fn logical_bytes(path: &Path) -> serde_json::Value {
            let sidecar = |ext| match std::fs::metadata(path.with_extension(ext)) {
                Ok(metadata) => metadata.len(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
                Err(error) => panic!("stat {ext}: {error}"),
            };
            serde_json::json!({
                "db": std::fs::metadata(path).unwrap().len(),
                "wal": sidecar("sqlite3-wal"),
                "shm": sidecar("sqlite3-shm"),
            })
        }
        let mut reports = Vec::new();
        let mut failures = Vec::new();
        for size in [10_000usize, 100_000] {
            let directory = std::env::temp_dir()
                .join(format!("nami-clipboard-benchmark-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&directory).unwrap();
            let path = directory.join("test.sqlite3");
            let mut db = HistoryDatabase::open(&path).unwrap();
            let source=serde_json::json!({"name":"Synthetic","iconDataUrl":"data:image/png;base64,".to_owned()+&"A".repeat(4096)}).to_string();
            {
                let tx = db.connection.transaction().unwrap();
                tx.execute("INSERT INTO source_apps(payload) VALUES(?1)", [&source])
                    .unwrap();
                let source_id = tx.last_insert_rowid();
                let mut metadata=tx.prepare("INSERT INTO clipboard_records(id,kind,summary,date,created_at,is_favorite,is_pinned,source_app_id,fingerprint,image_path) VALUES(?1,?7,?2,'2026-11-15T00:00:00Z',?3,?4,?5,?6,?1,?8)").unwrap();
                let mut contents=tx.prepare("INSERT INTO clipboard_contents(sequence,text,search_folded) VALUES(?1,?2,?3)").unwrap();
                let mut ocr=tx.prepare("INSERT INTO clipboard_ocr(sequence,search_folded,original_text) VALUES(?1,?2,?3)").unwrap();
                let mut representations=tx.prepare("INSERT INTO clipboard_file_representations(sequence,paths,image_path) VALUES(?1,?2,?3)").unwrap();
                let image_path = format!("origin/00/{}.png", "0".repeat(64));
                let image_files =
                    serde_json::to_string(&vec![file_path("benchmark-image.png")]).unwrap();
                for index in 0..size {
                    let image = index % 7 == 0;
                    let text = if image {
                        String::new()
                    } else {
                        format!("common synthetic clipboard {index:06} {}", "x".repeat(1000))
                    };
                    metadata
                        .execute(params![
                            format!("item-{index}"),
                            text.chars().take(256).collect::<String>(),
                            index as i64,
                            index % 10 == 0,
                            index % 1000 == 0,
                            source_id,
                            if image { "image" } else { "text" },
                            image.then_some(&image_path)
                        ])
                        .unwrap();
                    let sequence = tx.last_insert_rowid();
                    contents
                        .execute(params![
                            sequence,
                            text,
                            if image { "benchmark-image.png" } else { &text }
                        ])
                        .unwrap();
                    if image {
                        let raw = format!("OCR-Token-{index:06} 海浪\nStatus code E247");
                        ocr.execute(params![sequence, raw.to_lowercase(), raw])
                            .unwrap();
                        representations
                            .execute(params![sequence, image_files, image_path])
                            .unwrap();
                    }
                }
                drop(metadata);
                drop(contents);
                drop(ocr);
                drop(representations);
                tx.commit().unwrap();
            }
            drop(db);
            let mut db = HistoryDatabase::open(&path).unwrap();
            let mut measurements = serde_json::Map::new();
            for (label, query, favorite, kind, mode) in [
                ("all", "", false, None, Mixed),
                ("favorites", "", true, None, Mixed),
                ("sparse", "099999", false, None, Mixed),
                ("broad", "common", false, None, Mixed),
                ("text", "", false, Some("text"), Mixed),
                ("favoriteText", "", true, Some("text"), Mixed),
                ("image", "", false, Some("image"), Mixed),
                ("broadText", "common", false, Some("text"), Mixed),
                ("ocrUniqueExact", "ocr-token-000007", false, None, Exact),
                ("ocrUniqueMixed", "ocr-token-000007", false, None, Mixed),
                ("ocrBroad", "e247", false, None, Mixed),
                ("ocrShort", "海浪", false, None, Mixed),
                ("imageName", "benchmark-image.png", false, None, Mixed),
            ] {
                let reader = HistoryDatabase::open_read_only(&path).unwrap();
                let options = ClipboardSearchOptions {
                    mode,
                    ..Default::default()
                };
                let measure = || {
                    let started = Instant::now();
                    let page = reader
                        .clipboard_page_with_search(query, favorite, kind, None, PAGE_SIZE, options)
                        .unwrap();
                    let _json = serde_json::to_vec(&page).unwrap();
                    let ms = started.elapsed().as_secs_f64() * 1000.0;
                    assert_eq!(page.records.len(), page.total_records.min(PAGE_SIZE));
                    if query == "ocr-token-000007" {
                        // Mixed falls back in the pinned section; the ordinary hit is literal.
                        let expected: &[&str] = match (mode, size) {
                            (Exact, _) => &["item-7"],
                            (Mixed, 10_000) => &["item-7000", "item-0", "item-7"],
                            (Mixed, 100_000) => &["item-70000", "item-7000", "item-0", "item-7"],
                            _ => unreachable!(),
                        };
                        assert_eq!(page.total_records, expected.len(), "{size} {label}");
                        let ids: Vec<_> = page.records.iter().map(|row| row.id.as_str()).collect();
                        assert_eq!(ids, expected, "{size} {label}");
                    } else if matches!(label, "ocrBroad" | "ocrShort" | "imageName") {
                        assert_eq!(page.total_records, size.div_ceil(7));
                    }
                    (ms, page.total_records)
                };
                let (first_ms, hits) = measure();
                let times: Vec<_> = (0..30).map(|_| measure().0).collect();
                let slow: Vec<_> = times
                    .iter()
                    .copied()
                    .filter(|ms| *ms >= P95_LIMIT_MS)
                    .collect();
                let mut stats = summary(times);
                stats["hotSamplesAtOrAboveLimitMs"] = slow.into();
                let p95 = stats["p95Ms"].as_f64().unwrap();
                if p95 >= P95_LIMIT_MS {
                    failures.push(format!(
                        "{size} {label}: p95 {p95:.2} ms >= {P95_LIMIT_MS} ms"
                    ));
                }
                stats["firstQueryMs"] = first_ms.into();
                stats["totalRecords"] = hits.into();
                measurements.insert(label.into(), stats);
            }
            let reader = HistoryDatabase::open_read_only(&path).unwrap();
            let mut cursor = None;
            for _ in 0..(size / PAGE_SIZE - 1) {
                cursor = reader
                    .clipboard_page("", false, cursor.as_ref(), PAGE_SIZE)
                    .unwrap()
                    .cursor;
            }
            let mut deep = Vec::new();
            let mut writes = Vec::new();
            for index in 0..30 {
                let started = std::time::Instant::now();
                let page = reader
                    .clipboard_page("", false, cursor.as_ref(), PAGE_SIZE)
                    .unwrap();
                let _json = serde_json::to_vec(&page).unwrap();
                deep.push(started.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(page.records.len(), PAGE_SIZE);
                let started = std::time::Instant::now();
                db.clipboard_insert(&record(
                    &format!("write-{index}"),
                    &format!("durable-{index}"),
                ))
                .unwrap();
                writes.push(started.elapsed().as_secs_f64() * 1000.0);
            }
            let page = reader.clipboard_page("", false, None, PAGE_SIZE).unwrap();
            let bytes = serde_json::to_vec(&page).unwrap().len();
            if bytes >= PAGE_BYTES_LIMIT {
                failures.push(format!("{size} page: {bytes} bytes >= {PAGE_BYTES_LIMIT}"));
            }
            let before_checkpoint = logical_bytes(&path);
            drop(reader);
            measurements.insert("deepPage".into(), summary(deep));
            measurements.insert("durableWrite".into(), summary(writes));
            db.connection
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
                .unwrap();
            let after_checkpoint = logical_bytes(&path);
            reports.push(serde_json::json!({
                "records": size, "measurements": measurements, "pageBytes": bytes,
                "databaseBytes": after_checkpoint["db"],
                "logicalBytesBeforeCheckpoint": before_checkpoint,
                "logicalBytesAfterCheckpoint": after_checkpoint,
            }));
            drop(db);
            std::fs::remove_dir_all(directory).unwrap();
        }
        let run_id = uuid::Uuid::new_v4().to_string();
        let report = serde_json::json!({
            "runId": run_id,
            "scope": "Synthetic DB; image metadata, paths and seeded OCR, no real images. First query on a fresh read-only connection excludes open; hot query p50/p95 cover DB + JSON, not disk cold start or UI latency. File lengths after 30 writes are logical bytes, not allocated blocks.",
            "pageSize": PAGE_SIZE, "p95LimitMs": P95_LIMIT_MS, "pageBytesLimit": PAGE_BYTES_LIMIT,
            "failures": failures, "runs": reports,
        });
        let output = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/clipboard-benchmark-{run_id}.json"));
        std::fs::write(&output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
        println!("{}: {report}", output.display());
        assert!(failures.is_empty(), "{}", failures.join("; "));
    }

    #[test]
    fn file_count_limit_matches_capture_and_restore() {
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let paths: Vec<_> = (0..MAX_FILE_COUNT)
            .map(|index| file_path(&format!("{index}.txt")))
            .collect();
        let mut item = record("files-limit", &serde_json::to_string(&paths).unwrap());
        item.kind = "files".into();
        database.clipboard_insert(&item).unwrap();
        assert_eq!(database.clipboard_record(&item.id).unwrap().text, item.text);
        let mut oversized = paths;
        oversized.push(file_path("one-more.txt"));
        item.id = "too-many-files".into();
        item.text = serde_json::to_string(&oversized).unwrap();
        assert_eq!(
            database.clipboard_insert(&item).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            database.clipboard_record(&item.id).unwrap_err(),
            "not_found"
        );
        assert_eq!(
            database
                .clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            1
        );
    }

    #[test]
    fn clipboard_persistence_deduplication_and_explicit_delete() {
        let directory =
            std::env::temp_dir().join(format!("nami-clipboard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");
        let mut database = HistoryDatabase::open(&path).unwrap();
        assert!(database.clipboard_capture_enabled().unwrap());
        assert!(database
            .clipboard_page("", false, None, 100)
            .unwrap()
            .records
            .is_empty());
        let item = record("first", "hello\n世界");
        database.clipboard_insert(&item).unwrap();
        database.clipboard_update("first", "favorite").unwrap();
        let mut duplicate = record("second", "hello\n世界");
        duplicate.date = "2026-11-14T13:00:00.000Z".into();
        let saved = database.clipboard_insert(&duplicate).unwrap();
        assert_eq!(saved.id, "first");
        assert!(saved.is_favorite);
        assert_eq!(saved.date, duplicate.date);
        database.clipboard_capture_set(false).unwrap();
        drop(database);
        let mut database = HistoryDatabase::open(&path).unwrap();
        assert!(!database.clipboard_capture_enabled().unwrap());
        assert_eq!(database.clipboard_record("first").unwrap().text, item.text);
        for (favorite, pinned) in [(true, false), (false, true), (true, true), (false, false)] {
            let mut item = item.clone();
            item.is_favorite = favorite;
            item.is_pinned = pinned;
            database.clipboard_update("first", "delete").unwrap();
            database.clipboard_insert(&item).unwrap();
            let stored = database.clipboard_record("first").unwrap();
            assert_eq!((stored.is_favorite, stored.is_pinned), (favorite, pinned));
        }
        database.clipboard_update("first", "delete").unwrap();
        assert_eq!(database.clipboard_record("first").unwrap_err(), "not_found");
        assert_eq!(
            database
                .clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            0
        );
        drop(database);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn clipboard_pagination_search_and_complete_details() {
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for index in 0..225 {
            database
                .clipboard_insert(&record(
                    &format!("item-{index}"),
                    &format!("ordinary {index}"),
                ))
                .unwrap();
        }
        let mut item = record(
            "special",
            &("x".repeat(300) + " needle 中文 100%_literal a\"b"),
        );
        item.is_favorite = true;
        item.is_pinned = true;
        database.clipboard_insert(&item).unwrap();
        let first = database.clipboard_page("", false, None, 100).unwrap();
        assert_eq!(first.records[0].id, "special");
        assert_eq!(first.records[0].text.chars().count(), 256);
        assert_eq!(
            database.clipboard_record("special").unwrap().text,
            item.text
        );
        let mut ids = std::collections::HashSet::new();
        let mut cursor = None;
        loop {
            let page = database
                .clipboard_page("", false, cursor.as_ref(), 100)
                .unwrap();
            for item in page.records {
                assert!(ids.insert(item.id));
            }
            cursor = page.cursor;
            if !page.has_more {
                break;
            }
        }
        assert_eq!(ids.len(), 226);
        for query in ["needle", "中文", "100%_literal", "a\"b"] {
            let page = database.clipboard_page(query, false, None, 100).unwrap();
            assert_eq!(page.records.len(), 1);
            assert_eq!(page.records[0].id, "special");
        }
        assert_eq!(
            database
                .clipboard_page("", true, None, 100)
                .unwrap()
                .records
                .len(),
            1
        );
        assert!(database.clipboard_page("", false, None, 201).is_err());
    }

    #[test]
    fn kind_filters_combine_with_search_favorites_and_cursor_totals() {
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for kind in ["text", "image", "files"] {
            for index in 0..9 {
                let id = format!("{kind}-{index}");
                let text = format!("{} {id}", if index < 6 { "common" } else { "other" });
                let mut item = record(&id, &text);
                item.kind = kind.into();
                item.is_favorite = index % 2 == 0;
                item.is_pinned = index == 0;
                if kind == "image" {
                    item.image_path = Some(format!("origin/ab/{id}.png"));
                } else if kind == "files" {
                    item.text =
                        serde_json::to_string(&[file_path(&format!("{text}.txt"))]).unwrap();
                }
                item.fingerprint = fingerprint(kind, item.text.as_bytes());
                database.clipboard_insert(&item).unwrap();
            }
        }
        for kind in ["text", "image", "files"] {
            for (query, favorite, expected) in [
                ("", false, 9),
                ("", true, 5),
                ("common", false, 6),
                ("common", true, 3),
                ("co", true, 3),
                ("unmatched", false, 0),
            ] {
                let mut cursor = None;
                let mut ids = std::collections::HashSet::new();
                loop {
                    let page = database
                        .clipboard_page_filtered(query, favorite, Some(kind), cursor.as_ref(), 2)
                        .unwrap();
                    assert_eq!(page.total_records, expected, "{query}/{favorite}/{kind}");
                    for row in page.records {
                        assert_eq!(row.kind, kind);
                        assert!(!favorite || row.is_favorite);
                        assert!(ids.insert(row.id));
                    }
                    cursor = page.cursor;
                    if !page.has_more {
                        break;
                    }
                }
                assert_eq!(ids.len(), expected);
            }
        }
        assert_eq!(
            database
                .clipboard_page("common", false, None, 100)
                .unwrap()
                .total_records,
            18
        );
        assert_eq!(
            database
                .clipboard_page("", true, None, 100)
                .unwrap()
                .total_records,
            15
        );
        assert_eq!(
            database
                .clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            27
        );
        for invalid in ["", "folder", "TEXT", "text' OR 1=1 --"] {
            assert!(
                matches!(database.clipboard_page_filtered("", false, Some(invalid), None, 100), Err(error) if error == "invalid_argument")
            );
        }
    }

    #[test]
    fn kind_filter_indexes_cover_both_sort_orders_and_existing_databases() {
        let database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        ensure_filter_indexes(&database.connection).unwrap();
        for (favorite, index) in [
            ("", "clipboard_kind_order"),
            (" AND is_favorite=1", "clipboard_kind_favorites"),
        ] {
            let sql = format!("EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records WHERE kind='text'{favorite} AND (is_pinned,created_at,sequence)<(2,9223372036854775807,9223372036854775807) ORDER BY is_pinned DESC,created_at DESC,sequence DESC LIMIT 101");
            let mut statement = database.connection.prepare(&sql).unwrap();
            let plan = statement
                .query_map([], |row| row.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(plan.contains(index), "{plan}");
            assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        }
    }

    #[test]
    fn clipboard_kinds_keep_original_content_and_do_not_merge_hash_collisions() {
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut files = record(
            "files",
            &serde_json::to_string(&[file_path("first.txt"), file_path("second.png")]).unwrap(),
        );
        files.kind = "files".into();
        files.fingerprint = fingerprint("files", files.text.as_bytes());
        database.clipboard_insert(&files).unwrap();
        assert_eq!(database.clipboard_record("files").unwrap().text, files.text);
        let mut collision = record(
            "collision",
            &serde_json::to_string(&[file_path("different.txt")]).unwrap(),
        );
        collision.fingerprint = files.fingerprint.clone();
        collision.kind = "files".into();
        database.clipboard_insert(&collision).unwrap();
        assert_eq!(
            database
                .clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            2
        );
        let mut image = record("image", "Image");
        image.kind = "image".into();
        image.image_path = Some("origin/ab/abcdef.png".into());
        image.fingerprint = fingerprint("image", b"synthetic image");
        database.clipboard_insert(&image).unwrap();
        let mut duplicate = image.clone();
        duplicate.id = "second-image".into();
        duplicate.text = "Other title".into();
        assert_eq!(database.clipboard_insert(&duplicate).unwrap().id, "image");
        assert_eq!(
            database.clipboard_record("image").unwrap().image_path,
            image.image_path
        );
    }

    #[test]
    fn files_summary_uses_names_while_details_keep_complete_json_paths() {
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let paths = [
            file_path("资料/第一行\n第二行.txt"),
            file_path("世界🌊.png"),
        ];
        let mut files = record("files", &serde_json::to_string(&paths).unwrap());
        files.kind = "files".into();
        files.fingerprint = fingerprint("files", files.text.as_bytes());
        database.clipboard_insert(&files).unwrap();
        let page = database.clipboard_page("", false, None, 100).unwrap();
        assert_eq!(page.records[0].text, "第一行\n第二行.txt\n世界🌊.png");
        assert_eq!(database.clipboard_record("files").unwrap().text, files.text);
        assert_eq!(
            database
                .clipboard_page("资料", false, None, 100)
                .unwrap()
                .records
                .len(),
            1
        );
        let mut malformed = files.clone();
        malformed.id = "malformed".into();
        malformed.text = "not JSON".into();
        assert_eq!(
            database.clipboard_insert(&malformed).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            database
                .clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            1
        );
    }

    #[test]
    fn files_search_matches_decoded_names_with_json_escape_characters() {
        let mut database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let paths = [
            file_path("hello\"world.txt"),
            file_path("hello\\world.txt"),
            file_path("hello\nworld.txt"),
        ];
        let mut files = record("escaped-files", &serde_json::to_string(&paths).unwrap());
        files.kind = "files".into();
        files.fingerprint = fingerprint("files", files.text.as_bytes());
        database.clipboard_insert(&files).unwrap();
        for name in ["hello\"world.txt", "hello\\world.txt", "hello\nworld.txt"] {
            let page = database.clipboard_page(name, false, None, 100).unwrap();
            assert_eq!(page.records.len(), 1, "display name={name:?}");
            assert_eq!(page.records[0].id, "escaped-files");
        }
        assert_eq!(
            database.clipboard_record("escaped-files").unwrap().text,
            files.text
        );
    }

    #[test]
    fn broken_version_one_database_is_not_migrated_or_replaced() {
        let directory =
            std::env::temp_dir().join(format!("nami-broken-upgrade-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("test.sqlite3");
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection.execute_batch("CREATE TABLE preserved(value TEXT); INSERT INTO preserved VALUES('synthetic'); PRAGMA application_id=1312902473; PRAGMA user_version=1;").unwrap();
        drop(connection);
        assert!(HistoryDatabase::open(&path).is_err());
        let connection = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(
            connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            connection
                .query_row("SELECT value FROM preserved", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            "synthetic"
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name='clipboard_records'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        drop(connection);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn translation_preferences_round_trip_without_replacing_clipboard_capture() {
        let mut database = HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
        assert_eq!(
            database
                .preference("translation_engine")
                .unwrap()
                .as_deref(),
            Some("edge")
        );
        assert!(database.clipboard_capture_enabled().unwrap());
        database
            .preference_set("translation_primary", "ja")
            .unwrap();
        database
            .preference_set("translation_shortcuts", "{\"translate\":null}")
            .unwrap();
        assert_eq!(
            database
                .preference("translation_primary")
                .unwrap()
                .as_deref(),
            Some("ja")
        );
        // Legacy proxy keys are rejected by preference_set and cleaned by ensure_translation_preferences.
        assert!(database
            .preference_set("translation_proxy_url", "http://127.0.0.1:7890")
            .is_err());
        database
            .connection
            .execute_batch(
                "INSERT INTO preferences(key,value) VALUES
                ('translation_proxy_url','http://127.0.0.1:7890'),
                ('translation_proxy_enabled','true'),
                ('translation_proxy_scopes','{\"microsoft\":true}');",
            )
            .unwrap();
        ensure_translation_preferences(&database.connection).unwrap();
        assert_eq!(database.preference("translation_proxy_url").unwrap(), None);
        assert_eq!(
            database.preference("translation_proxy_enabled").unwrap(),
            None
        );
        assert_eq!(
            database.preference("translation_proxy_scopes").unwrap(),
            None
        );
        assert!(database
            .preference_set("clipboard_capture", "false")
            .is_err());
        assert!(database.clipboard_capture_enabled().unwrap());
    }

    #[test]
    fn clipboard_detail_uses_plain_text_while_preserving_formatting_until_body_edit() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let html_item = record("rich-html", "Hello World");
        let formatting = ClipboardTextFormatting {
            html: Some(
                br#"<p onclick="alert(1)">Hello <strong>World</strong></p><script>evil()</script><img src="https://tracker.example/x.png">"#
                    .to_vec(),
            ),
            rtf: None,
        };
        db.clipboard_insert_capture(&html_item, None, Some(&formatting))
            .unwrap();
        let detail = db.clipboard_detail("rich-html").unwrap();
        assert_eq!(detail.text, "Hello World");
        assert_eq!(detail.character_count, Some(11));
        let json = serde_json::to_value(&detail).unwrap();
        assert!(json.get("richTextHtml").is_none());
        assert!(json.get("richTextFormat").is_none());
        assert_eq!(
            db.clipboard_text_formatting("rich-html").unwrap(),
            Some(formatting)
        );

        let rtf_item = record("rich-rtf", "Bold RTF");
        let rtf_formatting = ClipboardTextFormatting {
            html: None,
            rtf: Some(br#"{\rtf1\ansi \b Bold RTF}"#.to_vec()),
        };
        db.clipboard_insert_capture(&rtf_item, None, Some(&rtf_formatting))
            .unwrap();
        let rtf_detail = db.clipboard_detail("rich-rtf").unwrap();
        assert_eq!(rtf_detail.text, "Bold RTF");
        assert_eq!(
            db.clipboard_text_formatting("rich-rtf").unwrap(),
            Some(rtf_formatting)
        );

        db.clipboard_edit("rich-html", "", Some("Edited plain text"))
            .unwrap();
        let edited_detail = db.clipboard_detail("rich-html").unwrap();
        assert_eq!(edited_detail.text, "Edited plain text");
        assert_eq!(db.clipboard_text_formatting("rich-html").unwrap(), None);
    }

    #[test]
    fn clipboard_storage_limit_evicts_oldest_unprotected_and_protects_flags_and_shared_images() {
        let root =
            std::env::temp_dir().join(format!("nami-storage-limit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let db_path = root.join("history.sqlite3");
        let image_root = root.join("images");
        let mut db = HistoryDatabase::open(&db_path).unwrap();

        let mut shared_bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        shared_bytes.resize(4096, 0x42);
        let shared_path = crate::clipboard::store_image(&image_root, &shared_bytes, "png").unwrap();
        let mut solo_bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        solo_bytes.resize(6144, 0x99);
        let solo_path = crate::clipboard::store_image(&image_root, &solo_bytes, "png").unwrap();

        let mut old_shared = record("old-shared", "");
        old_shared.kind = "image".into();
        old_shared.date = "2026-11-01T00:00:00.000Z".into();
        old_shared.image_path = Some(shared_path.clone());
        old_shared.fingerprint = "fp-old-shared".into();
        db.clipboard_insert(&old_shared).unwrap();

        let mut old_solo = record("old-solo", "");
        old_solo.kind = "image".into();
        old_solo.date = "2026-11-02T00:00:00.000Z".into();
        old_solo.image_path = Some(solo_path.clone());
        old_solo.fingerprint = "fp-old-solo".into();
        db.clipboard_insert(&old_solo).unwrap();

        let mut pinned_shared = record("pinned-shared", "");
        pinned_shared.kind = "image".into();
        pinned_shared.date = "2026-11-03T00:00:00.000Z".into();
        pinned_shared.image_path = Some(shared_path);
        pinned_shared.is_pinned = true;
        pinned_shared.fingerprint = "fp-pinned-shared".into();
        db.clipboard_insert(&pinned_shared).unwrap();

        let mut newest_text = record("newest-text", "keep newest");
        newest_text.date = "2026-11-04T00:00:00.000Z".into();
        db.clipboard_insert(&newest_text).unwrap();

        let policy = HistoryPolicy {
            limit: 500,
            max_age_days: None,
            max_storage_mb: Some(500),
        };

        // Budget fits shared image (4096) + remaining DB rows (~600B), but NOT solo image (6144).
        // Evicting old-shared alone does not free shared_bytes (pinned-shared still holds a ref),
        // so both old-shared and old-solo must be evicted while pinned-shared and newest-text stay.
        let budget = 5500u64;
        let preview = db
            .records_cleanup_preview_with_budget(policy, Some(&image_root), budget)
            .unwrap();
        assert_eq!(preview.count, 2);
        let (removed, unreferenced) = db
            .clipboard_cleanup_with_budget(
                Some(policy),
                Some(&preview.token),
                Some(&image_root),
                Some(budget),
            )
            .unwrap();
        assert_eq!(removed, 2);
        assert_eq!(unreferenced, vec![solo_path]);
        assert!(db.clipboard_record("old-shared").is_err());
        assert!(db.clipboard_record("old-solo").is_err());
        assert!(db.clipboard_record("pinned-shared").is_ok());
        assert!(db.clipboard_record("newest-text").is_ok());
        drop(db);

        let reopened = HistoryDatabase::open(&db_path).unwrap();
        assert_eq!(reopened.clipboard_history_policy().unwrap(), policy);
        drop(reopened);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn clipboard_storage_breakdown_aggregates_by_kind_and_matches_total() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        assert_eq!(
            db.clipboard_storage_breakdown().unwrap(),
            ClipboardStorageBreakdown::default()
        );

        let plain_text = record("bd-text-1", "Hello breakdown");
        db.clipboard_insert(&plain_text).unwrap();

        let rich_text = record("bd-text-2", "Formatted body");
        let formatting = ClipboardTextFormatting {
            html: Some(b"<b>Formatted body</b>".to_vec()),
            rtf: Some(br#"{\rtf1\ansi Formatted body}"#.to_vec()),
        };
        db.clipboard_insert_capture(&rich_text, None, Some(&formatting))
            .unwrap();
        db.clipboard_edit("bd-text-2", "Custom note", None).unwrap();

        let image = image_record("bd-image-1");
        let file_rep = representation(&image, "synthetic.png");
        db.clipboard_insert_with_file_representation(&image, Some(&file_rep))
            .unwrap();
        db.clipboard_index_image(&image.id, &image.fingerprint, "OCR text")
            .unwrap();

        let sample_files = serde_json::to_string(&vec![
            std::env::temp_dir()
                .join("report.pdf")
                .to_string_lossy()
                .into_owned(),
            std::env::temp_dir()
                .join("notes.txt")
                .to_string_lossy()
                .into_owned(),
        ])
        .unwrap();
        let mut files = record("bd-files-1", &sample_files);
        files.kind = "files".into();
        files.fingerprint = "fp-bd-files-1".into();
        db.clipboard_insert(&files).unwrap();

        let breakdown = db.clipboard_storage_breakdown().unwrap();
        assert_eq!(breakdown.text.count, 2);
        assert_eq!(breakdown.image.count, 1);
        assert_eq!(breakdown.files.count, 1);
        assert!(breakdown.text.bytes > 0);
        assert!(breakdown.image.bytes > 0);
        assert!(breakdown.files.bytes > 0);
        assert_eq!(
            breakdown.total_bytes(),
            db.clipboard_storage_bytes().unwrap()
        );
    }

    #[test]
    fn clipboard_retention_supports_unlimited_zero_limit_custom_days_and_legacy_json() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let now = chrono::Utc::now();
        let mut recent = record("recent-1", "recent item");
        recent.date = (now - chrono::Duration::days(5)).to_rfc3339();
        db.clipboard_insert(&recent).unwrap();
        let mut old = record("old-1", "old item");
        old.date = (now - chrono::Duration::days(20)).to_rfc3339();
        db.clipboard_insert(&old).unwrap();
        let mut pinned_old = record("pinned-old", "pinned old item");
        pinned_old.date = (now - chrono::Duration::days(40)).to_rfc3339();
        pinned_old.is_pinned = true;
        db.clipboard_insert(&pinned_old).unwrap();

        // limit: 0 means unlimited count and must NOT delete ordinary records.
        let unlimited = HistoryPolicy {
            limit: 0,
            max_age_days: None,
            max_storage_mb: None,
        };
        assert!(unlimited.valid());
        let preview = db.records_cleanup_preview(Some(unlimited)).unwrap();
        assert_eq!(preview.count, 0);
        assert_eq!(
            db.clipboard_cleanup(Some(unlimited), 0, Some(&preview.token))
                .unwrap()
                .0,
            0
        );
        assert_eq!(db.clipboard_history_policy().unwrap(), unlimited);
        assert_eq!(
            db.clipboard_page("", false, None, 100)
                .unwrap()
                .total_records,
            3
        );

        // Custom 14-day retention with unlimited count removes only the 20-day-old ordinary item.
        let custom_days = HistoryPolicy {
            limit: 0,
            max_age_days: Some(14),
            max_storage_mb: None,
        };
        assert!(custom_days.valid());
        let preview = db.records_cleanup_preview(Some(custom_days)).unwrap();
        assert_eq!(preview.count, 1);
        assert_eq!(
            db.clipboard_cleanup(Some(custom_days), 0, Some(&preview.token))
                .unwrap()
                .0,
            1
        );
        assert!(db.clipboard_record("old-1").is_err());
        assert!(db.clipboard_record("recent-1").is_ok());
        assert!(db.clipboard_record("pinned-old").is_ok());
        assert_eq!(db.clipboard_history_policy().unwrap(), custom_days);

        // Legacy stored JSON with deprecated autoCleanupIntervalHours is ignored cleanly.
        let legacy = HistoryPolicy::from_store(Some(
            r#"{"limit":250,"maxAgeDays":7,"autoCleanupIntervalHours":6}"#.into(),
        ));
        assert_eq!(legacy.limit, 250);
        assert_eq!(legacy.max_age_days, Some(7));

        // Custom MB storage limit (1..=100_000) is accepted; 0 and out-of-range are rejected.
        let custom_mb = HistoryPolicy {
            limit: 500,
            max_age_days: None,
            max_storage_mb: Some(256),
        };
        assert!(custom_mb.valid());
        assert_eq!(custom_mb.max_storage_bytes(), Some(256 * 1_000_000));
        assert!(!HistoryPolicy {
            max_storage_mb: Some(0),
            ..custom_mb
        }
        .valid());
        assert!(!HistoryPolicy {
            max_storage_mb: Some(100_001),
            ..custom_mb
        }
        .valid());
        let restored_mb =
            HistoryPolicy::from_store(Some(r#"{"limit":500,"maxStorageMb":256}"#.into()));
        assert_eq!(restored_mb.max_storage_mb, Some(256));
    }

    #[test]
    fn clipboard_cleanup_identifies_unreferenced_blobs_and_compact_reclaims_disk_freelist() {
        let dir = std::env::temp_dir().join(format!("nami-blob-compact-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&db_path).unwrap();
        let blob_root = db.blob_root().unwrap().to_path_buf();

        // Two records share one large externalized blob; one record has a unique externalized blob.
        let shared_large = "S".repeat(120 * 1024);
        let unique_large = "U".repeat(120 * 1024);
        let mut shared_pinned = record("shared-pinned", &shared_large);
        shared_pinned.is_pinned = true;
        shared_pinned.fingerprint = "fp-shared-pinned".into();
        db.clipboard_insert(&shared_pinned).unwrap();

        let mut shared_ordinary = record("shared-ordinary", &shared_large);
        shared_ordinary.fingerprint = "fp-shared-ordinary".into();
        db.clipboard_insert(&shared_ordinary).unwrap();

        let mut unique_ordinary = record("unique-ordinary", &unique_large);
        unique_ordinary.fingerprint = "fp-unique-ordinary".into();
        db.clipboard_insert(&unique_ordinary).unwrap();

        // Also seed medium inline records so deleting them leaves a sizable SQLite freelist (> 512 KB).
        for idx in 0..80 {
            let body = format!("row-{idx:03}-{}", "X".repeat(12 * 1024));
            let mut item = record(&format!("inline-{idx}"), &body);
            item.fingerprint = format!("fp-inline-{idx}");
            db.clipboard_insert(&item).unwrap();
        }
        // Establish a clean freelist baseline after seeding FTS5 segments.
        let _ = db
            .compact_if_needed(crate::database::SqliteCompactPolicy::FORCE)
            .unwrap();
        assert_eq!(db.sqlite_freelist_bytes().unwrap(), 0);

        // Deleting a single small record leaves negligible freelist (< 256 KB), so DEBOUNCED is a no-op.
        let mut tiny = record("tiny-row", "short text");
        tiny.fingerprint = "fp-tiny-row".into();
        db.clipboard_insert(&tiny).unwrap();
        db.clipboard_update("tiny-row", "delete").unwrap();
        assert_eq!(
            db.compact_if_needed(crate::database::SqliteCompactPolicy::DEBOUNCED)
                .unwrap(),
            0
        );

        // Deleting a modest medium record (~32 KB) creates a sub-256 KB freelist:
        // DEBOUNCED skips it, while FORCE reclaims it all the way back to 0 B.
        let medium_body = "M".repeat(32 * 1024);
        let mut medium = record("medium-row", &medium_body);
        medium.fingerprint = "fp-medium-row".into();
        db.clipboard_insert(&medium).unwrap();
        db.clipboard_update("medium-row", "delete").unwrap();
        let small_freelist = db.sqlite_freelist_bytes().unwrap();
        assert!(
            small_freelist > 0 && small_freelist < 256 * 1024,
            "expected small freelist > 0 and < 256 KB, got {small_freelist}"
        );
        assert_eq!(
            db.compact_if_needed(crate::database::SqliteCompactPolicy::DEBOUNCED)
                .unwrap(),
            0
        );
        assert_eq!(
            db.compact_if_needed(crate::database::SqliteCompactPolicy::FORCE)
                .unwrap(),
            small_freelist
        );
        assert_eq!(db.sqlite_freelist_bytes().unwrap(), 0);
        // FORCE when already clean is a safe no-op returning 0.
        assert_eq!(
            db.compact_if_needed(crate::database::SqliteCompactPolicy::FORCE)
                .unwrap(),
            0
        );

        let _ = db
            .connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        let size_before = std::fs::metadata(&db_path).unwrap().len();

        let preview = db.records_cleanup_preview(None).unwrap();
        let (removed, _images, _files, unreferenced_blobs) = db
            .clipboard_cleanup_with_media_and_blobs(None, 1, Some(&preview.token), None)
            .unwrap();
        assert_eq!(removed, 82);
        // Only unique_ordinary's blob is unreferenced; shared_pinned keeps the shared blob referenced.
        assert_eq!(unreferenced_blobs.len(), 1);
        let referenced_after = db.referenced_clipboard_blobs().unwrap();
        assert_eq!(referenced_after.len(), 1);
        assert!(!referenced_after.contains(&unreferenced_blobs[0]));
        assert_eq!(
            orphan_clipboard_blob_bytes(&blob_root, &referenced_after),
            unique_large.len() as u64
        );
        crate::clipboard::remove_blob(&blob_root, &unreferenced_blobs[0]).unwrap();
        assert_eq!(
            orphan_clipboard_blob_bytes(&blob_root, &referenced_after),
            0
        );

        // Background maintenance returns after a partial batch. Manual cleanup drains the rest.
        let bulk_freelist = db.sqlite_freelist_bytes().unwrap();
        assert!(
            bulk_freelist >= 256 * 1024,
            "expected bulk deletion freelist >= 256 KB, got {bulk_freelist}"
        );
        let reclaimed = db
            .compact_if_needed(crate::database::SqliteCompactPolicy::DEBOUNCED)
            .unwrap();
        assert!(reclaimed > 0 && reclaimed < bulk_freelist);
        let remaining = db.sqlite_freelist_bytes().unwrap();
        assert_eq!(reclaimed + remaining, bulk_freelist);
        assert_eq!(
            db.compact_if_needed(crate::database::SqliteCompactPolicy::FORCE)
                .unwrap(),
            remaining
        );
        assert_eq!(db.sqlite_freelist_bytes().unwrap(), 0);
        let size_after = std::fs::metadata(&db_path).unwrap().len();
        assert!(
            size_after < size_before / 2,
            "expected compacted DB ({size_after}) to be significantly smaller than before ({size_before})"
        );
        // Second compact immediately after is a no-op.
        assert_eq!(
            db.compact_if_needed(crate::database::SqliteCompactPolicy::DEBOUNCED)
                .unwrap(),
            0
        );

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn orphan_images_and_unreferenced_source_apps_are_reclaimed_without_touching_active_records() {
        let root = std::env::temp_dir().join(format!("nami-cache-clean-{}", uuid::Uuid::new_v4()));
        let image_root = root.join("images");
        std::fs::create_dir_all(&image_root).unwrap();
        let mut db = HistoryDatabase::open(&root.join("nami.sqlite3")).unwrap();

        let kept_bytes = b"\x89PNG\r\n\x1a\nkept-image-bytes";
        let orphan_bytes = b"\x89PNG\r\n\x1a\norphan-image-bytes-longer";
        let kept_rel = crate::clipboard::store_image(&image_root, kept_bytes, "png").unwrap();
        let orphan_rel = crate::clipboard::store_image(&image_root, orphan_bytes, "png").unwrap();

        let mut kept = record("kept-img", "");
        kept.kind = "image".into();
        kept.image_path = Some(kept_rel.clone());
        kept.fingerprint = crate::clipboard::fingerprint("image", kept_bytes);
        kept.source_app = Some(serde_json::json!({"name": "KeptApp", "bundleId": "com.test.kept"}));
        db.clipboard_insert(&kept).unwrap();

        let mut deleted = record("deleted-txt", "ephemeral");
        deleted.source_app =
            Some(serde_json::json!({"name": "OrphanApp", "bundleId": "com.test.orphan"}));
        db.clipboard_insert(&deleted).unwrap();
        db.clipboard_update("deleted-txt", "delete").unwrap();

        let referenced = db.referenced_clipboard_images().unwrap();
        assert!(referenced.contains(&kept_rel));
        assert!(!referenced.contains(&orphan_rel));

        let (removed_files, reclaimed_img_bytes, removed_paths) =
            unlink_orphan_clipboard_images(&image_root, &referenced, std::time::Duration::ZERO);
        assert_eq!(removed_files, 1);
        assert_eq!(reclaimed_img_bytes, orphan_bytes.len() as u64);
        assert_eq!(removed_paths, vec![orphan_rel.clone()]);
        assert!(image_root.join(&kept_rel).exists());
        assert!(!image_root.join(&orphan_rel).exists());

        let (removed_sources, reclaimed_source_bytes) =
            db.reclaim_unreferenced_source_apps().unwrap();
        assert_eq!(removed_sources, 1);
        assert!(reclaimed_source_bytes > 0);
        // Active record and its source_app remain intact.
        let reloaded = db.clipboard_record("kept-img").unwrap();
        assert_eq!(
            reloaded
                .source_app
                .as_ref()
                .and_then(|v| v["name"].as_str()),
            Some("KeptApp")
        );

        drop(db);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn directory_paths_persist_across_insert_dedup_duplicate_and_backfill() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let folder = file_path("projects");
        let file = file_path("readme.md");
        let text = serde_json::to_string(&[&folder, &file]).unwrap();
        let mut rec = record("dir-rec", &text);
        rec.kind = "files".into();
        rec.fingerprint = fingerprint("files", text.as_bytes());

        // Insert without directory metadata (e.g., pre-v13 legacy record).
        db.clipboard_insert(&rec).unwrap();
        assert!(db.clipboard_directory_paths("dir-rec").unwrap().is_empty());

        // Backfill via set_directory_paths and reject paths not belonging to the record.
        assert_eq!(
            db.clipboard_set_directory_paths("dir-rec", &[file_path("unrelated")])
                .unwrap_err(),
            "invalid_argument"
        );
        db.clipboard_set_directory_paths("dir-rec", std::slice::from_ref(&folder))
            .unwrap();
        assert_eq!(
            db.clipboard_directory_paths("dir-rec").unwrap(),
            vec![folder.clone()]
        );

        // Duplicate preserves directory_paths.
        db.clipboard_duplicate("dir-rec").unwrap();
        let page = db.clipboard_page("", false, None, 10).unwrap();
        assert_eq!(page.records.len(), 2);
        let copy_id = page
            .records
            .iter()
            .find(|item| item.id != "dir-rec")
            .unwrap()
            .id
            .clone();
        assert_eq!(
            db.clipboard_directory_paths(&copy_id).unwrap(),
            vec![folder.clone()]
        );

        // Deduplicated re-capture updates directory_paths when capture observes live FS.
        let mut recopy = rec.clone();
        recopy.id = "dir-rec-2".into();
        recopy.date = "2026-11-27T01:00:00Z".into();
        let persisted = db
            .clipboard_insert_capture_with_dirs(&recopy, None, None, Some(&[]))
            .unwrap();
        assert!(db
            .clipboard_directory_paths(&persisted.id)
            .unwrap()
            .is_empty());

        let mut recopy2 = rec;
        recopy2.id = "dir-rec-3".into();
        recopy2.date = "2026-11-27T02:00:00Z".into();
        let persisted2 = db
            .clipboard_insert_capture_with_dirs(
                &recopy2,
                None,
                None,
                Some(std::slice::from_ref(&folder)),
            )
            .unwrap();
        assert_eq!(
            db.clipboard_directory_paths(&persisted2.id).unwrap(),
            vec![folder]
        );
    }

    #[test]
    fn clipboard_cleanup_with_media_info_tracks_whether_file_records_were_evicted() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.clipboard_insert(&record("old-text", "plain")).unwrap();
        db.clipboard_insert(&record("new-text", "plain 2")).unwrap();
        let policy = HistoryPolicy {
            limit: 1,
            ..HistoryPolicy::default()
        };
        let (removed, _, removed_files) = db
            .clipboard_cleanup_with_media_info(Some(policy), 0, None, None)
            .unwrap();
        assert_eq!(removed, 1);
        assert!(!removed_files);

        let mut file_rec = record(
            "old-file",
            &serde_json::to_string(&[file_path("a.txt")]).unwrap(),
        );
        file_rec.kind = "files".into();
        file_rec.date = "2026-11-10T00:00:00Z".into();
        db.clipboard_insert(&file_rec).unwrap();
        let (removed, _, removed_files) = db
            .clipboard_cleanup_with_media_info(Some(policy), 0, None, None)
            .unwrap();
        assert_eq!(removed, 1);
        assert!(removed_files);
    }

    #[test]
    fn schema_flags_react_to_ddl_and_source_apps_load_in_batch() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for (i, app) in ["Safari", "Notes", "Terminal"].iter().enumerate() {
            let mut rec = record(&format!("src-{i}"), &format!("body {i}"));
            rec.source_app = Some(serde_json::json!({"name": app}));
            db.clipboard_insert(&rec).unwrap();
        }
        let page = db.clipboard_page("", false, None, 10).unwrap();
        assert_eq!(page.records.len(), 3);
        assert_eq!(page.sources.len(), 3);
        assert!(db.schema_flags().unwrap().has_file_representations);

        db.connection
            .execute_batch("DROP TABLE clipboard_file_representations")
            .unwrap();
        assert!(!db.schema_flags().unwrap().has_file_representations);
        let page_after_drop = db.clipboard_page("", false, None, 10).unwrap();
        assert_eq!(page_after_drop.records.len(), 3);
    }

    #[test]
    fn source_app_meta_cache_hooks_skip_sqlite_read_and_json_parse_on_hits() {
        use std::sync::{Arc, Mutex};
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut rec = record("cached-src", "hello world");
        rec.source_app = Some(serde_json::json!({
            "bundleId": "com.example.Cached",
            "name": "Cached App",
            "iconDataUrl": "data:image/png;base64,iVBORw0KGgo="
        }));
        db.clipboard_insert(&rec).unwrap();

        let cache: Arc<Mutex<std::collections::HashMap<i64, serde_json::Value>>> =
            Arc::new(Mutex::new(std::collections::HashMap::new()));
        let store_calls = std::sync::atomic::AtomicUsize::new(0);
        let lookup = |id: i64| cache.lock().unwrap().get(&id).cloned();
        let store = |id: i64, mut value: serde_json::Value| {
            store_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(obj) = value.as_object_mut() {
                obj.insert(
                    "iconDataUrl".into(),
                    serde_json::Value::String(format!("nami-media://localhost/icon/{id}")),
                );
            }
            cache.lock().unwrap().insert(id, value.clone());
            value
        };
        let hooks = SourceAppMetaHooks {
            lookup: &lookup,
            store: &store,
        };

        let first = db
            .clipboard_keyset_page_with_source_cache(
                "",
                false,
                None,
                None,
                None,
                10,
                ClipboardSearchOptions::default(),
                ClipboardPageDirection::Older,
                None,
                Some(&hooks),
            )
            .unwrap();
        assert_eq!(store_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let source_id = first.page.records[0].source_app_id.unwrap();
        assert_eq!(
            first.page.sources[&source_id]["iconDataUrl"].as_str(),
            Some(format!("nami-media://localhost/icon/{source_id}").as_str())
        );

        // Corrupt the DB payload to prove the second query hits the cache and skips DB read/parse.
        db.connection
            .execute(
                "UPDATE source_apps SET payload='not-json' WHERE id=?1",
                [source_id],
            )
            .unwrap();
        let second = db
            .clipboard_keyset_page_with_source_cache(
                "",
                false,
                None,
                None,
                None,
                10,
                ClipboardSearchOptions::default(),
                ClipboardPageDirection::Older,
                None,
                Some(&hooks),
            )
            .unwrap();
        assert_eq!(store_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            second.page.sources[&source_id]["iconDataUrl"].as_str(),
            Some(format!("nami-media://localhost/icon/{source_id}").as_str())
        );
    }

    #[test]
    fn exact_blob_instr_preserves_multibyte_utf8_and_case_folding() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.clipboard_insert(&record("cjk", "海浪波涛 Alpha"))
            .unwrap();
        db.clipboard_insert(&record("emoji", "Wave 🌊🚀 Launch"))
            .unwrap();
        db.clipboard_insert(&record("latin", "Über Café")).unwrap();
        db.clipboard_edit("latin", "标题", None).unwrap();

        for (query, expected_id) in [
            ("海浪", "cjk"),
            ("浪", "cjk"),
            ("🌊🚀", "emoji"),
            ("🌊", "emoji"),
            ("ü", "latin"),
            ("标题", "latin"),
            ("al", "cjk"),
        ] {
            let page = db.clipboard_page(query, false, None, 10).unwrap();
            assert_eq!(page.total_records, 1, "query={query}");
            assert_eq!(page.records[0].id, expected_id, "query={query}");
        }
        assert_eq!(
            db.clipboard_page("每浪", false, None, 10)
                .unwrap()
                .total_records,
            0
        );
        assert_eq!(
            db.clipboard_page("🚀🌊", false, None, 10)
                .unwrap()
                .total_records,
            0
        );
    }

    #[test]
    fn mutually_exclusive_subtypes_filter_paginate_search_and_update_on_edit() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let long_url = format!("https://example.test/{}", "segment/".repeat(45));
        assert!(long_url.chars().count() > 256);
        let mut items = [
            record("plain", "Regular body text"),
            record("link-short", "https://nami.test/docs"),
            record("link-long", &long_url),
            record("email-1", "hello@nami.test"),
            record("color-hex", "#3b82f6"),
            record("color-rgb", "rgb(12 34 56 / 80%)"),
        ];
        items[1].is_favorite = true;
        items[4].is_pinned = true;
        for (index, item) in items.iter_mut().enumerate() {
            item.date = format!("2026-12-01T00:00:{index:02}Z");
            db.clipboard_insert(item).unwrap();
        }
        let mut img = record("img-1", "shot.png");
        img.kind = "image".into();
        img.image_path = Some("origin/ab/abcdef.png".into());
        img.fingerprint = fingerprint("image", b"img-1");
        img.date = "2026-12-01T00:01:00Z".into();
        db.clipboard_insert(&img).unwrap();

        let mut files = record(
            "files-1",
            &serde_json::to_string(&[file_path("doc.md")]).unwrap(),
        );
        files.kind = "files".into();
        files.fingerprint = fingerprint("files", files.text.as_bytes());
        files.date = "2026-12-01T00:01:01Z".into();
        db.clipboard_insert(&files).unwrap();

        let ids = |db: &HistoryDatabase, kind: Option<&str>, favorites: bool, query: &str| {
            let page = db
                .clipboard_page_filtered(query, favorites, kind, None, 20)
                .unwrap();
            let list: Vec<String> = page.records.iter().map(|r| r.id.clone()).collect();
            (page.total_records, list)
        };
        assert_eq!(ids(&db, None, false, "").0, 8);
        assert_eq!(
            ids(&db, Some("text"), false, ""),
            (
                6,
                vec![
                    "color-hex".into(),
                    "color-rgb".into(),
                    "email-1".into(),
                    "link-long".into(),
                    "link-short".into(),
                    "plain".into(),
                ]
            )
        );
        assert_eq!(
            ids(&db, Some("link"), false, ""),
            (2, vec!["link-long".into(), "link-short".into()])
        );
        assert_eq!(
            ids(&db, Some("link"), true, ""),
            (1, vec!["link-short".into()])
        );
        assert_eq!(
            ids(&db, Some("email"), false, ""),
            (1, vec!["email-1".into()])
        );
        assert_eq!(
            ids(&db, Some("color"), false, ""),
            (2, vec!["color-hex".into(), "color-rgb".into()])
        );
        assert_eq!(
            ids(&db, Some("image"), false, ""),
            (1, vec!["img-1".into()])
        );
        assert_eq!(
            ids(&db, Some("files"), false, ""),
            (1, vec!["files-1".into()])
        );
        assert_eq!(
            ids(&db, Some("link"), false, "segment"),
            (1, vec!["link-long".into()])
        );

        // Long URL carries text_subtype on summary & detail despite 256-char summary truncation.
        let link_page = db
            .clipboard_page_filtered("", false, Some("link"), None, 1)
            .unwrap();
        assert!(link_page.has_more);
        assert_eq!(link_page.records[0].id, "link-long");
        assert_eq!(link_page.records[0].text_subtype.as_deref(), Some("link"));
        let page2 = db
            .clipboard_page_filtered("", false, Some("link"), link_page.cursor.as_ref(), 1)
            .unwrap();
        assert!(!page2.has_more);
        assert_eq!(page2.records[0].id, "link-short");
        assert_eq!(
            db.clipboard_detail("link-long")
                .unwrap()
                .text_subtype
                .as_deref(),
            Some("link")
        );

        // Editing text dynamically updates text_subtype while keeping Text inclusive.
        db.clipboard_edit("plain", "", Some("https://edited.test"))
            .unwrap();
        assert_eq!(ids(&db, Some("text"), false, "").0, 6);
        assert_eq!(ids(&db, Some("link"), false, "").0, 3);
        db.clipboard_edit("plain", "", Some("edited@nami.test"))
            .unwrap();
        assert_eq!(ids(&db, Some("link"), false, "").0, 2);
        assert_eq!(ids(&db, Some("email"), false, "").0, 2);
        db.clipboard_edit("plain", "", Some("#abcdef")).unwrap();
        assert_eq!(ids(&db, Some("color"), false, "").0, 3);
        db.clipboard_edit("plain", "", Some("Back to plain"))
            .unwrap();
        assert_eq!(ids(&db, Some("text"), false, "").0, 6);
        assert_eq!(ids(&db, Some("color"), false, "").0, 2);
    }

    #[test]
    fn subtype_filter_indexes_cover_pure_text_and_subtypes_without_temp_btree() {
        let database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        ensure_filter_indexes(&database.connection).unwrap();
        for (predicate, favorite, index) in [
            ("kind='text'", "", "clipboard_kind_order"),
            (
                "kind='text'",
                " AND is_favorite=1",
                "clipboard_kind_favorites",
            ),
            (
                "(kind='image' OR (kind='files' AND is_image_file=1))",
                "",
                "clipboard_image_filter_order",
            ),
            (
                "(kind='image' OR (kind='files' AND is_image_file=1))",
                " AND is_favorite=1",
                "clipboard_image_filter_favorites",
            ),
            (
                "kind='text' AND text_subtype='link'",
                "",
                "clipboard_kind_subtype_order",
            ),
            (
                "kind='text' AND text_subtype='color'",
                " AND is_favorite=1",
                "clipboard_kind_subtype_favorites",
            ),
        ] {
            let indexed_by = if predicate.starts_with("(kind='image'") && favorite.is_empty() {
                " INDEXED BY clipboard_image_filter_order"
            } else {
                ""
            };
            let sql = format!("EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records{indexed_by} WHERE {predicate}{favorite} AND (is_pinned,created_at,sequence)<(2,9223372036854775807,9223372036854775807) ORDER BY is_pinned DESC,created_at DESC,sequence DESC LIMIT 101");
            let mut statement = database.connection.prepare(&sql).unwrap();
            let plan = statement
                .query_map([], |row| row.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(plan.contains(index), "{predicate}{favorite}: {plan}");
            assert!(
                !plan.contains("TEMP B-TREE"),
                "{predicate}{favorite}: {plan}"
            );
        }
    }

    #[test]
    fn single_image_files_coexist_in_image_and_files_filters_while_storage_stays_files() {
        let root = std::env::temp_dir().join(format!("nami-img-file-{}", uuid::Uuid::new_v4()));
        let images = root.join("images");
        std::fs::create_dir_all(&images).unwrap();
        let mut db = HistoryDatabase::open(&root.join("history.sqlite3")).unwrap();

        let mut pixel = image_record("pixel");
        pixel.is_favorite = true;
        pixel.date = "2026-12-18T00:00:04Z".into();
        db.clipboard_insert(&pixel).unwrap();

        let single_img_text = serde_json::to_string(&[file_path("shot.png")]).unwrap();
        let mut single_img = record("single-img-file", &single_img_text);
        single_img.kind = "files".into();
        single_img.fingerprint = fingerprint("files", single_img.text.as_bytes());
        single_img.is_favorite = true;
        single_img.date = "2026-12-18T00:00:03Z".into();
        db.clipboard_insert(&single_img).unwrap();

        let multi_img_text =
            serde_json::to_string(&[file_path("a.png"), file_path("b.jpg")]).unwrap();
        let mut multi_img = record("multi-img-file", &multi_img_text);
        multi_img.kind = "files".into();
        multi_img.fingerprint = fingerprint("files", multi_img.text.as_bytes());
        multi_img.date = "2026-12-18T00:00:02Z".into();
        db.clipboard_insert(&multi_img).unwrap();

        let doc_text = serde_json::to_string(&[file_path("notes.txt")]).unwrap();
        let mut doc = record("doc-file", &doc_text);
        doc.kind = "files".into();
        doc.fingerprint = fingerprint("files", doc.text.as_bytes());
        doc.date = "2026-12-18T00:00:01Z".into();
        db.clipboard_insert(&doc).unwrap();

        let ids_for = |db: &HistoryDatabase, kind: Option<&str>, fav: bool| -> Vec<String> {
            db.clipboard_page_filtered("", fav, kind, None, 20)
                .unwrap()
                .records
                .into_iter()
                .map(|r| r.id)
                .collect()
        };
        assert_eq!(
            ids_for(&db, Some("image"), false),
            vec!["pixel", "single-img-file"]
        );
        assert_eq!(
            ids_for(&db, Some("image"), true),
            vec!["pixel", "single-img-file"]
        );
        assert_eq!(
            ids_for(&db, Some("files"), false),
            vec!["single-img-file", "multi-img-file", "doc-file"]
        );

        let breakdown = db.clipboard_storage_breakdown().unwrap();
        assert_eq!(breakdown.image.count, 1);
        assert_eq!(breakdown.files.count, 3);

        // Cleaning Images must not remove single-img-file (storage essence is still Files).
        let img_preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Image, Some(&images))
            .unwrap();
        db.storage_cleanup_apply(
            StorageCleanupTarget::Image,
            false,
            true,
            None,
            &img_preview.token,
            Some(&images),
        )
        .unwrap();
        assert_eq!(ids_for(&db, Some("image"), false), vec!["single-img-file"]);
        assert_eq!(
            ids_for(&db, Some("files"), false),
            vec!["single-img-file", "multi-img-file", "doc-file"]
        );

        // Cleaning Files removes single-img-file as well.
        let files_preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Files, Some(&images))
            .unwrap();
        db.storage_cleanup_apply(
            StorageCleanupTarget::Files,
            false,
            true,
            None,
            &files_preview.token,
            Some(&images),
        )
        .unwrap();
        assert!(ids_for(&db, Some("image"), false).is_empty());
        assert!(ids_for(&db, Some("files"), false).is_empty());

        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn single_image_files_support_ocr_indexing_search_and_empty_status() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();

        let single_img_text = serde_json::to_string(&[file_path("invoice-scan.png")]).unwrap();
        let mut single_img = record("single-img-ocr", &single_img_text);
        single_img.kind = "files".into();
        single_img.fingerprint = fingerprint("files", single_img.text.as_bytes());
        single_img.date = "2026-12-18T00:00:04Z".into();
        db.clipboard_insert(&single_img).unwrap();

        let blank_img_text = serde_json::to_string(&[file_path("wallpaper.png")]).unwrap();
        let mut blank_img = record("single-img-blank", &blank_img_text);
        blank_img.kind = "files".into();
        blank_img.fingerprint = fingerprint("files", blank_img.text.as_bytes());
        blank_img.date = "2026-12-18T00:00:03Z".into();
        db.clipboard_insert(&blank_img).unwrap();

        let multi_img_text =
            serde_json::to_string(&[file_path("a.png"), file_path("b.png")]).unwrap();
        let mut multi_img = record("multi-img-ocr", &multi_img_text);
        multi_img.kind = "files".into();
        multi_img.fingerprint = fingerprint("files", multi_img.text.as_bytes());
        multi_img.date = "2026-12-18T00:00:02Z".into();
        db.clipboard_insert(&multi_img).unwrap();

        let doc_text = serde_json::to_string(&[file_path("notes.txt")]).unwrap();
        let mut doc = record("doc-no-ocr", &doc_text);
        doc.kind = "files".into();
        doc.fingerprint = fingerprint("files", doc.text.as_bytes());
        doc.date = "2026-12-18T00:00:01Z".into();
        db.clipboard_insert(&doc).unwrap();

        assert!(db
            .clipboard_index_image(
                &single_img.id,
                &single_img.fingerprint,
                "Invoice #9042\n海浪图片文字"
            )
            .unwrap());
        assert_eq!(
            db.clipboard_ocr_text(&single_img.id).unwrap().as_deref(),
            Some("Invoice #9042\n海浪图片文字")
        );

        assert!(db
            .clipboard_index_image(&blank_img.id, &blank_img.fingerprint, "")
            .unwrap());
        assert_eq!(
            db.clipboard_ocr_text(&blank_img.id).unwrap().as_deref(),
            Some("")
        );

        // Multi-file and non-image records remain ineligible (is_image_file = 0).
        assert!(!db
            .clipboard_index_image(&multi_img.id, &multi_img.fingerprint, "Should not index")
            .unwrap());
        assert!(!db
            .clipboard_index_image(&doc.id, &doc.fingerprint, "Should not index")
            .unwrap());
        assert_eq!(db.clipboard_ocr_text(&multi_img.id).unwrap(), None);
        assert_eq!(db.clipboard_ocr_text(&doc.id).unwrap(), None);

        // FTS OCR search matches single image file in both image and files filters.
        let image_hits = db
            .clipboard_page_filtered("海浪", false, Some("image"), None, 10)
            .unwrap();
        assert_eq!(image_hits.records.len(), 1);
        assert_eq!(image_hits.records[0].id, single_img.id);
        assert!(image_hits.records[0].image_text_match);

        let files_hits = db
            .clipboard_page_filtered("9042", false, Some("files"), None, 10)
            .unwrap();
        assert_eq!(files_hits.records.len(), 1);
        assert_eq!(files_hits.records[0].id, single_img.id);
        assert!(files_hits.records[0].image_text_match);

        // Unfiltered listing exposes image_text_empty for blank OCR single image files.
        let all = db.clipboard_page("", false, None, 10).unwrap();
        assert!(all
            .records
            .iter()
            .any(|item| item.id == blank_img.id && item.image_text_empty));
        assert!(all
            .records
            .iter()
            .any(|item| item.id == single_img.id && !item.image_text_empty));
    }

    #[test]
    fn legacy_structured_subtype_details_ignore_stored_rich_text_formatting() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for (id, subtype, text, html) in [
            (
                "legacy-link",
                "link",
                "https://github.com/anomalyco/opencode",
                r#"<a href="https://github.com/anomalyco/opencode">https://github.com/anomalyco/opencode</a>"#,
            ),
            (
                "legacy-email",
                "email",
                "team@example.com",
                r#"<a href="mailto:team@example.com">team@example.com</a>"#,
            ),
            (
                "legacy-color",
                "color",
                "#0ea5e9",
                r#"<span style="color:#0ea5e9">#0ea5e9</span>"#,
            ),
        ] {
            let formatting = ClipboardTextFormatting {
                html: Some(html.as_bytes().to_vec()),
                rtf: None,
            };
            let mut item = record(id, text);
            item.fingerprint = formatting.fingerprint(&item.text);
            db.clipboard_insert_capture(&item, None, Some(&formatting))
                .unwrap();

            let detail = db.clipboard_detail(id).unwrap();
            assert_eq!(detail.text_subtype.as_deref(), Some(subtype));
            assert_eq!(detail.text, text);
            let json = serde_json::to_value(&detail).unwrap();
            assert!(json.get("richTextHtml").is_none());
            assert!(json.get("richTextFormat").is_none());
        }
    }

    #[test]
    fn build_text_summary_compacts_leading_blanks_and_deep_indentation_within_budget() {
        // Leading whitespace (> 256 chars) no longer produces an empty summary.
        let padded = format!(
            "{}{{\n        \"model\": \"gpt-4o\",\n\n        \"temperature\": 0.7\n}}",
            "\n    ".repeat(80)
        );
        let summary = build_text_summary(&padded);
        assert_eq!(
            summary,
            "{\n  \"model\": \"gpt-4o\",\n  \"temperature\": 0.7\n}"
        );

        // Tab-indented code preserves single leading tab so multiline code detection stays accurate.
        assert_eq!(
            build_text_summary(
                "fn main() {\r\n\t\tlet x = 1;  \r\n\r\n\t\tprintln!(\"{x}\");\r\n}"
            ),
            "fn main() {\n\tlet x = 1;\n\tprintln!(\"{x}\");\n}"
        );

        // Long text strictly fills 256 Unicode scalars (preserving summaryTruncated detection).
        let long_json = format!(
            "{{\n{}}}",
            (0..40)
                .map(|i| format!("            \"field_{i}\": \"value_{i}\",\n"))
                .collect::<String>()
        );
        let compact = build_text_summary(&long_json);
        assert_eq!(compact.chars().count(), TEXT_SUMMARY_MAX_CHARS);
        assert!(compact.contains("\"field_8\""));

        // Pathological > 16 KiB whitespace prefix terminates within scan budget without panic.
        let huge_blank_prefix = format!("{}tail", " ".repeat(MAX_SUMMARY_SCAN_BYTES + 128));
        assert_eq!(
            build_text_summary(&huge_blank_prefix).chars().count(),
            TEXT_SUMMARY_MAX_CHARS
        );

        // Link line followed by > 16 KiB whitespace and trailing body keeps 256-scalar truncation
        // signal so frontend list rows stay Text in lockstep with backend text_subtype = "".
        let huge_gap_body = format!(
            "https://a.com\n{}正文",
            " ".repeat(MAX_SUMMARY_SCAN_BYTES + 128)
        );
        let huge_gap_summary = build_text_summary(&huge_gap_body);
        assert_eq!(huge_gap_summary.chars().count(), TEXT_SUMMARY_MAX_CHARS);
        assert!(huge_gap_summary.starts_with("https://a.com\n"));

        // Whitespace-only input falls back cleanly without empty crash.
        assert_eq!(build_text_summary("   \t  "), "   \t  ");

        // End-to-end DB insert & edit persist compact summary while keeping raw full text intact.
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.clipboard_insert(&record("indented-json", &padded))
            .unwrap();
        let page = db.clipboard_page("", false, None, 10).unwrap();
        assert_eq!(
            page.records[0].text,
            "{\n  \"model\": \"gpt-4o\",\n  \"temperature\": 0.7\n}"
        );
        assert_eq!(db.clipboard_detail("indented-json").unwrap().text, padded);
    }

    #[test]
    fn delete_and_cleanup_saturate_when_total_records_is_zero() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut a = record("rec-a", "alpha body");
        a.date = "2001-01-01T00:00:00.000Z".into();
        let mut b = record("rec-b", "beta body");
        b.date = "2001-01-01T00:00:01.000Z".into();
        let mut c = record("rec-c", "gamma body");
        c.date = "2001-01-01T00:00:02.000Z".into();
        db.clipboard_insert(&a).unwrap();
        db.clipboard_insert(&b).unwrap();
        db.clipboard_insert(&c).unwrap();

        // Force counter to zero before single delete.
        db.clipboard_total_records = 0;
        db.clipboard_update("rec-a", "delete").unwrap();
        assert_eq!(db.clipboard_total_records, 0);

        // Force counter to zero before batch cleanup.
        db.clipboard_total_records = 0;
        let policy = Some(HistoryPolicy {
            limit: 0,
            max_age_days: Some(1),
            max_storage_mb: None,
        });
        let preview = db.records_cleanup_preview(policy).unwrap();
        assert_eq!(preview.count, 2);
        let (removed, _) = db
            .clipboard_cleanup(policy, 0, Some(&preview.token))
            .unwrap();
        assert_eq!(removed, 2);
        assert_eq!(db.clipboard_total_records, 0);
    }

    #[test]
    fn advanced_search_distinguishes_timeout_too_broad_and_sql_errors() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.clipboard_insert(&record(
            "row-1",
            "long enough text payload for budget checks",
        ))
        .unwrap();

        let scope = ClipboardPageScope {
            direction: ClipboardPageDirection::Older,
            favorites_only: false,
            bookmark_id: None,
            kind: None,
            cursor: None,
            limit: 10,
            pinned: None,
            ordinary_offset: None,
        };
        let options = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Fuzzy,
            ..ClipboardSearchOptions::default()
        };

        // 1. Byte budget exhausted -> clipboard_search_too_broad
        let broad_budget = OnceCell::new();
        let _ = broad_budget.set(Arc::new(AdvancedSearchBudget {
            remaining: AtomicUsize::new(4),
            deadline: Instant::now() + Duration::from_secs(30),
            exhausted: AtomicBool::new(false),
            timed_out: AtomicBool::new(false),
        }));
        assert_eq!(
            db.clipboard_page_for_mode("text", options, scope, &broad_budget, None, None)
                .unwrap_err(),
            "clipboard_search_too_broad"
        );

        // 2. Deadline expired -> clipboard_search_timeout
        let timeout_budget = OnceCell::new();
        let _ = timeout_budget.set(Arc::new(AdvancedSearchBudget {
            remaining: AtomicUsize::new(128 * 1024 * 1024),
            deadline: Instant::now() - Duration::from_millis(1),
            exhausted: AtomicBool::new(false),
            timed_out: AtomicBool::new(false),
        }));
        assert_eq!(
            db.clipboard_page_for_mode("text", options, scope, &timeout_budget, None, None)
                .unwrap_err(),
            "clipboard_search_timeout"
        );

        // 3. Genuine SQL error -> storage_unavailable
        db.connection
            .execute("DROP TABLE clipboard_contents", [])
            .unwrap();
        let fresh_budget = OnceCell::new();
        assert_eq!(
            db.clipboard_page_for_mode("text", options, scope, &fresh_budget, None, None)
                .unwrap_err(),
            "storage_unavailable"
        );
    }

    #[test]
    fn shrink_memory_and_exact_fts_trigram_preserve_counts_pagination_and_edge_cases() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for index in 0..12 {
            let suffix = match index {
                0 => "café OR AND NEAR * ^ + -",
                1 => "cafe 🎉🚀🔥\tline1\nline2",
                _ => "plain",
            };
            let mut item = record(
                &format!("rec-{index}"),
                &format!("alpha 海浪 \"quote\" {suffix} item-{index}"),
            );
            if index % 4 == 0 {
                item.is_pinned = true;
            }
            if index % 3 == 0 {
                item.is_favorite = true;
            }
            db.clipboard_insert(&item).unwrap();
        }
        // Shrink memory should be safe and preserve all subsequent queries.
        db.shrink_memory();

        let exact_search = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Exact,
            ..ClipboardSearchOptions::default()
        };
        for (query, favorites_only, expected_total) in [
            ("a", false, 12),
            ("海浪", false, 12),
            ("海浪", true, 4),
            ("alpha", false, 12),
            ("\"quote\"", false, 12),
            ("café", false, 1),
            ("cafe", false, 1),
            ("OR AND NEAR", false, 1),
            ("* ^ + -", false, 1),
            ("🎉🚀🔥", false, 1),
            ("line1\nline2", false, 1),
            ("zx", false, 0),
            ("nonexistent-xyz", false, 0),
        ] {
            let first = db
                .clipboard_page_with_search(query, favorites_only, None, None, 5, exact_search)
                .unwrap();
            assert_eq!(first.total_records, expected_total, "query={query}");
            if expected_total > 5 {
                assert_eq!(first.records.len(), 5);
                assert!(first.has_more);
                let second = db
                    .clipboard_page_with_search(
                        query,
                        favorites_only,
                        None,
                        first.cursor.as_ref(),
                        5,
                        exact_search,
                    )
                    .unwrap();
                assert_eq!(second.total_records, expected_total, "page2 query={query}");
                assert_eq!(
                    second.records.len(),
                    (expected_total - 5).min(5),
                    "page2 len query={query}"
                );
                let ids: std::collections::HashSet<&str> = first
                    .records
                    .iter()
                    .chain(second.records.iter())
                    .map(|r| r.id.as_str())
                    .collect();
                assert_eq!(ids.len(), first.records.len() + second.records.len());
            } else {
                assert_eq!(first.records.len(), expected_total);
                assert!(!first.has_more);
                if expected_total == 0 {
                    assert!(first.cursor.is_none());
                    assert!(first.sources.is_empty());
                }
            }
        }
        // Max-length (4096-char) exact query must succeed without FTS5 phrase overflow.
        let long_needle = "abc12345".repeat(512);
        assert_eq!(long_needle.chars().count(), 4096);
        let mut long_item = record("rec-long", &format!("prefix-{long_needle}-suffix"));
        long_item.date = "2026-11-15T12:01:00Z".into();
        db.clipboard_insert(&long_item).unwrap();
        let long_hit = db
            .clipboard_page_with_search(&long_needle, false, None, None, 5, exact_search)
            .unwrap();
        assert_eq!(long_hit.total_records, 1);
        assert_eq!(long_hit.records[0].id, "rec-long");
        let long_miss = db
            .clipboard_page_with_search(
                &format!("{}x", &long_needle[..4095]),
                false,
                None,
                None,
                5,
                exact_search,
            )
            .unwrap();
        assert_eq!(long_miss.total_records, 0);
        assert!(long_miss.records.is_empty());

        db.shrink_memory();
        assert_eq!(
            db.clipboard_page("", false, None, 20)
                .unwrap()
                .total_records,
            13
        );
    }

    #[test]
    fn favorite_order_indexes_cover_pinned_and_unpinned_sections_without_temp_btree() {
        let database = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        ensure_filter_indexes(&database.connection).unwrap();
        let queries = vec![
            (
                "clipboard_favorites",
                "EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records WHERE (created_at,sequence)<(9223372036854775807,9223372036854775807) AND is_favorite=1 AND is_pinned=1 ORDER BY created_at DESC,sequence DESC LIMIT 101",
            ),
            (
                "clipboard_favorites_order",
                "EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records INDEXED BY clipboard_favorites_order WHERE (favorite_order,sequence)<(9223372036854775807,9223372036854775807) AND is_favorite=1 AND is_pinned=0 ORDER BY favorite_order DESC,sequence DESC LIMIT 101",
            ),
            (
                "clipboard_kind_favorites",
                "EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records WHERE (created_at,sequence)<(9223372036854775807,9223372036854775807) AND is_favorite=1 AND kind='image' AND is_pinned=1 ORDER BY created_at DESC,sequence DESC LIMIT 101",
            ),
            (
                "clipboard_kind_favorites_order",
                "EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records INDEXED BY clipboard_kind_favorites_order WHERE (favorite_order,sequence)<(9223372036854775807,9223372036854775807) AND is_favorite=1 AND kind='image' AND is_pinned=0 ORDER BY favorite_order DESC,sequence DESC LIMIT 101",
            ),
            (
                "clipboard_kind_subtype_favorites",
                "EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records WHERE (created_at,sequence)<(9223372036854775807,9223372036854775807) AND is_favorite=1 AND kind='text' AND text_subtype='link' AND is_pinned=1 ORDER BY created_at DESC,sequence DESC LIMIT 101",
            ),
            (
                "clipboard_kind_subtype_favorites_order",
                "EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records INDEXED BY clipboard_kind_subtype_favorites_order WHERE (favorite_order,sequence)<(9223372036854775807,9223372036854775807) AND is_favorite=1 AND kind='text' AND text_subtype='link' AND is_pinned=0 ORDER BY favorite_order DESC,sequence DESC LIMIT 101",
            ),
            (
                "clipboard_image_filter_favorites",
                "EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records WHERE (created_at,sequence)<(9223372036854775807,9223372036854775807) AND is_favorite=1 AND (kind='image' OR (kind='files' AND is_image_file=1)) AND is_pinned=1 ORDER BY created_at DESC,sequence DESC LIMIT 101",
            ),
            (
                "clipboard_image_filter_favorites_order",
                "EXPLAIN QUERY PLAN SELECT sequence FROM clipboard_records INDEXED BY clipboard_image_filter_favorites_order WHERE (favorite_order,sequence)<(9223372036854775807,9223372036854775807) AND is_favorite=1 AND (kind='image' OR (kind='files' AND is_image_file=1)) AND is_pinned=0 ORDER BY favorite_order DESC,sequence DESC LIMIT 101",
            ),
        ];
        for (expected_index, sql) in queries {
            let mut statement = database.connection.prepare(sql).unwrap();
            let plan = statement
                .query_map([], |row| row.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                plan.contains(expected_index),
                "expected {expected_index} in plan:\n{plan}"
            );
            assert!(!plan.contains("TEMP B-TREE"), "{sql}:\n{plan}");
        }
    }

    #[test]
    fn migration_v16_to_v17_backfills_favorite_order_and_preserves_custom_sort() {
        let root = std::env::temp_dir().join(format!("nami-v17-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("history.sqlite3");
        {
            let mut db = HistoryDatabase::open(&path).unwrap();
            for (id, date, fav) in [
                ("fav-old", "2026-11-10T01:00:00Z", true),
                ("fav-new", "2026-11-10T03:00:00Z", true),
                ("plain", "2026-11-10T02:00:00Z", false),
            ] {
                let mut item = record(id, id);
                item.date = date.into();
                item.is_favorite = fav;
                db.clipboard_insert(&item).unwrap();
            }
            db.connection
                .execute_batch(
                    "DROP INDEX IF EXISTS clipboard_favorites_order;
                     DROP INDEX IF EXISTS clipboard_kind_favorites_order;
                     DROP INDEX IF EXISTS clipboard_kind_subtype_favorites_order;
                     DROP INDEX IF EXISTS clipboard_image_filter_favorites_order;
                     DROP INDEX IF EXISTS clipboard_bookmark_order;
                     ALTER TABLE clipboard_records DROP COLUMN favorite_order;
                     PRAGMA user_version=16;",
                )
                .unwrap();
        }
        let db = HistoryDatabase::open(&path).unwrap();
        let fav_ids: Vec<_> = db
            .clipboard_page("", true, None, 10)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(fav_ids, vec!["fav-new", "fav-old"]);
        let plain_fav_order: i64 = db
            .connection
            .query_row(
                "SELECT favorite_order FROM clipboard_records WHERE id='plain'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(plain_fav_order, 0);
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clipboard_reorder_handles_pinned_favorites_filtered_views_and_gap_exhaustion() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut img1 = image_record("p1");
        img1.date = "2026-11-15T04:00:00Z".into();
        img1.is_pinned = true;
        img1.is_favorite = true;
        let mut txt2 = record("p2", "pinned text");
        txt2.date = "2026-11-15T03:00:00Z".into();
        txt2.is_pinned = true;
        let mut img3 = image_record("p3");
        img3.date = "2026-11-15T02:00:00Z".into();
        img3.is_pinned = true;
        img3.fingerprint = fingerprint("image", b"pinned-image-3");
        img3.image_path = Some(format!("origin/cc/{}.png", "cc".repeat(32)));
        let mut fav1 = record("f1", "favorite one");
        fav1.date = "2026-11-15T05:00:00Z".into();
        fav1.is_favorite = true;
        let mut fav2 = record("f2", "favorite two");
        fav2.date = "2026-11-15T04:00:00Z".into();
        fav2.is_favorite = true;
        let mut fav3 = record("f3", "favorite three");
        fav3.date = "2026-11-15T03:00:00Z".into();
        fav3.is_favorite = true;
        for item in [&img1, &txt2, &img3, &fav1, &fav2, &fav3] {
            db.clipboard_insert(item).unwrap();
        }

        // Validation rejections
        assert_eq!(
            db.clipboard_reorder(ClipboardReorderScope::Pinned, "p1", None, None)
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_reorder(ClipboardReorderScope::Pinned, "p1", Some("p1"), None)
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_reorder(ClipboardReorderScope::Pinned, "p1", Some("f1"), None)
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_reorder(ClipboardReorderScope::Favorites, "p1", Some("f1"), None)
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_reorder(ClipboardReorderScope::Pinned, "missing", Some("p1"), None)
                .unwrap_err(),
            "not_found"
        );

        // Filtered image-only reorder: move p1 after p3 (leaves p2 ordered before p3 and p1).
        db.clipboard_reorder(ClipboardReorderScope::Pinned, "p1", Some("p3"), None)
            .unwrap();
        let all_pinned: Vec<_> = db
            .clipboard_page("", false, None, 10)
            .unwrap()
            .records
            .into_iter()
            .filter(|r| r.is_pinned)
            .map(|r| r.id)
            .collect();
        assert_eq!(all_pinned, vec!["p2", "p3", "p1"]);

        // Move p1 to very top of pinned.
        db.clipboard_reorder(ClipboardReorderScope::Pinned, "p1", None, Some("p2"))
            .unwrap();
        let all_pinned: Vec<_> = db
            .clipboard_page("", false, None, 10)
            .unwrap()
            .records
            .into_iter()
            .filter(|r| r.is_pinned)
            .map(|r| r.id)
            .collect();
        assert_eq!(all_pinned, vec!["p1", "p2", "p3"]);

        // Reorder unpinned favorites independently from All view chronological order.
        db.clipboard_reorder(ClipboardReorderScope::Favorites, "f3", None, Some("f1"))
            .unwrap();
        db.clipboard_reorder(
            ClipboardReorderScope::Favorites,
            "f2",
            Some("f3"),
            Some("f1"),
        )
        .unwrap();
        // Repeated midpoint insertions beyond log2(1024) trigger transparent rebalance and keep order.
        for step in 0..20 {
            if step % 2 == 0 {
                db.clipboard_reorder(ClipboardReorderScope::Favorites, "f2", Some("f1"), None)
                    .unwrap();
            } else {
                db.clipboard_reorder(
                    ClipboardReorderScope::Favorites,
                    "f2",
                    Some("f3"),
                    Some("f1"),
                )
                .unwrap();
            }
        }
        // In Favorites view: pinned fav p1 first, then f3, f2, f1.
        let fav_ids: Vec<_> = db
            .clipboard_page("", true, None, 10)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(fav_ids, vec!["p1", "f3", "f2", "f1"]);

        // Paginating across pinned -> unpinned favorites boundary works seamlessly with cursor.
        let mut paginated = Vec::new();
        let mut cursor = None;
        for _ in 0..4 {
            let page = db.clipboard_page("", true, cursor.as_ref(), 1).unwrap();
            paginated.extend(page.records.into_iter().map(|r| r.id));
            if !page.has_more {
                break;
            }
            cursor = page.cursor;
        }
        assert_eq!(paginated, vec!["p1", "f3", "f2", "f1"]);

        // Promoting an unpinned favorite updates All order without breaking Favorites view order.
        db.clipboard_promote("f1").unwrap();
        let all_unpinned: Vec<_> = db
            .clipboard_page("", false, None, 10)
            .unwrap()
            .records
            .into_iter()
            .filter(|r| !r.is_pinned)
            .map(|r| r.id)
            .collect();
        assert_eq!(all_unpinned[0], "f1");
        let fav_ids_after_promote: Vec<_> = db
            .clipboard_page("", true, None, 10)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(fav_ids_after_promote, vec!["p1", "f3", "f2", "f1"]);

        // Unpinning a pinned+favorited record keeps it in Favorites with a valid rank.
        db.clipboard_update("p1", "pin").unwrap();
        let fav_after_unpin: Vec<_> = db
            .clipboard_page("", true, None, 10)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(fav_after_unpin.len(), 4);
        assert!(fav_after_unpin.contains(&"p1".into()));

        // Newly favorited pinned record gains a top favorite_order and lands first once unpinned.
        db.clipboard_update("p2", "favorite").unwrap();
        db.clipboard_update("p2", "pin").unwrap();
        let unpinned_p2_first: Vec<_> = db
            .clipboard_page("", true, None, 10)
            .unwrap()
            .records
            .into_iter()
            .filter(|r| !r.is_pinned)
            .map(|r| r.id)
            .collect();
        assert_eq!(unpinned_p2_first[0], "p2");
    }

    #[test]
    fn custom_bookmark_groups_enforce_limits_uniqueness_1to1_ownership_and_delete_modes() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        assert!(db.bookmark_groups().unwrap().is_empty());

        // Validation: invalid color, empty/whitespace name, duplicate trimmed case-insensitive name, duplicate color REJECTED.
        assert_eq!(
            db.bookmark_group_create("Work", "invalid_color")
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.bookmark_group_create("   ", "crimson").unwrap_err(),
            "bookmark_name_empty"
        );

        let g1 = db.bookmark_group_create("  Work ", "crimson").unwrap();
        assert_eq!(g1.name, "Work");
        assert_eq!(g1.color, "crimson");
        assert_eq!(
            db.bookmark_group_create("wOrK", "azure").unwrap_err(),
            "bookmark_name_duplicate"
        );
        assert_eq!(
            db.bookmark_group_create("Read", "crimson").unwrap_err(),
            "bookmark_color_duplicate"
        );

        // Unique colors allowed up to MAX_BOOKMARK_GROUPS (5).
        let g2 = db.bookmark_group_create("Read", "azure").unwrap();
        assert_eq!(g2.color, "azure");
        let g3 = db.bookmark_group_create("Code", "emerald").unwrap();
        let g4 = db.bookmark_group_create("Docs", "amber").unwrap();
        let _g5 = db.bookmark_group_create("Ops", "violet").unwrap();
        assert_eq!(db.bookmark_groups().unwrap().len(), 5);
        assert_eq!(
            db.bookmark_group_create("Sixth", "teal").unwrap_err(),
            "bookmark_limit_reached"
        );

        // Name length cap (24 Unicode chars) and update uniqueness checks (name + color).
        let long_name = "a".repeat(25);
        assert_eq!(
            db.bookmark_group_update(&g1.id, &long_name, "coral")
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.bookmark_group_update(&g2.id, "work", "teal")
                .unwrap_err(),
            "bookmark_name_duplicate"
        );
        assert_eq!(
            db.bookmark_group_update(&g2.id, "Reading", "crimson")
                .unwrap_err(),
            "bookmark_color_duplicate"
        );
        // Keeping own color on update succeeds.
        let kept_color = db
            .bookmark_group_update(&g2.id, "Reading", "azure")
            .unwrap();
        assert_eq!(kept_color.name, "Reading");
        assert_eq!(kept_color.color, "azure");
        let updated_g2 = db
            .bookmark_group_update(&g2.id, "Reading", "brown")
            .unwrap();
        assert_eq!(updated_g2.name, "Reading");
        assert_eq!(updated_g2.color, "brown");

        // Multi-tag ownership (up to MAX_RECORD_BOOKMARKS = 3), insertion order preservation, and independent per-group ordering.
        let mut r1 = record("r1", "one");
        r1.date = "2026-12-01T10:03:00Z".into();
        let mut r2 = record("r2", "two");
        r2.date = "2026-12-01T10:02:00Z".into();
        let mut r3 = record("r3", "three");
        r3.date = "2026-12-01T10:01:00Z".into();
        r3.is_pinned = true;
        for r in [&r1, &r2, &r3] {
            db.clipboard_insert(r).unwrap();
        }

        // Cap at 3 tags per record.
        assert_eq!(
            db.clipboard_set_bookmarks("r1", &[g1.id.clone(), g2.id.clone(), g3.id.clone(), g4.id])
                .unwrap_err(),
            "bookmark_record_limit_reached"
        );

        db.clipboard_set_bookmarks("r1", &[g1.id.clone(), g2.id.clone(), g3.id.clone()])
            .unwrap();
        db.clipboard_set_bookmarks("r2", &[g1.id.clone(), g2.id.clone()])
            .unwrap();
        db.clipboard_set_bookmarks("r3", std::slice::from_ref(&g2.id))
            .unwrap();
        assert_eq!(db.bookmark_group_record_count(&g1.id).unwrap(), 2);
        assert_eq!(db.bookmark_group_record_count(&g2.id).unwrap(), 3);
        assert_eq!(db.bookmark_group_record_count(&g3.id).unwrap(), 1);

        let r1_detail = db.clipboard_detail("r1").unwrap();
        assert_eq!(
            r1_detail.bookmark_ids,
            vec![g1.id.clone(), g2.id.clone(), g3.id.clone()]
        );
        assert_eq!(r1_detail.bookmark_id.as_deref(), Some(g3.id.as_str()));

        // Reordering r1 & r2 inside g1 must NOT affect their order inside g2.
        let group_ids = |db: &HistoryDatabase, gid: &str| -> Vec<String> {
            db.clipboard_page_with_bookmark(
                "",
                false,
                Some(gid),
                None,
                None,
                10,
                ClipboardSearchOptions::default(),
            )
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect()
        };
        assert_eq!(group_ids(&db, &g1.id), vec!["r2", "r1"]);
        assert_eq!(group_ids(&db, &g2.id), vec!["r3", "r2", "r1"]);
        db.clipboard_reorder_in_bookmark(
            ClipboardReorderScope::Favorites,
            "r1",
            None,
            Some("r2"),
            Some(&g1.id),
        )
        .unwrap();
        assert_eq!(group_ids(&db, &g1.id), vec!["r1", "r2"]);
        assert_eq!(group_ids(&db, &g2.id), vec!["r3", "r2", "r1"]);

        // Reordering an existing tag to the end updates added_at order.
        db.clipboard_set_bookmarks("r1", &[g2.id.clone(), g3.id.clone(), g1.id.clone()])
            .unwrap();
        let r1_reordered = db.clipboard_detail("r1").unwrap();
        assert_eq!(
            r1_reordered.bookmark_ids,
            vec![g2.id.clone(), g3.id.clone(), g1.id.clone()]
        );
        assert_eq!(r1_reordered.bookmark_id.as_deref(), Some(g1.id.as_str()));

        // Delete g1 with delete_records=false -> removes g1 only; shared r1/r2 keep remaining tags & is_favorite=true.
        db.bookmark_group_delete(&g1.id, false, None).unwrap();
        let r2_after = db.clipboard_detail("r2").unwrap();
        assert_eq!(r2_after.bookmark_ids, vec![g2.id.clone()]);
        assert_eq!(r2_after.bookmark_id.as_deref(), Some(g2.id.as_str()));
        assert!(r2_after.is_favorite);
        let r1_after = db.clipboard_detail("r1").unwrap();
        assert_eq!(r1_after.bookmark_ids, vec![g2.id.clone(), g3.id.clone()]);
        assert_eq!(r1_after.bookmark_id.as_deref(), Some(g3.id.as_str()));
        assert!(r1_after.is_favorite);
        assert_eq!(db.clipboard_total_records, 3);

        // Delete g3 (single remaining owner after deleting g2) cleanly clears is_favorite on r2.
        let (_removed, _had_files, detail_deleted, _links) =
            db.bookmark_group_delete(&g2.id, true, Some("r1")).unwrap();
        assert!(detail_deleted);
        assert_eq!(db.clipboard_total_records, 0);
    }

    #[test]
    fn migrate_v26_to_v27_backfills_record_bookmarks_and_preserves_order() {
        let root = std::env::temp_dir().join(format!("nami_mig_v27_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let db_path = root.join("v26.sqlite3");
        {
            let mut db = HistoryDatabase::open(&db_path).unwrap();
            let g1 = db.bookmark_group_create("Work", "azure").unwrap();
            let mut r1 = record("r1", "legacy bookmarked");
            r1.date = "2026-12-01T10:00:00Z".into();
            db.clipboard_insert(&r1).unwrap();
            db.clipboard_set_bookmark("r1", Some(&g1.id)).unwrap();
            db.connection
                .execute_batch(
                    "DROP TABLE IF EXISTS clipboard_record_bookmarks;
                     PRAGMA user_version = 26;",
                )
                .unwrap();
        }
        let upgraded = HistoryDatabase::open(&db_path).unwrap();
        let detail = upgraded.clipboard_detail("r1").unwrap();
        let groups = upgraded.bookmark_groups().unwrap();
        assert_eq!(detail.bookmark_ids, vec![groups[0].id.clone()]);
        assert_eq!(detail.bookmark_id.as_deref(), Some(groups[0].id.as_str()));
        drop(upgraded);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn per_tag_unpinned_keyset_query_uses_group_order_index_without_temp_btree() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let g1 = db.bookmark_group_create("Work", "azure").unwrap();
        for i in 0..5 {
            let r = record(&format!("r-{i}"), &format!("item {i}"));
            db.clipboard_insert(&r).unwrap();
            db.clipboard_set_bookmark(&r.id, Some(&g1.id)).unwrap();
        }
        KEYSET_SQL.set(Some(String::new()));
        let _ = db
            .clipboard_page_with_bookmark(
                "",
                false,
                Some(&g1.id),
                None,
                None,
                10,
                ClipboardSearchOptions::default(),
            )
            .unwrap();
        let sql = KEYSET_SQL.take().unwrap();
        assert!(sql.contains("clipboard_record_bookmarks bm"));
        let mut stmt = db
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let plan: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let joined = plan.join(" | ");
        assert!(
            joined.contains("clipboard_record_bookmarks_by_group_order"),
            "expected group order index in query plan, got: {joined}"
        );
        assert!(
            !joined.contains("TEMP B-TREE"),
            "unexpected temp b-tree in query plan: {joined}"
        );
    }

    #[test]
    fn migration_v17_to_v18_keeps_bookmark_groups_empty_by_default() {
        let root = std::env::temp_dir().join(format!("nami_mig_v18_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        // Case A: legacy DB with is_favorite = 1 upgrades with 0 bookmark groups (user adds bookmarks manually).
        let with_favs = root.join("with_favs.sqlite3");
        {
            let mut db = HistoryDatabase::open(&with_favs).unwrap();
            let mut fav = record("legacy-fav", "legacy favorite");
            fav.is_favorite = true;
            let plain = record("legacy-plain", "legacy plain");
            db.clipboard_insert(&fav).unwrap();
            db.clipboard_insert(&plain).unwrap();
            db.connection
                .execute_batch(
                    "DROP INDEX IF EXISTS clipboard_bookmark_order;
                     DROP TABLE IF EXISTS bookmark_groups;
                     ALTER TABLE clipboard_records DROP COLUMN bookmark_id;
                     UPDATE clipboard_records SET is_favorite=1 WHERE id='legacy-fav';
                     PRAGMA user_version=17;",
                )
                .unwrap();
        }
        let upgraded = HistoryDatabase::open(&with_favs).unwrap();
        assert!(upgraded.bookmark_groups().unwrap().is_empty());
        let legacy_fav = upgraded.clipboard_detail("legacy-fav").unwrap();
        assert_eq!(legacy_fav.bookmark_id, None);
        assert_eq!(
            upgraded
                .clipboard_detail("legacy-plain")
                .unwrap()
                .bookmark_id,
            None
        );
        drop(upgraded);

        // Case B: legacy DB with 0 is_favorite records also migrates with 0 groups.
        let no_favs = root.join("no_favs.sqlite3");
        {
            let mut db = HistoryDatabase::open(&no_favs).unwrap();
            db.clipboard_insert(&record("plain-only", "plain")).unwrap();
            db.connection
                .execute_batch(
                    "DROP INDEX IF EXISTS clipboard_bookmark_order;
                     DROP TABLE IF EXISTS bookmark_groups;
                     ALTER TABLE clipboard_records DROP COLUMN bookmark_id;
                     PRAGMA user_version=17;",
                )
                .unwrap();
        }
        let upgraded_empty = HistoryDatabase::open(&no_favs).unwrap();
        assert!(upgraded_empty.bookmark_groups().unwrap().is_empty());
        drop(upgraded_empty);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn migrates_legacy_olive_and_indigo_bookmark_colors_on_open() {
        let root = std::env::temp_dir().join(format!("nami_bm_color_mig_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("legacy_colors.sqlite3");

        {
            let db = HistoryDatabase::open(&path).unwrap();
            db.connection
                .execute_batch(
                    "INSERT INTO bookmark_groups(id, name, color, position, created_at) VALUES
                     ('g-olive', 'GreenTag', 'olive', 0, 1),
                     ('g-indigo', 'BlueTag', 'indigo', 1, 2),
                     ('g-brown', 'BrownTag', 'brown', 2, 3),
                     ('g-slate', 'GrayTag', 'slate', 3, 4);
                     PRAGMA user_version=26;",
                )
                .unwrap();
        }

        let mut reopened = HistoryDatabase::open(&path).unwrap();
        let groups = reopened.bookmark_groups().unwrap();
        assert_eq!(groups.len(), 4);
        assert_eq!(groups[0].color, "emerald");
        assert_eq!(groups[1].color, "azure");
        assert_eq!(groups[2].color, "brown");
        assert_eq!(groups[3].color, "slate");

        // Legacy colors cannot be used for new bookmark groups; new brown/slate are valid.
        assert_eq!(
            reopened
                .bookmark_group_create("OldOlive", "olive")
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            reopened
                .bookmark_group_create("OldIndigo", "indigo")
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            reopened
                .bookmark_group_create("NewBrown", "coral")
                .unwrap()
                .color,
            "coral"
        );
        // Free a slot (cap is MAX_BOOKMARK_GROUPS = 5) so we can also verify creating a slate group.
        reopened
            .bookmark_group_delete("g-brown", false, None)
            .unwrap();
        reopened
            .bookmark_group_delete("g-slate", false, None)
            .unwrap();
        assert_eq!(
            reopened
                .bookmark_group_create("NewSlate", "slate")
                .unwrap()
                .color,
            "slate"
        );

        drop(reopened);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn storage_breakdown_conserves_totals_across_overview_detailed_and_status_views() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let g1 = db.bookmark_group_create("Work", "azure").unwrap();

        db.clipboard_insert(&record("plain-1", "hello world"))
            .unwrap();
        db.clipboard_insert(&record("link-1", "https://example.com/docs"))
            .unwrap();
        db.clipboard_insert(&record("email-1", "team@example.com"))
            .unwrap();
        db.clipboard_insert(&record("color-1", "#138af2")).unwrap();

        let mut img_ord = image_record("img-ord");
        img_ord.image_path = Some("origin/aa/ord.png".into());
        db.clipboard_insert(&img_ord).unwrap();

        let mut img_pin = image_record("img-pin");
        img_pin.image_path = Some("origin/bb/pin.png".into());
        img_pin.fingerprint = crate::clipboard::fingerprint("image", b"pinned-img");
        db.clipboard_insert(&img_pin).unwrap();

        let sample_file = std::env::temp_dir().join("nami-storage-breakdown-sample.txt");
        let files_json =
            serde_json::to_string(&vec![sample_file.to_string_lossy().into_owned()]).unwrap();
        let mut files = record("files-1", &files_json);
        files.kind = "files".into();
        files.fingerprint = crate::clipboard::fingerprint("files", files.text.as_bytes());
        db.clipboard_insert(&files).unwrap();

        // Mark link-1 bookmarked, email-1 pinned+bookmarked (must count under Pinned only in status), img-pin pinned.
        db.clipboard_set_bookmark("link-1", Some(&g1.id)).unwrap();
        db.clipboard_set_bookmark("email-1", Some(&g1.id)).unwrap();
        db.clipboard_update("email-1", "pin").unwrap();
        db.clipboard_update("img-pin", "pin").unwrap();

        let b = db.clipboard_storage_breakdown().unwrap();
        assert_eq!(b.text.count, 4);
        assert_eq!(b.image.count, 2);
        assert_eq!(b.files.count, 1);

        // Detailed text subtypes strictly sum to Text.
        assert_eq!(b.detailed.plain_text.count, 1);
        assert_eq!(b.detailed.link.count, 1);
        assert_eq!(b.detailed.email.count, 1);
        assert_eq!(b.detailed.color.count, 1);
        assert_eq!(
            b.detailed.plain_text.bytes
                + b.detailed.link.bytes
                + b.detailed.email.bytes
                + b.detailed.color.bytes,
            b.text.bytes
        );

        // Status buckets reflect true per-status counts (email-1 is both pinned & bookmarked -> counted in both + tracked in pinned_bookmarked).
        assert_eq!(b.status.ordinary.count, 4); // plain-1, color-1, img-ord, files-1
        assert_eq!(b.status.bookmarked.count, 2); // link-1, email-1
        assert_eq!(b.status.pinned.count, 2); // email-1, img-pin
        assert_eq!(b.status.pinned_bookmarked.count, 1); // email-1
        assert_eq!(
            b.status.ordinary.count + b.status.bookmarked.count + b.status.pinned.count
                - b.status.pinned_bookmarked.count,
            b.text.count + b.image.count + b.files.count
        );
        assert_eq!(
            b.status.ordinary.bytes + b.status.bookmarked.bytes + b.status.pinned.bytes
                - b.status.pinned_bookmarked.bytes,
            b.total_bytes()
        );

        let image_buckets = db.referenced_image_status_buckets().unwrap();
        assert_eq!(
            image_buckets.get("origin/aa/ord.png"),
            Some(&StorageStatusBucket::Ordinary)
        );
        assert_eq!(
            image_buckets.get("origin/bb/pin.png"),
            Some(&StorageStatusBucket::Pinned)
        );
    }

    #[test]
    fn storage_cleanup_targets_enforce_protection_bookmark_group_preservation_and_tokens() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let g_work = db.bookmark_group_create("Work", "azure").unwrap();
        let g_empty = db.bookmark_group_create("Empty", "slate").unwrap();

        db.clipboard_insert(&record("t-ord", "ordinary text"))
            .unwrap();
        db.clipboard_insert(&record("t-pin", "pinned text"))
            .unwrap();
        db.clipboard_insert(&record("l-ord", "https://ordinary.example"))
            .unwrap();
        db.clipboard_insert(&record("l-bm", "https://work.example"))
            .unwrap();
        db.clipboard_insert(&record("l-bm-pin", "https://pinned-work.example"))
            .unwrap();

        db.clipboard_update("t-pin", "pin").unwrap();
        db.clipboard_set_bookmark("l-bm", Some(&g_work.id)).unwrap();
        db.clipboard_set_bookmark("l-bm-pin", Some(&g_work.id))
            .unwrap();
        db.clipboard_update("l-bm-pin", "pin").unwrap();

        // 1. Link preview splits ordinary (1) vs protected (2).
        let link_preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Link, None)
            .unwrap();
        assert_eq!(link_preview.count, 1);
        assert_eq!(link_preview.protected_count, 2);

        // Content-type cleanup always protects pinned & bookmarked items when include_protected=false.
        let link_out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Link,
                false,
                false,
                None,
                &link_preview.token,
                None,
            )
            .unwrap();
        assert_eq!((link_out.removed, link_out.deleted_groups), (1, 0));
        assert!(db.clipboard_record("l-ord").is_err());
        assert!(db.clipboard_record("l-bm").is_ok());
        assert!(db.clipboard_record("l-bm-pin").is_ok());

        // Reusing stale token must fail with clipboard_cleanup_changed.
        assert_eq!(
            db.storage_cleanup_apply(
                StorageCleanupTarget::Link,
                false,
                false,
                None,
                &link_preview.token,
                None,
            )
            .err()
            .as_deref(),
            Some("clipboard_cleanup_changed")
        );

        // 2. Bookmarks preview lists all bookmark groups (including empty) with true total counts (including pinned items).
        let bm_preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Bookmarks, None)
            .unwrap();
        assert_eq!(bm_preview.count, 2);
        let buckets = bm_preview.bookmarks.as_ref().unwrap();
        assert_eq!(buckets.len(), 2);
        assert_eq!(buckets[0].id.as_deref(), Some(g_work.id.as_str()));
        assert_eq!(buckets[0].count, 2);
        assert_eq!(buckets[1].id.as_deref(), Some(g_empty.id.as_str()));
        assert_eq!(buckets[1].count, 0);

        // Clearing selected bookmark with delete_groups=false deletes all records in that group (including pinned l-bm-pin) while keeping bookmark_groups.
        let bm_out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Bookmarks,
                false,
                false,
                Some(&[Some(g_work.id)]),
                &bm_preview.token,
                None,
            )
            .unwrap();
        assert_eq!((bm_out.removed, bm_out.deleted_groups), (2, 0));
        assert!(db.clipboard_record("l-bm").is_err());
        assert!(db.clipboard_record("l-bm-pin").is_err());
        assert_eq!(db.bookmark_groups().unwrap().len(), 2);

        // Clearing empty bookmark group with delete_groups=true removes the group itself cleanly.
        let bm_preview_empty = db
            .storage_cleanup_preview(StorageCleanupTarget::Bookmarks, None)
            .unwrap();
        let empty_out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Bookmarks,
                true,
                false,
                Some(&[Some(g_empty.id)]),
                &bm_preview_empty.token,
                None,
            )
            .unwrap();
        assert_eq!((empty_out.removed, empty_out.deleted_groups), (0, 1));
        assert_eq!(db.bookmark_groups().unwrap().len(), 1);

        // 3. All target deletes every remaining record (pinned + ordinary) and optionally deletes remaining bookmark groups.
        let all_preview = db
            .storage_cleanup_preview(StorageCleanupTarget::All, None)
            .unwrap();
        assert_eq!(all_preview.count, 2); // t-ord + t-pin
        assert_eq!(all_preview.bookmarks.as_ref().unwrap().len(), 1);
        let all_out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::All,
                true,
                false,
                None,
                &all_preview.token,
                None,
            )
            .unwrap();
        assert_eq!((all_out.removed, all_out.deleted_groups), (2, 1));
        assert!(db.clipboard_record("t-pin").is_err());
        assert!(db.clipboard_record("t-ord").is_err());
        assert!(db.bookmark_groups().unwrap().is_empty());
    }

    #[test]
    fn storage_cleanup_ordinary_and_content_targets_support_include_protected_while_preserving_groups(
    ) {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let group = db.bookmark_group_create("Work", "azure").unwrap();

        let file_payload = |name: &str| {
            serde_json::to_string(&vec![std::env::temp_dir()
                .join(name)
                .to_string_lossy()
                .into_owned()])
            .unwrap()
        };
        let mut text_ord = record("text-ord", "ordinary text");
        text_ord.kind = "text".into();
        let mut text_pin = record("text-pin", "pinned text");
        text_pin.kind = "text".into();
        let mut file_ord = record("file-ord", &file_payload("ord.txt"));
        file_ord.kind = "files".into();
        let mut file_bm = record("file-bm", &file_payload("bm.txt"));
        file_bm.kind = "files".into();
        let mut file_pin = record("file-pin", &file_payload("pin.txt"));
        file_pin.kind = "files".into();

        db.clipboard_insert(&text_ord).unwrap();
        db.clipboard_insert(&text_pin).unwrap();
        db.clipboard_insert(&file_ord).unwrap();
        db.clipboard_insert(&file_bm).unwrap();
        db.clipboard_insert(&file_pin).unwrap();

        db.clipboard_update("text-pin", "pin").unwrap();
        db.clipboard_set_bookmark("file-bm", Some(&group.id))
            .unwrap();
        db.clipboard_update("file-pin", "pin").unwrap();

        // Ordinary preview splits ordinary (2) vs protected (3).
        let ord_preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Ordinary, None)
            .unwrap();
        assert_eq!(ord_preview.count, 2);
        assert_eq!(ord_preview.protected_count, 3);
        assert!(ord_preview.bytes > 0);
        assert!(ord_preview.protected_bytes > 0);

        // Include-protected cleanup on Files deletes ordinary + pinned + bookmarked files only, keeping text and bookmark_groups.
        let files_preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Files, None)
            .unwrap();
        assert_eq!(files_preview.count, 1);
        assert_eq!(files_preview.protected_count, 2);
        let files_out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Files,
                false,
                true,
                None,
                &files_preview.token,
                None,
            )
            .unwrap();
        assert_eq!((files_out.removed, files_out.deleted_groups), (3, 0));
        assert!(db.clipboard_record("file-ord").is_err());
        assert!(db.clipboard_record("file-bm").is_err());
        assert!(db.clipboard_record("file-pin").is_err());
        assert!(db.clipboard_record("text-ord").is_ok());
        assert!(db.clipboard_record("text-pin").is_ok());
        assert_eq!(db.bookmark_groups().unwrap().len(), 1);

        // Ordinary apply with include_protected=false only deletes text-ord and keeps text-pin.
        let ord_preview_2 = db
            .storage_cleanup_preview(StorageCleanupTarget::Ordinary, None)
            .unwrap();
        assert_eq!((ord_preview_2.count, ord_preview_2.protected_count), (1, 1));
        let ord_keep_out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Ordinary,
                false,
                false,
                None,
                &ord_preview_2.token,
                None,
            )
            .unwrap();
        assert_eq!((ord_keep_out.removed, ord_keep_out.deleted_groups), (1, 0));
        assert!(db.clipboard_record("text-ord").is_err());
        assert!(db.clipboard_record("text-pin").is_ok());

        // Ordinary apply when only protected records remain (count=0, protected_count=1) deletes text-pin when include_protected=true while keeping bookmark_groups.
        let ord_preview_3 = db
            .storage_cleanup_preview(StorageCleanupTarget::Ordinary, None)
            .unwrap();
        assert_eq!((ord_preview_3.count, ord_preview_3.protected_count), (0, 1));
        assert_eq!(ord_preview_3.bytes, 0);
        assert!(ord_preview_3.protected_bytes > 0);
        let ord_all_out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Ordinary,
                false,
                true,
                None,
                &ord_preview_3.token,
                None,
            )
            .unwrap();
        assert_eq!((ord_all_out.removed, ord_all_out.deleted_groups), (1, 0));
        assert!(db.clipboard_record("text-pin").is_err());
        assert_eq!(db.bookmark_groups().unwrap().len(), 1);
    }

    #[test]
    fn padded_external_search_survives_upgrade_and_edit() {
        let root = std::env::temp_dir().join(format!("nami-pad-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&path).unwrap();
        db.clipboard_insert(&record("old", "old text")).unwrap();
        if has_column(&db.connection, "clipboard_contents", "padded_folded").unwrap() {
            db.connection
                .execute_batch("ALTER TABLE clipboard_contents DROP COLUMN padded_folded")
                .unwrap();
        }
        db.connection
            .pragma_update(None, "user_version", 24)
            .unwrap();
        drop(db);
        let mut db = HistoryDatabase::open(&path).unwrap();
        assert_eq!(db.clipboard_record("old").unwrap().text, "old text");
        let text = format!("{}İΣ Hello  world{}", " ".repeat(120_000), " ".repeat(3000));
        db.clipboard_insert(&record("pad", &text)).unwrap();
        let check = |db: &HistoryDatabase| {
            assert_eq!(db.clipboard_record("pad").unwrap().text, text);
            for (query, mode, expected) in [
                ("Hello  world", ClipboardSearchMode::Exact, 1),
                ("Hello world", ClipboardSearchMode::Exact, 0),
                ("İΣ", ClipboardSearchMode::Exact, 1),
                ("H w", ClipboardSearchMode::Fuzzy, 1),
                (
                    r"^ +i\x{307}ς hello  world {3000}$",
                    ClipboardSearchMode::Regex,
                    1,
                ),
                (r"^i", ClipboardSearchMode::Regex, 0),
            ] {
                let result = db
                    .clipboard_page_with_search(
                        query,
                        false,
                        None,
                        None,
                        10,
                        ClipboardSearchOptions {
                            mode,
                            ..Default::default()
                        },
                    )
                    .unwrap();
                assert_eq!(result.total_records, expected, "{query}");
            }
            let indexed: i64 = db.connection.query_row("SELECT octet_length(search_folded) FROM clipboard_contents c JOIN clipboard_records r USING(sequence) WHERE r.id='pad'", [], |r| r.get(0)).unwrap();
            assert!(indexed < 64, "indexed {indexed} bytes");
            assert!(db.clipboard_storage_bytes().unwrap() >= (text.len() * 2) as u64);
            db.quick_check().unwrap();
        };
        check(&db);
        db.clipboard_edit("pad", "", Some("small")).unwrap();
        db.clipboard_edit("pad", "", Some(&text)).unwrap();
        check(&db);
        db.clipboard_update("pad", "delete").unwrap();
        assert_eq!(
            db.clipboard_page("hello", false, None, 10)
                .unwrap()
                .total_records,
            0
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn large_search_projection_roundtrips_edit_and_exact_counts() {
        let root = std::env::temp_dir().join(format!("nami-search-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&path).unwrap();
        let exact = ClipboardSearchOptions {
            mode: ClipboardSearchMode::Exact,
            ..Default::default()
        };
        let text = format!("{}İΣ ΟΣ aBcD 海浪尾", "abc ".repeat(32_000));
        db.clipboard_insert(&record("large", &text)).unwrap();
        db.clipboard_edit("large", "ABCD", None).unwrap();
        db.clipboard_insert(&record("near", "abc and bcd")).unwrap();
        let reader = HistoryDatabase::open_read_only(&path).unwrap();
        let count = |q| {
            reader
                .clipboard_page_with_search(q, false, None, None, 1, exact)
                .unwrap()
                .total_records
        };
        for q in ["ABCD", "海浪", "浪", "海浪尾", "i\u{307}ς", "ος"] {
            assert_eq!(count(q), 1, "{q}");
        }
        assert_eq!(reader.clipboard_record("large").unwrap().text, text);
        let replacement = format!("{}newtail", "lower ".repeat(20_000));
        db.clipboard_edit("large", "", Some(&replacement)).unwrap();
        assert_eq!(count("abcd"), 0);
        assert_eq!(count("newtail"), 1);
        db.clipboard_update("large", "delete").unwrap();
        assert_eq!(count("newtail"), 0);
        drop(reader);
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn large_text_meta_and_edit_skip_redundant_blob_rehydration() {
        let root =
            std::env::temp_dir().join(format!("nami_p1_meta_skip_blob_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let db_path = root.join("nami.sqlite3");
        let mut db = HistoryDatabase::open(&db_path).unwrap();
        let large = "a".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 4096);
        let rec = record("big-1", &large);
        let prepared = prepare_external_blobs(db.blob_root(), &rec.text, None).unwrap();
        let blob_rel = prepared.text_blob_path.clone().unwrap();
        let meta = db
            .clipboard_insert_capture_meta_prepared(&rec, None, None, None, Some(&prepared))
            .unwrap();
        assert_eq!(meta.id, "big-1");
        assert_eq!(meta.kind, "text");

        // Remove the external blob on disk to prove metadata reads, pin, favorite, and
        // different-length edits never touch the external blob file.
        let blob_file = db.blob_root().unwrap().join(&blob_rel);
        assert!(blob_file.exists());
        std::fs::remove_file(&blob_file).unwrap();

        let fetched_meta = db.clipboard_record_meta("big-1").unwrap();
        assert!(!fetched_meta.is_pinned);
        assert!(!fetched_meta.is_favorite);
        db.clipboard_update("big-1", "pin").unwrap();
        db.clipboard_update("big-1", "favorite").unwrap();
        let updated_meta = db.clipboard_record_meta("big-1").unwrap();
        assert!(updated_meta.is_pinned);
        assert!(updated_meta.is_favorite);

        // Editing to a shorter inline text skips hydrating the missing old blob and reports it unreferenced.
        let edit = db
            .clipboard_edit_with_outcome("big-1", "Note", Some("short replacement"))
            .unwrap();
        assert!(edit.text_changed);
        assert_eq!(edit.unreferenced_blobs, vec![blob_rel]);
        assert_eq!(
            db.clipboard_record("big-1").unwrap().text,
            "short replacement"
        );

        // Deleting a large record whose blob is already absent still succeeds via metadata path
        // and reports the unreferenced blob path accurately; deleting a non-pinned record keeps
        // existing pinned shortcut keys intact.
        let large_del = "d".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 2048);
        let rec_del = record("big-del", &large_del);
        let prepared_del = prepare_external_blobs(db.blob_root(), &rec_del.text, None).unwrap();
        let del_blob_rel = prepared_del.text_blob_path.clone().unwrap();
        db.clipboard_insert_capture_meta_prepared(&rec_del, None, None, None, Some(&prepared_del))
            .unwrap();
        std::fs::remove_file(db.blob_root().unwrap().join(&del_blob_rel)).unwrap();
        let meta_del = db.clipboard_record_meta("big-del").unwrap();
        assert_eq!(meta_del.kind, "text");
        assert_eq!(meta_del.text_subtype, None);
        let candidate_blobs = db.clipboard_record_blobs("big-del").unwrap();
        db.clipboard_update("big-del", "delete").unwrap();
        let unref = db.filter_unreferenced_blobs(candidate_blobs).unwrap();
        assert_eq!(unref, vec![del_blob_rel]);

        // Verify rollback cleanup removes freshly created blobs while preserving pre-existing deduped blobs.
        let large_b = "b".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 4096);
        let prepared_new = prepare_external_blobs(db.blob_root(), &large_b, None).unwrap();
        let rel_b = prepared_new.text_blob_path.clone().unwrap();
        let path_b = db.blob_root().unwrap().join(&rel_b);
        assert!(prepared_new.text_blob_created);
        assert!(path_b.is_file());
        prepared_new.cleanup_created(db.blob_root());
        assert!(!path_b.exists());

        // Pre-existing blob must NOT be deleted when a second caller rolls back.
        let existing_prep = prepare_external_blobs(db.blob_root(), &large_b, None).unwrap();
        assert!(existing_prep.text_blob_created);
        let dup_prep = prepare_external_blobs(db.blob_root(), &large_b, None).unwrap();
        assert!(!dup_prep.text_blob_created);
        dup_prep.cleanup_created(db.blob_root());
        assert!(path_b.is_file());

        // Internal insert failure AFTER blob preparation (missing ocr_source_id) cleans up newly created blobs.
        let large_c = "c".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 4096);
        let rec_c = record("bad-ocr", &large_c);
        let expected_hash = crate::clipboard::fingerprint("blob", large_c.as_bytes());
        let expected_path_c = db
            .blob_root()
            .unwrap()
            .join(&expected_hash[..2])
            .join(format!("{expected_hash}.blob"));
        assert!(db
            .insert_clipboard_record_meta(
                &rec_c,
                None,
                None,
                None,
                true,
                false,
                Some("nonexistent-ocr-source"),
                None,
            )
            .is_err());
        assert!(!expected_path_c.exists());

        drop(db);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn migrate_v19_streams_multiple_large_batches_without_missing_rows() {
        let root = std::env::temp_dir().join(format!(
            "nami_p2_migrate_v19_batches_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let db_path = root.join("nami.sqlite3");
        {
            let mut db = HistoryDatabase::open(&db_path).unwrap();
            let blob_root = db.blob_root().unwrap().to_path_buf();
            // Insert 20 rows (> batch limit 16) then downgrade schema back to v18 with inline text.
            for i in 0..20 {
                let text = format!(
                    "batch-row-{i:02}-{}",
                    "x".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 128)
                );
                db.clipboard_insert(&record(&format!("m-{i:02}"), &text))
                    .unwrap();
            }
            // Re-inline all text rows and drop v19 columns to simulate a real v18 database.
            let rows: Vec<(i64, String)> = {
                let mut stmt = db
                    .connection
                    .prepare("SELECT sequence, text_blob_path FROM clipboard_contents WHERE text_blob_path IS NOT NULL")
                    .unwrap();
                stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            };
            assert_eq!(rows.len(), 20);
            for (seq, rel) in rows {
                let bytes = crate::clipboard::read_blob(&blob_root, &rel, MAX_TEXT_BYTES).unwrap();
                let full = String::from_utf8(bytes).unwrap();
                db.connection
                    .execute(
                        "UPDATE clipboard_contents SET text=?2, text_blob_path=NULL, text_blob_bytes=0 WHERE sequence=?1",
                        params![seq, full],
                    )
                    .unwrap();
            }
            let _ = std::fs::remove_dir_all(&blob_root);
            db.connection
                .pragma_update(None, "user_version", 18)
                .unwrap();
        }

        let reopened = HistoryDatabase::open(&db_path).unwrap();
        let externalized: i64 = reopened
            .connection
            .query_row(
                "SELECT count(*) FROM clipboard_contents WHERE text_blob_path IS NOT NULL AND text = ''",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(externalized, 20);
        for i in 0..20 {
            let rec = reopened.clipboard_record(&format!("m-{i:02}")).unwrap();
            assert!(rec.text.starts_with(&format!("batch-row-{i:02}-")));
        }

        drop(reopened);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mixed_search_includes_pinned_rows() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let mut pinned = record("pin-1", "alpha needle target");
        pinned.is_pinned = true;
        db.clipboard_insert(&pinned).unwrap();
        db.clipboard_insert(&record("ord-1", "beta needle target"))
            .unwrap();

        let page = db
            .clipboard_page_with_search(
                "needle",
                false,
                None,
                None,
                50,
                ClipboardSearchOptions {
                    mode: ClipboardSearchMode::Mixed,
                    ..Default::default()
                },
            )
            .unwrap();
        let ids: Vec<&str> = page.records.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["pin-1", "ord-1"]);
        assert_eq!(page.total_records, 2);
    }

    #[test]
    fn cleanup_collects_deleted_links_up_to_limit_and_marks_overflow() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for i in 0..3 {
            let rec = record(
                &format!("link-small-{i}"),
                &format!("https://example.com/{i}"),
            );
            db.clipboard_insert(&rec).unwrap();
        }
        let preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Link, None)
            .unwrap();
        let out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Link,
                false,
                false,
                None,
                &preview.token,
                None,
            )
            .unwrap();
        assert_eq!(out.removed, 3);
        assert!(!out.removed_links_overflowed);
        assert_eq!(out.removed_links.len(), 3);

        for i in 0..=MAX_DELETED_LINKS {
            let rec = record(
                &format!("link-many-{i}"),
                &format!("https://example.org/{i}"),
            );
            db.clipboard_insert(&rec).unwrap();
        }
        let overflow_preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Link, None)
            .unwrap();
        let overflow_out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Link,
                false,
                false,
                None,
                &overflow_preview.token,
                None,
            )
            .unwrap();
        assert_eq!(overflow_out.removed, MAX_DELETED_LINKS + 1);
        assert!(overflow_out.removed_links_overflowed);
        assert!(overflow_out.removed_links.is_empty());
    }

    #[test]
    fn deleted_link_regression_collects_unicode_links_for_cleanup_and_bookmark_deletion() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let group = db.bookmark_group_create("Links", "crimson").unwrap();
        let prefix = "https://example.com/";
        let url = format!("{prefix}{}", "界".repeat(4096 - prefix.len()));
        assert_eq!(url.encode_utf16().count(), 4096);
        assert!(url.len() > 4096);
        db.clipboard_insert(&record("cleanup", &url)).unwrap();
        let preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Link, None)
            .unwrap();
        let out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Link,
                false,
                false,
                None,
                &preview.token,
                None,
            )
            .unwrap();
        assert_eq!(out.removed, 1);
        assert_eq!(out.removed_links.len(), 1);
        assert!(out.removed_links[0] == url);

        db.clipboard_insert(&record("bookmark", &url)).unwrap();
        db.clipboard_set_bookmark("bookmark", Some(&group.id))
            .unwrap();
        let (removed, _, _, links) = db.bookmark_group_delete(&group.id, true, None).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(links.len(), 1);
        assert!(links[0] == url);
    }

    #[test]
    fn deleting_more_than_64_links_still_targets_their_own_cache_entries() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        for i in 0..65 {
            db.clipboard_insert(&record(
                &format!("link-{i}"),
                &format!("https://example.net/{i}"),
            ))
            .unwrap();
        }
        let preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Link, None)
            .unwrap();
        let out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Link,
                false,
                false,
                None,
                &preview.token,
                None,
            )
            .unwrap();
        assert_eq!(out.removed, 65);
        assert_eq!(out.removed_links.len(), 65);
        assert!(!out.removed_links_overflowed);
    }

    #[test]
    fn deleted_link_regression_flags_uncollected_oversize_link_text() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let url = format!(
            "{}https://example.net/path",
            " ".repeat(MAX_LINK_UTF8_BYTES)
        );
        db.clipboard_insert(&record("cleanup", &url)).unwrap();
        let preview = db
            .storage_cleanup_preview(StorageCleanupTarget::Link, None)
            .unwrap();
        let out = db
            .storage_cleanup_apply(
                StorageCleanupTarget::Link,
                false,
                false,
                None,
                &preview.token,
                None,
            )
            .unwrap();
        assert_eq!(out.removed, 1);
        assert!(out.removed_links.is_empty());
        assert!(out.removed_links_overflowed);

        db.clipboard_insert(&record("bookmark", &url)).unwrap();
        let group = db.bookmark_group_create("Links", "crimson").unwrap();
        db.clipboard_set_bookmark("bookmark", Some(&group.id))
            .unwrap();
        let (removed, _, _, links) = db.bookmark_group_delete(&group.id, true, None).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(links, [String::new()]);
    }

    #[test]
    fn clipboard_preview_link_reads_trimmed_inline_and_external_text_only() {
        let root = std::env::temp_dir().join(format!("nami-preview-link-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut db = HistoryDatabase::open(&root.join("nami.sqlite3")).unwrap();
        let link = "https://example.com/路径";
        let padded = |count| {
            let spaces = " ".repeat(count);
            format!("{spaces}\u{feff}{link}\u{200b}{spaces}")
        };
        let inline = record("inline", &padded(8 * 1024));
        db.clipboard_insert(&inline).unwrap();
        assert_eq!(
            db.clipboard_preview_link("inline").unwrap().as_deref(),
            Some(link)
        );

        let external = record(
            "external",
            &padded(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES),
        );
        let prepared = prepare_external_blobs(db.blob_root(), &external.text, None).unwrap();
        assert!(prepared.text_blob_path.is_some());
        db.clipboard_insert_capture_meta_prepared(&external, None, None, None, Some(&prepared))
            .unwrap();
        assert_eq!(
            db.clipboard_preview_link("external").unwrap().as_deref(),
            Some(link)
        );
        std::fs::remove_file(
            db.blob_root()
                .unwrap()
                .join(prepared.text_blob_path.unwrap()),
        )
        .unwrap();
        assert_eq!(db.clipboard_preview_link("external").unwrap(), None);

        let oversized = record(
            "oversized",
            &format!("https://example.org/{}", "界".repeat(4096)),
        );
        db.clipboard_insert(&oversized).unwrap();
        db.connection
            .execute(
                "UPDATE clipboard_records SET text_subtype='link' WHERE id='oversized'",
                [],
            )
            .unwrap();
        assert_eq!(db.clipboard_preview_link("oversized").unwrap(), None);

        let plain = record(
            "plain",
            &"x".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 1),
        );
        let prepared = prepare_external_blobs(db.blob_root(), &plain.text, None).unwrap();
        db.clipboard_insert_capture_meta_prepared(&plain, None, None, None, Some(&prepared))
            .unwrap();
        std::fs::remove_file(
            db.blob_root()
                .unwrap()
                .join(prepared.text_blob_path.unwrap()),
        )
        .unwrap();
        assert_eq!(db.clipboard_preview_link("plain").unwrap(), None);
        assert_eq!(db.clipboard_preview_link("missing").unwrap(), None);
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clipboard_latest_unpinned_text_summary_tracks_latest_unpinned_text_and_uses_index() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();

        // Empty DB
        assert_eq!(db.clipboard_latest_unpinned_text_summary().unwrap(), None);

        // Verify query plan uses clipboard_order index without a temp B-tree sort.
        let mut plan_rows = Vec::new();
        {
            let mut stmt = db
                .connection
                .prepare(
                    "EXPLAIN QUERY PLAN SELECT kind, summary FROM clipboard_records WHERE is_pinned = 0 ORDER BY created_at DESC, sequence DESC LIMIT 1",
                )
                .unwrap();
            let rows = stmt.query_map([], |row| row.get::<_, String>(3)).unwrap();
            for detail in rows {
                plan_rows.push(detail.unwrap());
            }
        }
        let plan = plan_rows.join("\n");
        assert!(
            plan.contains("clipboard_order"),
            "expected clipboard_order index, got: {plan}"
        );
        assert!(
            !plan.contains("USE TEMP B-TREE"),
            "unexpected temp B-tree sort in plan: {plan}"
        );

        // Insert older text, newer text
        let mut first = record("t1", "first copied");
        first.date = "2026-12-20T10:00:00.000Z".into();
        db.clipboard_insert(&first).unwrap();
        assert_eq!(
            db.clipboard_latest_unpinned_text_summary()
                .unwrap()
                .as_deref(),
            Some("first copied")
        );

        let mut second = record("t2", "second copied");
        second.date = "2026-12-20T10:01:00.000Z".into();
        db.clipboard_insert(&second).unwrap();
        assert_eq!(
            db.clipboard_latest_unpinned_text_summary()
                .unwrap()
                .as_deref(),
            Some("second copied")
        );

        // Pinned record with a later timestamp must not override unpinned recency.
        let mut pinned = record("p1", "pinned item");
        pinned.date = "2026-12-20T12:00:00.000Z".into();
        pinned.is_pinned = true;
        db.clipboard_insert(&pinned).unwrap();
        assert_eq!(
            db.clipboard_latest_unpinned_text_summary()
                .unwrap()
                .as_deref(),
            Some("second copied")
        );

        // Latest unpinned image returns None even though older text exists.
        let img = ClipboardRecord {
            id: "img1".into(),
            kind: "image".into(),
            text: "ocr text".into(),
            date: "2026-12-20T10:02:00.000Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some("img1.png".into()),
            fingerprint: fingerprint("image", b"img1"),
        };
        db.clipboard_insert(&img).unwrap();
        assert_eq!(db.clipboard_latest_unpinned_text_summary().unwrap(), None);

        // Deleting image falls back to previous unpinned text record.
        db.clipboard_update("img1", "delete").unwrap();
        assert_eq!(
            db.clipboard_latest_unpinned_text_summary()
                .unwrap()
                .as_deref(),
            Some("second copied")
        );

        // Latest unpinned files record returns filename summary (matching Maccy).
        let files_json = serde_json::to_string(&[file_path("example.txt")]).unwrap();
        let files = ClipboardRecord {
            id: "f1".into(),
            kind: "files".into(),
            text: files_json.clone(),
            date: "2026-12-20T10:03:00.000Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: fingerprint("files", files_json.as_bytes()),
        };
        db.clipboard_insert(&files).unwrap();
        assert_eq!(
            db.clipboard_latest_unpinned_text_summary()
                .unwrap()
                .as_deref(),
            Some("example.txt")
        );
    }

    use std::path::Path;
}
