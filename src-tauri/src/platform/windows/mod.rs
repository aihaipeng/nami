//! Windows native platform backend (Win32 + WIC).
//!
//! Re-exports not-yet-implemented P1/P2 surfaces from `super::unsupported` while
//! providing native Windows implementations for Phase 1 (P0) capabilities:
//! - Clipboard monitoring (`AddClipboardFormatListener`), sequence numbers, read/write
//! - Foreground target capture, window activation, and `SendInput` auto-paste
//! - Open target (`ShellExecuteW`) and reveal in Explorer (`SHOpenFolderAndSelectItems`)
//! - File & application icon extraction (`SHGetFileInfoW` -> WIC PNG)
//! - Launch at login (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`)
//! - Window sizes persistence (`%LOCALAPPDATA%\com.namipaste.nami\window-sizes.json`)

mod clipboard;
mod drag_drop;
mod dwm;
mod enlarged_preview;
mod imaging;
mod screenshot;
mod selection;
mod settings_drop;
mod small_icon;
mod system;
mod target_and_paste;

// Fallback stubs for macOS-only surfaces not applicable on Windows.
#[allow(unused_imports)]
pub(crate) use super::unsupported::clear_url_cache;
#[allow(unused_imports)]
pub use super::unsupported::{
    full_disk_access, is_main_thread, open_translation_language_settings, release_allocator_memory,
    request_accessibility, request_full_disk_access, request_screen_recording, ManualAccessibility,
};

// Native Windows implementations.
#[allow(unused_imports)]
pub use clipboard::{
    activation_epoch, clipboard_version, prepare_image_paste, probe_clipboard_rich_settle,
    read_clipboard, read_clipboard_filtered, write_clipboard, write_clipboard_preverified,
    write_text, RemainingFiles, RichTextSample,
};
pub(crate) use clipboard::{
    ensure_single_instance_or_activate, install_display_sleep_observer,
    release_single_instance_lock, set_display_dpi_observer, set_frontmost_clipboard_observer,
    set_reopen_observer, set_system_theme_observer,
};
pub(crate) use drag_drop::start_clipboard_drag;
pub(crate) use dwm::{
    activate_window_foreground, apply_floating_window_chrome, apply_settings_window_chrome,
    attach_window_host_subclass, clear_floating_chrome_cache, clear_host_wallpaper_surface,
    clipboard_hidden_by_blur_recently, compute_windows_top_left_origin,
    configure_native_webview_settings, cursor_inside_window_subrect, find_child_webview_hwnd,
    install_memory_pressure_handler, install_webview_process_failed_recovery, is_window_foreground,
    monitor_scale_for_point, note_clipboard_blur_hide, primary_mouse_button_down, reduce_motion,
    resolve_dark_appearance, set_child_stage_bounds_sync, set_host_left_motion,
    set_shortcut_capture_active, set_webview_controller_size, set_webview_low_memory,
    set_webview_visible, set_window_and_child_stage_pos, set_window_frame_atomic,
    should_use_acrylic_backdrop, show_window_no_activate, suspend_webview,
    sync_host_wallpaper_surface, wait_vsync_frame, HostSubclassHooks,
};
pub use dwm::{capture_window_anchor, visible_frame_for_point};
#[allow(unused_imports)]
pub(crate) use enlarged_preview::refresh_enlarged_preview_theme;
#[allow(unused_imports)]
pub use enlarged_preview::{
    close_enlarged_qr, close_enlarged_qr_if_hidden, enlarged_qr_visible, hide_enlarged_qr,
    show_enlarged_image,
};
#[allow(unused_imports)]
pub use imaging::{
    clipboard_image_enlarge_from_bytes, clipboard_image_enlarge_from_path, clipboard_image_preview,
    clipboard_image_preview_encoded_from_path, clipboard_image_preview_from_path,
    clipboard_square_icon_thumb_from_path, enlarged_preview_decode_budget,
    normalize_link_preview_image, transcode_tiff_to_png,
};
pub(crate) use imaging::{
    decode_bytes_to_bgra_for_ocr, decode_path_to_bgra_for_ocr, decode_wallpaper_pair,
    decode_wallpaper_preview, pick_wallpaper_open_path, wic_image_dimensions_from_path,
};
#[allow(unused_imports)]
pub use screenshot::{cancel_interactive_screenshot, capture_interactive_screenshot};
#[allow(unused_imports)]
pub use selection::{
    begin_selection_copy, enable_selection_accessibility, finish_selection_copy,
    read_selection_payload, read_selection_payload_if_changed, resend_selection_copy,
    restore_selection_copy_if_changed, secure_input, selected_text, wait_for_ax_ready,
    CopySnapshot, SelectionRead,
};
pub(crate) use settings_drop::{clear_settings_drop_targets, install_settings_drop_targets};
pub(crate) use small_icon::{
    apply_settings_window_icons, record_applied_tray_icon_size, windows_tray_icon_for_refresh,
    windows_tray_icon_image,
};
#[allow(unused_imports)]
pub use system::{
    accessibility, apply_app_appearance, apply_app_theme, file_icon_data_url,
    file_icon_data_url_for_extension, file_icon_ext_route, file_icon_png_for_extension,
    file_icon_png_with_metadata, launch_at_login_enabled, open_clipboard_target,
    save_clipboard_detail_width, save_clipboard_height, save_history_width,
    save_translation_detail_width, save_translation_height, save_translation_list_width,
    save_translation_width, saved_window_sizes, screen_recording, set_launch_at_login,
};
#[allow(unused_imports)]
pub(crate) use system::{
    application_icon_data_url, application_icon_png, application_presentation, clear_icon_caches,
    defer_on_main, load_excluded_app_candidate_icons, set_excluded_apps_pinned,
    set_main_app_handle, trim_icon_caches_idle,
};
pub use target_and_paste::{
    activate, capture_selection_target, capture_target, paste_keys_down, paste_keys_up,
    target_alive, target_app_info, target_focused, Target,
};
#[allow(unused_imports)]
pub(crate) use target_and_paste::{
    app_is_active, frontmost_is_self, hid_idle_duration, list_excluded_app_candidates,
    pick_excluded_app, target_blocked_by_uipi,
};

/// Returns the capability matrix for a native Windows build.
pub(crate) fn windows_capabilities() -> super::Capabilities {
    super::Capabilities {
        platform: "windows",
        native_history: false,
        native_chrome: false,
        native_material: false,
        enlarged_preview: true,
        global_shortcuts: true,
        selection: true,
        image_ocr: true,
        screenshot_translation: true,
        apple_translation: false,
        clipboard_write: true,
        auto_paste: true,
        clipboard_open_target: true,
        clipboard_drag: true,
        launch_at_login: true,
        menu_bar_toggle: true,
        menu_bar_recent_copy: false,
        ignored_pasteboard_types: false,
        excluded_app_candidates: true,
        accessibility_permission: false,
        screen_recording_permission: false,
        full_disk_access_permission: false,
        auto_updater: crate::updater::configured_updater_pubkey().is_some(),
        primary_modifier: "control",
    }
}
