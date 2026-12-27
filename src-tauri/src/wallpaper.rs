use crate::media;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::AppHandle;

pub(crate) const MAX_WALLPAPERS: usize = 12;
pub(crate) const MAX_WALLPAPER_SOURCE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_WALLPAPER_SERVED_BYTES: u64 = 8 * 1024 * 1024;
const WALLPAPER_CANVAS_WIDTH: u32 = 1120;
const WALLPAPER_CANVAS_HEIGHT: u32 = 760;
const WALLPAPER_PREVIEW_MAX_EDGE: u32 = 1120;
const WALLPAPER_PREVIEW_JPEG_QUALITY: f64 = 0.85;
const WALLPAPER_THUMB_WIDTH: u32 = 240;
const WALLPAPER_THUMB_HEIGHT: u32 = 150;
const WALLPAPER_JPEG_QUALITY: f64 = 0.84;
const WALLPAPER_THUMB_JPEG_QUALITY: f64 = 0.78;
const MIN_WALLPAPER_CROP_SCALE: f64 = 0.05;

const MANIFEST_FILE: &str = "manifest.json";
const JPEG_SIGNATURE: &[u8; 3] = &[0xFF, 0xD8, 0xFF];
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WallpaperItem {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    #[serde(default = "default_wallpaper_opacity")]
    pub opacity: u8,
    pub created_at: i64,
    #[serde(default)]
    pub thumb_url: String,
    #[serde(default)]
    pub image_url: String,
}

fn default_wallpaper_opacity() -> u8 {
    nami::theme::DEFAULT_WALLPAPER_OPACITY
}

impl WallpaperItem {
    fn populate_urls(&mut self) {
        self.thumb_url = media::media_url(&format!("/wallpaper/{}/thumb", self.id));
        self.image_url = media::media_url(&format!("/wallpaper/{}/image", self.id));
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WallpaperStatePayload {
    pub wallpapers: Vec<WallpaperItem>,
    pub active_wallpaper_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WallpaperCropRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

fn max_crop_normalized(src_w: u32, src_h: u32) -> (f64, f64) {
    if src_w == 0 || src_h == 0 {
        return (1.0, 1.0);
    }
    let target_aspect = f64::from(WALLPAPER_CANVAS_WIDTH) / f64::from(WALLPAPER_CANVAS_HEIGHT);
    let src_aspect = f64::from(src_w) / f64::from(src_h);
    if src_aspect >= target_aspect {
        ((target_aspect / src_aspect).clamp(0.0, 1.0), 1.0)
    } else {
        (1.0, (src_aspect / target_aspect).clamp(0.0, 1.0))
    }
}

fn default_wallpaper_crop(src_w: u32, src_h: u32) -> WallpaperCropRect {
    let (width, height) = max_crop_normalized(src_w, src_h);
    WallpaperCropRect {
        x: (1.0 - width) * 0.5,
        y: (1.0 - height) * 0.5,
        width,
        height,
    }
}

fn normalize_wallpaper_crop(
    crop: Option<WallpaperCropRect>,
    src_w: u32,
    src_h: u32,
) -> WallpaperCropRect {
    if src_w == 0 || src_h == 0 {
        return default_wallpaper_crop(src_w, src_h);
    }
    let Some(crop) = crop else {
        return default_wallpaper_crop(src_w, src_h);
    };
    if !crop.x.is_finite()
        || !crop.y.is_finite()
        || !crop.width.is_finite()
        || !crop.height.is_finite()
        || crop.width <= 0.0
        || crop.height <= 0.0
    {
        return default_wallpaper_crop(src_w, src_h);
    }
    let (max_w, max_h) = max_crop_normalized(src_w, src_h);
    let scale =
        (((crop.width / max_w) + (crop.height / max_h)) * 0.5).clamp(MIN_WALLPAPER_CROP_SCALE, 1.0);
    let width = (max_w * scale).min(1.0);
    let height = (max_h * scale).min(1.0);
    let x = crop.x.clamp(0.0, (1.0 - width).max(0.0));
    let y = crop.y.clamp(0.0, (1.0 - height).max(0.0));
    WallpaperCropRect {
        x,
        y,
        width,
        height,
    }
}

pub(crate) struct StagedWallpaper {
    pub token: String,
    pub name: String,
    pub source_path: PathBuf,
    pub source_width: u32,
    pub source_height: u32,
    pub owned_temp_dir: Option<PathBuf>,
}

impl Drop for StagedWallpaper {
    fn drop(&mut self) {
        if let Some(dir) = self.owned_temp_dir.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

#[cfg_attr(
    any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ),
    allow(dead_code)
)]
pub(crate) fn create_wallpaper_drop_temp_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "nami-wallpaper-drop-{}",
        uuid::Uuid::new_v4().simple()
    ));
    fs::create_dir_all(&dir).map_err(|_| "wallpaper_io_failed".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StagedWallpaperPreview {
    pub token: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub preview_data_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WallpaperFormat {
    Png,
    Jpeg,
    Webp,
    Heic,
    Avif,
}

pub(crate) fn wallpaper_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(crate::clipboard_runtime::app_data_dir(app)?.join("wallpapers"))
}

pub(crate) fn is_valid_wallpaper_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

pub(crate) fn wallpaper_full_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.jpg"))
}

fn wallpaper_thumb_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}_thumb.jpg"))
}

fn ensure_wallpaper_dir(dir: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dir)
        .ok()
        .is_some_and(|meta| meta.file_type().is_symlink())
    {
        return Err("storage_dir_invalid".into());
    }
    fs::create_dir_all(dir).map_err(|_| "wallpaper_io_failed".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn write_atomic_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("wallpaper_io_failed")?;
    ensure_wallpaper_dir(parent)?;
    let filename = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("wallpaper_io_failed")?;
    let temp = parent.join(format!(".{filename}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let write_result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp);
        return Err("wallpaper_io_failed".into());
    }
    if nami::replace_file_atomic(&temp, path).is_err() {
        let _ = fs::remove_file(&temp);
        return Err("wallpaper_io_failed".into());
    }
    Ok(())
}

fn sanitize_display_name(path: &Path) -> String {
    let raw = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Wallpaper")
        .trim();
    if raw.is_empty() {
        return "Wallpaper".to_owned();
    }
    let trimmed: String = raw.chars().filter(|ch| !ch.is_control()).take(48).collect();
    if trimmed.trim().is_empty() {
        "Wallpaper".to_owned()
    } else {
        trimmed.trim().to_owned()
    }
}

fn is_png_animated(bytes: &[u8]) -> bool {
    if bytes.len() < 16 || !bytes.starts_with(PNG_SIGNATURE) {
        return false;
    }
    let mut offset = 8usize;
    while offset + 8 <= bytes.len() {
        let len = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) as usize;
        let chunk_type = &bytes[offset + 4..offset + 8];
        if chunk_type == b"acTL" {
            return true;
        }
        if chunk_type == b"IDAT" || chunk_type == b"IEND" {
            return false;
        }
        match offset.checked_add(12).and_then(|v| v.checked_add(len)) {
            Some(next) if next > offset => offset = next,
            _ => return false,
        }
    }
    false
}

fn is_webp_animated(bytes: &[u8]) -> bool {
    if bytes.len() < 21 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return false;
    }
    let mut offset = 12usize;
    while offset + 8 <= bytes.len() {
        let chunk_type = &bytes[offset..offset + 4];
        let chunk_len = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let payload_start = offset + 8;
        if chunk_type == b"ANIM" || chunk_type == b"ANMF" {
            return true;
        }
        if chunk_type == b"VP8X"
            && payload_start < bytes.len()
            && (bytes[payload_start] & 0x02) != 0
        {
            return true;
        }
        let padded = chunk_len.saturating_add(chunk_len & 1);
        match payload_start.checked_add(padded) {
            Some(next) if next > offset => offset = next,
            _ => return false,
        }
    }
    false
}

fn detect_wallpaper_format_from_bytes(
    header: &[u8],
    path: &Path,
) -> Result<WallpaperFormat, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if matches!(ext.as_str(), "gif" | "svg" | "svgz") {
        return Err("wallpaper_unsupported_format".into());
    }
    if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
        return Err("wallpaper_unsupported_format".into());
    }
    let trimmed = header
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|idx| &header[idx..])
        .unwrap_or(&[]);
    if trimmed.starts_with(b"<svg") || trimmed.starts_with(b"<?xml") {
        return Err("wallpaper_unsupported_format".into());
    }

    if header.starts_with(PNG_SIGNATURE) {
        if is_png_animated(header) {
            return Err("wallpaper_unsupported_format".into());
        }
        return Ok(WallpaperFormat::Png);
    }
    if header.starts_with(JPEG_SIGNATURE) {
        return Ok(WallpaperFormat::Jpeg);
    }
    if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP" {
        if is_webp_animated(header) {
            return Err("wallpaper_unsupported_format".into());
        }
        return Ok(WallpaperFormat::Webp);
    }
    if header.len() >= 12 && &header[4..8] == b"ftyp" {
        let box_len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let ftyp_end = if box_len >= 12 {
            box_len.min(header.len())
        } else {
            header.len()
        };
        let major_brand = &header[8..12];
        let compat_brands = if ftyp_end >= 20 {
            &header[16..ftyp_end]
        } else {
            &[]
        };
        let has_compat = |tag: &[u8; 4]| {
            compat_brands
                .as_chunks::<4>()
                .0
                .iter()
                .any(|chunk| chunk == tag)
        };

        if major_brand == b"avis" || has_compat(b"avis") {
            return Err("wallpaper_unsupported_format".into());
        }
        if major_brand == b"avif" || (major_brand == b"mif1" && has_compat(b"avif")) {
            return Ok(WallpaperFormat::Avif);
        }
        if matches!(
            major_brand,
            b"heic"
                | b"heix"
                | b"hevc"
                | b"hevx"
                | b"heim"
                | b"heis"
                | b"hevm"
                | b"hevs"
                | b"mif1"
                | b"msf1"
        ) {
            return Ok(WallpaperFormat::Heic);
        }
    }
    Err("wallpaper_unsupported_format".into())
}

fn validate_wallpaper_file(path: &Path) -> Result<WallpaperFormat, String> {
    if !path.is_absolute()
        || path.to_string_lossy().contains('\0')
        || !nami::clipboard::open_target::is_safe_local_file_path(path)
    {
        return Err("wallpaper_unsupported_format".into());
    }
    let meta = fs::metadata(path).map_err(|_| "wallpaper_read_failed")?;
    if !meta.is_file() {
        return Err("wallpaper_unsupported_format".into());
    }
    if nami::clipboard::is_dataless_file(&meta) {
        return Err("wallpaper_read_failed".into());
    }
    let len = meta.len();
    if len == 0 {
        return Err("wallpaper_unsupported_format".into());
    }
    if len > MAX_WALLPAPER_SOURCE_BYTES {
        return Err("wallpaper_too_large".into());
    }
    // Read up to 64 KB to inspect PNG/WebP chunks for animation flags in addition to magic bytes.
    let mut file = fs::File::open(path).map_err(|_| "wallpaper_read_failed")?;
    let mut header = vec![0u8; (len as usize).min(65536)];
    let mut read = 0usize;
    while read < header.len() {
        match file.read(&mut header[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(_) => return Err("wallpaper_read_failed".into()),
        }
    }
    header.truncate(read);
    detect_wallpaper_format_from_bytes(&header, path)
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub(crate) fn stage_wallpaper_from_path_with_temp(
    path: &Path,
    owned_temp_dir: Option<PathBuf>,
) -> Result<(StagedWallpaper, StagedWallpaperPreview), String> {
    let cleanup = |dir: Option<PathBuf>| {
        if let Some(dir) = dir {
            let _ = fs::remove_dir_all(dir);
        }
    };
    let _format = match validate_wallpaper_file(path) {
        Ok(format) => format,
        Err(err) => {
            cleanup(owned_temp_dir);
            return Err(err);
        }
    };
    let crate::platform::DecodedWallpaperPreview {
        preview_jpeg,
        width,
        height,
    } = match crate::platform::decode_wallpaper_preview(
        path,
        WALLPAPER_PREVIEW_MAX_EDGE,
        WALLPAPER_PREVIEW_JPEG_QUALITY,
    ) {
        Ok(decoded) => decoded,
        Err(err) => {
            cleanup(owned_temp_dir);
            return Err(err.to_owned());
        }
    };
    crate::platform::release_allocator_memory();
    let token = uuid::Uuid::new_v4().to_string();
    let name = sanitize_display_name(path);
    let preview_data_url = format!("data:image/jpeg;base64,{}", encode_base64(&preview_jpeg));
    let staged = StagedWallpaper {
        token: token.clone(),
        name: name.clone(),
        source_path: path.to_path_buf(),
        source_width: width,
        source_height: height,
        owned_temp_dir,
    };
    let preview = StagedWallpaperPreview {
        token,
        name,
        width,
        height,
        preview_data_url,
    };
    Ok((staged, preview))
}

pub(crate) fn stage_wallpaper_from_path(
    path: &Path,
) -> Result<(StagedWallpaper, StagedWallpaperPreview), String> {
    stage_wallpaper_from_path_with_temp(path, None)
}

pub(crate) fn commit_staged_wallpaper(
    dir: &Path,
    staged: &StagedWallpaper,
    crop: Option<WallpaperCropRect>,
) -> Result<WallpaperItem, String> {
    let _format = validate_wallpaper_file(&staged.source_path)?;
    let norm = normalize_wallpaper_crop(crop, staged.source_width, staged.source_height);
    let crate::platform::DecodedWallpaperPair {
        full_jpeg,
        thumb_jpeg,
        width,
        height,
    } = crate::platform::decode_wallpaper_pair(
        &staged.source_path,
        norm.x,
        norm.y,
        norm.width,
        norm.height,
        WALLPAPER_CANVAS_WIDTH,
        WALLPAPER_CANVAS_HEIGHT,
        WALLPAPER_THUMB_WIDTH,
        WALLPAPER_THUMB_HEIGHT,
        WALLPAPER_JPEG_QUALITY,
        WALLPAPER_THUMB_JPEG_QUALITY,
    )
    .map_err(str::to_owned)?;
    crate::platform::release_allocator_memory();

    ensure_wallpaper_dir(dir)?;
    let id = uuid::Uuid::new_v4().to_string();
    let full_path = wallpaper_full_path(dir, &id);
    let thumb_path = wallpaper_thumb_path(dir, &id);
    write_atomic_private(&full_path, &full_jpeg)?;
    if let Err(err) = write_atomic_private(&thumb_path, &thumb_jpeg) {
        let _ = fs::remove_file(&full_path);
        return Err(err);
    }
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let mut item = WallpaperItem {
        id,
        name: staged.name.clone(),
        width,
        height,
        opacity: nami::theme::DEFAULT_WALLPAPER_OPACITY,
        created_at,
        thumb_url: String::new(),
        image_url: String::new(),
    };
    item.populate_urls();
    Ok(item)
}

pub(crate) fn delete_wallpaper_files(dir: &Path, id: &str) {
    if !is_valid_wallpaper_id(id) {
        return;
    }
    let _ = fs::remove_file(wallpaper_full_path(dir, id));
    let _ = fs::remove_file(wallpaper_thumb_path(dir, id));
}

pub(crate) fn save_manifest(dir: &Path, items: &[WallpaperItem]) -> Result<(), String> {
    ensure_wallpaper_dir(dir)?;
    let json = serde_json::to_vec_pretty(items).map_err(|_| "wallpaper_io_failed")?;
    write_atomic_private(&dir.join(MANIFEST_FILE), &json)
}

pub(crate) fn load_wallpapers(dir: &Path) -> Vec<WallpaperItem> {
    let manifest_path = dir.join(MANIFEST_FILE);
    let Ok(bytes) = fs::read(&manifest_path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_slice::<Vec<WallpaperItem>>(&bytes) else {
        return Vec::new();
    };
    let original_len = parsed.len();
    let mut seen = std::collections::HashSet::new();
    let mut valid = Vec::with_capacity(parsed.len().min(MAX_WALLPAPERS));
    for mut item in parsed {
        if valid.len() >= MAX_WALLPAPERS {
            break;
        }
        if !is_valid_wallpaper_id(&item.id) || !seen.insert(item.id.clone()) {
            continue;
        }
        let full_ok = fs::symlink_metadata(wallpaper_full_path(dir, &item.id))
            .is_ok_and(|meta| meta.is_file());
        let thumb_ok = fs::symlink_metadata(wallpaper_thumb_path(dir, &item.id))
            .is_ok_and(|meta| meta.is_file());
        if !full_ok || !thumb_ok {
            continue;
        }
        item.opacity = nami::theme::normalize_window_opacity(item.opacity);
        item.populate_urls();
        valid.push(item);
    }
    if valid.len() != original_len {
        let _ = save_manifest(dir, &valid);
    }
    valid
}

pub(crate) fn fallback_wallpaper_after_delete(
    remaining: &[WallpaperItem],
    removed_index: usize,
) -> Option<WallpaperItem> {
    if remaining.is_empty() {
        return None;
    }
    let next_index = removed_index.saturating_sub(1).min(remaining.len() - 1);
    remaining.get(next_index).cloned()
}

pub(crate) fn reconcile_active_wallpaper(
    wallpapers: &[WallpaperItem],
    stored_active: Option<&str>,
) -> Option<String> {
    let id = stored_active?.trim();
    if id.is_empty() || !is_valid_wallpaper_id(id) {
        return None;
    }
    wallpapers
        .iter()
        .any(|item| item.id == id)
        .then(|| id.to_owned())
}

pub(crate) fn read_wallpaper_media(
    app: &AppHandle,
    id: &str,
    thumb: bool,
) -> Result<Vec<u8>, String> {
    if !is_valid_wallpaper_id(id) {
        return Err("invalid_argument".into());
    }
    let dir = wallpaper_dir(app)?;
    let path = if thumb {
        wallpaper_thumb_path(&dir, id)
    } else {
        wallpaper_full_path(&dir, id)
    };
    let meta = fs::symlink_metadata(&path).map_err(|_| "not_found")?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_WALLPAPER_SERVED_BYTES {
        return Err("not_found".into());
    }
    let bytes = fs::read(&path).map_err(|_| "not_found")?;
    if !bytes.starts_with(JPEG_SIGNATURE) {
        return Err("not_found".into());
    }
    Ok(bytes)
}

// =========================================================================
// Single-slot macOS 420f (NV12) IOSurface cache (active wallpaper only:
// ~1.22 MB zero-copy shared across Clipboard & Translation windows,
// 0 MB when inactive, warm-idle hidden, or in deep sleep).
// =========================================================================

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod cache {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRetain(value: *const c_void) -> *const c_void;
        fn CFRelease(value: *const c_void);
    }

    #[link(name = "IOSurface", kind = "framework")]
    unsafe extern "C" {
        fn IOSurfaceSetPurgeable(buffer: *const c_void, new_state: u32, old_state: *mut u32)
            -> i32;
    }

    const IO_SURFACE_PURGEABLE_NON_VOLATILE: u32 = 0;
    const IO_SURFACE_PURGEABLE_VOLATILE: u32 = 1;
    const IO_SURFACE_PURGEABLE_EMPTY: u32 = 2;

    pub(crate) struct OwnedWallpaperSurface(*const c_void);

    // Immutable once populated; shared zero-copy across CoreAnimation layers / WindowServer.
    unsafe impl Send for OwnedWallpaperSurface {}
    unsafe impl Sync for OwnedWallpaperSurface {}

    impl OwnedWallpaperSurface {
        unsafe fn from_owned(ptr: *const c_void) -> Option<Self> {
            (!ptr.is_null()).then_some(Self(ptr))
        }

        fn retain(&self) -> Self {
            let retained = unsafe { CFRetain(self.0) };
            Self(retained)
        }

        pub(crate) fn as_ptr(&self) -> *const c_void {
            self.0
        }
    }

    impl Drop for OwnedWallpaperSurface {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    struct ActiveWallpaperCache {
        path: Option<PathBuf>,
        surface: Option<OwnedWallpaperSurface>,
        volatile: bool,
    }

    static ACTIVE_WALLPAPER_CACHE: OnceLock<Mutex<ActiveWallpaperCache>> = OnceLock::new();

    fn slot() -> &'static Mutex<ActiveWallpaperCache> {
        ACTIVE_WALLPAPER_CACHE.get_or_init(|| {
            Mutex::new(ActiveWallpaperCache {
                path: None,
                surface: None,
                volatile: false,
            })
        })
    }

    pub(crate) fn set_active_wallpaper_path(path: Option<PathBuf>) {
        let mut guard = nami::lock_or_recover(slot());
        if guard.path != path {
            guard.path = path;
            guard.surface = None;
            guard.volatile = false;
        }
    }

    pub(crate) fn has_active_wallpaper_path() -> bool {
        nami::lock_or_recover(slot()).path.is_some()
    }

    pub(crate) fn preload_active_wallpaper_surface(path: &Path) {
        let decoded = crate::platform::decode_wallpaper_iosurface(
            path,
            super::WALLPAPER_CANVAS_WIDTH,
            super::WALLPAPER_CANVAS_HEIGHT,
        )
        .and_then(|ptr| unsafe { OwnedWallpaperSurface::from_owned(ptr) });
        let mut guard = nami::lock_or_recover(slot());
        if guard.path.as_deref() == Some(path) {
            guard.surface = decoded;
            guard.volatile = false;
        }
        drop(guard);
        crate::platform::release_allocator_memory();
    }

    pub(crate) fn active_wallpaper_surface() -> Option<OwnedWallpaperSurface> {
        let path = {
            let mut guard = nami::lock_or_recover(slot());
            if let Some(surface) = guard.surface.as_ref() {
                if guard.volatile {
                    let mut old_state = 0u32;
                    let status = unsafe {
                        IOSurfaceSetPurgeable(
                            surface.as_ptr(),
                            IO_SURFACE_PURGEABLE_NON_VOLATILE,
                            &mut old_state,
                        )
                    };
                    if status == 0 && old_state != IO_SURFACE_PURGEABLE_EMPTY {
                        let retained = surface.retain();
                        guard.volatile = false;
                        return Some(retained);
                    }
                    guard.surface = None;
                    guard.volatile = false;
                } else {
                    return Some(surface.retain());
                }
            }
            guard.path.clone()?
        };
        let decoded = crate::platform::decode_wallpaper_iosurface(
            &path,
            super::WALLPAPER_CANVAS_WIDTH,
            super::WALLPAPER_CANVAS_HEIGHT,
        )
        .and_then(|ptr| unsafe { OwnedWallpaperSurface::from_owned(ptr) })?;
        let mut guard = nami::lock_or_recover(slot());
        if guard.path.as_deref() != Some(path.as_path()) {
            return None;
        }
        let retained = decoded.retain();
        guard.surface = Some(decoded);
        guard.volatile = false;
        Some(retained)
    }

    pub(crate) fn mark_cached_surface_volatile() {
        let mut guard = nami::lock_or_recover(slot());
        if guard.volatile {
            return;
        }
        let Some(surface) = guard.surface.as_ref() else {
            return;
        };
        let mut old_state = 0u32;
        let status = unsafe {
            IOSurfaceSetPurgeable(
                surface.as_ptr(),
                IO_SURFACE_PURGEABLE_VOLATILE,
                &mut old_state,
            )
        };
        if status == 0 && old_state != IO_SURFACE_PURGEABLE_EMPTY {
            guard.volatile = true;
        } else {
            guard.surface = None;
            guard.volatile = false;
        }
    }

    pub(crate) fn release_cached_surface() {
        let mut guard = nami::lock_or_recover(slot());
        guard.surface = None;
        guard.volatile = false;
        drop(guard);
        crate::platform::release_allocator_memory();
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub(crate) use cache::{
    active_wallpaper_surface, has_active_wallpaper_path, mark_cached_surface_volatile,
    preload_active_wallpaper_surface, release_cached_surface, set_active_wallpaper_path,
};

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
mod windows_cache {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};

    static ACTIVE_PATH: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

    fn path_slot() -> &'static Mutex<Option<PathBuf>> {
        ACTIVE_PATH.get_or_init(|| Mutex::new(None))
    }

    pub(crate) fn set_active_wallpaper_path(path: Option<PathBuf>) {
        *nami::lock_or_recover(path_slot()) = path;
    }

    pub(crate) fn active_wallpaper_path() -> Option<PathBuf> {
        nami::lock_or_recover(path_slot()).clone()
    }

    #[allow(dead_code)]
    pub(crate) fn has_active_wallpaper_path() -> bool {
        nami::lock_or_recover(path_slot()).is_some()
    }

    #[allow(dead_code)]
    pub(crate) fn mark_cached_surface_volatile() {}

    #[allow(dead_code)]
    pub(crate) fn preload_active_wallpaper_surface(_path: &Path) {}

    #[allow(dead_code)]
    pub(crate) fn release_cached_surface() {}
}

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
#[allow(unused_imports)]
pub(crate) use windows_cache::{
    active_wallpaper_path, has_active_wallpaper_path, mark_cached_surface_volatile,
    preload_active_wallpaper_surface, release_cached_surface, set_active_wallpaper_path,
};

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
#[allow(dead_code)]
pub(crate) fn set_active_wallpaper_path(_path: Option<PathBuf>) {}

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
#[allow(dead_code)]
pub(crate) fn has_active_wallpaper_path() -> bool {
    false
}

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
#[allow(dead_code)]
pub(crate) fn mark_cached_surface_volatile() {}

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
#[allow(dead_code)]
pub(crate) fn preload_active_wallpaper_surface(_path: &Path) {}

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
#[allow(dead_code)]
pub(crate) fn release_cached_surface() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_detection_accepts_static_formats_and_rejects_animated_or_svg() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde\x00\x00\x00\x0cIDATx\x9cc\xf8\x0f\x00\x00\x01\x01\x00\x05\x18\xd8N";
        assert_eq!(
            detect_wallpaper_format_from_bytes(png, Path::new("/tmp/a.png")).unwrap(),
            WallpaperFormat::Png
        );

        let apng = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde\x00\x00\x00\x08acTL\x00\x00\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00";
        assert_eq!(
            detect_wallpaper_format_from_bytes(apng, Path::new("/tmp/anim.png")),
            Err("wallpaper_unsupported_format".into())
        );

        let jpeg = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00";
        assert_eq!(
            detect_wallpaper_format_from_bytes(jpeg, Path::new("/tmp/photo.jpg")).unwrap(),
            WallpaperFormat::Jpeg
        );

        let mut webp_static =
            b"RIFF\x24\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00"
                .to_vec();
        webp_static.extend_from_slice(b"\x00\x00\x00\x00");
        assert_eq!(
            detect_wallpaper_format_from_bytes(&webp_static, Path::new("/tmp/a.webp")).unwrap(),
            WallpaperFormat::Webp
        );

        let mut webp_anim =
            b"RIFF\x24\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00"
                .to_vec();
        webp_anim.extend_from_slice(b"\x00\x00\x00\x00");
        assert_eq!(
            detect_wallpaper_format_from_bytes(&webp_anim, Path::new("/tmp/anim.webp")),
            Err("wallpaper_unsupported_format".into())
        );

        let heic = b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1heic";
        assert_eq!(
            detect_wallpaper_format_from_bytes(heic, Path::new("/tmp/photo.heic")).unwrap(),
            WallpaperFormat::Heic
        );

        let avif_major = b"\x00\x00\x00\x1cftypavif\x00\x00\x00\x00avifmif1miaf";
        assert_eq!(
            detect_wallpaper_format_from_bytes(avif_major, Path::new("/tmp/photo.avif")).unwrap(),
            WallpaperFormat::Avif
        );

        let avif_compat = b"\x00\x00\x00\x1cftypmif1\x00\x00\x00\x00mif1miafavif";
        assert_eq!(
            detect_wallpaper_format_from_bytes(avif_compat, Path::new("/tmp/photo2.avif")).unwrap(),
            WallpaperFormat::Avif
        );

        let avis_major = b"\x00\x00\x00\x1cftypavis\x00\x00\x00\x00avifmif1msf1";
        assert_eq!(
            detect_wallpaper_format_from_bytes(avis_major, Path::new("/tmp/anim.avif")),
            Err("wallpaper_unsupported_format".into())
        );

        let avis_compat = b"\x00\x00\x00\x1cftypmif1\x00\x00\x00\x00mif1avifavis";
        assert_eq!(
            detect_wallpaper_format_from_bytes(avis_compat, Path::new("/tmp/anim2.avif")),
            Err("wallpaper_unsupported_format".into())
        );

        assert_eq!(
            detect_wallpaper_format_from_bytes(b"GIF89a\x01\x00\x01\x00", Path::new("/tmp/a.gif")),
            Err("wallpaper_unsupported_format".into())
        );
        assert_eq!(
            detect_wallpaper_format_from_bytes(
                b"  <svg xmlns=\"http://www.w3.org/2000/svg\"/>",
                Path::new("/tmp/a.svg")
            ),
            Err("wallpaper_unsupported_format".into())
        );
        assert_eq!(
            detect_wallpaper_format_from_bytes(
                b"<?xml version=\"1.0\"?><svg/>",
                Path::new("/tmp/a.png")
            ),
            Err("wallpaper_unsupported_format".into())
        );
    }

    #[test]
    fn manifest_heals_missing_files_clamps_opacity_and_enforces_max_twelve() {
        let dir =
            std::env::temp_dir().join(format!("nami-wallpaper-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let mut items = Vec::new();
        for idx in 0..(MAX_WALLPAPERS + 3) {
            let id = format!("wp-{idx}");
            if idx != 2 {
                fs::write(wallpaper_full_path(&dir, &id), [0xFF, 0xD8, 0xFF, 0xD9]).unwrap();
                fs::write(wallpaper_thumb_path(&dir, &id), [0xFF, 0xD8, 0xFF, 0xD9]).unwrap();
            }
            items.push(WallpaperItem {
                id,
                name: format!("Wall {idx}"),
                width: 1920,
                height: 1080,
                opacity: if idx == 0 { 150 } else { 45 },
                created_at: idx as i64,
                thumb_url: String::new(),
                image_url: String::new(),
            });
        }
        items.push(WallpaperItem {
            id: "../escape".into(),
            name: "Bad".into(),
            width: 100,
            height: 100,
            opacity: 45,
            created_at: 99,
            thumb_url: String::new(),
            image_url: String::new(),
        });
        save_manifest(&dir, &items).unwrap();

        let loaded = load_wallpapers(&dir);
        assert_eq!(loaded.len(), MAX_WALLPAPERS);
        assert_eq!(loaded[0].id, "wp-0");
        assert_eq!(loaded[0].opacity, 100);
        assert!(loaded
            .iter()
            .all(|item| item.id != "wp-2" && !item.id.contains("..")));
        assert!(loaded[0].thumb_url.ends_with("/wallpaper/wp-0/thumb"));
        assert!(loaded[0].image_url.ends_with("/wallpaper/wp-0/image"));

        assert_eq!(
            reconcile_active_wallpaper(&loaded, Some("wp-1")),
            Some("wp-1".into())
        );
        assert_eq!(reconcile_active_wallpaper(&loaded, Some("wp-2")), None);
        assert_eq!(reconcile_active_wallpaper(&loaded, Some("../escape")), None);
        assert_eq!(reconcile_active_wallpaper(&loaded, None), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_wallpaper_file_rejects_oversized_file() {
        let dir =
            std::env::temp_dir().join(format!("nami-wallpaper-size-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.jpg");
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_WALLPAPER_SOURCE_BYTES + 1).unwrap();
        assert_eq!(
            validate_wallpaper_file(&path),
            Err("wallpaper_too_large".into())
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fallback_wallpaper_after_delete_selects_previous_or_none() {
        let make = |id: &str| WallpaperItem {
            id: id.into(),
            name: id.into(),
            width: 1120,
            height: 760,
            opacity: 45,
            created_at: 1,
            thumb_url: String::new(),
            image_url: String::new(),
        };
        let w0 = make("wp-0");
        let w1 = make("wp-1");
        let w2 = make("wp-2");

        // Deleting last of 3 falls back to previous (index 1).
        assert_eq!(
            fallback_wallpaper_after_delete(&[w0.clone(), w1.clone()], 2).map(|item| item.id),
            Some("wp-1".into())
        );
        // Deleting middle of 3 falls back to previous (index 0).
        assert_eq!(
            fallback_wallpaper_after_delete(&[w0, w2], 1).map(|item| item.id),
            Some("wp-0".into())
        );
        // Deleting first when others remain falls back to new index 0.
        assert_eq!(
            fallback_wallpaper_after_delete(std::slice::from_ref(&w1), 0).map(|item| item.id),
            Some("wp-1".into())
        );
        // Deleting the last remaining wallpaper falls back to None (Lunar).
        assert!(fallback_wallpaper_after_delete(&[], 0).is_none());
    }

    #[test]
    fn crop_normalization_preserves_aspect_and_clamps_bounds() {
        let target_aspect = f64::from(WALLPAPER_CANVAS_WIDTH) / f64::from(WALLPAPER_CANVAS_HEIGHT);

        let landscape = default_wallpaper_crop(1920, 1080);
        assert!((landscape.height - 1.0).abs() < 1e-9);
        assert!(landscape.width < 1.0);
        let land_aspect = (landscape.width * 1920.0) / (landscape.height * 1080.0);
        assert!((land_aspect - target_aspect).abs() < 1e-6);
        assert!((landscape.x + landscape.width * 0.5 - 0.5).abs() < 1e-9);

        let portrait = default_wallpaper_crop(1080, 1920);
        assert!((portrait.width - 1.0).abs() < 1e-9);
        assert!(portrait.height < 1.0);
        let port_aspect = (portrait.width * 1080.0) / (portrait.height * 1920.0);
        assert!((port_aspect - target_aspect).abs() < 1e-6);
        assert!((portrait.y + portrait.height * 0.5 - 0.5).abs() < 1e-9);

        let exact = default_wallpaper_crop(WALLPAPER_CANVAS_WIDTH, WALLPAPER_CANVAS_HEIGHT);
        assert!((exact.x).abs() < 1e-9);
        assert!((exact.y).abs() < 1e-9);
        assert!((exact.width - 1.0).abs() < 1e-9);
        assert!((exact.height - 1.0).abs() < 1e-9);

        let clamped = normalize_wallpaper_crop(
            Some(WallpaperCropRect {
                x: 0.9,
                y: -0.2,
                width: 0.4,
                height: 0.9,
            }),
            1920,
            1080,
        );
        let clamped_aspect = (clamped.width * 1920.0) / (clamped.height * 1080.0);
        assert!((clamped_aspect - target_aspect).abs() < 1e-6);
        assert!(clamped.x >= 0.0 && clamped.x + clamped.width <= 1.0 + 1e-9);
        assert!(clamped.y >= 0.0 && clamped.y + clamped.height <= 1.0 + 1e-9);

        let fallback = normalize_wallpaper_crop(
            Some(WallpaperCropRect {
                x: f64::NAN,
                y: 0.1,
                width: 0.5,
                height: 0.5,
            }),
            1920,
            1080,
        );
        assert_eq!(fallback, landscape);
    }

    #[test]
    fn staged_wallpaper_drop_cleans_owned_temp_dir_only() {
        let temp_dir = create_wallpaper_drop_temp_dir().unwrap();
        let temp_file = temp_dir.join("temp.png");
        fs::write(&temp_file, b"temp").unwrap();
        assert!(temp_dir.exists());

        let owned = StagedWallpaper {
            token: "t1".into(),
            name: "n1".into(),
            source_path: temp_file,
            source_width: 100,
            source_height: 100,
            owned_temp_dir: Some(temp_dir.clone()),
        };
        drop(owned);
        assert!(!temp_dir.exists());

        let external_dir = create_wallpaper_drop_temp_dir().unwrap();
        let external_file = external_dir.join("external.png");
        fs::write(&external_file, b"keep").unwrap();
        let unowned = StagedWallpaper {
            token: "t2".into(),
            name: "n2".into(),
            source_path: external_file.clone(),
            source_width: 100,
            source_height: 100,
            owned_temp_dir: None,
        };
        drop(unowned);
        assert!(external_file.exists());
        let _ = fs::remove_dir_all(&external_dir);
    }

    #[test]
    fn validate_wallpaper_file_rejects_unc_paths() {
        assert_eq!(
            validate_wallpaper_file(Path::new(r"\\evil.example\share\wall.png")),
            Err("wallpaper_unsupported_format".into())
        );
    }
}
