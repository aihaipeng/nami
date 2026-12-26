// Ordinary translation/history windows work before OS integrations are implemented.
#![cfg_attr(
    all(target_os = "windows", not(feature = "portable-ui")),
    allow(dead_code)
)]
const UNAVAILABLE: &str = "platform_unavailable";

#[derive(Clone, Copy, Debug)]
pub struct Target;

pub struct CopySnapshot {
    pub version: i64,
    pub initial_text: Option<String>,
    pub initial_has_items: bool,
    pub initial_utf8_fingerprint: Option<(usize, u64)>,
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
pub fn read_selection_payload_if_changed(
    _: i64,
    _: bool,
    _: Option<(usize, u64)>,
) -> Option<SelectionRead> {
    None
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

#[allow(dead_code)]
pub fn is_main_thread() -> bool {
    true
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
pub fn save_translation_list_width(_: f64) {}
#[allow(dead_code)]
pub fn save_translation_detail_width(_: f64) {}
#[allow(dead_code)]
pub fn save_translation_height(_: f64) {}
pub fn accessibility() -> bool {
    false
}
pub fn screen_recording() -> bool {
    false
}
pub fn full_disk_access() -> bool {
    false
}
pub fn apply_app_appearance(_mode: nami::model::AppearanceMode) {}
pub fn apply_app_theme(theme: nami::theme::ThemeId) {
    nami::theme::set_active_theme(theme);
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
pub fn request_screen_recording(_: bool) -> bool {
    false
}
pub fn request_full_disk_access() -> bool {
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
#[allow(dead_code)]
pub(crate) fn hid_idle_duration() -> Option<std::time::Duration> {
    None
}
#[allow(dead_code)]
pub(crate) fn set_frontmost_clipboard_observer(_observer: impl Fn(i64) + Send + Sync + 'static) {}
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
        None,
        None,
    )
}
#[derive(Default)]
pub struct RemainingFiles {}
impl RemainingFiles {
    pub fn pending(&self) -> bool {
        false
    }
    pub fn read_next(
        &mut self,
        _: &mut super::ClipboardCapture,
        _: impl Fn(&str) -> bool,
    ) -> Result<bool, &'static str> {
        Err(UNAVAILABLE)
    }
}
pub struct RichTextSample;
pub fn read_clipboard_filtered(
    _: impl Fn(&str) -> bool,
    _: impl Fn(&str) -> bool,
    _: nami::clipboard::CaptureSizeLimits,
    _: Option<RichTextSample>,
    _: Option<&mut RemainingFiles>,
) -> Result<Option<super::ClipboardCapture>, &'static str> {
    Err(UNAVAILABLE)
}
pub fn probe_clipboard_rich_settle(
    _: impl Fn(&str) -> bool,
    _: impl Fn(&str) -> bool,
    _: Option<super::ClipboardRichSettleProbe>,
    _: &mut Option<RichTextSample>,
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
pub(crate) fn list_excluded_app_candidates(
) -> Vec<crate::clipboard_preferences::ExcludedAppCandidate> {
    Vec::new()
}
pub(crate) fn load_excluded_app_candidate_icons(
    _: &[String],
) -> std::collections::HashMap<String, String> {
    std::collections::HashMap::new()
}
pub(crate) fn set_excluded_apps_pinned(_: &[String], _: bool, _: bool) {}
pub fn write_clipboard(_: &super::ClipboardPayload) -> Result<i64, (&'static str, Option<i64>)> {
    Err((UNAVAILABLE, None))
}

pub fn write_clipboard_preverified(
    _: &super::ClipboardPayload,
) -> Result<i64, (&'static str, Option<i64>)> {
    Err((UNAVAILABLE, None))
}

pub fn prepare_image_paste(payload: super::ClipboardPayload) -> super::ClipboardPayload {
    payload
}

pub fn transcode_tiff_to_png(_bytes: &[u8]) -> Option<Vec<u8>> {
    None
}

#[allow(dead_code)]
pub fn enlarged_qr_visible() -> bool {
    false
}

#[allow(dead_code)]
pub fn hide_enlarged_qr() {}

pub fn show_enlarged_image(
    _: &super::EnlargedImageData,
    _: super::EnlargedImageOptions,
    _: Option<&tauri::Window>,
    _: impl Fn(bool) + Send + Sync + 'static,
) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}

pub fn close_enlarged_qr() {}
#[allow(dead_code)]
pub fn close_enlarged_qr_if_hidden() {}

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

pub fn enlarged_preview_decode_budget(
    _: Option<&tauri::Window>,
    max_edge: u32,
) -> super::EnlargedDecodeBudget {
    super::EnlargedDecodeBudget::edge_only(max_edge)
}

pub fn clipboard_image_enlarge_from_bytes(
    _: &[u8],
    _: super::EnlargedDecodeBudget,
) -> Result<super::DecodedEnlargedImage, &'static str> {
    Err(UNAVAILABLE)
}

#[allow(dead_code)]
pub fn clipboard_image_enlarge_from_path(
    _: &std::path::Path,
    _: super::EnlargedDecodeBudget,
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

pub(crate) fn defer_on_main(work: impl FnOnce() + Send + 'static) {
    work();
}

#[allow(dead_code)]
pub fn file_icon_ext_route(
    _: &str,
    _: bool,
    _: bool,
    _: Option<&std::fs::Metadata>,
) -> Option<Option<String>> {
    None
}

#[allow(dead_code)]
pub fn file_icon_png_with_metadata(
    _: &str,
    _: bool,
    _: bool,
    _: Option<&std::fs::Metadata>,
) -> Option<Vec<u8>> {
    None
}

pub fn file_icon_png_for_extension(_: &str, _: bool) -> Option<Vec<u8>> {
    None
}

#[allow(dead_code)]
pub fn file_icon_data_url(_: &str, _: bool, _: bool) -> Option<String> {
    None
}

#[allow(dead_code)]
pub fn file_icon_data_url_for_extension(_: &str, _: bool) -> Option<String> {
    None
}

pub(crate) fn clear_icon_caches() {}

#[allow(dead_code)]
pub(crate) fn install_memory_pressure_handler(_handler: impl Fn() + Send + Sync + 'static) {}

#[allow(dead_code)]
pub(crate) fn install_display_sleep_observer(
    _on_sleep: impl Fn() + Send + Sync + 'static,
    _on_wake: impl Fn() + Send + Sync + 'static,
) {
}

pub fn open_translation_language_settings() -> Result<(), String> {
    Err("platform_unavailable".into())
}

pub fn open_clipboard_target(_: nami::clipboard::open_target::OpenExecution) -> Result<(), String> {
    Err("platform_unavailable".into())
}

#[allow(dead_code)]
pub(crate) fn pick_wallpaper_open_path(
    _: &tauri::Window,
    _: bool,
    _: impl FnOnce(Result<Option<std::path::PathBuf>, String>) + 'static,
) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}

#[allow(dead_code)]
pub(crate) fn decode_wallpaper_preview(
    _: &std::path::Path,
    _: u32,
    _: f64,
) -> Result<super::DecodedWallpaperPreview, &'static str> {
    Err(UNAVAILABLE)
}

#[allow(dead_code, clippy::too_many_arguments)]
pub(crate) fn decode_wallpaper_pair(
    _: &std::path::Path,
    _: f64,
    _: f64,
    _: f64,
    _: f64,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    _: f64,
    _: f64,
) -> Result<super::DecodedWallpaperPair, &'static str> {
    Err(UNAVAILABLE)
}

#[allow(dead_code)]
pub fn visible_frame_for_point(_: nami::model::ScreenPoint) -> Option<nami::model::ScreenRect> {
    None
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

pub fn cancel_interactive_screenshot() {}

pub fn capture_interactive_screenshot() -> Result<Option<super::CapturedScreenshot>, &'static str> {
    Err(UNAVAILABLE)
}
