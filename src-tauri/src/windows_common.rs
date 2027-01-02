//! Cross-platform window helpers shared by the macOS native host (`windows.rs`)
//! and the portable / Windows host (`portable_windows.rs`).

use crate::AppState;
#[cfg(any(test, all(target_os = "windows", not(feature = "portable-ui"))))]
use nami::model::ClipboardDetailSide;
#[cfg(any(test, not(feature = "portable-ui")))]
use nami::model::WindowState;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{AppHandle, Manager};

#[cfg(any(test, not(feature = "portable-ui")))]
pub(crate) const DETAIL_READY_WARM_FALLBACK_MS: u64 = 55;
#[cfg(any(test, not(feature = "portable-ui")))]
pub(crate) const DETAIL_READY_COLD_FALLBACK_MS: u64 = 180;

pub(crate) fn next_detail_reveal_revision(current: u64) -> u64 {
    current.wrapping_add(1).max(1)
}

#[cfg(any(test, not(feature = "portable-ui")))]
pub(crate) fn detail_ready_fallback_ms(warm_ready: bool) -> u64 {
    if warm_ready {
        DETAIL_READY_WARM_FALLBACK_MS
    } else {
        DETAIL_READY_COLD_FALLBACK_MS
    }
}

pub(crate) fn consume_pending_detail_reveal(pending: &AtomicU64, revision: u64) -> bool {
    revision != 0
        && pending
            .compare_exchange(revision, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
}

#[cfg(any(test, not(feature = "portable-ui")))]
pub(crate) fn can_resume_deferred_detail_reveal(
    windows: &WindowState,
    revision: u64,
    animating: bool,
) -> bool {
    revision != 0
        && windows.clipboard_visible
        && windows.clipboard_detail_visible
        && windows.detail_reveal_revision == revision
        && windows.right_extent <= 0.5
        && !windows.native_resizing
        && !animating
}

#[cfg(not(feature = "portable-ui"))]
pub(crate) fn spawn_deferred_detail_reveal_fallback<F>(
    app: &AppHandle,
    revision: u64,
    fallback_ms: u64,
    on_timeout: F,
) where
    F: FnOnce(&AppHandle, u64) + Send + 'static,
{
    let timeout_app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(fallback_ms)).await;
        let state = timeout_app.state::<AppState>();
        if !consume_pending_detail_reveal(&state.clipboard_detail_pending_reveal_rev, revision) {
            return;
        }
        let main_app = timeout_app.clone();
        let _ = timeout_app.run_on_main_thread(move || {
            on_timeout(&main_app, revision);
        });
    });
}

/// Computes the physical `(child_x, full_w, h)` for the Windows single full-canvas child
/// WebView2 hosting both the clipboard list and detail pane.
///
/// Invariant: `left_detail` stays aligned with `state.clipboard_detail_side` in BOTH
/// collapsed/deferred (`right_extent == 0`) and expanded states so `.history-clip` sits at the
/// exact right-anchored offset before left-side expand/collapse — eliminating cross-process
/// flex-flip flashes.
#[cfg(any(test, all(target_os = "windows", not(feature = "portable-ui"))))]
pub(crate) fn compute_clipboard_stage_bounds(
    state: &WindowState,
    scale: f64,
    inner_height_phys: i32,
) -> (i32, i32, i32) {
    let list_phys = (state.clipboard_width * scale).round() as i32;
    let full_detail_phys = (state.clipboard_detail_width * scale).round() as i32;
    let full_w_phys = (list_phys + full_detail_phys).max(1);
    let h_phys = inner_height_phys.max(1);
    let detail_open = state.right_visible() || state.right_extent > 0.5;
    let left_detail = state.clipboard_detail_side == ClipboardDetailSide::Left;
    let detail_phys = if detail_open {
        (state.right_extent * scale)
            .round()
            .clamp(0.0, f64::from(full_detail_phys)) as i32
    } else {
        0
    };
    let child_x_phys = if left_detail {
        detail_phys - full_detail_phys
    } else {
        0
    };
    (child_x_phys, full_w_phys, h_phys)
}

pub(crate) fn settings_title(app: &AppHandle) -> &'static str {
    let locale = nami::lock_or_recover(&app.state::<AppState>().locale).clone();
    settings_title_for_locale(&locale)
}

fn settings_title_for_locale(locale: &str) -> &'static str {
    if cfg!(target_os = "windows") {
        let _ = locale;
        "Nami"
    } else if crate::tray_menu::is_zh_locale(locale) {
        "Nami · 设置"
    } else {
        "Nami · Settings"
    }
}

pub(crate) const SETTINGS_DEFAULT_WIDTH: f64 = 500.0;
pub(crate) const SETTINGS_DEFAULT_HEIGHT: f64 = 840.0;
pub(crate) const SETTINGS_MIN_WIDTH: f64 = 460.0;
pub(crate) const SETTINGS_MIN_HEIGHT: f64 = 320.0;
pub(crate) const SETTINGS_SCREEN_MARGIN: f64 = 40.0;

fn resolve_settings_default_dimension(visible: Option<f64>, min: f64, default: f64) -> f64 {
    match visible {
        Some(value) if value.is_finite() && value > 0.0 => {
            (value - SETTINGS_SCREEN_MARGIN).clamp(min, default).floor()
        }
        _ => default,
    }
}

pub(crate) fn resolve_settings_default_width(visible_width: Option<f64>) -> f64 {
    resolve_settings_default_dimension(visible_width, SETTINGS_MIN_WIDTH, SETTINGS_DEFAULT_WIDTH)
}

pub(crate) fn resolve_settings_default_height(visible_height: Option<f64>) -> f64 {
    resolve_settings_default_dimension(visible_height, SETTINGS_MIN_HEIGHT, SETTINGS_DEFAULT_HEIGHT)
}

pub(crate) fn resolve_settings_target_height(desired: f64, visible_height: Option<f64>) -> f64 {
    if !desired.is_finite() || desired <= 0.0 {
        return resolve_settings_default_height(visible_height);
    }
    let max_height = match visible_height {
        Some(value) if value.is_finite() && value > 0.0 => (value - SETTINGS_SCREEN_MARGIN)
            .max(SETTINGS_MIN_HEIGHT)
            .floor(),
        _ => SETTINGS_DEFAULT_HEIGHT,
    };
    desired.ceil().clamp(SETTINGS_MIN_HEIGHT, max_height)
}

pub(crate) fn settings_initial_height_for_page(page: Option<&str>) -> f64 {
    settings_initial_height_for_page_on(page, cfg!(target_os = "windows"))
}

pub(crate) fn settings_initial_height_for_page_on(page: Option<&str>, is_windows: bool) -> f64 {
    if is_windows {
        // Windows uses the native OS titlebar (no 38px virtual `.settings-titlebar`),
        // omits macOS-only System Permissions on General, omits Recent Copy in Menu Bar
        // (-36px on Appearance), and keeps short tabs aligned with their compact Windows heights.
        // Mirrors `WINDOWS_SETTINGS_PAGE_HEIGHTS`.
        match page {
            Some("appearance" | "smartViews") => 667.0,
            Some("clipboard" | "capture" | "interaction") => 654.0,
            Some("ignore" | "privacy" | "ignoredTypes" | "ignoredRegex") => 466.0,
            Some("translation" | "translationPage") => 475.0,
            Some("data" | "storage") => 334.0,
            Some("about") => 322.0,
            _ => 460.0,
        }
    } else {
        match page {
            Some("appearance" | "smartViews") => 741.0,
            Some("clipboard" | "capture" | "interaction") => 692.0,
            Some("ignore" | "privacy" | "ignoredTypes" | "ignoredRegex") => 504.0,
            Some("translation" | "translationPage") => 513.0,
            Some("data" | "storage") => 372.0,
            Some("about") => 360.0,
            _ => 510.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        can_resume_deferred_detail_reveal, compute_clipboard_stage_bounds,
        consume_pending_detail_reveal, detail_ready_fallback_ms, next_detail_reveal_revision,
        resolve_settings_default_height, resolve_settings_default_width,
        resolve_settings_target_height, settings_initial_height_for_page,
        settings_initial_height_for_page_on, settings_title_for_locale,
        DETAIL_READY_COLD_FALLBACK_MS, DETAIL_READY_WARM_FALLBACK_MS, SETTINGS_DEFAULT_HEIGHT,
        SETTINGS_DEFAULT_WIDTH, SETTINGS_MIN_HEIGHT, SETTINGS_MIN_WIDTH,
    };
    use nami::model::{ClipboardDetailSide, WindowState};
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn settings_window_title_uses_plain_nami_on_windows() {
        if cfg!(target_os = "windows") {
            assert_eq!(settings_title_for_locale("en"), "Nami");
            assert_eq!(settings_title_for_locale("zh-CN"), "Nami");
        } else {
            assert_eq!(settings_title_for_locale("en"), "Nami · Settings");
            assert_eq!(settings_title_for_locale("zh-CN"), "Nami · 设置");
        }
    }

    #[test]
    fn settings_initial_height_matches_platform_pages() {
        for (page, expected) in [
            (None, 460.0),
            (Some("general"), 460.0),
            (Some("unknown"), 460.0),
            (Some("appearance"), 667.0),
            (Some("smartViews"), 667.0),
            (Some("clipboard"), 654.0),
            (Some("capture"), 654.0),
            (Some("interaction"), 654.0),
            (Some("ignore"), 466.0),
            (Some("privacy"), 466.0),
            (Some("ignoredTypes"), 466.0),
            (Some("ignoredRegex"), 466.0),
            (Some("translation"), 475.0),
            (Some("translationPage"), 475.0),
            (Some("data"), 334.0),
            (Some("storage"), 334.0),
            (Some("about"), 322.0),
        ] {
            assert_eq!(settings_initial_height_for_page_on(page, true), expected);
        }

        for (page, expected) in [
            (None, 510.0),
            (Some("general"), 510.0),
            (Some("unknown"), 510.0),
            (Some("appearance"), 741.0),
            (Some("smartViews"), 741.0),
            (Some("clipboard"), 692.0),
            (Some("capture"), 692.0),
            (Some("interaction"), 692.0),
            (Some("ignore"), 504.0),
            (Some("privacy"), 504.0),
            (Some("ignoredTypes"), 504.0),
            (Some("ignoredRegex"), 504.0),
            (Some("translation"), 513.0),
            (Some("translationPage"), 513.0),
            (Some("data"), 372.0),
            (Some("storage"), 372.0),
            (Some("about"), 360.0),
        ] {
            assert_eq!(settings_initial_height_for_page_on(page, false), expected);
        }

        assert_eq!(
            settings_initial_height_for_page(Some("clipboard")),
            settings_initial_height_for_page_on(Some("clipboard"), cfg!(target_os = "windows"))
        );
    }

    #[test]
    fn settings_dimension_resolvers_clamp_across_screen_sizes() {
        assert_eq!(resolve_settings_default_width(None), SETTINGS_DEFAULT_WIDTH);
        assert_eq!(resolve_settings_default_width(Some(1440.0)), 500.0);
        assert_eq!(resolve_settings_default_width(Some(520.0)), 480.0);
        assert_eq!(
            resolve_settings_default_width(Some(460.0)),
            SETTINGS_MIN_WIDTH
        );
        assert_eq!(
            resolve_settings_default_width(Some(f64::NAN)),
            SETTINGS_DEFAULT_WIDTH
        );

        assert_eq!(
            resolve_settings_default_height(None),
            SETTINGS_DEFAULT_HEIGHT
        );
        assert_eq!(resolve_settings_default_height(Some(720.0)), 680.0);
        assert_eq!(
            resolve_settings_default_height(Some(320.0)),
            SETTINGS_MIN_HEIGHT
        );

        assert_eq!(
            resolve_settings_target_height(180.0, Some(900.0)),
            SETTINGS_MIN_HEIGHT
        );
        assert_eq!(resolve_settings_target_height(465.2, Some(900.0)), 466.0);
        assert_eq!(resolve_settings_target_height(920.0, Some(760.0)), 720.0);
        assert_eq!(
            resolve_settings_target_height(f64::NAN, Some(900.0)),
            SETTINGS_DEFAULT_HEIGHT
        );
    }

    #[test]
    fn detail_reveal_revision_and_fallback_ms_behave_deterministically() {
        assert_eq!(next_detail_reveal_revision(0), 1);
        assert_eq!(next_detail_reveal_revision(1), 2);
        assert_eq!(next_detail_reveal_revision(u64::MAX), 1);
        assert_eq!(
            detail_ready_fallback_ms(true),
            DETAIL_READY_WARM_FALLBACK_MS
        );
        assert_eq!(
            detail_ready_fallback_ms(false),
            DETAIL_READY_COLD_FALLBACK_MS
        );
    }

    #[test]
    fn consume_pending_detail_reveal_rejects_zero_and_stale_revisions_atomically() {
        let pending = AtomicU64::new(0);
        assert!(!consume_pending_detail_reveal(&pending, 0));
        assert!(!consume_pending_detail_reveal(&pending, 1));

        pending.store(5, Ordering::SeqCst);
        // Zero and stale revisions must not clear a newer pending revision.
        assert!(!consume_pending_detail_reveal(&pending, 0));
        assert!(!consume_pending_detail_reveal(&pending, 4));
        assert!(!consume_pending_detail_reveal(&pending, 6));
        assert_eq!(pending.load(Ordering::SeqCst), 5);

        // Matching revision consumes exactly once (ready vs fallback mutual exclusion).
        assert!(consume_pending_detail_reveal(&pending, 5));
        assert_eq!(pending.load(Ordering::SeqCst), 0);
        assert!(!consume_pending_detail_reveal(&pending, 5));
    }

    #[test]
    fn can_resume_deferred_detail_reveal_checks_all_lifecycle_guards() {
        let mut state = WindowState::default();
        state.show_clipboard();
        state.toggle_clipboard_details();
        state.right_extent = 0.0;
        state.detail_reveal_revision = 7;

        assert!(can_resume_deferred_detail_reveal(&state, 7, false));
        assert!(!can_resume_deferred_detail_reveal(&state, 0, false));
        assert!(!can_resume_deferred_detail_reveal(&state, 6, false));
        assert!(!can_resume_deferred_detail_reveal(&state, 7, true));

        let mut resizing = state.clone();
        resizing.native_resizing = true;
        assert!(!can_resume_deferred_detail_reveal(&resizing, 7, false));

        let mut already_open = state.clone();
        already_open.right_extent = 24.0;
        assert!(!can_resume_deferred_detail_reveal(&already_open, 7, false));

        let mut closed_detail = state.clone();
        closed_detail.clipboard_detail_visible = false;
        assert!(!can_resume_deferred_detail_reveal(&closed_detail, 7, false));

        let mut hidden = state.clone();
        hidden.clipboard_visible = false;
        assert!(!can_resume_deferred_detail_reveal(&hidden, 7, false));
    }

    #[test]
    fn compute_clipboard_stage_bounds_places_deferred_windows_detail_offscreen_on_both_sides() {
        let mut state = WindowState::default();
        state.show_clipboard();
        state.clipboard_width = 360.0;
        state.clipboard_detail_width = 480.0;
        state.toggle_clipboard_details();
        state.right_extent = 0.0;

        // Right-side deferred reveal (1.0x and 1.5x DPI): child_x stays 0, full width = list + detail.
        state.clipboard_detail_side = ClipboardDetailSide::Right;
        assert_eq!(
            compute_clipboard_stage_bounds(&state, 1.0, 600),
            (0, 840, 600)
        );
        assert_eq!(
            compute_clipboard_stage_bounds(&state, 1.5, 900),
            (0, 1260, 900)
        );

        // Left-side deferred reveal: child_x = -full_detail_phys so detail renders offscreen left.
        state.clipboard_detail_side = ClipboardDetailSide::Left;
        assert_eq!(
            compute_clipboard_stage_bounds(&state, 1.0, 600),
            (-480, 840, 600)
        );
        assert_eq!(
            compute_clipboard_stage_bounds(&state, 1.5, 900),
            (-720, 1260, 900)
        );

        // Left-side mid-animation and settled: child_x slides from -full_detail_phys toward 0.
        state.right_extent = 200.0;
        assert_eq!(
            compute_clipboard_stage_bounds(&state, 1.0, 600),
            (-280, 840, 600)
        );
        state.right_extent = 480.0;
        assert_eq!(
            compute_clipboard_stage_bounds(&state, 1.0, 600),
            (0, 840, 600)
        );

        // Collapsed left-side stays anchored at -full_detail_phys (no flex-flip flash).
        state.clipboard_detail_visible = false;
        state.right_extent = 0.0;
        assert_eq!(
            compute_clipboard_stage_bounds(&state, 1.0, 600),
            (-480, 840, 600)
        );
    }
}
