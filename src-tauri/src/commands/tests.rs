use super::{
    image_history_paste, paste_release_result, remaining_image_settle, PasteFocusReturn,
    PinnedPasteSession, WindowState, PASTE_FOCUS_RETURN_DELAY, PASTE_KEY_GAP,
};
use crate::platform::ClipboardPayload;
use std::time::Duration;

#[test]
fn secondary_copy_falls_back_to_the_saved_primary_without_using_source() {
    let mut record: nami::model::TranslationOutput = serde_json::from_value(serde_json::json!({
        "id":"copy-test", "text":"source", "sourceLanguage":"auto", "targetLanguages":["en"],
        "translations":["primary"],
        "translation":{"requestedSource":"auto","engine":"edge","strategyVersion":1,"detections":[]}
    }))
    .unwrap();
    assert_eq!(
        super::translation_copy_part(&record, "secondary"),
        Some("primary")
    );
    record.translations.push("secondary".into());
    assert_eq!(
        super::translation_copy_part(&record, "secondary"),
        Some("secondary")
    );
    assert_eq!(
        super::translation_copy_part(&record, "primary"),
        Some("primary")
    );
    record.translations.clear();
    assert_eq!(super::translation_copy_part(&record, "secondary"), None);
}

#[test]
fn late_ocr_cannot_reserve_a_translation_after_a_newer_request() {
    let revision = std::sync::atomic::AtomicU64::new(7);
    assert_eq!(super::reserve_translation(&revision, Some(7)), Ok(8));
    assert_eq!(super::reserve_translation(&revision, None), Ok(9));
    assert_eq!(
        super::reserve_translation(&revision, Some(8)),
        Err("cancelled".into())
    );
    assert_eq!(revision.load(std::sync::atomic::Ordering::SeqCst), 9);
    assert_eq!(super::reserve_translation(&revision, Some(9)), Ok(10));
}

#[test]
fn image_click_waits_out_the_clipboard_notice_off_the_main_thread() {
    let image = ClipboardPayload::Image {
        bytes: vec![1],
        extension: "png".into(),
    };
    let snapshot = ClipboardPayload::FilesImage {
        paths: vec!["/tmp/nami-snapshot.png".into()],
        bytes: vec![1],
        extension: "png".into(),
        image_fallback: true,
    };
    let text = ClipboardPayload::Text("hello".into());
    let file = ClipboardPayload::Files(vec!["/tmp/nami-note.txt".into()]);
    let attached = ClipboardPayload::FilesImage {
        paths: vec!["/tmp/nami-photo.png".into()],
        bytes: vec![1],
        extension: "png".into(),
        image_fallback: false,
    };
    assert!(image_history_paste(&image));
    assert!(image_history_paste(&snapshot));
    assert!(!image_history_paste(&text));
    assert!(!image_history_paste(&file));
    assert!(!image_history_paste(&attached));
    assert_eq!(
        remaining_image_settle(true, Duration::ZERO),
        Duration::from_millis(200)
    );
    assert_eq!(
        remaining_image_settle(true, Duration::from_millis(199)),
        Duration::from_millis(1)
    );
    assert_eq!(
        remaining_image_settle(true, Duration::from_millis(200)),
        Duration::ZERO
    );
    assert_eq!(
        remaining_image_settle(true, Duration::from_millis(500)),
        Duration::ZERO
    );
    assert_eq!(
        remaining_image_settle(false, Duration::ZERO),
        Duration::ZERO
    );
    assert_eq!(PASTE_KEY_GAP, Duration::from_millis(15));
    assert_eq!(PASTE_FOCUS_RETURN_DELAY, Duration::from_millis(60));
}

#[test]
fn paste_focus_return_requires_the_original_pinned_clipboard_session() {
    let window = WindowState {
        clipboard_visible: true,
        clipboard_pinned: true,
        records_session: 3,
        ..WindowState::default()
    };
    let handoff = PasteFocusReturn {
        session: PinnedPasteSession::Clipboard(3),
        operation: 7,
        activation: 9,
    };
    assert!(handoff.still_owned(&window, 7, 9));
    assert!(!handoff.still_owned(&window, 8, 9));
    assert!(!handoff.still_owned(&window, 7, 10));
    for changed in [
        WindowState {
            clipboard_visible: false,
            ..window.clone()
        },
        WindowState {
            clipboard_pinned: false,
            ..window.clone()
        },
        WindowState {
            records_editor_open: true,
            ..window.clone()
        },
        WindowState {
            records_session: 4,
            ..window
        },
    ] {
        assert!(!handoff.still_owned(&changed, 7, 9));
    }

    let standalone = WindowState {
        standalone_translation_visible: true,
        translation_pinned: true,
        standalone_focus: 5,
        ..WindowState::default()
    };
    let standalone_handoff = PasteFocusReturn {
        session: PinnedPasteSession::StandaloneTranslation(5),
        operation: 11,
        activation: 12,
    };
    assert!(standalone_handoff.still_owned(&standalone, 11, 12));
    assert!(!standalone_handoff.still_owned(
        &WindowState {
            translation_pinned: false,
            ..standalone.clone()
        },
        11,
        12
    ));
    assert!(!standalone_handoff.still_owned(
        &WindowState {
            standalone_focus: 6,
            ..standalone
        },
        11,
        12
    ));
}

#[test]
fn paste_release_keeps_a_changed_clipboard_ahead_of_a_lost_focus() {
    assert_eq!(paste_release_result(true, true), Ok(()));
    assert_eq!(paste_release_result(true, false), Err("clipboard_changed"));
    assert_eq!(paste_release_result(false, false), Err("clipboard_changed"));
    assert_eq!(paste_release_result(false, true), Err("target_unavailable"));
}

#[test]
fn auto_fallback_disabled_keeps_primary_only_and_enabled_falls_back_from_apple() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut disabled_calls = Vec::new();
    let batch = runtime
        .block_on(crate::translation::translate_with_fallback(
            "apple",
            "en",
            &["en".into(), "ja".into()],
            false,
            |engine, _| {
                disabled_calls.push(engine.to_owned());
                async {
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["Synthetic result".into(), String::new()],
                        errors: vec![
                            None,
                            Some("Apple Translate language pack is not downloaded.".into()),
                        ],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                }
            },
        ))
        .unwrap();
    assert_eq!(disabled_calls, ["apple"]);
    assert_eq!(batch.translations[0], "Synthetic result");
    assert!(batch.errors[1].is_some());
    assert_eq!(batch.engines, ["apple", "apple"]);

    // When auto_fallback is enabled, Apple falls back to Edge -> Google.
    let mut enabled_calls = Vec::new();
    let batch = runtime
        .block_on(crate::translation::translate_with_fallback(
            "apple",
            "en",
            &["ja".into()],
            true,
            |engine, targets| {
                enabled_calls.push((engine.to_string(), targets.to_vec()));
                let engine = engine.to_string();
                let targets = targets.to_vec();
                async move {
                    if engine == "edge" {
                        Ok(crate::translation::TranslationResult {
                            translations: targets
                                .iter()
                                .map(|target| format!("edge:{target}"))
                                .collect(),
                            errors: vec![None; targets.len()],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    } else {
                        Err("Apple Translate language pack is not downloaded.".into())
                    }
                }
            },
        ))
        .unwrap();
    let mut expected = Vec::new();
    if crate::translation::apple_available() {
        expected.push(("apple".into(), vec!["ja".into()]));
    }
    expected.push(("edge".into(), vec!["ja".into()]));
    assert_eq!(enabled_calls, expected);
    assert_eq!(batch.translations, vec!["edge:ja"]);
    assert_eq!(batch.errors, vec![None]);
    assert_eq!(batch.engines, vec!["edge"]);
}

#[test]
fn google_total_failure_falls_back_to_edge_automatically() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut called = Vec::new();
    let batch = runtime
        .block_on(crate::translation::translate_with_fallback(
            "google",
            "auto",
            &["en".into(), "zh-CN".into()],
            true,
            |engine, targets| {
                called.push((engine.to_string(), targets.to_vec()));
                let engine = engine.to_string();
                let targets = targets.to_vec();
                async move {
                    if engine == "google" {
                        Err("Google Translate is unreachable".into())
                    } else {
                        Ok(crate::translation::TranslationResult {
                            translations: targets
                                .iter()
                                .map(|target| format!("edge:{target}"))
                                .collect(),
                            errors: vec![None; targets.len()],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                }
            },
        ))
        .unwrap();
    assert_eq!(
        called,
        vec![
            ("google".into(), vec!["en".into(), "zh-CN".into()]),
            ("edge".into(), vec!["en".into(), "zh-CN".into()]),
        ]
    );
    assert_eq!(batch.translations, vec!["edge:en", "edge:zh-CN"]);
    assert_eq!(batch.errors, vec![None, None]);
    assert_eq!(batch.engines, vec!["edge", "edge"]);
    assert_eq!(batch.source_language, "en");
}

#[test]
fn google_partial_failure_falls_back_failed_target_only_to_edge() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut called = Vec::new();
    let batch = runtime
        .block_on(crate::translation::translate_with_fallback(
            "google",
            "auto",
            &["en".into(), "zh-CN".into()],
            true,
            |engine, targets| {
                called.push((engine.to_string(), targets.to_vec()));
                let engine = engine.to_string();
                let targets = targets.to_vec();
                async move {
                    if engine == "google" {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["google:en".into(), String::new()],
                            errors: vec![None, Some("rate_limited".into())],
                            source_language: "ja".into(),
                            detections: Vec::new(),
                        })
                    } else {
                        Ok(crate::translation::TranslationResult {
                            translations: targets
                                .iter()
                                .map(|target| format!("edge:{target}"))
                                .collect(),
                            errors: vec![None; targets.len()],
                            source_language: "ja".into(),
                            detections: Vec::new(),
                        })
                    }
                }
            },
        ))
        .unwrap();
    assert_eq!(
        called,
        vec![
            ("google".into(), vec!["en".into(), "zh-CN".into()]),
            ("edge".into(), vec!["zh-CN".into()]),
        ]
    );
    assert_eq!(batch.translations, vec!["google:en", "edge:zh-CN"]);
    assert_eq!(batch.errors, vec![None, None]);
    assert_eq!(batch.engines, vec!["google", "edge"]);
    assert_eq!(batch.source_language, "ja");
}

#[test]
fn google_fallback_skips_edge_when_target_is_unsupported_by_edge() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut called = Vec::new();
    let batch = runtime
        .block_on(crate::translation::translate_with_fallback(
            "google",
            "auto",
            &["ab".into()],
            true,
            |engine, targets| {
                called.push((engine.to_string(), targets.to_vec()));
                async move { Err("google_down".into()) }
            },
        ))
        .unwrap();
    assert_eq!(called, vec![("google".into(), vec!["ab".into()])]);
    assert_eq!(
        batch.errors,
        vec![Some(crate::translation::ALL_ENGINES_FAILED.into())]
    );
    assert_eq!(batch.engines, vec!["google"]);
}

#[test]
fn google_fallback_skips_unsupported_target_and_falls_back_supported_target_to_edge() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut called = Vec::new();
    let batch = runtime
        .block_on(crate::translation::translate_with_fallback(
            "google",
            "auto",
            &["zh-CN".into(), "ab".into()],
            true,
            |engine, targets| {
                called.push((engine.to_string(), targets.to_vec()));
                let engine = engine.to_string();
                let targets = targets.to_vec();
                async move {
                    if engine == "google" {
                        Err("google_down".into())
                    } else {
                        Ok(crate::translation::TranslationResult {
                            translations: targets
                                .iter()
                                .map(|target| format!("edge:{target}"))
                                .collect(),
                            errors: vec![None; targets.len()],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                }
            },
        ))
        .unwrap();
    assert_eq!(
        called,
        vec![
            ("google".into(), vec!["zh-CN".into(), "ab".into()]),
            ("edge".into(), vec!["zh-CN".into()]),
        ]
    );
    assert_eq!(batch.translations, vec!["edge:zh-CN", ""]);
    assert_eq!(
        batch.errors,
        vec![None, Some(crate::translation::ALL_ENGINES_FAILED.into())]
    );
    assert_eq!(batch.engines, vec!["edge", "google"]);
}

#[test]
fn edge_failure_falls_back_supported_targets_to_google() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut called = Vec::new();
    let batch = runtime
        .block_on(crate::translation::translate_with_fallback(
            "edge",
            "auto",
            &["en".into(), "lzh".into()],
            true,
            |engine, targets| {
                called.push((engine.to_string(), targets.to_vec()));
                let engine = engine.to_string();
                let targets = targets.to_vec();
                async move {
                    if engine == "edge" {
                        Err("edge_down".into())
                    } else {
                        Ok(crate::translation::TranslationResult {
                            translations: targets
                                .iter()
                                .map(|target| format!("google:{target}"))
                                .collect(),
                            errors: vec![None; targets.len()],
                            source_language: "zh-CN".into(),
                            detections: Vec::new(),
                        })
                    }
                }
            },
        ))
        .unwrap();
    assert_eq!(
        called,
        vec![
            ("edge".into(), vec!["en".into(), "lzh".into()]),
            ("google".into(), vec!["en".into()]),
        ]
    );
    assert_eq!(batch.translations, vec!["google:en", ""]);
    assert_eq!(
        batch.errors,
        vec![None, Some(crate::translation::ALL_ENGINES_FAILED.into())]
    );
    assert_eq!(batch.engines, vec!["google", "edge"]);
    assert_eq!(batch.source_language, "zh-CN");
}

#[test]
fn enlarged_preview_dismiss_only_blurs_when_outside_unpinned_and_host_not_key() {
    assert!(!super::should_blur_host_on_enlarged_dismiss(
        false, false, false
    ));
    assert!(!super::should_blur_host_on_enlarged_dismiss(
        true, true, false
    ));
    assert!(!super::should_blur_host_on_enlarged_dismiss(
        true, false, true
    ));
    assert!(super::should_blur_host_on_enlarged_dismiss(
        true, false, false
    ));
}

#[test]
fn on_main_helper_returns_value_handles_closed_channel_and_times_out() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (tx, rx) = tokio::sync::oneshot::channel::<u32>();
        tx.send(42).unwrap();
        assert_eq!(
            super::await_main_thread(rx, Duration::from_millis(50)).await,
            Ok(42)
        );

        let (tx, rx) = tokio::sync::oneshot::channel::<u32>();
        drop(tx);
        assert_eq!(
            super::await_main_thread(rx, Duration::from_millis(50)).await,
            Err("main_thread_unavailable".into())
        );

        let (_tx, rx) = tokio::sync::oneshot::channel::<u32>();
        assert_eq!(
            super::await_main_thread(rx, Duration::from_millis(10)).await,
            Err("main_thread_timeout".into())
        );
    });
}

#[test]
fn retry_resets_retrying_flag_after_total_failure_so_next_retry_succeeds() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let slot = crate::TranslationSlot::default();
        let preferences = crate::translation::Preferences::defaults("meta");
        let targets = vec!["en".to_string(), "lzh".to_string()];

        // 1. Initial translation returns partial failure ("en" succeeds, "lzh" fails).
        let first = super::run_translation_with_slot(
            &slot,
            &preferences,
            "hello".into(),
            "auto".into(),
            targets.clone(),
            None,
            None,
            Some("edge".into()),
            None,
            nami::model::TranslationLane::All,
            false,
            None,
            |_engine, run_targets, _fallback, _text, _source, _deadline| async move {
                assert_eq!(run_targets, vec!["en".to_string(), "lzh".to_string()]);
                Ok(crate::translation::TranslationResult {
                    translations: vec!["Hello".into(), String::new()],
                    errors: vec![None, Some("edge_down".into())],
                    source_language: "en".into(),
                    detections: Vec::new(),
                })
            },
        )
        .await
        .unwrap();

        let retry_id = match first {
            super::TranslationRunOutput::Partial { partial } => partial.id,
            super::TranslationRunOutput::Complete(_) => panic!("expected partial translation"),
        };

        // 2. Retry fails via early Err (e.g. incomplete response before pending update);
        //    retrying flag must reset so the same retry_id can be retried again.
        let mut no_fallback = preferences.clone();
        no_fallback.auto_fallback = false;
        let second = super::run_translation_with_slot(
            &slot,
            &no_fallback,
            "hello".into(),
            "auto".into(),
            targets.clone(),
            None,
            Some(retry_id.clone()),
            Some("edge".into()),
            None,
            nami::model::TranslationLane::All,
            false,
            None,
            |_engine, run_targets, _fallback, _text, _source, _deadline| async move {
                assert_eq!(run_targets, vec!["lzh".to_string()]);
                Ok(crate::translation::TranslationResult {
                    translations: Vec::new(),
                    errors: Vec::new(),
                    source_language: "en".into(),
                    detections: Vec::new(),
                })
            },
        )
        .await;
        assert!(matches!(second, Err(ref err) if err == "translation_result"));
        assert!(
            !nami::lock_or_recover(&slot.pending)
                .as_ref()
                .expect("pending draft should remain")
                .retrying
        );

        // 3. Second retry with the same retry_id must succeed instead of invalid_argument.
        let third = super::run_translation_with_slot(
            &slot,
            &preferences,
            "hello".into(),
            "auto".into(),
            targets,
            None,
            Some(retry_id),
            Some("edge".into()),
            None,
            nami::model::TranslationLane::All,
            false,
            None,
            |_engine, run_targets, _fallback, _text, _source, _deadline| async move {
                assert_eq!(run_targets, vec!["lzh".to_string()]);
                Ok(crate::translation::TranslationResult {
                    translations: vec!["安好".into()],
                    errors: vec![None],
                    source_language: "en".into(),
                    detections: Vec::new(),
                })
            },
        )
        .await
        .unwrap();
        match third {
            super::TranslationRunOutput::Complete(output) => {
                assert_eq!(output.translations, vec!["Hello", "安好"]);
            }
            super::TranslationRunOutput::Partial { .. } => {
                panic!("expected completed translation on second retry")
            }
        }
        assert!(nami::lock_or_recover(&slot.pending).is_none());
    });
}

#[test]
fn retry_resets_retrying_flag_when_errors_all_some_branch_is_hit() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let slot = crate::TranslationSlot::default();
        let preferences = crate::translation::Preferences::defaults("meta");
        let output = crate::model::TranslationOutput {
            id: "retry-all-failed".into(),
            text: "hello".into(),
            source_language: "en".into(),
            translation: crate::model::TranslationMetadata {
                requested_source: "auto".into(),
                engine: "edge".into(),
                target_engines: Vec::new(),
                strategy_version: crate::translation::STRATEGY_VERSION,
                detections: Vec::new(),
            },
            target_languages: vec!["lzh".into()],
            translations: vec![String::new()],
        };
        *nami::lock_or_recover(&slot.pending) = Some(super::PendingTranslation {
            output,
            errors: vec![Some("prev_err".into())],
            revision: 0,
            retrying: false,
        });

        let err = super::run_translation_with_slot(
            &slot,
            &preferences,
            "hello".into(),
            "auto".into(),
            vec!["lzh".into()],
            None,
            Some("retry-all-failed".into()),
            Some("edge".into()),
            None,
            nami::model::TranslationLane::All,
            false,
            None,
            |_engine, _targets, _fallback, _text, _source, _deadline| async move {
                Ok(crate::translation::TranslationResult {
                    translations: vec![String::new()],
                    errors: vec![Some("still_failing".into())],
                    source_language: "en".into(),
                    detections: Vec::new(),
                })
            },
        )
        .await;
        assert!(matches!(err, Err(ref code) if code == crate::translation::ALL_ENGINES_FAILED));
        assert!(
            !nami::lock_or_recover(&slot.pending)
                .as_ref()
                .expect("pending draft should remain")
                .retrying
        );

        let recovered = super::run_translation_with_slot(
            &slot,
            &preferences,
            "hello".into(),
            "auto".into(),
            vec!["lzh".into()],
            None,
            Some("retry-all-failed".into()),
            Some("edge".into()),
            None,
            nami::model::TranslationLane::All,
            false,
            None,
            |_engine, _targets, _fallback, _text, _source, _deadline| async move {
                Ok(crate::translation::TranslationResult {
                    translations: vec!["安好".into()],
                    errors: vec![None],
                    source_language: "en".into(),
                    detections: Vec::new(),
                })
            },
        )
        .await
        .unwrap();
        match recovered {
            super::TranslationRunOutput::Complete(output) => {
                assert_eq!(output.translations, vec!["安好"]);
            }
            super::TranslationRunOutput::Partial { .. } => {
                panic!("expected completed translation on follow-up retry")
            }
        }
    });
}

#[test]
fn clipboard_use_still_delivers_paste_when_promote_fails() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let write_mutex = tokio::sync::Mutex::new(());
        let write_guard = write_mutex.lock().await;
        let mut delivered = false;
        let mut revealed = false;

        let result = super::finalize_clipboard_use(
            Ok((42_u32, 99_i64, std::time::Instant::now(), None, true)),
            write_guard,
            true,
            || async { Err("storage_unavailable".into()) },
            |(target, version, _, _)| {
                delivered = true;
                assert_eq!(target, 42);
                assert_eq!(version, 99);
                async {
                    Ok(super::OperationResult {
                        status: "dispatched",
                        copy_status: "current",
                        code: None,
                    })
                }
            },
            |_, _| {
                revealed = true;
                async { Ok(()) }
            },
        )
        .await
        .unwrap();

        assert!(delivered);
        assert!(revealed);
        assert_eq!(result.status, "dispatched");
        assert_eq!(result.copy_status, "current");

        // Also verify Err((result_with_current, true)) still reveals failure when promote fails.
        let write_guard = write_mutex.lock().await;
        let mut revealed_err = None;
        let err_result = super::finalize_clipboard_use(
            Err((
                super::OperationResult::failed("target_unavailable", Some(99), 99),
                true,
            )),
            write_guard,
            true,
            || async { Err("storage_unavailable".into()) },
            |_: (u32, i64, std::time::Instant, Option<PinnedPasteSession>)| async {
                unreachable!("deliver must not run on initial error");
            },
            |result, reveal_window| {
                revealed_err = Some((result.code, reveal_window));
                async { Ok(()) }
            },
        )
        .await
        .unwrap();

        assert_eq!(err_result.code, Some("target_unavailable"));
        assert_eq!(revealed_err, Some((Some("target_unavailable"), false)));
    });
}

#[test]
fn clipboard_use_skips_promote_when_promote_on_paste_is_disabled() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let write_mutex = tokio::sync::Mutex::new(());

        // Success path with promote_on_paste = false: delivers paste without promoting.
        let write_guard = write_mutex.lock().await;
        let mut promoted = false;
        let mut delivered = false;
        let ok_result = super::finalize_clipboard_use(
            Ok((7_u32, 100_i64, std::time::Instant::now(), None, true)),
            write_guard,
            false,
            || {
                promoted = true;
                async { Ok(()) }
            },
            |_| {
                delivered = true;
                async {
                    Ok(super::OperationResult {
                        status: "dispatched",
                        copy_status: "current",
                        code: None,
                    })
                }
            },
            |_, _| async { Ok(()) },
        )
        .await
        .unwrap();
        assert!(!promoted);
        assert!(delivered);
        assert_eq!(ok_result.status, "dispatched");

        // Failure path with copy_status == "current" and promote_on_paste = false: does not promote.
        let write_guard = write_mutex.lock().await;
        let mut promoted_on_err = false;
        let err_result = super::finalize_clipboard_use(
            Err((
                super::OperationResult::failed("target_unavailable", Some(100), 100),
                true,
            )),
            write_guard,
            false,
            || {
                promoted_on_err = true;
                async { Ok(()) }
            },
            |_: (u32, i64, std::time::Instant, Option<PinnedPasteSession>)| async {
                unreachable!("deliver must not run on initial error");
            },
            |_, _| async { Ok(()) },
        )
        .await
        .unwrap();
        assert!(!promoted_on_err);
        assert_eq!(err_result.code, Some("target_unavailable"));

        // Success path with promote_on_paste = true: promotes once before delivery.
        let write_guard = write_mutex.lock().await;
        let mut promoted_when_enabled = false;
        let enabled_result = super::finalize_clipboard_use(
            Ok((7_u32, 101_i64, std::time::Instant::now(), None, false)),
            write_guard,
            true,
            || {
                promoted_when_enabled = true;
                async { Ok(()) }
            },
            |_| async {
                Ok(super::OperationResult {
                    status: "dispatched",
                    copy_status: "current",
                    code: None,
                })
            },
            |_, _| async { Ok(()) },
        )
        .await
        .unwrap();
        assert!(promoted_when_enabled);
        assert_eq!(enabled_result.status, "dispatched");
    });
}

#[test]
fn copy_feedback_kind_maps_copy_outcomes() {
    let ok = super::OperationResult {
        status: "dispatched",
        copy_status: "current",
        code: None,
    };
    assert_eq!(super::copy_feedback_kind(&ok), Some("copied"));
    assert_eq!(
        super::copy_feedback_kind(&super::OperationResult::failed("cancelled", None, 0)),
        None
    );
    assert_eq!(
        super::copy_feedback_kind(&super::OperationResult::failed(
            "clipboard_file_missing",
            None,
            0
        )),
        Some("copyFileMissing")
    );
    assert_eq!(
        super::copy_feedback_kind(&super::OperationResult::failed(
            "clipboard_image_missing",
            None,
            0
        )),
        Some("copyImageMissing")
    );
    assert_eq!(
        super::copy_feedback_kind(&super::OperationResult::failed("clipboard_write", None, 0)),
        Some("copyFailed")
    );
}

#[test]
fn recording_types_broadcast_targets_all_webviews() {
    assert_eq!(super::RECORDING_TYPES_TARGETS, crate::ALL_WEBVIEWS);
}

#[test]
fn translation_cancellation_wakes_immediately_via_notify() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let slot = std::sync::Arc::new(crate::TranslationSlot::default());
        let preferences = crate::translation::Preferences::defaults("meta");
        let started = std::sync::Arc::new(tokio::sync::Notify::new());
        let started_for_task = std::sync::Arc::clone(&started);
        let slot_for_task = std::sync::Arc::clone(&slot);

        let task = tokio::spawn(async move {
            super::run_translation_with_slot(
                &slot_for_task,
                &preferences,
                "hello".into(),
                "auto".into(),
                vec!["en".into()],
                None,
                None,
                Some("edge".into()),
                None,
                nami::model::TranslationLane::All,
                false,
                None,
                move |_engine, _targets, _fallback, _text, _source, _deadline| {
                    let started_inner = std::sync::Arc::clone(&started_for_task);
                    async move {
                        started_inner.notify_one();
                        std::future::pending::<
                                Result<crate::translation::TranslationResult, String>,
                            >()
                            .await
                    }
                },
            )
            .await
        });

        started.notified().await;
        tokio::task::yield_now().await;
        assert!(!task.is_finished());

        slot.bump_revision();
        tokio::task::yield_now().await;
        assert!(
            task.is_finished(),
            "cancellation should wake and finish immediately via Notify without waiting for timers"
        );

        let result = task.await.expect("translation task should not panic");
        assert!(matches!(result, Err(ref err) if err == "cancelled"));
    });
}

#[test]
fn settings_section_id_serializes_and_deserializes_in_camel_case() {
    for (variant, wire) in [
        (
            super::SettingsSectionId::ClipboardPasteActions,
            "\"clipboardPasteActions\"",
        ),
        (
            super::SettingsSectionId::ClipboardDisplayPreview,
            "\"clipboardDisplayPreview\"",
        ),
        (
            super::SettingsSectionId::ClipboardWindowSearch,
            "\"clipboardWindowSearch\"",
        ),
        (
            super::SettingsSectionId::StorageRetention,
            "\"storageRetention\"",
        ),
    ] {
        assert_eq!(serde_json::to_string(&variant).unwrap(), wire);
        assert_eq!(
            serde_json::from_str::<super::SettingsSectionId>(wire).unwrap(),
            variant
        );
    }
    for rejected in [
        "\"generalApp\"",
        "\"generalAppearance\"",
        "\"clipboardCapture\"",
        "\"clipboardBehavior\"",
        "\"translationLanguages\"",
        "\"shortcuts\"",
        "\"privacy\"",
        "\"network\"",
    ] {
        assert!(serde_json::from_str::<super::SettingsSectionId>(rejected).is_err());
    }
}

#[test]
fn cleanup_token_validation_requires_64_hex_chars() {
    assert!(super::is_valid_cleanup_token(&"a".repeat(64)));
    assert!(!super::is_valid_cleanup_token("short"));
    assert!(!super::is_valid_cleanup_token(&"g".repeat(64)));
}

#[test]
fn storage_retention_reset_without_token_aborts_atomically_when_eviction_preview_nonzero() {
    let mut db = nami::database::HistoryDatabase::open(std::path::Path::new(":memory:")).unwrap();
    let custom_policy = nami::clipboard::HistoryPolicy {
        limit: 1000,
        max_age_days: None,
        max_storage_mb: None,
    };
    let preview = db
        .records_cleanup_preview_with_media(Some(custom_policy), None)
        .unwrap();
    db.clipboard_cleanup_with_media_info(Some(custom_policy), 0, Some(&preview.token), None)
        .unwrap();
    db.preferences_set_batch(&[("clipboard_clear_on_quit", "true".into())])
        .unwrap();

    // Insert 501 unprotected records so resetting to a tighter limit (500) requires eviction.
    for idx in 0..501 {
        let text = format!("record-{idx}");
        db.clipboard_insert(&nami::clipboard::ClipboardRecord {
            id: format!("id-{idx}"),
            kind: "text".into(),
            text: text.clone(),
            date: "2026-12-06T10:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: nami::clipboard::fingerprint("text", text.as_bytes()),
        })
        .unwrap();
    }

    let mut options = crate::clipboard_preferences::ClipboardOptions::load(&db).unwrap();
    assert_eq!(options.history_policy, custom_policy);
    assert!(!options.clear_on_quit);

    let tighter_policy = nami::clipboard::HistoryPolicy {
        limit: 500,
        max_age_days: None,
        max_storage_mb: None,
    };
    let err = super::reset_storage_retention_to_policy_without_token_db(
        &mut db,
        &mut options,
        tighter_policy,
        None,
    )
    .unwrap_err();
    assert_eq!(err, "clipboard_cleanup_changed");

    // history_policy remains untouched in memory and DB while clear_on_quit stays disabled.
    assert_eq!(options.history_policy, custom_policy);
    assert!(!options.clear_on_quit);
    assert_eq!(db.clipboard_history_policy().unwrap(), custom_policy);
    assert_eq!(
        db.preference("clipboard_clear_on_quit").unwrap().as_deref(),
        Some("true")
    );
    assert_eq!(db.clipboard_unprotected_count().unwrap(), 501);

    // Resetting to the default unlimited policy (limit: 0) succeeds without evicting records.
    super::reset_storage_retention_without_token_db(&mut db, &mut options, None).unwrap();
    assert_eq!(
        options.history_policy,
        nami::clipboard::HistoryPolicy::default()
    );
    assert_eq!(options.history_policy.limit, 0);
    assert_eq!(
        db.clipboard_history_policy().unwrap(),
        nami::clipboard::HistoryPolicy::default()
    );
    assert_eq!(
        db.preference("clipboard_clear_on_quit").unwrap().as_deref(),
        Some("false")
    );
    assert_eq!(db.clipboard_unprotected_count().unwrap(), 501);
}

#[test]
fn translation_session_cache_reuses_targets_swaps_engines_and_respects_clear_and_bounds() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let slot = crate::TranslationSlot::default();
        let preferences = crate::translation::Preferences::defaults("meta");
        let requests =
            std::sync::Arc::new(std::sync::Mutex::new(
                Vec::<(String, String, Vec<String>)>::new(),
            ));

        let run = |engine: &str, source: &str, targets: Vec<&str>, reuse: Option<usize>| {
            let reqs = std::sync::Arc::clone(&requests);
            let slot_ref = &slot;
            let prefs_ref = &preferences;
            let engine_owned = engine.to_string();
            let source_owned = source.to_string();
            let targets_owned: Vec<String> = targets.into_iter().map(str::to_string).collect();
            async move {
                super::run_translation_with_slot(
                    slot_ref,
                    prefs_ref,
                    "Hello world".into(),
                    source_owned,
                    targets_owned,
                    reuse,
                    None,
                    Some(engine_owned),
                    None,
                    nami::model::TranslationLane::All,
                    false,
                    None,
                    move |run_engine, run_targets, _fallback, _text, run_source, _| {
                        reqs.lock().unwrap().push((
                            run_engine.clone(),
                            run_source,
                            run_targets.clone(),
                        ));
                        async move {
                            let translations = run_targets
                                .iter()
                                .map(|target| format!("{run_engine}:{target}"))
                                .collect();
                            let errors = vec![None; run_targets.len()];
                            Ok(crate::translation::TranslationResult {
                                translations,
                                errors,
                                source_language: "en".into(),
                                detections: vec![nami::model::LanguageDetection {
                                    raw_language: "en".into(),
                                    language: "en".into(),
                                    score: Some(0.99),
                                }],
                            })
                        }
                    },
                )
                .await
                .unwrap()
            }
        };

        // 1. Initial run requests both targets.
        let first = run("edge", "auto", vec!["zh-CN", "ja"], None).await;
        let super::TranslationRunOutput::Complete(first_out) = first else {
            panic!("expected complete output");
        };
        assert_eq!(first_out.translations, vec!["edge:zh-CN", "edge:ja"]);
        assert_eq!(requests.lock().unwrap().len(), 1);

        // 2. Single-side switch (ja -> fr) only requests ["fr"] and reuses zh-CN.
        let second = run("edge", "auto", vec!["zh-CN", "fr"], Some(1)).await;
        let super::TranslationRunOutput::Complete(second_out) = second else {
            panic!("expected complete output");
        };
        assert_eq!(second_out.translations, vec!["edge:zh-CN", "edge:fr"]);
        assert_eq!(requests.lock().unwrap().len(), 2);
        assert_eq!(requests.lock().unwrap()[1].2, vec!["fr"]);

        // 3. Switching back to ja hits cache: zero provider calls.
        let back = run("edge", "auto", vec!["zh-CN", "ja"], Some(1)).await;
        let super::TranslationRunOutput::Complete(back_out) = back else {
            panic!("expected complete output");
        };
        assert_eq!(back_out.translations, vec!["edge:zh-CN", "edge:ja"]);
        assert_eq!(requests.lock().unwrap().len(), 2);

        // 4. Swapping primary & secondary hits cache: zero provider calls and slot.completed updates order.
        let swapped = run("edge", "auto", vec!["ja", "zh-CN"], None).await;
        let super::TranslationRunOutput::Complete(swapped_out) = swapped else {
            panic!("expected complete output");
        };
        assert_eq!(swapped_out.translations, vec!["edge:ja", "edge:zh-CN"]);
        assert_eq!(requests.lock().unwrap().len(), 2);
        assert_eq!(
            nami::lock_or_recover(&slot.completed)
                .as_ref()
                .unwrap()
                .translations,
            vec!["edge:ja", "edge:zh-CN"]
        );

        // 5. Explicitly switching source from auto -> detected "en" hits cache: zero provider calls.
        let concrete = run("edge", "en", vec!["ja", "zh-CN"], None).await;
        let super::TranslationRunOutput::Complete(concrete_out) = concrete else {
            panic!("expected complete output");
        };
        assert_eq!(concrete_out.translations, vec!["edge:ja", "edge:zh-CN"]);
        assert_eq!(requests.lock().unwrap().len(), 2);

        // 6. Switching engine to google requests google; switching back to edge hits cache with zero calls.
        let google = run("google", "auto", vec!["ja", "zh-CN"], None).await;
        let super::TranslationRunOutput::Complete(google_out) = google else {
            panic!("expected complete output");
        };
        assert_eq!(google_out.translations, vec!["google:ja", "google:zh-CN"]);
        assert_eq!(requests.lock().unwrap().len(), 3);
        let edge_again = run("edge", "auto", vec!["ja", "zh-CN"], None).await;
        let super::TranslationRunOutput::Complete(edge_again_out) = edge_again else {
            panic!("expected complete output");
        };
        assert_eq!(edge_again_out.translations, vec!["edge:ja", "edge:zh-CN"]);
        assert_eq!(requests.lock().unwrap().len(), 3);

        // 7. Clearing the slot evicts the session cache completely.
        slot.clear();
        let after_clear = run("edge", "auto", vec!["ja", "zh-CN"], None).await;
        let super::TranslationRunOutput::Complete(_) = after_clear else {
            panic!("expected complete output");
        };
        assert_eq!(requests.lock().unwrap().len(), 4);
    });

    // 8. Verify LRU eviction respects MAX_TRANSLATION_SESSION_CACHE_ENTRIES bound.
    let mut cache = super::TranslationSessionCache::default();
    for idx in 0..(super::MAX_TRANSLATION_SESSION_CACHE_ENTRIES + 5) {
        cache.insert(
            super::TranslationCacheKey {
                engine: "edge".into(),
                requested_source: "auto".into(),
                target: "zh-CN".into(),
                strategy_version: crate::translation::STRATEGY_VERSION,
                table_format: None,
                text: format!("text-{idx}"),
            },
            super::CachedTargetTranslation {
                translated_text: format!("tr-{idx}"),
                actual_engine: "edge".into(),
                resolved_source: "en".into(),
                detections: Vec::new(),
            },
        );
    }
    assert_eq!(
        cache.entries.len(),
        super::MAX_TRANSLATION_SESSION_CACHE_ENTRIES
    );
    assert!(cache
        .get(&super::TranslationCacheKey {
            engine: "edge".into(),
            requested_source: "auto".into(),
            target: "zh-CN".into(),
            strategy_version: crate::translation::STRATEGY_VERSION,
            table_format: None,
            text: "text-0".into(),
        })
        .is_none());
    assert!(cache
        .get(&super::TranslationCacheKey {
            engine: "edge".into(),
            requested_source: "auto".into(),
            target: "zh-CN".into(),
            strategy_version: crate::translation::STRATEGY_VERSION,
            table_format: None,
            text: format!("text-{}", super::MAX_TRANSLATION_SESSION_CACHE_ENTRIES + 4),
        })
        .is_some());

    // 9. Verify byte-cap eviction and oversize skip.
    let mut byte_cache = super::TranslationSessionCache::default();
    let big = "a".repeat(super::MAX_TRANSLATION_SESSION_CACHE_BYTES + 1);
    byte_cache.insert(
        super::TranslationCacheKey {
            engine: "edge".into(),
            requested_source: "auto".into(),
            target: "zh-CN".into(),
            strategy_version: crate::translation::STRATEGY_VERSION,
            table_format: None,
            text: "tiny".into(),
        },
        super::CachedTargetTranslation {
            translated_text: big,
            actual_engine: "edge".into(),
            resolved_source: "en".into(),
            detections: Vec::new(),
        },
    );
    assert_eq!(byte_cache.entries.len(), 0);
    assert_eq!(byte_cache.total_bytes, 0);

    let medium = "b".repeat(400_000);
    for idx in 0..4 {
        byte_cache.insert(
            super::TranslationCacheKey {
                engine: "edge".into(),
                requested_source: "auto".into(),
                target: "zh-CN".into(),
                strategy_version: crate::translation::STRATEGY_VERSION,
                table_format: None,
                text: format!("chunk-{idx}"),
            },
            super::CachedTargetTranslation {
                translated_text: medium.clone(),
                actual_engine: "edge".into(),
                resolved_source: "en".into(),
                detections: Vec::new(),
            },
        );
    }
    assert!(byte_cache.total_bytes <= super::MAX_TRANSLATION_SESSION_CACHE_BYTES);
    assert!(byte_cache.entries.len() <= 2);

    // 10. Verify TTL expiration on get_at and explicit prune_expired_at.
    let mut ttl_cache = super::TranslationSessionCache::default();
    let t0 = std::time::Instant::now();
    let key_a = super::TranslationCacheKey {
        engine: "edge".into(),
        requested_source: "auto".into(),
        target: "zh-CN".into(),
        strategy_version: crate::translation::STRATEGY_VERSION,
        table_format: None,
        text: "hello-ttl".into(),
    };
    let key_b = super::TranslationCacheKey {
        text: "fresh-ttl".into(),
        ..key_a.clone()
    };
    let val = super::CachedTargetTranslation {
        translated_text: "你好".into(),
        actual_engine: "edge".into(),
        resolved_source: "en".into(),
        detections: Vec::new(),
    };
    ttl_cache.insert_at(key_a.clone(), val.clone(), t0);
    let t_mid = t0 + std::time::Duration::from_secs(60);
    ttl_cache.insert_at(key_b.clone(), val, t_mid);
    assert_eq!(ttl_cache.entries.len(), 2);

    let t_after_a = t0 + super::TRANSLATION_SESSION_CACHE_TTL + std::time::Duration::from_secs(1);
    assert!(ttl_cache.get_at(&key_a, t_after_a).is_none());
    assert!(ttl_cache.get_at(&key_b, t_after_a).is_some());
    assert_eq!(ttl_cache.entries.len(), 1);

    let t_after_b =
        t_mid + super::TRANSLATION_SESSION_CACHE_TTL + std::time::Duration::from_secs(1);
    assert_eq!(ttl_cache.prune_expired_at(t_after_b), 1);
    assert_eq!(ttl_cache.entries.len(), 0);
    assert_eq!(ttl_cache.total_bytes, 0);
}

#[test]
fn manual_allow_fallback_false_disables_fallback_and_lanes_stay_isolated() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
            let slot = std::sync::Arc::new(crate::TranslationSlot::default());
            let mut preferences = crate::translation::Preferences::defaults("meta");
            preferences.auto_fallback = true;

            // 1. Explicit allow_fallback = Some(false) must NOT fall back to google even though preferences.auto_fallback is true.
            let called = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let called_ref = std::sync::Arc::clone(&called);
            let manual_err = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Hello".into(),
                "auto".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |run_engine, _targets, _fallback, _text, _source, _| {
                    called_ref.lock().unwrap().push(run_engine);
                    async move { Err("edge_down".into()) }
                },
            )
            .await;
            assert!(matches!(manual_err, Err(ref msg) if msg == "edge_down"));
            assert_eq!(*called.lock().unwrap(), vec!["edge".to_string()]);

            // 2. Auto fallback success caches strictly under actual_engine ("google"), never under failed "edge".
            let fallback_out = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Hello".into(),
                "auto".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(true),
                nami::model::TranslationLane::All,
                false,
                None,
                move |run_engine, _targets, _fallback, _text, _source, _| async move {
                    if run_engine == "edge" {
                        Err("edge_down".into())
                    } else {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["你好".into()],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            let super::TranslationRunOutput::Complete(out) = fallback_out else {
                panic!("expected complete output");
            };
            assert_eq!(out.translation.engine, "google");
            {
                let mut cache = nami::lock_or_recover(&slot.cache);
                assert!(cache
                    .get(&super::TranslationCacheKey {
                        engine: "edge".into(),
                        requested_source: "auto".into(),
                        target: "zh-CN".into(),
                        strategy_version: crate::translation::STRATEGY_VERSION,
                        table_format: None,
                        text: "Hello".into(),
                    })
                    .is_none());
                assert!(cache
                    .get(&super::TranslationCacheKey {
                        engine: "google".into(),
                        requested_source: "auto".into(),
                        target: "zh-CN".into(),
                        strategy_version: crate::translation::STRATEGY_VERSION,
                        table_format: None,
                        text: "Hello".into(),
                    })
                    .is_some());
            }

            // 3. Primary and Secondary lanes run concurrently without cancelling each other.
            let primary_started = std::sync::Arc::new(tokio::sync::Notify::new());
            let release_primary = std::sync::Arc::new(tokio::sync::Notify::new());
            let p_started = std::sync::Arc::clone(&primary_started);
            let p_release = std::sync::Arc::clone(&release_primary);
            let slot_p = std::sync::Arc::clone(&slot);
            let prefs_p = preferences.clone();
            let primary_task = tokio::spawn(async move {
                super::run_translation_with_slot(
                    &slot_p,
                    &prefs_p,
                    "Concurrent".into(),
                    "en".into(),
                    vec!["zh-CN".into()],
                    None,
                    None,
                    Some("edge".into()),
                    Some(false),
                    nami::model::TranslationLane::Primary,
                    false,
                    None,
                    move |_engine, _targets, _fallback, _text, _source, _| {
                        let started = std::sync::Arc::clone(&p_started);
                        let release = std::sync::Arc::clone(&p_release);
                        async move {
                            started.notify_one();
                            release.notified().await;
                            Ok(crate::translation::TranslationResult {
                                translations: vec!["并发".into()],
                                errors: vec![None],
                                source_language: "en".into(),
                                detections: Vec::new(),
                            })
                        }
                    },
                )
                .await
            });

            primary_started.notified().await;
            let secondary_result = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Concurrent".into(),
                "en".into(),
                vec!["ja".into()],
                None,
                None,
                Some("google".into()),
                Some(false),
                nami::model::TranslationLane::Secondary,
                false,
                None,
                move |_engine, _targets, _fallback, _text, _source, _| async move {
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["並行".into()],
                        errors: vec![None],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                },
            )
            .await
            .unwrap();
            assert!(matches!(secondary_result, super::TranslationRunOutput::Complete(out) if out.translations == vec!["並行"]));
            assert!(!primary_task.is_finished());

            release_primary.notify_one();
            let primary_result = primary_task.await.unwrap().unwrap();
            assert!(matches!(primary_result, super::TranslationRunOutput::Complete(out) if out.translations == vec!["并发"]));
        });
}

#[test]
fn manual_retry_skip_cache_bypasses_backend_session_cache() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
            let slot = crate::TranslationSlot::default();
            let preferences = crate::translation::Preferences::defaults("meta");
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

            let calls_ref = std::sync::Arc::clone(&calls);
            let first = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Retry me".into(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |_engine, _targets, _fallback, _text, _source, _| {
                    let count = calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec![format!("译文-{count}")],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            assert!(matches!(first, super::TranslationRunOutput::Complete(out) if out.translations == vec!["译文-1"]));
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

            // Without skip_cache, backend cache hits and provider is not called again.
            let calls_ref = std::sync::Arc::clone(&calls);
            let cached = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Retry me".into(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::Primary,
                false,
                None,
                move |_engine, _targets, _fallback, _text, _source, _| {
                    calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    async move { panic!("should have hit backend session cache") }
                },
            )
            .await
            .unwrap();
            assert!(matches!(cached, super::TranslationRunOutput::Complete(out) if out.translations == vec!["译文-1"]));
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

            // With skip_cache = true (manual Retry), provider is re-invoked and cache refreshes.
            let calls_ref = std::sync::Arc::clone(&calls);
            let retried = super::run_translation_with_slot(
                &slot,
                &preferences,
                "Retry me".into(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::Primary,
                true,
                None,
                move |_engine, _targets, _fallback, _text, _source, _| {
                    let count = calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec![format!("译文-{count}")],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            assert!(matches!(retried, super::TranslationRunOutput::Complete(out) if out.translations == vec!["译文-2"]));
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        });
}

#[test]
fn fallback_cache_lookup_reuses_first_supported_engine_only_when_primary_unsupported() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let slot = crate::TranslationSlot::default();
        let mut preferences = crate::translation::Preferences::defaults("meta");
        preferences.auto_fallback = true;
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));

        // Edge does not support Esperanto ("eo"), so edge -> google fallback runs and caches under "google".
        let calls_ref = std::sync::Arc::clone(&calls);
        let first = super::run_translation_with_slot(
            &slot,
            &preferences,
            "Hello".into(),
            "en".into(),
            vec!["eo".into()],
            None,
            None,
            Some("edge".into()),
            Some(true),
            nami::model::TranslationLane::Primary,
            false,
            None,
            move |run_engine, _targets, _fallback, _text, _source, _| {
                calls_ref.lock().unwrap().push(run_engine);
                async move {
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["Saluton".into()],
                        errors: vec![None],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                }
            },
        )
        .await
        .unwrap();
        let super::TranslationRunOutput::Complete(out) = first else {
            panic!("expected complete output");
        };
        assert_eq!(out.translation.engine, "google");
        assert_eq!(*calls.lock().unwrap(), vec!["google".to_string()]);

        // Subsequent auto-fallback request for ("edge", "en", "eo") hits cached "google" result without re-calling provider.
        let calls_ref = std::sync::Arc::clone(&calls);
        let second = super::run_translation_with_slot(
            &slot,
            &preferences,
            "Hello".into(),
            "en".into(),
            vec!["eo".into()],
            None,
            None,
            Some("edge".into()),
            Some(true),
            nami::model::TranslationLane::Primary,
            false,
            None,
            move |run_engine, _targets, _fallback, _text, _source, _| {
                calls_ref.lock().unwrap().push(run_engine);
                async move { panic!("should have hit fallback cache under google") }
            },
        )
        .await
        .unwrap();
        let super::TranslationRunOutput::Complete(out2) = second else {
            panic!("expected complete output");
        };
        assert_eq!(out2.translations, vec!["Saluton"]);
        assert_eq!(out2.translation.engine, "google");

        // Conversely, when primary ("edge") DOES support ("en" -> "zh-CN"), cached "google" entry must NOT pollute "edge".
        let calls_ref = std::sync::Arc::clone(&calls);
        let _ = super::run_translation_with_slot(
            &slot,
            &preferences,
            "Hello".into(),
            "en".into(),
            vec!["zh-CN".into()],
            None,
            None,
            Some("google".into()),
            Some(false),
            nami::model::TranslationLane::Primary,
            false,
            None,
            move |run_engine, _targets, _fallback, _text, _source, _| {
                calls_ref.lock().unwrap().push(run_engine);
                async move {
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["谷歌你好".into()],
                        errors: vec![None],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                }
            },
        )
        .await
        .unwrap();

        let calls_ref = std::sync::Arc::clone(&calls);
        let edge_out = super::run_translation_with_slot(
            &slot,
            &preferences,
            "Hello".into(),
            "en".into(),
            vec!["zh-CN".into()],
            None,
            None,
            Some("edge".into()),
            Some(true),
            nami::model::TranslationLane::Primary,
            false,
            None,
            move |run_engine, _targets, _fallback, _text, _source, _| {
                calls_ref.lock().unwrap().push(run_engine);
                async move {
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["微软你好".into()],
                        errors: vec![None],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                }
            },
        )
        .await
        .unwrap();
        let super::TranslationRunOutput::Complete(edge_out) = edge_out else {
            panic!("expected complete output");
        };
        assert_eq!(edge_out.translations, vec!["微软你好"]);
        assert_eq!(edge_out.translation.engine, "edge");
    });
}

#[test]
fn table_translation_isolates_cache_pending_completed_and_standalone_scope() {
    assert_eq!(
        super::validate_table_translation_request(
            nami::model::TranslationScope::Standalone,
            None,
            None,
            true,
        )
        .unwrap_err(),
        "invalid_argument"
    );
    assert_eq!(
        super::validate_table_translation_request(
            nami::model::TranslationScope::Clipboard,
            Some(0),
            None,
            true,
        )
        .unwrap_err(),
        "invalid_argument"
    );
    assert_eq!(
        super::validate_table_translation_request(
            nami::model::TranslationScope::Clipboard,
            None,
            Some("retry-1"),
            true,
        )
        .unwrap_err(),
        "invalid_argument"
    );
    assert!(super::validate_table_translation_request(
        nami::model::TranslationScope::Clipboard,
        None,
        None,
        true,
    )
    .is_ok());

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
            let slot = crate::TranslationSlot::default();
            let preferences = crate::translation::Preferences::defaults("meta");
            let same_text = "A,B,C\n1,2,3".to_string();

            // 1. Seed a plain completed translation first, then run a CSV table translation on identical text.
            let plain_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let plain_calls_ref = std::sync::Arc::clone(&plain_calls);
            let plain_out = super::run_translation_with_slot(
                &slot,
                &preferences,
                same_text.clone(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::All,
                false,
                None,
                move |_, _, _, _, _, _| {
                    plain_calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["plain-tr".into()],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            assert!(matches!(plain_out, super::TranslationRunOutput::Complete(out) if out.translations == vec!["plain-tr"]));
            assert!(nami::lock_or_recover(&slot.completed).is_some());

            // Table run must not hit the non-table cache entry and must clear slot.completed on success.
            let csv_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let csv_calls_ref = std::sync::Arc::clone(&csv_calls);
            let csv_out = super::run_translation_with_slot(
                &slot,
                &preferences,
                same_text.clone(),
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::All,
                false,
                Some(crate::translation::TableFormat::Csv),
                move |_, _, _, _, _, _| {
                    csv_calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    async move {
                        Ok(crate::translation::TranslationResult {
                            translations: vec!["csv-tr".into()],
                            errors: vec![None],
                            source_language: "en".into(),
                            detections: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            assert!(matches!(csv_out, super::TranslationRunOutput::Complete(out) if out.translations == vec!["csv-tr"]));
            assert_eq!(csv_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            assert!(nami::lock_or_recover(&slot.completed).is_none());

            // Partial table translation must not populate slot.pending.
            let partial_table = super::run_translation_with_slot(
                &slot,
                &preferences,
                same_text.clone(),
                "en".into(),
                vec!["fr".into(), "ja".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::All,
                false,
                Some(crate::translation::TableFormat::Csv),
                move |_, run_targets, _, _, _, _| async move {
                    assert_eq!(run_targets, vec!["fr".to_string(), "ja".to_string()]);
                    Ok(crate::translation::TranslationResult {
                        translations: vec!["csv-tr-fr".into(), String::new()],
                        errors: vec![None, Some("edge_down".into())],
                        source_language: "en".into(),
                        detections: Vec::new(),
                    })
                },
            )
            .await
            .unwrap();
            assert!(matches!(partial_table, super::TranslationRunOutput::Partial { .. }));
            assert!(nami::lock_or_recover(&slot.pending).is_none());

            // Re-running non-table text still hits plain cache, never the CSV entry.
            let plain_again = super::run_translation_with_slot(
                &slot,
                &preferences,
                same_text,
                "en".into(),
                vec!["zh-CN".into()],
                None,
                None,
                Some("edge".into()),
                Some(false),
                nami::model::TranslationLane::All,
                false,
                None,
                move |_, _, _, _, _, _| async move {
                    panic!("should reuse non-table cache")
                },
            )
            .await
            .unwrap();
            assert!(matches!(plain_again, super::TranslationRunOutput::Complete(out) if out.translations == vec!["plain-tr"]));
            assert_eq!(plain_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        });
}

#[test]
fn detail_fs_semaphore_is_bounded_to_4() {
    let sem = super::detail_fs_semaphore();
    let mut permits = Vec::new();
    for _ in 0..4 {
        permits.push(sem.try_acquire().expect("should acquire up to 4 permits"));
    }
    assert!(
        sem.try_acquire().is_err(),
        "5th concurrent detail FS task must wait for a permit"
    );
    drop(permits);
    assert!(sem.try_acquire().is_ok());
}

#[test]
fn detail_record_request_stale_requires_visible_mismatched_active_detail() {
    let mut state = nami::model::WindowState::default();
    assert!(!super::is_detail_record_request_stale(&state, "rec-1"));

    state.clipboard_visible = true;
    state.clipboard_detail_visible = true;
    // `clipboard_detail_id == None` must remain unaffected for tests.
    assert!(!super::is_detail_record_request_stale(&state, "rec-1"));

    state.clipboard_detail_id = Some("rec-2".into());
    assert!(super::is_detail_record_request_stale(&state, "rec-1"));
    assert!(!super::is_detail_record_request_stale(&state, "rec-2"));

    state.records_editor_open = true;
    assert!(!super::is_detail_record_request_stale(&state, "rec-1"));

    state.records_editor_open = false;
    state.clipboard_detail_visible = false;
    assert!(!super::is_detail_record_request_stale(&state, "rec-1"));
}

#[test]
fn delete_command_id_validation_enforces_bounds() {
    assert_eq!(
        super::validate_delete_record_id(""),
        Err("invalid_argument".into())
    );
    assert!(super::validate_delete_record_id("rec-1").is_ok());
    assert!(super::validate_delete_record_id(&"a".repeat(160)).is_ok());
    assert_eq!(
        super::validate_delete_record_id(&"a".repeat(161)),
        Err("invalid_argument".into())
    );

    assert_eq!(
        super::validate_delete_batch_ids(&[]),
        Err("invalid_argument".into())
    );
    assert!(super::validate_delete_batch_ids(&["rec-1".into()]).is_ok());
    let max_batch: Vec<String> = (0..256).map(|i| format!("rec-{i}")).collect();
    assert!(super::validate_delete_batch_ids(&max_batch).is_ok());
    let oversized_batch: Vec<String> = (0..257).map(|i| format!("rec-{i}")).collect();
    assert_eq!(
        super::validate_delete_batch_ids(&oversized_batch),
        Err("invalid_argument".into())
    );
    assert_eq!(
        super::validate_delete_batch_ids(&["rec-1".into(), String::new()]),
        Err("invalid_argument".into())
    );
    assert_eq!(
        super::validate_delete_batch_ids(&["rec-1".into(), "x".repeat(161)]),
        Err("invalid_argument".into())
    );
}
