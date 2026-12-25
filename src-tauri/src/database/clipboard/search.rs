#[allow(unused_imports)]
use super::*;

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
pub(super) struct ClipboardPageScope<'a> {
    pub(super) favorites_only: bool,
    pub(super) bookmark_id: Option<&'a str>,
    pub(super) kind: Option<&'a str>,
    pub(super) direction: ClipboardPageDirection,
    pub(super) cursor: Option<&'a ClipboardCursor>,
    pub(super) limit: usize,
    pub(super) pinned: Option<bool>,
    pub(super) ordinary_offset: Option<usize>,
}

pub(super) struct AdvancedSearchBudget {
    pub(super) remaining: AtomicUsize,
    pub(super) deadline: Instant,
    pub(super) exhausted: AtomicBool,
    pub(super) timed_out: AtomicBool,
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

    pub(super) fn clipboard_page_for_mode(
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
                if schema.has_image_filter_favorites_index {
                    " INDEXED BY clipboard_image_filter_favorites"
                } else {
                    ""
                }
            } else if schema.has_image_filter_order_index {
                " INDEXED BY clipboard_image_filter_order"
            } else {
                ""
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
                    if schema.has_image_filter_favorites_order_index {
                        " INDEXED BY clipboard_image_filter_favorites_order"
                    } else {
                        ""
                    }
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
}
