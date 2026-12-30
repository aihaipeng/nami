use super::{choose_clipboard_target, choose_selection_target, paste_chord, Target};

fn target(pid: i32) -> Target {
    Target {
        pid,
        started: 0.0,
        bundle: 0,
    }
}

#[test]
fn selection_target_falls_back_but_clipboard_target_does_not() {
    assert_eq!(
        choose_selection_target(Some(target(1)), Some(target(2)), || Some(target(3)))
            .map(|target| target.pid),
        Some(1)
    );
    assert_eq!(
        choose_selection_target(None, Some(target(2)), || Some(target(3))).map(|target| target.pid),
        Some(2)
    );
    assert_eq!(
        choose_selection_target(None, None, || Some(target(3))).map(|target| target.pid),
        Some(3)
    );
    assert!(choose_selection_target(None, None, || None).is_none());
    assert!(choose_clipboard_target(None).is_none());
}

#[test]
fn clipboard_exclusion_follows_one_version_across_multiple_activations() {
    let mut focus = super::ClipboardFocus::default();
    let excluded = |bundle: &str| bundle == "excluded";
    focus.observe_bundle(Some("excluded".into()), 20);
    assert!(focus.blocks(21, excluded));
    focus.observe_bundle(Some("other".into()), 21);
    focus.observe_bundle(Some("third".into()), 21);
    assert!(focus.blocks(21, excluded));
    assert!(!focus.blocks(22, excluded));
    focus.observe_bundle(None, 22);
    assert!(!focus.blocks(22, excluded));
}

#[test]
fn clipboard_focus_preserves_source_on_fast_switch_and_never_misattributes_self_copy() {
    let snap = |pid: i32, bundle: &str, is_regular: bool| super::AppSnapshot {
        pid,
        is_regular,
        target: None,
        bundle_id: Some(bundle.into()),
        name: Some(bundle.into()),
        bundle_path: None,
        executable_path: None,
    };
    let self_pid = 999;
    let mut focus = super::ClipboardFocus::default();

    // Active in Chrome at version 10; user copies (version -> 11) and opens Nami before poll.
    focus.observe_snapshot(
        Some(snap(101, "com.google.Chrome", true)),
        10,
        self_pid,
        true,
    );
    focus.observe_snapshot(
        Some(snap(self_pid, nami::APP_BUNDLE_ID, false)),
        11,
        self_pid,
        true,
    );
    assert_eq!(
        focus.resolve(11, self_pid).and_then(|app| app.bundle_id),
        Some("com.google.Chrome".into()),
        "copying in Chrome then opening Nami within the poll interval must attribute Chrome"
    );

    // User is now inside Nami and copies again (version -> 12): must NOT attribute Chrome.
    assert!(focus.resolve(12, self_pid).is_none());

    // User copies in Safari (version 13) then Cmd+Tabs to Terminal before poll.
    focus.observe_snapshot(
        Some(snap(102, "com.apple.Safari", true)),
        12,
        self_pid,
        true,
    );
    focus.observe_snapshot(
        Some(snap(103, "com.apple.Terminal", true)),
        13,
        self_pid,
        true,
    );
    assert_eq!(
        focus.resolve(13, self_pid).and_then(|app| app.bundle_id),
        Some("com.apple.Safari".into()),
        "activation notification observing an already-changed pasteboard attributes departing app"
    );

    // Multiple distinct Regular external apps switching on the same version becomes ambiguous.
    focus.observe_snapshot(Some(snap(104, "com.apple.Notes", true)), 13, self_pid, true);
    assert!(focus.resolve(13, self_pid).is_none());

    // Exclusion still blocks when the departing app is excluded.
    assert!(focus.blocks(13, |id| id == "com.apple.Safari"));
}

#[test]
fn screenshot_accessory_overlay_attributes_underlying_regular_app_and_keeps_exclusion() {
    let snap = |pid: i32, bundle: &str, is_regular: bool| super::AppSnapshot {
        pid,
        is_regular,
        target: None,
        bundle_id: Some(bundle.into()),
        name: Some(bundle.into()),
        bundle_path: None,
        executable_path: None,
    };
    let self_pid = 999;
    let mut focus = super::ClipboardFocus::default();

    // User views Chrome (Regular), opens PixPin (Accessory), screenshots & copies (v=20 -> 21),
    // and PixPin closes back to Chrome.
    focus.observe_snapshot(
        Some(snap(101, "com.google.Chrome", true)),
        20,
        self_pid,
        true,
    );
    focus.observe_snapshot(
        Some(snap(201, "com.depthpicture.PixPin", false)),
        20,
        self_pid,
        true,
    );
    focus.observe_snapshot(
        Some(snap(101, "com.google.Chrome", true)),
        21,
        self_pid,
        true,
    );
    assert_eq!(
        focus.resolve(21, self_pid).and_then(|app| app.bundle_id),
        Some("com.google.Chrome".into()),
        "screenshot tool closing back to Chrome must attribute Chrome, not PixPin"
    );
    // Exclusion must STILL catch PixPin if the user explicitly excluded it.
    assert!(focus.blocks(21, |id| id == "com.depthpicture.PixPin"));

    // User immediately opens Nami on the same version 21 right after PixPin closed back to Chrome.
    focus.observe_snapshot(
        Some(snap(self_pid, nami::APP_BUNDLE_ID, false)),
        21,
        self_pid,
        true,
    );
    assert_eq!(
        focus.resolve(21, self_pid).and_then(|app| app.bundle_id),
        Some("com.google.Chrome".into()),
        "PixPin -> Chrome -> Nami on the same version must still attribute Chrome"
    );

    // User screenshots Safari with PixPin and poll ticks before PixPin dismisses:
    // focus remembers Safari as last_regular and flags PixPin as non-regular so regular_foreground_snapshot wins.
    focus.observe_snapshot(
        Some(snap(102, "com.apple.Safari", true)),
        22,
        self_pid,
        true,
    );
    focus.observe_snapshot(
        Some(snap(201, "com.depthpicture.PixPin", false)),
        22,
        self_pid,
        true,
    );
    let active_overlay = focus
        .resolve(23, self_pid)
        .expect("expected overlay snapshot");
    assert!(!active_overlay.is_regular);
    assert_eq!(
        focus
            .last_regular
            .as_ref()
            .and_then(|app| app.bundle_id.as_deref()),
        Some("com.apple.Safari")
    );

    // Real macOS bundles: screencaptureui is LSUIElement (accessory), Finder is Regular.
    assert!(super::bundle_is_accessory("com.apple.screencaptureui"));
    assert!(!super::bundle_is_accessory("com.apple.finder"));
}

#[test]
fn canonical_app_bundle_climbs_out_of_helpers_but_keeps_standalone_nested_apps() {
    use std::path::Path;
    assert_eq!(
            super::canonical_app_bundle_path(Path::new(
                "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/130/Helpers/Google Chrome Helper (Renderer).app"
            )),
            Some(std::path::PathBuf::from("/Applications/Google Chrome.app"))
        );
    assert_eq!(
        super::canonical_app_bundle_path(Path::new(
            "/Applications/WeChat.app/Contents/MacOS/WeChat"
        )),
        Some(std::path::PathBuf::from("/Applications/WeChat.app"))
    );
    assert_eq!(
        super::canonical_app_bundle_path(Path::new(
            "/Applications/Xcode.app/Contents/Applications/Simulator.app"
        )),
        Some(std::path::PathBuf::from(
            "/Applications/Xcode.app/Contents/Applications/Simulator.app"
        ))
    );
    assert_eq!(
        super::canonical_app_bundle_path(Path::new("/usr/bin/pbcopy")),
        None
    );
}

#[test]
fn finder_icon_renders_valid_40px_png_and_populates_cache() {
    let png = super::application_icon_png("com.apple.finder").expect("expected Finder icon PNG");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let dims = super::super::image_dimensions(&png).expect("expected valid PNG dimensions");
    assert!(
        dims.0 > 0 && dims.0 <= 40 && dims.1 > 0 && dims.1 <= 40,
        "unexpected icon size: {dims:?}"
    );
    let presentation = super::application_presentation("com.apple.finder")
        .expect("expected cached Finder presentation");
    assert!(presentation
        .1
        .as_deref()
        .is_some_and(|url| url.starts_with("data:image/png;base64,")));
    assert!(super::application_icon_png(nami::APP_BUNDLE_ID).is_none());
}

#[test]
fn image_paste_chord_matches_a_physical_command_v() {
    let chord = paste_chord();
    assert_eq!(
        chord.map(|(key, down, _)| (key, down)),
        [(0x37, true), (0x09, true), (0x09, false), (0x37, false)]
    );
    assert!(chord.iter().take(3).all(|(_, _, flags)| *flags == 1 << 20));
    assert_eq!(chord[3].2, 0);
    assert!(chord[..2].iter().all(|(_, down, _)| *down));
    assert!(chord[2..].iter().all(|(_, down, _)| !*down));
}

#[test]
fn missing_directory_reuses_macos_folder_icon() {
    let missing =
        std::env::temp_dir().join(format!("nami-missing-folder-icon-{}", uuid::Uuid::new_v4()));
    let path = missing.to_string_lossy();
    let dir_icon = super::file_icon_data_url(&path, false, true);
    let file_icon = super::file_icon_data_url(&path, false, false);
    assert!(
        dir_icon
            .as_deref()
            .is_some_and(|url| url.starts_with("data:image/png;base64,")),
        "expected PNG data URL for missing folder icon"
    );
    assert_ne!(
        dir_icon, file_icon,
        "missing folder icon must reuse folder icon rather than generic missing file icon"
    );
}

#[test]
fn nami_qr_window_class_registers_cleanly() {
    let win_cls = <super::NamiQrWindow as objc2::ClassType>::class();
    assert!(win_cls.name().to_string_lossy().contains("NamiQrWindow"));
    let view_cls = <super::NamiQrCardView as objc2::ClassType>::class();
    assert!(view_cls.name().to_string_lossy().contains("NamiQrCardView"));
    let stage_cls = <super::NamiPreviewStageView as objc2::ClassType>::class();
    assert!(stage_cls
        .name()
        .to_string_lossy()
        .contains("NamiPreviewStageView"));
}

#[test]
fn enlarged_qr_centers_on_clipboard_window_and_clamps_to_screen() {
    use super::{NSPoint, NSRect, NSSize};
    let visible = NSRect::new(NSPoint::new(0.0, 40.0), NSSize::new(1440.0, 860.0));
    // Centered over a clipboard window positioned on the right side of the screen.
    let anchor = NSRect::new(NSPoint::new(600.0, 200.0), NSSize::new(800.0, 600.0));
    let pos = super::compute_enlarged_qr_origin(Some(anchor), visible, 420.0);
    assert_eq!(pos.x, 790.0);
    assert_eq!(pos.y, 290.0);

    // Clipboard parked near the left/bottom edge clamps cleanly inside visible screen bounds.
    let edge_anchor = NSRect::new(NSPoint::new(-100.0, 0.0), NSSize::new(360.0, 300.0));
    let clamped = super::compute_enlarged_qr_origin(Some(edge_anchor), visible, 420.0);
    assert_eq!(clamped.x, 12.0);
    assert_eq!(clamped.y, 52.0);
}

#[test]
fn enlarged_qr_dismiss_plan_is_reentrant_safe_and_fires_once() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cb = Arc::clone(&calls);
    {
        let mut slot = super::ENLARGED_QR_WINDOW
            .get_or_init(|| std::sync::Mutex::new(None))
            .lock()
            .unwrap();
        *slot = Some(super::EnlargedQrWindowState {
            window_ptr: 0,
            stage_view_ptr: 0,
            scroll_view_ptr: 0,
            doc_view_ptr: 0,
            image_view_ptr: 0,
            surface_ptr: 0,
            visible: true,
            closing_internally: false,
            on_dismiss: Some(Box::new(move |_| {
                calls_cb.fetch_add(1, Ordering::SeqCst);
            })),
        });
        super::ENLARGED_QR_VISIBLE.store(true, Ordering::SeqCst);
    }

    // First call takes the plan and releases the lock before AppKit orderOut: runs.
    let plan = super::take_enlarged_qr_dismiss_plan(true);
    assert!(plan.is_some());
    assert!(!super::enlarged_qr_visible());

    // Simulated synchronous resignKeyWindow re-entry must NOT deadlock and must be a no-op.
    assert!(super::take_enlarged_qr_dismiss_plan(true).is_none());

    super::finish_enlarged_qr_close();
    if let Some(super::EnlargedQrDismissPlan {
        callback: Some(cb), ..
    }) = plan
    {
        cb(false);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Clean up synthetic test slot.
    *super::ENLARGED_QR_WINDOW.get().unwrap().lock().unwrap() = None;
}

#[test]
fn enlarged_image_layout_handles_vector_small_bitmap_and_large_screen_clamping() {
    use super::{NSPoint, NSRect, NSSize};
    let visible = NSRect::new(NSPoint::new(0.0, 40.0), NSSize::new(1440.0, 860.0));

    // 24x24 vector SVG scales crisply up to 360x360 inside 368x368 card.
    let svg = super::compute_enlarged_image_layout(visible, 24.0, 24.0, true);
    assert_eq!(svg.image_frame_in_doc.size, NSSize::new(360.0, 360.0));
    assert_eq!(svg.card_size, NSSize::new(368.0, 368.0));
    assert_eq!(svg.image_frame_in_doc.origin, NSPoint::ZERO);
    assert_eq!(svg.initial_magnification, 1.0);

    // 200x100 rectangular SVG scales min side to 360 -> 720x360.
    let wide_svg = super::compute_enlarged_image_layout(visible, 200.0, 100.0, true);
    assert_eq!(wide_svg.image_frame_in_doc.size, NSSize::new(720.0, 360.0));
    assert_eq!(wide_svg.card_size, NSSize::new(728.0, 368.0));

    // 24x24 small bitmap upscales at most 2x (48x48) centered in 120x120 minimum card.
    let tiny = super::compute_enlarged_image_layout(visible, 24.0, 24.0, false);
    assert_eq!(tiny.image_frame_in_doc.size, NSSize::new(48.0, 48.0));
    assert_eq!(tiny.card_size, NSSize::new(120.0, 120.0));
    assert_eq!(tiny.image_frame_in_doc.origin, NSPoint::new(32.0, 32.0));

    // 120x80 medium bitmap upscales 2x to 240x160 inside 248x168 card.
    let med = super::compute_enlarged_image_layout(visible, 120.0, 80.0, false);
    assert_eq!(med.image_frame_in_doc.size, NSSize::new(240.0, 160.0));
    assert_eq!(med.card_size, NSSize::new(248.0, 168.0));

    // 700x450 bitmap (e.g. 1400x900 @2x Retina) opens at exact 1:1 (no fractional 1.5x blur).
    let norm = super::compute_enlarged_image_layout(visible, 700.0, 450.0, false);
    assert_eq!(norm.image_frame_in_doc.size, NSSize::new(700.0, 450.0));
    assert_eq!(norm.card_size, NSSize::new(708.0, 458.0));
    assert_eq!(norm.initial_magnification, 1.0);
    assert_eq!(norm.min_magnification, 1.0);

    // Tall 600x1800 (1200x3600 @2x) single-axis overflow keeps 1:1 sharpness inside 88% height card.
    let tall = super::compute_enlarged_image_layout(visible, 600.0, 1800.0, false);
    assert_eq!(tall.card_size.width, 608.0);
    assert!(tall.card_size.height <= visible.size.height * 0.88 + 0.5);
    assert_eq!(tall.doc_size, NSSize::new(600.0, 1800.0));
    assert_eq!(tall.image_frame_in_doc.size, NSSize::new(600.0, 1800.0));
    assert_eq!(tall.initial_magnification, 1.0);
    assert!(tall.min_magnification < 0.5);

    // Huge 4000x3000 both-axes overflow fits cleanly within 88% card while keeping full 4000x3000 document.
    let huge = super::compute_enlarged_image_layout(visible, 4000.0, 3000.0, false);
    assert!(huge.card_size.width <= visible.size.width * 0.88 + 0.5);
    assert!(huge.card_size.height <= visible.size.height * 0.88 + 0.5);
    assert!((huge.stage_size.width / huge.stage_size.height - (4.0 / 3.0)).abs() < 0.02);
    assert_eq!(huge.doc_size, NSSize::new(4000.0, 3000.0));
    assert_eq!(huge.initial_magnification, huge.min_magnification);
    assert!(huge.initial_magnification < 0.3);

    // Ultra-wide 2400x120 single-axis overflow clamps card width to 88% (1267) and opens at 1:1.
    let banner = super::compute_enlarged_image_layout(visible, 2400.0, 120.0, false);
    assert_eq!(banner.card_size.width, 1267.0);
    assert_eq!(banner.card_size.height, 128.0);
    assert_eq!(banner.doc_size, NSSize::new(2400.0, 120.0));
    assert_eq!(banner.initial_magnification, 1.0);
    assert!(banner.min_magnification < 0.6);
}

#[test]
fn enlarged_preview_zoom_pan_and_local_click_helpers_behave_as_expected() {
    use super::{NSPoint, NSRect, NSSize};

    // Step magnification: zoom in, clamp at max, zoom out with snap to 1.0 / min_mag, Cmd+1 = 1:1, Cmd+0 = fit.
    assert_eq!(super::compute_step_magnification(1.0, 1, 1.0), 1.25);
    assert_eq!(super::compute_step_magnification(3.5, 1, 1.0), 4.0);
    assert_eq!(super::compute_step_magnification(1.25, -1, 1.0), 1.0);
    assert_eq!(super::compute_step_magnification(2.5, 0, 0.45), 0.45);
    assert_eq!(super::compute_step_magnification(0.45, 2, 0.45), 1.0);
    assert!((super::compute_step_magnification(0.81, 1, 0.45) - 1.0).abs() < 1e-9);

    // Pannable + initial scroll to TOP (non-flipped starts at max_y; flipped starts at 0).
    assert!(!super::is_enlarged_preview_pannable(
        NSSize::new(1000.0, 750.0),
        NSSize::new(998.0, 749.0)
    ));
    assert!(super::is_enlarged_preview_pannable(
        NSSize::new(600.0, 1800.0),
        NSSize::new(600.0, 749.0)
    ));
    assert_eq!(
        super::compute_initial_scroll_origin(
            NSSize::new(600.0, 1800.0),
            NSSize::new(600.0, 749.0),
            false
        ),
        NSPoint::new(0.0, 1051.0)
    );
    assert_eq!(
        super::compute_initial_scroll_origin(
            NSSize::new(600.0, 1800.0),
            NSSize::new(600.0, 749.0),
            true
        ),
        NSPoint::ZERO
    );

    // Pan clamping: non-flipped and flipped views clamp inside [0, doc - visible].
    let non_flipped = super::compute_pan_origin(
        NSPoint::new(100.0, 100.0),
        NSPoint::new(50.0, 50.0),
        2.0,
        NSSize::new(400.0, 300.0),
        NSSize::new(200.0, 150.0),
        false,
    );
    assert_eq!(non_flipped, NSPoint::new(75.0, 75.0));

    let flipped_clamped = super::compute_pan_origin(
        NSPoint::new(190.0, 140.0),
        NSPoint::new(-80.0, 80.0),
        2.0,
        NSSize::new(400.0, 300.0),
        NSSize::new(200.0, 150.0),
        true,
    );
    assert_eq!(flipped_clamped, NSPoint::new(200.0, 150.0));

    // Outside click swallowing only triggers when click is outside preview window & frame.
    let frame = NSRect::new(NSPoint::new(400.0, 300.0), NSSize::new(200.0, 160.0));
    assert!(!super::should_swallow_enlarged_preview_local_click(
        100,
        100,
        NSPoint::new(50.0, 50.0),
        frame
    ));
    assert!(!super::should_swallow_enlarged_preview_local_click(
        200,
        100,
        NSPoint::new(500.0, 380.0),
        frame
    ));
    assert!(super::should_swallow_enlarged_preview_local_click(
        200,
        100,
        NSPoint::new(350.0, 250.0),
        frame
    ));

    // Viewport physical pixel budget scales with active screen backingScaleFactor.
    let mbp14 = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1512.0, 944.0));
    let (vp_w_2x, vp_h_2x) = super::compute_enlarged_viewport_pixels(mbp14, 2.0);
    assert_eq!((vp_w_2x, vp_h_2x), (2646, 1646));
    let fhd = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1920.0, 1055.0));
    let (vp_w_1x, vp_h_1x) = super::compute_enlarged_viewport_pixels(fhd, 1.0);
    assert_eq!((vp_w_1x, vp_h_1x), (1682, 921));
    // Invalid scale falls back to 1.0 safely.
    assert_eq!(
        super::compute_enlarged_viewport_pixels(fhd, f64::NAN),
        (1682, 921)
    );
}

#[test]
fn enlarged_preview_origin_centers_rectangular_card_and_clamps() {
    use super::{NSPoint, NSRect, NSSize};
    let visible = NSRect::new(NSPoint::new(0.0, 40.0), NSSize::new(1440.0, 860.0));
    let anchor = NSRect::new(NSPoint::new(500.0, 200.0), NSSize::new(700.0, 500.0));
    let pos =
        super::compute_enlarged_preview_origin(Some(anchor), visible, NSSize::new(800.0, 400.0));
    assert_eq!(pos, NSPoint::new(450.0, 250.0));

    let edge_anchor = NSRect::new(NSPoint::new(1100.0, 700.0), NSSize::new(400.0, 300.0));
    let clamped = super::compute_enlarged_preview_origin(
        Some(edge_anchor),
        visible,
        NSSize::new(800.0, 400.0),
    );
    assert_eq!(clamped.x, 1440.0 - 800.0 - 12.0);
    assert_eq!(clamped.y, 40.0 + 860.0 - 400.0 - 12.0);
}

#[test]
fn logical_bitmap_dimensions_converts_retina_pixels_to_points() {
    assert_eq!(
        super::logical_bitmap_dimensions(800.0, 600.0, 2.0),
        (400.0, 300.0)
    );
    assert_eq!(
        super::logical_bitmap_dimensions(800.0, 600.0, 1.0),
        (800.0, 600.0)
    );
    assert_eq!(
        super::logical_bitmap_dimensions(800.0, 600.0, 0.0),
        (800.0, 600.0)
    );
    assert_eq!(
        super::logical_bitmap_dimensions(800.0, 600.0, f64::NAN),
        (800.0, 600.0)
    );
}

#[test]
fn excluded_regular_foreground_blocks_accessory_fallback() {
    let make_app = |pid: i32, bundle: &str, is_regular: bool| super::AppSnapshot {
        pid,
        is_regular,
        target: None,
        bundle_id: Some(bundle.into()),
        name: None,
        bundle_path: None,
        executable_path: None,
    };
    let excluded = |bundle: &str| bundle == "com.apple.Passwords";
    let passwords = make_app(200, "com.apple.Passwords", true);
    let safari = make_app(100, "com.apple.Safari", true);

    // Excluded menu bar owner must return Excluded rather than falling through to older Safari.
    assert!(matches!(
        super::resolve_regular_foreground(
            1,
            Some(passwords.clone()),
            Some(safari.clone()),
            &excluded
        ),
        super::RegularForeground::Excluded
    ));

    // When menu bar owner is absent/non-regular, excluded last_regular must also return Excluded.
    assert!(matches!(
        super::resolve_regular_foreground(1, None, Some(passwords), &excluded),
        super::RegularForeground::Excluded
    ));

    // Non-excluded menu bar owner wins over an older excluded last_regular.
    match super::resolve_regular_foreground(
        1,
        Some(safari),
        Some(make_app(200, "com.apple.Passwords", true)),
        &excluded,
    ) {
        super::RegularForeground::Allowed(snap) => {
            assert_eq!(snap.bundle_id.as_deref(), Some("com.apple.Safari"));
        }
        other => panic!("expected Allowed(Safari), got {other:?}"),
    }

    // Self PID is skipped cleanly.
    assert!(matches!(
        super::resolve_regular_foreground(
            1,
            Some(make_app(1, nami::APP_BUNDLE_ID, true)),
            None,
            &excluded
        ),
        super::RegularForeground::Unavailable
    ));
}

#[test]
fn probe_full_disk_access_paths_handles_readable_missing_and_denied_candidates() {
    use std::os::unix::fs::PermissionsExt;

    let temp_dir =
        std::env::temp_dir().join(format!("nami-fda-probe-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let missing = temp_dir.join("missing.db");
    let readable = temp_dir.join("readable.db");
    let denied = temp_dir.join("denied.db");
    std::fs::write(&readable, b"ok").unwrap();
    std::fs::write(&denied, b"secret").unwrap();

    // Readable candidate succeeds immediately.
    assert!(super::probe_full_disk_access_paths(std::slice::from_ref(
        &readable
    )));

    // Missing first candidate falls through to readable fallback.
    assert!(super::probe_full_disk_access_paths(&[
        missing.clone(),
        readable.clone(),
    ]));

    // All missing returns false.
    assert!(!super::probe_full_disk_access_paths(&[missing]));

    // PermissionDenied short-circuits immediately instead of falling through.
    std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o000)).unwrap();
    let is_denied_enforced = matches!(
        std::fs::File::open(&denied),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
    );
    let result = super::probe_full_disk_access_paths(&[denied.clone(), readable]);
    std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o644)).unwrap();
    if is_denied_enforced {
        assert!(!result);
    }

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn permission_request_action_keeps_system_prompt_and_settings_mutually_exclusive() {
    use super::PermissionPromptAction;

    // Already granted never prompts or opens System Settings.
    assert_eq!(
        super::decide_permission_request_action(true, Some(true), false, true),
        PermissionPromptAction::None
    );

    // No TCC entry yet and not yet prompted in this process -> trigger only the native prompt.
    assert_eq!(
        super::decide_permission_request_action(false, Some(true), false, true),
        PermissionPromptAction::PromptSystem
    );
    assert_eq!(
        super::decide_permission_request_action(false, Some(true), false, false),
        PermissionPromptAction::PromptSystem
    );

    // Repeat clicks in the same process always fall through to System Settings even if
    // TCCAccessPreflight still reports unknown (e.g. denied ScreenCapture on macOS 27).
    assert_eq!(
        super::decide_permission_request_action(false, Some(true), true, true),
        PermissionPromptAction::OpenSettings
    );
    assert_eq!(
        super::decide_permission_request_action(false, Some(true), true, false),
        PermissionPromptAction::None
    );

    // Existing TCC entry -> native prompt would be a silent no-op, so open Settings if allowed.
    assert_eq!(
        super::decide_permission_request_action(false, Some(false), false, true),
        PermissionPromptAction::OpenSettings
    );
    assert_eq!(
        super::decide_permission_request_action(false, Some(false), false, false),
        PermissionPromptAction::None
    );

    // Fallback when TCCAccessPreflight is unavailable: prompt once per process, then open Settings.
    assert_eq!(
        super::decide_permission_request_action(false, None, false, true),
        PermissionPromptAction::PromptSystem
    );
    assert_eq!(
        super::decide_permission_request_action(false, None, true, true),
        PermissionPromptAction::OpenSettings
    );
    assert_eq!(
        super::decide_permission_request_action(false, None, true, false),
        PermissionPromptAction::None
    );
}

#[test]
fn privacy_settings_urls_prefer_modern_extension_with_legacy_fallback() {
    let (modern, legacy) = super::privacy_settings_urls("Privacy_ScreenCapture");
    assert_eq!(
        modern,
        "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_ScreenCapture"
    );
    assert_eq!(
        legacy,
        "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
    );
}

#[test]
fn parse_macos_version_and_27_3_accessibility_branch_handle_all_versions() {
    use super::PermissionPromptAction;

    assert_eq!(super::parse_macos_version("13.6.9"), Some((13, 6)));
    assert_eq!(super::parse_macos_version("15.0\n"), Some((15, 0)));
    assert_eq!(super::parse_macos_version("27"), Some((27, 0)));
    assert_eq!(super::parse_macos_version("27.2.1"), Some((27, 2)));
    assert_eq!(super::parse_macos_version("27.3.1"), Some((27, 3)));
    assert_eq!(super::parse_macos_version(""), None);
    assert_eq!(super::parse_macos_version("invalid"), None);

    assert!(!super::macos_version_at_least(Some((27, 2)), 27, 3));
    assert!(super::macos_version_at_least(Some((27, 3)), 27, 3));
    assert!(super::macos_version_at_least(Some((28, 0)), 27, 3));
    assert!(!super::macos_version_at_least(None, 27, 3));

    // macOS 27.2 and earlier still trigger the native consent prompt when no TCC entry exists.
    assert_eq!(
        super::decide_accessibility_request_action(false, Some((27, 2)), Some(true), false),
        PermissionPromptAction::PromptSystem
    );
    // macOS 27.3+ always skips the legacy prompt and navigates directly to System Settings.
    assert_eq!(
        super::decide_accessibility_request_action(false, Some((27, 3)), Some(true), false),
        PermissionPromptAction::OpenSettings
    );
    assert_eq!(
        super::decide_accessibility_request_action(true, Some((27, 3)), Some(true), false),
        PermissionPromptAction::None
    );
}
