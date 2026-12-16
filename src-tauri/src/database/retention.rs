use super::{storage_error, HistoryDatabase};
use crate::clipboard::{valid_image_name, CleanupPreview, HistoryPolicy};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const CLIPBOARD_TABLE: &str = "clipboard_records";
const CLIPBOARD_POLICY_KEY: &str = "clipboard_history_policy";

pub(super) fn candidates() -> &'static str {
    "WITH cleanup(sequence) AS (
        SELECT sequence FROM clipboard_records WHERE ?2 != 0 AND (?2 & CASE WHEN is_favorite=0 AND is_pinned=0 THEN 1 ELSE 2 * is_favorite + 4 * is_pinned END) != 0
        UNION ALL
        SELECT sequence FROM (SELECT sequence FROM clipboard_records WHERE ?1 IS NOT NULL AND is_favorite=0 AND is_pinned=0
            ORDER BY created_at DESC,sequence DESC LIMIT -1 OFFSET COALESCE(?1,0))
        UNION
        SELECT sequence FROM clipboard_records WHERE ?3 IS NOT NULL AND is_favorite=0 AND is_pinned=0 AND date < ?4 AND unixepoch(date,'subsec') < ?3/1000.0
    )"
}

pub(super) fn cleanup_parameters(
    policy: Option<HistoryPolicy>,
    categories: u8,
    now: i64,
) -> (Option<u32>, u8, Option<i64>, Option<String>) {
    let cutoff_ms = policy
        .and_then(|value| value.max_age_days)
        .map(|days| now - i64::from(days) * 86_400_000);
    // +1 day slack guarantees index range covers any RFC3339 timezone offset before exact unixepoch check.
    let cutoff_iso_upper = cutoff_ms.and_then(|ms| {
        chrono::DateTime::from_timestamp_millis(ms.saturating_add(86_400_000))
            .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    });
    (
        policy.and_then(|value| (value.limit > 0).then_some(value.limit)),
        categories,
        cutoff_ms,
        cutoff_iso_upper,
    )
}

#[derive(Clone, Copy)]
pub(super) struct CleanupContext<'a> {
    pub policy: Option<HistoryPolicy>,
    pub categories: u8,
    pub now: i64,
    pub image_root: Option<&'a Path>,
    pub storage_budget_override: Option<u64>,
}

pub(super) fn check_cleanup(
    connection: &Connection,
    ctx: CleanupContext<'_>,
    expected: Option<&str>,
) -> Result<Option<Vec<i64>>, String> {
    validate_scope(ctx.policy)?;
    if (ctx.policy.is_some() && ctx.categories != 0)
        || (ctx.policy.is_none() && (expected.is_none() || !(1..=7).contains(&ctx.categories)))
    {
        return Err("invalid_argument".into());
    }
    if let Some(expected) = expected {
        let (preview, sequences) = cleanup_preview_with_sequences(connection, ctx)?;
        if preview.token != expected {
            return Err("clipboard_cleanup_changed".into());
        }
        return Ok(sequences);
    }
    Ok(None)
}

pub(super) fn persist_limit(
    connection: &Connection,
    policy: Option<HistoryPolicy>,
    expected: Option<&str>,
) -> Result<(), String> {
    if let (Some(policy), Some(_)) = (policy, expected) {
        let value = serde_json::to_string(&policy).map_err(|_| "storage_record")?;
        connection
            .execute(
                "INSERT INTO preferences(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                (CLIPBOARD_POLICY_KEY, value),
            )
            .map_err(storage_error)?;
    }
    Ok(())
}

fn validate_scope(policy: Option<HistoryPolicy>) -> Result<(), String> {
    if policy.is_some_and(|value| !value.valid()) {
        return Err("invalid_argument".into());
    }
    Ok(())
}

fn disk_image_size(image_root: &Path, relative: &str) -> u64 {
    if !valid_image_name(relative) {
        return 0;
    }
    std::fs::symlink_metadata(image_root.join(relative))
        .ok()
        .filter(|meta| meta.is_file())
        .map_or(0, |meta| meta.len())
}

pub(super) fn clipboard_storage_overflow_sequences(
    connection: &Connection,
    already_removed: &HashSet<i64>,
    max_bytes: u64,
    image_root: Option<&Path>,
) -> Result<Vec<i64>, String> {
    fn db_bytes(row: &rusqlite::Row<'_>) -> Result<u64, String> {
        let bytes: i64 = row.get(1).map_err(storage_error)?;
        u64::try_from(bytes).map_err(|_| "storage_corrupt".into())
    }

    fn image_paths(row: &rusqlite::Row<'_>) -> rusqlite::Result<impl Iterator<Item = String>> {
        let primary: Option<String> = row.get(2)?;
        let file: Option<String> = row.get(3)?;
        let file = file.filter(|path| Some(path) != primary.as_ref());
        Ok(primary.into_iter().chain(file))
    }

    // Preview may run outside the cleanup write transaction; keep both scans on one snapshot.
    let _snapshot = connection
        .is_autocommit()
        .then(|| connection.unchecked_transaction())
        .transpose()
        .map_err(storage_error)?;
    let has_blobs =
        super::clipboard::has_column(connection, "clipboard_contents", "text_blob_bytes")?;
    let padded_bytes =
        if super::clipboard::has_column(connection, "clipboard_contents", "padded_folded")? {
            "+ COALESCE(octet_length(c.padded_folded),0)"
        } else {
            ""
        };
    let blob_expr = if has_blobs {
        "+ COALESCE(c.text_blob_bytes, 0) + COALESCE(fmt.html_blob_bytes, 0) + COALESCE(fmt.rtf_blob_bytes, 0)"
    } else {
        ""
    };
    let sql = format!(
        "SELECT
            r.sequence,
            (
                octet_length(r.id) + octet_length(r.kind) + octet_length(r.summary)
                + octet_length(r.date) + octet_length(r.title) + octet_length(r.fingerprint)
                + COALESCE(octet_length(r.image_path), 0)
                + COALESCE(octet_length(c.text) + octet_length(c.search_folded), 0)
                + COALESCE(octet_length(t.search_folded), 0)
                + COALESCE(octet_length(o.search_folded) + COALESCE(octet_length(o.original_text), 0), 0)
                + COALESCE(octet_length(f.paths) + octet_length(f.image_path), 0)
                + COALESCE(COALESCE(length(fmt.html), 0) + COALESCE(length(fmt.rtf), 0), 0)
                {padded_bytes}
                {blob_expr}
            ) AS db_bytes,
            r.image_path,
            f.image_path
        FROM clipboard_records r
        LEFT JOIN clipboard_contents c ON c.sequence = r.sequence
        LEFT JOIN clipboard_titles t ON t.sequence = r.sequence
        LEFT JOIN clipboard_ocr o ON o.sequence = r.sequence
        LEFT JOIN clipboard_file_representations f ON f.sequence = r.sequence
        LEFT JOIN clipboard_text_formatting fmt ON fmt.sequence = r.sequence"
    );
    let mut images: HashMap<String, (usize, u64)> = HashMap::new();
    let mut total_bytes = 0u64;
    {
        let mut stmt = connection.prepare_cached(&sql).map_err(storage_error)?;
        let mut rows = stmt.query([]).map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            let sequence = row.get::<_, i64>(0).map_err(storage_error)?;
            if already_removed.contains(&sequence) {
                continue;
            }
            total_bytes = total_bytes.saturating_add(db_bytes(row)?);
            if image_root.is_some() {
                for path in image_paths(row).map_err(storage_error)? {
                    images.entry(path).or_default().0 += 1;
                }
            }
        }
    }
    if let Some(root) = image_root {
        for (path, (_, size)) in &mut images {
            *size = disk_image_size(root, path);
            total_bytes = total_bytes.saturating_add(*size);
        }
    }
    if total_bytes <= max_bytes {
        return Ok(Vec::new());
    }

    let candidates_sql = format!(
        "{sql} WHERE r.is_favorite=0 AND r.is_pinned=0 ORDER BY r.created_at ASC, r.sequence ASC"
    );
    let mut stmt = connection
        .prepare_cached(&candidates_sql)
        .map_err(storage_error)?;
    let mut rows = stmt.query([]).map_err(storage_error)?;
    let mut evicted = Vec::new();
    while let Some(row) = rows.next().map_err(storage_error)? {
        let sequence = row.get(0).map_err(storage_error)?;
        if already_removed.contains(&sequence) {
            continue;
        }
        evicted.push(sequence);
        total_bytes = total_bytes.saturating_sub(db_bytes(row)?);
        if image_root.is_some() {
            for path in image_paths(row).map_err(storage_error)? {
                let (refs, size) = images.get_mut(&path).ok_or("storage_corrupt")?;
                *refs -= 1;
                if *refs == 0 {
                    total_bytes = total_bytes.saturating_sub(*size);
                }
            }
        }
        if total_bytes <= max_bytes {
            break;
        }
    }
    Ok(evicted)
}

pub(super) fn clipboard_cleanup_sequences(
    connection: &Connection,
    ctx: CleanupContext<'_>,
) -> Result<Vec<i64>, String> {
    let mut query = connection
        .prepare_cached(&format!(
            "{} SELECT sequence FROM cleanup ORDER BY sequence",
            candidates()
        ))
        .map_err(storage_error)?;
    let mut rows = query
        .query(cleanup_parameters(ctx.policy, ctx.categories, ctx.now))
        .map_err(storage_error)?;
    let mut sequences = Vec::new();
    let mut seen = HashSet::new();
    while let Some(row) = rows.next().map_err(storage_error)? {
        let sequence: i64 = row.get(0).map_err(storage_error)?;
        if seen.insert(sequence) {
            sequences.push(sequence);
        }
    }
    let storage_budget = ctx
        .storage_budget_override
        .or_else(|| ctx.policy.and_then(|p| p.max_storage_bytes()));
    if let Some(max_bytes) = storage_budget {
        for sequence in
            clipboard_storage_overflow_sequences(connection, &seen, max_bytes, ctx.image_root)?
        {
            if seen.insert(sequence) {
                sequences.push(sequence);
            }
        }
    }
    sequences.sort_unstable();
    Ok(sequences)
}

fn cleanup_preview(
    connection: &Connection,
    ctx: CleanupContext<'_>,
) -> Result<CleanupPreview, String> {
    cleanup_preview_with_sequences(connection, ctx).map(|(preview, _)| preview)
}

fn cleanup_preview_with_sequences(
    connection: &Connection,
    ctx: CleanupContext<'_>,
) -> Result<(CleanupPreview, Option<Vec<i64>>), String> {
    let scoped = ctx.policy.is_some();
    let mut hash = Sha256::new();
    hash.update([u8::from(ctx.policy.is_none())]);
    hash.update(CLIPBOARD_TABLE);
    hash.update(ctx.policy.map_or(0, |value| value.limit).to_le_bytes());
    hash.update(
        ctx.policy
            .and_then(|value| value.max_age_days)
            .unwrap_or(0)
            .to_le_bytes(),
    );
    hash.update(
        ctx.policy
            .and_then(|value| value.max_storage_mb)
            .unwrap_or(0)
            .to_le_bytes(),
    );
    let mut counts = [0; 3];
    let mut count = 0;
    let mut scoped_sequences = None;

    if scoped {
        let sequences = clipboard_cleanup_sequences(
            connection,
            CleanupContext {
                categories: 0,
                ..ctx
            },
        )?;
        for &sequence in &sequences {
            hash.update(sequence.to_le_bytes());
            hash.update([0u8]);
            counts[0] += 1;
            count += 1;
        }
        scoped_sequences = Some(sequences);
    } else {
        let mut query = connection
            .prepare_cached("SELECT sequence, is_favorite + 2 * is_pinned FROM clipboard_records ORDER BY sequence")
            .map_err(storage_error)?;
        let mut rows = query.query([]).map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            let category = row.get::<_, u8>(1).map_err(storage_error)?;
            hash.update(row.get::<_, i64>(0).map_err(storage_error)?.to_le_bytes());
            hash.update([category]);
            match category {
                0 => counts[0] += 1,
                1 => counts[1] += 1,
                2 => counts[2] += 1,
                3 => {
                    counts[1] += 1;
                    counts[2] += 1;
                }
                _ => return Err("storage_corrupt".into()),
            }
            count += 1;
        }
    }
    Ok((
        CleanupPreview {
            count,
            token: format!("{:x}", hash.finalize()),
            categories: (!scoped).then_some(counts),
            cache_bytes: None,
        },
        scoped_sequences,
    ))
}

impl HistoryDatabase {
    pub fn clipboard_history_policy(&self) -> Result<HistoryPolicy, String> {
        Ok(HistoryPolicy::from_store(
            self.preference(CLIPBOARD_POLICY_KEY)?,
        ))
    }

    pub fn records_cleanup_preview(
        &self,
        policy: Option<HistoryPolicy>,
    ) -> Result<CleanupPreview, String> {
        self.records_cleanup_preview_with_media(policy, None)
    }

    pub fn records_cleanup_preview_with_media(
        &self,
        policy: Option<HistoryPolicy>,
        image_root: Option<&Path>,
    ) -> Result<CleanupPreview, String> {
        validate_scope(policy)?;
        cleanup_preview(
            &self.connection,
            CleanupContext {
                policy,
                categories: 0,
                now: chrono::Utc::now().timestamp_millis(),
                image_root,
                storage_budget_override: None,
            },
        )
    }

    #[cfg(test)]
    pub(crate) fn records_cleanup_preview_with_budget(
        &self,
        policy: HistoryPolicy,
        image_root: Option<&Path>,
        budget_bytes: u64,
    ) -> Result<CleanupPreview, String> {
        validate_scope(Some(policy))?;
        cleanup_preview(
            &self.connection,
            CleanupContext {
                policy: Some(policy),
                categories: 0,
                now: chrono::Utc::now().timestamp_millis(),
                image_root,
                storage_budget_override: Some(budget_bytes),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_budget_matches_remaining_bytes_at_each_eviction_boundary() {
        let db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let root = std::env::temp_dir().join(format!("nami-retention-{}", uuid::Uuid::new_v4()));
        let image = |byte: u8, size| {
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            png.resize(size, byte);
            crate::clipboard::store_image(&root, &png, "png").unwrap()
        };
        let a = image(1, 128);
        let b = image(2, 256);
        for (seq, time, favorite, pinned, path) in [
            (1, 0, 0, 1, Some(&b)),
            (2, 20, 0, 0, Some(&a)),
            (3, 0, 1, 0, Some(&b)),
            (4, 0, 0, 0, Some(&a)), // already removed by another policy
            (5, 10, 0, 0, Some(&b)),
            (6, 20, 0, 0, None),
        ] {
            db.connection
                .execute(
                    "INSERT INTO clipboard_records(sequence,id,kind,summary,date,title,fingerprint,
                    created_at,is_favorite,is_pinned,image_path)
                 VALUES(?1,?1,'image','界','d','t','f',?2,?3,?4,?5)",
                    (seq, time, favorite, pinned, path),
                )
                .unwrap();
        }
        db.connection
            .execute(
                "INSERT INTO clipboard_file_representations(sequence,paths,image_path)
             VALUES(2,'[]',?1),(5,'[]',?1)",
                [&a],
            )
            .unwrap();

        // Each row has 12 fixed UTF-8 bytes, plus its path strings (even duplicates).
        let path = a.len() as u64;
        assert_eq!(a.len(), b.len());
        for (image_root, a_size, b_size) in [(Some(root.as_path()), 128, 256), (None, 0, 0)] {
            let protected = 2 * (12 + path) + b_size;
            let after_two = protected + 12; // row 6 remains, last live A reference gone
            let after_one = after_two + 12 + 2 * path + 2 + a_size; // row 2 holds A twice
            let total = after_one + 12 + 2 * path + 2; // row 5 shares A and B
            for (budget, expected) in [
                (total + 1, &[][..]),
                (total, &[]),
                (total - 1, &[5]),
                (after_one, &[5]),
                (after_one - 1, &[5, 2]),
                (after_two, &[5, 2]),
                (after_two - 1, &[5, 2, 6]),
                (0, &[5, 2, 6]),
            ] {
                assert_eq!(
                    clipboard_storage_overflow_sequences(
                        &db.connection,
                        &HashSet::from([4]),
                        budget,
                        image_root
                    )
                    .unwrap(),
                    expected,
                    "budget={budget}, image_root={image_root:?}"
                );
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn age_retention_query_uses_covering_date_index_and_decimal_storage_budget() {
        let db = HistoryDatabase::open(Path::new(":memory:")).unwrap();
        let policy = HistoryPolicy {
            limit: 500,
            max_age_days: Some(7),
            max_storage_mb: Some(100),
        };
        assert_eq!(policy.max_storage_bytes(), Some(100_000_000));

        let sql = format!(
            "EXPLAIN QUERY PLAN {} SELECT sequence FROM cleanup ORDER BY sequence",
            candidates()
        );
        let mut stmt = db.connection.prepare(&sql).unwrap();
        let params = cleanup_parameters(Some(policy), 0, 1_767_225_600_000);
        let plan: Vec<String> = stmt
            .query_map(params, |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter()
                .any(|line| line.contains("COVERING INDEX clipboard_retention_date")),
            "expected retention age query to seek covering index clipboard_retention_date, got: {plan:?}"
        );
    }
}
