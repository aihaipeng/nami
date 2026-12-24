//! Windows native platform backend (Win32 + WIC).
//!
//! Re-exports not-yet-implemented P1/P2 surfaces from `super::unsupported` while
//! providing native Windows implementations for Phase 1 (P0) capabilities:
//! - Clipboard monitoring (`AddClipboardFormatListener`), sequence numbers, read/write
//! - Foreground target capture, window activation, and `SendInput` auto-paste
//! - Open target (`ShellExecuteW`) and reveal in Explorer (`SHOpenFolderAndSelectItems`)
//! - File & application icon extraction (`SHGetFileInfoW` -> WIC PNG)
//! - Launch at login (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`)
//! - Window sizes persistence (`%LOCALAPPDATA%\dev.local.nami\window-sizes.json`)

mod clipboard;
mod dwm;
mod imaging;
mod system;
mod target_and_paste;

// Fallback stubs for surfaces not yet implemented on Windows (selection,
// screenshot, enlarged preview, drag-out).
#[allow(unused_imports)]
pub use super::unsupported::{
    activation_epoch, apply_app_appearance, apply_app_theme, cancel_interactive_screenshot,
    capture_interactive_screenshot, clipboard_image_enlarge_from_bytes,
    clipboard_image_enlarge_from_path, close_enlarged_qr, close_enlarged_qr_if_hidden,
    enlarged_preview_decode_budget, enlarged_qr_visible, file_icon_ext_route,
    finish_selection_copy, full_disk_access, hide_enlarged_qr, is_main_thread,
    normalize_link_preview_image, open_translation_language_settings, read_selection_payload,
    read_selection_payload_if_changed, release_allocator_memory, request_accessibility,
    request_full_disk_access, request_screen_recording, restore_selection_copy_if_changed,
    screen_recording, secure_input, show_enlarged_image, CopySnapshot, ManualAccessibility,
    SelectionRead,
};
#[allow(unused_imports)]
pub(crate) use super::unsupported::{
    clear_url_cache, defer_on_main, install_display_sleep_observer,
    install_memory_pressure_handler, start_clipboard_drag,
};

// Phase 1 (P0) native Windows implementations.
#[allow(unused_imports)]
pub use clipboard::{
    clipboard_version, prepare_image_paste, probe_clipboard_rich_settle, read_clipboard,
    read_clipboard_filtered, write_clipboard, write_clipboard_preverified, write_text,
    RemainingFiles, RichTextSample,
};
pub(crate) use clipboard::{
    ensure_single_instance_or_activate, set_frontmost_clipboard_observer, set_reopen_observer,
};
pub(crate) use dwm::{
    apply_floating_window_chrome, apply_settings_window_chrome, compute_windows_top_left_origin,
    set_window_frame_atomic, wait_vsync_frame,
};
pub use dwm::{capture_window_anchor, visible_frame_for_point};
#[allow(unused_imports)]
pub use imaging::{
    clipboard_image_preview, clipboard_image_preview_encoded_from_path,
    clipboard_square_icon_thumb_from_path, transcode_tiff_to_png,
};
pub(crate) use imaging::{
    decode_bytes_to_bgra_for_ocr, decode_path_to_bgra_for_ocr, decode_wallpaper_pair,
    decode_wallpaper_preview, pick_wallpaper_open_path, wic_image_dimensions_from_path,
};
#[allow(unused_imports)]
pub use system::{
    accessibility, file_icon_data_url, file_icon_data_url_for_extension,
    file_icon_png_for_extension, file_icon_png_with_metadata, launch_at_login_enabled,
    open_clipboard_target, save_clipboard_detail_width, save_clipboard_height, save_history_width,
    save_translation_detail_width, save_translation_height, save_translation_list_width,
    save_translation_width, saved_window_sizes, set_launch_at_login,
};
#[allow(unused_imports)]
pub(crate) use system::{
    application_icon_data_url, application_icon_png, application_presentation, clear_icon_caches,
    trim_icon_caches_idle,
};
pub use target_and_paste::{
    activate, begin_selection_copy, capture_selection_target, capture_target,
    enable_selection_accessibility, paste_keys_down, paste_keys_up, resend_selection_copy,
    selected_text, target_alive, target_app_info, target_focused, wait_for_ax_ready, Target,
};
#[allow(unused_imports)]
pub(crate) use target_and_paste::{
    app_is_active, frontmost_is_self, hid_idle_duration, pick_excluded_app,
};

/// Returns the capability matrix for a native Windows build.
pub(crate) fn windows_capabilities() -> super::Capabilities {
    super::Capabilities {
        platform: "windows",
        native_history: false,
        native_chrome: false,
        native_material: false,
        global_shortcuts: true,
        selection: false,
        image_ocr: true,
        screenshot_translation: false,
        apple_translation: false,
        clipboard_write: true,
        auto_paste: true,
        clipboard_open_target: true,
        clipboard_drag: false,
        launch_at_login: true,
        menu_bar_toggle: false,
        accessibility_permission: false,
        screen_recording_permission: false,
        full_disk_access_permission: false,
        primary_modifier: "control",
    }
}
