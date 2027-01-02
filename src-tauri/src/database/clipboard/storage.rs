#[allow(unused_imports)]
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCategoryUsage {
    pub bytes: u64,
    pub count: u64,
}

pub fn validate_clipboard_clear_group(
    kind: Option<&str>,
    bookmark_id: Option<&str>,
) -> Result<(), String> {
    if kind.is_some() && bookmark_id.is_some() {
        return Err("invalid_argument".into());
    }
    if let Some(value) = kind {
        if !matches!(
            value,
            "text" | "image" | "files" | "link" | "email" | "color"
        ) {
            return Err("invalid_argument".into());
        }
    }
    if let Some(id) = bookmark_id {
        if id.is_empty() || id.len() > 160 || id.contains('\0') {
            return Err("invalid_argument".into());
        }
    }
    Ok(())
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

    pub fn clipboard_clear_group(
        &mut self,
        kind: Option<&str>,
        bookmark_id: Option<&str>,
    ) -> Result<ClipboardCleanupOutcome, String> {
        validate_clipboard_clear_group(kind, bookmark_id)?;
        let schema = self.schema_flags()?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let collect = |sql: &str, param: Option<&str>| -> Result<Vec<i64>, String> {
            let mut stmt = transaction.prepare_cached(sql).map_err(storage_error)?;
            match param {
                Some(p) => stmt
                    .query_map([p], |row| row.get::<_, i64>(0))
                    .map_err(storage_error)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(storage_error),
                None => stmt
                    .query_map([], |row| row.get::<_, i64>(0))
                    .map_err(storage_error)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(storage_error),
            }
        };
        let sequences: Vec<i64> = if let Some(bid) = bookmark_id {
            if schema.has_bookmark_groups && schema.has_record_bookmarks {
                // Drive from `clipboard_record_bookmarks` so SQLite deterministically uses
                // `clipboard_record_bookmarks_by_group_order` (`O(K_group)`) instead of scanning
                // all unpinned rows in `clipboard_records` (`O(N_unpinned)`).
                collect(
                    "SELECT r.sequence
                     FROM clipboard_record_bookmarks bm
                     CROSS JOIN clipboard_records r ON r.sequence = bm.record_sequence
                     WHERE bm.bookmark_id = ?1 AND r.is_pinned = 0",
                    Some(bid),
                )?
            } else if schema.has_bookmark_groups {
                collect(
                    "SELECT sequence FROM clipboard_records WHERE is_pinned = 0 AND bookmark_id = ?1",
                    Some(bid),
                )?
            } else {
                Vec::new()
            }
        } else {
            match kind {
                None => collect(
                    "SELECT sequence FROM clipboard_records WHERE is_pinned = 0",
                    None,
                )?,
                Some("image") => collect(
                    if schema.has_is_image_file {
                        "SELECT sequence FROM clipboard_records WHERE is_pinned = 0 AND (kind = 'image' OR (kind = 'files' AND is_image_file = 1))"
                    } else {
                        "SELECT sequence FROM clipboard_records WHERE is_pinned = 0 AND kind = 'image'"
                    },
                    None,
                )?,
                Some(subtype @ ("link" | "email" | "color")) => {
                    if schema.has_text_subtype {
                        collect(
                            "SELECT sequence FROM clipboard_records WHERE is_pinned = 0 AND kind = 'text' AND text_subtype = ?1",
                            Some(subtype),
                        )?
                    } else {
                        Vec::new()
                    }
                }
                Some(exact_kind) => collect(
                    "SELECT sequence FROM clipboard_records WHERE is_pinned = 0 AND kind = ?1",
                    Some(exact_kind),
                )?,
            }
        };
        if sequences.is_empty() {
            return Ok(ClipboardCleanupOutcome {
                removed: 0,
                unreferenced_images: Vec::new(),
                removed_files: false,
                unreferenced_blobs: Vec::new(),
                removed_links: Vec::new(),
                removed_links_overflowed: false,
            });
        }
        let outcome = delete_sequences_in_tx(
            &transaction,
            &sequences,
            schema.has_external_blobs,
            schema.has_text_subtype,
        )?;
        transaction.commit().map_err(storage_error)?;
        self.clipboard_total_records = self.clipboard_total_records.saturating_sub(outcome.removed);
        self.invalidate_count_cache();
        Ok(outcome)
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

pub(super) fn load_record_bookmark_ids(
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

fn storage_row_bytes_expr(schema: crate::database::SchemaFlags) -> String {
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
    schema: crate::database::SchemaFlags,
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

pub(crate) fn ensure_translation_preferences(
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
