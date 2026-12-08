mod backup;
mod clipboard;
mod retention;

pub use backup::{
    decrypt_backup_file, encrypt_backup_file, finalize_backup_snapshot, inspect_backup,
    inspect_backup_with_password, is_encrypted_backup, prepare_backup_import, BackupImportMode,
    BackupImportReport, BackupSummary, PreparedBackupImport, TempFileGuard,
    MAX_BACKUP_PASSWORD_BYTES,
};
pub use clipboard::{
    unlink_orphan_clipboard_images, unlink_pending_clipboard_images, ClipboardStorageBreakdown,
    StorageCategoryUsage,
};

use rusqlite::{Connection, ErrorCode, TransactionBehavior};
use std::{cell::Cell, path::Path, time::Duration};

const APPLICATION_ID: i64 = 0x4E414D49;
const VERSION: i64 = 18;
pub const PAGE_SIZE: usize = 100;

#[derive(Clone, Copy)]
pub(crate) struct SchemaFlags {
    pub(crate) version: i64,
    pub(crate) has_file_representations: bool,
    pub(crate) has_text_formatting: bool,
    pub(crate) has_ocr_original: bool,
    pub(crate) has_directory_paths: bool,
    pub(crate) has_text_subtype: bool,
    pub(crate) has_favorite_order: bool,
    pub(crate) has_bookmark_groups: bool,
}

pub struct HistoryDatabase {
    connection: Connection,
    clipboard_total_records: usize,
    schema_flags: Cell<Option<SchemaFlags>>,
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

impl HistoryDatabase {
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut connection = Connection::open(path).map_err(storage_error)?;
        connection
            .busy_timeout(Duration::from_secs(2))
            .map_err(storage_error)?;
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
        if version < 18 {
            clipboard::migrate_v18(&mut connection)?;
        }
        clipboard::ensure_filter_indexes(&connection)?;
        clipboard::ensure_translation_preferences(&connection)?;
        clipboard::sync_pin_paste_keys(&connection)?;
        clipboard::migrate_legacy_bookmark_colors(&connection)?;
        let clipboard_total_records = connection
            .query_row("SELECT count(*) FROM clipboard_records", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(storage_error)? as usize;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(storage_error)?;
        connection
            .pragma_update(None, "synchronous", "FULL")
            .map_err(storage_error)?;
        connection
            .pragma_update(None, "foreign_keys", true)
            .map_err(storage_error)?;
        connection
            .pragma_update(None, "temp_store", "MEMORY")
            .map_err(storage_error)?;
        connection
            .pragma_update(None, "cache_size", -4_000)
            .map_err(storage_error)?;
        let _ = connection.pragma_update(None, "mmap_size", 268_435_456i64);
        Ok(Self {
            connection,
            clipboard_total_records,
            schema_flags: Cell::new(None),
        })
    }

    pub fn shrink_memory(&self) {
        let _ = self.connection.execute_batch("PRAGMA shrink_memory;");
    }

    pub(crate) fn schema_flags(&self) -> Result<SchemaFlags, String> {
        let version: i64 = self
            .connection
            .pragma_query_value(None, "schema_version", |row| row.get(0))
            .map_err(storage_error)?;
        if let Some(cached) = self.schema_flags.get() {
            if cached.version == version {
                return Ok(cached);
            }
        }
        let flags = SchemaFlags {
            version,
            has_file_representations: clipboard::has_table(
                &self.connection,
                "clipboard_file_representations",
            )?,
            has_text_formatting: clipboard::has_table(
                &self.connection,
                "clipboard_text_formatting",
            )?,
            has_ocr_original: clipboard::has_column(
                &self.connection,
                "clipboard_ocr",
                "original_text",
            )?,
            has_directory_paths: clipboard::has_column(
                &self.connection,
                "clipboard_contents",
                "directory_paths",
            )?,
            has_text_subtype: clipboard::has_column(
                &self.connection,
                "clipboard_records",
                "text_subtype",
            )?,
            has_favorite_order: clipboard::has_column(
                &self.connection,
                "clipboard_records",
                "favorite_order",
            )?,
            has_bookmark_groups: clipboard::has_table(&self.connection, "bookmark_groups")?
                && clipboard::has_column(&self.connection, "clipboard_records", "bookmark_id")?,
        };
        self.schema_flags.set(Some(flags));
        Ok(flags)
    }

    pub fn vacuum_into(&self, target: &Path) -> Result<(), String> {
        let target_str = target.to_str().ok_or("storage_path")?;
        self.connection
            .execute("VACUUM INTO ?1", [target_str])
            .map_err(storage_error)?;
        #[cfg(unix)]
        let file = std::fs::File::open(target).map_err(|_| "storage_unavailable".to_owned())?;
        #[cfg(not(unix))]
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(target)
            .map_err(|_| "storage_unavailable".to_owned())?;
        file.sync_all()
            .map_err(|_| "storage_unavailable".to_owned())?;
        Ok(())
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
        let mut text_ids: Vec<_> = db
            .clipboard_page_filtered("", false, Some("text"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        text_ids.sort();
        assert_eq!(text_ids, vec!["legacy-num", "legacy-plain"]);
    }

    #[test]
    fn migration_v14_to_v15_reclassifies_bare_domains_mailto_and_false_positives() {
        let fixture = Fixture::new();
        {
            let mut db = HistoryDatabase::open(&fixture.0).unwrap();
            for (id, text, stale_subtype) in [
                ("bare-domain", "github.com/aihaipeng/nami", ""),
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
        assert_eq!(link_ids, vec!["bare-domain", "ftp-link"]);

        let email_ids: Vec<_> = db
            .clipboard_page_filtered("", false, Some("email"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(email_ids, vec!["mailto-email"]);

        let mut text_ids: Vec<_> = db
            .clipboard_page_filtered("", false, Some("text"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        text_ids.sort();
        assert_eq!(
            text_ids,
            vec![
                "false-email",
                "false-link-int",
                "false-link-paren",
                "file-md"
            ]
        );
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
                ("bare-domain", "github.com/aihaipeng/nami"),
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
        assert_eq!(
            ids_for("link"),
            vec!["bare-domain", "ftp-link", "https-link"]
        );
        assert_eq!(ids_for("email"), vec!["email-addr", "mailto-email"]);
        assert_eq!(ids_for("color"), vec!["hex-color"]);
        assert_eq!(
            ids_for("text"),
            vec![
                "false-email",
                "false-link-int",
                "false-link-paren",
                "file-md",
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
}
