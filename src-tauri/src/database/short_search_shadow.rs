//! Isolated A/B, not a migration. Never accepts an input DB path.
use super::{HistoryDatabase, PAGE_SIZE};
use crate::clipboard::{fingerprint, ClipboardRecord, ClipboardSearchOptions};
use rusqlite::params;
use std::{fs, path::Path, time::Instant};

const TABLES: [&str; 3] = ["clipboard_contents", "clipboard_titles", "clipboard_ocr"];
const CANDIDATE: &str = "octet_length(search_folded)>length(search_folded)";

// Mirror the performance fixture's 1:7 OCR, 1:1000 pins and 1 KiB bodies, adding
// rare body and title terms so the optimization cannot assume that only OCR matches.
fn seed(path: &Path, n: usize) {
    let mut db = HistoryDatabase::open(path).unwrap();
    let tx = db.connection.transaction().unwrap();
    let source = serde_json::json!({"name":"Synthetic","iconDataUrl":format!("data:image/png;base64,{}", "A".repeat(4096))}).to_string();
    tx.execute("INSERT INTO source_apps(payload) VALUES(?1)", [source])
        .unwrap();
    let img = format!("origin/00/{}.png", "0".repeat(64));
    let files =
        serde_json::json!([std::env::temp_dir().join("nami-synthetic/benchmark-image.png")])
            .to_string();
    for i in 0..n {
        let image = i % 7 == 0;
        let note = if i % 250 == 0 { "潮声" } else { "" };
        let text = if image {
            String::new()
        } else {
            format!(
                "common synthetic clipboard {i:06} {}{}",
                if i % 500 == 0 { "舟" } else { "" },
                "x".repeat(1000)
            )
        };
        tx.prepare_cached("INSERT INTO clipboard_records(id,kind,summary,date,created_at,is_favorite,is_pinned,source_app_id,fingerprint,image_path,title) VALUES(?1,?2,?3,'2026-11-15T00:00:00Z',?4,?5,?6,1,?1,?7,?8)").unwrap().execute(params![format!("item-{i}"),if image {"image"}else{"text"},text.chars().take(256).collect::<String>(), i as i64,i%10==0,i%1000==0,image.then_some(&img),note]).unwrap();
        let seq = tx.last_insert_rowid();
        tx.prepare_cached(
            "INSERT INTO clipboard_contents(sequence,text,search_folded) VALUES(?1,?2,?3)",
        )
        .unwrap()
        .execute(params![
            seq,
            text,
            if image { "benchmark-image.png" } else { &text }
        ])
        .unwrap();
        if !note.is_empty() {
            tx.prepare_cached("INSERT INTO clipboard_titles(sequence,search_folded) VALUES(?1,?2)")
                .unwrap()
                .execute(params![seq, note])
                .unwrap();
        }
        if image {
            let raw = format!("OCR-Token-{i:06} 海浪\nStatus code E247");
            tx.prepare_cached(
                "INSERT INTO clipboard_ocr(sequence,search_folded,original_text) VALUES(?1,?2,?3)",
            )
            .unwrap()
            .execute(params![seq, raw.to_lowercase(), raw])
            .unwrap();
            tx.prepare_cached("INSERT INTO clipboard_file_representations(sequence,paths,image_path) VALUES(?1,?2,?3)").unwrap().execute(params![seq,files,img]).unwrap();
        }
    }
    tx.commit().unwrap();
    db.connection
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
}

fn install(path: &Path) {
    let db = HistoryDatabase::open(path).unwrap();
    let start = Instant::now();
    for t in TABLES {
        db.connection
            .execute_batch(&format!(
                "CREATE INDEX shadow_{t} ON {t}(sequence) WHERE {CANDIDATE}"
            ))
            .unwrap();
        let plan: String = db.connection.query_row(&format!("EXPLAIN QUERY PLAN SELECT sequence FROM {t} WHERE {CANDIDATE} AND instr(CAST(search_folded AS BLOB),CAST(?1 AS BLOB))>0"), ["海浪"], |r|r.get(3)).unwrap();
        assert!(plan.contains(&format!("shadow_{t}")), "{plan}");
    }
    db.connection
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    println!("indexBuildMs={:.1}", start.elapsed().as_secs_f64() * 1000.);
    for text in ["ascii", "a\0b", "海\0a", "ascii\0海浪", "café", "🚀海"] {
        for q in ["海", "海浪", "é", "🚀", "\0海"] {
            let found: (bool, bool) = db.connection.query_row(&format!("SELECT hit,({CANDIDATE}) AND hit FROM (SELECT ?1 AS search_folded,instr(CAST(?1 AS BLOB),CAST(?2 AS BLOB))>0 AS hit)"), [text,q], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
            assert_eq!(found.0, found.1);
            assert_eq!(found.0, text.contains(q));
        }
    }
}

// TEMP views apply the prefilter without editing production SQL. This emulation is
// only for these terms: both sections have exact hits and the fixture has no empty OCR.
// Never put these views on a general Mixed reader (regex and metadata are not literals).
fn reader(path: &Path, shadow: bool) -> HistoryDatabase {
    let db = HistoryDatabase::open_read_only(path).unwrap();
    db.connection
        .execute_batch("PRAGMA query_only=OFF")
        .unwrap(); // main still opened READ_ONLY
    for t in TABLES {
        let filter = if shadow {
            format!(" WHERE {CANDIDATE}")
        } else {
            String::new()
        };
        db.connection
            .execute_batch(&format!(
                "CREATE TEMP VIEW {t} AS SELECT * FROM main.{t}{filter}"
            ))
            .unwrap();
    }
    db.connection.execute_batch("PRAGMA query_only=ON").unwrap();
    db
}

fn page(db: &HistoryDatabase, q: &str) -> (f64, Vec<u8>) {
    assert!(!q.is_ascii() && q.chars().count() <= 2);
    let start = Instant::now();
    let p = db
        .clipboard_page_with_search(
            q,
            false,
            None,
            None,
            PAGE_SIZE,
            ClipboardSearchOptions::default(),
        )
        .unwrap();
    let bytes = serde_json::to_vec(&p).unwrap();
    (start.elapsed().as_secs_f64() * 1000., bytes)
}

fn measure(paths: &[&Path; 2], n: usize) {
    let oracle = HistoryDatabase::open_read_only(paths[0]).unwrap();
    for q in ["海浪", "舟", "潮声"] {
        let p = oracle
            .clipboard_page_with_search(
                q,
                false,
                None,
                None,
                PAGE_SIZE,
                ClipboardSearchOptions {
                    mode: crate::clipboard::ClipboardSearchMode::Exact,
                    ..Default::default()
                },
            )
            .unwrap();
        let mut counts = [0usize; 2];
        for i in 0..n {
            let hit = match q {
                "海浪" => i % 7 == 0,
                "舟" => i % 500 == 0 && i % 7 != 0,
                "潮声" => i % 250 == 0,
                _ => unreachable!(),
            };
            if hit {
                counts[usize::from(i % 1000 == 0)] += 1;
            }
        }
        assert!(counts.iter().all(|&c| c > 0));
        assert_eq!(p.total_records, counts.iter().sum::<usize>());
        let expected = serde_json::to_vec(&p).unwrap();
        let mut first = [Vec::new(), Vec::new()];
        for round in 0..4 {
            for arm in [round % 2, 1 - round % 2] {
                let db = reader(paths[arm], arm == 1);
                let (ms, bytes) = page(&db, q);
                assert!(bytes == expected, "page differs: {q} arm={arm}");
                first[arm].push(ms);
            }
        }
        println!("{n} {q} freshMs A/B={first:.2?}");
        if n == 100_000 && q == "海浪" {
            let db = [reader(paths[0], false), reader(paths[1], true)];
            let mut times = [Vec::new(), Vec::new()];
            for round in 0..31 {
                for arm in [round % 2, 1 - round % 2] {
                    let (ms, bytes) = page(&db[arm], q);
                    assert!(bytes == expected, "page differs: {q} arm={arm}");
                    if round > 0 {
                        times[arm].push(ms);
                    }
                }
            }
            for (arm, t) in times.iter_mut().enumerate() {
                t.sort_by(f64::total_cmp);
                println!("{n} {q} arm={arm} hot30 p50={:.2} p95={:.2}", t[15], t[28]);
            }
        }
    }
}

fn writes(paths: &[&Path; 2]) {
    let mut db = paths.map(|p| HistoryDatabase::open(p).unwrap());
    let mut total = [0.; 2];
    let mut times = [Vec::with_capacity(10_000), Vec::with_capacity(10_000)];
    for block in 0..100 {
        for arm in [block % 2, 1 - block % 2] {
            for i in block * 100..(block + 1) * 100 {
                let image = i % 7 == 0;
                let kind = if image { "image" } else { "text" };
                let text = format!(
                    "write-{i} {}{}",
                    if i % 3 == 0 { "海浪" } else { "" },
                    "x".repeat(1000)
                );
                let r = ClipboardRecord {
                    id: format!("write-{i}"),
                    kind: kind.into(),
                    fingerprint: fingerprint(kind, text.as_bytes()),
                    text: if image { String::new() } else { text },
                    date: "2026-12-01T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: image.then(|| format!("origin/00/{i:064x}.png")),
                };
                let start = Instant::now();
                assert_eq!(db[arm].clipboard_insert(&r).unwrap().id, r.id);
                if image {
                    db[arm]
                        .clipboard_index_image(&r.id, &r.fingerprint, "OCR 海浪")
                        .unwrap();
                }
                if i % 10 == 0 {
                    db[arm].clipboard_edit(&r.id, "潮声", None).unwrap();
                }
                let ms = start.elapsed().as_secs_f64() * 1000.;
                total[arm] += ms;
                times[arm].push(ms);
            }
        }
    }
    for (arm, t) in times.iter_mut().enumerate() {
        t.sort_by(f64::total_cmp);
        println!(
            "writes arm={arm} recordMs p50={:.4} p95={:.4}",
            t[5000], t[9500]
        );
    }
    println!(
        "writes10k totalMs A/B={total:.2?} delta={:.2}%",
        100. * (total[1] / total[0] - 1.)
    );
    for db in db {
        db.connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
    }
}

fn disk(paths: &[&Path; 2]) {
    let bytes = paths.map(|p| {
        fs::read_dir(p.parent().unwrap())
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                assert!(e.file_type().unwrap().is_file());
                e.metadata().unwrap().len()
            })
            .sum::<u64>()
    });
    println!(
        "closed logicalBytes A/B={bytes:?} delta={:.4}%",
        100. * (bytes[1] as f64 / bytes[0] as f64 - 1.)
    );
    // A previously free page used for an index doesn't grow the file.
    let live = paths.map(|p| {
        HistoryDatabase::open_read_only(p).unwrap().connection.query_row(
            "SELECT (page_count-freelist_count)*page_size FROM pragma_page_count,pragma_freelist_count,pragma_page_size", [], |r|r.get::<_,i64>(0),
        ).unwrap()
    });
    println!(
        "inUsePageBytes A/B={live:?} deltaBytes={}",
        live[1] - live[0]
    );
}

#[test]
#[ignore = "isolated non-ASCII partial-index A/B, not a release gate"]
fn compare_short_non_ascii() {
    let root = std::env::temp_dir().join(format!("nami-short-shadow-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    for n in [10_000, 100_000] {
        let dir = root.join(n.to_string());
        let files = ["A", "B"].map(|s| dir.join(s).join("history.sqlite3"));
        let paths = files.each_ref().map(|p| p.as_path());
        for p in paths {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
        }
        seed(paths[0], n);
        drop(HistoryDatabase::open(paths[0]).unwrap()); // reconcile pin keys before cloning
        fs::copy(paths[0], paths[1]).unwrap(); // checkpointed and closed, identical rows and FTS layout
        install(paths[1]);
        disk(&paths);
        measure(&paths, n);
        if n == 100_000 {
            writes(&paths);
            disk(&paths);
        }
    }
    fs::remove_dir_all(root).unwrap();
}
