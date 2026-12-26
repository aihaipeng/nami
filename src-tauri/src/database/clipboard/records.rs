#[allow(unused_imports)]
use super::*;

impl HistoryDatabase {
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
    pub(super) fn insert_clipboard_record_meta(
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
                .map_or(Cow::Borrowed(record.text.as_str()), |file| {
                    Cow::Owned(file_search_name(&file.paths[0]).to_owned())
                });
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
        let (width, height, size, image_palette) = if record.kind == "image"
            && schema.has_image_meta
        {
            struct ImageMetaRow {
                width: Option<i64>,
                height: Option<i64>,
                bytes: Option<i64>,
                palette: Option<String>,
            }
            let row = self
                .connection
                .prepare_cached(
                    "SELECT width, height, bytes, palette FROM clipboard_image_meta WHERE sequence=?1",
                )
                .map_err(storage_error)?
                .query_row([sequence], |row| {
                    Ok(ImageMetaRow {
                        width: row.get(0)?,
                        height: row.get(1)?,
                        bytes: row.get(2)?,
                        palette: row.get(3)?,
                    })
                })
                .optional()
                .map_err(storage_error)?;
            match row {
                Some(row) => {
                    let width = row
                        .width
                        .and_then(|v| u32::try_from(v).ok())
                        .filter(|&v| v > 0);
                    let height = row
                        .height
                        .and_then(|v| u32::try_from(v).ok())
                        .filter(|&v| v > 0);
                    let size = row
                        .bytes
                        .and_then(|v| u64::try_from(v).ok())
                        .filter(|&v| v > 0 && v <= crate::clipboard::MAX_IMAGE_BYTES as u64);
                    let palette = row
                        .palette
                        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
                        .and_then(|colors| crate::clipboard::validate_image_palette(&colors).ok());
                    (width, height, size, palette)
                }
                None => (None, None, None, None),
            }
        } else {
            (None, None, None, None)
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
                width,
                height,
                size,
                image_palette,
                files: Vec::new(),
                files_total_count: None,
                has_existing_file: None,
                is_image_file,
            },
            source_app_id,
        ))
    }

    pub fn clipboard_set_image_dimensions(
        &mut self,
        id: &str,
        width: Option<u32>,
        height: Option<u32>,
        bytes: Option<u64>,
    ) -> Result<bool, String> {
        if !self.schema_flags()?.has_image_meta {
            return Ok(false);
        }
        let width = width.filter(|&v| v > 0).map(i64::from);
        let height = height.filter(|&v| v > 0).map(i64::from);
        let bytes = bytes
            .filter(|&v| v > 0 && v <= crate::clipboard::MAX_IMAGE_BYTES as u64)
            .and_then(|v| i64::try_from(v).ok());
        if width.is_none() && height.is_none() && bytes.is_none() {
            return Ok(false);
        }
        let updated = self
            .connection
            .prepare_cached(
                "INSERT INTO clipboard_image_meta(sequence, width, height, bytes)
                 SELECT sequence, ?2, ?3, ?4 FROM clipboard_records WHERE id=?1 AND kind='image'
                 ON CONFLICT(sequence) DO UPDATE SET
                     width = CASE
                         WHEN clipboard_image_meta.bytes IS NULL
                             OR excluded.bytes IS NULL
                             OR clipboard_image_meta.bytes = excluded.bytes
                         THEN COALESCE(excluded.width, clipboard_image_meta.width)
                         ELSE excluded.width
                     END,
                     height = CASE
                         WHEN clipboard_image_meta.bytes IS NULL
                             OR excluded.bytes IS NULL
                             OR clipboard_image_meta.bytes = excluded.bytes
                         THEN COALESCE(excluded.height, clipboard_image_meta.height)
                         ELSE excluded.height
                     END,
                     bytes = COALESCE(excluded.bytes, clipboard_image_meta.bytes)",
            )
            .map_err(storage_error)?
            .execute(params![id, width, height, bytes])
            .map_err(storage_error)?;
        Ok(updated > 0)
    }

    pub fn clipboard_set_image_palette(
        &mut self,
        id: &str,
        palette: &[String],
    ) -> Result<bool, String> {
        let normalized = crate::clipboard::validate_image_palette(palette)?;
        if !self.schema_flags()?.has_image_meta {
            return Ok(false);
        }
        let serialized = serde_json::to_string(&normalized).map_err(|_| "invalid_argument")?;
        let updated = self
            .connection
            .prepare_cached(
                "INSERT INTO clipboard_image_meta(sequence, palette)
                 SELECT sequence, ?2 FROM clipboard_records WHERE id=?1 AND kind='image'
                 ON CONFLICT(sequence) DO UPDATE SET palette = excluded.palette",
            )
            .map_err(storage_error)?
            .execute(params![id, serialized])
            .map_err(storage_error)?;
        Ok(updated > 0)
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
                let pending_sql = if schema.has_file_representations {
                    "INSERT OR IGNORE INTO clipboard_pending_image_deletions(image_path)
                     SELECT image_path FROM clipboard_records WHERE id=?1 AND image_path IS NOT NULL
                     UNION
                     SELECT f.image_path FROM clipboard_file_representations f JOIN clipboard_records r USING(sequence) WHERE r.id=?1"
                } else {
                    "INSERT OR IGNORE INTO clipboard_pending_image_deletions(image_path)
                     SELECT image_path FROM clipboard_records WHERE id=?1 AND image_path IS NOT NULL"
                };
                transaction
                    .execute(pending_sql, [id])
                    .map_err(storage_error)?;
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

    /// Deletes up to many records in a single `BEGIN IMMEDIATE` SQLite transaction.
    /// Missing IDs are ignored idempotently; returns only IDs that existed and were deleted,
    /// along with bounded, deduplicated unreferenced image/blob/file/link metadata for post-commit cleanup.
    /// Never performs external blob disk I/O while holding the SQLite write transaction.
    pub fn clipboard_delete_batch(
        &mut self,
        ids: &[String],
    ) -> Result<ClipboardBatchDeleteOutcome, String> {
        const SQL_CHUNK_SIZE: usize = 256;

        let mut unique_ids = Vec::with_capacity(ids.len());
        let mut seen_ids = std::collections::HashSet::with_capacity(ids.len());
        for id in ids {
            if !id.is_empty() && seen_ids.insert(id.as_str()) {
                unique_ids.push(id.as_str());
            }
        }
        if unique_ids.is_empty() {
            return Ok(ClipboardBatchDeleteOutcome::default());
        }

        let schema = self.schema_flags()?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;

        let mut outcome = ClipboardBatchDeleteOutcome::default();
        let mut candidate_images = Vec::new();
        let mut seen_candidate_images = std::collections::HashSet::new();
        let mut candidate_blobs = Vec::new();
        let mut seen_candidate_blobs = std::collections::HashSet::new();
        let mut seen_file_paths = std::collections::HashSet::new();
        let mut collected_link_bytes = 0usize;

        for chunk in unique_ids.chunks(SQL_CHUNK_SIZE) {
            let chunk_meta = select_batch_delete_chunk(
                &transaction,
                chunk,
                schema.has_text_subtype,
                &mut outcome.deleted_ids,
                &mut candidate_images,
                &mut seen_candidate_images,
            )?;
            if chunk_meta.sequences.is_empty() {
                continue;
            }

            let mut chunk_has_image_refs = chunk_meta.has_image_refs;
            if !chunk_meta.file_sequences.is_empty() {
                let rep_had_images = collect_batch_file_metadata(
                    &transaction,
                    &chunk_meta.file_sequences,
                    schema,
                    &mut outcome,
                    &mut seen_file_paths,
                    &mut candidate_images,
                    &mut seen_candidate_images,
                )?;
                chunk_has_image_refs |= rep_had_images;
            }

            if !chunk_meta.link_sequences.is_empty() && !outcome.removed_links_overflowed {
                collect_batch_link_texts(
                    &transaction,
                    &chunk_meta.link_sequences,
                    schema.has_text_subtype,
                    &mut outcome,
                    &mut collected_link_bytes,
                )?;
            }

            let seq_placeholders = make_sql_placeholders(chunk_meta.sequences.len());
            if schema.has_external_blobs {
                collect_batch_external_blobs(
                    &transaction,
                    &chunk_meta.sequences,
                    &seq_placeholders,
                    &mut candidate_blobs,
                    &mut seen_candidate_blobs,
                )?;
            }

            if chunk_has_image_refs || !chunk_meta.file_sequences.is_empty() {
                let inserted = record_batch_pending_image_deletions(
                    &transaction,
                    &chunk_meta.sequences,
                    &seq_placeholders,
                    schema.has_file_representations,
                )?;
                if inserted > 0 || chunk_has_image_refs {
                    outcome.has_pending_image_deletions = true;
                }
            }

            let delete_sql =
                format!("DELETE FROM clipboard_records WHERE sequence IN ({seq_placeholders})");
            transaction
                .execute(
                    &delete_sql,
                    rusqlite::params_from_iter(chunk_meta.sequences.iter()),
                )
                .map_err(storage_error)?;
        }

        for rel in candidate_images {
            if !image_referenced(&transaction, &rel)? {
                outcome.unreferenced_image_paths.push(rel);
            }
        }
        if schema.has_external_blobs {
            for blob in candidate_blobs {
                if !blob_referenced(&transaction, &blob)? {
                    outcome.unreferenced_blobs.push(blob);
                }
            }
        }

        transaction.commit().map_err(storage_error)?;
        if !outcome.deleted_ids.is_empty() {
            self.clipboard_total_records = self
                .clipboard_total_records
                .saturating_sub(outcome.deleted_ids.len());
            self.invalidate_count_cache();
        }
        Ok(outcome)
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
}

struct BatchDeleteChunkMeta {
    sequences: Vec<i64>,
    file_sequences: Vec<i64>,
    link_sequences: Vec<i64>,
    has_image_refs: bool,
}

fn make_sql_placeholders(count: usize) -> String {
    let mut out = String::with_capacity(count.saturating_mul(2));
    for idx in 0..count {
        if idx > 0 {
            out.push(',');
        }
        out.push('?');
    }
    out
}

fn select_batch_delete_chunk(
    transaction: &rusqlite::Transaction<'_>,
    chunk: &[&str],
    has_text_subtype: bool,
    deleted_ids: &mut Vec<String>,
    candidate_images: &mut Vec<String>,
    seen_candidate_images: &mut std::collections::HashSet<String>,
) -> Result<BatchDeleteChunkMeta, String> {
    let id_placeholders = make_sql_placeholders(chunk.len());
    let subtype_col = if has_text_subtype {
        "text_subtype"
    } else {
        "''"
    };
    let select_sql = format!(
        "SELECT id, sequence, kind, {subtype_col}, image_path \
         FROM clipboard_records WHERE id IN ({id_placeholders})"
    );
    let mut meta = BatchDeleteChunkMeta {
        sequences: Vec::with_capacity(chunk.len()),
        file_sequences: Vec::new(),
        link_sequences: Vec::new(),
        has_image_refs: false,
    };
    let mut stmt = transaction.prepare(&select_sql).map_err(storage_error)?;
    let mut rows = stmt
        .query(rusqlite::params_from_iter(chunk.iter().copied()))
        .map_err(storage_error)?;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let id: String = row.get(0).map_err(storage_error)?;
        let sequence: i64 = row.get(1).map_err(storage_error)?;
        let kind: String = row.get(2).map_err(storage_error)?;
        let raw_subtype: String = row
            .get::<_, Option<String>>(3)
            .map_err(storage_error)?
            .unwrap_or_default();
        let image_path: Option<String> = row.get(4).map_err(storage_error)?;

        deleted_ids.push(id);
        meta.sequences.push(sequence);
        if let Some(rel) = image_path {
            meta.has_image_refs = true;
            if seen_candidate_images.insert(rel.clone()) {
                candidate_images.push(rel);
            }
        }
        match kind.as_str() {
            "image" => meta.has_image_refs = true,
            "files" => meta.file_sequences.push(sequence),
            "text" if !has_text_subtype || raw_subtype == "link" => {
                meta.link_sequences.push(sequence);
            }
            _ => {}
        }
    }
    Ok(meta)
}

fn push_bounded_deleted_file_paths(
    paths: impl IntoIterator<Item = String>,
    outcome: &mut ClipboardBatchDeleteOutcome,
    seen_file_paths: &mut std::collections::HashSet<std::path::PathBuf>,
) {
    if outcome.deleted_file_paths_overflowed {
        return;
    }
    for path in paths {
        let pb = std::path::PathBuf::from(path);
        if seen_file_paths.insert(pb.clone()) {
            if seen_file_paths.len() > MAX_DELETED_FILE_PATHS {
                seen_file_paths.clear();
                outcome.deleted_file_paths.clear();
                outcome.deleted_file_paths_overflowed = true;
                return;
            }
            outcome.deleted_file_paths.push(pb);
        }
    }
}

fn collect_batch_file_metadata(
    transaction: &rusqlite::Transaction<'_>,
    file_sequences: &[i64],
    schema: super::super::SchemaFlags,
    outcome: &mut ClipboardBatchDeleteOutcome,
    seen_file_paths: &mut std::collections::HashSet<std::path::PathBuf>,
    candidate_images: &mut Vec<String>,
    seen_candidate_images: &mut std::collections::HashSet<String>,
) -> Result<bool, String> {
    let mut rep_had_images = false;
    let mut covered_file_seqs = std::collections::HashSet::with_capacity(file_sequences.len());
    if schema.has_file_representations {
        let file_placeholders = make_sql_placeholders(file_sequences.len());
        let rep_sql = format!(
            "SELECT sequence, paths, image_path FROM clipboard_file_representations \
             WHERE sequence IN ({file_placeholders})"
        );
        let mut stmt = transaction.prepare(&rep_sql).map_err(storage_error)?;
        let mut rows = stmt
            .query(rusqlite::params_from_iter(file_sequences.iter()))
            .map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            let seq: i64 = row.get(0).map_err(storage_error)?;
            let paths_json: String = row.get(1).map_err(storage_error)?;
            let rep_image: Option<String> = row.get(2).map_err(storage_error)?;
            if let Some(rel) = rep_image.filter(|value| !value.is_empty()) {
                rep_had_images = true;
                if seen_candidate_images.insert(rel.clone()) {
                    candidate_images.push(rel);
                }
            }
            if let Ok(paths) = serde_json::from_str::<Vec<String>>(&paths_json) {
                covered_file_seqs.insert(seq);
                push_bounded_deleted_file_paths(paths, outcome, seen_file_paths);
            }
        }
    }
    if outcome.deleted_file_paths_overflowed {
        return Ok(rep_had_images);
    }
    let fallback_file_seqs: Vec<i64> = file_sequences
        .iter()
        .copied()
        .filter(|seq| !covered_file_seqs.contains(seq))
        .collect();
    if fallback_file_seqs.is_empty() {
        return Ok(rep_had_images);
    }
    let fb_placeholders = make_sql_placeholders(fallback_file_seqs.len());
    let blob_col = if schema.has_external_blobs {
        "text_blob_path"
    } else {
        "NULL"
    };
    let fb_sql = format!(
        "SELECT text, {blob_col} FROM clipboard_contents \
         WHERE sequence IN ({fb_placeholders})"
    );
    let mut stmt = transaction.prepare(&fb_sql).map_err(storage_error)?;
    let mut rows = stmt
        .query(rusqlite::params_from_iter(fallback_file_seqs.iter()))
        .map_err(storage_error)?;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let inline_text: String = row.get(0).map_err(storage_error)?;
        let blob_path: Option<String> = row.get(1).map_err(storage_error)?;
        if blob_path.is_some() {
            // Avoid reading external blobs from disk while holding the SQLite write transaction;
            // signal overflow so post-commit cleanup clears file probes and thumbnails cleanly.
            seen_file_paths.clear();
            outcome.deleted_file_paths.clear();
            outcome.deleted_file_paths_overflowed = true;
            break;
        }
        if let Ok(paths) = crate::clipboard::parse_file_paths(&inline_text) {
            push_bounded_deleted_file_paths(paths, outcome, seen_file_paths);
            if outcome.deleted_file_paths_overflowed {
                break;
            }
        }
    }
    Ok(rep_had_images)
}

fn collect_batch_link_texts(
    transaction: &rusqlite::Transaction<'_>,
    link_sequences: &[i64],
    has_text_subtype: bool,
    outcome: &mut ClipboardBatchDeleteOutcome,
    collected_link_bytes: &mut usize,
) -> Result<(), String> {
    let link_placeholders = make_sql_placeholders(link_sequences.len());
    let link_expr = if has_text_subtype {
        "CASE WHEN octet_length(text) <= ? THEN text ELSE '' END"
    } else {
        "CASE WHEN octet_length(text) <= ? THEN text END"
    };
    let link_sql = format!(
        "SELECT {link_expr} FROM clipboard_contents WHERE sequence IN ({link_placeholders})"
    );
    let mut stmt = transaction.prepare(&link_sql).map_err(storage_error)?;
    let bind_values =
        std::iter::once(MAX_LINK_UTF8_BYTES as i64).chain(link_sequences.iter().copied());
    let mut rows = stmt
        .query(rusqlite::params_from_iter(bind_values))
        .map_err(storage_error)?;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let Some(text) = row.get::<_, Option<String>>(0).map_err(storage_error)? else {
            continue;
        };
        if has_text_subtype && text.is_empty() {
            outcome.removed_links_overflowed = true;
            outcome.removed_link_texts.clear();
            break;
        }
        if !is_deleted_link_candidate(&text, has_text_subtype) {
            continue;
        }
        let next_bytes = collected_link_bytes.saturating_add(text.len());
        if outcome.removed_link_texts.len() >= MAX_DELETED_LINKS
            || next_bytes > MAX_DELETED_LINK_BYTES
        {
            outcome.removed_links_overflowed = true;
            outcome.removed_link_texts.clear();
            break;
        }
        *collected_link_bytes = next_bytes;
        outcome.removed_link_texts.push(text);
    }
    Ok(())
}

fn collect_batch_external_blobs(
    transaction: &rusqlite::Transaction<'_>,
    sequences: &[i64],
    seq_placeholders: &str,
    candidate_blobs: &mut Vec<String>,
    seen_candidate_blobs: &mut std::collections::HashSet<String>,
) -> Result<(), String> {
    let blobs_sql = format!(
        "SELECT c.text_blob_path, fmt.html_blob_path, fmt.rtf_blob_path \
         FROM clipboard_contents c \
         LEFT JOIN clipboard_text_formatting fmt ON fmt.sequence = c.sequence \
         WHERE c.sequence IN ({seq_placeholders})"
    );
    let mut stmt = transaction.prepare(&blobs_sql).map_err(storage_error)?;
    let mut rows = stmt
        .query(rusqlite::params_from_iter(sequences.iter()))
        .map_err(storage_error)?;
    while let Some(row) = rows.next().map_err(storage_error)? {
        for col in 0..3 {
            if let Some(rel) = row.get::<_, Option<String>>(col).map_err(storage_error)? {
                if seen_candidate_blobs.insert(rel.clone()) {
                    candidate_blobs.push(rel);
                }
            }
        }
    }
    Ok(())
}

fn record_batch_pending_image_deletions(
    transaction: &rusqlite::Transaction<'_>,
    sequences: &[i64],
    seq_placeholders: &str,
    has_file_representations: bool,
) -> Result<usize, String> {
    if has_file_representations {
        let pending_sql = format!(
            "INSERT OR IGNORE INTO clipboard_pending_image_deletions(image_path) \
             SELECT image_path FROM clipboard_records \
             WHERE sequence IN ({seq_placeholders}) AND image_path IS NOT NULL \
             UNION \
             SELECT image_path FROM clipboard_file_representations \
             WHERE sequence IN ({seq_placeholders})"
        );
        let doubled = sequences.iter().chain(sequences.iter());
        transaction
            .execute(&pending_sql, rusqlite::params_from_iter(doubled))
            .map_err(storage_error)
    } else {
        let pending_sql = format!(
            "INSERT OR IGNORE INTO clipboard_pending_image_deletions(image_path) \
             SELECT image_path FROM clipboard_records \
             WHERE sequence IN ({seq_placeholders}) AND image_path IS NOT NULL"
        );
        transaction
            .execute(&pending_sql, rusqlite::params_from_iter(sequences.iter()))
            .map_err(storage_error)
    }
}
