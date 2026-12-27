use super::*;

#[allow(clippy::too_many_arguments)]
fn geometry(
    mode: StageMode,
    clipboard_extent: f64,
    detail_extent: f64,
    clipboard_width: f64,
    right_width: f64,
    clipboard_visible: bool,
    right_visible: bool,
    detail_side: ClipboardDetailSide,
    resize_pane: NativeResizePane,
) -> StageGeometry {
    StageGeometry {
        mode,
        clipboard_extent,
        detail_extent,
        clipboard_width,
        right_width,
        clipboard_visible,
        right_visible,
        detail_side,
        resize_pane,
    }
}

#[test]
fn clipboard_stage_geometry_remains_independent_of_standalone_translation() {
    let mut state = WindowState::default();
    state.show_clipboard();
    state.open_clipboard_translation("rec-1".into());
    state.summon_standalone_translation();
    let attached = StageGeometry::explicit(
        &state,
        state.clipboard_width,
        state.right_target_width(),
        state.right_target_width(),
    );
    assert!(attached.clipboard_visible && attached.right_visible);
    assert_eq!(
        attached.right_width,
        crate::model::CLIPBOARD_DETAIL_DEFAULT_WIDTH
    );

    state.hide_clipboard();
    let hidden = StageGeometry::explicit(&state, 0.0, 0.0, 0.0);
    assert!(!hidden.clipboard_visible && !hidden.right_visible);
    assert!(state.standalone_translation_visible);
}

#[test]
fn outer_edge_resizes_matching_pane_for_both_right_and_left_detail_sides() {
    // [List | Detail]: dragging list outer edge (left) changes list width, keeping detail fixed.
    let right_list = geometry(
        StageMode::NativeResize,
        360.0,
        700.0,
        360.0,
        700.0,
        true,
        true,
        ClipboardDetailSide::Right,
        NativeResizePane::Clipboard,
    )
    .frames(1_160.0);
    assert_eq!(
        right_list.history,
        StageFrame {
            x: 0.0,
            width: 460.0
        }
    );
    assert_eq!(
        right_list.translation,
        StageFrame {
            x: 460.0,
            width: 700.0
        }
    );

    // [List | Detail]: dragging detail outer edge (right) changes detail width, keeping list fixed.
    let right_detail = geometry(
        StageMode::NativeResize,
        360.0,
        700.0,
        360.0,
        700.0,
        true,
        true,
        ClipboardDetailSide::Right,
        NativeResizePane::Detail,
    )
    .frames(1_260.0);
    assert_eq!(
        right_detail.history,
        StageFrame {
            x: 0.0,
            width: 360.0
        }
    );
    assert_eq!(
        right_detail.translation,
        StageFrame {
            x: 360.0,
            width: 900.0
        }
    );

    // [Detail | List]: dragging detail outer edge (left) changes detail width, keeping list glued right.
    let left_detail = geometry(
        StageMode::NativeResize,
        360.0,
        700.0,
        360.0,
        700.0,
        true,
        true,
        ClipboardDetailSide::Left,
        NativeResizePane::Detail,
    )
    .frames(1_260.0);
    assert_eq!(
        left_detail.translation,
        StageFrame {
            x: 0.0,
            width: 900.0
        }
    );
    assert_eq!(
        left_detail.history,
        StageFrame {
            x: 900.0,
            width: 360.0
        }
    );

    // [Detail | List]: dragging list outer edge (right) changes list width, keeping detail glued left.
    let left_list = geometry(
        StageMode::NativeResize,
        360.0,
        700.0,
        360.0,
        700.0,
        true,
        true,
        ClipboardDetailSide::Left,
        NativeResizePane::Clipboard,
    )
    .frames(1_160.0);
    assert_eq!(
        left_list.translation,
        StageFrame {
            x: 0.0,
            width: 700.0
        }
    );
    assert_eq!(
        left_list.history,
        StageFrame {
            x: 700.0,
            width: 460.0
        }
    );
}

#[test]
fn history_only_live_resize_uses_the_whole_window() {
    let frames = geometry(
        StageMode::NativeResize,
        500.0,
        0.0,
        500.0,
        920.0,
        true,
        false,
        ClipboardDetailSide::Right,
        NativeResizePane::Clipboard,
    )
    .frames(620.0);
    assert_eq!(
        frames.history,
        StageFrame {
            x: 0.0,
            width: 620.0
        }
    );
    assert_eq!(
        frames.translation,
        StageFrame {
            x: 620.0,
            width: 920.0
        }
    );
}

#[test]
fn translation_only_live_resize_keeps_history_offscreen() {
    let frames = geometry(
        StageMode::NativeResize,
        0.0,
        920.0,
        360.0,
        920.0,
        false,
        true,
        ClipboardDetailSide::Right,
        NativeResizePane::Detail,
    )
    .frames(1_080.0);
    assert_eq!(
        frames.history,
        StageFrame {
            x: -360.0,
            width: 360.0
        }
    );
    assert_eq!(
        frames.translation,
        StageFrame {
            x: 0.0,
            width: 1_080.0
        }
    );
}

#[test]
fn explicit_animation_keeps_the_seam_anchored_on_both_right_and_left_sides() {
    for extent in [0.0, 90.0, 180.0, 270.0, 360.0] {
        let frames = geometry(
            StageMode::Explicit,
            extent,
            920.0,
            360.0,
            920.0,
            true,
            true,
            ClipboardDetailSide::Right,
            NativeResizePane::Detail,
        )
        .frames(extent + 920.0);
        assert_eq!(frames.history.x + frames.history.width, extent);
        assert_eq!(frames.translation.x, extent);
        assert_eq!(
            frames.translation.x + frames.translation.width,
            extent + 920.0
        );
    }

    for detail_extent in [0.0, 120.0, 240.0, 360.0, 480.0] {
        let stage = geometry(
            StageMode::Explicit,
            360.0,
            detail_extent,
            360.0,
            480.0,
            true,
            true,
            ClipboardDetailSide::Left,
            NativeResizePane::Detail,
        );
        let frames = stage.frames(360.0 + detail_extent);
        assert_eq!(
            frames.translation.x + frames.translation.width,
            detail_extent
        );
        assert_eq!(frames.history.x, detail_extent);
        assert_eq!(frames.history.width, 360.0);
        assert_eq!(stage.seam(360.0 + detail_extent), detail_extent);
    }
}

#[test]
fn translation_outer_edge_resize_resolves_pane_and_enforces_pane_limits() {
    assert_eq!(
        resolve_translation_resize_pane_for_direction(Some(native_resize::LEFT)),
        Some(TranslationResizePane::List)
    );
    assert_eq!(
        resolve_translation_resize_pane_for_direction(Some(native_resize::RIGHT)),
        Some(TranslationResizePane::Detail)
    );
    assert_eq!(
        resolve_translation_resize_pane_for_direction(Some(0)),
        Some(TranslationResizePane::Detail)
    );

    let mut state = WindowState::default();
    // Default: list 300 + detail 520 = 820.
    assert_eq!(
        standalone_translation_size_limits_for_state(&state),
        (300.0 + 392.0, None, STANDALONE_TRANSLATION_MIN_HEIGHT)
    );

    // Dragging left edge locks detail (520) and bounds total width to [288+520, 520+520].
    state.translation_resizing = true;
    state.translation_resize_pane = TranslationResizePane::List;
    assert_eq!(
        standalone_translation_size_limits_for_state(&state),
        (
            288.0 + 520.0,
            Some(520.0 + 520.0),
            STANDALONE_TRANSLATION_MIN_HEIGHT
        )
    );
    state.resize_translation_size(940.0, 560.0);
    assert_eq!(state.translation_list_width, 420.0);
    assert_eq!(state.translation_detail_width, 520.0);
    assert_eq!(state.translation_width, 940.0);

    // Dragging right edge locks list (420) and bounds min total width to 420+392 with no hard max.
    state.translation_resize_pane = TranslationResizePane::Detail;
    assert_eq!(
        standalone_translation_size_limits_for_state(&state),
        (420.0 + 392.0, None, STANDALONE_TRANSLATION_MIN_HEIGHT)
    );
    state.resize_translation_size(1100.0, 560.0);
    assert_eq!(state.translation_list_width, 420.0);
    assert_eq!(state.translation_detail_width, 680.0);
    assert_eq!(state.translation_width, 1100.0);
}

#[test]
fn theme_surface_gradient_and_ink_colors_match_palette() {
    assert_eq!(
        palette_ink_rgb(false),
        (17.0 / 255.0, 18.0 / 255.0, 20.0 / 255.0)
    );
    assert_eq!(
        palette_ink_rgb(true),
        (244.0 / 255.0, 245.0 / 255.0, 247.0 / 255.0)
    );
    let (light_top, light_bottom) = translation_surface_gradient_rgba(false, false);
    assert_eq!(
        light_top,
        [250.0 / 255.0, 249.0 / 255.0, 247.0 / 255.0, 0.72]
    );
    assert_eq!(
        light_bottom,
        [231.0 / 255.0, 229.0 / 255.0, 224.0 / 255.0, 0.72]
    );
    let (light_top_opaque, light_bottom_opaque) = translation_surface_gradient_rgba(false, true);
    assert_eq!(light_top_opaque[3], 1.0);
    assert_eq!(light_bottom_opaque[3], 1.0);

    let (dark_top, dark_bottom) = translation_surface_gradient_rgba(true, false);
    assert_eq!(dark_top, [17.0 / 255.0, 18.0 / 255.0, 20.0 / 255.0, 0.72]);
    assert_eq!(
        dark_bottom,
        [29.0 / 255.0, 31.0 / 255.0, 36.0 / 255.0, 0.72]
    );
    let (dark_top_opaque, dark_bottom_opaque) = translation_surface_gradient_rgba(true, true);
    assert_eq!(dark_top_opaque[3], 1.0);
    assert_eq!(dark_bottom_opaque[3], 1.0);
}

#[test]
fn should_hide_backdrop_vibrancy_only_when_fully_occluded() {
    assert!(!should_hide_backdrop_vibrancy(false, 0, false));
    assert!(!should_hide_backdrop_vibrancy(false, 72, false));
    assert!(!should_hide_backdrop_vibrancy(false, 99, false));
    assert!(should_hide_backdrop_vibrancy(false, 100, false));
    assert!(should_hide_backdrop_vibrancy(false, 150, false));
    assert!(should_hide_backdrop_vibrancy(false, 0, true));
    assert!(should_hide_backdrop_vibrancy(false, 72, true));
    assert!(should_hide_backdrop_vibrancy(true, 0, false));
    assert!(should_hide_backdrop_vibrancy(true, 45, false));
    assert!(should_hide_backdrop_vibrancy(true, 72, true));
}

#[test]
fn translation_surface_gradient_rgba_respects_opacity_and_reduce_transparency() {
    for (opacity, expected_alpha) in [(0, 0.0), (45, 0.45), (72, 0.72), (100, 1.0)] {
        let (light_top, light_bottom) =
            translation_surface_gradient_rgba_for_opacity(false, false, opacity);
        assert_eq!(light_top[3], expected_alpha);
        assert_eq!(light_bottom[3], expected_alpha);
        let (dark_top, dark_bottom) =
            translation_surface_gradient_rgba_for_opacity(true, false, opacity);
        assert_eq!(dark_top[3], expected_alpha);
        assert_eq!(dark_bottom[3], expected_alpha);
    }
    let (light_top_reduced, light_bottom_reduced) =
        translation_surface_gradient_rgba_for_opacity(false, true, 0);
    assert_eq!(light_top_reduced[3], 1.0);
    assert_eq!(light_bottom_reduced[3], 1.0);
    let (dark_top_reduced, dark_bottom_reduced) =
        translation_surface_gradient_rgba_for_opacity(true, true, 45);
    assert_eq!(dark_top_reduced[3], 1.0);
    assert_eq!(dark_bottom_reduced[3], 1.0);
}

#[test]
fn divider_stroke_and_gradient_match_spec() {
    assert_eq!(divider_alpha(false), 0.22);
    assert_eq!(divider_alpha(true), 0.26);
    assert_eq!(divider_stroke_width(1.0), 1.0);
    assert_eq!(divider_stroke_width(2.0), 1.0);
    assert_eq!(divider_stroke_width(0.0), 1.0);
    assert_eq!(
        DIVIDER_GRADIENT_LOCATIONS.len(),
        DIVIDER_GRADIENT_WEIGHTS.len()
    );
    assert_eq!(DIVIDER_GRADIENT_WEIGHTS[0], 0.0);
    assert_eq!(DIVIDER_GRADIENT_WEIGHTS[4], 1.0);
    assert_eq!(DIVIDER_GRADIENT_LOCATIONS[4], 0.50);
    for index in 0..4 {
        assert_eq!(
            DIVIDER_GRADIENT_WEIGHTS[index],
            DIVIDER_GRADIENT_WEIGHTS[8 - index]
        );
        assert!(
            (DIVIDER_GRADIENT_LOCATIONS[index] + DIVIDER_GRADIENT_LOCATIONS[8 - index] - 1.0).abs()
                < 1e-12
        );
    }
}

#[test]
fn spring_step_coalescer_caps_high_refresh_ticks_until_settled() {
    assert!(should_step_spring_tick(None, 0.004, false));
    // 240Hz (4.17ms) intermediate ticks are skipped so motion caps at 120fps.
    assert!(!should_step_spring_tick(
        Some(0.010),
        0.010 + 1.0 / 240.0,
        false
    ));
    assert!(!should_step_spring_tick(Some(0.010), 0.010 + 0.006, false));
    // 120Hz ProMotion (~8.33ms, including slight VSync jitter) and 60Hz (~16.67ms) ticks advance.
    assert!(should_step_spring_tick(
        Some(0.010),
        0.010 + 1.0 / 120.0,
        false
    ));
    assert!(should_step_spring_tick(Some(0.010), 0.010 + 0.0080, false));
    assert!(should_step_spring_tick(
        Some(0.010),
        0.010 + 1.0 / 60.0,
        false
    ));
    // Final settled frame is never skipped regardless of interval.
    assert!(should_step_spring_tick(Some(0.248), 0.250, true));
}

#[test]
fn panel_layout_snapshot_matches_stage_geometry_and_clamp_spring_preserves_anchor() {
    let mut state = WindowState::default();
    state.show_clipboard();
    state.clipboard_width = 380.0;
    state.clipboard_extent = 380.0;
    state.open_clipboard_translation("rec-1".into());
    state.clipboard_detail_side = ClipboardDetailSide::Left;
    state.right_extent = 240.0;

    let snapshot = PanelLayoutSnapshot::from_window_state(&state);
    assert_eq!(
        snapshot.stage_geometry(None),
        StageGeometry::explicit(
            &state,
            state.clipboard_extent,
            state.right_extent,
            state.right_target_width(),
        )
    );

    let start = PanelFrame {
        left: 200.0,
        clipboard: 380.0,
        right: 0.0,
    };
    let target = PanelFrame {
        left: 200.0 - 480.0,
        clipboard: 380.0,
        right: 480.0,
    };
    let raw_frame = PanelFrame {
        left: -50.0,
        clipboard: 420.0, // exceeds clipboard_width 380
        right: 510.0,     // exceeds right_limit 480
    };
    let raw_speed = PanelFrame {
        left: 10.0,
        clipboard: 20.0,
        right: 30.0,
    };
    let expected_anchor = raw_frame.left + raw_frame.right + raw_frame.clipboard;
    let (clamped, speed, finished) =
        clamp_spring_frame(raw_frame, raw_speed, start, target, true, 380.0);
    assert!(!finished);
    assert_eq!(clamped.clipboard, 380.0);
    assert_eq!(clamped.right, 480.0);
    assert!((clamped.left + clamped.right + clamped.clipboard - expected_anchor).abs() < 1e-9);
    assert_eq!(speed.clipboard, 0.0);
    assert_eq!(speed.right, 0.0);
    assert_eq!(speed.left, 60.0);
}

#[test]
fn quantize_panel_frame_keeps_anchor_exact_and_integral_on_both_sides() {
    let left_detail = quantize_panel_frame(
        PanelFrame {
            left: 559.4,
            clipboard: 360.0,
            right: 480.3,
        },
        true,
    );
    assert_eq!(left_detail.clipboard, 360.0);
    assert_eq!(left_detail.right, 480.0);
    assert_eq!(left_detail.left, 560.0);
    assert_eq!(
        left_detail.left + left_detail.right + left_detail.clipboard,
        1400.0
    );

    let right_detail = quantize_panel_frame(
        PanelFrame {
            left: 100.4,
            clipboard: 359.7,
            right: 240.4,
        },
        false,
    );
    assert_eq!(right_detail.clipboard, 360.0);
    assert_eq!(right_detail.right, 240.0);
    assert_eq!(right_detail.left, 100.0);
    assert_eq!(right_detail.left + right_detail.clipboard, 460.0);
}

#[test]
fn explicit_left_detail_frames_weld_list_to_realized_bounds_width() {
    let frames = geometry(
        StageMode::Explicit,
        360.0,
        240.0,
        360.0,
        480.0,
        true,
        true,
        ClipboardDetailSide::Left,
        NativeResizePane::Detail,
    )
    .frames(601.0);
    assert_eq!(frames.history.x, 241.0);
    assert_eq!(frames.history.x + frames.history.width, 601.0);
    assert_eq!(frames.translation.x + frames.translation.width, 241.0);
}

#[test]
fn smoothstep_y_interpolates_monotonically_and_snaps_when_settled() {
    assert_eq!(smoothstep_y(100.0, 100.2, 0.125), 100.0);
    assert_eq!(smoothstep_y(100.0, 160.0, 0.0), 100.0);
    assert_eq!(smoothstep_y(100.0, 160.0, 0.125), 130.0);
    assert_eq!(smoothstep_y(100.0, 160.0, 0.25), 160.0);
    assert_eq!(smoothstep_y(100.0, 160.0, 0.50), 160.0);
}

#[test]
fn resolve_settings_default_dimensions_fit_and_clamp_to_screen() {
    assert_eq!(resolve_settings_default_width(None), 500.0);
    assert_eq!(resolve_settings_default_width(Some(1440.0)), 500.0);
    assert_eq!(resolve_settings_default_width(Some(540.0)), 500.0);
    assert_eq!(resolve_settings_default_width(Some(520.0)), 480.0);
    assert_eq!(resolve_settings_default_width(Some(460.0)), 460.0);
    assert_eq!(resolve_settings_default_width(Some(f64::NAN)), 500.0);

    assert_eq!(resolve_settings_default_height(None), 840.0);
    assert_eq!(resolve_settings_default_height(Some(1200.0)), 840.0);
    assert_eq!(resolve_settings_default_height(Some(900.0)), 840.0);
    assert_eq!(resolve_settings_default_height(Some(720.0)), 680.0);
    assert_eq!(resolve_settings_default_height(Some(640.0)), 600.0);
    assert_eq!(resolve_settings_default_height(Some(500.0)), 460.0);
    assert_eq!(resolve_settings_default_height(Some(400.0)), 360.0);
    assert_eq!(resolve_settings_default_height(Some(320.0)), 320.0);
    assert_eq!(resolve_settings_default_height(Some(f64::NAN)), 840.0);
}

#[test]
fn deep_sleep_runtime_trim_clears_hidden_screenshot_and_standalone_cache() {
    let state = AppState::default();
    *nami::lock_or_recover(&state.translation_screenshot) =
        Some(crate::selection::ScreenshotSession {
            id: "shot-1".into(),
            revision: 1,
            bytes: std::sync::Arc::new(vec![1u8; 64]),
            ocr_status: "pending",
            ocr_text: None,
            ocr_error: None,
        });
    // While translation window is visible, deep-sleep trim preserves the active screenshot.
    nami::lock_or_recover(&state.windows).standalone_translation_visible = true;
    trim_deep_sleep_runtime_memory(&state);
    assert!(nami::lock_or_recover(&state.translation_screenshot).is_some());

    // While hidden but a screenshot handoff is still in flight, preserve the screenshot buffer.
    nami::lock_or_recover(&state.windows).standalone_translation_visible = false;
    state.screenshot_busy.store(true, Ordering::SeqCst);
    trim_deep_sleep_runtime_memory(&state);
    assert!(nami::lock_or_recover(&state.translation_screenshot).is_some());
    state.screenshot_busy.store(false, Ordering::SeqCst);

    // Once translation window is hidden and idle, deep-sleep trim reclaims the screenshot buffer.
    trim_deep_sleep_runtime_memory(&state);
    assert!(nami::lock_or_recover(&state.translation_screenshot).is_none());
}

#[test]
fn navigation_guard_permits_only_app_origins() {
    assert!(crate::is_allowed_app_navigation(
        &tauri::Url::parse("tauri://localhost/index.html").unwrap()
    ));
    assert!(crate::is_allowed_app_navigation(
        &tauri::Url::parse("about:blank").unwrap()
    ));
    assert!(!crate::is_allowed_app_navigation(
        &tauri::Url::parse("https://example.com").unwrap()
    ));
}

#[test]
fn disabled_webkit_features_do_not_starve_layer_tree_commits() {
    assert!(!DISABLED_WEBKIT_FEATURES.contains(&"AllowMultipleCommitLayerTreePending"));
}

#[test]
fn screen_point_to_window_local_preserves_cursor_offset_across_origins() {
    let cases = [
        (
            NSPoint::new(540.0, 720.0),
            NSRect::new(NSPoint::new(300.0, 200.0), NSSize::new(360.0, 560.0)),
            NSPoint::new(240.0, 520.0),
        ),
        (
            NSPoint::new(-820.0, 140.0),
            NSRect::new(NSPoint::new(-1200.0, -100.0), NSSize::new(420.0, 480.0)),
            NSPoint::new(380.0, 240.0),
        ),
        (
            NSPoint::new(100.5, 250.25),
            NSRect::new(NSPoint::new(100.5, 250.25), NSSize::new(360.0, 560.0)),
            NSPoint::new(0.0, 0.0),
        ),
    ];
    for (screen, frame, expected) in cases {
        let local = screen_point_to_window_local(screen, frame);
        assert!((local.x - expected.x).abs() < 1e-9);
        assert!((local.y - expected.y).abs() < 1e-9);
        assert!((frame.origin.x + local.x - screen.x).abs() < 1e-9);
        assert!((frame.origin.y + local.y - screen.y).abs() < 1e-9);
    }
}

#[test]
fn point_in_rect_checks_bounds_and_rejects_degenerate_or_non_finite_rects() {
    let rect = NSRect::new(NSPoint::new(100.0, 200.0), NSSize::new(360.0, 560.0));
    assert!(point_in_rect(NSPoint::new(100.0, 200.0), rect));
    assert!(point_in_rect(NSPoint::new(460.0, 760.0), rect));
    assert!(point_in_rect(NSPoint::new(280.0, 480.0), rect));
    assert!(!point_in_rect(NSPoint::new(99.9, 480.0), rect));
    assert!(!point_in_rect(NSPoint::new(460.1, 480.0), rect));
    assert!(!point_in_rect(NSPoint::new(280.0, 199.9), rect));
    assert!(!point_in_rect(NSPoint::new(280.0, 760.1), rect));
    assert!(!point_in_rect(NSPoint::new(f64::NAN, 480.0), rect));
    assert!(!point_in_rect(
        NSPoint::new(100.0, 200.0),
        NSRect::new(NSPoint::new(100.0, 200.0), NSSize::new(0.0, 560.0))
    ));
}

#[test]
fn clipboard_presentation_gate_resets_and_preserves_ready_on_warm_hide() {
    let state = AppState::default();
    assert!(!state.clipboard_ready.load(Ordering::SeqCst));
    assert!(!state.clipboard_pending_show.load(Ordering::SeqCst));
    assert!(!state.clipboard_can_present());

    // Visible and not destroying -> can present.
    nami::lock_or_recover(&state.windows).show_clipboard();
    assert!(state.clipboard_can_present());

    // Simulate cold-show pending and ready transition.
    state.clipboard_pending_show.store(true, Ordering::SeqCst);
    let gen1 = state
        .clipboard_show_generation
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    state.clipboard_ready.store(true, Ordering::SeqCst);

    // Warm hide cancels pending show and bumps generation while keeping ready = true.
    state.cancel_clipboard_pending_show();
    assert!(!state.clipboard_pending_show.load(Ordering::SeqCst));
    assert!(state.clipboard_ready.load(Ordering::SeqCst));
    assert!(state.clipboard_show_generation.load(Ordering::SeqCst) > gen1);

    // Destroying blocks presentation even while clipboard_visible is true.
    state.clipboard_destroying.store(true, Ordering::SeqCst);
    assert!(!state.clipboard_can_present());

    // Full reset (destroy / cold recreate) clears ready, pending, and bumps generation.
    let gen2 = state.clipboard_show_generation.load(Ordering::SeqCst);
    state.reset_clipboard_presentation();
    assert!(!state.clipboard_ready.load(Ordering::SeqCst));
    assert!(!state.clipboard_pending_show.load(Ordering::SeqCst));
    assert!(state.clipboard_show_generation.load(Ordering::SeqCst) > gen2);
}

#[test]
fn motion_cursor_lock_and_event_filter_only_target_left_detail_animation() {
    assert!(should_lock_motion_cursor(true, ClipboardDetailSide::Left));
    assert!(!should_lock_motion_cursor(false, ClipboardDetailSide::Left));
    assert!(!should_lock_motion_cursor(true, ClipboardDetailSide::Right));
    assert!(!should_lock_motion_cursor(
        false,
        ClipboardDetailSide::Right
    ));

    assert!(should_swallow_motion_cursor_event(0x1234, 0x1234));
    assert!(!should_swallow_motion_cursor_event(0x1234, 0x5678));
    assert!(!should_swallow_motion_cursor_event(0, 0));
    assert!(!should_swallow_motion_cursor_event(0, 0x1234));
}

#[test]
fn wallpaper_image_frame_clips_left_when_collapsed_and_reveals_full_on_expand() {
    assert_eq!(
        compute_wallpaper_image_frame(380.0, 600.0, 880.0),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(880.0, 600.0))
    );
    assert_eq!(
        compute_wallpaper_image_frame(880.0, 600.0, 880.0),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(880.0, 600.0))
    );
    assert_eq!(
        compute_wallpaper_image_frame(960.0, 600.0, 880.0),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(960.0, 600.0))
    );
    assert_eq!(
        compute_wallpaper_image_frame(500.0, 600.0, 0.0),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(500.0, 600.0))
    );
}

#[test]
fn settings_target_height_fits_content_and_clamps_to_screen_bounds() {
    // Fits fixed tab heights down to SETTINGS_MIN_HEIGHT (320px) and normal tabs verbatim (ceil).
    assert_eq!(resolve_settings_target_height(180.0, Some(900.0)), 320.0);
    assert_eq!(resolve_settings_target_height(499.2, Some(900.0)), 500.0);
    assert_eq!(resolve_settings_target_height(640.0, Some(900.0)), 640.0);
    // Clamps tall tabs to visible_height - SETTINGS_SCREEN_MARGIN (40px).
    assert_eq!(resolve_settings_target_height(920.0, Some(760.0)), 720.0);
    // Invalid desired height falls back to default clamped height.
    assert_eq!(
        resolve_settings_target_height(f64::NAN, Some(900.0)),
        SETTINGS_DEFAULT_HEIGHT
    );
    assert_eq!(resolve_settings_target_height(0.0, Some(700.0)), 660.0);
}

#[test]
fn settings_top_anchored_frame_preserves_top_edge_and_stays_within_visible_screen() {
    let visible = NSRect::new(NSPoint::new(0.0, 40.0), NSSize::new(1440.0, 860.0));
    let current = NSRect::new(NSPoint::new(430.0, 200.0), NSSize::new(580.0, 600.0));
    // Sub-pixel change is ignored.
    assert_eq!(
        compute_top_anchored_frame(current, 600.4, Some(visible)),
        None
    );
    // Shrinking keeps the top edge (y=800) anchored.
    let shrunk = compute_top_anchored_frame(current, 420.0, Some(visible)).unwrap();
    assert_eq!(shrunk.origin.x, 430.0);
    assert_eq!(shrunk.origin.y + shrunk.size.height, 800.0);
    assert_eq!(shrunk.size.height, 420.0);
    // Growing past bottom visible edge shifts upward to stay within vis.origin.y + 8.
    let grown = compute_top_anchored_frame(current, 800.0, Some(visible)).unwrap();
    assert_eq!(grown.origin.y, 48.0);
    assert_eq!(grown.size.height, 800.0);
}

#[test]
fn settings_window_dark_background_matches_css_page_bg_and_height_animation_converges() {
    assert_eq!(
        settings_window_background_rgba(true),
        [22.0 / 255.0, 22.0 / 255.0, 23.0 / 255.0, 1.0]
    );
    assert_eq!(
        settings_window_background_rgba(false),
        [244.0 / 255.0, 244.0 / 255.0, 246.0 / 255.0, 1.0]
    );

    let start = NSRect::new(NSPoint::new(430.0, 200.0), NSSize::new(580.0, 600.0));
    let target = NSRect::new(NSPoint::new(430.0, 400.0), NSSize::new(580.0, 400.0));
    let mut prev_h = start.size.height;
    for elapsed in [0.0, 0.06, 0.12, 0.18] {
        let (frame, finished) = interpolate_settings_frame(start, target, elapsed);
        assert!(!finished || elapsed >= SETTINGS_HEIGHT_ANIM_DURATION);
        assert_eq!(frame.origin.x, 430.0);
        assert_eq!(frame.size.width, 580.0);
        assert_eq!(frame.origin.y + frame.size.height, 800.0);
        assert!(frame.size.height <= prev_h);
        assert!(frame.size.height >= target.size.height);
        prev_h = frame.size.height;
    }
    let (done, finished) = interpolate_settings_frame(start, target, SETTINGS_HEIGHT_ANIM_DURATION);
    assert!(finished);
    assert_eq!(done, target);
}

#[test]
fn settings_initial_height_matches_all_pages_and_aliases() {
    assert_eq!(settings_initial_height_for_page(None), 510.0);
    assert_eq!(settings_initial_height_for_page(Some("general")), 510.0);
    assert_eq!(settings_initial_height_for_page(Some("unknown")), 510.0);
    assert_eq!(settings_initial_height_for_page(Some("appearance")), 741.0);
    assert_eq!(settings_initial_height_for_page(Some("smartViews")), 741.0);
    assert_eq!(settings_initial_height_for_page(Some("clipboard")), 729.0);
    assert_eq!(settings_initial_height_for_page(Some("capture")), 729.0);
    assert_eq!(settings_initial_height_for_page(Some("interaction")), 729.0);
    assert_eq!(settings_initial_height_for_page(Some("ignore")), 504.0);
    assert_eq!(settings_initial_height_for_page(Some("privacy")), 504.0);
    assert_eq!(
        settings_initial_height_for_page(Some("ignoredTypes")),
        504.0
    );
    assert_eq!(
        settings_initial_height_for_page(Some("ignoredRegex")),
        504.0
    );
    assert_eq!(settings_initial_height_for_page(Some("translation")), 513.0);
    assert_eq!(
        settings_initial_height_for_page(Some("translationPage")),
        513.0
    );
    assert_eq!(settings_initial_height_for_page(Some("data")), 460.0);
    assert_eq!(settings_initial_height_for_page(Some("storage")), 460.0);
    assert_eq!(settings_initial_height_for_page(Some("about")), 360.0);
}

#[test]
fn settings_top_pinned_webview_frame_and_mask_support_both_coordinate_modes() {
    assert_eq!(
        top_pinned_webview_autoresizing_mask(false),
        NS_VIEW_WIDTH_SIZABLE | NS_VIEW_MIN_Y_MARGIN
    );
    assert_eq!(
        top_pinned_webview_autoresizing_mask(true),
        NS_VIEW_WIDTH_SIZABLE | NS_VIEW_MAX_Y_MARGIN
    );

    let super_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(580.0, 571.0));
    // Growing (571 -> 832): non-flipped pins top edge at y=571 (origin.y = -261).
    assert_eq!(
        compute_top_pinned_webview_frame(super_bounds, 832.0, false),
        NSRect::new(NSPoint::new(0.0, -261.0), NSSize::new(580.0, 832.0))
    );
    // Shrinking (571 -> 487): non-flipped pins top edge at y=571 (origin.y = 84).
    assert_eq!(
        compute_top_pinned_webview_frame(super_bounds, 487.0, false),
        NSRect::new(NSPoint::new(0.0, 84.0), NSSize::new(580.0, 487.0))
    );
    // Flipped superview pins top edge at origin.y = 0 for both growing and shrinking.
    assert_eq!(
        compute_top_pinned_webview_frame(super_bounds, 832.0, true),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(580.0, 832.0))
    );
    assert_eq!(
        compute_top_pinned_webview_frame(super_bounds, 487.0, true),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(580.0, 487.0))
    );
    // Degenerate height clamps to 1.0.
    assert_eq!(
        compute_top_pinned_webview_frame(super_bounds, 0.0, false),
        NSRect::new(NSPoint::new(0.0, 570.0), NSSize::new(580.0, 1.0))
    );
}

#[test]
fn deferred_detail_reveal_places_full_width_detail_offscreen_on_both_sides() {
    // Right-side deferred reveal: window width is still list-only (360), detail (480) sits at x=360.
    let right_stage = geometry(
        StageMode::Explicit,
        360.0,
        0.0,
        360.0,
        480.0,
        true,
        true,
        ClipboardDetailSide::Right,
        NativeResizePane::Detail,
    );
    let right_frames = right_stage.frames(360.0);
    assert_eq!(
        right_frames.history,
        StageFrame {
            x: 0.0,
            width: 360.0
        }
    );
    assert_eq!(
        right_frames.translation,
        StageFrame {
            x: 360.0,
            width: 480.0
        }
    );

    // Left-side deferred reveal: window width is still list-only (360), detail (480) sits at x=-480.
    let left_stage = geometry(
        StageMode::Explicit,
        360.0,
        0.0,
        360.0,
        480.0,
        true,
        true,
        ClipboardDetailSide::Left,
        NativeResizePane::Detail,
    );
    let left_frames = left_stage.frames(360.0);
    assert_eq!(
        left_frames.history,
        StageFrame {
            x: 0.0,
            width: 360.0
        }
    );
    assert_eq!(
        left_frames.translation,
        StageFrame {
            x: -480.0,
            width: 480.0
        }
    );
}

#[test]
fn app_state_detail_reveal_presentation_cancel_and_reset_lifecycle() {
    let state = AppState::default();
    assert!(!state.clipboard_detail_ready_seen.load(Ordering::SeqCst));
    assert_eq!(
        state
            .clipboard_detail_pending_reveal_rev
            .load(Ordering::SeqCst),
        0
    );
    assert!(!state.cancel_clipboard_detail_pending_reveal());

    state
        .clipboard_detail_ready_seen
        .store(true, Ordering::SeqCst);
    state
        .clipboard_detail_pending_reveal_rev
        .store(5, Ordering::SeqCst);
    // Cancelling clears only the pending revision while preserving warm ready-seen status.
    assert!(state.cancel_clipboard_detail_pending_reveal());
    assert!(!state.cancel_clipboard_detail_pending_reveal());
    assert!(state.clipboard_detail_ready_seen.load(Ordering::SeqCst));

    // Full clipboard presentation reset cascades into detail presentation reset.
    state
        .clipboard_detail_pending_reveal_rev
        .store(9, Ordering::SeqCst);
    state.reset_clipboard_presentation();
    assert!(!state.clipboard_detail_ready_seen.load(Ordering::SeqCst));
    assert_eq!(
        state
            .clipboard_detail_pending_reveal_rev
            .load(Ordering::SeqCst),
        0
    );
}

#[test]
fn stage_geometry_divider_visibility_and_interactivity_gate_deferred_and_closing_states() {
    // Deferred reveal (right_visible = true, window width still list-only): hidden and non-interactive.
    let deferred = geometry(
        StageMode::Explicit,
        360.0,
        0.0,
        360.0,
        480.0,
        true,
        true,
        ClipboardDetailSide::Right,
        NativeResizePane::Detail,
    );
    assert!(!deferred.divider_visible(360.0));
    assert!(!deferred.divider_interactive(360.0));
    // Once window opens past clipboard_extent + 0.5, divider becomes visible and interactive.
    assert!(deferred.divider_visible(362.0));
    assert!(deferred.divider_interactive(362.0));

    // Closing animation (right_visible = false, width still > clipboard_extent): visible during glide, non-interactive.
    let closing = geometry(
        StageMode::Explicit,
        360.0,
        240.0,
        360.0,
        480.0,
        true,
        false,
        ClipboardDetailSide::Left,
        NativeResizePane::Detail,
    );
    assert!(closing.divider_visible(600.0));
    assert!(!closing.divider_interactive(600.0));
    // Once settled at list-only width, divider hides cleanly.
    assert!(!closing.divider_visible(360.0));
    assert!(!closing.divider_interactive(360.0));

    // NativeResize mode follows right_visible directly.
    let resizing = geometry(
        StageMode::NativeResize,
        360.0,
        480.0,
        360.0,
        480.0,
        true,
        true,
        ClipboardDetailSide::Right,
        NativeResizePane::Detail,
    );
    assert!(resizing.divider_visible(360.0));
    assert!(resizing.divider_interactive(360.0));
}
