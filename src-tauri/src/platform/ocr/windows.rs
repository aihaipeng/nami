//! Windows OCR / QR / volume locality integration reservation.
//!
//! Planned native backends:
//! - OCR: WinRT `Windows.Media.Ocr.OcrEngine` (reusing `super::select_recognition_languages`,
//!   `super::validate_dimensions_with_limits`, `super::compute_ocr_downsample_max_edge`, and
//!   `super::normalize_non_cjk_fullwidth_punctuation`).
//! - Volume locality: Win32 `GetDriveTypeW` (`DRIVE_FIXED` / `DRIVE_REMOVABLE` vs `DRIVE_REMOTE`).
//! - QR decoding: lightweight decoder or WinRT barcode scanner.

pub fn is_local_volume_path(path: &std::path::Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    if raw.is_empty() || raw.contains('\0') || !path.is_absolute() {
        return false;
    }
    // Reject UNC network paths (`\\server\share`) so remote shares are not treated as local.
    !raw.starts_with(r"\\")
}

pub fn maybe_run_vision_worker() -> Option<i32> {
    None
}

pub fn shutdown_vision_worker() {}

pub fn recognize_image_text(_bytes: &[u8]) -> Result<String, String> {
    Err("platform_unavailable".into())
}

#[cfg(test)]
pub fn detect_image_qr_codes(_bytes: &[u8]) -> Result<Vec<String>, String> {
    Err("platform_unavailable".into())
}

pub fn recognize_image_text_from_path(_path: &std::path::Path) -> Result<String, String> {
    Err("platform_unavailable".into())
}

pub fn recognize_image_text_from_path_auto(_path: &std::path::Path) -> Result<String, String> {
    Err("platform_unavailable".into())
}

pub fn detect_image_qr_codes_from_path(_path: &std::path::Path) -> Result<Vec<String>, String> {
    Err("platform_unavailable".into())
}
