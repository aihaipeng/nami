#[allow(unused_imports)]
use super::*;

impl HistoryDatabase {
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
}
