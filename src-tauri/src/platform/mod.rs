#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardPayload {
    Text(String),
    RichText {
        text: String,
        formatting: nami::clipboard::ClipboardTextFormatting,
    },
    Image {
        bytes: Vec<u8>,
        extension: String,
    },
    Files(Vec<String>),
    FilesImage {
        paths: Vec<String>,
        bytes: Vec<u8>,
        extension: String,
        image_fallback: bool,
    },
}

pub struct ClipboardCapture {
    pub version: i64,
    pub payload: ClipboardPayload,
    pub source_app: Option<serde_json::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardRichSettleProbe {
    pub version: i64,
    pub declared_type_count: usize,
    pub has_html: bool,
    pub has_rtf: bool,
    pub incomplete_declared_data: bool,
    pub text_len: Option<usize>,
    pub text_edge_hash: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DragItem {
    Text(String),
    Files {
        paths: Vec<std::path::PathBuf>,
        preview_image: Option<std::path::PathBuf>,
        preview_png: Option<Vec<u8>>,
    },
}

#[cfg_attr(
    any(not(target_os = "macos"), feature = "portable-ui"),
    allow(dead_code)
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnlargedPreviewBackdrop {
    AdaptiveNeutral,
    Checkerboard,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnlargedImageOptions {
    pub natural_width: f64,
    pub natural_height: f64,
    pub vector: bool,
    pub backdrop: EnlargedPreviewBackdrop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedEnlargedImage {
    pub png_bytes: Vec<u8>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub has_transparency: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkPreviewImageKind {
    Favicon,
    Cover,
}

#[cfg_attr(
    any(not(target_os = "macos"), feature = "portable-ui"),
    allow(dead_code)
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedPreviewImage {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedPreviewImage {
    pub bytes: Vec<u8>,
    pub source_max_dim: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CopyHudRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub fn copy_hud_label(locale: &str) -> &'static str {
    if locale == "zh-CN" {
        "已复制到剪贴板"
    } else {
        "Copied to Clipboard"
    }
}

#[cfg_attr(
    any(not(target_os = "macos"), feature = "portable-ui"),
    allow(dead_code)
)]
pub fn compute_copy_hud_origin(
    visible: CopyHudRect,
    hud_width: f64,
    hud_height: f64,
) -> (f64, f64) {
    let margin = 16.0;
    let max_x = (visible.x + visible.width - hud_width - margin).max(visible.x + margin);
    let x =
        (visible.x + ((visible.width - hud_width) * 0.5).round()).clamp(visible.x + margin, max_x);
    let bottom_offset = (visible.height * 0.11).clamp(48.0, 96.0).round();
    let max_y = (visible.y + visible.height - hud_height - margin).max(visible.y + margin);
    let y = (visible.y + bottom_offset).clamp(visible.y + margin, max_y);
    (x, y)
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod clipboard;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use clipboard::*;

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod copy_hud;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use copy_hud::*;

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod macos;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use macos::*;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod selection_copy;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use selection_copy::*;
mod image_metadata;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use image_metadata::image_dimensions_from_path;
pub use image_metadata::{image_dimensions, image_dimensions_from_file, svg_dimensions_from_bytes};
mod ocr;
#[cfg(all(
    feature = "ui-tests",
    target_os = "macos",
    not(feature = "portable-ui")
))]
pub use ocr::synthetic_qr_png;
pub use ocr::{
    detect_image_qr_codes, maybe_run_vision_worker, recognize_image_text, shutdown_vision_worker,
};

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
mod unsupported;
#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub use unsupported::*;

#[cfg(all(not(test), target_os = "macos", not(feature = "portable-ui")))]
pub(crate) use macos::play_clipboard_feedback_sound;

#[cfg(all(not(test), any(not(target_os = "macos"), feature = "portable-ui")))]
pub(crate) use unsupported::play_clipboard_feedback_sound;

#[cfg(test)]
static SOUND_FEEDBACK_PLAYS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn take_sound_feedback_test_count() -> usize {
    SOUND_FEEDBACK_PLAYS.swap(0, std::sync::atomic::Ordering::SeqCst)
}

#[cfg(test)]
pub(crate) fn play_clipboard_feedback_sound() {
    SOUND_FEEDBACK_PLAYS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub platform: &'static str,
    // Native split-pane host; records content is shared React.
    pub native_history: bool,
    pub native_chrome: bool,
    pub native_material: bool,
    pub selection: bool,
    pub image_ocr: bool,
    pub apple_translation: bool,
    pub clipboard_write: bool,
    pub auto_paste: bool,
    pub sound_feedback: bool,
    pub clipboard_open_target: bool,
    pub clipboard_drag: bool,
    pub local_backup: bool,
    pub storage_locations: bool,
    pub launch_at_login: bool,
    pub menu_bar_toggle: bool,
    pub accessibility_permission: bool,
    pub primary_modifier: &'static str,
}

pub fn capabilities() -> Capabilities {
    let macos = cfg!(target_os = "macos");
    let native = macos && !cfg!(feature = "portable-ui");
    Capabilities {
        platform: if macos {
            "macos"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else {
            "other"
        },
        native_history: native,
        native_chrome: native,
        native_material: native,
        selection: native,
        image_ocr: native,
        apple_translation: crate::translation::apple_available(),
        clipboard_write: native,
        auto_paste: native,
        sound_feedback: native,
        clipboard_open_target: native,
        clipboard_drag: native,
        local_backup: native,
        storage_locations: native,
        launch_at_login: native,
        menu_bar_toggle: native,
        accessibility_permission: native,
        primary_modifier: if macos { "meta" } else { "control" },
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_copy_hud_origin, copy_hud_label, CopyHudRect};

    #[test]
    fn copy_hud_label_respects_locale_and_defaults_to_english() {
        assert_eq!(copy_hud_label("en"), "Copied to Clipboard");
        assert_eq!(copy_hud_label("zh-CN"), "已复制到剪贴板");
        assert_eq!(copy_hud_label("system"), "Copied to Clipboard");
        assert_eq!(copy_hud_label("invalid"), "Copied to Clipboard");
    }

    #[test]
    fn copy_hud_origin_centers_near_bottom_and_clamps_small_screens() {
        let standard = CopyHudRect {
            x: 0.0,
            y: 48.0,
            width: 1440.0,
            height: 852.0,
        };
        let (x, y) = compute_copy_hud_origin(standard, 220.0, 46.0);
        assert_eq!(x, 610.0);
        // 852 * 0.11 = 93.72 -> 94.0 above visible.y (48.0)
        assert_eq!(y, 142.0);

        let tiny = CopyHudRect {
            x: 100.0,
            y: 20.0,
            width: 240.0,
            height: 90.0,
        };
        let (cx, cy) = compute_copy_hud_origin(tiny, 220.0, 46.0);
        assert_eq!(cx, 116.0);
        assert_eq!(cy, 48.0);
    }

    #[test]
    fn capabilities_gate_sound_feedback_by_platform_and_portable_feature() {
        let caps = super::capabilities();
        let expected_native = cfg!(target_os = "macos") && !cfg!(feature = "portable-ui");
        assert_eq!(caps.sound_feedback, expected_native);
        assert_eq!(caps.menu_bar_toggle, expected_native);
        assert_eq!(caps.clipboard_write, expected_native);
        #[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
        assert_eq!(super::clear_clipboard(), Err("platform_unavailable"));
    }
}
