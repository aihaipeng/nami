//! An isolated size experiment. Do not open this alternate representation with the application.
use super::HistoryDatabase;
use crate::clipboard::{
    fingerprint, read_image, store_image, ClipboardRecord, ClipboardTextFormatting,
};
use std::{fs, path::Path};

fn text(i: usize) -> String {
    format!(
        "{} {i:06} 海浪 {}",
        if i.is_multiple_of(4) {
            "Mixed CASE"
        } else {
            "literal"
        },
        "x".repeat(1_000)
    )
}

fn size(root: &Path, db: &rusqlite::Connection) -> u64 {
    db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    fn tree(path: &Path) -> u64 {
        fs::read_dir(path)
            .unwrap()
            .map(|item| {
                let item = item.unwrap();
                if item.file_type().unwrap().is_dir() {
                    tree(&item.path())
                } else {
                    item.metadata().unwrap().len()
                }
            })
            .sum()
    }
    tree(root)
}

#[test]
#[ignore = "synthetic folded-body layout experiment, not a migration or release gate"]
fn compare_identical_inline_body_elision() {
    let root = std::env::temp_dir().join(format!("nami-folded-shadow-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let mut db = HistoryDatabase::open(&root.join("history.sqlite3")).unwrap();
    let images = root.join("resources/clipboard-images");
    let png = include_bytes!("../../../tests/fixtures/clipboard-wide.png");
    let img = store_image(&images, png, "png").unwrap();
    assert_eq!(img, store_image(&images, png, "png").unwrap());
    let image = ClipboardRecord {
        id: "image".into(),
        kind: "image".into(),
        text: String::new(),
        date: "2026-01-01T00:00:00Z".into(),
        is_favorite: false,
        is_pinned: false,
        source_app: None,
        image_path: Some(img.clone()),
        fingerprint: fingerprint("image", png),
    };
    db.clipboard_insert(&image).unwrap();
    db.clipboard_index_image(&image.id, &image.fingerprint, "海浪")
        .unwrap();
    let html = ClipboardTextFormatting {
        html: Some(b"<b>mixed</b>".to_vec()),
        rtf: None,
    };
    for i in 0..9999usize {
        let body = text(i);
        let r = ClipboardRecord {
            id: i.to_string(),
            kind: "text".into(),
            fingerprint: fingerprint("text", body.as_bytes()),
            text: body,
            image_path: None,
            ..image.clone()
        };
        db.clipboard_insert_capture(&r, None, i.is_multiple_of(10).then_some(&html))
            .unwrap();
    }
    let c = &db.connection;
    let baseline = size(&root, c);
    c.execute_batch(
        "ALTER TABLE clipboard_contents ADD COLUMN body_is_folded INTEGER NOT NULL DEFAULT 0;",
    )
    .unwrap();
    let changed=c.execute("UPDATE clipboard_contents SET text='',body_is_folded=1 WHERE text_blob_path IS NULL AND text<>'' AND CAST(text AS BLOB)=CAST(search_folded AS BLOB) AND sequence IN (SELECT sequence FROM clipboard_records WHERE kind='text')",[]).unwrap();
    let shadow = size(&root, c);
    {
        let mut stmt=c.prepare("SELECT r.id,CASE WHEN body_is_folded THEN c.search_folded ELSE c.text END FROM clipboard_records r JOIN clipboard_contents c USING(sequence) WHERE r.kind='text' ORDER BY r.sequence").unwrap();
        let mut rows = stmt.query([]).unwrap();
        for i in 0..9999usize {
            let row = rows.next().unwrap().unwrap();
            assert_eq!(row.get::<_, String>(0).unwrap(), i.to_string());
            assert_eq!(row.get::<_, String>(1).unwrap(), text(i));
        }
        assert!(rows.next().unwrap().is_none());
    }
    c.execute_batch("INSERT INTO clipboard_search(clipboard_search) VALUES('rebuild');")
        .unwrap();
    let hits: i64 = c
        .query_row(
            "SELECT count(*) FROM clipboard_search WHERE clipboard_search MATCH 'literal'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(hits, changed as i64);
    assert_eq!(read_image(&images, &img).unwrap(), png);
    let formatting: Vec<u8> = c
        .query_row(
            "SELECT html FROM clipboard_text_formatting LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(Some(formatting), html.html);
    println!("forms-only shadow, 10000 rows, 1 shared image, inline HTML, same VACUUM+checkpoint; logical whole-directory bytes: baseline={baseline} shadow={shadow} elided={changed}");
    drop(db);
    fs::remove_dir_all(root).unwrap();
}
