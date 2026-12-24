pub fn is_local_volume_path(_path: &std::path::Path) -> bool {
    true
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
