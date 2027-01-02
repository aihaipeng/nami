mod clipboard;
mod retention;
#[cfg(test)]
mod short_search_shadow;
#[cfg(test)]
mod storage_shadow;

pub use clipboard::{
    orphan_clipboard_blob_bytes, prepare_external_blobs, unlink_orphan_clipboard_blobs,
    unlink_orphan_clipboard_blobs_with_status, unlink_orphan_clipboard_images,
    unlink_orphan_clipboard_images_with_status, unlink_pending_clipboard_images,
    validate_clipboard_clear_group, BookmarkStorageBucket, ClipboardBatchDeleteOutcome,
    ClipboardEditOutcome, ClipboardPreviewSource, ClipboardRecordMeta, ClipboardStorageBreakdown,
    DetailedTextBreakdown, PreparedExternalBlobs, SourceAppMetaHooks, StatusStorageBreakdown,
    StorageCategoryUsage, StorageCleanupPreview, StorageCleanupTarget, StorageStatusBucket,
    MAX_DELETED_FILE_PATHS, MAX_DELETED_LINKS, MAX_DELETED_LINK_BYTES,
};

use crate::sieve_cache::SieveCache;
use rusqlite::{Connection, ErrorCode, TransactionBehavior};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    time::Duration,
};

const APPLICATION_ID: i64 = 0x4E414D49;
const VERSION: i64 = 28;
const SQLITE_JOURNAL_SIZE_LIMIT_BYTES: i64 = 16 * 1024 * 1024;
const PREPARED_STATEMENT_CACHE_CAPACITY: usize = 64;
const COUNT_CACHE_CAPACITY: usize = 16;
pub const PAGE_SIZE: usize = 50;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CountCacheKey {
    pub(crate) favorites_only: bool,
    pub(crate) bookmark_id: Option<String>,
    pub(crate) kind: Option<String>,
    pub(crate) pinned: Option<bool>,
    pub(crate) query: String,
    pub(crate) search_options: crate::clipboard::ClipboardSearchOptions,
}

impl CountCacheKey {
    pub(crate) fn unfiltered() -> Self {
        Self {
            favorites_only: false,
            bookmark_id: None,
            kind: None,
            pinned: None,
            query: String::new(),
            search_options: crate::clipboard::ClipboardSearchOptions {
                mode: crate::clipboard::ClipboardSearchMode::Exact,
                body: true,
                note: true,
                image_text: true,
            },
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SchemaFlags {
    pub(crate) version: i64,
    pub(crate) has_file_representations: bool,
    pub(crate) has_text_formatting: bool,
    pub(crate) has_ocr_original: bool,
    pub(crate) has_directory_paths: bool,
    pub(crate) has_text_subtype: bool,
    pub(crate) has_is_image_file: bool,
    pub(crate) has_image_filter_order_index: bool,
    pub(crate) has_image_filter_favorites_index: bool,
    pub(crate) has_image_filter_favorites_order_index: bool,
    pub(crate) has_favorite_order: bool,
    pub(crate) has_bookmark_groups: bool,
    pub(crate) has_record_bookmarks: bool,
    pub(crate) has_external_blobs: bool,
    pub(crate) has_padded_folded: bool,
    pub(crate) has_image_meta: bool,
}

pub struct HistoryDatabase {
    connection: Connection,
    clipboard_total_records: usize,
    count_cache_version: Cell<Option<i64>>,
    count_cache: RefCell<SieveCache<CountCacheKey, usize>>,
    schema_flags: Cell<Option<SchemaFlags>>,
    schema_flags_fixed: bool,
    blob_root: Option<PathBuf>,
    read_only: bool,
}

fn resolve_blob_root_for_db(path: &Path) -> Option<PathBuf> {
    if path == Path::new(":memory:") {
        return None;
    }
    let parent = path.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    Some(parent.join("resources").join("clipboard-blobs"))
}

fn ensure_incremental_auto_vacuum(connection: &Connection, file_backed: bool) {
    if !file_backed {
        return;
    }
    let auto_vacuum: i64 = connection
        .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
        .unwrap_or(0);
    if auto_vacuum != 2 {
        let _ = connection.execute_batch("PRAGMA auto_vacuum = INCREMENTAL; VACUUM;");
    }
}

fn storage_error(error: rusqlite::Error) -> String {
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "storage_busy",
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => "storage_corrupt",
        _ => "storage_unavailable",
    }
    .into()
}

fn migrate_v11(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    tx.execute_batch(
        "DROP TRIGGER IF EXISTS history_insert;
        DROP TRIGGER IF EXISTS history_delete;
        DROP TABLE IF EXISTS translation_search;
        DROP TABLE IF EXISTS translation_records;
        DELETE FROM preferences WHERE key IN (
            'translation_history_limit',
            'translation_history_policy',
            'translation_preview_lines'
        );
        DELETE FROM source_apps WHERE id NOT IN (
            SELECT DISTINCT source_app_id FROM clipboard_records WHERE source_app_id IS NOT NULL
        );
        PRAGMA user_version=11;",
    )
    .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

fn migrate_v12(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    if !clipboard::has_column(&tx, "clipboard_records", "pin_paste_key")? {
        tx.execute(
            "ALTER TABLE clipboard_records ADD COLUMN pin_paste_key TEXT",
            [],
        )
        .map_err(storage_error)?;
    }
    tx.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS clipboard_pin_paste_key ON clipboard_records(pin_paste_key) WHERE pin_paste_key IS NOT NULL",
        [],
    )
    .map_err(storage_error)?;
    tx.pragma_update(None, "user_version", 12)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

fn migrate_v13(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    if !clipboard::has_column(&tx, "clipboard_contents", "directory_paths")? {
        tx.execute(
            "ALTER TABLE clipboard_contents ADD COLUMN directory_paths TEXT",
            [],
        )
        .map_err(storage_error)?;
    }
    tx.pragma_update(None, "user_version", 13)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

#[cfg(test)]
std::thread_local! {
    static BACKFILL_TEXT_SUBTYPE_RUNS: Cell<usize> = const { Cell::new(0) };
}

fn backfill_text_subtypes(tx: &rusqlite::Transaction<'_>) -> Result<(), String> {
    #[cfg(test)]
    BACKFILL_TEXT_SUBTYPE_RUNS.with(|runs| runs.set(runs.get() + 1));
    let mut select = tx
        .prepare(
            "SELECT r.sequence, c.text, r.text_subtype FROM clipboard_records r JOIN clipboard_contents c USING(sequence) WHERE r.kind='text'",
        )
        .map_err(storage_error)?;
    let mut update = tx
        .prepare("UPDATE clipboard_records SET text_subtype=?1 WHERE sequence=?2")
        .map_err(storage_error)?;
    let mut rows = select.query([]).map_err(storage_error)?;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let sequence: i64 = row.get(0).map_err(storage_error)?;
        let text: String = row.get(1).map_err(storage_error)?;
        let existing: String = row
            .get::<_, Option<String>>(2)
            .map_err(storage_error)?
            .unwrap_or_default();
        let subtype = crate::clipboard::classify::classify_text_subtype(&text).unwrap_or("");
        if existing != subtype {
            update
                .execute(rusqlite::params![subtype, sequence])
                .map_err(storage_error)?;
        }
    }
    Ok(())
}

fn migrate_v14_schema(connection: &mut Connection, run_backfill: bool) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    if !clipboard::has_column(&tx, "clipboard_records", "text_subtype")? {
        tx.execute(
            "ALTER TABLE clipboard_records ADD COLUMN text_subtype TEXT NOT NULL DEFAULT '' CHECK(text_subtype IN ('','link','email','color'))",
            [],
        )
        .map_err(storage_error)?;
    }
    if run_backfill {
        backfill_text_subtypes(&tx)?;
    }
    tx.pragma_update(None, "user_version", 14)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

#[cfg_attr(not(test), allow(dead_code))]
fn migrate_v14(connection: &mut Connection) -> Result<(), String> {
    migrate_v14_schema(connection, true)
}

fn migrate_v15(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    if clipboard::has_column(&tx, "clipboard_records", "text_subtype")? {
        backfill_text_subtypes(&tx)?;
    }
    tx.pragma_update(None, "user_version", 15)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

fn reclassify_text_subtype_records_and_bump_version(
    connection: &mut Connection,
    old_subtypes: &[&str],
    target_version: i64,
) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    if clipboard::has_column(&tx, "clipboard_records", "text_subtype")? {
        let mut select = tx
            .prepare(
                "SELECT r.sequence, c.text FROM clipboard_records r JOIN clipboard_contents c USING(sequence) WHERE r.kind='text' AND r.text_subtype=?1",
            )
            .map_err(storage_error)?;
        let mut update = tx
            .prepare("UPDATE clipboard_records SET text_subtype=?1 WHERE sequence=?2")
            .map_err(storage_error)?;
        for &old_subtype in old_subtypes {
            let mut rows = select.query([old_subtype]).map_err(storage_error)?;
            while let Some(row) = rows.next().map_err(storage_error)? {
                let sequence: i64 = row.get(0).map_err(storage_error)?;
                let text: String = row.get(1).map_err(storage_error)?;
                let subtype =
                    crate::clipboard::classify::classify_text_subtype(&text).unwrap_or("");
                if subtype != old_subtype {
                    update
                        .execute(rusqlite::params![subtype, sequence])
                        .map_err(storage_error)?;
                }
            }
        }
    }
    tx.pragma_update(None, "user_version", target_version)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

fn migrate_v21(connection: &mut Connection) -> Result<(), String> {
    reclassify_text_subtype_records_and_bump_version(connection, &["link"], 21)
}

fn migrate_v22(connection: &mut Connection) -> Result<(), String> {
    reclassify_text_subtype_records_and_bump_version(connection, &["link"], 22)
}

fn migrate_v23(connection: &mut Connection) -> Result<(), String> {
    reclassify_text_subtype_records_and_bump_version(connection, &["email"], 23)
}

fn migrate_v24(connection: &mut Connection) -> Result<(), String> {
    reclassify_text_subtype_records_and_bump_version(connection, &["link", "email", "color"], 24)
}

fn backfill_is_image_files(tx: &rusqlite::Transaction<'_>) -> Result<(), String> {
    let dir_col = if clipboard::has_column(tx, "clipboard_contents", "directory_paths")? {
        "c.directory_paths"
    } else {
        "NULL"
    };
    let select_sql = format!(
        "SELECT r.sequence, c.text, {dir_col}, r.is_image_file FROM clipboard_records r JOIN clipboard_contents c USING(sequence) WHERE r.kind='files'"
    );
    let mut select = tx.prepare(&select_sql).map_err(storage_error)?;
    let mut update = tx
        .prepare("UPDATE clipboard_records SET is_image_file=?1 WHERE sequence=?2")
        .map_err(storage_error)?;
    let mut rows = select.query([]).map_err(storage_error)?;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let sequence: i64 = row.get(0).map_err(storage_error)?;
        let text: String = row.get(1).map_err(storage_error)?;
        let dir_paths: Option<String> = row.get(2).map_err(storage_error)?;
        let existing: i64 = row.get(3).map_err(storage_error)?;
        let computed = i64::from(crate::clipboard::is_single_image_file_record(
            &text,
            dir_paths.as_deref(),
        ));
        if existing != computed {
            update
                .execute(rusqlite::params![computed, sequence])
                .map_err(storage_error)?;
        }
    }
    Ok(())
}

fn migrate_v26(connection: &mut Connection) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    if !clipboard::has_column(&tx, "clipboard_records", "is_image_file")? {
        tx.execute(
            "ALTER TABLE clipboard_records ADD COLUMN is_image_file INTEGER NOT NULL DEFAULT 0 CHECK(is_image_file IN (0,1))",
            [],
        )
        .map_err(storage_error)?;
    }
    backfill_is_image_files(&tx)?;
    clipboard::ensure_image_filter_indexes(&tx)?;
    tx.pragma_update(None, "user_version", 26)
        .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SqliteCompactPolicy {
    pub min_reclaimable_bytes: u64,
    pub truncate_wal_when_clean: bool,
    pub max_pages_per_batch: u32,
    pub budget_ms: u64,
}

impl SqliteCompactPolicy {
    /// Unified debounced threshold for immediate post-deletion compaction.
    pub const DEBOUNCED: Self = Self {
        min_reclaimable_bytes: 256 * 1024,
        truncate_wal_when_clean: false,
        max_pages_per_batch: 32,
        budget_ms: 8,
    };

    /// Background maintenance compaction: reclaims up to ~1 MiB per tick without blocking UI.
    pub const BACKGROUND: Self = Self {
        min_reclaimable_bytes: 256 * 1024,
        truncate_wal_when_clean: false,
        max_pages_per_batch: 256,
        budget_ms: 24,
    };

    /// Explicit forced compaction: vacuum any non-zero freelist.
    pub const FORCE: Self = Self {
        min_reclaimable_bytes: 1,
        truncate_wal_when_clean: true,
        max_pages_per_batch: 0,
        budget_ms: 0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageChangeStamp {
    pub read_only: bool,
    pub data_version: i64,
    pub freelist_bytes: u64,
}

impl HistoryDatabase {
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut connection = Connection::open(path).map_err(storage_error)?;
        connection
            .busy_timeout(Duration::from_secs(2))
            .map_err(storage_error)?;
        connection.set_prepared_statement_cache_capacity(PREPARED_STATEMENT_CACHE_CAPACITY);
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(storage_error)?;
        let application: i64 = connection
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .map_err(storage_error)?;
        if version > VERSION {
            return Err("storage_version".into());
        }
        if version == 0 {
            let tables: i64 = connection
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
                    [],
                    |row| row.get(0),
                )
                .map_err(storage_error)?;
            if tables != 0 || application != 0 {
                return Err("storage_schema".into());
            }
            // Configure incremental auto-vacuum before creating the first table on fresh DBs
            // so routine post-delete compaction reclaims pages without full-DB blocking VACUUM.
            if path != Path::new(":memory:") {
                let _ = connection.pragma_update(None, "auto_vacuum", "INCREMENTAL");
            }
        } else if application != APPLICATION_ID {
            return Err("storage_schema".into());
        } else {
            let has_source_apps: bool = connection
                .query_row(
                    "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'source_apps'",
                    [],
                    |row| row.get(0),
                )
                .map_err(storage_error)?;
            if !has_source_apps {
                return Err("storage_schema".into());
            }
        }
        // Apply connection PRAGMAs immediately after validating user_version/application_id
        // and before any writes or migrations.
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(storage_error)?;
        connection
            .pragma_update(None, "synchronous", "NORMAL")
            .map_err(storage_error)?;
        connection
            .pragma_update(None, "temp_store", "MEMORY")
            .map_err(storage_error)?;
        connection
            .pragma_update(None, "cache_size", -2_000)
            .map_err(storage_error)?;
        let _ =
            connection.pragma_update(None, "journal_size_limit", SQLITE_JOURNAL_SIZE_LIMIT_BYTES);
        let _ = connection.pragma_update(None, "mmap_size", 0i64);
        connection
            .pragma_update(None, "foreign_keys", true)
            .map_err(storage_error)?;
        if version == 0 {
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            transaction
                .execute_batch(
                    "CREATE TABLE source_apps (id INTEGER PRIMARY KEY, payload TEXT NOT NULL UNIQUE);",
                )
                .map_err(storage_error)?;
            transaction
                .pragma_update(None, "application_id", APPLICATION_ID)
                .map_err(storage_error)?;
            transaction
                .pragma_update(None, "user_version", 1)
                .map_err(storage_error)?;
            transaction.commit().map_err(storage_error)?;
        }
        if version < 2 {
            clipboard::migrate(&mut connection)?;
        }
        if version < 3 {
            clipboard::migrate_v3(&mut connection)?;
        }
        if version < 4 {
            let tx = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            tx.execute_batch("ALTER TABLE clipboard_records ADD COLUMN title TEXT NOT NULL DEFAULT ''; PRAGMA user_version=4;")
                .map_err(storage_error)?;
            tx.commit().map_err(storage_error)?;
        }
        if version < 5 {
            clipboard::migrate_v5(&mut connection)?;
        }
        if version < 6 {
            clipboard::migrate_v6(&mut connection)?;
        }
        if version < 7 {
            clipboard::migrate_v7(&mut connection)?;
        }
        if version < 8 {
            clipboard::migrate_v8(&mut connection)?;
        }
        if version < 9 {
            clipboard::migrate_v9(&mut connection)?;
        }
        if version < 10 {
            clipboard::migrate_v10(&mut connection)?;
        }
        if version < 11 {
            migrate_v11(&mut connection)?;
        }
        if version < 12 {
            migrate_v12(&mut connection)?;
        }
        if version < 13 {
            migrate_v13(&mut connection)?;
        }
        if version < 14 {
            // When opening a DB older than v14, v15 runs immediately after and performs the unified backfill.
            migrate_v14_schema(&mut connection, false)?;
        }
        if version < 15 {
            migrate_v15(&mut connection)?;
        }
        if version < 16 {
            clipboard::migrate_v16(&mut connection)?;
        }
        if version < 17 {
            clipboard::migrate_v17(&mut connection)?;
        }
        let blob_root = resolve_blob_root_for_db(path);
        if version < 18 {
            clipboard::migrate_v18(&mut connection)?;
        }
        if version < 19 {
            clipboard::migrate_v19(&mut connection, blob_root.as_deref())?;
        }
        if version < 20 {
            clipboard::migrate_v20(&mut connection)?;
        }
        if version < 21 {
            migrate_v21(&mut connection)?;
        }
        if version < 22 {
            migrate_v22(&mut connection)?;
        }
        if version < 23 {
            migrate_v23(&mut connection)?;
        }
        if version < 24 {
            migrate_v24(&mut connection)?;
        }
        if version < 25 {
            let tx = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            if !clipboard::has_column(&tx, "clipboard_contents", "padded_folded")? {
                tx.execute(
                    "ALTER TABLE clipboard_contents ADD COLUMN padded_folded TEXT",
                    [],
                )
                .map_err(storage_error)?;
            }
            tx.pragma_update(None, "user_version", 25)
                .map_err(storage_error)?;
            tx.commit().map_err(storage_error)?;
        }
        if version < 26 {
            migrate_v26(&mut connection)?;
        }
        if version < 27 {
            clipboard::migrate_v27(&mut connection)?;
        }
        if version < 28 {
            clipboard::migrate_v28(&mut connection)?;
        }
        if version < VERSION {
            ensure_incremental_auto_vacuum(&connection, path != Path::new(":memory:"));
            clipboard::ensure_filter_indexes(&connection)?;
            clipboard::ensure_translation_preferences(&connection)?;
            clipboard::migrate_legacy_bookmark_colors(&connection)?;
            clipboard::sync_title_search_index(&mut connection)?;
        } else if !clipboard::has_all_filter_indexes(&connection)? {
            clipboard::ensure_filter_indexes(&connection)?;
        }
        let clipboard_total_records = connection
            .query_row("SELECT count(*) FROM clipboard_records", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(storage_error)? as usize;
        let schema_flags = if version == VERSION {
            Some(Self::load_schema_flags(&connection)?)
        } else {
            None
        };
        let total_changes = connection.total_changes() as i64;
        Ok(Self {
            connection,
            clipboard_total_records,
            count_cache_version: Cell::new(Some(total_changes)),
            count_cache: RefCell::new(SieveCache::new(COUNT_CACHE_CAPACITY, None)),
            schema_flags: Cell::new(schema_flags),
            schema_flags_fixed: false,
            blob_root,
            read_only: false,
        })
    }

    /// Opens a concurrent WAL read-only connection (`PRAGMA query_only = ON`) for
    /// file-backed databases so UI queries, searches, details, and media lookups do
    /// not contend with the write connection's mutex.
    pub fn open_read_only(path: &Path) -> Result<Self, String> {
        if path == Path::new(":memory:") {
            return Err("invalid_argument".into());
        }
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection = Connection::open_with_flags(path, flags).map_err(storage_error)?;
        connection
            .busy_timeout(Duration::from_secs(2))
            .map_err(storage_error)?;
        connection.set_prepared_statement_cache_capacity(PREPARED_STATEMENT_CACHE_CAPACITY);
        connection
            .pragma_update(None, "query_only", true)
            .map_err(storage_error)?;
        connection
            .pragma_update(None, "temp_store", "MEMORY")
            .map_err(storage_error)?;
        connection
            .pragma_update(None, "cache_size", -2_000)
            .map_err(storage_error)?;
        let _ = connection.pragma_update(None, "mmap_size", 0i64);
        let user_version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(storage_error)?;
        let (schema_flags, schema_flags_fixed) = if user_version == VERSION {
            (Some(Self::load_schema_flags(&connection)?), true)
        } else {
            (None, false)
        };
        Ok(Self {
            connection,
            clipboard_total_records: 0,
            count_cache_version: Cell::new(None),
            count_cache: RefCell::new(SieveCache::new(COUNT_CACHE_CAPACITY, None)),
            schema_flags: Cell::new(schema_flags),
            schema_flags_fixed,
            blob_root: resolve_blob_root_for_db(path),
            read_only: true,
        })
    }

    pub fn clipboard_total_records(&self) -> usize {
        self.clipboard_total_records
    }

    /// Seeds the read-only count cache with the unfiltered total observed by the
    /// write connection at startup, paired with the current `PRAGMA data_version`.
    pub fn seed_read_only_total_cache(&self, total: usize) {
        if !self.read_only {
            return;
        }
        let Ok(data_version) = self.read_data_version() else {
            return;
        };
        self.count_cache_version.set(Some(data_version));
        let mut cache = self.count_cache.borrow_mut();
        cache.clear();
        cache.insert(CountCacheKey::unfiltered(), total, 0, None);
    }

    /// Runs multiple read-only queries against a single consistent WAL snapshot.
    pub fn with_read_snapshot<T>(
        &self,
        work: impl FnOnce(&Self) -> Result<T, String>,
    ) -> Result<T, String> {
        if !self.connection.is_autocommit() {
            return work(self);
        }
        let _tx = self
            .connection
            .unchecked_transaction()
            .map_err(storage_error)?;
        work(self)
    }

    fn read_data_version(&self) -> Result<i64, String> {
        self.connection
            .prepare_cached("PRAGMA data_version")
            .map_err(storage_error)?
            .query_row([], |row| row.get(0))
            .map_err(storage_error)
    }

    pub(crate) fn sync_count_cache(&self) -> Result<bool, String> {
        if self.read_only {
            let data_version = self.read_data_version()?;
            if self.count_cache_version.get() != Some(data_version) {
                self.count_cache.borrow_mut().clear();
                self.count_cache_version.set(Some(data_version));
            }
            Ok(true)
        } else {
            if !self.connection.is_autocommit() {
                return Ok(false);
            }
            let total_changes = self.connection.total_changes() as i64;
            if self.count_cache_version.get() != Some(total_changes) {
                self.count_cache.borrow_mut().clear();
                self.count_cache_version.set(Some(total_changes));
            }
            Ok(true)
        }
    }

    pub(crate) fn cached_count(&self, key: &CountCacheKey) -> Option<usize> {
        self.count_cache.borrow_mut().get_cloned(key)
    }

    pub(crate) fn store_cached_count(&self, key: CountCacheKey, count: usize) {
        self.count_cache.borrow_mut().insert(key, count, 0, None);
    }

    pub(crate) fn invalidate_count_cache(&self) {
        self.count_cache.borrow_mut().clear();
        self.count_cache_version.set(None);
    }

    pub fn blob_root(&self) -> Option<&Path> {
        self.blob_root.as_deref()
    }

    pub fn shrink_memory(&self) {
        let _ = self.connection.execute_batch("PRAGMA shrink_memory;");
    }

    fn is_file_backed(&self) -> Result<bool, String> {
        let main_file: String = self
            .connection
            .query_row(
                "SELECT file FROM pragma_database_list WHERE name = 'main'",
                [],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        Ok(!main_file.is_empty())
    }

    pub fn sqlite_freelist_bytes(&self) -> Result<u64, String> {
        if !self.is_file_backed()? {
            return Ok(0);
        }
        let page_size: i64 = self
            .connection
            .pragma_query_value(None, "page_size", |row| row.get(0))
            .map_err(storage_error)?;
        let freelist_count: i64 = self
            .connection
            .pragma_query_value(None, "freelist_count", |row| row.get(0))
            .map_err(storage_error)?;
        let page_size = u64::try_from(page_size).unwrap_or(0);
        let freelist_count = u64::try_from(freelist_count).unwrap_or(0);
        Ok(freelist_count.saturating_mul(page_size))
    }

    pub fn storage_change_stamp(&self) -> Result<StorageChangeStamp, String> {
        let data_version = if self.read_only {
            self.read_data_version()?
        } else {
            self.connection.total_changes() as i64
        };
        Ok(StorageChangeStamp {
            read_only: self.read_only,
            data_version,
            freelist_bytes: self.sqlite_freelist_bytes()?,
        })
    }

    pub fn has_any_link_records(&self) -> Result<bool, String> {
        let schema = self.schema_flags()?;
        let sql = if schema.has_text_subtype {
            "SELECT EXISTS(SELECT 1 FROM clipboard_records WHERE kind = 'text' AND text_subtype = 'link')"
        } else {
            "SELECT EXISTS(SELECT 1 FROM clipboard_records WHERE kind = 'text')"
        };
        self.connection
            .prepare_cached(sql)
            .map_err(storage_error)?
            .query_row([], |row| row.get::<_, i64>(0))
            .map(|exists| exists != 0)
            .map_err(storage_error)
    }

    pub fn compact_if_needed(&mut self, policy: SqliteCompactPolicy) -> Result<u64, String> {
        if !policy.truncate_wal_when_clean {
            let deadline = std::time::Instant::now() + Duration::from_millis(policy.budget_ms);
            return self.compact_incremental_batch_with_pages(
                policy.min_reclaimable_bytes,
                policy.max_pages_per_batch.max(1),
                || std::time::Instant::now() < deadline,
            );
        }
        // Skip in-memory databases; only file-backed databases hold disk freelist pages.
        if !self.is_file_backed()? {
            return Ok(0);
        }
        let reclaimable = self.sqlite_freelist_bytes()?;
        if reclaimable < policy.min_reclaimable_bytes {
            let _ = self
                .connection
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA shrink_memory;");
            return Ok(0);
        }
        if let Err(error) = self
            .connection
            .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE); PRAGMA shrink_memory;")
        {
            eprintln!("[nami] sqlite compact skipped after error: {error}");
            return Ok(0);
        }
        Ok(reclaimable)
    }

    #[cfg(test)]
    fn compact_incremental_batch(
        &mut self,
        min_bytes: u64,
        within_budget: impl FnMut() -> bool,
    ) -> Result<u64, String> {
        self.compact_incremental_batch_with_pages(min_bytes, 32, within_budget)
    }

    fn compact_incremental_batch_with_pages(
        &mut self,
        min_bytes: u64,
        max_pages: u32,
        mut within_budget: impl FnMut() -> bool,
    ) -> Result<u64, String> {
        if self.read_only || !self.connection.is_autocommit() {
            return Ok(0);
        }
        let timeout_ms: u32 = self
            .connection
            .pragma_query_value(None, "busy_timeout", |r| r.get(0))
            .map_err(storage_error)?;
        let checkpoint: i32 = self
            .connection
            .pragma_query_value(None, "wal_autocheckpoint", |r| r.get(0))
            .map_err(storage_error)?;
        self.connection
            .busy_timeout(Duration::ZERO)
            .map_err(storage_error)?;
        let result = (|| -> Result<u64, String> {
            let free = self.sqlite_freelist_bytes()?;
            if free == 0 || free < min_bytes {
                return Ok(0);
            }
            let mode: i32 = self
                .connection
                .pragma_query_value(None, "auto_vacuum", |r| r.get(0))
                .map_err(storage_error)?;
            if mode != 2 || !within_budget() {
                return Ok(0);
            }
            // Even a PASSIVE autocheckpoint can copy an unbounded WAL on our commit.
            self.connection
                .pragma_update(None, "wal_autocheckpoint", 0)
                .map_err(storage_error)?;
            let tx = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            let page_size: u32 = tx
                .pragma_query_value(None, "page_size", |r| r.get(0))
                .map_err(storage_error)?;
            let mut pages = 0u64;
            {
                let sql = format!("PRAGMA main.incremental_vacuum({max_pages})");
                let mut stmt = tx.prepare(&sql).map_err(storage_error)?;
                let mut rows = stmt.query([]).map_err(storage_error)?;
                while within_budget() && rows.next().map_err(storage_error)?.is_some() {
                    pages += 1;
                }
            }
            tx.commit().map_err(storage_error)?;
            Ok(pages * u64::from(page_size))
        })();
        let restore_checkpoint =
            self.connection
                .pragma_update(None, "wal_autocheckpoint", checkpoint);
        self.connection
            .busy_timeout(Duration::from_millis(timeout_ms.into()))
            .map_err(storage_error)?;
        restore_checkpoint.map_err(storage_error)?;
        match result {
            Err(error) if error == "storage_busy" => Ok(0),
            other => other,
        }
    }

    fn load_schema_flags(connection: &Connection) -> Result<SchemaFlags, String> {
        let version: i64 = connection
            .prepare_cached("PRAGMA schema_version")
            .map_err(storage_error)?
            .query_row([], |row| row.get(0))
            .map_err(storage_error)?;
        Ok(SchemaFlags {
            version,
            has_file_representations: clipboard::has_table(
                connection,
                "clipboard_file_representations",
            )?,
            has_text_formatting: clipboard::has_table(connection, "clipboard_text_formatting")?,
            has_ocr_original: clipboard::has_column(connection, "clipboard_ocr", "original_text")?,
            has_directory_paths: clipboard::has_column(
                connection,
                "clipboard_contents",
                "directory_paths",
            )?,
            has_text_subtype: clipboard::has_column(
                connection,
                "clipboard_records",
                "text_subtype",
            )?,
            has_is_image_file: clipboard::has_column(
                connection,
                "clipboard_records",
                "is_image_file",
            )?,
            has_image_filter_order_index: clipboard::has_index(
                connection,
                "clipboard_image_filter_order",
            )?,
            has_image_filter_favorites_index: clipboard::has_index(
                connection,
                "clipboard_image_filter_favorites",
            )?,
            has_image_filter_favorites_order_index: clipboard::has_index(
                connection,
                "clipboard_image_filter_favorites_order",
            )?,
            has_favorite_order: clipboard::has_column(
                connection,
                "clipboard_records",
                "favorite_order",
            )?,
            has_bookmark_groups: clipboard::has_table(connection, "bookmark_groups")?
                && clipboard::has_column(connection, "clipboard_records", "bookmark_id")?,
            has_record_bookmarks: clipboard::has_table(connection, "clipboard_record_bookmarks")?,
            has_padded_folded: clipboard::has_column(
                connection,
                "clipboard_contents",
                "padded_folded",
            )?,
            has_external_blobs: clipboard::has_column(
                connection,
                "clipboard_contents",
                "text_blob_path",
            )?,
            has_image_meta: clipboard::has_table(connection, "clipboard_image_meta")?,
        })
    }

    pub(crate) fn schema_flags(&self) -> Result<SchemaFlags, String> {
        if self.schema_flags_fixed {
            if let Some(cached) = self.schema_flags.get() {
                return Ok(cached);
            }
        }
        let version: i64 = self
            .connection
            .prepare_cached("PRAGMA schema_version")
            .map_err(storage_error)?
            .query_row([], |row| row.get(0))
            .map_err(storage_error)?;
        if let Some(cached) = self.schema_flags.get() {
            if cached.version == version {
                return Ok(cached);
            }
        }
        let mut flags = Self::load_schema_flags(&self.connection)?;
        flags.version = version;
        self.schema_flags.set(Some(flags));
        Ok(flags)
    }

    pub fn checkpoint_truncate(&self) {
        let _ = self
            .connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }

    /// Fast bounded integrity probe used when a runtime query returns `"storage_corrupt"`.
    /// Returns `true` only when SQLite itself reports corruption (`PRAGMA quick_check(1)` returns
    /// a non-"ok" diagnostic or fails with `SQLITE_CORRUPT`/`SQLITE_NOTADB`), avoiding false
    /// positives from single-row payload decode errors or transient `SQLITE_BUSY` contention.
    pub fn is_database_file_corrupt(&self) -> bool {
        match self
            .connection
            .query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
        {
            Ok(status) => !status.eq_ignore_ascii_case("ok"),
            Err(error) => matches!(
                error.sqlite_error_code(),
                Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
            ),
        }
    }

    pub fn quick_check(&self) -> Result<(), String> {
        let mut stmt = self
            .connection
            .prepare("PRAGMA quick_check")
            .map_err(storage_error)?;
        let mut rows = stmt.query([]).map_err(storage_error)?;
        let Some(first) = rows.next().map_err(storage_error)? else {
            return Err("storage_corrupt".into());
        };
        let status: String = first.get(0).map_err(storage_error)?;
        if !status.eq_ignore_ascii_case("ok") || rows.next().map_err(storage_error)?.is_some() {
            return Err("storage_corrupt".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("nami-db-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&directory).unwrap();
            Self(directory.join("history.sqlite3"))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    fn compact_pragma(db: &HistoryDatabase, name: &str) -> u32 {
        db.connection
            .pragma_query_value(None, name, |r| r.get(0))
            .unwrap()
    }

    fn seed_compact_freelist(db: &HistoryDatabase) {
        db.connection
            .execute_batch(
                "CREATE TABLE compact_fixture(id INTEGER PRIMARY KEY, data BLOB);
                 INSERT INTO compact_fixture VALUES(1, x'42'), (2, zeroblob(4194304));
                 DELETE FROM compact_fixture WHERE id=2;
                 PRAGMA wal_checkpoint(TRUNCATE);",
            )
            .unwrap();
    }

    #[test]
    fn compact_background_limits_each_batch_and_defers_wal_checkpoint() {
        let fixture = Fixture::new();
        let mut db = HistoryDatabase::open(&fixture.0).unwrap();
        seed_compact_freelist(&db);
        let page_size = compact_pragma(&db, "page_size");
        db.connection
            .pragma_update(None, "wal_autocheckpoint", 1)
            .unwrap();
        let db_size = std::fs::metadata(&fixture.0).unwrap().len();
        for _ in 0..2 {
            let before = db.sqlite_freelist_bytes().unwrap();
            let reclaimed = db
                .compact_if_needed(SqliteCompactPolicy::DEBOUNCED)
                .unwrap();
            assert!(
                (1..=32 * u64::from(page_size)).contains(&reclaimed),
                "reclaimed {reclaimed}"
            );
            assert_eq!(before - reclaimed, db.sqlite_freelist_bytes().unwrap());
            assert_eq!(std::fs::metadata(&fixture.0).unwrap().len(), db_size);
        }
        assert_eq!(compact_pragma(&db, "wal_autocheckpoint"), 1);
        let remaining = db.sqlite_freelist_bytes().unwrap();
        assert!(remaining > 0);
        assert_eq!(
            db.compact_if_needed(SqliteCompactPolicy::FORCE).unwrap(),
            remaining
        );
        assert_eq!(db.sqlite_freelist_bytes().unwrap(), 0);
        assert!(std::fs::metadata(&fixture.0).unwrap().len() < db_size);
        let data: Vec<u8> = db
            .connection
            .query_row("SELECT data FROM compact_fixture WHERE id=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(data, [0x42]);
    }

    #[test]
    fn compact_background_commits_partial_work_when_time_budget_expires() {
        let fixture = Fixture::new();
        let mut db = HistoryDatabase::open(&fixture.0).unwrap();
        seed_compact_freelist(&db);
        let before = db.sqlite_freelist_bytes().unwrap();
        let page = u64::from(compact_pragma(&db, "page_size"));
        // Admit the batch and two steps, then expire without relying on host speed.
        let mut budget_checks = 0..3;
        let reclaimed = db
            .compact_incremental_batch(SqliteCompactPolicy::DEBOUNCED.min_reclaimable_bytes, || {
                budget_checks.next().is_some()
            })
            .unwrap();
        assert_eq!(reclaimed, 2 * page);
        assert_eq!(db.sqlite_freelist_bytes().unwrap(), before - reclaimed);
    }

    #[test]
    fn background_compact_reclaims_more_than_debounced_batch_and_has_any_link_records_tracks_links()
    {
        let fixture = Fixture::new();
        let mut db = HistoryDatabase::open(&fixture.0).unwrap();
        assert!(!db.has_any_link_records().unwrap());
        db.clipboard_insert_text_copy("plain text".into()).unwrap();
        assert!(!db.has_any_link_records().unwrap());
        let link_id = db
            .clipboard_insert_text_copy("https://example.com".into())
            .unwrap()
            .id;
        assert!(db.has_any_link_records().unwrap());
        db.clipboard_delete_batch(&[link_id]).unwrap();
        assert!(!db.has_any_link_records().unwrap());

        seed_compact_freelist(&db);
        let page = u64::from(compact_pragma(&db, "page_size"));
        let before = db.sqlite_freelist_bytes().unwrap();
        // Deterministic verification of BACKGROUND's 256-page batch limit (host-speed independent).
        let deterministic_reclaimed = db
            .compact_incremental_batch_with_pages(
                SqliteCompactPolicy::BACKGROUND.min_reclaimable_bytes,
                SqliteCompactPolicy::BACKGROUND.max_pages_per_batch,
                || true,
            )
            .unwrap();
        assert_eq!(
            deterministic_reclaimed,
            u64::from(SqliteCompactPolicy::BACKGROUND.max_pages_per_batch) * page
        );
        assert_eq!(
            before - deterministic_reclaimed,
            db.sqlite_freelist_bytes().unwrap()
        );
        // Real wall-clock BACKGROUND invocation also stays strictly bounded within 256 pages.
        let before_wall = db.sqlite_freelist_bytes().unwrap();
        let wall_reclaimed = db
            .compact_if_needed(SqliteCompactPolicy::BACKGROUND)
            .unwrap();
        assert!(
            (page..=u64::from(SqliteCompactPolicy::BACKGROUND.max_pages_per_batch) * page)
                .contains(&wall_reclaimed),
            "expected BACKGROUND to reclaim within 1..=256 pages, got {wall_reclaimed}"
        );
        assert_eq!(
            before_wall - wall_reclaimed,
            db.sqlite_freelist_bytes().unwrap()
        );
        drop(db);
    }

    #[test]
    fn orphan_cleanup_with_status_flags_only_young_unreferenced_files() {
        let dir = std::env::temp_dir().join(format!("nami-orphan-status-{}", uuid::Uuid::new_v4()));
        let img_bucket = dir.join("origin").join("aa");
        let blob_bucket = dir.join("blobs").join("bb");
        std::fs::create_dir_all(&img_bucket).unwrap();
        std::fs::create_dir_all(&blob_bucket).unwrap();

        let live_img = img_bucket.join("live.png");
        let orphan_img = img_bucket.join("orphan.png");
        let live_blob = blob_bucket.join("live.blob");
        let orphan_blob = blob_bucket.join("orphan.blob");
        std::fs::write(&live_img, b"live").unwrap();
        std::fs::write(&live_blob, b"live").unwrap();

        let img_refs = std::collections::HashSet::from(["origin/aa/live.png".to_owned()]);
        let blob_refs = std::collections::HashSet::from(["bb/live.blob".to_owned()]);

        // Fresh referenced files must NOT flag skipped_young_orphan.
        let (img_rm, _, _, img_young) =
            unlink_orphan_clipboard_images_with_status(&dir, &img_refs, Duration::from_secs(60));
        let (blob_rm, _, blob_young) = unlink_orphan_clipboard_blobs_with_status(
            &dir.join("blobs"),
            &blob_refs,
            Duration::from_secs(60),
        );
        assert_eq!((img_rm, img_young), (0, false));
        assert_eq!((blob_rm, blob_young), (0, false));

        // Fresh UNREFERENCED files must flag skipped_young_orphan = true so maintenance retries.
        std::fs::write(&orphan_img, b"orphan").unwrap();
        std::fs::write(&orphan_blob, b"orphan").unwrap();
        let (img_rm2, _, _, img_young2) =
            unlink_orphan_clipboard_images_with_status(&dir, &img_refs, Duration::from_secs(60));
        let (blob_rm2, _, blob_young2) = unlink_orphan_clipboard_blobs_with_status(
            &dir.join("blobs"),
            &blob_refs,
            Duration::from_secs(60),
        );
        assert_eq!((img_rm2, img_young2), (0, true));
        assert_eq!((blob_rm2, blob_young2), (0, true));
        assert!(orphan_img.exists() && orphan_blob.exists());

        // With Duration::ZERO they are unlinked and skipped_young_orphan becomes false.
        let (img_rm3, _, paths3, img_young3) =
            unlink_orphan_clipboard_images_with_status(&dir, &img_refs, Duration::ZERO);
        let (blob_rm3, _, blob_young3) = unlink_orphan_clipboard_blobs_with_status(
            &dir.join("blobs"),
            &blob_refs,
            Duration::ZERO,
        );
        assert_eq!((img_rm3, img_young3), (1, false));
        assert_eq!(paths3, vec!["origin/aa/orphan.png".to_owned()]);
        assert_eq!((blob_rm3, blob_young3), (1, false));
        assert!(live_img.exists() && live_blob.exists());
        assert!(!orphan_img.exists() && !orphan_blob.exists());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn compact_background_yields_to_writer_without_changing_connection_settings() {
        let fixture = Fixture::new();
        let mut db = HistoryDatabase::open(&fixture.0).unwrap();
        seed_compact_freelist(&db);
        db.connection.busy_timeout(Duration::from_secs(3)).unwrap();
        db.connection
            .pragma_update(None, "wal_autocheckpoint", 7)
            .unwrap();
        let blocker = Connection::open(&fixture.0).unwrap();
        blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
        let before = db.sqlite_freelist_bytes().unwrap();
        let start = std::time::Instant::now();
        assert_eq!(
            db.compact_if_needed(SqliteCompactPolicy::DEBOUNCED)
                .unwrap(),
            0
        );
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "waited for SQLite's busy timeout"
        );
        assert_eq!(db.sqlite_freelist_bytes().unwrap(), before);
        assert_eq!(compact_pragma(&db, "busy_timeout"), 3000);
        assert_eq!(compact_pragma(&db, "wal_autocheckpoint"), 7);
    }

    #[test]
    fn compact_background_never_falls_back_to_full_vacuum() {
        let fixture = Fixture::new();
        let mut db = HistoryDatabase::open(&fixture.0).unwrap();
        db.connection
            .execute_batch("PRAGMA auto_vacuum=NONE; VACUUM")
            .unwrap();
        seed_compact_freelist(&db);
        let before = db.sqlite_freelist_bytes().unwrap();
        assert!(before >= SqliteCompactPolicy::DEBOUNCED.min_reclaimable_bytes);
        assert_eq!(
            db.compact_if_needed(SqliteCompactPolicy::DEBOUNCED)
                .unwrap(),
            0
        );
        assert_eq!(db.sqlite_freelist_bytes().unwrap(), before);
        assert_eq!(
            db.compact_if_needed(SqliteCompactPolicy::FORCE).unwrap(),
            before
        );
    }

    #[test]
    fn migration_v10_to_v11_drops_translation_tables_and_preserves_clipboard_and_preferences() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                id: "clip-1".into(),
                kind: "text".into(),
                text: "Keep this clipboard item".into(),
                date: "2026-11-24T12:00:00Z".into(),
                is_favorite: true,
                is_pinned: false,
                source_app: Some(
                    serde_json::json!({"name": "Notes", "bundleId": "com.apple.Notes"}),
                ),
                image_path: None,
                fingerprint: crate::clipboard::fingerprint("text", b"Keep this clipboard item"),
            })
            .unwrap();
            db.preference_set("ui_locale", "zh-CN").unwrap();
            // Simulate legacy v10 schema with translation_records & translation preferences.
            db.connection
                .execute_batch(
                    "CREATE TABLE translation_records (
                        sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, created_at INTEGER NOT NULL,
                        record_json TEXT NOT NULL, engine TEXT NOT NULL, is_favorite INTEGER NOT NULL, is_pinned INTEGER NOT NULL,
                        source_app_id INTEGER REFERENCES source_apps(id),
                        source_folded TEXT NOT NULL, primary_folded TEXT NOT NULL, secondary_folded TEXT NOT NULL
                    );
                    CREATE VIRTUAL TABLE translation_search USING fts5(source_folded, primary_folded, secondary_folded, content='translation_records', content_rowid='sequence');
                    INSERT INTO source_apps(payload) VALUES('{\"name\":\"TranslationOnly\"}');
                    INSERT INTO translation_records(id, created_at, record_json, engine, is_favorite, is_pinned, source_app_id, source_folded, primary_folded, secondary_folded)
                        VALUES('tr-1', 1, '{}', 'edge', 0, 0, last_insert_rowid(), 'hi', '你好', '');
                    INSERT OR REPLACE INTO preferences(key, value) VALUES('translation_history_policy', '{\"limit\":500}');
                    INSERT OR REPLACE INTO preferences(key, value) VALUES('translation_preview_lines', '2');
                    PRAGMA user_version = 10;",
                )
                .unwrap();
        }

        let db = HistoryDatabase::open(&fixture.0).unwrap();
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);
        for dropped in ["translation_records", "translation_search"] {
            let exists: bool = db
                .connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = ?1)",
                    [dropped],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(!exists, "{dropped} must be dropped in v11");
        }
        assert_eq!(db.preference("translation_history_policy").unwrap(), None);
        assert_eq!(db.preference("translation_preview_lines").unwrap(), None);
        assert_eq!(
            db.preference("ui_locale").unwrap().as_deref(),
            Some("zh-CN")
        );
        let clip = db.clipboard_record("clip-1").unwrap();
        assert_eq!(clip.text, "Keep this clipboard item");
        assert!(clip.is_favorite);
    }

    #[test]
    fn future_schema_version_is_rejected() {
        let fixture = Fixture::new();
        {
            let db = HistoryDatabase::open(&fixture.0).unwrap();
            db.connection
                .pragma_update(None, "user_version", VERSION + 1)
                .unwrap();
        }
        assert_eq!(
            HistoryDatabase::open(&fixture.0).err().as_deref(),
            Some("storage_version")
        );
    }

    #[test]
    fn migration_v12_to_v13_adds_directory_paths_column_and_preserves_records() {
        let fixture = Fixture::new();
        let folder = std::env::temp_dir()
            .join("nami-synthetic")
            .join("folder")
            .to_string_lossy()
            .into_owned();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            let text = serde_json::to_string(&vec![&folder]).unwrap();
            db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                id: "legacy-dir".into(),
                kind: "files".into(),
                fingerprint: crate::clipboard::fingerprint("files", text.as_bytes()),
                text,
                date: "2026-11-27T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
            })
            .unwrap();
            db.connection
                .execute_batch(
                    "ALTER TABLE clipboard_contents DROP COLUMN directory_paths;
                     PRAGMA user_version = 12;",
                )
                .unwrap();
        }
        let mut db = HistoryDatabase::open(&fixture.0).unwrap();
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);
        assert!(db
            .clipboard_directory_paths("legacy-dir")
            .unwrap()
            .is_empty());
        db.clipboard_set_directory_paths("legacy-dir", std::slice::from_ref(&folder))
            .unwrap();
        assert_eq!(
            db.clipboard_directory_paths("legacy-dir").unwrap(),
            vec![folder]
        );
    }

    #[test]
    fn migration_v13_to_v14_backfills_text_subtypes_and_preserves_records() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            for (id, text) in [
                ("legacy-plain", "Plain note"),
                ("legacy-link", "https://example.test/docs?a=1"),
                ("legacy-email", "team@example.test"),
                ("legacy-color", "#ff6b00"),
                ("legacy-num", "#2026"),
            ] {
                db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "text".into(),
                    fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
                    text: text.into(),
                    date: "2026-12-01T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })
                .unwrap();
            }
            db.connection
                .execute_batch(
                    "DROP INDEX IF EXISTS clipboard_kind_subtype_order;
                     DROP INDEX IF EXISTS clipboard_kind_subtype_favorites;
                     DROP INDEX IF EXISTS clipboard_kind_subtype_favorites_order;
                     ALTER TABLE clipboard_records DROP COLUMN text_subtype;
                     PRAGMA user_version = 13;",
                )
                .unwrap();
        }
        let db = HistoryDatabase::open(&fixture.0).unwrap();
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);
        assert_eq!(
            db.clipboard_page_filtered("", false, Some("link"), None, 20)
                .unwrap()
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["legacy-link"]
        );
        assert_eq!(
            db.clipboard_page_filtered("", false, Some("email"), None, 20)
                .unwrap()
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["legacy-email"]
        );
        assert_eq!(
            db.clipboard_page_filtered("", false, Some("color"), None, 20)
                .unwrap()
                .records
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["legacy-color"]
        );
        let text_records = db
            .clipboard_page_filtered("", false, Some("text"), None, 20)
            .unwrap()
            .records;
        let mut all_text_ids: Vec<_> = text_records.iter().map(|r| r.id.as_str()).collect();
        all_text_ids.sort();
        assert_eq!(
            all_text_ids,
            vec![
                "legacy-color",
                "legacy-email",
                "legacy-link",
                "legacy-num",
                "legacy-plain"
            ]
        );
        let mut plain_ids: Vec<_> = text_records
            .iter()
            .filter(|r| r.text_subtype.is_none())
            .map(|r| r.id.as_str())
            .collect();
        plain_ids.sort();
        assert_eq!(plain_ids, vec!["legacy-num", "legacy-plain"]);
    }

    #[test]
    fn migration_v14_to_v15_reclassifies_www_mailto_and_false_positives() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            for (id, text, stale_subtype) in [
                ("www-link", "www.github.com/atheboron/nami", ""),
                ("bare-domain", "github.com/atheboron/nami", ""),
                ("ftp-link", "ftp://ftp.example.com/pub", ""),
                ("mailto-email", "mailto:team@example.com", ""),
                ("false-email", "react@19.3.1", "email"),
                ("false-link-int", "http://12345", "link"),
                ("false-link-paren", "https://example.com)", "link"),
                ("file-md", "README.md", "link"),
            ] {
                db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "text".into(),
                    fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
                    text: text.into(),
                    date: "2026-12-02T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })
                .unwrap();
                db.connection
                    .execute(
                        "UPDATE clipboard_records SET text_subtype=?1 WHERE id=?2",
                        rusqlite::params![stale_subtype, id],
                    )
                    .unwrap();
            }
            db.connection
                .pragma_update(None, "user_version", 14)
                .unwrap();
        }
        let db = HistoryDatabase::open(&fixture.0).unwrap();
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);

        let mut link_ids: Vec<_> = db
            .clipboard_page_filtered("", false, Some("link"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        link_ids.sort();
        assert_eq!(link_ids, vec!["www-link"]);

        let email_ids: Vec<_> = db
            .clipboard_page_filtered("", false, Some("email"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(email_ids, vec!["mailto-email"]);

        let text_records = db
            .clipboard_page_filtered("", false, Some("text"), None, 20)
            .unwrap()
            .records;
        let mut plain_ids: Vec<_> = text_records
            .iter()
            .filter(|r| r.text_subtype.is_none())
            .map(|r| r.id.clone())
            .collect();
        plain_ids.sort();
        assert_eq!(
            plain_ids,
            vec![
                "bare-domain",
                "false-email",
                "false-link-int",
                "false-link-paren",
                "file-md",
                "ftp-link"
            ]
        );
        assert_eq!(text_records.len(), 8);
    }

    #[test]
    fn quick_check_passes_on_valid_db_and_rejects_integrity_violation() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                id: "valid-row".into(),
                kind: "text".into(),
                text: "Hello".into(),
                date: "2026-12-04T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: crate::clipboard::fingerprint("text", b"Hello"),
            })
            .unwrap();
            db.quick_check().unwrap();
            db.checkpoint_truncate();
            db.connection
                .execute_batch(
                    "PRAGMA ignore_check_constraints = ON;
                     UPDATE clipboard_records SET text_subtype = 'invalid_subtype' WHERE id = 'valid-row';",
                )
                .unwrap();
        }
        let reopened = HistoryDatabase::open(&fixture.0).unwrap();
        assert_eq!(reopened.quick_check().unwrap_err(), "storage_corrupt");
    }

    #[test]
    fn migration_v13_to_v16_runs_backfill_once_and_classifies_all_subtypes() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            for (id, text) in [
                ("plain-note", "Plain note"),
                ("https-link", "https://example.test/docs?a=1"),
                ("www-link", "www.github.com/atheboron/nami"),
                ("bare-domain", "github.com/atheboron/nami"),
                ("ftp-link", "ftp://ftp.example.com/pub"),
                ("email-addr", "team@example.test"),
                ("mailto-email", "mailto:team@example.com"),
                ("hex-color", "#ff6b00"),
                ("short-num", "#2026"),
                ("false-email", "react@19.3.1"),
                ("false-link-int", "http://12345"),
                ("false-link-paren", "https://example.com)"),
                ("file-md", "README.md"),
            ] {
                db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "text".into(),
                    fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
                    text: text.into(),
                    date: "2026-12-01T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })
                .unwrap();
            }
            db.connection
                .execute_batch(
                    "DROP INDEX IF EXISTS clipboard_kind_subtype_order;
                     DROP INDEX IF EXISTS clipboard_kind_subtype_favorites;
                     DROP INDEX IF EXISTS clipboard_kind_subtype_favorites_order;
                     ALTER TABLE clipboard_records DROP COLUMN text_subtype;
                     PRAGMA user_version = 13;",
                )
                .unwrap();
        }

        BACKFILL_TEXT_SUBTYPE_RUNS.with(|runs| runs.set(0));
        let db = HistoryDatabase::open(&fixture.0).unwrap();
        assert_eq!(
            BACKFILL_TEXT_SUBTYPE_RUNS.with(|runs| runs.get()),
            1,
            "v13 -> v16 migration must run backfill_text_subtypes only once"
        );
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);

        let ids_for = |subtype: &str| {
            let mut ids: Vec<_> = db
                .clipboard_page_filtered("", false, Some(subtype), None, 20)
                .unwrap()
                .records
                .into_iter()
                .map(|r| r.id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(ids_for("link"), vec!["https-link", "www-link"]);
        assert_eq!(ids_for("email"), vec!["email-addr", "mailto-email"]);
        assert_eq!(ids_for("color"), vec!["hex-color"]);
        let all_text = ids_for("text");
        assert_eq!(all_text.len(), 13);
        let mut plain_ids: Vec<_> = db
            .clipboard_page_filtered("", false, Some("text"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .filter(|r| r.text_subtype.is_none())
            .map(|r| r.id)
            .collect();
        plain_ids.sort();
        assert_eq!(
            plain_ids,
            vec![
                "bare-domain",
                "false-email",
                "false-link-int",
                "false-link-paren",
                "file-md",
                "ftp-link",
                "plain-note",
                "short-num",
            ]
        );

        // Standalone migrate_v14 remains self-contained when invoked directly.
        let standalone_fixture = Fixture::new();
        {
            let mut standalone_db = HistoryDatabase::open(&standalone_fixture.0).unwrap();
            standalone_db
                .clipboard_insert(&crate::clipboard::ClipboardRecord {
                    id: "standalone-link".into(),
                    kind: "text".into(),
                    fingerprint: crate::clipboard::fingerprint(
                        "text",
                        b"https://example.test/standalone",
                    ),
                    text: "https://example.test/standalone".into(),
                    date: "2026-12-01T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })
                .unwrap();
            standalone_db
                .connection
                .execute_batch(
                    "DROP INDEX IF EXISTS clipboard_kind_subtype_order;
                     DROP INDEX IF EXISTS clipboard_kind_subtype_favorites;
                     DROP INDEX IF EXISTS clipboard_kind_subtype_favorites_order;
                     ALTER TABLE clipboard_records DROP COLUMN text_subtype;
                     PRAGMA user_version = 13;",
                )
                .unwrap();
            BACKFILL_TEXT_SUBTYPE_RUNS.with(|runs| runs.set(0));
            migrate_v14(&mut standalone_db.connection).unwrap();
            assert_eq!(BACKFILL_TEXT_SUBTYPE_RUNS.with(|runs| runs.get()), 1);
            let subtype: String = standalone_db
                .connection
                .query_row(
                    "SELECT text_subtype FROM clipboard_records WHERE id = 'standalone-link'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(subtype, "link");
        }
    }

    #[test]
    fn v19_externalizes_large_text_and_formatting_blobs() {
        let fixture = Fixture::new();
        let large_text = format!("BIG_BLOB_HEADER_{}_END", "x".repeat(120 * 1024));
        let large_html = format!("<p>{}</p>", "h".repeat(110 * 1024)).into_bytes();
        let small_rtf = b"{\\rtf1 small}".to_vec();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            let blob_root = db
                .blob_root()
                .expect("file-backed db has blob root")
                .to_path_buf();
            db.clipboard_insert_capture(
                &crate::clipboard::ClipboardRecord {
                    id: "large-blob-rec".into(),
                    kind: "text".into(),
                    text: large_text.clone(),
                    date: "2026-12-10T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                    fingerprint: crate::clipboard::fingerprint("text", large_text.as_bytes()),
                },
                None,
                Some(&crate::clipboard::ClipboardTextFormatting {
                    html: Some(large_html.clone()),
                    rtf: Some(small_rtf.clone()),
                }),
            )
            .unwrap();

            // Verify SQLite inline text/html were externalized to disk while search_folded & metadata remain.
            let (inline_text, text_blob, text_bytes): (String, Option<String>, i64) = db
                .connection
                .query_row(
                    "SELECT c.text, c.text_blob_path, c.text_blob_bytes FROM clipboard_contents c JOIN clipboard_records r USING(sequence) WHERE r.id='large-blob-rec'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert!(inline_text.is_empty());
            assert!(text_blob
                .as_deref()
                .is_some_and(crate::clipboard::valid_blob_name));
            assert_eq!(text_bytes as usize, large_text.len());
            assert!(blob_root.join(text_blob.as_ref().unwrap()).is_file());

            // Transparent hydration for record, detail, formatting, search, and breakdown.
            assert_eq!(
                db.clipboard_record("large-blob-rec").unwrap().text,
                large_text
            );
            assert_eq!(
                db.clipboard_detail("large-blob-rec").unwrap().text,
                large_text
            );
            let fmt = db
                .clipboard_text_formatting("large-blob-rec")
                .unwrap()
                .unwrap();
            assert_eq!(fmt.html.as_deref(), Some(large_html.as_slice()));
            assert_eq!(fmt.rtf.as_deref(), Some(small_rtf.as_slice()));
            assert_eq!(
                db.clipboard_page_filtered("BIG_BLOB_HEADER", false, None, None, 10)
                    .unwrap()
                    .records
                    .len(),
                1
            );
            let breakdown = db.clipboard_storage_breakdown().unwrap();
            assert!(breakdown.text.bytes >= (large_text.len() + large_html.len()) as u64);

            // Deleting record leaves blobs eligible for orphan cleanup.
            db.clipboard_update("large-blob-rec", "delete").unwrap();
            let refs = db.referenced_clipboard_blobs().unwrap();
            assert!(refs.is_empty());
            let (removed, _) = unlink_orphan_clipboard_blobs(&blob_root, &refs, Duration::ZERO);
            assert_eq!(removed, 2);
        }
    }

    #[test]
    fn wal_read_only_connection_reads_live_writes_and_blocks_mutations() {
        let dir = std::env::temp_dir().join(format!("nami_p4_wal_ro_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("nami.sqlite3");
        let mut writer = HistoryDatabase::open(&db_path).unwrap();
        let reader = HistoryDatabase::open_read_only(&db_path).unwrap();

        let make_rec = |id: &str, text: &str| crate::clipboard::ClipboardRecord {
            id: id.into(),
            kind: "text".into(),
            text: text.into(),
            date: "2026-12-01T00:00:00.000Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
        };

        assert_eq!(
            reader
                .clipboard_page("", false, None, 50)
                .unwrap()
                .total_records,
            0
        );
        writer.clipboard_insert(&make_rec("r1", "alpha")).unwrap();
        writer.clipboard_insert(&make_rec("r2", "beta")).unwrap();

        // Reader observes committed WAL writes immediately and computes live total_records.
        let page = reader.clipboard_page("", false, None, 50).unwrap();
        assert_eq!(page.total_records, 2);
        assert_eq!(page.records.len(), 2);

        // Mutations on the read-only connection are rejected by PRAGMA query_only = ON.
        let mut ro_mut = HistoryDatabase::open_read_only(&db_path).unwrap();
        assert!(ro_mut.clipboard_insert(&make_rec("r3", "gamma")).is_err());

        drop(ro_mut);
        drop(reader);
        drop(writer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v20_migrates_partial_indexes_and_incremental_vacuum() {
        let dir = std::env::temp_dir().join(format!("nami_p5_v20_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("nami.sqlite3");
        let img_root = dir.join("resources").join("clipboard-images");
        std::fs::create_dir_all(&img_root).unwrap();

        // Build a DB then downgrade it to an authentic pre-v20 state (user_version = 19, auto_vacuum = NONE).
        {
            let mut db = HistoryDatabase::open(&db_path).unwrap();
            let text = format!("v20-needle-phrase {}", "alpha beta gamma ".repeat(10_000));
            let rec = crate::clipboard::ClipboardRecord {
                id: "v20-rec".into(),
                kind: "text".into(),
                text: text.clone(),
                date: "2026-12-01T00:00:00.000Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
            };
            db.clipboard_insert(&rec).unwrap();
            db.connection
                .execute_batch(
                    "DROP INDEX IF EXISTS clipboard_text_blob_resources;
                     DROP INDEX IF EXISTS clipboard_html_blob_resources;
                     DROP INDEX IF EXISTS clipboard_rtf_blob_resources;
                     DROP INDEX IF EXISTS clipboard_source_app_refs;
                     PRAGMA auto_vacuum = NONE;
                     VACUUM;
                     PRAGMA user_version = 19;",
                )
                .unwrap();
            let before_auto_vacuum: i64 = db
                .connection
                .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
                .unwrap();
            assert_eq!(before_auto_vacuum, 0);
        }

        // Reopen triggers migrate_v20.
        let db = HistoryDatabase::open(&db_path).unwrap();
        let user_version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(user_version, VERSION);
        let auto_vacuum: i64 = db
            .connection
            .pragma_query_value(None, "auto_vacuum", |row| row.get(0))
            .unwrap();
        assert_eq!(auto_vacuum, 2);
        for index_name in [
            "clipboard_text_blob_resources",
            "clipboard_html_blob_resources",
            "clipboard_rtf_blob_resources",
            "clipboard_source_app_refs",
        ] {
            let exists: bool = db
                .connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
                    [index_name],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(exists, "missing v20 index {index_name}");
        }
        // Substring search still works identically under detail=none.
        let page = db.clipboard_page("v20-needle", false, None, 10).unwrap();
        assert_eq!(page.total_records, 1);
        assert_eq!(page.records[0].id, "v20-rec");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_v20_to_v21_reclassifies_legacy_ftp_links_as_text() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            for (id, text, stale_subtype) in [
                ("https-link", "https://example.com/docs", "link"),
                ("ftp-link", "ftp://ftp.example.com/pub", "link"),
                ("ftps-link", "ftps://files.example.org/backup", "link"),
                ("plain-note", "Hello", ""),
            ] {
                db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "text".into(),
                    fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
                    text: text.into(),
                    date: "2026-12-13T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })
                .unwrap();
                db.connection
                    .execute(
                        "UPDATE clipboard_records SET text_subtype=?1 WHERE id=?2",
                        rusqlite::params![stale_subtype, id],
                    )
                    .unwrap();
            }
            db.connection
                .pragma_update(None, "user_version", 20)
                .unwrap();
        }
        let db = HistoryDatabase::open(&fixture.0).unwrap();
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);

        let ids_for = |subtype: &str| {
            let mut ids: Vec<_> = db
                .clipboard_page_filtered("", false, Some(subtype), None, 20)
                .unwrap()
                .records
                .into_iter()
                .map(|r| r.id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(ids_for("link"), vec!["https-link"]);
        assert_eq!(
            ids_for("text"),
            vec!["ftp-link", "ftps-link", "https-link", "plain-note"]
        );
    }

    #[test]
    fn migration_v21_to_v22_reclassifies_legacy_bare_domains_and_idn_false_positives_as_text() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            for (id, text, stale_subtype) in [
                ("https-link", "https://example.com/docs", "link"),
                ("www-link", "www.example.com/docs", "link"),
                ("cn-numbered", "4.现有解析器的高频边界补全", "link"),
                ("bare-domain", "github.com/atheboron/nami", "link"),
                ("product-name", "MacBook.Pro", "link"),
                ("www-cn", "www.1.中文", "link"),
                ("plain-note", "Hello", ""),
            ] {
                db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "text".into(),
                    fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
                    text: text.into(),
                    date: "2026-12-15T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })
                .unwrap();
                db.connection
                    .execute(
                        "UPDATE clipboard_records SET text_subtype=?1 WHERE id=?2",
                        rusqlite::params![stale_subtype, id],
                    )
                    .unwrap();
            }
            db.connection
                .pragma_update(None, "user_version", 21)
                .unwrap();
        }
        let db = HistoryDatabase::open(&fixture.0).unwrap();
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);

        let ids_for = |subtype: &str| {
            let mut ids: Vec<_> = db
                .clipboard_page_filtered("", false, Some(subtype), None, 20)
                .unwrap()
                .records
                .into_iter()
                .map(|r| r.id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(ids_for("link"), vec!["https-link", "www-link"]);
        assert_eq!(
            ids_for("text"),
            vec![
                "bare-domain",
                "cn-numbered",
                "https-link",
                "plain-note",
                "product-name",
                "www-cn",
                "www-link",
            ]
        );
    }

    #[test]
    fn migration_v22_to_v23_reclassifies_legacy_email_false_positives_as_text() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            for (id, text, stale_subtype) in [
                ("retina-png", "icon@2x.png", "email"),
                ("path-retina", "/Users/apple/logo@3x.png", "email"),
                ("versioned-md", "draft@v2.md", "email"),
                ("local-host", "root@server.local", "email"),
                ("retina-ai", "logo@2x.ai", "email"),
                ("query-local", "a+b?c%0a@example.test", "email"),
                ("valid-email", "user@example.com", "email"),
                ("valid-ai-email", "support@openai.ai", "email"),
                ("valid-mailto", "mailto:team@example.test", "email"),
                ("valid-link", "https://example.com/docs", "link"),
                ("valid-color", "#ff6b00", "color"),
            ] {
                db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "text".into(),
                    fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
                    text: text.into(),
                    date: "2026-12-15T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })
                .unwrap();
                db.connection
                    .execute(
                        "UPDATE clipboard_records SET text_subtype=?1 WHERE id=?2",
                        rusqlite::params![stale_subtype, id],
                    )
                    .unwrap();
            }
            db.connection
                .pragma_update(None, "user_version", 22)
                .unwrap();
        }
        let db = HistoryDatabase::open(&fixture.0).unwrap();
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);

        let ids_for = |subtype: &str| {
            let mut ids: Vec<_> = db
                .clipboard_page_filtered("", false, Some(subtype), None, 20)
                .unwrap()
                .records
                .into_iter()
                .map(|r| r.id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(
            ids_for("email"),
            vec!["valid-ai-email", "valid-email", "valid-mailto"]
        );
        assert_eq!(ids_for("link"), vec!["valid-link"]);
        assert_eq!(ids_for("color"), vec!["valid-color"]);
        let mut plain_ids: Vec<_> = db
            .clipboard_page_filtered("", false, Some("text"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .filter(|r| r.text_subtype.is_none())
            .map(|r| r.id)
            .collect();
        plain_ids.sort();
        assert_eq!(
            plain_ids,
            vec![
                "local-host",
                "path-retina",
                "query-local",
                "retina-ai",
                "retina-png",
                "versioned-md",
            ]
        );
        assert_eq!(ids_for("text").len(), 11);
    }

    #[test]
    fn migration_v23_to_v24_reclassifies_tightened_link_email_and_color_edge_cases() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            for (id, text, stale_subtype) in [
                ("www-conf", "www.example.conf", "link"),
                ("unmatched-brace", "https://example.com}", "link"),
                ("emoji-tld", "https://foo.🎉", "link"),
                ("zw-link", "https://exa\u{200b}mple.com", "link"),
                ("zw-email", "user@\u{200b}example.com", "email"),
                ("issue-123", "#123", "color"),
                ("http-404", "#404", "color"),
                ("date-tag", "#20261215", "color"),
                ("trailing-dot-rgb", "rgb(255., 0, 0)", "color"),
                ("valid-gray", "#333", "color"),
                ("valid-hex8", "#00000080", "color"),
                (
                    "valid-template-url",
                    "https://example.com/users/{id}",
                    "link",
                ),
                ("valid-email", "user@example.com", "email"),
            ] {
                db.clipboard_insert(&crate::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "text".into(),
                    fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
                    text: text.into(),
                    date: "2026-12-15T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })
                .unwrap();
                db.connection
                    .execute(
                        "UPDATE clipboard_records SET text_subtype=?1 WHERE id=?2",
                        rusqlite::params![stale_subtype, id],
                    )
                    .unwrap();
            }
            db.connection
                .pragma_update(None, "user_version", 23)
                .unwrap();
        }
        let db = HistoryDatabase::open(&fixture.0).unwrap();
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);

        let ids_for = |subtype: &str| {
            let mut ids: Vec<_> = db
                .clipboard_page_filtered("", false, Some(subtype), None, 20)
                .unwrap()
                .records
                .into_iter()
                .map(|r| r.id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(ids_for("link"), vec!["valid-template-url"]);
        assert_eq!(ids_for("email"), vec!["valid-email"]);
        assert_eq!(ids_for("color"), vec!["valid-gray", "valid-hex8"]);
        let mut plain_ids: Vec<_> = db
            .clipboard_page_filtered("", false, Some("text"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .filter(|r| r.text_subtype.is_none())
            .map(|r| r.id)
            .collect();
        plain_ids.sort();
        assert_eq!(
            plain_ids,
            vec![
                "date-tag",
                "emoji-tld",
                "http-404",
                "issue-123",
                "trailing-dot-rgb",
                "unmatched-brace",
                "www-conf",
                "zw-email",
                "zw-link",
            ]
        );
        assert_eq!(ids_for("text").len(), 13);
    }

    #[test]
    fn migration_v25_to_v26_backfills_is_image_file_and_coexists_in_image_and_files_filters() {
        let fixture = Fixture::new();
        let dir = fixture.0.parent().unwrap();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            let single_img = serde_json::to_string(&[dir.join("photo.png")]).unwrap();
            let single_txt = serde_json::to_string(&[dir.join("notes.txt")]).unwrap();
            let multi_img = serde_json::to_string(&[dir.join("a.png"), dir.join("b.jpg")]).unwrap();
            let dir_img_name = dir.join("folder.png").to_string_lossy().into_owned();
            let dir_img = serde_json::to_string(&[&dir_img_name]).unwrap();

            for (id, kind, text, dirs, image_path) in [
                (
                    "pixel-img",
                    "image",
                    String::new(),
                    None,
                    Some("origin/00/pixel.png".into()),
                ),
                ("single-img-file", "files", single_img, None, None),
                ("single-txt-file", "files", single_txt, None, None),
                ("multi-img-files", "files", multi_img, None, None),
                ("dir-png", "files", dir_img, Some(vec![dir_img_name]), None),
            ] {
                let rec = crate::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: kind.into(),
                    fingerprint: crate::clipboard::fingerprint(kind, text.as_bytes()),
                    text,
                    date: "2026-12-18T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path,
                };
                db.clipboard_insert_capture_with_dirs(&rec, None, None, dirs.as_deref())
                    .unwrap();
            }
            db.connection
                .execute_batch(
                    "DROP INDEX IF EXISTS clipboard_image_filter_order;
                     DROP INDEX IF EXISTS clipboard_image_filter_favorites;
                     DROP INDEX IF EXISTS clipboard_image_filter_favorites_order;
                     ALTER TABLE clipboard_records DROP COLUMN is_image_file;
                     PRAGMA user_version = 25;",
                )
                .unwrap();
        }
        let db = HistoryDatabase::open(&fixture.0).unwrap();
        let version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, VERSION);

        let ids_for = |kind: &str| {
            let mut ids: Vec<_> = db
                .clipboard_page_filtered("", false, Some(kind), None, 20)
                .unwrap()
                .records
                .into_iter()
                .map(|r| r.id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(ids_for("image"), vec!["pixel-img", "single-img-file"]);
        assert_eq!(
            ids_for("files"),
            vec![
                "dir-png",
                "multi-img-files",
                "single-img-file",
                "single-txt-file"
            ]
        );
        let single_summary = db
            .clipboard_page_filtered("", false, Some("image"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .find(|r| r.id == "single-img-file")
            .unwrap();
        assert!(single_summary.is_image_file);
        assert!(
            db.clipboard_detail("single-img-file")
                .unwrap()
                .is_image_file
        );
        assert!(!db.clipboard_detail("dir-png").unwrap().is_image_file);
        assert!(
            !db.clipboard_detail("multi-img-files")
                .unwrap()
                .is_image_file
        );
        assert!(
            !db.clipboard_detail("single-txt-file")
                .unwrap()
                .is_image_file
        );
    }

    #[test]
    fn count_cache_seeds_tracks_filters_and_invalidates_on_writes_and_data_version() {
        let fixture = Fixture::new();
        let mut writer = HistoryDatabase::open(&fixture.0).unwrap();
        let make_text =
            |id: &str, text: &str, pinned: bool, fav: bool| crate::clipboard::ClipboardRecord {
                id: id.into(),
                kind: "text".into(),
                text: text.into(),
                date: "2026-12-20T00:00:00.000Z".into(),
                is_favorite: fav,
                is_pinned: pinned,
                source_app: None,
                image_path: None,
                fingerprint: crate::clipboard::fingerprint("text", text.as_bytes()),
            };
        writer
            .clipboard_insert(&make_text("pin-1", "alpha needle pinned", true, false))
            .unwrap();
        writer
            .clipboard_insert(&make_text("ord-1", "alpha needle 1", false, true))
            .unwrap();
        writer
            .clipboard_insert(&make_text("ord-2", "alpha needle 2", false, false))
            .unwrap();
        writer
            .clipboard_insert(&make_text("ord-3", "alpha needle 3", false, false))
            .unwrap();

        let reader = HistoryDatabase::open_read_only(&fixture.0).unwrap();
        reader.seed_read_only_total_cache(writer.clipboard_total_records());
        assert_eq!(reader.cached_count(&CountCacheKey::unfiltered()), Some(4));

        // Filtered tab total is cached and bounded to 16 entries.
        let fav_page = reader
            .clipboard_page_filtered("", true, None, None, 10)
            .unwrap();
        assert_eq!(fav_page.total_records, 1);
        let fav_key = CountCacheKey {
            favorites_only: true,
            ..CountCacheKey::unfiltered()
        };
        assert_eq!(reader.cached_count(&fav_key), Some(1));
        for idx in 0..20 {
            reader.store_cached_count(
                CountCacheKey {
                    query: format!("q-{idx}"),
                    ..CountCacheKey::unfiltered()
                },
                idx,
            );
        }
        assert!(reader.count_cache.borrow().len() <= COUNT_CACHE_CAPACITY);

        // Mixed-mode pagination past pinned records skips pinned rows and keeps exact total.
        let page1 = reader
            .clipboard_keyset_page(
                "alpha needle",
                false,
                None,
                None,
                None,
                2,
                crate::clipboard::ClipboardSearchOptions::default(),
                crate::clipboard::ClipboardPageDirection::Older,
            )
            .unwrap();
        assert_eq!(page1.page.total_records, 4);
        assert_eq!(page1.page.records.len(), 2);
        assert!(page1.page.records[0].is_pinned);
        assert!(!page1.page.records[1].is_pinned);
        let page2 = reader
            .clipboard_keyset_page(
                "alpha needle",
                false,
                None,
                None,
                page1.page.cursor.as_ref(),
                2,
                crate::clipboard::ClipboardSearchOptions::default(),
                crate::clipboard::ClipboardPageDirection::Older,
            )
            .unwrap();
        assert_eq!(page2.page.total_records, 4);
        assert_eq!(page2.page.records.len(), 2);
        assert!(page2.page.records.iter().all(|rec| !rec.is_pinned));

        // Writer mutation bumps data_version and invalidates reader cache on next sync.
        writer
            .clipboard_insert(&make_text("ord-4", "alpha needle 4", false, true))
            .unwrap();
        let fav_after = reader
            .clipboard_page_filtered("", true, None, None, 10)
            .unwrap();
        assert_eq!(fav_after.total_records, 2);
        assert_eq!(
            reader
                .clipboard_page("", false, None, 10)
                .unwrap()
                .total_records,
            5
        );
    }

    #[test]
    fn all_preferences_preview_source_and_detail_subtype_work() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.preference_set("ui_locale", "zh-CN").unwrap();
        let prefs = db.all_preferences().unwrap();
        assert_eq!(prefs.get("ui_locale").map(String::as_str), Some("zh-CN"));
        assert!(prefs.contains_key("translation_engine"));

        // Corrupt source_apps JSON does not break lightweight preview_source lookup.
        let sample_path = std::env::temp_dir()
            .join("sample.png")
            .to_string_lossy()
            .into_owned();
        let sample_paths_json = serde_json::to_string(&vec![sample_path.clone()]).unwrap();
        let file_rec = crate::clipboard::ClipboardRecord {
            id: "file-preview".into(),
            kind: "files".into(),
            text: sample_paths_json.clone(),
            date: "2026-12-20T00:00:00.000Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: Some(serde_json::json!({"name": "Finder"})),
            image_path: None,
            fingerprint: crate::clipboard::fingerprint("files", sample_paths_json.as_bytes()),
        };
        db.clipboard_insert(&file_rec).unwrap();
        db.connection
            .execute("UPDATE source_apps SET payload='{broken-json'", [])
            .unwrap();
        assert_eq!(
            db.clipboard_preview_source("file-preview").unwrap(),
            ClipboardPreviewSource::LocalFiles {
                paths: vec![sample_path],
            }
        );

        // clipboard_detail reads stored text_subtype column directly.
        let text_rec = crate::clipboard::ClipboardRecord {
            id: "link-rec".into(),
            kind: "text".into(),
            text: "https://example.com".into(),
            date: "2026-12-20T00:00:01.000Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: crate::clipboard::fingerprint("text", b"https://example.com"),
        };
        db.clipboard_insert(&text_rec).unwrap();
        db.connection
            .execute(
                "UPDATE clipboard_records SET text_subtype='email' WHERE id='link-rec'",
                [],
            )
            .unwrap();
        assert_eq!(
            db.clipboard_detail("link-rec")
                .unwrap()
                .text_subtype
                .as_deref(),
            Some("email")
        );
    }

    #[test]
    fn open_heals_missing_filter_indexes_on_current_version_and_readonly_degrades_safely() {
        let fixture = Fixture::new();
        let dir = fixture.0.parent().unwrap();
        let single_img = serde_json::to_string(&[dir.join("photo.png")]).unwrap();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            for (id, kind, text, image_path, is_favorite) in [
                (
                    "pixel-img",
                    "image",
                    String::new(),
                    Some("origin/00/pixel.png".into()),
                    false,
                ),
                (
                    "fav-pixel-img",
                    "image",
                    String::new(),
                    Some("origin/00/fav.png".into()),
                    true,
                ),
                ("single-img-file", "files", single_img, None, true),
                ("plain-text", "text", "hello world".into(), None, false),
            ] {
                let rec = crate::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: kind.into(),
                    fingerprint: crate::clipboard::fingerprint(
                        kind,
                        format!("{id}:{text}").as_bytes(),
                    ),
                    text,
                    date: "2026-12-25T00:00:00Z".into(),
                    is_favorite,
                    is_pinned: false,
                    source_app: None,
                    image_path,
                };
                db.clipboard_insert(&rec).unwrap();
            }
            // Simulate a torn v27 database where PRAGMA user_version == VERSION
            // but post-v25 filter indexes are missing.
            db.connection
                .execute_batch(
                    "DROP INDEX IF EXISTS clipboard_image_filter_order;
                     DROP INDEX IF EXISTS clipboard_image_filter_favorites;
                     DROP INDEX IF EXISTS clipboard_image_filter_favorites_order;
                     DROP INDEX IF EXISTS clipboard_nonempty_titles;",
                )
                .unwrap();
            assert!(!clipboard::has_all_filter_indexes(&db.connection).unwrap());
        }

        // Read-only queries on an unhealed DB degrade safely instead of failing with no such index.
        {
            let reader = HistoryDatabase::open_read_only(&fixture.0).unwrap();
            let flags = reader.schema_flags().unwrap();
            assert!(!flags.has_image_filter_order_index);
            assert!(!flags.has_image_filter_favorites_index);
            assert!(!flags.has_image_filter_favorites_order_index);

            let mut all_images: Vec<_> = reader
                .clipboard_page_filtered("", false, Some("image"), None, 20)
                .unwrap()
                .records
                .into_iter()
                .map(|r| r.id)
                .collect();
            all_images.sort();
            assert_eq!(
                all_images,
                vec!["fav-pixel-img", "pixel-img", "single-img-file"]
            );

            let mut fav_images: Vec<_> = reader
                .clipboard_page_filtered("", true, Some("image"), None, 20)
                .unwrap()
                .records
                .into_iter()
                .map(|r| r.id)
                .collect();
            fav_images.sort();
            assert_eq!(fav_images, vec!["fav-pixel-img", "single-img-file"]);
        }

        // Opening the writable DB at current user_version heals all missing filter indexes.
        let healed = HistoryDatabase::open(&fixture.0).unwrap();
        assert!(clipboard::has_all_filter_indexes(&healed.connection).unwrap());
        let healed_flags = healed.schema_flags().unwrap();
        assert!(healed_flags.has_image_filter_order_index);
        assert!(healed_flags.has_image_filter_favorites_index);
        assert!(healed_flags.has_image_filter_favorites_order_index);
        assert!(clipboard::has_index(&healed.connection, "clipboard_nonempty_titles").unwrap());

        let mut all_images: Vec<_> = healed
            .clipboard_page_filtered("", false, Some("image"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        all_images.sort();
        assert_eq!(
            all_images,
            vec!["fav-pixel-img", "pixel-img", "single-img-file"]
        );
    }

    #[test]
    fn migrate_v26_creates_image_filter_indexes_atomically() {
        let mut db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        db.connection
            .execute_batch(
                "DROP INDEX IF EXISTS clipboard_image_filter_order;
                 DROP INDEX IF EXISTS clipboard_image_filter_favorites;
                 DROP INDEX IF EXISTS clipboard_image_filter_favorites_order;
                 ALTER TABLE clipboard_records DROP COLUMN is_image_file;
                 PRAGMA user_version = 25;",
            )
            .unwrap();
        migrate_v26(&mut db.connection).unwrap();
        assert!(clipboard::has_index(&db.connection, "clipboard_image_filter_order").unwrap());
        assert!(clipboard::has_index(&db.connection, "clipboard_image_filter_favorites").unwrap());
        assert!(
            clipboard::has_index(&db.connection, "clipboard_image_filter_favorites_order").unwrap()
        );
    }

    #[test]
    fn migrate_v28_creates_image_meta_and_persists_dimensions_and_palette_with_cascade() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            let image = crate::clipboard::ClipboardRecord {
                id: "img-v28".into(),
                kind: "image".into(),
                text: String::new(),
                date: "2026-12-27T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: Some("origin/aa/fake.png".into()),
                fingerprint: "img-v28-fp".into(),
            };
            db.clipboard_insert(&image).unwrap();
            let text = crate::clipboard::ClipboardRecord {
                id: "txt-v28".into(),
                kind: "text".into(),
                text: "plain".into(),
                date: "2026-12-27T00:00:01Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: "txt-v28-fp".into(),
            };
            db.clipboard_insert(&text).unwrap();

            // Simulate a v27 database before v28 migration.
            db.connection
                .execute_batch("DROP TABLE clipboard_image_meta; PRAGMA user_version = 27;")
                .unwrap();
        }

        // Read-only connection against pre-v28 DB degrades safely without clipboard_image_meta.
        {
            let ro = HistoryDatabase::open_read_only(&fixture.0).unwrap();
            assert!(!ro.schema_flags().unwrap().has_image_meta);
            let (detail, _) = ro.clipboard_detail_with_source_id("img-v28").unwrap();
            assert_eq!(detail.width, None);
            assert_eq!(detail.height, None);
            assert_eq!(detail.size, None);
            assert_eq!(detail.image_palette, None);
        }

        // Re-opening writable upgrades cleanly to v28.
        let mut db = HistoryDatabase::open(&fixture.0).unwrap();
        let user_version: i64 = db
            .connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(user_version, VERSION);
        assert!(db.schema_flags().unwrap().has_image_meta);

        // Text records are ignored by image meta setters.
        assert!(!db
            .clipboard_set_image_dimensions("txt-v28", Some(100), Some(100), Some(2048))
            .unwrap());
        assert!(!db
            .clipboard_set_image_palette("txt-v28", &["#112233".into()])
            .unwrap());

        // Missing record IDs return Ok(false) cleanly.
        assert!(!db
            .clipboard_set_image_dimensions("missing-id", Some(100), Some(100), Some(2048))
            .unwrap());
        assert!(!db
            .clipboard_set_image_palette("missing-id", &["#112233".into()])
            .unwrap());

        // Invalid palettes (including empty) are rejected before touching the database.
        assert_eq!(
            db.clipboard_set_image_palette("img-v28", &[]).unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_set_image_palette("img-v28", &["not-a-hex".into()])
                .unwrap_err(),
            "invalid_argument"
        );
        assert_eq!(
            db.clipboard_set_image_palette(
                "img-v28",
                &[
                    "#000001".into(),
                    "#000002".into(),
                    "#000003".into(),
                    "#000004".into(),
                    "#000005".into(),
                    "#000006".into(),
                ],
            )
            .unwrap_err(),
            "invalid_argument"
        );

        // Persisting dimensions and palette preserves each other across partial updates.
        assert!(db
            .clipboard_set_image_dimensions("img-v28", Some(1920), Some(1080), Some(524_288))
            .unwrap());
        assert!(db
            .clipboard_set_image_palette(
                "img-v28",
                &["#1e293b".into(), "#38bdf8".into(), "#1E293B".into()],
            )
            .unwrap());
        // Partial update with None columns preserves existing dimensions/bytes/palette when bytes matches.
        assert!(db
            .clipboard_set_image_dimensions("img-v28", None, None, Some(524_288))
            .unwrap());

        let (detail, _) = db.clipboard_detail_with_source_id("img-v28").unwrap();
        assert_eq!(detail.width, Some(1920));
        assert_eq!(detail.height, Some(1080));
        assert_eq!(detail.size, Some(524_288));
        assert_eq!(
            detail.image_palette,
            Some(vec!["#1E293B".to_string(), "#38BDF8".to_string()])
        );

        // Changing bytes with unknown (None) dimensions must clear stale dimensions rather than
        // locking old dimensions to the new file length.
        assert!(db
            .clipboard_set_image_dimensions("img-v28", None, None, Some(262_144))
            .unwrap());
        let (changed_detail, _) = db.clipboard_detail_with_source_id("img-v28").unwrap();
        assert_eq!(changed_detail.width, None);
        assert_eq!(changed_detail.height, None);
        assert_eq!(changed_detail.size, Some(262_144));
        assert_eq!(
            changed_detail.image_palette,
            Some(vec!["#1E293B".to_string(), "#38BDF8".to_string()])
        );

        // Deleting the record cascades and deletes its clipboard_image_meta row automatically.
        db.clipboard_update("img-v28", "delete").unwrap();
        let remaining_meta: i64 = db
            .connection
            .query_row("SELECT count(*) FROM clipboard_image_meta", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(remaining_meta, 0);
        drop(db);
    }

    #[test]
    fn runtime_corruption_probe_distinguishes_healthy_db_from_corrupt_btree_pages() {
        let dir = std::env::temp_dir().join(format!(
            "nami-runtime-corrupt-probe-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("nami.sqlite3");

        let mut db = HistoryDatabase::open(&db_path).unwrap();
        for idx in 0..40 {
            db.clipboard_insert_text_copy(format!("payload-{idx}-{}", "x".repeat(256)))
                .unwrap();
        }
        assert!(!db.is_database_file_corrupt());
        db.checkpoint_truncate();
        drop(db);

        // Corrupt the tail B-tree page of the database file while leaving the header readable
        // so opening succeeds and runtime corruption is detected on read/quick_check.
        let mut bytes = std::fs::read(&db_path).unwrap();
        let len = bytes.len();
        assert!(len > 8192);
        for b in &mut bytes[len - 4096..] {
            *b ^= 0xA5;
        }
        std::fs::write(&db_path, &bytes).unwrap();

        let corrupt_db = HistoryDatabase::open_read_only(&db_path);
        match corrupt_db {
            Ok(db) => {
                assert!(db.is_database_file_corrupt());
                drop(db);
            }
            Err(err) => {
                assert_eq!(err, "storage_corrupt");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
