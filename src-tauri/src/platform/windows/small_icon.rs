//! Windows small-icon composer and DPI sync for the system tray and Settings titlebar.
//!
//! At small Windows metrics (`SM_CXSMICON`: 16px @ 100% DPI, 20px @ 125%, 24px @ 150%, 32px @ 200%),
//! downscaling the full-size app icon (`icon.ico`) from 32×32 leaves a blurry ~10px inner `N`
//! inside wide dark margins. This module extracts the canonical 3D metallic `N` from the embedded
//! 256px application icon resource on cache miss and renders a pixel-exact 1:1 pure-black
//! rounded-square icon (no light outline) with a larger, sharper metallic `N`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use tauri::image::Image;
use tauri::Manager;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, FindWindowW, IsWindow, LoadImageW, SendMessageW, HICON, ICON_BIG, IMAGE_ICON,
    LR_DEFAULTCOLOR, SM_CXICON, SM_CXSMICON, WM_SETICON,
};

const MIN_SMALL_ICON_SIZE: u32 = 16;
const MAX_SMALL_ICON_SIZE: u32 = 64;
const MAX_SMALL_ICON_CACHE_ENTRIES: usize = 16;
const MAX_APPLIED_SETTINGS_ICONS: usize = 16;

type SmallIconCache = HashMap<u32, Box<[u8]>>;

struct OwnedHicon(HICON);

// SAFETY: Win32 `HICON` handles are process-global GDI/USER resources and safe to store
// inside a `Mutex` and destroy from any thread once detached from all windows.
unsafe impl Send for OwnedHicon {}

impl Drop for OwnedHicon {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe {
                let _ = DestroyIcon(self.0);
            }
        }
    }
}

#[derive(Default)]
struct AppliedSettingsWindowIcons {
    small_size: Option<u32>,
    big_size: Option<u32>,
    big_hicon: Option<OwnedHicon>,
}

type AppliedSettingsIconMap = HashMap<isize, AppliedSettingsWindowIcons>;

static SMALL_ICON_CACHE: OnceLock<Mutex<SmallIconCache>> = OnceLock::new();
static APPLIED_SETTINGS_ICONS: OnceLock<Mutex<AppliedSettingsIconMap>> = OnceLock::new();
static LAST_APPLIED_TRAY_ICON_SIZE: AtomicU32 = AtomicU32::new(0);

fn small_icon_cache() -> &'static Mutex<SmallIconCache> {
    SMALL_ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn applied_settings_icons() -> &'static Mutex<AppliedSettingsIconMap> {
    APPLIED_SETTINGS_ICONS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn forget_window_icon_state(hwnd_raw: isize) {
    let removed = nami::lock_or_recover(applied_settings_icons()).remove(&hwnd_raw);
    drop(removed);
}

fn clamp_small_icon_size(size: i32) -> u32 {
    if size <= 0 {
        MIN_SMALL_ICON_SIZE
    } else {
        (size as u32).clamp(MIN_SMALL_ICON_SIZE, MAX_SMALL_ICON_SIZE)
    }
}

fn dpi_small_icon_size(dpi: u32) -> u32 {
    let effective_dpi = dpi.max(96);
    let metric = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, effective_dpi) };
    clamp_small_icon_size(metric)
}

fn dpi_big_icon_size(dpi: u32) -> u32 {
    let effective_dpi = dpi.max(96);
    let metric = unsafe { GetSystemMetricsForDpi(SM_CXICON, effective_dpi) };
    if metric <= 0 {
        32
    } else {
        (metric as u32).clamp(32, 128)
    }
}

/// Returns the physical `SM_CXSMICON` size for the primary Windows taskbar (`Shell_TrayWnd`).
fn taskbar_small_icon_size() -> u32 {
    let dpi = unsafe {
        let tray_dpi = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())
            .ok()
            .filter(|hwnd| !hwnd.0.is_null())
            .map(|hwnd| GetDpiForWindow(hwnd))
            .unwrap_or(0);
        if tray_dpi >= 96 {
            tray_dpi
        } else {
            GetDpiForSystem().max(96)
        }
    };
    dpi_small_icon_size(dpi)
}

fn window_dpi(hwnd: HWND) -> u32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi >= 96 {
        dpi
    } else {
        unsafe { GetDpiForSystem().max(96) }
    }
}

fn should_refresh_tray_icon(last_applied: u32, current_size: u32, force: bool) -> bool {
    force || last_applied == 0 || last_applied != current_size
}

fn cached_small_boxed_icon_with_sources<F>(
    cache_mutex: &Mutex<SmallIconCache>,
    size: u32,
    load_primary: F,
    fallback: Option<&Image<'_>>,
) -> Option<Image<'static>>
where
    F: FnOnce() -> Option<Image<'static>>,
{
    let size = size.clamp(MIN_SMALL_ICON_SIZE, MAX_SMALL_ICON_SIZE);
    if let Some(cached) = nami::lock_or_recover(cache_mutex).get(&size) {
        return Some(Image::new_owned(cached.to_vec(), size, size));
    }

    // Load the 256px resource only on a cache miss and release it immediately after
    // rasterizing so 256 KiB of source RGBA never stays resident in memory.
    let rendered = load_primary()
        .and_then(|src| compose_small_boxed_app_icon(src.rgba(), src.width(), src.height(), size))
        .or_else(|| {
            fallback.and_then(|fb| {
                compose_small_boxed_app_icon(fb.rgba(), fb.width(), fb.height(), size)
            })
        })?;

    let mut cache = nami::lock_or_recover(cache_mutex);
    if !cache.contains_key(&size) && cache.len() >= MAX_SMALL_ICON_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(size, rendered.clone().into_boxed_slice());
    Some(Image::new_owned(rendered, size, size))
}

fn cached_small_boxed_icon(size: u32, fallback: Option<&Image<'_>>) -> Option<Image<'static>> {
    cached_small_boxed_icon_with_sources(
        small_icon_cache(),
        size,
        || Image::from_app_icon_resource(256).ok(),
        fallback,
    )
}

fn windows_tray_icon_for_size(size: u32, fallback: Option<&Image<'_>>) -> Option<Image<'static>> {
    cached_small_boxed_icon(size, fallback).or_else(|| {
        fallback.map(|img| Image::new_owned(img.rgba().to_vec(), img.width(), img.height()))
    })
}

/// Builds the pixel-exact Windows system tray icon sized to the taskbar's `SM_CXSMICON`,
/// returning both the image and its target pixel size for dedup tracking.
pub(crate) fn windows_tray_icon_image(
    fallback: Option<&Image<'_>>,
) -> Option<(Image<'static>, u32)> {
    let size = taskbar_small_icon_size();
    windows_tray_icon_for_size(size, fallback).map(|img| (img, size))
}

/// Builds the Windows tray icon only if `force` is true (e.g. `TaskbarCreated`) or the
/// taskbar's `SM_CXSMICON` differs from the last successfully applied size.
pub(crate) fn windows_tray_icon_for_refresh(
    fallback: Option<&Image<'_>>,
    force: bool,
) -> Option<(Image<'static>, u32)> {
    let size = taskbar_small_icon_size();
    let last = LAST_APPLIED_TRAY_ICON_SIZE.load(Ordering::SeqCst);
    if !should_refresh_tray_icon(last, size, force) {
        return None;
    }
    windows_tray_icon_for_size(size, fallback).map(|img| (img, size))
}

/// Records the tray icon size once `TrayIconBuilder::build` or `TrayIcon::set_icon` succeeds.
pub(crate) fn record_applied_tray_icon_size(size: u32) {
    LAST_APPLIED_TRAY_ICON_SIZE.store(size, Ordering::SeqCst);
}

fn load_owned_big_app_icon(size: u32) -> Option<OwnedHicon> {
    unsafe {
        let hmodule = GetModuleHandleW(None).ok()?;
        let res_id = tauri::utils::platform::WINDOWS_APP_ICON_RESOURCE_ID as usize as *const u16;
        // Avoid `LR_SHARED` for dynamic DPI sizes (40/48/56/64px) per MSDN guidance;
        // `OwnedHicon` destroys the handle cleanly when replaced or on `WM_NCDESTROY`.
        let handle = LoadImageW(
            Some(hmodule.into()),
            PCWSTR(res_id),
            IMAGE_ICON,
            size as i32,
            size as i32,
            LR_DEFAULTCOLOR,
        )
        .ok()?;
        let hicon = HICON(handle.0);
        if hicon.0.is_null() {
            None
        } else {
            Some(OwnedHicon(hicon))
        }
    }
}

/// Applies the crisp DPI-matched boxed `ICON_SMALL` (top-left titlebar icon), while explicitly
/// preserving the high-res `ICON_BIG` (Windows taskbar button & Alt+Tab) from the embedded
/// application icon resource.
pub(crate) fn apply_settings_window_icons(window: &tauri::Window) {
    let Ok(raw_hwnd) = window.hwnd() else {
        return;
    };
    let hwnd = HWND(raw_hwnd.0);
    if hwnd.0.is_null() {
        return;
    }
    let hwnd_key = hwnd.0 as isize;

    let dpi = window_dpi(hwnd);
    let small_size = dpi_small_icon_size(dpi);
    let big_size = dpi_big_icon_size(dpi);

    let (need_small, need_big) = {
        let map = nami::lock_or_recover(applied_settings_icons());
        match map.get(&hwnd_key) {
            Some(entry) => (
                entry.small_size != Some(small_size),
                entry.big_size != Some(big_size),
            ),
            None => (true, true),
        }
    };
    if !need_small && !need_big {
        return;
    }

    let mut applied_big: Option<OwnedHicon> = None;
    if need_big {
        if let Some(owned_big) = load_owned_big_app_icon(big_size) {
            unsafe {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_BIG as usize)),
                    Some(LPARAM(owned_big.0 .0 as isize)),
                );
            }
            applied_big = Some(owned_big);
        }
    }

    let mut applied_small = false;
    if need_small {
        let fallback = window.app_handle().default_window_icon();
        if let Some(small_icon) = cached_small_boxed_icon(small_size, fallback) {
            applied_small = window.set_icon(small_icon).is_ok();
        }
    }

    if applied_big.is_none() && !applied_small {
        return;
    }

    // Store newly bound handles and drop any replaced/stale `OwnedHicon`s outside the lock
    // (after `WM_SETICON` has already switched the window to the new handle).
    let mut retired: Vec<OwnedHicon> = Vec::new();
    {
        let mut map = nami::lock_or_recover(applied_settings_icons());
        if !map.contains_key(&hwnd_key) && map.len() >= MAX_APPLIED_SETTINGS_ICONS {
            let stale_keys: Vec<isize> = map
                .keys()
                .copied()
                .filter(|&k| unsafe { !IsWindow(Some(HWND(k as *mut _))).as_bool() })
                .collect();
            for key in stale_keys {
                if let Some(removed) = map.remove(&key) {
                    if let Some(h) = removed.big_hicon {
                        retired.push(h);
                    }
                }
            }
        }
        if map.contains_key(&hwnd_key) || map.len() < MAX_APPLIED_SETTINGS_ICONS {
            let entry = map.entry(hwnd_key).or_default();
            if let Some(new_big) = applied_big {
                if let Some(old_big) = entry.big_hicon.replace(new_big) {
                    retired.push(old_big);
                }
                entry.big_size = Some(big_size);
            }
            if applied_small {
                entry.small_size = Some(small_size);
            }
        }
    }
    drop(retired);
}

#[derive(Clone, Copy, Debug)]
struct GlyphBounds {
    min_x: u32,
    min_y: u32,
    width: u32,
    height: u32,
}

fn find_metallic_glyph_bounds(rgba: &[u8], width: u32, height: u32) -> Option<GlyphBounds> {
    if width < 8 || height < 8 {
        return None;
    }
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() < expected {
        return None;
    }
    // Skip outer 1/24 border so subtle specular pixels on the outer squircle rim
    // are never mistaken for the inner metallic `N`.
    let margin_x = (width / 24).max(1);
    let margin_y = (height / 24).max(1);
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;

    for y in margin_y..height.saturating_sub(margin_y) {
        let row = (y as usize) * (width as usize) * 4;
        for x in margin_x..width.saturating_sub(margin_x) {
            let i = row + (x as usize) * 4;
            let r = rgba[i];
            let g = rgba[i + 1];
            let b = rgba[i + 2];
            let a = rgba[i + 3];
            if a >= 128 && r.max(g).max(b) > 54 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                found = true;
            }
        }
    }

    if !found || max_x <= min_x || max_y <= min_y {
        return None;
    }

    Some(GlyphBounds {
        min_x,
        min_y,
        width: max_x - min_x + 1,
        height: max_y - min_y + 1,
    })
}

fn sample_rgba_bilinear(rgba: &[u8], width: u32, height: u32, x: f32, y: f32) -> [f32; 4] {
    let max_x = (width - 1) as f32;
    let max_y = (height - 1) as f32;
    let cx = x.clamp(0.0, max_x);
    let cy = y.clamp(0.0, max_y);
    let x0 = cx.floor() as u32;
    let y0 = cy.floor() as u32;
    let x1 = (x0 + 1).min(width - 1);
    let y1 = (y0 + 1).min(height - 1);
    let fx = cx - x0 as f32;
    let fy = cy - y0 as f32;

    let read = |px: u32, py: u32| -> [f32; 4] {
        let idx = ((py as usize) * (width as usize) + (px as usize)) * 4;
        [
            f32::from(rgba[idx]),
            f32::from(rgba[idx + 1]),
            f32::from(rgba[idx + 2]),
            f32::from(rgba[idx + 3]),
        ]
    };

    let c00 = read(x0, y0);
    let c10 = read(x1, y0);
    let c01 = read(x0, y1);
    let c11 = read(x1, y1);
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    [
        c00[0] * w00 + c10[0] * w10 + c01[0] * w01 + c11[0] * w11,
        c00[1] * w00 + c10[1] * w10 + c01[1] * w01 + c11[1] * w11,
        c00[2] * w00 + c10[2] * w10 + c01[2] * w01 + c11[2] * w11,
        c00[3] * w00 + c10[3] * w10 + c01[3] * w01 + c11[3] * w11,
    ]
}

/// Composes a crisp, full-bleed `target_size × target_size` RGBA boxed Nami app icon
/// optimized for small Windows slots (`16..=64px`).
///
/// - Uses the clean pure-black rounded-square badge (no light outline) matching the
///   desktop/taskbar app icon.
/// - Extracts and enlarges the 3D metallic `N` from `source_rgba` (~92% width, height
///   capped at 84%) with exact integer supersampling (8×8 for <=32px, 4×4 above) and
///   premultiplied alpha averaging for crisp small-size legibility.
fn compose_small_boxed_app_icon(
    source_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    target_size: u32,
) -> Option<Vec<u8>> {
    let expected_len = (src_w as usize)
        .checked_mul(src_h as usize)?
        .checked_mul(4)?;
    if expected_len == 0 || source_rgba.len() < expected_len {
        return None;
    }
    let bounds = find_metallic_glyph_bounds(source_rgba, src_w, src_h)?;

    let size = target_size.clamp(MIN_SMALL_ICON_SIZE, MAX_SMALL_ICON_SIZE);
    let ss: u32 = if size <= 32 { 8 } else { 4 };
    let hi = (size * ss) as f32;
    let half = hi * 0.5;
    let radius = hi * 0.21;
    let box_extent = half - radius;

    // Without an outer stroke eating into the slot, enlarge the 3D metallic `N` cleanly
    // so the glyph fills the small 16px tray & titlebar slot boldly.
    let glyph_w = hi * 0.92;
    let glyph_aspect = (bounds.height as f32) / (bounds.width as f32);
    let glyph_h = (glyph_w * glyph_aspect * 1.12).min(hi * 0.84);
    let glyph_ox = (hi - glyph_w) * 0.5;
    let glyph_oy = (hi - glyph_h) * 0.5;

    let bg_top = [10.0f32, 11.0, 14.0];
    let bg_bot = [0.0f32, 0.0, 0.0];

    let sample_count = (ss * ss) as f32;
    let mut out = vec![0u8; (size as usize) * (size as usize) * 4];

    for ty in 0..size {
        for tx in 0..size {
            let mut sum_pr = 0.0f32;
            let mut sum_pg = 0.0f32;
            let mut sum_pb = 0.0f32;
            let mut sum_a = 0.0f32;

            let base_x = (tx * ss) as f32;
            let base_y = (ty * ss) as f32;

            for sy in 0..ss {
                let py = base_y + (sy as f32) + 0.5;
                let t = (py / hi).clamp(0.0, 1.0);
                let dy = (py - half).abs() - box_extent;

                let base_r = bg_top[0] * (1.0 - t) + bg_bot[0] * t;
                let base_g = bg_top[1] * (1.0 - t) + bg_bot[1] * t;
                let base_b = bg_top[2] * (1.0 - t) + bg_bot[2] * t;

                let in_glyph_y = py >= glyph_oy && py < glyph_oy + glyph_h;
                let src_y = if in_glyph_y {
                    (bounds.min_y as f32) + ((py - glyph_oy) / glyph_h) * (bounds.height as f32)
                        - 0.5
                } else {
                    0.0
                };

                for sx in 0..ss {
                    let px = base_x + (sx as f32) + 0.5;
                    let dx = (px - half).abs() - box_extent;
                    let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
                    let outer_a = (0.5 - dist).clamp(0.0, 1.0);
                    if outer_a <= 0.0 {
                        continue;
                    }

                    let mut r = base_r;
                    let mut g = base_g;
                    let mut b = base_b;

                    if in_glyph_y && px >= glyph_ox && px < glyph_ox + glyph_w {
                        let src_x = (bounds.min_x as f32)
                            + ((px - glyph_ox) / glyph_w) * (bounds.width as f32)
                            - 0.5;
                        let sample = sample_rgba_bilinear(source_rgba, src_w, src_h, src_x, src_y);
                        let peak = sample[0].max(sample[1]).max(sample[2]);
                        if peak > 14.0 && sample[3] > 0.0 {
                            let mask = ((peak - 14.0) / 40.0).clamp(0.0, 1.0) * (sample[3] / 255.0);
                            if mask > 0.0 {
                                let nr = (sample[0] * 1.10 + 12.0).min(255.0);
                                let ng = (sample[1] * 1.10 + 12.0).min(255.0);
                                let nb = (sample[2] * 1.10 + 14.0).min(255.0);
                                r = r * (1.0 - mask) + nr * mask;
                                g = g * (1.0 - mask) + ng * mask;
                                b = b * (1.0 - mask) + nb * mask;
                            }
                        }
                    }

                    sum_pr += r * outer_a;
                    sum_pg += g * outer_a;
                    sum_pb += b * outer_a;
                    sum_a += outer_a;
                }
            }

            let alpha = sum_a / sample_count;
            let idx = ((ty as usize) * (size as usize) + (tx as usize)) * 4;
            if alpha > 0.0 {
                let inv = 1.0 / sum_a;
                out[idx] = (sum_pr * inv).round().clamp(0.0, 255.0) as u8;
                out[idx + 1] = (sum_pg * inv).round().clamp(0.0, 255.0) as u8;
                out[idx + 2] = (sum_pb * inv).round().clamp(0.0, 255.0) as u8;
                out[idx + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn decode_repo_icon_rgba() -> (Vec<u8>, u32, u32) {
        let img = tauri::include_image!("icons/icon.png");
        (img.rgba().to_vec(), img.width(), img.height())
    }

    fn synthetic_metallic_icon(size: u32) -> Image<'static> {
        let mut rgba = vec![0u8; (size * size * 4) as usize];
        for y in 0..size {
            for x in 0..size {
                let i = ((y * size + x) * 4) as usize;
                let inside_glyph =
                    x >= size / 4 && x < (size * 3) / 4 && y >= size / 4 && y < (size * 3) / 4;
                if inside_glyph {
                    rgba[i..i + 4].copy_from_slice(&[220, 224, 232, 255]);
                } else {
                    rgba[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
        Image::new_owned(rgba, size, size)
    }

    #[test]
    fn clamps_small_icon_size_and_queries_monotonic_dpi_metrics() {
        assert_eq!(clamp_small_icon_size(0), 16);
        assert_eq!(clamp_small_icon_size(-4), 16);
        assert_eq!(clamp_small_icon_size(12), 16);
        assert_eq!(clamp_small_icon_size(16), 16);
        assert_eq!(clamp_small_icon_size(20), 20);
        assert_eq!(clamp_small_icon_size(24), 24);
        assert_eq!(clamp_small_icon_size(32), 32);
        assert_eq!(clamp_small_icon_size(128), 64);

        let sm_zero = dpi_small_icon_size(0);
        let sm_96 = dpi_small_icon_size(96);
        let sm_144 = dpi_small_icon_size(144);
        let sm_192 = dpi_small_icon_size(192);
        assert_eq!(sm_zero, sm_96);
        assert!((MIN_SMALL_ICON_SIZE..=MAX_SMALL_ICON_SIZE).contains(&sm_96));
        assert!(sm_144 >= sm_96 && sm_192 >= sm_144);

        let big_zero = dpi_big_icon_size(0);
        let big_96 = dpi_big_icon_size(96);
        let big_192 = dpi_big_icon_size(192);
        assert_eq!(big_zero, big_96);
        assert!(big_96 >= 32 && big_192 >= big_96);
    }

    #[test]
    fn tray_refresh_dedupe_respects_size_changes_and_force_flag() {
        assert!(should_refresh_tray_icon(0, 16, false));
        assert!(!should_refresh_tray_icon(16, 16, false));
        assert!(should_refresh_tray_icon(16, 24, false));
        assert!(should_refresh_tray_icon(16, 16, true));
    }

    #[test]
    fn rejects_invalid_overflow_and_border_only_source_buffers() {
        assert!(compose_small_boxed_app_icon(&[], 0, 0, 16).is_none());
        assert!(compose_small_boxed_app_icon(&[0u8; 16], 16, 16, 16).is_none());
        assert!(compose_small_boxed_app_icon(&[255u8; 64], u32::MAX, 2, 16).is_none());
        let tiny = vec![255u8; 7 * 7 * 4];
        assert!(find_metallic_glyph_bounds(&tiny, 7, 7).is_none());
        let blank = vec![0u8; 32 * 32 * 4];
        assert!(compose_small_boxed_app_icon(&blank, 32, 32, 16).is_none());

        // Single bright pixel inside interior fails `max_x <= min_x` guard.
        let mut single = vec![0u8; 32 * 32 * 4];
        let p = ((16 * 32 + 16) * 4) as usize;
        single[p..p + 4].copy_from_slice(&[255, 255, 255, 255]);
        assert!(find_metallic_glyph_bounds(&single, 32, 32).is_none());

        // Bright pixels strictly inside the outer 1/24 border are ignored as squircle sheen.
        let mut border_only = vec![0u8; 48 * 48 * 4];
        for x in 0..48usize {
            let i = x * 4;
            border_only[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
        assert!(find_metallic_glyph_bounds(&border_only, 48, 48).is_none());
    }

    #[test]
    fn composes_rimless_black_boxed_small_icons_across_normal_and_hidpi_sizes() {
        let (src_rgba, src_w, src_h) = decode_repo_icon_rgba();
        let bounds = find_metallic_glyph_bounds(&src_rgba, src_w, src_h)
            .expect("repo icon.png must contain metallic N glyph");
        assert!(bounds.width > src_w * 7 / 10);
        assert!(bounds.height > src_h / 2);

        // Cover both `ss = 8` (<=32px) and `ss = 4` (>32px: 48/64px) plus out-of-range clamping.
        for (requested, expected) in [
            (0u32, 16u32),
            (16, 16),
            (20, 20),
            (24, 24),
            (32, 32),
            (48, 48),
            (64, 64),
            (128, 64),
        ] {
            let icon = compose_small_boxed_app_icon(&src_rgba, src_w, src_h, requested)
                .expect("boxed small icon");
            assert_eq!(icon.len(), (expected * expected * 4) as usize);

            // Outer rounded-square corners remain transparent.
            assert_eq!(icon[3], 0);

            // Mid-top edge is opaque pure dark obsidian with no white stroke.
            let mid_top = ((expected / 2) as usize) * 4;
            assert!(icon[mid_top + 3] >= 240);
            assert!(
                icon[mid_top].max(icon[mid_top + 1]).max(icon[mid_top + 2]) <= 20,
                "expected clean dark top edge without white rim at {expected}px, got {:?}",
                &icon[mid_top..mid_top + 4]
            );
        }

        // At 16x16, verify the enlarged metallic N spans >= 14px horizontally and >= 12px vertically.
        let icon16 = compose_small_boxed_app_icon(&src_rgba, src_w, src_h, 16).expect("16px icon");
        let mut min_x = 16u32;
        let mut max_x = 0u32;
        let mut min_y = 16u32;
        let mut max_y = 0u32;
        for y in 0..16u32 {
            for x in 0..16u32 {
                let i = ((y * 16 + x) * 4) as usize;
                let peak = icon16[i].max(icon16[i + 1]).max(icon16[i + 2]);
                if peak > 65 {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        let glyph_w = max_x.saturating_sub(min_x) + 1;
        let glyph_h = max_y.saturating_sub(min_y) + 1;
        assert!(
            glyph_w >= 14 && glyph_h >= 12,
            "expected enlarged 16px glyph >= 14x12, got {glyph_w}x{glyph_h}"
        );
    }

    #[test]
    fn cache_reuses_entries_evicts_at_cap_and_falls_back_when_primary_fails() {
        let cache = Mutex::new(SmallIconCache::new());
        let fallback = synthetic_metallic_icon(32);
        let loads = Cell::new(0usize);

        // Primary missing -> falls back to composing from `fallback`.
        let first = cached_small_boxed_icon_with_sources(
            &cache,
            16,
            || {
                loads.set(loads.get() + 1);
                None
            },
            Some(&fallback),
        )
        .expect("fallback composition");
        assert_eq!(first.width(), 16);
        assert_eq!(loads.get(), 1);

        // Cache hit (including clamped size 8 -> 16) skips `load_primary`.
        let hit = cached_small_boxed_icon_with_sources(
            &cache,
            8,
            || {
                loads.set(loads.get() + 1);
                None
            },
            Some(&fallback),
        )
        .expect("cached clamped hit");
        assert_eq!(hit.rgba(), first.rgba());
        assert_eq!(loads.get(), 1);

        // Primary present but blank -> falls back to `fallback`.
        let blank = Image::new_owned(vec![0u8; 32 * 32 * 4], 32, 32);
        let recovered =
            cached_small_boxed_icon_with_sources(&cache, 20, || Some(blank), Some(&fallback))
                .expect("fallback after blank primary");
        assert_eq!(recovered.width(), 20);

        // Fill cache to capacity and verify eviction triggers only on a new key.
        for sz in 21..(21 + MAX_SMALL_ICON_CACHE_ENTRIES as u32) {
            let _ = cached_small_boxed_icon_with_sources(
                &cache,
                sz,
                || Some(synthetic_metallic_icon(32)),
                None,
            )
            .expect("fill cache");
            assert!(nami::lock_or_recover(&cache).len() <= MAX_SMALL_ICON_CACHE_ENTRIES);
        }
    }
}
