//! Cross-platform pure clipboard/image validation, hashing, and geometry helpers.
//!
//! Shared by macOS (`platform::clipboard`) and future Windows (`platform::windows`)
//! backends so image bounds checking, thumbnail sizing, and text fingerprinting stay
//! identical across operating systems.

#![allow(dead_code)]

use super::EnlargedDecodeBudget;

pub(crate) const TIFF_TRANSCODE_BUDGET_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) const ENLARGED_DECODE_MAX_TOTAL_PIXELS: u64 = 3_600_000;
pub(crate) const SQUARE_ICON_TRIM_ALPHA_THRESHOLD: u8 = 8;

pub(crate) fn has_meaningful_plain_text(mut text: &str) -> bool {
    loop {
        let visible = nami::clipboard::classify::trim_start_classify_noise(text);
        let Some(rest) = visible.strip_prefix('\u{FFFC}') else {
            return !visible.is_empty();
        };
        text = rest;
    }
}

pub(crate) fn png_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// Validates a raster image container header/trailer before copying or decoding it.
/// This is a fast structural pre-check, not a full pixel decode.
pub(crate) fn plausible_image_container(bytes: &[u8], extension: &str) -> bool {
    if nami::clipboard::detect_raster_image_extension(bytes) != Some(extension) {
        return false;
    }
    match extension {
        "png" => {
            let mut chunks = &bytes[8..];
            if !chunks.starts_with(b"\0\0\0\rIHDR") {
                return false;
            }
            let mut has_image_data = false;
            while let Some(header) = chunks.get(..8) {
                let length = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
                // The chunk has an eight-byte header and a four-byte CRC.
                if chunks.len() < 12 || length > chunks.len() - 12 {
                    return false;
                }
                match &header[4..] {
                    b"IEND" => return length == 0 && has_image_data,
                    b"IDAT" => has_image_data |= length != 0,
                    _ => {}
                }
                chunks = &chunks[length + 12..];
            }
            false
        }
        "tiff" => {
            let Some(offset) = bytes.get(4..8) else {
                return false;
            };
            let little_endian = bytes.starts_with(b"II");
            let offset = if little_endian {
                u32::from_le_bytes(offset.try_into().unwrap())
            } else {
                u32::from_be_bytes(offset.try_into().unwrap())
            } as usize;
            let Some(directory) = bytes
                .get(offset..)
                .filter(|dir| offset >= 8 && dir.len() >= 6)
            else {
                return false;
            };
            let count = if little_endian {
                u16::from_le_bytes(directory[..2].try_into().unwrap())
            } else {
                u16::from_be_bytes(directory[..2].try_into().unwrap())
            } as usize;
            count > 0 && directory.len() >= 6 + 12 * count
        }
        "webp" => {
            let length = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
            (12..=bytes.len() - 8).contains(&length)
        }
        "gif" => bytes.len() >= 14 && bytes.last() == Some(&0x3b),
        "jpg" => jpeg_has_scan_and_end(bytes),
        _ => false,
    }
}

pub(crate) fn jpeg_has_scan_and_end(bytes: &[u8]) -> bool {
    // Look for the end marker after the scan header, beyond any embedded EXIF thumbnail.
    let mut segments = &bytes[2..];
    let mut has_frame = false;
    while let Some(marker_bytes) = segments.strip_prefix(&[0xff]) {
        let Some((&marker, rest)) = marker_bytes.split_first() else {
            break;
        };
        if marker == 0xff {
            segments = marker_bytes;
            continue;
        }
        let Some(length) = rest.get(..2) else {
            break;
        };
        let length = u16::from_be_bytes(length.try_into().unwrap()) as usize;
        if !(2..=rest.len()).contains(&length) {
            break;
        }
        segments = &rest[length..];
        match marker {
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => has_frame |= length >= 8,
            0xda => {
                return has_frame
                    && length >= 6
                    && segments
                        .windows(2)
                        .rposition(|pair| pair == [0xff, 0xd9])
                        .is_some_and(|end| end > 0);
            }
            0x00 | 0xd0..=0xd9 => break,
            _ => {}
        }
    }
    false
}

pub(crate) fn hash_text_edges(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut mix = |slice: &[u8]| {
        for &byte in slice {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    mix(&(bytes.len() as u64).to_le_bytes());
    let head_len = bytes.len().min(512);
    mix(&bytes[..head_len]);
    if bytes.len() > 1024 {
        let mid_start = bytes.len() / 2 - 128;
        mix(&bytes[mid_start..mid_start + 256]);
    }
    if bytes.len() > 512 {
        let tail_start = bytes.len().saturating_sub(512);
        mix(&bytes[tail_start..]);
    }
    hash
}

pub(crate) fn tiff_transcode_fits(width: u32, height: u32, depth: u32, input_bytes: usize) -> bool {
    let (w, h) = (u64::from(width), u64::from(height));
    if w == 0
        || h == 0
        || w * h > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS
        || !(1..=16).contains(&depth)
    {
        return false;
    }
    // Budget RGBA even for grayscale; allow padded rows in either orientation and
    // four surfaces for decode, bitmap conversion, encoded output and its Vec copy.
    let pixel_bytes = 4 * u64::from(depth.div_ceil(8));
    let surface = |w: u64, h: u64| (w * pixel_bytes).next_multiple_of(64) * h;
    let working_bytes = 4 * surface(w, h).max(surface(h, w));
    working_bytes.saturating_add(input_bytes as u64) <= TIFF_TRANSCODE_BUDGET_BYTES
}

pub(crate) fn fit_preview_box_max_pixels(
    orig_w: u32,
    orig_h: u32,
    max_w: u32,
    max_h: Option<u32>,
) -> u32 {
    if orig_w == 0 || orig_h == 0 {
        return max_w;
    }
    let mut scale = (f64::from(max_w) / f64::from(orig_w)).min(1.0);
    if let Some(h) = max_h {
        scale = scale.min(f64::from(h) / f64::from(orig_h));
    }
    let target_w = (f64::from(orig_w) * scale).round().max(1.0) as u32;
    let target_h = (f64::from(orig_h) * scale).round().max(1.0) as u32;
    target_w.max(target_h).clamp(1, max_w)
}

pub(crate) fn image_subsample_factor(
    orig_w: u32,
    orig_h: u32,
    target_max_pixels: u32,
) -> Option<u32> {
    if orig_w == 0 || orig_h == 0 || target_max_pixels == 0 {
        return None;
    }
    let orig_max = orig_w.max(orig_h);
    let orig_min = orig_w.min(orig_h);
    [8u32, 4, 2].into_iter().find(|&factor| {
        orig_min >= factor.saturating_mul(2) && orig_max >= target_max_pixels.saturating_mul(factor)
    })
}

pub(crate) fn find_non_transparent_bounds(
    pixels: &[u8],
    width: usize,
    height: usize,
) -> Option<(usize, usize, usize, usize)> {
    if width == 0 || height == 0 || pixels.len() < width * height * 4 {
        return None;
    }
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    for y in 0..height {
        let row = &pixels[y * width * 4..(y + 1) * width * 4];
        for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
            if px[3] > SQUARE_ICON_TRIM_ALPHA_THRESHOLD {
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }
    (min_x <= max_x && min_y <= max_y).then(|| (min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
}

pub(crate) fn centered_square_crop(
    x: usize,
    y: usize,
    w: usize,
    h: usize,
) -> (usize, usize, usize) {
    let side = w.min(h).max(1);
    let crop_x = x + (w.saturating_sub(side)) / 2;
    let crop_y = y + (h.saturating_sub(side)) / 2;
    (crop_x, crop_y, side)
}

pub(crate) fn trimmed_corners_opaque(
    pixels: &[u8],
    width: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
) -> bool {
    if w == 0 || h == 0 {
        return false;
    }
    let x1 = x + w - 1;
    let y1 = y + h - 1;
    [(x, y), (x1, y), (x, y1), (x1, y1)]
        .into_iter()
        .all(|(cx, cy)| pixels[(cy * width + cx) * 4 + 3] >= 250)
}

pub(crate) fn contain_centered_rect(
    src_w: usize,
    src_h: usize,
    out_size: usize,
) -> (usize, usize, usize, usize) {
    let scale = (out_size as f64 / src_w.max(1) as f64).min(out_size as f64 / src_h.max(1) as f64);
    let draw_w = ((src_w as f64 * scale).round() as usize).clamp(1, out_size);
    let draw_h = ((src_h as f64 * scale).round() as usize).clamp(1, out_size);
    let draw_x = (out_size - draw_w) / 2;
    let draw_y = (out_size - draw_h) / 2;
    (draw_x, draw_y, draw_w, draw_h)
}

pub(crate) fn square_icon_probe_max_pixels(
    orig_w: u32,
    orig_h: u32,
    target_short: u32,
    cap: u32,
) -> u32 {
    if orig_w == 0 || orig_h == 0 {
        return target_short.clamp(1, cap);
    }
    let short = u64::from(orig_w.min(orig_h)).max(1);
    let long = u64::from(orig_w.max(orig_h)).max(1);
    let needed = (long * u64::from(target_short)).div_ceil(short);
    needed.clamp(u64::from(target_short), u64::from(cap)) as u32
}

pub(crate) fn enlarged_decode_max_pixels(
    src_w: u32,
    src_h: u32,
    budget: EnlargedDecodeBudget,
) -> u32 {
    if src_w == 0 || src_h == 0 || budget.max_edge == 0 {
        return budget.max_edge;
    }
    let max_dim = src_w.max(src_h);
    let mut target = max_dim.min(budget.max_edge);
    if budget.viewport_max_width > 0
        && budget.viewport_max_height > 0
        && src_w > budget.viewport_max_width
        && src_h > budget.viewport_max_height
    {
        let fit_scale = (f64::from(budget.viewport_max_width) / f64::from(src_w))
            .min(f64::from(budget.viewport_max_height) / f64::from(src_h));
        let viewport_target = ((f64::from(max_dim) * fit_scale).round() as u32).clamp(1, target);
        target = target.min(viewport_target);
    }
    let scale = f64::from(target) / f64::from(max_dim);
    let scaled_total = (f64::from(src_w) * scale) * (f64::from(src_h) * scale);
    if scaled_total > ENLARGED_DECODE_MAX_TOTAL_PIXELS as f64 {
        let budget_scale = (ENLARGED_DECODE_MAX_TOTAL_PIXELS as f64
            / (f64::from(src_w) * f64::from(src_h)))
        .sqrt();
        target = ((f64::from(max_dim) * budget_scale).floor() as u32).clamp(1, target);
    }
    target
}

pub(crate) fn compute_cover_draw_rect(
    src_w: f64,
    src_h: f64,
    dst_w: f64,
    dst_h: f64,
) -> (f64, f64, f64, f64) {
    if src_w <= 0.0 || src_h <= 0.0 || dst_w <= 0.0 || dst_h <= 0.0 {
        return (0.0, 0.0, dst_w.max(0.0), dst_h.max(0.0));
    }
    let scale = (dst_w / src_w).max(dst_h / src_h);
    let draw_w = src_w * scale;
    let draw_h = src_h * scale;
    let draw_x = (dst_w - draw_w) * 0.5;
    let draw_y = (dst_h - draw_h) * 0.5;
    (draw_x, draw_y, draw_w, draw_h)
}

/// Computes the bottom-left-origin draw rect that maps a normalized
/// top-left-origin crop rectangle `[0, 1] x [0, 1]` onto `(dst_w, dst_h)`.
pub(crate) fn compute_crop_draw_rect(
    crop_x: f64,
    crop_y: f64,
    crop_w: f64,
    crop_h: f64,
    dst_w: f64,
    dst_h: f64,
) -> (f64, f64, f64, f64) {
    let cw = if crop_w.is_finite() {
        crop_w.clamp(1e-4, 1.0)
    } else {
        1.0
    };
    let ch = if crop_h.is_finite() {
        crop_h.clamp(1e-4, 1.0)
    } else {
        1.0
    };
    let cx = if crop_x.is_finite() {
        crop_x.clamp(0.0, (1.0 - cw).max(0.0))
    } else {
        0.0
    };
    let cy = if crop_y.is_finite() {
        crop_y.clamp(0.0, (1.0 - ch).max(0.0))
    } else {
        0.0
    };
    let draw_w = dst_w / cw;
    let draw_h = dst_h / ch;
    let draw_x = -cx * draw_w;
    let draw_y = dst_h - (1.0 - cy) * draw_h;
    (draw_x, draw_y, draw_w, draw_h)
}

pub(crate) fn compute_crop_read_edge(
    orig_w: u32,
    orig_h: u32,
    crop_w: f64,
    crop_h: f64,
    target_w: usize,
    target_h: usize,
) -> u32 {
    let orig_max = orig_w.max(orig_h).max(1);
    let target_max = target_w.max(target_h) as u32;
    let min_frac = if crop_w.is_finite() && crop_h.is_finite() {
        crop_w.min(crop_h).clamp(0.05, 1.0)
    } else {
        1.0
    };
    let desired = ((target_max as f64 / min_frac) * 1.5).ceil() as u32;
    desired.clamp(target_max, orig_max.min(5600).max(target_max))
}

pub(crate) fn rgba_to_nv12_bt709_full_range(
    rgba: &[u8],
    width: usize,
    height: usize,
    y_dst: &mut [u8],
    y_stride: usize,
    uv_dst: &mut [u8],
    uv_stride: usize,
) {
    for row in 0..height {
        let src_row = row * width * 4;
        let dst_row = row * y_stride;
        for col in 0..width {
            let p = src_row + col * 4;
            let r = i32::from(rgba[p]);
            let g = i32::from(rgba[p + 1]);
            let b = i32::from(rgba[p + 2]);
            y_dst[dst_row + col] = ((54 * r + 183 * g + 19 * b + 128) >> 8).clamp(0, 255) as u8;
        }
    }
    let half_w = width / 2;
    let half_h = height / 2;
    for row2 in 0..half_h {
        let r0 = (row2 * 2) * width * 4;
        let r1 = (row2 * 2 + 1) * width * 4;
        let dst_row = row2 * uv_stride;
        for col2 in 0..half_w {
            let c0 = col2 * 2 * 4;
            let c1 = (col2 * 2 + 1) * 4;
            let r = (i32::from(rgba[r0 + c0])
                + i32::from(rgba[r0 + c1])
                + i32::from(rgba[r1 + c0])
                + i32::from(rgba[r1 + c1])
                + 2)
                >> 2;
            let g = (i32::from(rgba[r0 + c0 + 1])
                + i32::from(rgba[r0 + c1 + 1])
                + i32::from(rgba[r1 + c0 + 1])
                + i32::from(rgba[r1 + c1 + 1])
                + 2)
                >> 2;
            let b = (i32::from(rgba[r0 + c0 + 2])
                + i32::from(rgba[r0 + c1 + 2])
                + i32::from(rgba[r1 + c0 + 2])
                + i32::from(rgba[r1 + c1 + 2])
                + 2)
                >> 2;
            uv_dst[dst_row + col2 * 2] =
                (((-29 * r - 99 * g + 128 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
            uv_dst[dst_row + col2 * 2 + 1] =
                (((128 * r - 116 * g - 12 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
        }
    }
}
