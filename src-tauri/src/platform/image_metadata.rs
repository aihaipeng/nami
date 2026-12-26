use std::io::{Read, Seek, SeekFrom};

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
const HEADER_PROBE_MAX_BYTES: usize = 256 * 1024;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
const SVG_HEADER_MAX_BYTES: usize = 64 * 1024;

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
fn source_dimensions(source: &objc2_image_io::CGImageSource) -> Result<(u32, u32), String> {
    use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
    use objc2_image_io::{
        kCGImagePropertyOrientation, kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
        CGImageSourceStatus,
    };
    if unsafe { source.status() } != CGImageSourceStatus::StatusComplete {
        return Err("clipboard_image_invalid".into());
    }
    let properties =
        unsafe { source.properties_at_index(0, None) }.ok_or("clipboard_image_invalid")?;
    let properties: CFRetained<CFDictionary<CFString, CFType>> =
        unsafe { CFRetained::cast_unchecked(properties) };
    let number = |key: &CFString| {
        properties
            .get(key)
            .and_then(|value| value.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64))
    };
    let width = number(unsafe { kCGImagePropertyPixelWidth }).ok_or("clipboard_image_invalid")?;
    let height = number(unsafe { kCGImagePropertyPixelHeight }).ok_or("clipboard_image_invalid")?;
    let orientation = number(unsafe { kCGImagePropertyOrientation }).unwrap_or(1);
    oriented_dimensions(width, height, orientation)
}

fn oriented_dimensions(width: i64, height: i64, orientation: i64) -> Result<(u32, u32), String> {
    if width <= 0 || height <= 0 || !(1..=8).contains(&orientation) {
        return Err("clipboard_image_invalid".into());
    }
    let width = u32::try_from(width).map_err(|_| "clipboard_image_invalid")?;
    let height = u32::try_from(height).map_err(|_| "clipboard_image_invalid")?;
    Ok(if orientation >= 5 {
        (height, width)
    } else {
        (width, height)
    })
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn parse_png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn parse_gif_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 10 || (!bytes.starts_with(b"GIF87a") && !bytes.starts_with(b"GIF89a")) {
        return None;
    }
    let width = u32::from(u16::from_le_bytes(bytes[6..8].try_into().ok()?));
    let height = u32::from(u16::from_le_bytes(bytes[8..10].try_into().ok()?));
    (width > 0 && height > 0).then_some((width, height))
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn parse_bmp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 26 || &bytes[..2] != b"BM" {
        return None;
    }
    let dib_size = u32::from_le_bytes(bytes[14..18].try_into().ok()?);
    if dib_size == 12 {
        let width = u32::from(u16::from_le_bytes(bytes[18..20].try_into().ok()?));
        let height = u32::from(u16::from_le_bytes(bytes[20..22].try_into().ok()?));
        return (width > 0 && height > 0).then_some((width, height));
    }
    if dib_size >= 40 {
        let width = i32::from_le_bytes(bytes[18..22].try_into().ok()?);
        let height = i32::from_le_bytes(bytes[22..26].try_into().ok()?);
        if width > 0 && height != 0 && height != i32::MIN {
            return Some((width as u32, height.unsigned_abs()));
        }
    }
    None
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn parse_ico_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 22 || &bytes[..4] != b"\0\0\x01\0" {
        return None;
    }
    let count = usize::from(u16::from_le_bytes(bytes[4..6].try_into().ok()?)).min(32);
    let mut best: Option<(u32, u32)> = None;
    for index in 0..count {
        let offset = 6 + index * 16;
        if offset + 16 > bytes.len() {
            break;
        }
        let width = if bytes[offset] == 0 {
            256
        } else {
            u32::from(bytes[offset])
        };
        let height = if bytes[offset + 1] == 0 {
            256
        } else {
            u32::from(bytes[offset + 1])
        };
        if best.is_none_or(|(bw, bh)| {
            u64::from(width) * u64::from(height) > u64::from(bw) * u64::from(bh)
        }) {
            best = Some((width, height));
        }
    }
    best
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn parse_webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 30 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    match &bytes[12..16] {
        b"VP8X" => {
            let width = 1
                + (u32::from(bytes[24])
                    | (u32::from(bytes[25]) << 8)
                    | (u32::from(bytes[26]) << 16));
            let height = 1
                + (u32::from(bytes[27])
                    | (u32::from(bytes[28]) << 8)
                    | (u32::from(bytes[29]) << 16));
            (width > 0 && height > 0).then_some((width, height))
        }
        b"VP8L" if bytes[20] == 0x2f => {
            let bits = u32::from_le_bytes(bytes[21..25].try_into().ok()?);
            let width = (bits & 0x3fff) + 1;
            let height = ((bits >> 14) & 0x3fff) + 1;
            Some((width, height))
        }
        b"VP8 " if bytes[23..26] == [0x9d, 0x01, 0x2a] => {
            let width = u32::from(u16::from_le_bytes(bytes[26..28].try_into().ok()?) & 0x3fff);
            let height = u32::from(u16::from_le_bytes(bytes[28..30].try_into().ok()?) & 0x3fff);
            (width > 0 && height > 0).then_some((width, height))
        }
        _ => None,
    }
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn parse_exif_orientation(tiff: &[u8]) -> Option<i64> {
    if tiff.len() < 8 {
        return None;
    }
    let little = match &tiff[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let read_u16 = |offset: usize| -> Option<u16> {
        let slice: [u8; 2] = tiff.get(offset..offset + 2)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(slice)
        } else {
            u16::from_be_bytes(slice)
        })
    };
    let read_u32 = |offset: usize| -> Option<u32> {
        let slice: [u8; 4] = tiff.get(offset..offset + 4)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(slice)
        } else {
            u32::from_be_bytes(slice)
        })
    };
    if read_u16(2)? != 42 {
        return None;
    }
    let ifd_offset = usize::try_from(read_u32(4)?).ok()?;
    let entry_count = usize::from(read_u16(ifd_offset)?).min(64);
    for index in 0..entry_count {
        let entry = ifd_offset.checked_add(2 + index * 12)?;
        if entry + 12 > tiff.len() {
            break;
        }
        if read_u16(entry)? == 0x0112 && read_u16(entry + 2)? == 3 && read_u32(entry + 4)? == 1 {
            let value = i64::from(read_u16(entry + 8)?);
            if (1..=8).contains(&value) {
                return Some(value);
            }
        }
    }
    None
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn parse_jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return None;
    }
    let mut pos = 2usize;
    let mut orientation = 1i64;
    for _ in 0..512 {
        while pos < bytes.len() && bytes[pos] != 0xff {
            pos += 1;
        }
        while pos < bytes.len() && bytes[pos] == 0xff {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0xd9 || marker == 0xda {
            break;
        }
        if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            continue;
        }
        if pos + 2 > bytes.len() {
            break;
        }
        let seg_len = usize::from(u16::from_be_bytes([bytes[pos], bytes[pos + 1]]));
        if seg_len < 2 || pos + seg_len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 2..pos + seg_len];
        if marker == 0xe1 && orientation == 1 && payload.starts_with(b"Exif\0\0") {
            if let Some(found) = parse_exif_orientation(&payload[6..]) {
                orientation = found;
            }
        } else if matches!(
            marker,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
        ) {
            if payload.len() >= 5 {
                let height = i64::from(u16::from_be_bytes([payload[1], payload[2]]));
                let width = i64::from(u16::from_be_bytes([payload[3], payload[4]]));
                return oriented_dimensions(width, height, orientation).ok();
            }
            return None;
        }
        pos += seg_len;
    }
    None
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn find_isobmff_ispe(slice: &[u8], depth: u8) -> Option<(u32, u32)> {
    if depth > 4 {
        return None;
    }
    let mut pos = 0usize;
    for _ in 0..128 {
        if pos + 8 > slice.len() {
            break;
        }
        let size32 = u32::from_be_bytes(slice[pos..pos + 4].try_into().ok()?) as usize;
        let kind = &slice[pos + 4..pos + 8];
        let (header, box_len) = if size32 == 1 {
            if pos + 16 > slice.len() {
                break;
            }
            let size64 = u64::from_be_bytes(slice[pos + 8..pos + 16].try_into().ok()?);
            (16usize, usize::try_from(size64).ok()?)
        } else if size32 == 0 {
            (8usize, slice.len() - pos)
        } else {
            (8usize, size32)
        };
        if box_len < header || pos + box_len > slice.len() {
            break;
        }
        let body = &slice[pos + header..pos + box_len];
        if kind == b"ispe" && body.len() >= 12 {
            let width = u32::from_be_bytes(body[4..8].try_into().ok()?);
            let height = u32::from_be_bytes(body[8..12].try_into().ok()?);
            if width > 0 && height > 0 {
                return Some((width, height));
            }
        } else if kind == b"meta" && body.len() > 4 {
            if let Some(found) = find_isobmff_ispe(&body[4..], depth + 1) {
                return Some(found);
            }
        } else if matches!(kind, b"iprp" | b"ipco") {
            if let Some(found) = find_isobmff_ispe(body, depth + 1) {
                return Some(found);
            }
        }
        pos += box_len;
    }
    None
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn parse_avif_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    if !matches!(&bytes[8..12], b"avif" | b"avis" | b"mif1" | b"msf1") {
        return None;
    }
    find_isobmff_ispe(bytes, 0)
}

fn extract_svg_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let lower = tag.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find(&needle) {
        let start = cursor + rel;
        let prev_ok = start == 0 || bytes[start - 1].is_ascii_whitespace();
        let after_name = start + needle.len();
        if prev_ok {
            let mut pos = after_name;
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos < bytes.len() && bytes[pos] == b'=' {
                pos += 1;
                while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                if pos < bytes.len() && matches!(bytes[pos], b'"' | b'\'') {
                    let quote = bytes[pos];
                    let val_start = pos + 1;
                    if let Some(end_rel) = bytes[val_start..].iter().position(|b| *b == quote) {
                        return Some(&tag[val_start..val_start + end_rel]);
                    }
                }
            }
        }
        cursor = after_name;
    }
    None
}

fn parse_svg_px(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let number = trimmed
        .strip_suffix("px")
        .or_else(|| trimmed.strip_suffix("PX"))
        .unwrap_or(trimmed)
        .trim();
    if number.is_empty() || number.ends_with('%') {
        return None;
    }
    let value: f64 = number.parse().ok()?;
    if !value.is_finite() || value <= 0.0 || value > 65536.0 {
        return None;
    }
    Some(value.round().max(1.0) as u32)
}

/// Parses intrinsic dimensions from an SVG header slice (`width`/`height` or `viewBox`).
pub fn svg_dimensions_from_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    if !nami::clipboard::is_likely_svg(bytes) {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let lower = text.to_ascii_lowercase();
    let start = lower.find("<svg")?;
    let end_rel = text[start..].find('>')?;
    let tag = &text[start..start + end_rel + 1];
    if let (Some(w), Some(h)) = (
        extract_svg_attr(tag, "width").and_then(parse_svg_px),
        extract_svg_attr(tag, "height").and_then(parse_svg_px),
    ) {
        return Some((w, h));
    }
    let view_box = extract_svg_attr(tag, "viewBox")?;
    let parts: Vec<f64> = view_box
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<f64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if parts.len() == 4
        && parts[2].is_finite()
        && parts[3].is_finite()
        && parts[2] > 0.0
        && parts[3] > 0.0
        && parts[2] <= 65536.0
        && parts[3] <= 65536.0
    {
        return Some((
            parts[2].round().max(1.0) as u32,
            parts[3].round().max(1.0) as u32,
        ));
    }
    None
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui", test))]
fn portable_image_dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    if bytes.is_empty() || bytes.len() > nami::clipboard::MAX_IMAGE_BYTES {
        return Err("clipboard_image_invalid".into());
    }
    parse_png_dimensions(bytes)
        .or_else(|| parse_jpeg_dimensions(bytes))
        .or_else(|| parse_gif_dimensions(bytes))
        .or_else(|| parse_webp_dimensions(bytes))
        .or_else(|| parse_bmp_dimensions(bytes))
        .or_else(|| parse_ico_dimensions(bytes))
        .or_else(|| parse_avif_dimensions(bytes))
        .or_else(|| svg_dimensions_from_bytes(bytes))
        .ok_or_else(|| "clipboard_image_invalid".into())
}

fn read_bounded_header(file: &std::fs::File, limit: usize) -> Result<Vec<u8>, String> {
    let mut reader = file;
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|_| "clipboard_image_invalid")?;
    let mut buffer = Vec::with_capacity(limit.min(8192));
    reader
        .take(limit as u64)
        .read_to_end(&mut buffer)
        .map_err(|_| "clipboard_image_invalid")?;
    let _ = reader.seek(SeekFrom::Start(0));
    Ok(buffer)
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
fn looks_like_text_svg_prefix(prefix: &[u8]) -> bool {
    let trimmed = prefix
        .strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(prefix)
        .iter()
        .copied()
        .find(|byte| !byte.is_ascii_whitespace());
    trimmed == Some(b'<')
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn image_dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    use objc2::{
        class, msg_send,
        rc::{autoreleasepool, Retained},
    };
    use objc2_core_foundation::CFData;
    use objc2_foundation::NSData;
    use objc2_image_io::CGImageSource;
    if bytes.is_empty() || bytes.len() > nami::clipboard::MAX_IMAGE_BYTES {
        return Err("clipboard_image_invalid".into());
    }
    if looks_like_text_svg_prefix(bytes) {
        if let Some(dims) =
            svg_dimensions_from_bytes(&bytes[..bytes.len().min(SVG_HEADER_MAX_BYTES)])
        {
            return Ok(dims);
        }
    }
    autoreleasepool(|_| {
        // Zero-copy view into `bytes`; `source` and `data` drop inside this pool before `bytes` ends.
        let data: Retained<NSData> = unsafe {
            msg_send![
                class!(NSData),
                dataWithBytesNoCopy: bytes.as_ptr() as *mut std::ffi::c_void,
                length: bytes.len(),
                freeWhenDone: false
            ]
        };
        let cf_data: &CFData = unsafe { &*(&*data as *const NSData).cast::<CFData>() };
        let source =
            unsafe { CGImageSource::with_data(cf_data, None) }.ok_or("clipboard_image_invalid")?;
        let dims = source_dimensions(&source);
        drop(source);
        drop(data);
        dims
    })
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn image_dimensions_from_path(path: &std::path::Path) -> Result<(u32, u32), String> {
    use objc2_core_foundation::CFURL;
    use objc2_image_io::CGImageSource;
    if nami::clipboard::is_svg_path(path) {
        let file = std::fs::File::open(path).map_err(|_| "clipboard_image_invalid")?;
        let header = read_bounded_header(&file, SVG_HEADER_MAX_BYTES)?;
        return svg_dimensions_from_bytes(&header).ok_or_else(|| "clipboard_image_invalid".into());
    }
    let url = CFURL::from_file_path(path).ok_or("clipboard_image_invalid")?;
    let source = unsafe { CGImageSource::with_url(&url, None) }.ok_or("clipboard_image_invalid")?;
    source_dimensions(&source)
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn image_dimensions_from_file(file: &std::fs::File) -> Result<(u32, u32), String> {
    use std::os::fd::AsRawFd;
    let metadata = file.metadata().map_err(|_| "clipboard_image_invalid")?;
    if !metadata.is_file()
        || !(1..=nami::clipboard::MAX_IMAGE_BYTES as u64).contains(&metadata.len())
    {
        return Err("clipboard_image_invalid".into());
    }
    // Peek 64 bytes on the stack (zero heap allocation) to route SVG directly to the SVG parser.
    let mut peek = [0u8; 64];
    let mut reader = file;
    let count = reader.read(&mut peek).unwrap_or(0);
    let _ = reader.seek(SeekFrom::Start(0));
    if looks_like_text_svg_prefix(&peek[..count]) {
        let header = read_bounded_header(file, SVG_HEADER_MAX_BYTES)?;
        if let Some(dims) = svg_dimensions_from_bytes(&header) {
            return Ok(dims);
        }
    }
    // Let ImageIO reopen the checked file, not a potentially replaced directory entry.
    let path = format!("/dev/fd/{}", file.as_raw_fd());
    image_dimensions_from_path(std::path::Path::new(&path))
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn image_dimensions_from_verified_file(
    file: std::fs::File,
    _path: &std::path::Path,
) -> Result<(u32, u32), String> {
    image_dimensions_from_file(&file)
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn image_dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    portable_image_dimensions(bytes)
}

#[cfg(all(
    any(not(target_os = "macos"), feature = "portable-ui"),
    any(test, all(target_os = "windows", not(feature = "portable-ui")))
))]
pub fn image_dimensions_from_path(path: &std::path::Path) -> Result<(u32, u32), String> {
    let file = std::fs::File::open(path).map_err(|_| "clipboard_image_invalid")?;
    image_dimensions_from_verified_file(file, path)
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn image_dimensions_from_verified_file(
    file: std::fs::File,
    path: &std::path::Path,
) -> Result<(u32, u32), String> {
    let header_result = image_dimensions_from_file(&file);
    // Cross-platform: release the Win32 file handle before reopening via WIC.
    drop(file);
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if header_result.is_err() && !nami::clipboard::is_svg_path(path) {
        return super::wic_image_dimensions_from_path(path);
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = path;
    header_result
}

pub fn image_dimensions_from_bytes_or_path(
    bytes: &[u8],
    path: &std::path::Path,
) -> Result<(u32, u32), String> {
    let dims = image_dimensions(bytes);
    #[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
    if dims.is_err() && !nami::clipboard::is_svg_path(path) {
        // Cross-platform: fall back directly to WIC via path for formats outside the
        // portable parser (e.g. TIFF/HEIC) without reopening and re-reading 256 KiB.
        return super::wic_image_dimensions_from_path(path);
    }
    #[cfg(not(all(target_os = "windows", not(feature = "portable-ui"))))]
    let _ = path;
    dims
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn image_dimensions_from_file(file: &std::fs::File) -> Result<(u32, u32), String> {
    let metadata = file.metadata().map_err(|_| "clipboard_image_invalid")?;
    if !metadata.is_file()
        || !(1..=nami::clipboard::MAX_IMAGE_BYTES as u64).contains(&metadata.len())
    {
        return Err("clipboard_image_invalid".into());
    }
    let header = read_bounded_header(file, HEADER_PROBE_MAX_BYTES)?;
    portable_image_dimensions(&header)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_follow_exif_orientation_and_reject_invalid_metadata() {
        for orientation in 1..=8 {
            assert_eq!(
                oriented_dimensions(640, 160, orientation).unwrap(),
                if orientation >= 5 {
                    (160, 640)
                } else {
                    (640, 160)
                }
            );
        }
        for (width, height, orientation) in
            [(0, 160, 1), (640, -1, 1), (640, 160, 0), (i64::MAX, 160, 1)]
        {
            assert!(oriented_dimensions(width, height, orientation).is_err());
        }
    }

    #[test]
    fn portable_header_parser_supports_common_formats_exif_and_svg() {
        let png = include_bytes!("../../../tests/fixtures/clipboard-wide.png");
        assert_eq!(portable_image_dimensions(png).unwrap(), (2048, 256));

        let jpg = include_bytes!("../../../tests/fixtures/clipboard-wide.jpg");
        assert_eq!(portable_image_dimensions(jpg).unwrap(), (2048, 256));

        // Synthetic GIF89a (320 x 180)
        let mut gif = b"GIF89a\0\0\0\0".to_vec();
        gif[6..8].copy_from_slice(&320u16.to_le_bytes());
        gif[8..10].copy_from_slice(&180u16.to_le_bytes());
        assert_eq!(portable_image_dimensions(&gif).unwrap(), (320, 180));

        // Synthetic BMP BITMAPINFOHEADER with negative top-down height (640 x 480)
        let mut bmp = vec![0u8; 26];
        bmp[..2].copy_from_slice(b"BM");
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&640i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&(-480i32).to_le_bytes());
        assert_eq!(portable_image_dimensions(&bmp).unwrap(), (640, 480));

        // Synthetic WebP VP8X (1920 x 1080)
        let mut webp = vec![0u8; 30];
        webp[..4].copy_from_slice(b"RIFF");
        webp[8..12].copy_from_slice(b"WEBP");
        webp[12..16].copy_from_slice(b"VP8X");
        let w_m1 = 1919u32;
        let h_m1 = 1079u32;
        webp[24] = (w_m1 & 0xff) as u8;
        webp[25] = ((w_m1 >> 8) & 0xff) as u8;
        webp[26] = ((w_m1 >> 16) & 0xff) as u8;
        webp[27] = (h_m1 & 0xff) as u8;
        webp[28] = ((h_m1 >> 8) & 0xff) as u8;
        webp[29] = ((h_m1 >> 16) & 0xff) as u8;
        assert_eq!(portable_image_dimensions(&webp).unwrap(), (1920, 1080));

        // Synthetic JPEG with APP1 EXIF Orientation=6 (rotate 90 CW) on 400x200 frame -> 200x400
        let mut jpeg_exif = vec![0xff, 0xd8, 0xff, 0xe1];
        let mut exif_payload = b"Exif\0\0".to_vec();
        exif_payload.extend_from_slice(b"II"); // little-endian
        exif_payload.extend_from_slice(&42u16.to_le_bytes());
        exif_payload.extend_from_slice(&8u32.to_le_bytes());
        exif_payload.extend_from_slice(&1u16.to_le_bytes()); // 1 IFD entry
        exif_payload.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
        exif_payload.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        exif_payload.extend_from_slice(&1u32.to_le_bytes()); // count
        exif_payload.extend_from_slice(&6u16.to_le_bytes()); // value = 6
        exif_payload.extend_from_slice(&0u16.to_le_bytes());
        exif_payload.extend_from_slice(&0u32.to_le_bytes());
        let app1_len = (exif_payload.len() + 2) as u16;
        jpeg_exif.extend_from_slice(&app1_len.to_be_bytes());
        jpeg_exif.extend_from_slice(&exif_payload);
        // SOF0: len=11, precision=8, height=200, width=400
        jpeg_exif.extend_from_slice(&[0xff, 0xc0, 0x00, 0x0b, 0x08]);
        jpeg_exif.extend_from_slice(&200u16.to_be_bytes());
        jpeg_exif.extend_from_slice(&400u16.to_be_bytes());
        jpeg_exif.extend_from_slice(&[0x01, 0x01, 0x11, 0x00, 0xff, 0xd9]);
        assert_eq!(portable_image_dimensions(&jpeg_exif).unwrap(), (200, 400));

        // SVG with width/height and SVG with viewBox only
        let svg_wh = br#"<?xml version="1.0"?><svg width="120px" height="80px" xmlns="http://www.w3.org/2000/svg"></svg>"#;
        assert_eq!(svg_dimensions_from_bytes(svg_wh), Some((120, 80)));
        let svg_vb = br#"<svg viewBox="0 0 240 160"><rect width="240" height="160"/></svg>"#;
        assert_eq!(svg_dimensions_from_bytes(svg_vb), Some((240, 160)));
        assert_eq!(image_dimensions(svg_vb).unwrap(), (240, 160));
    }

    #[test]
    fn file_dimensions_use_the_open_handle_across_all_platforms() {
        let png = include_bytes!("../../../tests/fixtures/clipboard-wide.png");
        let temp = std::env::temp_dir().join(format!("nami-dim-{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&temp, png).unwrap();
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .open(&temp)
            .unwrap();
        let expected = (
            u32::from_be_bytes(png[16..20].try_into().unwrap()),
            u32::from_be_bytes(png[20..24].try_into().unwrap()),
        );
        assert_eq!(image_dimensions(png).unwrap(), expected);
        assert_eq!(image_dimensions_from_path(&temp).unwrap(), expected);
        assert_eq!(image_dimensions_from_file(&file).unwrap(), expected);
        #[cfg(unix)]
        {
            std::fs::remove_file(&temp).unwrap();
            std::fs::write(&temp, b"invalid image").unwrap();
            assert!(image_dimensions_from_path(&temp).is_err());
            assert_eq!(image_dimensions_from_file(&file).unwrap(), expected);
        }
        file.set_len(nami::clipboard::MAX_IMAGE_BYTES as u64 + 1)
            .unwrap();
        assert!(image_dimensions_from_file(&file).is_err());
        assert!(image_dimensions(b"invalid image").is_err());
        assert!(image_dimensions(&[]).is_err());
        drop(file);
        std::fs::remove_file(temp).unwrap();
    }
}
