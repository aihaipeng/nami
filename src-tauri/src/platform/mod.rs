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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnlargedDecodeBudget {
    pub max_edge: u32,
    pub viewport_max_width: u32,
    pub viewport_max_height: u32,
}

impl EnlargedDecodeBudget {
    pub const fn edge_only(max_edge: u32) -> Self {
        Self {
            max_edge,
            viewport_max_width: 0,
            viewport_max_height: 0,
        }
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: *const std::ffi::c_void);
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
enum EnlargedImageBacking {
    IoSurface(*const std::ffi::c_void),
    CgImage(*const std::ffi::c_void),
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub struct EnlargedImageData {
    backing: EnlargedImageBacking,
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
// IOSurfaceRef and CGImageRef are immutable once rasterized and safe to send across threads.
unsafe impl Send for EnlargedImageData {}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
impl EnlargedImageData {
    pub(crate) unsafe fn from_owned_io_surface(surface: *const std::ffi::c_void) -> Self {
        Self {
            backing: EnlargedImageBacking::IoSurface(surface),
        }
    }

    pub(crate) unsafe fn from_owned_cg_image(cg_image: *const std::ffi::c_void) -> Self {
        Self {
            backing: EnlargedImageBacking::CgImage(cg_image),
        }
    }

    pub(crate) fn layer_contents_ptr(&self) -> *const std::ffi::c_void {
        match self.backing {
            EnlargedImageBacking::IoSurface(ptr) | EnlargedImageBacking::CgImage(ptr) => ptr,
        }
    }

    pub(crate) fn io_surface_ptr(&self) -> Option<*const std::ffi::c_void> {
        match self.backing {
            EnlargedImageBacking::IoSurface(ptr) if !ptr.is_null() => Some(ptr),
            _ => None,
        }
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
impl Drop for EnlargedImageData {
    fn drop(&mut self) {
        let ptr = match &mut self.backing {
            EnlargedImageBacking::IoSurface(ptr) | EnlargedImageBacking::CgImage(ptr) => {
                std::mem::replace(ptr, std::ptr::null())
            }
        };
        if !ptr.is_null() {
            unsafe { CFRelease(ptr) };
        }
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
impl std::fmt::Debug for EnlargedImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (kind, present) = match self.backing {
            EnlargedImageBacking::IoSurface(ptr) => ("io_surface", !ptr.is_null()),
            EnlargedImageBacking::CgImage(ptr) => ("cg_image", !ptr.is_null()),
        };
        f.debug_struct("EnlargedImageData")
            .field("kind", &kind)
            .field("present", &present)
            .finish()
    }
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
#[derive(Debug)]
pub struct EnlargedImageData {
    pub(crate) bgra: Vec<u8>,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
#[derive(Debug)]
#[allow(dead_code)]
pub struct EnlargedImageData;

#[cfg_attr(
    any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ),
    allow(dead_code)
)]
#[derive(Debug)]
pub struct DecodedEnlargedImage {
    pub image: EnlargedImageData,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub has_transparency: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedScreenshot {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecodedWallpaperPreview {
    pub preview_jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecodedWallpaperPair {
    pub full_jpeg: Vec<u8>,
    pub thumb_jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenFrame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

mod clipboard_common;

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
mod image_metadata;
// Cross-platform: `image_dimensions` is used by macOS, `portable-ui`, and cross-platform tests;
// native Windows release paths use `image_dimensions_from_path`, `_from_bytes_or_path`, and `_from_verified_file`.
#[cfg(any(test, not(target_os = "windows"), feature = "portable-ui"))]
pub use image_metadata::image_dimensions;
#[cfg(all(
    any(target_os = "macos", target_os = "windows"),
    not(feature = "portable-ui")
))]
pub use image_metadata::image_dimensions_from_path;
pub use image_metadata::{
    image_dimensions_from_bytes_or_path, image_dimensions_from_verified_file,
    svg_dimensions_from_bytes,
};
mod ocr;
#[cfg(all(
    feature = "ui-tests",
    target_os = "macos",
    not(feature = "portable-ui")
))]
pub use ocr::synthetic_qr_png;
pub use ocr::{
    detect_image_qr_codes_from_path, is_local_volume_path, maybe_run_vision_worker,
    recognize_image_text, recognize_image_text_from_path, recognize_image_text_from_path_auto,
    shutdown_vision_worker,
};

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
mod unsupported;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
mod windows;
#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
pub use unsupported::*;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
pub use windows::*;

/// Verifies before modifying the clipboard, hiding Nami, or promoting a record
/// that auto-paste keystrokes can actually be delivered to `target`.
pub fn can_deliver_to_target(target: Target) -> Result<(), &'static str> {
    if !accessibility() {
        return Err("permission_required");
    }
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if windows::target_blocked_by_uipi(target) {
        return Err("permission_required");
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = target;
    Ok(())
}

// Cross-platform: macOS subscribes to `com.apple.tcc.access.changed` so Settings reflects
// System Settings toggles immediately even while unfocused; other platforms have no TCC daemon.
pub fn install_permission_observer(on_change: impl Fn() + Send + Sync + 'static) {
    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    macos::install_permission_observer(on_change);
    #[cfg(not(all(target_os = "macos", not(feature = "portable-ui"))))]
    let _ = on_change;
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub platform: &'static str,
    // Native split-pane host; records content is shared React.
    pub native_history: bool,
    pub native_chrome: bool,
    pub native_material: bool,
    pub enlarged_preview: bool,
    pub global_shortcuts: bool,
    pub selection: bool,
    pub image_ocr: bool,
    pub screenshot_translation: bool,
    pub apple_translation: bool,
    pub clipboard_write: bool,
    pub auto_paste: bool,
    pub clipboard_open_target: bool,
    pub clipboard_drag: bool,
    pub launch_at_login: bool,
    pub menu_bar_toggle: bool,
    pub menu_bar_recent_copy: bool,
    pub ignored_pasteboard_types: bool,
    pub excluded_app_candidates: bool,
    pub accessibility_permission: bool,
    pub screen_recording_permission: bool,
    pub full_disk_access_permission: bool,
    pub auto_updater: bool,
    pub primary_modifier: &'static str,
}

pub fn capabilities() -> Capabilities {
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    {
        windows::windows_capabilities()
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    {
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
            enlarged_preview: native,
            global_shortcuts: native,
            selection: native,
            image_ocr: native,
            screenshot_translation: native,
            apple_translation: crate::translation::apple_available(),
            clipboard_write: native,
            auto_paste: native,
            clipboard_open_target: native,
            clipboard_drag: native,
            launch_at_login: native,
            menu_bar_toggle: native,
            menu_bar_recent_copy: native,
            ignored_pasteboard_types: native,
            excluded_app_candidates: false,
            accessibility_permission: native,
            screen_recording_permission: native,
            full_disk_access_permission: native,
            auto_updater: false,
            primary_modifier: if macos { "meta" } else { "control" },
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn capabilities_gate_native_features_by_platform_and_portable_feature() {
        let caps = super::capabilities();
        let expected_macos_native = cfg!(target_os = "macos") && !cfg!(feature = "portable-ui");
        let expected_desktop_native =
            cfg!(any(target_os = "macos", target_os = "windows")) && !cfg!(feature = "portable-ui");
        assert_eq!(caps.menu_bar_toggle, expected_desktop_native);
        assert_eq!(caps.menu_bar_recent_copy, expected_macos_native);
        assert_eq!(caps.ignored_pasteboard_types, expected_macos_native);
        assert_eq!(
            caps.excluded_app_candidates,
            cfg!(target_os = "windows") && !cfg!(feature = "portable-ui")
        );
        assert_eq!(caps.enlarged_preview, expected_desktop_native);
        assert_eq!(caps.global_shortcuts, expected_desktop_native);
        assert_eq!(caps.selection, expected_desktop_native);
        assert_eq!(caps.screenshot_translation, expected_desktop_native);
        assert_eq!(caps.clipboard_drag, expected_desktop_native);
        assert_eq!(caps.image_ocr, expected_desktop_native);
        assert_eq!(caps.clipboard_write, expected_desktop_native);
        assert_eq!(caps.auto_paste, expected_desktop_native);
        assert_eq!(caps.clipboard_open_target, expected_desktop_native);
        assert_eq!(caps.launch_at_login, expected_desktop_native);
        assert_eq!(caps.full_disk_access_permission, expected_macos_native);
    }
}
