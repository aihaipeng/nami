use super::*;

// PID selectors are test-only. A missing GPU PID is unknown, never inferred by process name.
fn sample(
    app: &AppHandle,
    size: usize,
    phase: &str,
    metrics: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let views = on_main(app, |app| {
        let mut views = std::collections::BTreeMap::new();
        for (label, view) in app.webviews() {
            let (tx, rx) = mpsc::sync_channel(1);
            view.with_webview(move |view| unsafe {
                let wk = view.inner().cast::<AnyObject>();
                let web: i32 = if objc2::msg_send![wk, respondsToSelector: objc2::sel!(_webProcessIdentifier)] { objc2::msg_send![wk, _webProcessIdentifier] } else { 0 };
                let gpu: i32 = if objc2::msg_send![wk, respondsToSelector: objc2::sel!(_gpuProcessIdentifier)] { objc2::msg_send![wk, _gpuProcessIdentifier] } else { 0 };
                let _ = tx.send(serde_json::json!({"webContentPid": (web > 0).then_some(web), "gpuPid": (gpu > 0).then_some(gpu)}));
            }).map_err(|e| e.to_string())?;
            views.insert(
                label,
                rx.try_recv().map_err(|_| "missing WK process mapping")?,
            );
        }
        Ok(views)
    })?;
    if !views
        .get("clipboard")
        .is_some_and(|v| v["webContentPid"].is_number())
    {
        return Err("missing clipboard WebContent PID".into());
    }
    let dwell_ms = match std::env::var("NAMI_UI_TEST_SCROLL_DWELL_MS") {
        Ok(raw) => raw
            .parse::<u64>()
            .ok()
            .filter(|ms| (300..=10_000).contains(ms))
            .ok_or("expected scroll dwell 300..=10000 ms")?,
        Err(_) => 300,
    };
    let row = serde_json::json!({"phase":phase,"mode":metrics["mode"],"fixtureRows":size,"hostPid":std::process::id(),"dwellMs":dwell_ms,"views":views,"metrics":metrics});
    println!("deep-scroll: {row}");
    if let Some(path) = std::env::var_os("NAMI_UI_TEST_PHASE_LOG") {
        use std::io::Write;
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        writeln!(log, "{row}").map_err(|e| e.to_string())?;
        // Give an external sampler a live checkpoint, including on the final return to head.
        std::thread::sleep(Duration::from_millis(dwell_ms));
    }
    Ok(row)
}

pub(super) fn run(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| -> Result<(), String> {
        let mode = std::env::var("NAMI_UI_TEST_SCROLL_MODE").unwrap_or_default();
        if !matches!(mode.as_str(), "legacy" | "bounded") {
            return Err("select NAMI_UI_TEST_SCROLL_MODE=legacy or bounded".into());
        }
        let size = std::env::var("NAMI_UI_TEST_SCROLL_ROWS")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|s| [1000, 5000, 10000].contains(s))
            .ok_or("expected a 1000/5000/10000 row fixture")?;
        // The targeted host bootstraps :memory: and returns before opening user storage or starting capture.
        let state = app.state::<AppState>();
        {
            let mut db = state.database.lock().unwrap();
            let db = db.as_mut().ok_or("missing isolated database")?;
            for i in (0..size).rev() {
                let id = format!("scroll-{i}");
                db.clipboard_insert(&nami::clipboard::ClipboardRecord {
                    fingerprint: nami::clipboard::fingerprint("text", id.as_bytes()),
                    text: id.clone(),
                    id,
                    kind: "text".into(),
                    date: "2099-01-01T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })?;
            }
        }
        on_main(app, |app| resume_navigation(app, "clipboard"))?;
        wait_records(app, "const items=document.querySelector('.clipboard-panel .history-items'); return {ready:items?.dataset.loadedCount==='50' && !!items.querySelector('[data-record-id=scroll-0]') && document.fonts.status==='loaded'};")?;
        evaluate_view_dom(
            app,
            "clipboard",
            &format!(
                "const mode='{mode}', fixtureRows={size};\n{}",
                include_str!("../../../tests/native/deep-scroll.js")
            ),
        )?;
        for phase in ["head", "tail", "returned"] {
            evaluate_view_dom(
                app,
                "clipboard",
                &format!("window.deepScroll.run('{phase}',{size});return true;"),
            )?;
            let done = wait_records_attempts(app, "return window.deepScroll.result;", 1800)?;
            if let Some(error) = done["error"].as_str() {
                return Err(format!("{phase}: {error}"));
            }
            samples.push(sample(app, size, phase, done["metrics"].clone())?);
        }
        Ok(())
    })();
    DomCase {
        name: "ordinary row deep scroll and return",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}
