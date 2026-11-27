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
    White,
    AdaptiveNeutral,
    Checkerboard,
}

#[cfg_attr(
    any(not(target_os = "macos"), feature = "portable-ui"),
    allow(dead_code)
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnlargedPreviewScaling {
    Nearest,
    Smooth,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnlargedImageOptions {
    pub natural_width: f64,
    pub natural_height: f64,
    pub vector: bool,
    pub backdrop: EnlargedPreviewBackdrop,
    pub scaling: EnlargedPreviewScaling,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedEnlargedImage {
    pub png_bytes: Vec<u8>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub has_transparency: bool,
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod clipboard;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use clipboard::*;

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod macos;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use macos::*;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod selection_copy;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use selection_copy::*;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod speech;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use speech::*;
mod image_metadata;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use image_metadata::image_dimensions_from_path;
pub use image_metadata::{image_dimensions, image_dimensions_from_file};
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
    pub speech: bool,
    pub clipboard_write: bool,
    pub auto_paste: bool,
    pub clipboard_open_target: bool,
    pub clipboard_drag: bool,
    pub local_backup: bool,
    pub storage_locations: bool,
    pub launch_at_login: bool,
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
        speech: native,
        clipboard_write: native,
        auto_paste: native,
        clipboard_open_target: native,
        clipboard_drag: native,
        local_backup: native,
        storage_locations: native,
        launch_at_login: native,
        accessibility_permission: native,
        primary_modifier: if macos { "meta" } else { "control" },
    }
}
