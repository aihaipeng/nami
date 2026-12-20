use super::{storage_error, HistoryDatabase, APPLICATION_ID, VERSION};
use crate::clipboard;
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM},
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{
    config::DbConfig, limits::Limit, params, Connection, OpenFlags, OptionalExtension, Transaction,
    TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

const BACKUP_FORMAT_VERSION: &str = "1";
const MAX_BACKUP_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_BACKUP_PREFERENCE_ROWS: usize = 512;

const ENCRYPTED_BACKUP_PREFIX: &[u8; 7] = b"NAMIBAK";
const ENCRYPTED_BACKUP_VERSION: u8 = 1;
const KDF_PBKDF2_SHA256: u8 = 1;
const AEAD_AES_256_GCM: u8 = 1;
const ENCRYPTED_HEADER_LEN: usize = 72;
const AEAD_TAG_LEN: usize = 16;
const DEFAULT_PBKDF2_ITERATIONS: u32 = 600_000;
const MIN_PBKDF2_ITERATIONS: u32 = 100_000;
const MAX_PBKDF2_ITERATIONS: u32 = 5_000_000;
const DEFAULT_CHUNK_SIZE: u32 = 1024 * 1024;
const MIN_CHUNK_SIZE: u32 = 4096;
const MAX_CHUNK_SIZE: u32 = 16 * 1024 * 1024;
pub const MAX_BACKUP_PASSWORD_BYTES: usize = 1024;

pub struct TempFileGuard(pub PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct TempStagingDirGuard(PathBuf);

impl TempStagingDirGuard {
    fn create(prefix: &str) -> Result<Self, String> {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4().simple()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .map_err(|_| "backup_import_failed")?;
        }
        #[cfg(not(unix))]
        {
            std::fs::create_dir(&dir).map_err(|_| "backup_import_failed")?;
        }
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempStagingDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn is_non_posix_chmod_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::Unsupported
            | std::io::ErrorKind::PermissionDenied
            | std::io::ErrorKind::InvalidInput
    )
}

fn create_temp_file(path: &Path, require_strict_mode: bool) -> Result<std::fs::File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(path)
        .map_err(|_| "backup_export_failed".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = file.set_permissions(std::fs::Permissions::from_mode(0o600)) {
            if require_strict_mode || !is_non_posix_chmod_error(&error) {
                drop(file);
                let _ = std::fs::remove_file(path);
                return Err("backup_export_failed".into());
            }
        }
    }
    #[cfg(not(unix))]
    let _ = require_strict_mode;
    Ok(file)
}

pub fn create_restricted_temp_file(path: &Path) -> Result<std::fs::File, String> {
    create_temp_file(path, true)
}

fn create_publish_temp_file(path: &Path) -> Result<std::fs::File, String> {
    create_temp_file(path, false)
}

pub fn is_encrypted_backup(path: &Path) -> Result<bool, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| "backup_invalid")?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_BACKUP_FILE_BYTES {
        return Err("backup_invalid".into());
    }
    let mut file = std::fs::File::open(path).map_err(|_| "backup_invalid")?;
    let mut magic = [0u8; 8];
    if file.read(&mut magic).map_err(|_| "backup_invalid")? < 8 {
        return Ok(false);
    }
    if &magic[..7] == ENCRYPTED_BACKUP_PREFIX {
        if magic[7] > ENCRYPTED_BACKUP_VERSION {
            return Err("backup_unsupported_version".into());
        }
        if magic[7] != ENCRYPTED_BACKUP_VERSION {
            return Err("backup_invalid".into());
        }
        return Ok(true);
    }
    Ok(false)
}

fn chunk_nonce(base_nonce: &[u8; 12], chunk_index: u64) -> [u8; 12] {
    let mut nonce = *base_nonce;
    let index_bytes = chunk_index.to_be_bytes();
    for (slot, byte) in nonce[4..12].iter_mut().zip(index_bytes) {
        *slot ^= byte;
    }
    nonce
}

fn chunk_aad(
    header: &[u8; ENCRYPTED_HEADER_LEN],
    chunk_index: u64,
) -> [u8; ENCRYPTED_HEADER_LEN + 8] {
    let mut aad = [0u8; ENCRYPTED_HEADER_LEN + 8];
    aad[..ENCRYPTED_HEADER_LEN].copy_from_slice(header);
    aad[ENCRYPTED_HEADER_LEN..].copy_from_slice(&chunk_index.to_be_bytes());
    aad
}

fn derive_backup_key(
    password: &str,
    salt: &[u8; 32],
    iterations: u32,
) -> Result<Zeroizing<[u8; 32]>, String> {
    let Some(count) = NonZeroU32::new(iterations) else {
        return Err("backup_invalid".into());
    };
    let mut key = Zeroizing::new([0u8; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        count,
        salt,
        password.as_bytes(),
        &mut *key,
    );
    Ok(key)
}

fn encrypted_backup_len(plaintext_len: u64, chunk_size: u32) -> Option<u64> {
    let tags = plaintext_len
        .div_ceil(u64::from(chunk_size))
        .checked_mul(AEAD_TAG_LEN as u64)?;
    let size = plaintext_len
        .checked_add(tags)?
        .checked_add(ENCRYPTED_HEADER_LEN as u64)?;
    (plaintext_len > 0 && size <= MAX_BACKUP_FILE_BYTES).then_some(size)
}

fn export_file_size(path: &Path) -> Result<u64, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| "backup_export_failed")?;
    if !meta.is_file() || !(1..=MAX_BACKUP_FILE_BYTES).contains(&meta.len()) {
        return Err("backup_export_failed".into());
    }
    Ok(meta.len())
}

pub fn publish_backup_snapshot(
    staging: &Path,
    destination: &Path,
    password: Option<&str>,
) -> Result<u64, String> {
    let parent = destination.parent().ok_or("backup_export_failed")?;
    let path = parent.join(format!(
        ".nami-backup-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    // Register cleanup only after exclusive creation; never unlink a colliding path.
    let temp = if let Some(password) = password {
        encrypt_backup_file(staging, &path, password)?;
        TempFileGuard(path)
    } else {
        let size = export_file_size(staging)?;
        let src = std::fs::File::open(staging).map_err(|_| "backup_export_failed")?;
        let mut dst = create_publish_temp_file(&path)?;
        let temp = TempFileGuard(path);
        let copied =
            std::io::copy(&mut src.take(size + 1), &mut dst).map_err(|_| "backup_export_failed")?;
        if copied != size {
            return Err("backup_export_failed".into());
        }
        dst.sync_all().map_err(|_| "backup_export_failed")?;
        temp
    };
    let size = export_file_size(&temp.0)?;
    std::fs::rename(&temp.0, destination).map_err(|_| "backup_export_failed")?;
    Ok(size)
}

pub fn encrypt_backup_file(
    source: &Path,
    destination: &Path,
    password: &str,
) -> Result<u64, String> {
    encrypt_backup_file_with_params(
        source,
        destination,
        password,
        DEFAULT_PBKDF2_ITERATIONS,
        DEFAULT_CHUNK_SIZE,
    )
}

fn encrypt_backup_file_with_params(
    source: &Path,
    destination: &Path,
    password: &str,
    iterations: u32,
    chunk_size: u32,
) -> Result<u64, String> {
    if password.is_empty() || password.len() > MAX_BACKUP_PASSWORD_BYTES {
        return Err("invalid_argument".into());
    }
    if !(MIN_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&iterations)
        || !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size)
    {
        return Err("invalid_argument".into());
    }
    let plaintext_len = export_file_size(source)?;
    let encrypted_len =
        encrypted_backup_len(plaintext_len, chunk_size).ok_or("backup_export_failed")?;

    let rng = SystemRandom::new();
    let mut salt = [0u8; 32];
    let mut base_nonce = [0u8; 12];
    rng.fill(&mut salt).map_err(|_| "backup_export_failed")?;
    rng.fill(&mut base_nonce)
        .map_err(|_| "backup_export_failed")?;

    let key_bytes = derive_backup_key(password, &salt, iterations)?;
    let unbound = UnboundKey::new(&AES_256_GCM, &*key_bytes).map_err(|_| "backup_export_failed")?;
    let key = LessSafeKey::new(unbound);

    let mut header = [0u8; ENCRYPTED_HEADER_LEN];
    header[..7].copy_from_slice(ENCRYPTED_BACKUP_PREFIX);
    header[7] = ENCRYPTED_BACKUP_VERSION;
    header[8] = KDF_PBKDF2_SHA256;
    header[9] = AEAD_AES_256_GCM;
    header[10..12].copy_from_slice(&[0, 0]);
    header[12..16].copy_from_slice(&iterations.to_be_bytes());
    header[16..20].copy_from_slice(&chunk_size.to_be_bytes());
    header[20..28].copy_from_slice(&plaintext_len.to_be_bytes());
    header[28..60].copy_from_slice(&salt);
    header[60..72].copy_from_slice(&base_nonce);

    let mut src = std::fs::File::open(source).map_err(|_| "backup_export_failed")?;
    let mut dst = create_publish_temp_file(destination)?;

    let write_result = (|| -> Result<u64, String> {
        dst.write_all(&header).map_err(|_| "backup_export_failed")?;
        let mut remaining = plaintext_len;
        let mut chunk_index = 0u64;
        let mut buffer = Zeroizing::new(Vec::with_capacity(chunk_size as usize + AEAD_TAG_LEN));

        while remaining > 0 {
            let take = remaining.min(u64::from(chunk_size)) as usize;
            buffer.resize(take, 0);
            src.read_exact(&mut buffer)
                .map_err(|_| "backup_export_failed")?;
            let nonce = Nonce::assume_unique_for_key(chunk_nonce(&base_nonce, chunk_index));
            let aad = chunk_aad(&header, chunk_index);
            key.seal_in_place_append_tag(nonce, Aad::from(&aad), &mut *buffer)
                .map_err(|_| "backup_export_failed")?;
            dst.write_all(&buffer).map_err(|_| "backup_export_failed")?;
            buffer.zeroize();
            remaining -= take as u64;
            chunk_index += 1;
        }
        dst.sync_all().map_err(|_| "backup_export_failed")?;
        Ok(encrypted_len)
    })();

    drop(dst);
    if write_result.is_err() {
        let _ = std::fs::remove_file(destination);
    }
    write_result
}

pub fn decrypt_backup_file(
    source: &Path,
    destination: &Path,
    password: &str,
) -> Result<(), String> {
    if password.is_empty() || password.len() > MAX_BACKUP_PASSWORD_BYTES {
        return Err("backup_wrong_password".into());
    }
    let meta = std::fs::symlink_metadata(source).map_err(|_| "backup_invalid")?;
    let file_len = meta.len();
    if !meta.is_file()
        || file_len <= ENCRYPTED_HEADER_LEN as u64
        || file_len > MAX_BACKUP_FILE_BYTES
    {
        return Err("backup_invalid".into());
    }

    let mut src = std::fs::File::open(source).map_err(|_| "backup_invalid")?;
    let mut header = [0u8; ENCRYPTED_HEADER_LEN];
    src.read_exact(&mut header).map_err(|_| "backup_invalid")?;

    if &header[..7] != ENCRYPTED_BACKUP_PREFIX {
        return Err("backup_invalid".into());
    }
    if header[7] > ENCRYPTED_BACKUP_VERSION {
        return Err("backup_unsupported_version".into());
    }
    if header[7] != ENCRYPTED_BACKUP_VERSION
        || header[8] != KDF_PBKDF2_SHA256
        || header[9] != AEAD_AES_256_GCM
        || header[10..12] != [0, 0]
    {
        return Err("backup_invalid".into());
    }
    let iterations = u32::from_be_bytes(header[12..16].try_into().unwrap());
    let chunk_size = u32::from_be_bytes(header[16..20].try_into().unwrap());
    let plaintext_len = u64::from_be_bytes(header[20..28].try_into().unwrap());
    if !(MIN_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&iterations)
        || !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size)
        || plaintext_len == 0
        || plaintext_len > MAX_BACKUP_FILE_BYTES
    {
        return Err("backup_invalid".into());
    }
    let expected_len = encrypted_backup_len(plaintext_len, chunk_size).ok_or("backup_invalid")?;
    if file_len != expected_len {
        return Err("backup_invalid".into());
    }

    let salt: [u8; 32] = header[28..60].try_into().unwrap();
    let base_nonce: [u8; 12] = header[60..72].try_into().unwrap();
    let key_bytes = derive_backup_key(password, &salt, iterations)?;
    let unbound = UnboundKey::new(&AES_256_GCM, &*key_bytes).map_err(|_| "backup_invalid")?;
    let key = LessSafeKey::new(unbound);

    let mut dst = create_restricted_temp_file(destination).map_err(|_| "backup_import_failed")?;
    let decrypt_result = (|| -> Result<(), String> {
        let mut remaining = plaintext_len;
        let mut chunk_index = 0u64;
        let mut buffer = Zeroizing::new(Vec::with_capacity(chunk_size as usize + AEAD_TAG_LEN));

        while remaining > 0 {
            let plain_take = remaining.min(u64::from(chunk_size)) as usize;
            let cipher_take = plain_take + AEAD_TAG_LEN;
            buffer.resize(cipher_take, 0);
            src.read_exact(&mut buffer).map_err(|_| "backup_invalid")?;
            let nonce = Nonce::assume_unique_for_key(chunk_nonce(&base_nonce, chunk_index));
            let aad = chunk_aad(&header, chunk_index);
            let plaintext = key
                .open_in_place(nonce, Aad::from(&aad), &mut buffer)
                .map_err(|_| "backup_wrong_password")?;
            if plaintext.len() != plain_take {
                return Err("backup_invalid".into());
            }
            dst.write_all(plaintext)
                .map_err(|_| "backup_import_failed")?;
            buffer.zeroize();
            remaining -= plain_take as u64;
            chunk_index += 1;
        }
        dst.sync_all().map_err(|_| "backup_import_failed")?;
        Ok(())
    })();

    if decrypt_result.is_err() {
        let _ = std::fs::remove_file(destination);
    }
    decrypt_result
}

pub fn inspect_backup_with_password(
    path: &Path,
    password: Option<&str>,
) -> Result<BackupSummary, String> {
    if is_encrypted_backup(path)? {
        let password = password
            .filter(|p| !p.is_empty())
            .ok_or("backup_password_required")?;
        let encrypted_size = std::fs::symlink_metadata(path)
            .map_err(|_| "backup_invalid")?
            .len();
        let staging_dir = TempStagingDirGuard::create("nami-backup-inspect")?;
        let staging = TempFileGuard(staging_dir.path().join("inspect.sqlite3"));
        decrypt_backup_file(path, &staging.0, password)?;
        let mut summary = inspect_backup(&staging.0)?;
        summary.file_size = encrypted_size;
        Ok(summary)
    } else {
        inspect_backup(path)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackupImportMode {
    Merge,
    Replace,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    pub exported_at: String,
    pub clipboard_count: usize,
    pub image_count: usize,
    pub file_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupImportReport {
    pub mode: BackupImportMode,
    pub imported_clipboard: usize,
    pub skipped_clipboard: usize,
    pub restored_images: usize,
}

fn backup_error(error: rusqlite::Error) -> String {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
            "storage_busy".into()
        }
        _ => "backup_invalid".into(),
    }
}

fn backup_has_column(backup: &Connection, table: &str, column: &str) -> Result<bool, String> {
    super::clipboard::has_column(backup, table, column).map_err(|error| {
        if error == "storage_busy" {
            error
        } else {
            "backup_invalid".into()
        }
    })
}

fn backup_has_table(backup: &Connection, table: &str) -> Result<bool, String> {
    super::clipboard::has_table(backup, table).map_err(|error| {
        if error == "storage_busy" {
            error
        } else {
            "backup_invalid".into()
        }
    })
}

const MAX_BACKUP_SQLITE_VALUE_BYTES: i32 = 65 * 1024 * 1024;
const BACKUP_INSPECT_TIMEOUT: Duration = Duration::from_secs(15);

fn validate_sqlite_file_header(path: &Path, main_len: u64) -> Result<(), String> {
    let mut file = std::fs::File::open(path).map_err(|_| "backup_invalid")?;
    let mut header = [0u8; 20];
    file.read_exact(&mut header).map_err(|_| "backup_invalid")?;
    if &header[..16] != b"SQLite format 3\0" {
        return Err("backup_invalid".into());
    }
    if header[18] == 2 || header[19] == 2 {
        let mut wal_name = path.as_os_str().to_os_string();
        wal_name.push("-wal");
        if let Ok(wal_meta) = std::fs::symlink_metadata(PathBuf::from(wal_name)) {
            if !wal_meta.is_file()
                || main_len.saturating_add(wal_meta.len()) > MAX_BACKUP_FILE_BYTES
            {
                return Err("backup_invalid".into());
            }
        }
    }
    Ok(())
}

fn reject_unsafe_backup_schema(conn: &Connection) -> Result<(), String> {
    let mut stmt = conn
        .prepare("SELECT type, sql FROM sqlite_master")
        .map_err(|_| "backup_invalid")?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .map_err(|_| "backup_invalid")?;
    for row in rows {
        let (kind, sql) = row.map_err(|_| "backup_invalid")?;
        if kind.eq_ignore_ascii_case("view") || kind.eq_ignore_ascii_case("trigger") {
            return Err("backup_invalid".into());
        }
        if let Some(sql) = sql {
            if sql
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("create virtual table")
            {
                return Err("backup_invalid".into());
            }
        }
    }
    Ok(())
}

fn open_validated_backup(path: &Path) -> Result<(Connection, u64), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| "backup_invalid")?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_BACKUP_FILE_BYTES {
        return Err("backup_invalid".into());
    }
    validate_sqlite_file_header(path, meta.len())?;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut conn = Connection::open_with_flags(path, flags).map_err(|_| "backup_invalid")?;
    let _ = conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true);
    let _ = conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false);
    let _ = conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false);
    let _ = conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false);
    let _ = conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_BACKUP_SQLITE_VALUE_BYTES);
    let deadline = Instant::now() + BACKUP_INSPECT_TIMEOUT;
    conn.progress_handler(10_000, Some(move || Instant::now() >= deadline))
        .map_err(|_| "backup_invalid")?;
    // Keep validation, image restoration and record import on one snapshot until connection drop.
    conn.execute_batch("BEGIN DEFERRED").map_err(backup_error)?;
    let app_id: i64 = conn
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .map_err(|_| "backup_invalid")?;
    if app_id != APPLICATION_ID {
        return Err("backup_invalid".into());
    }
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| "backup_invalid")?;
    if version > VERSION {
        return Err("backup_unsupported_version".into());
    }
    if version < 10 {
        return Err("backup_invalid".into());
    }
    reject_unsafe_backup_schema(&conn)?;
    let quick_check: String = conn
        .pragma_query_value(None, "quick_check", |row| row.get(0))
        .map_err(|_| "backup_invalid")?;
    if quick_check != "ok" {
        return Err("backup_invalid".into());
    }
    let format_version: Option<String> = conn
        .query_row(
            "SELECT value FROM _nami_backup_meta WHERE key = 'format_version'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| "backup_invalid")?;
    if format_version.as_deref() != Some(BACKUP_FORMAT_VERSION) {
        return Err("backup_invalid".into());
    }
    Ok((conn, meta.len()))
}

pub fn inspect_backup(path: &Path) -> Result<BackupSummary, String> {
    let (conn, file_size) = open_validated_backup(path)?;
    let exported_at: String = conn
        .query_row(
            "SELECT value FROM _nami_backup_meta WHERE key = 'exported_at'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(backup_error)?
        .unwrap_or_default();
    let clipboard_count: i64 = conn
        .query_row("SELECT count(*) FROM clipboard_records", [], |row| {
            row.get(0)
        })
        .map_err(backup_error)?;
    let image_count: i64 = conn
        .query_row("SELECT count(*) FROM _nami_backup_images", [], |row| {
            row.get(0)
        })
        .map_err(backup_error)?;
    Ok(BackupSummary {
        exported_at,
        clipboard_count: clipboard_count.max(0) as usize,
        image_count: image_count.max(0) as usize,
        file_size,
    })
}

fn collect_referenced_images(conn: &Connection) -> Result<HashSet<String>, String> {
    let mut paths = HashSet::new();
    for sql in [
        "SELECT DISTINCT image_path FROM clipboard_records WHERE image_path IS NOT NULL",
        "SELECT DISTINCT image_path FROM clipboard_file_representations WHERE image_path IS NOT NULL",
    ] {
        let mut stmt = conn.prepare(sql).map_err(storage_error)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(storage_error)?;
        for item in rows {
            paths.insert(item.map_err(storage_error)?);
        }
    }
    Ok(paths)
}

fn resolve_source_app(tx: &Transaction<'_>, payload: &str) -> Result<i64, String> {
    tx.execute(
        "INSERT OR IGNORE INTO source_apps(payload) VALUES(?1)",
        params![payload],
    )
    .map_err(storage_error)?;
    tx.query_row(
        "SELECT id FROM source_apps WHERE payload = ?1",
        params![payload],
        |row| row.get(0),
    )
    .map_err(storage_error)
}

fn load_source_map(conn: &Connection) -> Result<HashMap<i64, String>, String> {
    let mut stmt = conn
        .prepare("SELECT id, payload FROM source_apps")
        .map_err(backup_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(backup_error)?;
    let mut map = HashMap::new();
    for row in rows {
        let (id, payload) = row.map_err(backup_error)?;
        if payload.is_empty()
            || payload.len() > 64 * 1024
            || payload.contains('\0')
            || serde_json::from_str::<serde_json::Value>(&payload).is_err()
        {
            return Err("backup_invalid".into());
        }
        map.insert(id, payload);
    }
    Ok(map)
}

// Keep invalid rows visible as NULL, without fetching an oversized BLOB into the result.
const BACKUP_IMAGE_ROWS: &str = "SELECT image_path, sha256,
    CASE WHEN typeof(data) = 'blob' AND length(data) BETWEEN 1 AND ?1 THEN data END
    FROM _nami_backup_images";

fn visit_backup_images(
    backup: &Connection,
    mut visit: impl FnMut(String, &str, &str, &[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut stmt = backup.prepare(BACKUP_IMAGE_ROWS).map_err(backup_error)?;
    let mut rows = stmt
        .query([clipboard::MAX_IMAGE_BYTES as i64])
        .map_err(backup_error)?;
    while let Some(row) = rows.next().map_err(backup_error)? {
        let data = row
            .get_ref(2)
            .map_err(backup_error)?
            .as_blob()
            .map_err(|_| "backup_invalid")?;
        let image_path: String = row.get(0).map_err(backup_error)?;
        let sha256: String = row.get(1).map_err(backup_error)?;
        let extension =
            clipboard::image_extension_from_path(&image_path).ok_or("backup_invalid")?;
        if clipboard::detect_raster_image_extension(data) != Some(extension) {
            return Err("backup_invalid".into());
        }
        let hash = clipboard::fingerprint("image", data);
        if hash != sha256 || image_path != format!("origin/{}/{}.{}", &hash[..2], hash, extension) {
            return Err("backup_invalid".into());
        }
        visit(image_path, extension, &hash, data)?;
    }
    Ok(())
}

pub struct PreparedBackupImport {
    backup: Connection,
    _temp_file: Option<TempFileGuard>,
    _temp_dir: Option<TempStagingDirGuard>,
    source_map: HashMap<i64, String>,
    valid_images: HashSet<String>,
    restored_images: usize,
}

impl PreparedBackupImport {
    pub fn restore_images(&mut self, image_root: &Path) -> Result<usize, String> {
        // Live captures can adopt a content-addressed file before commit. Only normal
        // reference-aware orphan cleanup can safely reclaim files from a failed import.
        let mut created = 0;
        visit_backup_images(&self.backup, |_, extension, hash, data| {
            let (_, new) =
                clipboard::store_image_with_hash_status(image_root, data, extension, hash)
                    .map_err(|_| "backup_invalid")?;
            created += usize::from(new);
            Ok(())
        })?;
        self.restored_images = created;
        Ok(created)
    }
}

pub fn finalize_backup_snapshot(
    staging_path: &Path,
    image_root: &Path,
) -> Result<BackupSummary, String> {
    let result = (|| -> Result<BackupSummary, String> {
        let mut backup = Connection::open(staging_path).map_err(storage_error)?;
        backup
            .pragma_update(None, "journal_mode", "DELETE")
            .map_err(storage_error)?;
        backup
            .pragma_update(None, "synchronous", "FULL")
            .map_err(storage_error)?;
        backup
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(storage_error)?;

        let referenced = collect_referenced_images(&backup)?;
        let exported_at = chrono::Utc::now().to_rfc3339();
        let clipboard_count: i64 = backup
            .query_row("SELECT count(*) FROM clipboard_records", [], |row| {
                row.get(0)
            })
            .map_err(storage_error)?;

        // Strip derived FTS5 shadow tables/triggers and VACUUM BEFORE writing multi-MiB
        // images and re-inlined blobs so VACUUM only rewrites the compact base tables and
        // never duplicates the full archive on disk.
        {
            let drop_tx = backup
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(storage_error)?;
            drop_tx
                .execute_batch(
                    "DROP TRIGGER IF EXISTS clipboard_insert;
                     DROP TRIGGER IF EXISTS clipboard_delete;
                     DROP TRIGGER IF EXISTS clipboard_search_update;
                     DROP TRIGGER IF EXISTS clipboard_title_insert;
                     DROP TRIGGER IF EXISTS clipboard_title_delete;
                     DROP TRIGGER IF EXISTS clipboard_ocr_insert;
                     DROP TRIGGER IF EXISTS clipboard_ocr_delete;
                     DROP TRIGGER IF EXISTS clipboard_ocr_update;
                     DROP TABLE IF EXISTS clipboard_search;
                     DROP TABLE IF EXISTS clipboard_title_search;
                     DROP TABLE IF EXISTS clipboard_ocr_search;",
                )
                .map_err(storage_error)?;
            drop_tx.commit().map_err(storage_error)?;
        }
        backup.execute_batch("VACUUM;").map_err(storage_error)?;

        let tx = backup
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        // Inline any v19 externalized blobs back into the staging backup snapshot so every
        // exported backup file remains a single self-contained SQLite archive.
        if backup_has_column(&tx, "clipboard_contents", "text_blob_path")? {
            let blob_root = image_root
                .parent()
                .map(|parent| parent.join("clipboard-blobs"));
            let ext_texts: Vec<(i64, String)> = {
                let mut stmt = tx
                    .prepare("SELECT sequence, text_blob_path FROM clipboard_contents WHERE text_blob_path IS NOT NULL")
                    .map_err(storage_error)?;
                let rows = stmt
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                    .map_err(storage_error)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)?
            };
            if !ext_texts.is_empty() {
                let root = blob_root.as_deref().ok_or("backup_export_failed")?;
                let mut upd = tx
                    .prepare("UPDATE clipboard_contents SET text=?2, text_blob_path=NULL, text_blob_bytes=0 WHERE sequence=?1")
                    .map_err(storage_error)?;
                for (seq, rel) in ext_texts {
                    let bytes = clipboard::read_blob(root, &rel, clipboard::MAX_TEXT_BYTES)?;
                    let text = String::from_utf8(bytes).map_err(|_| "storage_corrupt")?;
                    upd.execute(params![seq, text]).map_err(storage_error)?;
                }
            }
            if backup_has_column(&tx, "clipboard_text_formatting", "html_blob_path")? {
                let ext_fmt: Vec<(i64, Option<String>, Option<String>)> = {
                    let mut stmt = tx
                        .prepare("SELECT sequence, html_blob_path, rtf_blob_path FROM clipboard_text_formatting WHERE html_blob_path IS NOT NULL OR rtf_blob_path IS NOT NULL")
                        .map_err(storage_error)?;
                    let rows = stmt
                        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                        .map_err(storage_error)?;
                    rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)?
                };
                if !ext_fmt.is_empty() {
                    let root = blob_root.as_deref().ok_or("backup_export_failed")?;
                    let mut upd = tx
                        .prepare(
                            "UPDATE clipboard_text_formatting
                             SET html=COALESCE(?2, html), html_blob_path=NULL, html_blob_bytes=0,
                                 rtf=COALESCE(?3, rtf), rtf_blob_path=NULL, rtf_blob_bytes=0
                             WHERE sequence=?1",
                        )
                        .map_err(storage_error)?;
                    for (seq, html_rel, rtf_rel) in ext_fmt {
                        let html = html_rel
                            .as_deref()
                            .map(|rel| {
                                clipboard::read_blob(root, rel, clipboard::MAX_RICH_TEXT_BYTES)
                            })
                            .transpose()?;
                        let rtf = rtf_rel
                            .as_deref()
                            .map(|rel| {
                                clipboard::read_blob(root, rel, clipboard::MAX_RICH_TEXT_BYTES)
                            })
                            .transpose()?;
                        upd.execute(params![seq, html, rtf])
                            .map_err(storage_error)?;
                    }
                }
            }
        }
        tx.execute_batch(
            "DELETE FROM clipboard_pending_image_deletions;
            CREATE TABLE _nami_backup_meta (
                key TEXT PRIMARY KEY NOT NULL,
                value TEXT NOT NULL
            );
            CREATE TABLE _nami_backup_images (
                image_path TEXT PRIMARY KEY NOT NULL,
                sha256 TEXT NOT NULL,
                data BLOB NOT NULL
            );",
        )
        .map_err(storage_error)?;
        let mut image_count = 0usize;
        {
            let mut insert_image = tx
                .prepare(
                    "INSERT INTO _nami_backup_images(image_path, sha256, data) VALUES(?1, ?2, ?3)",
                )
                .map_err(storage_error)?;
            // Stream each image file directly into SQLite without holding all image blobs in memory.
            for relative in referenced {
                let bytes = clipboard::read_image(image_root, &relative)?;
                // read_image verified SHA-256 against the content-addressed filename stem.
                let hash = relative
                    .rsplit('/')
                    .next()
                    .and_then(|name| name.split('.').next())
                    .ok_or("storage_path")?;
                insert_image
                    .execute(params![relative, hash, bytes])
                    .map_err(storage_error)?;
                image_count += 1;
            }
        }
        let meta_entries = [
            ("format_version", BACKUP_FORMAT_VERSION.to_owned()),
            ("app_version", env!("CARGO_PKG_VERSION").to_owned()),
            ("schema_version", VERSION.to_string()),
            ("exported_at", exported_at.clone()),
            ("clipboard_count", clipboard_count.to_string()),
            ("image_count", image_count.to_string()),
        ];
        for (key, value) in meta_entries {
            tx.execute(
                "INSERT INTO _nami_backup_meta(key, value) VALUES(?1, ?2)",
                params![key, value],
            )
            .map_err(storage_error)?;
        }
        tx.commit().map_err(storage_error)?;
        drop(backup);

        let file_size = export_file_size(staging_path)?;
        Ok(BackupSummary {
            exported_at,
            clipboard_count: clipboard_count.max(0) as usize,
            image_count,
            file_size,
        })
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(staging_path);
    }
    result
}

pub fn prepare_backup_import(
    backup_path: &Path,
    password: Option<&str>,
) -> Result<PreparedBackupImport, String> {
    let (temp_dir, temp_file) = if is_encrypted_backup(backup_path)? {
        let password = password
            .filter(|p| !p.is_empty())
            .ok_or("backup_password_required")?;
        let staging_dir = TempStagingDirGuard::create("nami-backup-import")?;
        let staging = TempFileGuard(staging_dir.path().join("import.sqlite3"));
        decrypt_backup_file(backup_path, &staging.0, password)?;
        (Some(staging_dir), Some(staging))
    } else {
        (None, None)
    };
    let effective_path = temp_file
        .as_ref()
        .map_or(backup_path, |guard| guard.0.as_path());
    let (backup, _) = open_validated_backup(effective_path)?;
    let mut valid_images = HashSet::new();
    visit_backup_images(&backup, |path, _, _, _| {
        valid_images.insert(path);
        Ok(())
    })?;
    let source_map = load_source_map(&backup)?;
    Ok(PreparedBackupImport {
        backup,
        _temp_file: temp_file,
        _temp_dir: temp_dir,
        source_map,
        valid_images,
        restored_images: 0,
    })
}

fn is_valid_hex_64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_valid_path_list(json: &str, allow_empty: bool) -> Result<Vec<String>, String> {
    if json.len() > clipboard::MAX_TEXT_BYTES || json.contains('\0') {
        return Err("backup_invalid".into());
    }
    let paths: Vec<String> = serde_json::from_str(json).map_err(|_| "backup_invalid")?;
    if (!allow_empty && paths.is_empty())
        || paths.len() > clipboard::MAX_FILE_COUNT
        || paths.iter().any(|path| {
            path.contains('\0') || !clipboard::open_target::is_safe_local_file_path(Path::new(path))
        })
    {
        return Err("backup_invalid".into());
    }
    Ok(paths)
}

#[allow(clippy::too_many_arguments)]
fn validate_imported_record_row(
    seen_ids: &mut HashSet<String>,
    valid_images: &HashSet<String>,
    id: &str,
    kind: &str,
    summary: &str,
    title: &str,
    date: &str,
    is_favorite: i64,
    is_pinned: i64,
    image_path: Option<&str>,
    fingerprint: &str,
    text: &str,
    search_folded: &str,
    directory_paths: Option<&str>,
    rep_paths: Option<&str>,
    rep_image_path: Option<&str>,
    title_folded: Option<&str>,
    ocr_original: Option<&str>,
    ocr_folded: Option<&str>,
    html: Option<&[u8]>,
    rtf: Option<&[u8]>,
    pin_paste_key: Option<&str>,
) -> Result<(), String> {
    if id.is_empty() || id.len() > 256 || id.contains('\0') || !seen_ids.insert(id.to_owned()) {
        return Err("backup_invalid".into());
    }
    if !matches!(kind, "text" | "image" | "files") {
        return Err("backup_invalid".into());
    }
    for value in [text, summary, search_folded] {
        if value.len() > clipboard::MAX_TEXT_BYTES || value.contains('\0') {
            return Err("backup_invalid".into());
        }
    }
    if title.chars().count() > 200 || title.contains('\0') {
        return Err("backup_invalid".into());
    }
    if title_folded.is_some_and(|tf| tf.contains('\0') || tf.len() > 4096) {
        return Err("backup_invalid".into());
    }
    if !(0..=1).contains(&is_favorite) || !(0..=1).contains(&is_pinned) {
        return Err("backup_invalid".into());
    }
    if !is_valid_hex_64(fingerprint) {
        return Err("backup_invalid".into());
    }
    if date.contains('\0') || chrono::DateTime::parse_from_rfc3339(date).is_err() {
        return Err("backup_invalid".into());
    }
    if let Some(key) = pin_paste_key {
        if is_pinned != 1 || key.contains('\0') || key.len() != 1 || !"BEGHIJLMQRUY".contains(key) {
            return Err("backup_invalid".into());
        }
    }

    let parsed_file_paths = match kind {
        "text" => {
            if text.is_empty() || image_path.is_some() {
                return Err("backup_invalid".into());
            }
            None
        }
        "files" => {
            if text.is_empty() || image_path.is_some() {
                return Err("backup_invalid".into());
            }
            Some(parse_valid_path_list(text, false)?)
        }
        "image" => {
            let Some(path) = image_path else {
                return Err("backup_invalid".into());
            };
            if !clipboard::valid_image_name(path) || !valid_images.contains(path) {
                return Err("backup_invalid".into());
            }
            None
        }
        _ => return Err("backup_invalid".into()),
    };

    match (rep_paths, rep_image_path) {
        (None, None) => {}
        (Some(paths_json), Some(rep_img)) => {
            if !clipboard::valid_image_name(rep_img) || !valid_images.contains(rep_img) {
                return Err("backup_invalid".into());
            }
            let rep_list = parse_valid_path_list(paths_json, false)?;
            match kind {
                "image" => {
                    if rep_list.len() != 1 || image_path != Some(rep_img) {
                        return Err("backup_invalid".into());
                    }
                }
                "files" => {
                    if parsed_file_paths.as_ref() != Some(&rep_list) {
                        return Err("backup_invalid".into());
                    }
                }
                _ => return Err("backup_invalid".into()),
            }
        }
        _ => return Err("backup_invalid".into()),
    }

    if let Some(dirs_json) = directory_paths {
        let Some(ref file_paths) = parsed_file_paths else {
            return Err("backup_invalid".into());
        };
        let dirs = parse_valid_path_list(dirs_json, true)?;
        if dirs
            .iter()
            .any(|dir| !file_paths.iter().any(|path| path == dir))
        {
            return Err("backup_invalid".into());
        }
    }

    if ocr_original.is_some() && ocr_folded.is_none() {
        return Err("backup_invalid".into());
    }
    if ocr_folded.is_some() || ocr_original.is_some() {
        if kind == "text" {
            return Err("backup_invalid".into());
        }
        if kind == "files"
            && (parsed_file_paths.as_ref().is_none_or(|p| p.len() != 1) || ocr_original.is_some())
        {
            return Err("backup_invalid".into());
        }
        for value in ocr_folded.into_iter().chain(ocr_original) {
            if value.len() > clipboard::MAX_TEXT_BYTES || value.contains('\0') {
                return Err("backup_invalid".into());
            }
        }
    }

    if html.is_some() || rtf.is_some() {
        if kind != "text" || text.trim().is_empty() {
            return Err("backup_invalid".into());
        }
        for blob in html.into_iter().chain(rtf) {
            if blob.is_empty() || blob.len() > clipboard::MAX_RICH_TEXT_BYTES {
                return Err("backup_invalid".into());
            }
        }
    }

    Ok(())
}

impl HistoryDatabase {
    pub fn snapshot_for_backup(&self, staging_path: &Path) -> Result<(), String> {
        let staging_str = staging_path.to_str().ok_or("backup_export_failed")?;
        drop(create_restricted_temp_file(staging_path)?);
        if let Err(error) = self
            .connection
            .execute("VACUUM INTO ?1", params![staging_str])
        {
            let _ = std::fs::remove_file(staging_path);
            return Err(storage_error(error));
        }
        Ok(())
    }

    pub fn export_backup(
        &self,
        image_root: &Path,
        destination: &Path,
    ) -> Result<BackupSummary, String> {
        let dir = TempStagingDirGuard::create("nami-backup-export")
            .map_err(|_| "backup_export_failed")?;
        let staging = dir.path().join("snapshot.sqlite3");
        self.snapshot_for_backup(&staging)?;
        let mut summary = finalize_backup_snapshot(&staging, image_root)?;
        summary.file_size = publish_backup_snapshot(&staging, destination, None)?;
        Ok(summary)
    }

    pub fn import_backup_with_password(
        &mut self,
        backup_path: &Path,
        image_root: &Path,
        mode: BackupImportMode,
        password: Option<&str>,
    ) -> Result<BackupImportReport, String> {
        let mut prepared = prepare_backup_import(backup_path, password)?;
        prepared.restore_images(image_root)?;
        self.commit_prepared_backup_import(prepared, mode)
    }

    pub fn import_backup(
        &mut self,
        backup_path: &Path,
        image_root: &Path,
        mode: BackupImportMode,
    ) -> Result<BackupImportReport, String> {
        let mut prepared = prepare_backup_import(backup_path, None)?;
        prepared.restore_images(image_root)?;
        self.commit_prepared_backup_import(prepared, mode)
    }

    pub fn commit_prepared_backup_import(
        &mut self,
        prepared: PreparedBackupImport,
        mode: BackupImportMode,
    ) -> Result<BackupImportReport, String> {
        let backup = &prepared.backup;
        let source_map = &prepared.source_map;
        let valid_images = &prepared.valid_images;
        let restored_images = prepared.restored_images;
        let old_images = if mode == BackupImportMode::Replace {
            collect_referenced_images(&self.connection)?
        } else {
            HashSet::new()
        };

        let schema = self.schema_flags()?;
        let has_target_blobs = schema.has_external_blobs;
        let target_blob_root = has_target_blobs.then(|| self.blob_root.clone()).flatten();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;

        if mode == BackupImportMode::Replace {
            if schema.has_record_bookmarks {
                tx.execute("DELETE FROM clipboard_record_bookmarks", [])
                    .map_err(storage_error)?;
            }
            tx.execute_batch(
                "DELETE FROM clipboard_records;
                DELETE FROM bookmark_groups;
                DELETE FROM source_apps;
                DELETE FROM preferences;",
            )
            .map_err(storage_error)?;
        }

        let has_bookmark_groups_table = backup_has_table(backup, "bookmark_groups")?;
        let has_record_bookmarks_table = backup_has_table(backup, "clipboard_record_bookmarks")?;
        let has_bookmark_id = backup_has_column(backup, "clipboard_records", "bookmark_id")?;
        let mut bookmark_id_map: HashMap<String, String> = HashMap::new();
        let mut existing_by_name: HashMap<String, String> = HashMap::new();
        let mut existing_ids: HashSet<String> = HashSet::new();
        let mut current_group_count = 0usize;
        let mut next_group_position = 0i64;
        if mode == BackupImportMode::Merge {
            let mut stmt = tx
                .prepare("SELECT id, name, position FROM bookmark_groups ORDER BY position ASC, created_at ASC")
                .map_err(storage_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })
                .map_err(storage_error)?;
            for row in rows {
                let (gid, gname, gpos) = row.map_err(storage_error)?;
                existing_by_name.insert(gname.to_lowercase(), gid.clone());
                existing_ids.insert(gid);
                current_group_count += 1;
                next_group_position = next_group_position.max(gpos + 1);
            }
        }
        if has_bookmark_groups_table {
            let mut stmt = backup
                .prepare("SELECT id, name, color, position, created_at FROM bookmark_groups ORDER BY position ASC, created_at ASC")
                .map_err(backup_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                })
                .map_err(backup_error)?;
            let mut seen_ids = HashSet::new();
            let mut seen_names = HashSet::new();
            let mut count = 0usize;
            for row in rows {
                let (gid, gname, raw_gcolor, gpos, gcreated) = row.map_err(backup_error)?;
                let gcolor = clipboard::normalize_legacy_bookmark_color(&raw_gcolor);
                if gid.is_empty()
                    || gid.len() > 160
                    || gid.contains('\0')
                    || !seen_ids.insert(gid.clone())
                    || !clipboard::valid_bookmark_color(gcolor)
                {
                    return Err("backup_invalid".into());
                }
                let normalized_name =
                    clipboard::normalize_bookmark_name(&gname).map_err(|_| "backup_invalid")?;
                let lower_name = normalized_name.to_lowercase();
                if !seen_names.insert(lower_name.clone()) {
                    return Err("backup_invalid".into());
                }
                count += 1;
                if count > clipboard::MAX_BOOKMARK_GROUPS {
                    return Err("backup_invalid".into());
                }
                if mode == BackupImportMode::Replace {
                    tx.execute(
                        "INSERT INTO bookmark_groups(id, name, color, position, created_at) VALUES(?1, ?2, ?3, ?4, ?5)",
                        params![&gid, &normalized_name, gcolor, gpos, gcreated],
                    )
                    .map_err(storage_error)?;
                    bookmark_id_map.insert(gid.clone(), gid);
                } else if let Some(existing_id) = existing_by_name.get(&lower_name) {
                    bookmark_id_map.insert(gid, existing_id.clone());
                } else if current_group_count < clipboard::MAX_BOOKMARK_GROUPS {
                    let target_id = if existing_ids.contains(&gid) {
                        uuid::Uuid::new_v4().to_string()
                    } else {
                        gid.clone()
                    };
                    tx.execute(
                        "INSERT INTO bookmark_groups(id, name, color, position, created_at) VALUES(?1, ?2, ?3, ?4, ?5)",
                        params![&target_id, &normalized_name, gcolor, next_group_position, gcreated],
                    )
                    .map_err(storage_error)?;
                    existing_ids.insert(target_id.clone());
                    existing_by_name.insert(lower_name, target_id.clone());
                    current_group_count += 1;
                    next_group_position += 1;
                    bookmark_id_map.insert(gid, target_id);
                }
            }
        }

        let mut backup_record_bookmarks: HashMap<i64, Vec<(String, i64, i64)>> = HashMap::new();
        if has_record_bookmarks_table {
            let mut stmt = backup
                .prepare("SELECT record_sequence, bookmark_id, added_at, sort_order FROM clipboard_record_bookmarks ORDER BY record_sequence ASC, added_at ASC, rowid ASC")
                .map_err(backup_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                })
                .map_err(backup_error)?;
            for row in rows {
                let (seq, bid, added_at, sort_order) = row.map_err(backup_error)?;
                backup_record_bookmarks
                    .entry(seq)
                    .or_default()
                    .push((bid, added_at, sort_order));
            }
        }

        let folded = if backup_has_column(backup, "clipboard_contents", "padded_folded")? {
            "COALESCE(c.padded_folded,c.search_folded)"
        } else {
            "c.search_folded"
        };
        let mut imported_clipboard = 0usize;
        let has_dir_paths = backup_has_column(backup, "clipboard_contents", "directory_paths")?;
        let has_pin_paste_key = backup_has_column(backup, "clipboard_records", "pin_paste_key")?;
        let has_favorite_order = backup_has_column(backup, "clipboard_records", "favorite_order")?;
        let dir_paths_col = if has_dir_paths {
            "c.directory_paths"
        } else {
            "NULL"
        };
        let pin_paste_col = if has_pin_paste_key {
            "r.pin_paste_key"
        } else {
            "NULL"
        };
        let fav_order_col = if has_favorite_order {
            "r.favorite_order"
        } else {
            "NULL"
        };
        let bookmark_id_col = if has_bookmark_id {
            "r.bookmark_id"
        } else {
            "NULL"
        };
        let mut skipped_clipboard = 0usize;
        let mut seen_ids = HashSet::new();
        {
            let sql = format!(
                "SELECT r.sequence, r.id, r.kind, r.summary, r.title, r.date, r.created_at, r.is_favorite, r.is_pinned, r.source_app_id, r.image_path, r.fingerprint,
                        c.text, {folded}, {dir_paths_col},
                        f.paths, f.image_path,
                        t.search_folded,
                        o.original_text, o.search_folded,
                        fmt.html, fmt.rtf,
                        {pin_paste_col},
                        {fav_order_col},
                        {bookmark_id_col}
                 FROM clipboard_records r
                 JOIN clipboard_contents c ON c.sequence = r.sequence
                 LEFT JOIN clipboard_file_representations f ON f.sequence = r.sequence
                 LEFT JOIN clipboard_titles t ON t.sequence = r.sequence
                 LEFT JOIN clipboard_ocr o ON o.sequence = r.sequence
                 LEFT JOIN clipboard_text_formatting fmt ON fmt.sequence = r.sequence
                 ORDER BY r.sequence ASC"
            );
            let mut stmt = backup.prepare(&sql).map_err(backup_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, i64>(7)?,
                        row.get::<_, i64>(8)?,
                        row.get::<_, Option<i64>>(9)?,
                        row.get::<_, Option<String>>(10)?,
                        row.get::<_, String>(11)?,
                        row.get::<_, String>(12)?,
                        row.get::<_, String>(13)?,
                        row.get::<_, Option<String>>(14)?,
                        row.get::<_, Option<String>>(15)?,
                        row.get::<_, Option<String>>(16)?,
                        row.get::<_, Option<String>>(17)?,
                        row.get::<_, Option<String>>(18)?,
                        row.get::<_, Option<String>>(19)?,
                        row.get::<_, Option<Vec<u8>>>(20)?,
                        row.get::<_, Option<Vec<u8>>>(21)?,
                        row.get::<_, Option<String>>(22)?,
                        row.get::<_, Option<i64>>(23)?,
                        row.get::<_, Option<String>>(24)?,
                    ))
                })
                .map_err(backup_error)?;
            for row in rows {
                let (
                    backup_sequence,
                    id,
                    kind,
                    summary,
                    title,
                    date,
                    created_at,
                    is_favorite,
                    is_pinned,
                    src_id,
                    image_path,
                    fingerprint,
                    text,
                    search_folded,
                    directory_paths,
                    rep_paths,
                    rep_image_path,
                    title_folded,
                    ocr_original,
                    ocr_folded,
                    html,
                    rtf,
                    pin_paste_key,
                    favorite_order,
                    raw_bookmark_id,
                ) = row.map_err(backup_error)?;

                validate_imported_record_row(
                    &mut seen_ids,
                    valid_images,
                    &id,
                    &kind,
                    &summary,
                    &title,
                    &date,
                    is_favorite,
                    is_pinned,
                    image_path.as_deref(),
                    &fingerprint,
                    &text,
                    &search_folded,
                    directory_paths.as_deref(),
                    rep_paths.as_deref(),
                    rep_image_path.as_deref(),
                    title_folded.as_deref(),
                    ocr_original.as_deref(),
                    ocr_folded.as_deref(),
                    html.as_deref(),
                    rtf.as_deref(),
                    pin_paste_key.as_deref(),
                )?;

                let (stored_text, text_blob_path, text_blob_bytes) =
                    super::clipboard::prepare_text_storage(target_blob_root.as_deref(), &text)?;
                let (stored_html, html_blob_path, html_blob_bytes) =
                    super::clipboard::prepare_binary_storage(
                        target_blob_root.as_deref(),
                        html.as_deref(),
                    )?;
                let (stored_rtf, rtf_blob_path, rtf_blob_bytes) =
                    super::clipboard::prepare_binary_storage(
                        target_blob_root.as_deref(),
                        rtf.as_deref(),
                    )?;

                if mode == BackupImportMode::Merge {
                    let dup_by_id: bool = tx
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM clipboard_records WHERE id = ?1)",
                            params![&id],
                            |r| r.get(0),
                        )
                        .map_err(storage_error)?;
                    let dup_by_content: bool = if has_target_blobs {
                        tx.query_row(
                            "SELECT EXISTS(
                                SELECT 1 FROM clipboard_records r
                                JOIN clipboard_contents c ON c.sequence = r.sequence
                                WHERE r.kind = ?1 AND r.fingerprint = ?2
                                  AND c.text = ?3 AND c.text_blob_path IS ?5
                                  AND COALESCE(r.image_path, '') = COALESCE(?4, '')
                            )",
                            params![
                                &kind,
                                &fingerprint,
                                stored_text,
                                &image_path,
                                &text_blob_path
                            ],
                            |r| r.get(0),
                        )
                        .map_err(storage_error)?
                    } else {
                        tx.query_row(
                            "SELECT EXISTS(
                                SELECT 1 FROM clipboard_records r
                                JOIN clipboard_contents c ON c.sequence = r.sequence
                                WHERE r.kind = ?1 AND r.fingerprint = ?2 AND c.text = ?3
                                  AND COALESCE(r.image_path, '') = COALESCE(?4, '')
                            )",
                            params![&kind, &fingerprint, &text, &image_path],
                            |r| r.get(0),
                        )
                        .map_err(storage_error)?
                    };
                    if dup_by_id || dup_by_content {
                        skipped_clipboard += 1;
                        continue;
                    }
                }

                let mapped_src = match src_id.and_then(|sid| source_map.get(&sid)) {
                    Some(payload) => Some(resolve_source_app(&tx, payload)?),
                    None => None,
                };
                let text_subtype = (kind == "text")
                    .then(|| crate::clipboard::classify::classify_text_subtype(&text))
                    .flatten()
                    .unwrap_or("");
                let is_image_file = i64::from(
                    kind == "files"
                        && clipboard::is_single_image_file_record(
                            &text,
                            directory_paths.as_deref(),
                        ),
                );
                let mut mapped_bookmarks: Vec<(String, i64, i64)> = Vec::new();
                if let Some(entries) = backup_record_bookmarks.get(&backup_sequence) {
                    let mut seen_bm = HashSet::new();
                    for (bid, added_at, sort_order) in entries {
                        if let Some(mapped) = bookmark_id_map.get(bid) {
                            if seen_bm.insert(mapped.clone()) {
                                mapped_bookmarks.push((mapped.clone(), *added_at, *sort_order));
                                if mapped_bookmarks.len() >= clipboard::MAX_RECORD_BOOKMARKS {
                                    break;
                                }
                            }
                        }
                    }
                }
                let (effective_bookmark_id, effective_is_favorite): (Option<String>, i64) =
                    if !mapped_bookmarks.is_empty() {
                        (mapped_bookmarks.last().map(|(bid, _, _)| bid.clone()), 1)
                    } else if let Some(ref bid) = raw_bookmark_id {
                        if let Some(mapped) = bookmark_id_map.get(bid) {
                            mapped_bookmarks.push((
                                mapped.clone(),
                                created_at,
                                favorite_order.unwrap_or(created_at),
                            ));
                            (Some(mapped.clone()), 1)
                        } else {
                            (None, 0)
                        }
                    } else {
                        (None, is_favorite)
                    };
                let fav_order = favorite_order.unwrap_or(if effective_is_favorite == 1 {
                    created_at
                } else {
                    0
                });
                tx.execute(
                    "INSERT INTO clipboard_records(id, kind, text_subtype, is_image_file, summary, title, date, created_at, favorite_order, is_favorite, bookmark_id, is_pinned, source_app_id, image_path, fingerprint)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                    params![
                        id,
                        kind,
                        text_subtype,
                        is_image_file,
                        summary,
                        title,
                        date,
                        created_at,
                        fav_order,
                        effective_is_favorite,
                        effective_bookmark_id,
                        is_pinned,
                        mapped_src,
                        image_path,
                        fingerprint
                    ],
                )
                .map_err(storage_error)?;
                let sequence = tx.last_insert_rowid();
                if schema.has_record_bookmarks && !mapped_bookmarks.is_empty() {
                    let mut bm_insert = tx
                        .prepare_cached(
                            "INSERT OR IGNORE INTO clipboard_record_bookmarks(record_sequence, bookmark_id, added_at, sort_order) VALUES(?1, ?2, ?3, ?4)",
                        )
                        .map_err(storage_error)?;
                    for (bid, added_at, sort_order) in &mapped_bookmarks {
                        bm_insert
                            .execute(params![sequence, bid, added_at, sort_order])
                            .map_err(storage_error)?;
                    }
                }
                let padded = text_blob_path
                    .as_deref()
                    .filter(|_| schema.has_padded_folded && kind == "text")
                    .and_then(|path| {
                        super::clipboard::padded_core(&search_folded).map(|core| (path, core))
                    });
                if let Some((path, core)) = padded {
                    super::clipboard::insert_padded_text(
                        &tx,
                        sequence,
                        &core,
                        &search_folded,
                        path,
                        text_blob_bytes,
                        directory_paths.as_deref(),
                    )?;
                } else if has_target_blobs {
                    tx.execute(
                        "INSERT INTO clipboard_contents(sequence, text, search_folded, directory_paths, text_blob_path, text_blob_bytes) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                        params![sequence, stored_text, search_folded, directory_paths, text_blob_path, text_blob_bytes],
                    )
                    .map_err(storage_error)?;
                } else {
                    tx.execute(
                        "INSERT INTO clipboard_contents(sequence, text, search_folded, directory_paths) VALUES(?1, ?2, ?3, ?4)",
                        params![sequence, text, search_folded, directory_paths],
                    )
                    .map_err(storage_error)?;
                }
                if let (Some(paths), Some(rep_img)) = (rep_paths, rep_image_path) {
                    tx.execute(
                        "INSERT INTO clipboard_file_representations(sequence, paths, image_path) VALUES(?1, ?2, ?3)",
                        params![sequence, paths, rep_img],
                    )
                    .map_err(storage_error)?;
                }
                let effective_title_folded = if !title.is_empty() {
                    Some(title_folded.unwrap_or_else(|| title.to_lowercase()))
                } else {
                    None
                };
                if let Some(folded) = effective_title_folded {
                    tx.execute(
                        "INSERT INTO clipboard_titles(sequence, search_folded) VALUES(?1, ?2)",
                        params![sequence, folded],
                    )
                    .map_err(storage_error)?;
                }
                if let Some(folded) = ocr_folded {
                    tx.execute(
                        "INSERT INTO clipboard_ocr(sequence, search_folded, original_text) VALUES(?1, ?2, ?3)",
                        params![sequence, folded, ocr_original],
                    )
                    .map_err(storage_error)?;
                }
                if html.is_some() || rtf.is_some() {
                    if has_target_blobs {
                        tx.execute(
                            "INSERT INTO clipboard_text_formatting(sequence, html, rtf, html_blob_path, html_blob_bytes, rtf_blob_path, rtf_blob_bytes) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            params![sequence, stored_html, stored_rtf, html_blob_path, html_blob_bytes, rtf_blob_path, rtf_blob_bytes],
                        )
                        .map_err(storage_error)?;
                    } else {
                        tx.execute(
                            "INSERT INTO clipboard_text_formatting(sequence, html, rtf) VALUES(?1, ?2, ?3)",
                            params![sequence, html, rtf],
                        )
                        .map_err(storage_error)?;
                    }
                }
                imported_clipboard += 1;
            }
        }

        if mode == BackupImportMode::Replace {
            let mut stmt = backup
                .prepare("SELECT key, value FROM preferences")
                .map_err(backup_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(backup_error)?;
            let mut pref_count = 0usize;
            for row in rows {
                let (key, value) = row.map_err(backup_error)?;
                pref_count += 1;
                if pref_count > MAX_BACKUP_PREFERENCE_ROWS
                    || key.is_empty()
                    || key.len() > 256
                    || key.contains('\0')
                    || value.contains('\0')
                    || value.len() > clipboard::MAX_TEXT_BYTES
                {
                    return Err("backup_invalid".into());
                }
                if key == "translation_proxy_url"
                    && crate::translation::proxy_contains_credentials(&value)
                {
                    continue;
                }
                if key == "clipboard_sound_feedback_enabled" {
                    continue;
                }
                tx.execute(
                    "INSERT OR REPLACE INTO preferences(key, value) VALUES(?1, ?2)",
                    params![key, value],
                )
                .map_err(storage_error)?;
            }

            // Enqueue any previously referenced images that are no longer referenced after Replace.
            for old_path in old_images {
                let still_used: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM clipboard_records WHERE image_path = ?1)
                            OR EXISTS(SELECT 1 FROM clipboard_file_representations WHERE image_path = ?1)",
                        params![&old_path],
                        |r| r.get(0),
                    )
                    .map_err(storage_error)?;
                if !still_used {
                    tx.execute(
                        "INSERT OR IGNORE INTO clipboard_pending_image_deletions(image_path) VALUES(?1)",
                        params![old_path],
                    )
                    .map_err(storage_error)?;
                }
            }
        }

        tx.commit().map_err(storage_error)?;

        let clipboard_total: i64 = self
            .connection
            .query_row("SELECT count(*) FROM clipboard_records", [], |r| r.get(0))
            .map_err(storage_error)?;
        self.clipboard_total_records = clipboard_total.max(0) as usize;

        Ok(BackupImportReport {
            mode,
            imported_clipboard,
            skipped_clipboard,
            restored_images,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png() -> Vec<u8> {
        // Minimal valid 1x1 PNG signature + chunks.
        vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08,
            0xD7, 0x63, 0xF8, 0xFF, 0xFF, 0x3F, 0x00, 0x05, 0xFE, 0x02, 0xFE, 0xDC, 0xCC, 0x59,
            0xE7, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
        ]
    }

    fn clip_text(id: &str, text: &str) -> clipboard::ClipboardRecord {
        clipboard::ClipboardRecord {
            id: id.into(),
            kind: "text".into(),
            text: text.into(),
            date: "2026-11-24T10:01:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: Some(serde_json::json!({"name": "Notes", "bundleId": "com.apple.Notes"})),
            image_path: None,
            fingerprint: clipboard::fingerprint("text", text.as_bytes()),
        }
    }

    fn clip_image(id: &str, rel_img: &str, png: &[u8]) -> clipboard::ClipboardRecord {
        clipboard::ClipboardRecord {
            id: id.into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-11-24T10:02:00Z".into(),
            is_favorite: true,
            is_pinned: true,
            source_app: None,
            image_path: Some(rel_img.into()),
            fingerprint: clipboard::fingerprint("image", png),
        }
    }

    fn check_missing_image_preserves_destination(attachment: bool) {
        let dir = TempStagingDirGuard::create("nami-backup-missing").unwrap();
        let root = dir.path();
        let images = root.join("images");
        let mut db = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        let png = sample_png();
        let relative = clipboard::store_image(&images, &png, "png").unwrap();
        if attachment {
            let paths = vec!["/fixture.png".to_owned()];
            let text = serde_json::to_string(&paths).unwrap();
            let record = clipboard::ClipboardRecord {
                kind: "files".into(),
                fingerprint: clipboard::fingerprint("files", text.as_bytes()),
                ..clip_text("files", &text)
            };
            db.clipboard_insert_capture(
                &record,
                Some(&clipboard::ClipboardFileRepresentation {
                    paths,
                    image_path: relative.clone(),
                }),
                None,
            )
            .unwrap();
        } else {
            db.clipboard_insert(&clip_image("main", &relative, &png))
                .unwrap();
        }
        let target = root.join("backup.namibak");
        assert_eq!(db.export_backup(&images, &target).unwrap().image_count, 1);
        let original = std::fs::read(&target).unwrap();
        clipboard::remove_image(&images, &relative).unwrap();
        assert!(db.export_backup(&images, &target).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), original);
    }

    #[test]
    fn missing_main_image_preserves_destination() {
        check_missing_image_preserves_destination(false);
    }

    #[test]
    fn missing_attachment_image_preserves_destination() {
        check_missing_image_preserves_destination(true);
    }

    #[test]
    fn publication_enforces_final_two_gib_boundary_without_replacing_old_file() {
        let dir = TempStagingDirGuard::create("nami-backup-boundary").unwrap();
        let source = dir.path().join("sparse.snapshot");
        let file = std::fs::File::create(&source).unwrap();
        let destination = dir.path().join("previous.namibak");
        std::fs::write(&destination, b"previous").unwrap();
        let limit = 2 * 1024 * 1024 * 1024u64;
        file.set_len(limit).unwrap();
        assert_eq!(export_file_size(&source).unwrap(), limit);
        file.set_len(limit + 1).unwrap();
        assert_eq!(
            publish_backup_snapshot(&source, &destination, None).unwrap_err(),
            "backup_export_failed"
        );
        assert_eq!(std::fs::read(&destination).unwrap(), b"previous");

        // 2048 one-MiB chunks (last partial), each with a 16-byte tag, plus the 72-byte header.
        let largest_plaintext = limit - 72 - 2048 * 16;
        assert_eq!(
            encrypted_backup_len(largest_plaintext, DEFAULT_CHUNK_SIZE),
            Some(limit)
        );
        file.set_len(largest_plaintext + 1).unwrap();
        assert_eq!(
            publish_backup_snapshot(&source, &destination, Some("secret")).unwrap_err(),
            "backup_export_failed"
        );
        assert_eq!(std::fs::read(&destination).unwrap(), b"previous");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    #[ignore = "writes two full 2 GiB outputs; run explicitly for release validation"]
    fn publish_exact_two_gib_files() {
        let dir = TempStagingDirGuard::create("nami-full-backup-boundary").unwrap();
        let source = dir.path().join("sparse.snapshot");
        let file = std::fs::File::create(&source).unwrap();
        let dest = dir.path().join("final.namibak");
        let limit = 2 * 1024 * 1024 * 1024u64;
        for (length, password) in [(limit, None), (limit - 72 - 2048 * 16, Some("fixture"))] {
            file.set_len(length).unwrap();
            assert_eq!(
                publish_backup_snapshot(&source, &dest, password).unwrap(),
                limit
            );
            assert_eq!(dest.metadata().unwrap().len(), limit);
            assert_eq!(is_encrypted_backup(&dest).unwrap(), password.is_some());
        }
    }

    #[test]
    fn failed_publish_cleans_private_sibling_in_both_modes() {
        let dir = TempStagingDirGuard::create("nami-backup-publish").unwrap();
        let source = dir.path().join("snapshot");
        std::fs::write(&source, b"sensitive").unwrap();
        let destination = dir.path().join("existing-directory");
        std::fs::create_dir(&destination).unwrap();
        for password in [None, Some("secret")] {
            assert_eq!(
                publish_backup_snapshot(&source, &destination, password).unwrap_err(),
                "backup_export_failed"
            );
            assert!(destination.is_dir());
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn replace_reads_one_archive_snapshot_after_concurrent_image_deletion() {
        let dir = TempStagingDirGuard::create("nami-backup-snapshot").unwrap();
        let images = dir.path().join("source-images");
        let backup = dir.path().join("archive.sqlite3");
        let png = sample_png();
        let path = clipboard::store_image(&images, &png, "png").unwrap();
        let mut src = HistoryDatabase::open(&dir.path().join("source.sqlite3")).unwrap();
        src.clipboard_insert(&clip_image("imported", &path, &png))
            .unwrap();
        src.export_backup(&images, &backup).unwrap();
        let writer = Connection::open(&backup).unwrap();
        writer.pragma_update(None, "journal_mode", "WAL").unwrap();
        let mut prepared = prepare_backup_import(&backup, None).unwrap();
        assert_eq!(
            writer
                .execute("DELETE FROM _nami_backup_images", [])
                .unwrap(),
            1
        );

        let mut live = HistoryDatabase::open(&dir.path().join("live.sqlite3")).unwrap();
        live.clipboard_insert(&clip_text("old", "previous history"))
            .unwrap();
        let restored = dir.path().join("restored-images");
        prepared.restore_images(&restored).unwrap();
        assert_eq!(
            writer
                .execute(
                    "UPDATE clipboard_records SET id='changed-after-restore'",
                    []
                )
                .unwrap(),
            1
        );
        live.commit_prepared_backup_import(prepared, BackupImportMode::Replace)
            .unwrap();
        let imported = live.clipboard_record("imported").unwrap();
        assert_eq!(
            clipboard::read_image(&restored, imported.image_path.as_deref().unwrap()).unwrap(),
            png
        );
    }

    #[test]
    fn oversized_image_is_masked_and_rejected_without_changing_a_prepared_snapshot() {
        let dir = TempStagingDirGuard::create("nami-backup-blob-limit").unwrap();
        let images = dir.path().join("images");
        let source = dir.path().join("source.sqlite3");
        let backup = dir.path().join("backup.sqlite3");
        let src_images = dir.path().join("src_images");
        let png = sample_png();
        let relative = clipboard::store_image(&src_images, &png, "png").unwrap();
        let mut db = HistoryDatabase::open(&source).unwrap();
        db.clipboard_insert(&clip_image("imported", &relative, &png))
            .unwrap();
        db.export_backup(&src_images, &backup).unwrap();
        let mut live = HistoryDatabase::open(&dir.path().join("live.sqlite3")).unwrap();
        live.clipboard_insert(&clip_image("live", &relative, &png))
            .unwrap();
        let conn = Connection::open(&backup).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        let mut prepared = prepare_backup_import(&backup, None).unwrap();
        conn.execute(
            "INSERT INTO _nami_backup_images VALUES ('oversize', '', zeroblob(?1))",
            [clipboard::MAX_IMAGE_BYTES as i64 + 1],
        )
        .unwrap();
        // Check the SQLite projection itself, not just a later Rust rejection of bad content.
        let masked: bool = conn
            .query_row(
                &format!("{BACKUP_IMAGE_ROWS} WHERE image_path='oversize'"),
                [clipboard::MAX_IMAGE_BYTES as i64],
                |row| Ok(matches!(row.get_ref(2)?, rusqlite::types::ValueRef::Null)),
            )
            .unwrap();
        assert!(masked);
        assert_eq!(prepared.restore_images(&images).unwrap(), 1);
        let live_record = live.clipboard_record("live").unwrap();
        assert_eq!(
            clipboard::read_image(&images, live_record.image_path.as_deref().unwrap()).unwrap(),
            png
        );
        assert!(
            matches!(prepare_backup_import(&backup, None), Err(code) if code == "backup_invalid")
        );
    }

    #[test]
    fn backup_export_merge_replace_and_corruption_guards_work() {
        let root = std::env::temp_dir().join(format!("nami-backup-test-{}", uuid::Uuid::new_v4()));
        let src_images = root.join("src_images");
        let dst_images = root.join("dst_images");
        std::fs::create_dir_all(&src_images).unwrap();
        std::fs::create_dir_all(&dst_images).unwrap();

        let src_db_path = root.join("src.sqlite3");
        let mut src = HistoryDatabase::open(&src_db_path).unwrap();
        src.clipboard_insert(&clip_text("cb-1", "clip text one"))
            .unwrap();
        let png = sample_png();
        let rel_img = clipboard::store_image(&src_images, &png, "png").unwrap();
        src.clipboard_insert(&clip_image("cb-2", &rel_img, &png))
            .unwrap();
        src.preference_set("ui_locale", "zh-CN").unwrap();
        src.preference_set("appearance", "dark").unwrap();
        src.preference_set("theme", "fjord").unwrap();
        src.preference_set("clipboard_image_height", "120").unwrap();
        src.preference_set("clipboard_max_text_size_mb", "8")
            .unwrap();
        src.preference_set("clipboard_max_image_size_mb", "48")
            .unwrap();
        src.preference_set("window_position_mode", "cursor")
            .unwrap();
        src.preference_set("translation_window_position_mode", "lastPosition")
            .unwrap();

        let backup_path = root.join("export.namibak");
        let summary = src.export_backup(&src_images, &backup_path).unwrap();
        assert_eq!(summary.clipboard_count, 2);
        assert_eq!(summary.image_count, 1);
        assert!(summary.file_size > 0);

        let inspected = inspect_backup(&backup_path).unwrap();
        assert_eq!(inspected.clipboard_count, 2);
        assert_eq!(inspected.image_count, 1);

        // Simulate legacy v10 backup containing a translation_records table; import must safely ignore it.
        let legacy_path = root.join("legacy-v10.namibak");
        std::fs::copy(&backup_path, &legacy_path).unwrap();
        {
            let conn = Connection::open(&legacy_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE translation_records(id TEXT PRIMARY KEY);
                 INSERT INTO translation_records(id) VALUES('legacy-tr');
                 PRAGMA user_version = 10;",
            )
            .unwrap();
        }
        let legacy_summary = inspect_backup(&legacy_path).unwrap();
        assert_eq!(legacy_summary.clipboard_count, 2);

        // Merge into a destination DB with one overlapping text and different locale.
        let dst_db_path = root.join("dst.sqlite3");
        let mut dst = HistoryDatabase::open(&dst_db_path).unwrap();
        dst.clipboard_insert(&clip_text("cb-local-dup", "clip text one"))
            .unwrap();
        dst.clipboard_insert(&clip_text("cb-local-only", "existing local only"))
            .unwrap();
        dst.preference_set("ui_locale", "en").unwrap();
        dst.preference_set("appearance", "light").unwrap();
        dst.preference_set("theme", "lunar").unwrap();
        dst.preference_set("clipboard_image_height", "48").unwrap();
        dst.preference_set("clipboard_max_text_size_mb", "2")
            .unwrap();
        dst.preference_set("clipboard_max_image_size_mb", "16")
            .unwrap();

        let merge = dst
            .import_backup(&legacy_path, &dst_images, BackupImportMode::Merge)
            .unwrap();
        assert_eq!(merge.imported_clipboard, 1);
        assert_eq!(merge.skipped_clipboard, 1);
        assert_eq!(merge.restored_images, 1);
        // Merge preserves local preferences.
        assert_eq!(dst.preference("ui_locale").unwrap().as_deref(), Some("en"));
        assert_eq!(
            dst.preference("appearance").unwrap().as_deref(),
            Some("light")
        );
        assert_eq!(dst.preference("theme").unwrap().as_deref(), Some("lunar"));
        assert_eq!(
            dst.preference("clipboard_image_height").unwrap().as_deref(),
            Some("48")
        );
        assert_eq!(
            dst.preference("clipboard_max_text_size_mb")
                .unwrap()
                .as_deref(),
            Some("2")
        );
        assert_eq!(
            dst.preference("clipboard_max_image_size_mb")
                .unwrap()
                .as_deref(),
            Some("16")
        );
        // Restored image is readable on disk with valid hash.
        assert_eq!(clipboard::read_image(&dst_images, &rel_img).unwrap(), png);

        // Replace overwrites records and preferences cleanly.
        let replace = dst
            .import_backup(&backup_path, &dst_images, BackupImportMode::Replace)
            .unwrap();
        assert_eq!(replace.imported_clipboard, 2);
        assert_eq!(
            dst.preference("ui_locale").unwrap().as_deref(),
            Some("zh-CN")
        );
        assert_eq!(
            dst.preference("appearance").unwrap().as_deref(),
            Some("dark")
        );
        assert_eq!(dst.preference("theme").unwrap().as_deref(), Some("fjord"));
        assert_eq!(
            dst.preference("clipboard_image_height").unwrap().as_deref(),
            Some("120")
        );
        assert_eq!(
            dst.preference("clipboard_max_text_size_mb")
                .unwrap()
                .as_deref(),
            Some("8")
        );
        assert_eq!(
            dst.preference("clipboard_max_image_size_mb")
                .unwrap()
                .as_deref(),
            Some("48")
        );
        assert_eq!(
            dst.preference("window_position_mode").unwrap().as_deref(),
            Some("cursor")
        );
        assert_eq!(
            dst.preference("translation_window_position_mode")
                .unwrap()
                .as_deref(),
            Some("lastPosition")
        );

        // Invalid / garbage file is rejected without touching destination DB.
        let bad_path = root.join("bad.namibak");
        std::fs::write(&bad_path, b"not a sqlite file").unwrap();
        assert_eq!(inspect_backup(&bad_path).unwrap_err(), "backup_invalid");
        assert_eq!(
            dst.import_backup(&bad_path, &dst_images, BackupImportMode::Merge)
                .unwrap_err(),
            "backup_invalid"
        );

        // Tampered image path (path traversal) is rejected before mutating destination DB.
        let tampered_path = root.join("tampered.namibak");
        std::fs::copy(&backup_path, &tampered_path).unwrap();
        {
            let conn = Connection::open(&tampered_path).unwrap();
            conn.execute(
                "UPDATE _nami_backup_images SET image_path = '../../escape.png'",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            dst.import_backup(&tampered_path, &dst_images, BackupImportMode::Merge)
                .unwrap_err(),
            "backup_invalid"
        );

        drop(src);
        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn encrypted_backup_round_trips_multi_chunk_and_rejects_wrong_password_or_tampering() {
        let root = std::env::temp_dir().join(format!(
            "nami-encrypted-backup-test-{}",
            uuid::Uuid::new_v4()
        ));
        let src_images = root.join("src_images");
        let dst_images = root.join("dst_images");
        std::fs::create_dir_all(&src_images).unwrap();
        std::fs::create_dir_all(&dst_images).unwrap();

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        src.preference_set("ui_locale", "zh-CN").unwrap();
        let png = b"\x89PNG\r\n\x1a\nencrypted-backup-payload".repeat(300);
        let rel_img = clipboard::store_image(&src_images, &png, "png").unwrap();
        src.clipboard_insert(&clipboard::ClipboardRecord {
            id: "enc-img".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2026-11-24T12:00:00.000Z".into(),
            is_favorite: true,
            is_pinned: false,
            source_app: None,
            image_path: Some(rel_img.clone()),
            fingerprint: clipboard::fingerprint("image", &png),
        })
        .unwrap();
        src.clipboard_insert_capture(
            &clipboard::ClipboardRecord {
                id: "enc-rich".into(),
                kind: "text".into(),
                text: "Secret note".into(),
                date: "2026-11-24T12:01:00.000Z".into(),
                is_favorite: false,
                is_pinned: true,
                source_app: None,
                image_path: None,
                fingerprint: clipboard::fingerprint("text", b"Secret note"),
            },
            None,
            Some(&clipboard::ClipboardTextFormatting {
                html: Some(b"<strong>Secret note</strong>".to_vec()),
                rtf: None,
            }),
        )
        .unwrap();

        let plain_path = root.join("plain.namibak");
        let enc_path = root.join("encrypted.namibak");
        src.export_backup(&src_images, &plain_path).unwrap();
        assert!(!is_encrypted_backup(&plain_path).unwrap());

        // Use MIN_PBKDF2_ITERATIONS + 4096-byte chunks so multi-chunk AEAD is exercised fast.
        let enc_size = encrypt_backup_file_with_params(
            &plain_path,
            &enc_path,
            "correct-horse-battery-staple",
            MIN_PBKDF2_ITERATIONS,
            4096,
        )
        .unwrap();
        let plain_len = plain_path.metadata().unwrap().len();
        assert_eq!(enc_size, 72 + plain_len + 16 * plain_len.div_ceil(4096));
        assert_eq!(enc_size, enc_path.metadata().unwrap().len());
        assert!(is_encrypted_backup(&enc_path).unwrap());

        // Missing or wrong password fails cleanly.
        assert_eq!(
            inspect_backup_with_password(&enc_path, None).unwrap_err(),
            "backup_password_required"
        );
        assert_eq!(
            inspect_backup_with_password(&enc_path, Some("wrong-password")).unwrap_err(),
            "backup_wrong_password"
        );

        let summary =
            inspect_backup_with_password(&enc_path, Some("correct-horse-battery-staple")).unwrap();
        assert_eq!(summary.clipboard_count, 2);
        assert_eq!(summary.image_count, 1);
        assert_eq!(summary.file_size, enc_size);

        // Tampered ciphertext and truncated/extended files are rejected.
        let tampered = root.join("tampered.namibak");
        let mut raw = std::fs::read(&enc_path).unwrap();
        raw[ENCRYPTED_HEADER_LEN + 10] ^= 0xFF;
        std::fs::write(&tampered, &raw).unwrap();
        assert_eq!(
            inspect_backup_with_password(&tampered, Some("correct-horse-battery-staple"))
                .unwrap_err(),
            "backup_wrong_password"
        );

        let truncated = root.join("truncated.namibak");
        let mut raw = std::fs::read(&enc_path).unwrap();
        raw.pop();
        std::fs::write(&truncated, &raw).unwrap();
        assert_eq!(
            inspect_backup_with_password(&truncated, Some("correct-horse-battery-staple"))
                .unwrap_err(),
            "backup_invalid"
        );

        // Replace import restores encrypted backup intact and preserves destination on failure.
        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        assert_eq!(
            dst.import_backup_with_password(
                &enc_path,
                &dst_images,
                BackupImportMode::Replace,
                Some("wrong-password"),
            )
            .unwrap_err(),
            "backup_wrong_password"
        );
        let report = dst
            .import_backup_with_password(
                &enc_path,
                &dst_images,
                BackupImportMode::Replace,
                Some("correct-horse-battery-staple"),
            )
            .unwrap();
        assert_eq!(report.imported_clipboard, 2);
        assert_eq!(report.restored_images, 1);
        assert_eq!(clipboard::read_image(&dst_images, &rel_img).unwrap(), png);
        assert!(dst
            .clipboard_text_formatting("enc-rich")
            .unwrap()
            .and_then(|fmt| fmt.html)
            .is_some());
        assert_eq!(
            dst.preference("ui_locale").unwrap().as_deref(),
            Some("zh-CN")
        );

        // Plaintext backup remains backward compatible through import_backup_with_password.
        let plain_report = dst
            .import_backup_with_password(&plain_path, &dst_images, BackupImportMode::Merge, None)
            .unwrap();
        assert_eq!(plain_report.skipped_clipboard, 2);

        // Backup export and import preserve directory_paths for file records and verbatim JPEG images.
        let jpeg = include_bytes!("../../../tests/fixtures/clipboard-wide.jpg");
        let rel_jpg = clipboard::store_image(&src_images, jpeg, "jpg").unwrap();
        assert!(rel_jpg.ends_with(".jpg"));
        let jpg_record = clipboard::ClipboardRecord {
            id: "jpg-backup".into(),
            kind: "image".into(),
            fingerprint: clipboard::fingerprint("image", jpeg),
            text: String::new(),
            date: "2026-11-27T00:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(rel_jpg.clone()),
        };
        src.clipboard_insert_capture(&jpg_record, None, None)
            .unwrap();
        let deleted_folder = root.join("deleted-folder").to_string_lossy().into_owned();
        let folder_text = serde_json::to_string(&vec![&deleted_folder]).unwrap();
        let folder_record = clipboard::ClipboardRecord {
            id: "dir-backup".into(),
            kind: "files".into(),
            fingerprint: clipboard::fingerprint("files", folder_text.as_bytes()),
            text: folder_text,
            date: "2026-11-27T00:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
        };
        src.clipboard_insert_capture_with_dirs(
            &folder_record,
            None,
            None,
            Some(std::slice::from_ref(&deleted_folder)),
        )
        .unwrap();
        let single_img_file = root.join("photo.png").to_string_lossy().into_owned();
        let single_img_text = serde_json::to_string(&vec![&single_img_file]).unwrap();
        let single_img_record = clipboard::ClipboardRecord {
            id: "single-img-backup".into(),
            kind: "files".into(),
            fingerprint: clipboard::fingerprint("files", single_img_text.as_bytes()),
            text: single_img_text,
            date: "2026-11-27T00:00:01Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
        };
        src.clipboard_insert_capture(&single_img_record, None, None)
            .unwrap();
        let dir_backup_path = root.join("dir.namibak");
        src.export_backup(&src_images, &dir_backup_path).unwrap();
        let mut dir_dst = HistoryDatabase::open(&root.join("dir-dst.sqlite3")).unwrap();
        let dir_dst_images = root.join("dir-dst-images");
        std::fs::create_dir_all(&dir_dst_images).unwrap();
        dir_dst
            .import_backup(&dir_backup_path, &dir_dst_images, BackupImportMode::Replace)
            .unwrap();
        assert_eq!(
            dir_dst.clipboard_directory_paths("dir-backup").unwrap(),
            vec![deleted_folder]
        );
        assert_eq!(
            clipboard::read_image(&dir_dst_images, &rel_jpg).unwrap(),
            jpeg
        );
        assert!(
            dir_dst
                .clipboard_detail("single-img-backup")
                .unwrap()
                .is_image_file
        );
        let restored_image_ids: Vec<_> = dir_dst
            .clipboard_page_filtered("", false, Some("image"), None, 20)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert!(restored_image_ids.contains(&"single-img-backup".to_owned()));
        assert!(restored_image_ids.contains(&"jpg-backup".to_owned()));
        assert!(dir_dst
            .clipboard_page_filtered("", false, Some("files"), None, 20)
            .unwrap()
            .records
            .iter()
            .any(|r| r.id == "single-img-backup"));

        drop(dir_dst);
        drop(src);
        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn off_lock_backup_snapshot_and_prepared_import_round_trip() {
        let root = std::env::temp_dir().join(format!("nami-offlock-bak-{}", uuid::Uuid::new_v4()));
        let src_images = root.join("src_images");
        let dst_images = root.join("dst_images");
        std::fs::create_dir_all(&src_images).unwrap();
        std::fs::create_dir_all(&dst_images).unwrap();

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        let png = sample_png();
        let rel_img = clipboard::store_image(&src_images, &png, "png").unwrap();
        src.clipboard_insert(&clip_text("offlock-1", "off-lock backup text"))
            .unwrap();
        src.clipboard_insert(&clip_image("offlock-img", &rel_img, &png))
            .unwrap();
        src.preference_set("appearance", "dark").unwrap();
        src.preference_set("theme", "fjord").unwrap();

        let snapshot_path = root.join("staging.sqlite3");
        src.snapshot_for_backup(&snapshot_path).unwrap();
        drop(src);

        let summary = finalize_backup_snapshot(&snapshot_path, &src_images).unwrap();
        assert_eq!(summary.clipboard_count, 2);
        assert_eq!(summary.image_count, 1);

        let encrypted_path = root.join("encrypted.namibak");
        std::fs::write(&encrypted_path, b"previous backup").unwrap();
        let size =
            publish_backup_snapshot(&snapshot_path, &encrypted_path, Some("s4-offlock-pass"))
                .unwrap();
        assert_eq!(size, encrypted_path.metadata().unwrap().len());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                encrypted_path.metadata().unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        // Prepare validates decryption, quick_check, and SHA-256 without writing to dst_images yet.
        let mut aborted = prepare_backup_import(&encrypted_path, Some("s4-offlock-pass")).unwrap();
        assert!(!dst_images.join(&rel_img).exists());
        assert_eq!(aborted.restore_images(&dst_images).unwrap(), 1);
        assert!(dst_images.join(&rel_img).exists());
        // Model live capture in the unlocked interval between restore and the replace transaction.
        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        let live_image = clipboard::store_image(&dst_images, &png, "png").unwrap();
        dst.clipboard_insert(&clip_image("live-capture", &live_image, &png))
            .unwrap();
        dst.connection
            .execute_batch(
                "CREATE TEMP TRIGGER fail_import BEFORE INSERT ON clipboard_records
            BEGIN SELECT RAISE(ABORT, 'injected commit failure'); END;",
            )
            .unwrap();
        assert!(dst
            .commit_prepared_backup_import(aborted, BackupImportMode::Replace)
            .is_err());
        let live = dst.clipboard_record("live-capture").unwrap();
        assert_eq!(
            clipboard::read_image(&dst_images, live.image_path.as_deref().unwrap()).unwrap(),
            png
        );
        dst.connection
            .execute_batch("DROP TRIGGER fail_import")
            .unwrap();

        let mut prepared = prepare_backup_import(&encrypted_path, Some("s4-offlock-pass")).unwrap();
        assert_eq!(prepared.restore_images(&dst_images).unwrap(), 0);
        let report = dst
            .commit_prepared_backup_import(prepared, BackupImportMode::Replace)
            .unwrap();
        assert_eq!(report.imported_clipboard, 2);
        assert_eq!(report.restored_images, 0);
        assert_eq!(clipboard::read_image(&dst_images, &rel_img).unwrap(), png);
        assert_eq!(
            dst.preference("appearance").unwrap().as_deref(),
            Some("dark")
        );
        assert_eq!(dst.preference("theme").unwrap().as_deref(), Some("fjord"));

        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn staging_files_enforce_0600_and_private_staging_dir_cleans_up() {
        use std::os::unix::fs::PermissionsExt;

        let root =
            std::env::temp_dir().join(format!("nami-backup-perms-test-{}", uuid::Uuid::new_v4()));
        let src_images = root.join("src_images");
        std::fs::create_dir_all(&src_images).unwrap();

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        src.clipboard_insert(&clip_text("perm-1", "sensitive clipboard item"))
            .unwrap();

        let snapshot_path = root.join("snapshot.sqlite3");
        src.snapshot_for_backup(&snapshot_path).unwrap();
        let snap_mode = std::fs::symlink_metadata(&snapshot_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(snap_mode, 0o600);
        assert_eq!(
            src.snapshot_for_backup(&snapshot_path).unwrap_err(),
            "backup_export_failed"
        );

        finalize_backup_snapshot(&snapshot_path, &src_images).unwrap();

        let restricted_path = root.join("restricted.namibak");
        let file = create_restricted_temp_file(&restricted_path).unwrap();
        drop(file);
        let restricted_mode = std::fs::symlink_metadata(&restricted_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(restricted_mode, 0o600);

        let encrypted_path = root.join("encrypted.namibak");
        encrypt_backup_file_with_params(
            &snapshot_path,
            &encrypted_path,
            "perm-pass",
            MIN_PBKDF2_ITERATIONS,
            4096,
        )
        .unwrap();
        let enc_mode = std::fs::symlink_metadata(&encrypted_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(enc_mode, 0o600);

        let prepared = prepare_backup_import(&encrypted_path, Some("perm-pass")).unwrap();
        let staging_dir = prepared
            ._temp_dir
            .as_ref()
            .expect("encrypted prepare must create private staging dir")
            .path()
            .to_path_buf();
        let staging_file = prepared
            ._temp_file
            .as_ref()
            .expect("encrypted prepare must create staging file")
            .0
            .clone();
        let dir_mode = std::fs::symlink_metadata(&staging_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let file_mode = std::fs::symlink_metadata(&staging_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
        drop(prepared);
        assert!(!staging_file.exists());
        assert!(!staging_dir.exists());

        drop(src);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn import_rejects_malformed_record_rows_with_backup_invalid_and_rolls_back_atomically() {
        let root = std::env::temp_dir().join(format!(
            "nami-backup-validation-test-{}",
            uuid::Uuid::new_v4()
        ));
        let src_images = root.join("src_images");
        let dst_images = root.join("dst_images");
        std::fs::create_dir_all(&src_images).unwrap();
        std::fs::create_dir_all(&dst_images).unwrap();

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        src.clipboard_insert(&clip_text("base-text", "valid base record"))
            .unwrap();
        let png = sample_png();
        let rel_img = clipboard::store_image(&src_images, &png, "png").unwrap();
        src.clipboard_insert(&clip_image("base-img", &rel_img, &png))
            .unwrap();

        let valid_backup = root.join("valid.namibak");
        src.export_backup(&src_images, &valid_backup).unwrap();

        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        dst.clipboard_insert(&clip_text("live-keep", "must survive failed replace"))
            .unwrap();

        let mut assert_rejected = |label: &str, tamper: &dyn Fn(&Connection)| {
            let case_bak = root.join(format!("bad-{label}.namibak"));
            std::fs::copy(&valid_backup, &case_bak).unwrap();
            {
                let conn = Connection::open(&case_bak).unwrap();
                tamper(&conn);
            }
            let err = dst
                .import_backup(&case_bak, &dst_images, BackupImportMode::Replace)
                .unwrap_err();
            assert_eq!(
                err, "backup_invalid",
                "case {label} must return backup_invalid"
            );
            // Live DB must remain untouched after atomic rollback.
            assert_eq!(
                dst.clipboard_record("live-keep").unwrap().text,
                "must survive failed replace",
                "case {label} must roll back live DB atomically"
            );
            assert!(dst.clipboard_record("base-text").is_err());
        };

        // 1. Oversized text (> MAX_TEXT_BYTES)
        assert_rejected("oversized-text", &|conn| {
            let huge = "a".repeat(clipboard::MAX_TEXT_BYTES + 1);
            conn.execute(
                "UPDATE clipboard_contents SET text = ?1 WHERE sequence = (SELECT sequence FROM clipboard_records WHERE id = 'base-text')",
                params![huge],
            )
            .unwrap();
        });

        // 2. NUL byte in text
        assert_rejected("nul-text", &|conn| {
            conn.execute(
                "UPDATE clipboard_contents SET text = ?1 WHERE sequence = (SELECT sequence FROM clipboard_records WHERE id = 'base-text')",
                params!["abc\0def"],
            )
            .unwrap();
        });

        // 3. Dangling image_path (well-formed format, but not present in _nami_backup_images)
        assert_rejected("dangling-image-path", &|conn| {
            let missing = format!("origin/00/{}.png", "0".repeat(64));
            conn.execute(
                "UPDATE clipboard_records SET image_path = ?1 WHERE id = 'base-img'",
                params![missing],
            )
            .unwrap();
        });

        // 4. Invalid kind (drop CHECK constraint via table recreation)
        assert_rejected("invalid-kind", &|conn| {
            conn.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 CREATE TABLE clipboard_records_new AS SELECT * FROM clipboard_records;
                 UPDATE clipboard_records_new SET kind = 'video' WHERE id = 'base-text';
                 DROP TABLE clipboard_records;
                 ALTER TABLE clipboard_records_new RENAME TO clipboard_records;",
            )
            .unwrap();
        });

        // 5. Invalid is_favorite (out of 0..=1 range and non-integer type)
        assert_rejected("invalid-is-favorite-range", &|conn| {
            conn.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 CREATE TABLE clipboard_records_new AS SELECT * FROM clipboard_records;
                 UPDATE clipboard_records_new SET is_favorite = 2 WHERE id = 'base-text';
                 DROP TABLE clipboard_records;
                 ALTER TABLE clipboard_records_new RENAME TO clipboard_records;",
            )
            .unwrap();
        });
        assert_rejected("invalid-is-favorite-type", &|conn| {
            conn.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 CREATE TABLE clipboard_records_new AS SELECT * FROM clipboard_records;
                 UPDATE clipboard_records_new SET is_favorite = 'yes' WHERE id = 'base-text';
                 DROP TABLE clipboard_records;
                 ALTER TABLE clipboard_records_new RENAME TO clipboard_records;",
            )
            .unwrap();
        });

        // 6. Oversized title (> 200 scalars) & NUL byte in title
        assert_rejected("oversized-title", &|conn| {
            conn.execute(
                "UPDATE clipboard_records SET title = ?1 WHERE id = 'base-text'",
                params!["x".repeat(201)],
            )
            .unwrap();
        });
        assert_rejected("nul-title", &|conn| {
            conn.execute(
                "UPDATE clipboard_records SET title = ?1 WHERE id = 'base-text'",
                params!["bad\0title"],
            )
            .unwrap();
        });

        // 7. Invalid fingerprint & invalid RFC3339 date
        assert_rejected("bad-fingerprint", &|conn| {
            conn.execute(
                "UPDATE clipboard_records SET fingerprint = 'not-a-hex64' WHERE id = 'base-text'",
                [],
            )
            .unwrap();
        });
        assert_rejected("bad-date", &|conn| {
            conn.execute(
                "UPDATE clipboard_records SET date = 'not-a-date' WHERE id = 'base-text'",
                [],
            )
            .unwrap();
        });

        // 8. Text record with non-null image_path and image record with invalid pin_paste_key
        assert_rejected("text-with-image-path", &|conn| {
            conn.execute(
                "UPDATE clipboard_records SET image_path = ?1 WHERE id = 'base-text'",
                params![&rel_img],
            )
            .unwrap();
        });
        assert_rejected("bad-pin-paste-key", &|conn| {
            conn.execute(
                "UPDATE clipboard_records SET is_pinned = 0, pin_paste_key = 'A' WHERE id = 'base-img'",
                [],
            )
            .unwrap();
        });

        // 9. Missing required table returns backup_invalid (not storage_unavailable)
        assert_rejected("missing-contents-table", &|conn| {
            conn.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE clipboard_contents;")
                .unwrap();
        });

        drop(src);
        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_export_and_import_preserve_favorite_order_and_accept_legacy_backups() {
        let root = std::env::temp_dir().join(format!("nami-bk-fav-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let src_img_root = root.join("src_img");
        let dst_img_root = root.join("dst_img");
        std::fs::create_dir_all(&src_img_root).unwrap();
        std::fs::create_dir_all(&dst_img_root).unwrap();

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        for (id, date) in [
            ("fav-a", "2026-11-20T01:00:00.000Z"),
            ("fav-b", "2026-11-20T02:00:00.000Z"),
            ("fav-c", "2026-11-20T03:00:00.000Z"),
        ] {
            let mut item = clipboard::ClipboardRecord {
                id: id.into(),
                kind: "text".into(),
                text: id.into(),
                date: date.into(),
                is_favorite: true,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: clipboard::fingerprint("text", id.as_bytes()),
            };
            src.clipboard_insert(&item).unwrap();
            item.is_pinned = false;
        }
        src.clipboard_reorder(
            clipboard::ClipboardReorderScope::Favorites,
            "fav-a",
            None,
            Some("fav-c"),
        )
        .unwrap();

        let staging = root.join("backup.namibak");
        src.export_backup(&src_img_root, &staging).unwrap();

        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        dst.import_backup(&staging, &dst_img_root, BackupImportMode::Replace)
            .unwrap();
        let restored: Vec<_> = dst
            .clipboard_page("", true, None, 10)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(restored, vec!["fav-a", "fav-c", "fav-b"]);

        // Legacy backup without favorite_order column falls back to created_at.
        let legacy_backup = root.join("legacy.namibak");
        std::fs::copy(&staging, &legacy_backup).unwrap();
        {
            let conn = Connection::open(&legacy_backup).unwrap();
            conn.execute_batch(
                "DROP INDEX IF EXISTS clipboard_favorites_order;
                 DROP INDEX IF EXISTS clipboard_kind_favorites_order;
                 DROP INDEX IF EXISTS clipboard_kind_subtype_favorites_order;
                 DROP INDEX IF EXISTS clipboard_image_filter_favorites_order;
                 DROP INDEX IF EXISTS clipboard_bookmark_order;
                 ALTER TABLE clipboard_records DROP COLUMN favorite_order;",
            )
            .unwrap();
        }
        let mut legacy_dst = HistoryDatabase::open(&root.join("legacy_dst.sqlite3")).unwrap();
        legacy_dst
            .import_backup(&legacy_backup, &dst_img_root, BackupImportMode::Replace)
            .unwrap();
        let legacy_restored: Vec<_> = legacy_dst
            .clipboard_page("", true, None, 10)
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(legacy_restored, vec!["fav-c", "fav-b", "fav-a"]);

        drop(src);
        drop(dst);
        drop(legacy_dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_export_and_import_preserve_bookmark_groups_and_handle_merge_limits() {
        let root = std::env::temp_dir().join(format!("nami_bm_bak_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let src_img = root.join("src_img");
        let dst_img = root.join("dst_img");
        std::fs::create_dir_all(&src_img).unwrap();
        std::fs::create_dir_all(&dst_img).unwrap();
        let backup_file = root.join("bm.namibak");
        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();

        let g_work = src.bookmark_group_create("Work", "emerald").unwrap();
        let g_read = src.bookmark_group_create("Read", "slate").unwrap();
        for (id, grp) in [
            ("r-work", Some(g_work.id.as_str())),
            ("r-read", Some(g_read.id.as_str())),
            ("r-none", None),
        ] {
            let body = format!("Body {id}");
            src.clipboard_insert(&crate::clipboard::ClipboardRecord {
                id: id.into(),
                kind: "text".into(),
                text: body.clone(),
                date: "2026-12-01T10:00:00Z".into(),
                is_favorite: grp.is_some(),
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: clipboard::fingerprint("text", body.as_bytes()),
            })
            .unwrap();
            if let Some(gid) = grp {
                src.clipboard_set_bookmark(id, Some(gid)).unwrap();
            }
        }
        src.export_backup(&src_img, &backup_file).unwrap();

        // Replace mode preserves exact bookmark groups and record assignments.
        let mut dst_replace = HistoryDatabase::open(&root.join("replace.sqlite3")).unwrap();
        dst_replace
            .import_backup(&backup_file, &dst_img, BackupImportMode::Replace)
            .unwrap();
        let rep_groups = dst_replace.bookmark_groups().unwrap();
        assert_eq!(rep_groups.len(), 2);
        assert_eq!(rep_groups[0].name, "Work");
        assert_eq!(rep_groups[1].name, "Read");
        assert_eq!(
            dst_replace
                .clipboard_detail("r-work")
                .unwrap()
                .bookmark_id
                .as_deref(),
            Some(g_work.id.as_str())
        );

        // Merge mode reuses same-name groups, respects MAX_BOOKMARK_GROUPS (5), and unbookmarks overflow groups.
        let mut dst_merge = HistoryDatabase::open(&root.join("merge.sqlite3")).unwrap();
        let existing_work = dst_merge.bookmark_group_create("work", "crimson").unwrap();
        for (i, color) in ["teal", "azure", "amber", "violet"].into_iter().enumerate() {
            dst_merge
                .bookmark_group_create(&format!("Fill {}", i + 2), color)
                .unwrap();
        }
        dst_merge
            .import_backup(&backup_file, &dst_img, BackupImportMode::Merge)
            .unwrap();
        assert_eq!(dst_merge.bookmark_groups().unwrap().len(), 5);
        // "Work" remapped to destination's existing "work" group id; "Read" overflowed 5-cap so r-read becomes unbookmarked.
        assert_eq!(
            dst_merge
                .clipboard_detail("r-work")
                .unwrap()
                .bookmark_id
                .as_deref(),
            Some(existing_work.id.as_str())
        );
        let r_read = dst_merge.clipboard_detail("r-read").unwrap();
        assert_eq!(r_read.bookmark_id, None);
        assert!(!r_read.is_favorite);

        drop(src);
        drop(dst_replace);
        drop(dst_merge);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_export_and_import_preserve_multi_tag_order_and_independent_sort() {
        let root = std::env::temp_dir().join(format!("nami_multitag_bak_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let src_img = root.join("src_img");
        let dst_img = root.join("dst_img");
        std::fs::create_dir_all(&src_img).unwrap();
        std::fs::create_dir_all(&dst_img).unwrap();
        let backup_file = root.join("multitag.namibak");

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        let g1 = src.bookmark_group_create("Work", "azure").unwrap();
        let g2 = src.bookmark_group_create("Code", "emerald").unwrap();
        let g3 = src.bookmark_group_create("Docs", "amber").unwrap();
        for (id, text) in [("a", "alpha"), ("b", "beta")] {
            let rec = crate::clipboard::ClipboardRecord {
                id: id.into(),
                kind: "text".into(),
                text: text.into(),
                date: "2026-12-01T10:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: clipboard::fingerprint("text", text.as_bytes()),
            };
            src.clipboard_insert(&rec).unwrap();
        }
        src.clipboard_set_bookmarks("a", &[g1.id.clone(), g2.id.clone(), g3.id.clone()])
            .unwrap();
        src.clipboard_set_bookmarks("b", &[g1.id.clone(), g2.id.clone()])
            .unwrap();
        src.clipboard_reorder_in_bookmark(
            clipboard::ClipboardReorderScope::Favorites,
            "a",
            None,
            Some("b"),
            Some(&g1.id),
        )
        .unwrap();
        src.export_backup(&src_img, &backup_file).unwrap();

        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        dst.import_backup(&backup_file, &dst_img, BackupImportMode::Replace)
            .unwrap();
        let detail_a = dst.clipboard_detail("a").unwrap();
        assert_eq!(
            detail_a.bookmark_ids,
            vec![g1.id.clone(), g2.id.clone(), g3.id]
        );
        let group_ids = |db: &HistoryDatabase, gid: &str| -> Vec<String> {
            db.clipboard_page_with_bookmark(
                "",
                false,
                Some(gid),
                None,
                None,
                10,
                clipboard::ClipboardSearchOptions::default(),
            )
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.id)
            .collect()
        };
        assert_eq!(group_ids(&dst, &g1.id), vec!["a", "b"]);
        assert_eq!(group_ids(&dst, &g2.id), vec!["b", "a"]);

        drop(src);
        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_import_normalizes_legacy_olive_and_indigo_bookmark_colors() {
        let root = std::env::temp_dir().join(format!("nami_bm_legacy_bak_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let src_img = root.join("src_img");
        let dst_img = root.join("dst_img");
        std::fs::create_dir_all(&src_img).unwrap();
        std::fs::create_dir_all(&dst_img).unwrap();
        let backup_file = root.join("legacy_bm.namibak");

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        src.bookmark_group_create("LimeOld", "emerald").unwrap();
        src.bookmark_group_create("IndigoOld", "azure").unwrap();
        src.export_backup(&src_img, &backup_file).unwrap();

        // Simulate a backup exported by an older app version containing olive/indigo colors.
        {
            let bak = rusqlite::Connection::open(&backup_file).unwrap();
            bak.execute_batch(
                "UPDATE bookmark_groups SET color='olive' WHERE name='LimeOld';
                 UPDATE bookmark_groups SET color='indigo' WHERE name='IndigoOld';",
            )
            .unwrap();
        }

        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        dst.import_backup(&backup_file, &dst_img, BackupImportMode::Replace)
            .unwrap();
        let imported = dst.bookmark_groups().unwrap();
        assert_eq!(imported.len(), 2);
        assert_eq!(imported[0].name, "LimeOld");
        assert_eq!(imported[0].color, "emerald");
        assert_eq!(imported[1].name, "IndigoOld");
        assert_eq!(imported[1].color, "azure");

        drop(src);
        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_export_and_replace_import_round_trip_batch1_preferences_and_clear_missing_legacy_keys(
    ) {
        let root =
            std::env::temp_dir().join(format!("nami-bk-batch1-prefs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let src_img = root.join("src_img");
        let dst_img = root.join("dst_img");
        std::fs::create_dir_all(&src_img).unwrap();
        std::fs::create_dir_all(&dst_img).unwrap();

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        src.preferences_set_batch(&[
            ("clipboard_promote_on_paste", "false".into()),
            ("clipboard_delete_confirm_policy", "always".into()),
            ("clipboard_keep_search_on_hide", "true".into()),
            ("clipboard_keep_filter_on_hide", "true".into()),
        ])
        .unwrap();
        let batch1_backup = root.join("batch1.namibak");
        src.export_backup(&src_img, &batch1_backup).unwrap();

        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        dst.import_backup(&batch1_backup, &dst_img, BackupImportMode::Replace)
            .unwrap();
        assert_eq!(
            dst.preference("clipboard_promote_on_paste")
                .unwrap()
                .as_deref(),
            Some("false")
        );
        assert_eq!(
            dst.preference("clipboard_delete_confirm_policy")
                .unwrap()
                .as_deref(),
            Some("always")
        );
        assert_eq!(
            dst.preference("clipboard_keep_search_on_hide")
                .unwrap()
                .as_deref(),
            Some("true")
        );
        assert_eq!(
            dst.preference("clipboard_keep_filter_on_hide")
                .unwrap()
                .as_deref(),
            Some("true")
        );

        // Legacy backup without Batch 1 keys clears local overrides on Replace so loader defaults apply.
        let legacy_src = HistoryDatabase::open(&root.join("legacy.sqlite3")).unwrap();
        let legacy_backup = root.join("legacy.namibak");
        legacy_src.export_backup(&src_img, &legacy_backup).unwrap();
        dst.import_backup(&legacy_backup, &dst_img, BackupImportMode::Replace)
            .unwrap();
        for key in [
            "clipboard_promote_on_paste",
            "clipboard_delete_confirm_policy",
            "clipboard_keep_search_on_hide",
            "clipboard_keep_filter_on_hide",
        ] {
            assert_eq!(dst.preference(key).unwrap(), None, "key {key}");
        }

        drop(src);
        drop(legacy_src);
        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_export_and_replace_import_round_trip_batch2_preferences_and_clear_missing_legacy_keys(
    ) {
        let root =
            std::env::temp_dir().join(format!("nami-bk-batch2-prefs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let src_img = root.join("src_img");
        let dst_img = root.join("dst_img");
        std::fs::create_dir_all(&src_img).unwrap();
        std::fs::create_dir_all(&dst_img).unwrap();

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        src.preferences_set_batch(&[
            ("show_in_menu_bar", "false".into()),
            ("show_recent_copy_in_menu_bar", "true".into()),
            ("window_opacity", "45".into()),
            ("clipboard_clear_on_quit", "true".into()),
            ("clipboard_show_invisible_characters", "true".into()),
        ])
        .unwrap();
        let batch2_backup = root.join("batch2.namibak");
        src.export_backup(&src_img, &batch2_backup).unwrap();

        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        dst.import_backup(&batch2_backup, &dst_img, BackupImportMode::Replace)
            .unwrap();
        assert_eq!(
            dst.preference("show_in_menu_bar").unwrap().as_deref(),
            Some("false")
        );
        assert_eq!(
            dst.preference("window_opacity").unwrap().as_deref(),
            Some("45")
        );
        for key in [
            "show_recent_copy_in_menu_bar",
            "clipboard_clear_on_quit",
            "clipboard_show_invisible_characters",
        ] {
            assert_eq!(
                dst.preference(key).unwrap().as_deref(),
                Some("true"),
                "key {key}"
            );
        }

        // Legacy backup without Batch 2 keys clears local overrides on Replace so loader defaults apply.
        let legacy_src = HistoryDatabase::open(&root.join("legacy.sqlite3")).unwrap();
        let legacy_backup = root.join("legacy.namibak");
        legacy_src.export_backup(&src_img, &legacy_backup).unwrap();
        dst.import_backup(&legacy_backup, &dst_img, BackupImportMode::Replace)
            .unwrap();
        for key in [
            "show_in_menu_bar",
            "show_recent_copy_in_menu_bar",
            "window_opacity",
            "clipboard_clear_on_quit",
            "clipboard_show_invisible_characters",
        ] {
            assert_eq!(dst.preference(key).unwrap(), None, "key {key}");
        }

        drop(src);
        drop(legacy_src);
        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn backup_import_rebuilds_missing_title_search_index() {
        let root =
            std::env::temp_dir().join(format!("nami-bk-title-fallback-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let src_img = root.join("src_img");
        let dst_img = root.join("dst_img");
        std::fs::create_dir_all(&src_img).unwrap();
        std::fs::create_dir_all(&dst_img).unwrap();

        let mut src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        src.clipboard_insert(&clipboard::ClipboardRecord {
            id: "bk-titled".into(),
            kind: "text".into(),
            text: "plain body without keyword".into(),
            date: "2026-12-14T00:00:00.000Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: clipboard::fingerprint("text", b"plain body without keyword"),
        })
        .unwrap();
        src.clipboard_edit("bk-titled", "ÉCOLE 备份标题", None)
            .unwrap();
        let staging = root.join("titled.namibak");
        src.export_backup(&src_img, &staging).unwrap();

        // Simulate a backup snapshot missing clipboard_titles for the titled record.
        {
            let conn = Connection::open(&staging).unwrap();
            conn.execute("DELETE FROM clipboard_titles", []).unwrap();
        }

        let mut dst = HistoryDatabase::open(&root.join("dst.sqlite3")).unwrap();
        dst.import_backup(&staging, &dst_img, BackupImportMode::Replace)
            .unwrap();

        let found = dst.clipboard_page("école 备份", false, None, 10).unwrap();
        assert_eq!(found.total_records, 1);
        assert_eq!(found.records[0].id, "bk-titled");

        drop(src);
        drop(dst);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn open_validated_backup_rejects_views_triggers_and_symlinked_wal() {
        let root = std::env::temp_dir().join(format!("nami-bk-guard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        // 1) Crafted backup containing a VIEW must be rejected before querying.
        let view_path = root.join("view.namibak");
        {
            let conn = Connection::open(&view_path).unwrap();
            conn.pragma_update(None, "application_id", APPLICATION_ID)
                .unwrap();
            conn.pragma_update(None, "user_version", VERSION).unwrap();
            conn.execute_batch(
                "CREATE VIEW _nami_backup_meta AS SELECT 'format_version' AS key, '1' AS value;",
            )
            .unwrap();
        }
        assert_eq!(inspect_backup(&view_path).unwrap_err(), "backup_invalid");

        // 2) Crafted backup containing a TRIGGER must be rejected before querying.
        let trigger_path = root.join("trigger.namibak");
        {
            let conn = Connection::open(&trigger_path).unwrap();
            conn.pragma_update(None, "application_id", APPLICATION_ID)
                .unwrap();
            conn.pragma_update(None, "user_version", VERSION).unwrap();
            conn.execute_batch(
                "CREATE TABLE _nami_backup_meta (key TEXT PRIMARY KEY, value TEXT);
                 CREATE TRIGGER bad_trigger AFTER INSERT ON _nami_backup_meta BEGIN SELECT 1; END;",
            )
            .unwrap();
        }
        assert_eq!(inspect_backup(&trigger_path).unwrap_err(), "backup_invalid");

        // 3) WAL-flagged backup with a symlinked -wal sidecar must be rejected.
        #[cfg(unix)]
        {
            let wal_path = root.join("wal.namibak");
            {
                let conn = Connection::open(&wal_path).unwrap();
                conn.pragma_update(None, "application_id", APPLICATION_ID)
                    .unwrap();
                conn.pragma_update(None, "user_version", VERSION).unwrap();
                conn.pragma_update(None, "journal_mode", "WAL").unwrap();
                conn.execute(
                    "CREATE TABLE _nami_backup_meta (key TEXT PRIMARY KEY, value TEXT)",
                    [],
                )
                .unwrap();
            }
            let target = root.join("real.wal");
            std::fs::write(&target, b"fake").unwrap();
            let sidecar = root.join("wal.namibak-wal");
            let _ = std::fs::remove_file(&sidecar);
            std::os::unix::fs::symlink(&target, &sidecar).unwrap();
            assert_eq!(inspect_backup(&wal_path).unwrap_err(), "backup_invalid");
        }

        // 4) Valid backup whose path contains '#', '?', and spaces opens cleanly.
        let src_img = root.join("src-img");
        std::fs::create_dir_all(&src_img).unwrap();
        let src = HistoryDatabase::open(&root.join("src.sqlite3")).unwrap();
        let special_dir = root.join("dir #1 ? copy");
        std::fs::create_dir_all(&special_dir).unwrap();
        let special_path = special_dir.join("backup #1?.namibak");
        src.export_backup(&src_img, &special_path).unwrap();
        assert!(inspect_backup(&special_path).is_ok());

        drop(src);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn publish_temp_file_enforces_mode_and_classifies_non_posix_chmod_errors() {
        use std::os::unix::fs::PermissionsExt;

        for kind in [
            std::io::ErrorKind::Unsupported,
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::InvalidInput,
        ] {
            assert!(is_non_posix_chmod_error(&std::io::Error::from(kind)));
        }
        for kind in [
            std::io::ErrorKind::NotFound,
            std::io::ErrorKind::Other,
            std::io::ErrorKind::Interrupted,
        ] {
            assert!(!is_non_posix_chmod_error(&std::io::Error::from(kind)));
        }

        let root = std::env::temp_dir().join(format!("nami-publish-tmp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("backup.tmp");
        let file = create_publish_temp_file(&target).unwrap();
        drop(file);
        let mode = std::fs::symlink_metadata(&target)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            create_publish_temp_file(&target).unwrap_err(),
            "backup_export_failed"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
