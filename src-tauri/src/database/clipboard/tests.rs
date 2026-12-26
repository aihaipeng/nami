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
        let mut fetch = |anchor: Option<&ClipboardCursor>, direction, expected: &[usize], more| {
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
        let root = std::env::temp_dir().join(format!("nami-image-retry-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let database = root.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&database).unwrap();
        db.connection
            .execute_batch("DROP TABLE clipboard_pending_image_deletions; PRAGMA user_version=9;")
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
        let (complete, failed) =
            unlink_pending_clipboard_images(&root, db.pending_clipboard_image_deletions().unwrap());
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
            .clipboard_insert_capture_meta_prepared(&rec, None, kept.clone(), None, Some(&prepared))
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
    let root = std::env::temp_dir().join(format!("nami-ocr-correction-{}", uuid::Uuid::new_v4()));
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
        crate::database::VERSION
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
    assert!(plain_detail.title.is_empty() && !plain_detail.is_favorite && !plain_detail.is_pinned);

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
        db.connection.execute_batch("DROP TABLE IF EXISTS clipboard_image_meta; DROP TABLE IF EXISTS clipboard_record_bookmarks; DROP TABLE clipboard_text_formatting; DROP TABLE clipboard_ocr_search; DROP TABLE clipboard_ocr; DROP TABLE clipboard_title_search; DROP TABLE clipboard_titles; DROP TABLE clipboard_file_representations; DROP TRIGGER clipboard_insert; DROP TRIGGER clipboard_delete; DROP TABLE clipboard_search; DROP TABLE clipboard_contents; DROP TABLE clipboard_records; DROP TABLE preferences;").unwrap();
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
            assert!(matches!(HistoryDatabase::open(&path), Err(error) if error=="storage_corrupt"));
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
        let directory =
            std::env::temp_dir().join(format!("nami-clipboard-benchmark-{}", uuid::Uuid::new_v4()));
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
            let mut contents = tx
                .prepare(
                    "INSERT INTO clipboard_contents(sequence,text,search_folded) VALUES(?1,?2,?3)",
                )
                .unwrap();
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
    let directory = std::env::temp_dir().join(format!("nami-clipboard-{}", uuid::Uuid::new_v4()));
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
                item.text = serde_json::to_string(&[file_path(&format!("{text}.txt"))]).unwrap();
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
    let root = std::env::temp_dir().join(format!("nami-storage-limit-{}", uuid::Uuid::new_v4()));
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
    let restored_mb = HistoryPolicy::from_store(Some(r#"{"limit":500,"maxStorageMb":256}"#.into()));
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

    let (removed_sources, reclaimed_source_bytes) = db.reclaim_unreferenced_source_apps().unwrap();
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

    let multi_img_text = serde_json::to_string(&[file_path("a.png"), file_path("b.jpg")]).unwrap();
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

    let multi_img_text = serde_json::to_string(&[file_path("a.png"), file_path("b.png")]).unwrap();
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
        build_text_summary("fn main() {\r\n\t\tlet x = 1;  \r\n\r\n\t\tprintln!(\"{x}\");\r\n}"),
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
fn storage_cleanup_ordinary_and_content_targets_support_include_protected_while_preserving_groups()
{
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

#[test]
fn clipboard_delete_batch_handles_mixed_records_shared_refs_and_idempotency() {
    let root =
        std::env::temp_dir().join(format!("nami-batch-delete-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let db_path = root.join("history.sqlite3");
    let mut db = HistoryDatabase::open(&db_path).unwrap();

    // 1. Plain text & link records
    let t1 = record("batch-t1", "hello batch delete alpha");
    let link1 = record("batch-link1", "https://example.com/batch-delete-1");
    let keep_text = record("batch-keep", "surviving record beta");
    db.clipboard_insert(&t1).unwrap();
    db.clipboard_insert(&link1).unwrap();
    db.clipboard_insert(&keep_text).unwrap();

    // 2. Two image records: one unique image, one shared image referenced by a surviving record.
    let img_unique = ClipboardRecord {
        id: "batch-img-unique".into(),
        kind: "image".into(),
        text: String::new(),
        date: "2026-12-20T10:05:00.000Z".into(),
        is_favorite: false,
        is_pinned: false,
        source_app: None,
        image_path: Some("origin/aa/unique.png".into()),
        fingerprint: fingerprint("image", b"unique-img"),
    };
    let img_shared_del = ClipboardRecord {
        id: "batch-img-shared-del".into(),
        kind: "image".into(),
        text: String::new(),
        date: "2026-12-20T10:06:00.000Z".into(),
        is_favorite: false,
        is_pinned: false,
        source_app: None,
        image_path: Some("origin/bb/shared.png".into()),
        fingerprint: fingerprint("image", b"shared-img-1"),
    };
    let img_shared_keep = ClipboardRecord {
        id: "batch-img-shared-keep".into(),
        kind: "image".into(),
        text: String::new(),
        date: "2026-12-20T10:07:00.000Z".into(),
        is_favorite: false,
        is_pinned: false,
        source_app: None,
        image_path: Some("origin/bb/shared.png".into()),
        fingerprint: fingerprint("image", b"shared-img-2"),
    };
    db.clipboard_insert(&img_unique).unwrap();
    db.clipboard_insert(&img_shared_del).unwrap();
    db.clipboard_insert(&img_shared_keep).unwrap();

    // 3. Large text record using an external blob
    let big_body = "B".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 128);
    let big_rec = record("batch-big", &big_body);
    let prepared = prepare_external_blobs(db.blob_root(), &big_rec.text, None).unwrap();
    let expected_blob = prepared.text_blob_path.clone().unwrap();
    db.clipboard_insert_capture_meta_prepared(&big_rec, None, None, None, Some(&prepared))
        .unwrap();

    // 4. Files record
    let files_json = serde_json::to_string(&[file_path("batch-doc.pdf")]).unwrap();
    let files_rec = ClipboardRecord {
        id: "batch-files".into(),
        kind: "files".into(),
        text: files_json.clone(),
        date: "2026-12-20T10:08:00.000Z".into(),
        is_favorite: false,
        is_pinned: false,
        source_app: None,
        image_path: None,
        fingerprint: fingerprint("files", files_json.as_bytes()),
    };
    db.clipboard_insert(&files_rec).unwrap();

    // Batch delete with duplicates and a missing ID.
    let outcome = db
        .clipboard_delete_batch(&[
            "batch-t1".into(),
            "batch-t1".into(),
            "batch-link1".into(),
            "batch-img-unique".into(),
            "batch-img-shared-del".into(),
            "batch-big".into(),
            "batch-files".into(),
            "does-not-exist".into(),
            String::new(),
        ])
        .unwrap();

    assert_eq!(outcome.deleted_ids.len(), 6);
    assert!(outcome.deleted_ids.contains(&"batch-t1".to_owned()));
    assert!(outcome.deleted_ids.contains(&"batch-link1".to_owned()));
    assert!(outcome.deleted_ids.contains(&"batch-img-unique".to_owned()));
    assert!(outcome
        .deleted_ids
        .contains(&"batch-img-shared-del".to_owned()));
    assert!(outcome.deleted_ids.contains(&"batch-big".to_owned()));
    assert!(outcome.deleted_ids.contains(&"batch-files".to_owned()));
    assert_eq!(
        outcome.unreferenced_image_paths,
        vec!["origin/aa/unique.png".to_owned()]
    );
    assert!(outcome.has_pending_image_deletions);
    assert_eq!(outcome.unreferenced_blobs, vec![expected_blob]);
    assert_eq!(
        outcome.removed_link_texts,
        vec!["https://example.com/batch-delete-1".to_owned()]
    );
    assert!(!outcome.removed_links_overflowed);
    assert_eq!(
        outcome.deleted_file_paths,
        vec![std::path::PathBuf::from(file_path("batch-doc.pdf"))]
    );

    // Remaining count & FTS search reflect only surviving records.
    let page = db.clipboard_page("", false, None, 20).unwrap();
    assert_eq!(page.total_records, 2);
    assert_eq!(
        db.clipboard_page("hello batch delete", false, None, 10)
            .unwrap()
            .records
            .len(),
        0
    );
    assert_eq!(
        db.clipboard_page("surviving record", false, None, 10)
            .unwrap()
            .records
            .len(),
        1
    );

    // Re-running with already-deleted IDs is an idempotent no-op.
    let repeat = db
        .clipboard_delete_batch(&["batch-t1".into(), "batch-big".into()])
        .unwrap();
    assert!(repeat.deleted_ids.is_empty());
    assert!(!repeat.has_pending_image_deletions);

    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn clipboard_delete_batch_covers_file_representations_shared_blobs_chunks_and_overflows() {
    let root =
        std::env::temp_dir().join(format!("nami-batch-delete-edges-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let db_path = root.join("history.sqlite3");
    let mut db = HistoryDatabase::open(&db_path).unwrap();

    // 1. Files records with clipboard_file_representations (both unique and shared rep image_path).
    let unique_rep = ClipboardFileRepresentation {
        paths: vec![file_path("rep-unique.png")],
        image_path:
            "origin/aa/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png".into(),
    };
    let shared_rep = ClipboardFileRepresentation {
        paths: vec![file_path("rep-shared.png")],
        image_path:
            "origin/bb/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.png".into(),
    };
    let mut files_rep_del = record(
        "files-rep-del",
        &serde_json::to_string(&unique_rep.paths).unwrap(),
    );
    files_rep_del.kind = "files".into();
    let mut files_rep_shared_del = record(
        "files-rep-shared-del",
        &serde_json::to_string(&shared_rep.paths).unwrap(),
    );
    files_rep_shared_del.kind = "files".into();
    let mut files_rep_shared_keep = record(
        "files-rep-shared-keep",
        &serde_json::to_string(&shared_rep.paths).unwrap(),
    );
    files_rep_shared_keep.kind = "files".into();
    files_rep_shared_keep.fingerprint = fingerprint("files", b"shared-rep-distinct-holder");
    db.clipboard_insert_capture(&files_rep_del, Some(&unique_rep), None)
        .unwrap();
    db.clipboard_insert_capture(&files_rep_shared_del, Some(&shared_rep), None)
        .unwrap();
    db.clipboard_insert_capture(&files_rep_shared_keep, Some(&shared_rep), None)
        .unwrap();

    // 2. Shared external blob across two records: deleting only one must NOT report it unreferenced.
    let shared_body = "S".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 256);
    let blob_a = record("shared-blob-a", &shared_body);
    let mut blob_b = record("shared-blob-b", &shared_body);
    blob_b.fingerprint = fingerprint("text", b"shared-blob-distinct-holder");
    let prepared = prepare_external_blobs(db.blob_root(), &shared_body, None).unwrap();
    let expected_shared_blob = prepared.text_blob_path.clone().unwrap();
    db.clipboard_insert_capture_meta_prepared(&blob_a, None, None, None, Some(&prepared))
        .unwrap();
    db.clipboard_insert_capture_meta_prepared(&blob_b, None, None, None, Some(&prepared))
        .unwrap();

    let first_outcome = db
        .clipboard_delete_batch(&[
            "files-rep-del".into(),
            "files-rep-shared-del".into(),
            "shared-blob-a".into(),
        ])
        .unwrap();
    assert_eq!(first_outcome.deleted_ids.len(), 3);
    assert_eq!(
        first_outcome.unreferenced_image_paths,
        vec![unique_rep.image_path.clone()]
    );
    assert!(first_outcome.has_pending_image_deletions);
    assert!(
        db.pending_clipboard_image_deletions()
            .unwrap()
            .iter()
            .any(|(path, _)| path == &unique_rep.image_path),
        "file_representations image_path must be persisted to pending deletions"
    );
    assert_eq!(first_outcome.deleted_file_paths.len(), 2);
    assert!(!first_outcome.deleted_file_paths_overflowed);
    assert!(
        first_outcome.unreferenced_blobs.is_empty(),
        "blob still referenced by surviving record must not be returned for unlink"
    );

    // Deleting the second holder now surfaces the shared blob as unreferenced.
    let second_outcome = db
        .clipboard_delete_batch(&["shared-blob-b".into()])
        .unwrap();
    assert_eq!(
        second_outcome.unreferenced_blobs,
        vec![expected_shared_blob]
    );

    // 3. External-blob files record must signal overflow WITHOUT reading blob from disk inside tx.
    let big_paths: Vec<String> = (0..1800)
        .map(|i| file_path(&format!("long-folder-name-{i:04}/payload-file-{i:04}.txt")))
        .collect();
    let big_files_json = serde_json::to_string(&big_paths).unwrap();
    assert!(big_files_json.len() > crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES);
    let mut blob_files_rec = record("blob-files", &big_files_json);
    blob_files_rec.kind = "files".into();
    let prepared_files = prepare_external_blobs(db.blob_root(), &big_files_json, None).unwrap();
    let blob_files_rel = prepared_files.text_blob_path.clone().unwrap();
    db.clipboard_insert_capture_meta_prepared(
        &blob_files_rec,
        None,
        None,
        None,
        Some(&prepared_files),
    )
    .unwrap();
    // Remove the on-disk blob before batch delete to prove clipboard_delete_batch never reads it.
    let _ = std::fs::remove_file(db.blob_root().unwrap().join(&blob_files_rel));
    let blob_files_outcome = db.clipboard_delete_batch(&["blob-files".into()]).unwrap();
    assert!(blob_files_outcome.deleted_file_paths_overflowed);
    assert!(blob_files_outcome.deleted_file_paths.is_empty());

    // 4. Inline files records exceeding MAX_DELETED_FILE_PATHS overflow cleanly.
    let mut inline_file_ids = Vec::new();
    for batch_idx in 0..3 {
        let paths: Vec<String> = (0..800)
            .map(|i| file_path(&format!("b{batch_idx}-f{i}.txt")))
            .collect();
        let json = serde_json::to_string(&paths).unwrap();
        assert!(json.len() < crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES);
        let id = format!("inline-files-{batch_idx}");
        let mut rec = record(&id, &json);
        rec.kind = "files".into();
        db.clipboard_insert(&rec).unwrap();
        inline_file_ids.push(id);
    }
    let files_overflow = db.clipboard_delete_batch(&inline_file_ids).unwrap();
    assert_eq!(files_overflow.deleted_ids.len(), 3);
    assert!(files_overflow.deleted_file_paths_overflowed);
    assert!(files_overflow.deleted_file_paths.is_empty());

    // 5. External-blob link record (empty inline text, text_subtype='link') sets removed_links_overflowed.
    let padded_link = format!(
        "{}https://example.com/external-blob-link",
        " ".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 64)
    );
    let ext_link = record("ext-blob-link", &padded_link);
    let prepared_link = prepare_external_blobs(db.blob_root(), &padded_link, None).unwrap();
    db.clipboard_insert_capture_meta_prepared(&ext_link, None, None, None, Some(&prepared_link))
        .unwrap();
    let ext_link_outcome = db
        .clipboard_delete_batch(&["ext-blob-link".into()])
        .unwrap();
    assert!(ext_link_outcome.removed_links_overflowed);
    assert!(ext_link_outcome.removed_link_texts.is_empty());

    // 6. Multi-chunk (> 256) batch delete + link count overflow (> MAX_DELETED_LINKS).
    let link_count = MAX_DELETED_LINKS + 5;
    let mut link_ids = Vec::with_capacity(link_count);
    for i in 0..link_count {
        let id = format!("chunk-link-{i}");
        let rec = record(&id, &format!("https://chunk.example.com/item-{i}"));
        db.clipboard_insert(&rec).unwrap();
        link_ids.push(id);
    }
    let multi_chunk_outcome = db.clipboard_delete_batch(&link_ids).unwrap();
    assert_eq!(multi_chunk_outcome.deleted_ids.len(), link_count);
    assert!(multi_chunk_outcome.removed_links_overflowed);
    assert!(multi_chunk_outcome.removed_link_texts.is_empty());
    // Only `files-rep-shared-keep` survives.
    let remaining = db.clipboard_page("", false, None, 20).unwrap();
    assert_eq!(remaining.total_records, 1);

    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "explicit isolated batch-delete vs single-delete performance measurement"]
fn benchmark_clipboard_delete_single_vs_batch() {
    use std::time::Instant;

    const BACKGROUND_RECORDS: usize = 500;
    const TARGET_RECORDS: usize = 50; // 33 text + 10 PNG images + 5 links + 2 large external blobs
    const ITERATIONS: usize = 10;
    let png_payload = {
        let mut buf = b"\x89PNG\r\n\x1a\n".to_vec();
        buf.extend_from_slice(&vec![0x5Au8; 64 * 1024]);
        buf
    };
    let big_body = "X".repeat(crate::clipboard::EXTERNAL_BLOB_THRESHOLD_BYTES + 16 * 1024);

    let seed_db = |dir: &Path| -> (HistoryDatabase, std::path::PathBuf, Vec<String>) {
        let img_root = dir.join("images");
        std::fs::create_dir_all(&img_root).unwrap();
        let db_path = dir.join("history.sqlite3");
        let mut db = HistoryDatabase::open(&db_path).unwrap();
        for i in 0..BACKGROUND_RECORDS {
            let rec = record(
                &format!("bg-{i}"),
                &format!("background synthetic clipboard record number {i} with searchable words"),
            );
            db.clipboard_insert(&rec).unwrap();
        }
        let mut target_ids = Vec::with_capacity(TARGET_RECORDS);
        for i in 0..TARGET_RECORDS {
            let id = format!("target-{i}");
            if i < 10 {
                let mut payload = png_payload.clone();
                payload.extend_from_slice(&(i as u32).to_le_bytes());
                let rel = crate::clipboard::store_image(&img_root, &payload, "png").unwrap();
                let rec = ClipboardRecord {
                    id: id.clone(),
                    kind: "image".into(),
                    text: String::new(),
                    date: format!("2026-12-20T12:00:{i:02}.000Z"),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: Some(rel),
                    fingerprint: fingerprint("image", &payload),
                };
                db.clipboard_insert(&rec).unwrap();
            } else if i < 15 {
                let rec = record(&id, &format!("https://bench.example.com/article/{i}"));
                db.clipboard_insert(&rec).unwrap();
            } else if i < 17 {
                let text = format!("{big_body}-{i}");
                let rec = record(&id, &text);
                let prepared = prepare_external_blobs(db.blob_root(), &rec.text, None).unwrap();
                db.clipboard_insert_capture_meta_prepared(&rec, None, None, None, Some(&prepared))
                    .unwrap();
            } else {
                let rec = record(
                    &id,
                    &format!("target snippet {i} with multi-word search content for FTS5"),
                );
                db.clipboard_insert(&rec).unwrap();
            }
            target_ids.push(id);
        }
        (db, img_root, target_ids)
    };

    let mut old_ms = Vec::with_capacity(ITERATIONS);
    let mut new_hot_ms = Vec::with_capacity(ITERATIONS);
    let mut new_total_ms = Vec::with_capacity(ITERATIONS);

    for iter in 0..ITERATIONS {
        // Baseline (Before): 50 single-record transactions + synchronous per-record blob/image disk cleanup & ack.
        let dir_old = std::env::temp_dir().join(format!(
            "nami-bench-del-old-{iter}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir_old).unwrap();
        {
            let (mut db, img_root, target_ids) = seed_db(&dir_old);
            let blob_root = db.blob_root().map(Path::to_path_buf);
            let start = Instant::now();
            for id in &target_ids {
                let meta = db.clipboard_record_meta(id).ok();
                let candidate_blobs = db.clipboard_record_blobs(id).unwrap();
                db.clipboard_update(id, "delete").unwrap();
                let unref_blobs = if candidate_blobs.is_empty() {
                    Vec::new()
                } else {
                    db.filter_unreferenced_blobs(candidate_blobs).unwrap()
                };
                if let Some(ref b_root) = blob_root {
                    for rel in unref_blobs {
                        let _ = crate::clipboard::remove_blob(b_root, &rel);
                    }
                }
                if meta.as_ref().is_some_and(|m| m.kind == "image") {
                    let pending = db.pending_clipboard_image_deletions().unwrap();
                    let (complete, _) =
                        crate::database::unlink_pending_clipboard_images(&img_root, pending);
                    if !complete.is_empty() {
                        db.acknowledge_clipboard_image_deletions(&complete).unwrap();
                    }
                }
            }
            old_ms.push(start.elapsed().as_secs_f64() * 1000.0);
            drop(db);
        }
        let _ = std::fs::remove_dir_all(&dir_old);

        // Optimized (After): 3 batch transactions (24 + 24 + 2) on IPC hot path + 1 coalesced background disk cleanup.
        let dir_new = std::env::temp_dir().join(format!(
            "nami-bench-del-new-{iter}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir_new).unwrap();
        {
            let (mut db, img_root, target_ids) = seed_db(&dir_new);
            let blob_root = db.blob_root().map(Path::to_path_buf);
            let start = Instant::now();
            let mut deferred_blobs = Vec::new();
            let mut deferred_images = false;
            for chunk in target_ids.chunks(24) {
                let outcome = db.clipboard_delete_batch(chunk).unwrap();
                deferred_blobs.extend(outcome.unreferenced_blobs);
                deferred_images |= outcome.has_pending_image_deletions;
            }
            let hot_elapsed = start.elapsed().as_secs_f64() * 1000.0;
            // Coalesced background cleanup sweep (1x after burst)
            if !deferred_blobs.is_empty() {
                let still_unref = db.filter_unreferenced_blobs(deferred_blobs).unwrap();
                if let Some(ref b_root) = blob_root {
                    for rel in still_unref {
                        let _ = crate::clipboard::remove_blob(b_root, &rel);
                    }
                }
            }
            if deferred_images {
                let pending = db.pending_clipboard_image_deletions().unwrap();
                let (complete, _) =
                    crate::database::unlink_pending_clipboard_images(&img_root, pending);
                if !complete.is_empty() {
                    db.acknowledge_clipboard_image_deletions(&complete).unwrap();
                }
            }
            let total_elapsed = start.elapsed().as_secs_f64() * 1000.0;
            new_hot_ms.push(hot_elapsed);
            new_total_ms.push(total_elapsed);
            drop(db);
        }
        let _ = std::fs::remove_dir_all(&dir_new);
    }

    let median = |vals: &mut Vec<f64>| {
        vals.sort_by(|a, b| a.total_cmp(b));
        vals[vals.len() / 2]
    };
    let old_med = median(&mut old_ms);
    let new_hot_med = median(&mut new_hot_ms);
    let new_total_med = median(&mut new_total_ms);
    eprintln!(
        "BENCH_DELETE_50_MIXED: old_sync_median={old_med:.2}ms (60 SQLite write txs) | new_ipc_hot_median={new_hot_med:.2}ms (3 SQLite write txs, {:.2}x faster) | new_with_bg_cleanup_median={new_total_med:.2}ms (4 SQLite write txs, {:.2}x faster)",
        old_med / new_hot_med,
        old_med / new_total_med,
    );
}

use std::path::Path;
