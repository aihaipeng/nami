// Ordinary translation/history windows work before OS integrations are implemented.
const UNAVAILABLE: &str = "platform_unavailable";

#[derive(Clone, Copy, Debug)]
pub struct Target;

pub struct CopySnapshot {
    pub version: i64,
    pub initial_text: Option<String>,
    pub initial_has_items: bool,
    #[allow(dead_code)]
    pub degraded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionRead {
    pub version: i64,
    pub text: Option<String>,
    pub has_items: bool,
}

// The portable host keeps the native selection API surface even though it
// never constructs these variants.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualAccessibility {
    Enabled,
    AlreadyEnabled,
    Unsupported,
}

pub fn resend_selection_copy(_: Option<Target>) -> Result<(), &'static str> {
    Err(UNAVAILABLE)
}
pub fn begin_selection_copy(_: Option<Target>) -> Result<CopySnapshot, &'static str> {
    Err(UNAVAILABLE)
}
pub fn read_selection_payload() -> SelectionRead {
    SelectionRead {
        version: -1,
        text: None,
        has_items: false,
    }
}
pub fn finish_selection_copy(
    _: &CopySnapshot,
    _: String,
    _: i64,
) -> Result<(String, i64), &'static str> {
    Err(UNAVAILABLE)
}
pub fn restore_selection_copy_if_changed(
    _: &CopySnapshot,
    _: Option<i64>,
) -> Result<Option<i64>, &'static str> {
    Ok(None)
}

pub fn activation_epoch() -> u64 {
    0
}

pub fn system_prefers_zh() -> bool {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let tag = value.to_ascii_lowercase();
            if tag.starts_with("zh_cn")
                || tag.starts_with("zh-cn")
                || tag.starts_with("zh_sg")
                || tag.starts_with("zh-sg")
                || tag.starts_with("zh_hans")
                || tag.starts_with("zh-hans")
            {
                return true;
            }
            if !tag.is_empty() {
                return false;
            }
        }
    }
    false
}
#[allow(dead_code)]
pub fn is_main_thread() -> bool {
    true
}
#[allow(dead_code)]
pub fn configure_tray_disk_usage(
    _ns_status_item: *mut std::ffi::c_void,
    _item_index: usize,
    _value: &str,
    _min_width: f64,
) -> bool {
    false
}
#[allow(dead_code)]
pub fn cleanup_tray_disk_usage_observer(_ns_status_item: *mut std::ffi::c_void) {}
#[cfg(all(feature = "ui-tests", not(feature = "portable-ui")))]
pub fn test_verify_tray_disk_usage_kvo() -> Result<(), String> {
    Ok(())
}
pub fn capture_target() -> Option<Target> {
    None
}
pub fn capture_selection_target() -> Option<Target> {
    None
}
pub fn target_app_info(_: Target) -> Option<serde_json::Value> {
    None
}
pub fn current_apple_event() -> Option<serde_json::Value> {
    None
}
pub fn saved_window_sizes() -> nami::model::SavedWindowSizes {
    nami::model::SavedWindowSizes::default()
}
pub fn save_history_width(_: f64) {}
pub fn save_clipboard_detail_width(_: f64) {}
#[allow(dead_code)]
pub fn save_clipboard_height(_: f64) {}
#[allow(dead_code)]
pub fn save_translation_width(_: f64) {}
#[allow(dead_code)]
pub fn save_translation_height(_: f64) {}
pub fn accessibility() -> bool {
    false
}
pub fn apply_app_appearance(_mode: nami::model::AppearanceMode) {}
pub fn apply_app_theme(theme: nami::theme::ThemeId) {
    nami::theme::set_active_theme(theme);
}
pub fn window_screen_visible_frame(_window: &tauri::Window) -> Option<super::CopyHudRect> {
    None
}
pub fn show_copy_hud(
    _app: &tauri::AppHandle,
    _label: &'static str,
    _screen_frame: Option<super::CopyHudRect>,
) {
}
#[cfg(feature = "ui-tests")]
#[allow(dead_code)]
pub fn test_copy_hud_snapshot() -> Option<serde_json::Value> {
    None
}
pub fn launch_at_login_enabled() -> bool {
    false
}
pub fn set_launch_at_login(_: bool) -> Result<bool, String> {
    Err(UNAVAILABLE.into())
}
pub fn request_accessibility() -> bool {
    false
}
pub fn selected_text(_: Option<Target>) -> Result<String, &'static str> {
    Err(UNAVAILABLE)
}
pub fn enable_selection_accessibility(_: Target) -> Result<ManualAccessibility, &'static str> {
    Err(UNAVAILABLE)
}
pub fn wait_for_ax_ready(_: Target) -> bool {
    false
}
#[allow(dead_code)]
pub fn secure_input() -> bool {
    false
}
pub fn activate(_: Target) -> bool {
    false
}
pub fn target_alive(_: Target) -> bool {
    false
}
pub fn target_focused(_: Target) -> bool {
    false
}
pub fn clipboard_version() -> i64 {
    0
}
pub fn write_text(_: &str) -> Result<i64, (&'static str, Option<i64>)> {
    Err((UNAVAILABLE, None))
}
pub fn paste_keys_down(_: Target, _: i64) -> Result<(), &'static str> {
    Err(UNAVAILABLE)
}
pub fn paste_keys_up() -> Result<(), &'static str> {
    Err(UNAVAILABLE)
}
#[allow(dead_code)]
pub fn read_clipboard(
    excluded: impl Fn(&str) -> bool,
) -> Result<Option<super::ClipboardCapture>, &'static str> {
    read_clipboard_filtered(
        excluded,
        |_| false,
        nami::clipboard::CaptureSizeLimits::unbounded_strict(),
    )
}
pub fn read_clipboard_filtered(
    _: impl Fn(&str) -> bool,
    _: impl Fn(&str) -> bool,
    _: nami::clipboard::CaptureSizeLimits,
) -> Result<Option<super::ClipboardCapture>, &'static str> {
    Err(UNAVAILABLE)
}
pub fn probe_clipboard_rich_settle(
    _: impl Fn(&str) -> bool,
    _: Option<super::ClipboardRichSettleProbe>,
) -> Result<Option<super::ClipboardRichSettleProbe>, &'static str> {
    Ok(None)
}
pub(crate) fn pick_excluded_app(
    _: &tauri::Window,
    _: bool,
    _: impl FnOnce(Result<Option<crate::clipboard_preferences::ExcludedApp>, String>) + 'static,
) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}
pub fn write_clipboard(_: &super::ClipboardPayload) -> Result<i64, (&'static str, Option<i64>)> {
    Err((UNAVAILABLE, None))
}

pub fn clear_clipboard() -> Result<i64, &'static str> {
    Err(UNAVAILABLE)
}

#[cfg(not(test))]
pub(crate) fn play_clipboard_feedback_sound() {}

pub fn prepare_image_paste(payload: super::ClipboardPayload) -> super::ClipboardPayload {
    payload
}

#[allow(dead_code)]
pub fn enlarged_qr_visible() -> bool {
    false
}

#[allow(dead_code)]
pub fn hide_enlarged_qr() {}

pub fn show_enlarged_image(
    _: &[u8],
    _: super::EnlargedImageOptions,
    _: Option<&tauri::Window>,
    _: impl Fn(bool) + Send + Sync + 'static,
) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}

pub fn close_enlarged_qr() {}

pub fn clipboard_image_preview(_: &[u8], _: u32) -> Result<Vec<u8>, &'static str> {
    Err(UNAVAILABLE)
}

#[allow(dead_code)]
pub fn clipboard_image_preview_encoded_from_path(
    _: &std::path::Path,
    _: u32,
) -> Result<super::EncodedPreviewImage, &'static str> {
    Err(UNAVAILABLE)
}

#[allow(dead_code)]
pub fn clipboard_square_icon_thumb_from_path(
    _: &std::path::Path,
    _: u32,
    _: bool,
) -> Result<super::EncodedPreviewImage, &'static str> {
    Err(UNAVAILABLE)
}

#[allow(dead_code)]
pub fn normalize_link_preview_image(
    _: &[u8],
    _: u32,
    _: Option<u32>,
    _: super::LinkPreviewImageKind,
) -> Result<super::NormalizedPreviewImage, &'static str> {
    Err(UNAVAILABLE)
}

pub fn clipboard_image_enlarge_from_bytes(
    _: &[u8],
    _: u32,
) -> Result<super::DecodedEnlargedImage, &'static str> {
    Err(UNAVAILABLE)
}

#[allow(dead_code)]
pub fn clipboard_image_enlarge_from_path(
    _: &std::path::Path,
    _: u32,
) -> Result<super::DecodedEnlargedImage, &'static str> {
    Err(UNAVAILABLE)
}

pub fn release_allocator_memory() {}

#[allow(dead_code)]
pub(crate) fn trim_icon_caches_idle() {}

#[allow(dead_code)]
pub(crate) fn clear_url_cache() {}

pub(crate) fn application_presentation(_: &str) -> Option<(Option<String>, Option<String>)> {
    None
}

pub(crate) fn application_icon_png(_: &str) -> Option<Vec<u8>> {
    None
}

pub(crate) fn application_icon_data_url(_: &str) -> Option<String> {
    None
}

pub(crate) fn frontmost_is_self() -> bool {
    false
}

pub(crate) fn app_is_active() -> bool {
    false
}

pub(crate) fn has_system_proxy() -> bool {
    false
}

pub(crate) fn defer_on_main(work: impl FnOnce() + Send + 'static) {
    work();
}

pub fn file_icon_data_url(_: &str, _: bool, _: bool) -> Option<String> {
    None
}

pub fn file_icon_data_url_for_extension(_: &str, _: bool) -> Option<String> {
    None
}

pub(crate) fn clear_icon_caches() {}

pub fn open_translation_language_settings() -> Result<(), String> {
    Err("platform_unavailable".into())
}

pub fn open_clipboard_target(_: nami::clipboard::open_target::OpenTarget) -> Result<(), String> {
    Err("platform_unavailable".into())
}

pub(crate) fn pick_backup_save_path(
    _: &tauri::Window,
    _: impl FnOnce(Result<Option<std::path::PathBuf>, String>) + 'static,
) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}

pub(crate) fn pick_backup_open_path(
    _: &tauri::Window,
    _: impl FnOnce(Result<Option<std::path::PathBuf>, String>) + 'static,
) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}

pub fn open_directory(_: &std::path::Path) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}

pub(crate) fn pick_storage_directory(
    _: &tauri::Window,
    _: &std::path::Path,
    _: impl FnOnce(Result<Option<std::path::PathBuf>, String>) + 'static,
) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}

pub fn capture_window_anchor(
    _: nami::model::WindowPositionMode,
) -> Option<nami::model::PlacementAnchor> {
    None
}

pub(crate) fn start_clipboard_drag(
    _: &tauri::Webview,
    _: super::DragItem,
    _: impl FnOnce() + Send + 'static,
    _: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}
