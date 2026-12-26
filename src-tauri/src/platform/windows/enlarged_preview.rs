//! Windows 11 floating enlarged image preview window (1:1 macOS parity).
//!
//! - Anchors centered over the host window (`clipboard` / `translation`), clamped to the
//!   host monitor's work area with a 12pt margin.
//! - Mirrors macOS's 4 sizing strategies:
//!   1. Small vector (`natural_width`/`natural_height` logical sizing) & small bitmap upscale
//!   2. Both-axes overflow (4K photos): fit screen on launch, `0` = fit, `1` = 1:1 actual size
//!   3. Single-axis overflow (tall/ultra-wide screenshots): 1:1 readable on launch, top-aligned,
//!      wheel-scrollable, zoomable down to fit (`min_zoom`) or up to `4x`
//!   4. Standard bitmap (`<= 88%` screen): exact 1:1 clarity
//! - Uses a persistent offscreen double-buffered DIB with static 8pt stage checkerboard,
//!   6pt inner stage rounded clip, premultiplied `AlphaBlend` (transparent) / `HALFTONE`
//!   `StretchBlt` (opaque), and applies `DWMWCP_ROUND` before `SW_SHOW` (zero flash).
//! - Supports `Ctrl+Scroll` and Windows Precision Touchpad pinch (`MK_CONTROL`) anchored at
//!   the mouse cursor, normal wheel/horizontal wheel panning, `+`/`-`/`0`/`1` zoom with 1.0
//!   magnetic snap, dynamic grab/pointer cursors, and click-drag panning.
//! - Prevents `WM_ACTIVATE(WA_INACTIVE)` during internal `DestroyWindow` from misclassifying
//!   Esc/Space/click dismissal as an outside click, isolates sessions by monotonic `session_id`,
//!   and installs a scoped `WH_MOUSE_LL` hook strictly while visible.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};

use tauri::Manager;
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateRoundRectRgn,
    DeleteDC, DeleteObject, EndPaint, GetDC, GetMonitorInfoW, InvalidateRect, MonitorFromPoint,
    MonitorFromWindow, ReleaseDC, ScreenToClient, SelectClipRgn, SelectObject, SetBrushOrgEx,
    SetStretchBltMode, StretchBlt, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, VK_ESCAPE, VK_OEM_MINUS, VK_OEM_PLUS, VK_RETURN, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetAncestor,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetCursor, SetWindowLongPtrW,
    SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx, WindowFromPoint,
    CREATESTRUCTW, CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, GA_ROOT, GWLP_USERDATA, HHOOK, HMENU,
    IDC_ARROW, IDC_HAND, IDC_SIZEALL, MSG, MSLLHOOKSTRUCT, SW_SHOW, WA_INACTIVE, WH_MOUSE_LL,
    WM_ACTIVATE, WM_APP, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::super::{EnlargedImageData, EnlargedImageOptions, EnlargedPreviewBackdrop};
use super::dwm::{activate_hwnd_foreground, resolve_dark_appearance, system_uses_dark_theme};

const ENLARGED_PREVIEW_INSET_LOGICAL: f64 = 4.0;
const ENLARGED_PREVIEW_STAGE_RADIUS_LOGICAL: f64 = 6.0;
const ENLARGED_PREVIEW_MIN_CARD_LOGICAL: f64 = 120.0;
const ENLARGED_PREVIEW_SCREEN_RATIO: f64 = 0.88;
const ENLARGED_PREVIEW_MARGIN_LOGICAL: f64 = 12.0;
const ENLARGED_PREVIEW_SVG_MIN_SIDE_LOGICAL: f64 = 360.0;
const ENLARGED_PREVIEW_BITMAP_UP_TARGET_LOGICAL: f64 = 320.0;
const ENLARGED_PREVIEW_BITMAP_MAX_UPSCALE: f64 = 2.0;
const ENLARGED_PREVIEW_MAX_MAGNIFICATION: f64 = 4.0;
const ENLARGED_PREVIEW_DRAG_THRESHOLD_PX: f64 = 4.0;
const ENLARGED_PREVIEW_WHEEL_PAN_LOGICAL: f64 = 64.0;

const MK_SHIFT_MASK: usize = 0x0004;
const MK_CONTROL_MASK: usize = 0x0008;

const WM_APP_DISMISS_INTERNAL: u32 = WM_APP + 1;
const WM_APP_DISMISS_OUTSIDE: u32 = WM_APP + 2;
const WM_APP_REFRESH_THEME: u32 = WM_APP + 3;

static ENLARGED_VISIBLE: AtomicBool = AtomicBool::new(false);
static ACTIVE_ENLARGED_SESSION: AtomicU64 = AtomicU64::new(0);
static ACTIVE_ENLARGED_HWND: AtomicIsize = AtomicIsize::new(0);
static ACTIVE_MOUSE_HOOK: AtomicIsize = AtomicIsize::new(0);
static SWALLOW_NEXT_UP_MSG: AtomicU32 = AtomicU32::new(0);
static LAST_RESOLVED_DARK: AtomicBool = AtomicBool::new(false);

fn uninstall_mouse_hook_if_current(session_id: u64) {
    if ACTIVE_ENLARGED_SESSION.load(Ordering::SeqCst) != session_id {
        return;
    }
    let raw = ACTIVE_MOUSE_HOOK.swap(0, Ordering::SeqCst);
    SWALLOW_NEXT_UP_MSG.store(0, Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(raw as *mut c_void));
        }
    }
}

pub fn enlarged_qr_visible() -> bool {
    ENLARGED_VISIBLE.load(Ordering::SeqCst)
}

pub fn hide_enlarged_qr() {
    ACTIVE_ENLARGED_SESSION.fetch_add(1, Ordering::SeqCst);
    ENLARGED_VISIBLE.store(false, Ordering::SeqCst);
    let hook = ACTIVE_MOUSE_HOOK.swap(0, Ordering::SeqCst);
    SWALLOW_NEXT_UP_MSG.store(0, Ordering::SeqCst);
    if hook != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(hook as *mut c_void));
        }
    }
    let raw = ACTIVE_ENLARGED_HWND.swap(0, Ordering::SeqCst);
    if raw != 0 {
        let hwnd = HWND(raw as *mut c_void);
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

/// Refreshes the active enlarged preview window's chrome/checkerboard palette in place
/// when the user changes appearance (light/dark/system) or theme while preview is open.
pub(crate) fn refresh_enlarged_preview_theme(dark: bool) {
    LAST_RESOLVED_DARK.store(dark, Ordering::SeqCst);
    let raw = ACTIVE_ENLARGED_HWND.load(Ordering::SeqCst);
    if raw != 0 && ENLARGED_VISIBLE.load(Ordering::SeqCst) {
        let hwnd = HWND(raw as *mut c_void);
        let _ = unsafe {
            PostMessageW(
                Some(hwnd),
                WM_APP_REFRESH_THEME,
                WPARAM(usize::from(dark)),
                LPARAM(0),
            )
        };
    }
}

#[allow(dead_code)]
pub fn close_enlarged_qr_if_hidden() {
    if !enlarged_qr_visible() {
        hide_enlarged_qr();
    }
}

pub fn close_enlarged_qr() {
    hide_enlarged_qr();
}

struct DibSurface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    width: i32,
    height: i32,
}

impl DibSurface {
    unsafe fn blank(width: u32, height: u32) -> Option<Self> {
        let bytes = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if width == 0 || height == 0 {
            return None;
        }
        let screen_dc = GetDC(None);
        if screen_dc.0.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(Some(screen_dc));
        let _ = ReleaseDC(None, screen_dc);
        if dc.0.is_null() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        if bmp.0.is_null() || bits.is_null() {
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            return None;
        }
        std::ptr::write_bytes(bits.cast::<u8>(), 0, bytes);
        let old = SelectObject(dc, bmp.into());
        Some(Self {
            dc,
            bmp,
            old,
            width: width as i32,
            height: height as i32,
        })
    }

    unsafe fn from_bgra(width: u32, height: u32, bgra: &[u8]) -> Option<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if width == 0 || height == 0 || bgra.len() < expected {
            return None;
        }
        let screen_dc = GetDC(None);
        if screen_dc.0.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(Some(screen_dc));
        let _ = ReleaseDC(None, screen_dc);
        if dc.0.is_null() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        if bmp.0.is_null() || bits.is_null() {
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            return None;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), expected);
        let old = SelectObject(dc, bmp.into());
        Some(Self {
            dc,
            bmp,
            old,
            width: width as i32,
            height: height as i32,
        })
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

fn srgb_to_u8(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn build_frame_bgra(
    card_w: u32,
    card_h: u32,
    inset: u32,
    backdrop: EnlargedPreviewBackdrop,
    dark: bool,
    scale: f64,
) -> Vec<u8> {
    let palette = nami::theme::active_theme().palette(dark);
    let bg_r = srgb_to_u8(palette.surface[0]);
    let bg_g = srgb_to_u8(palette.surface[1]);
    let bg_b = srgb_to_u8(palette.surface[2]);
    let frame_px = [bg_b, bg_g, bg_r, 0xFF];
    let cw = card_w as usize;
    let ch = card_h as usize;
    let mut out = vec![0u8; cw * ch * 4];
    for px in out.as_chunks_mut::<4>().0 {
        *px = frame_px;
    }

    if backdrop == EnlargedPreviewBackdrop::Checkerboard {
        let tile = (8.0 * scale).round().max(4.0) as usize;
        let a = [
            palette.checkerboard_a[2],
            palette.checkerboard_a[1],
            palette.checkerboard_a[0],
            0xFF,
        ];
        let b = [
            palette.checkerboard_b[2],
            palette.checkerboard_b[1],
            palette.checkerboard_b[0],
            0xFF,
        ];
        let x0 = (inset as usize).min(cw);
        let y0 = (inset as usize).min(ch);
        let x1 = cw.saturating_sub(inset as usize);
        let y1 = ch.saturating_sub(inset as usize);
        for y in y0..y1 {
            let ty = (y - y0) / tile;
            for x in x0..x1 {
                let tx = (x - x0) / tile;
                let idx = (y * cw + x) * 4;
                let col = if (tx + ty).is_multiple_of(2) { a } else { b };
                out[idx..idx + 4].copy_from_slice(&col);
            }
        }
    }

    // Subtle 1px outer hairline border matching macOS enlarged card chrome.
    let border_alpha = if dark { 0.16 } else { 0.12 };
    let ink_r = srgb_to_u8(palette.ink[0]);
    let ink_g = srgb_to_u8(palette.ink[1]);
    let ink_b = srgb_to_u8(palette.ink[2]);
    let blend = |src: u8, fg: u8| -> u8 {
        (f64::from(src) * (1.0 - border_alpha) + f64::from(fg) * border_alpha).round() as u8
    };
    let border_px = [
        blend(bg_b, ink_b),
        blend(bg_g, ink_g),
        blend(bg_r, ink_r),
        0xFF,
    ];
    for x in 0..cw {
        let top = x * 4;
        out[top..top + 4].copy_from_slice(&border_px);
        if ch > 1 {
            let bot = ((ch - 1) * cw + x) * 4;
            out[bot..bot + 4].copy_from_slice(&border_px);
        }
    }
    for y in 0..ch {
        let left = (y * cw) * 4;
        out[left..left + 4].copy_from_slice(&border_px);
        if cw > 1 {
            let right = (y * cw + (cw - 1)) * 4;
            out[right..right + 4].copy_from_slice(&border_px);
        }
    }
    out
}

/// Converts straight BGRA pixels to premultiplied BGRA for `AlphaBlend` (`AC_SRC_ALPHA`)
/// over the stationary stage checkerboard, or opaque composited BGRA over neutral surface
/// so opaque photos get crisp `HALFTONE` downscaling via `StretchBlt`.
fn prepare_source_bgra(
    image: &EnlargedImageData,
    backdrop: EnlargedPreviewBackdrop,
    dark: bool,
) -> Vec<u8> {
    let w = image.width as usize;
    let h = image.height as usize;
    let mut out = vec![0u8; w * h * 4];
    match backdrop {
        EnlargedPreviewBackdrop::Checkerboard => {
            for (src, dst) in image
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0.iter_mut())
            {
                let a = u16::from(src[3]);
                dst[0] = ((u16::from(src[0]) * a + 127) / 255) as u8;
                dst[1] = ((u16::from(src[1]) * a + 127) / 255) as u8;
                dst[2] = ((u16::from(src[2]) * a + 127) / 255) as u8;
                dst[3] = src[3];
            }
        }
        EnlargedPreviewBackdrop::AdaptiveNeutral => {
            let palette = nami::theme::active_theme().palette(dark);
            let bg = [
                srgb_to_u8(palette.surface[2]),
                srgb_to_u8(palette.surface[1]),
                srgb_to_u8(palette.surface[0]),
            ];
            for (src, dst) in image
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0.iter_mut())
            {
                let a = u16::from(src[3]);
                let inv = 255 - a;
                dst[0] = ((u16::from(src[0]) * a + u16::from(bg[0]) * inv + 127) / 255) as u8;
                dst[1] = ((u16::from(src[1]) * a + u16::from(bg[1]) * inv + 127) / 255) as u8;
                dst[2] = ((u16::from(src[2]) * a + u16::from(bg[2]) * inv + 127) / 255) as u8;
                dst[3] = 0xFF;
            }
        }
    }
    out
}

fn target_anchor_and_work_area(
    host_window: Option<&tauri::Window>,
) -> (Option<RECT>, (i32, i32, i32, i32), f64) {
    let scale = host_window
        .and_then(|w| w.scale_factor().ok())
        .filter(|s| s.is_finite() && *s >= 1.0)
        .unwrap_or(1.0);
    unsafe {
        let anchor_rect = host_window.and_then(|w| w.hwnd().ok()).and_then(|raw| {
            let mut rc = RECT::default();
            GetWindowRect(HWND(raw.0), &mut rc).ok().map(|_| rc)
        });
        let hmon = host_window
            .and_then(|w| w.hwnd().ok())
            .map(|raw| MonitorFromWindow(HWND(raw.0), MONITOR_DEFAULTTONEAREST))
            .filter(|m| !m.0.is_null())
            .unwrap_or_else(|| {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            });
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !hmon.0.is_null() && GetMonitorInfoW(hmon, &mut info).as_bool() {
            let rc = info.rcWork;
            return (
                anchor_rect,
                (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top),
                scale,
            );
        }
        (anchor_rect, (0, 0, 1280, 720), scale)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EnlargedPreviewGeometry {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) card_w: u32,
    pub(crate) card_h: u32,
    pub(crate) inset: u32,
    pub(crate) stage_radius: i32,
    pub(crate) stage_w: u32,
    pub(crate) stage_h: u32,
    /// Image size at `zoom == 1.0` (exact 1:1 readable size in physical pixels).
    pub(crate) doc_w: u32,
    pub(crate) doc_h: u32,
    pub(crate) initial_zoom: f64,
    pub(crate) min_zoom: f64,
    pub(crate) initial_pan_x: f64,
    pub(crate) initial_pan_y: f64,
}

/// Computes the physical window rect, stage dimensions, and zoom bounds for an enlarged
/// preview — 1:1 with macOS `compute_enlarged_image_layout`:
/// - `natural_w`/`natural_h`: for vectors (`vector == true`), logical CSS pixels (scaled by DPI);
///   for bitmaps, physical pixels of the original image.
/// - Single-axis overflow (tall/wide screenshot) opens at `1.0` readable size (top/left-aligned)
///   and allows zooming out to `min_zoom` (fit screen).
/// - Both-axes overflow (4K photo) opens at `min_zoom` (fit screen) while keeping `1.0` as
///   actual 1:1 resolution (`1` key).
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_enlarged_window_bounds_for_anchor(
    natural_w: f64,
    natural_h: f64,
    vector: bool,
    scale: f64,
    anchor_rect: Option<(i32, i32, i32, i32)>,
    work_x: i32,
    work_y: i32,
    work_w: i32,
    work_h: i32,
) -> EnlargedPreviewGeometry {
    let scale = if scale.is_finite() && scale >= 1.0 {
        scale
    } else {
        1.0
    };
    let inset = (ENLARGED_PREVIEW_INSET_LOGICAL * scale).round().max(2.0) as u32;
    let stage_radius = (ENLARGED_PREVIEW_STAGE_RADIUS_LOGICAL * scale)
        .round()
        .max(2.0) as i32;
    let min_card = (ENLARGED_PREVIEW_MIN_CARD_LOGICAL * scale)
        .round()
        .max(120.0) as u32;
    let margin = (ENLARGED_PREVIEW_MARGIN_LOGICAL * scale).round() as i32;

    let max_card_w = ((f64::from(work_w.max(320)) * ENLARGED_PREVIEW_SCREEN_RATIO).round() as u32)
        .min(
            (work_w.max(320) as u32)
                .saturating_sub(margin.unsigned_abs() * 2)
                .max(min_card),
        )
        .max(min_card);
    let max_card_h = ((f64::from(work_h.max(320)) * ENLARGED_PREVIEW_SCREEN_RATIO).round() as u32)
        .min(
            (work_h.max(320) as u32)
                .saturating_sub(margin.unsigned_abs() * 2)
                .max(min_card),
        )
        .max(min_card);
    let max_stage_w = f64::from(max_card_w.saturating_sub(inset * 2).max(64));
    let max_stage_h = f64::from(max_card_h.saturating_sub(inset * 2).max(64));

    let full_w = if vector {
        (natural_w.max(1.0) * scale).round().max(1.0)
    } else {
        natural_w.round().max(1.0)
    };
    let full_h = if vector {
        (natural_h.max(1.0) * scale).round().max(1.0)
    } else {
        natural_h.round().max(1.0)
    };

    let (card_w, card_h, doc_w, doc_h, initial_zoom, min_zoom, top_align_y, left_align_x) =
        if vector {
            let min_side_target = ENLARGED_PREVIEW_SVG_MIN_SIDE_LOGICAL * scale;
            let min_side = full_w.min(full_h);
            let desired = if min_side < min_side_target {
                min_side_target / min_side
            } else {
                1.0
            };
            let fit = (max_stage_w / full_w).min(max_stage_h / full_h);
            let eff = desired.min(fit);
            let draw_w = (full_w * eff).round().max(1.0) as u32;
            let draw_h = (full_h * eff).round().max(1.0) as u32;
            let cw = (draw_w + inset * 2).max(min_card).min(max_card_w);
            let ch = (draw_h + inset * 2).max(min_card).min(max_card_h);
            (cw, ch, draw_w, draw_h, 1.0, 1.0, false, false)
        } else {
            let up_target = ENLARGED_PREVIEW_BITMAP_UP_TARGET_LOGICAL * scale;
            let max_side = full_w.max(full_h);
            let overflow_w = full_w > max_stage_w + 0.5;
            let overflow_h = full_h > max_stage_h + 0.5;

            if max_side < up_target && !overflow_w && !overflow_h {
                // Small bitmap: gently upscale up to 2x for readability (matching macOS).
                let eff = (up_target / max_side)
                    .min(ENLARGED_PREVIEW_BITMAP_MAX_UPSCALE)
                    .min((max_stage_w / full_w).min(max_stage_h / full_h));
                let draw_w = (full_w * eff).round().max(1.0) as u32;
                let draw_h = (full_h * eff).round().max(1.0) as u32;
                let cw = (draw_w + inset * 2).max(min_card).min(max_card_w);
                let ch = (draw_h + inset * 2).max(min_card).min(max_card_h);
                (cw, ch, draw_w, draw_h, 1.0, 1.0, false, false)
            } else if overflow_w && overflow_h {
                // Both-axes overflow (e.g. 4K photo): open fitted while keeping 1:1 doc size.
                let fit = (max_stage_w / full_w)
                    .min(max_stage_h / full_h)
                    .clamp(0.05, 1.0);
                let fit_w = (full_w * fit).round().max(1.0) as u32;
                let fit_h = (full_h * fit).round().max(1.0) as u32;
                let cw = (fit_w + inset * 2).max(min_card).min(max_card_w);
                let ch = (fit_h + inset * 2).max(min_card).min(max_card_h);
                let sw = f64::from(cw.saturating_sub(inset * 2).max(1));
                let sh = f64::from(ch.saturating_sub(inset * 2).max(1));
                let min_z = (sw / full_w).min(sh / full_h).clamp(0.05, 1.0);
                (
                    cw,
                    ch,
                    full_w as u32,
                    full_h as u32,
                    min_z,
                    min_z,
                    false,
                    false,
                )
            } else if overflow_w || overflow_h {
                // Single-axis overflow (long/ultra-wide screenshot): open at exact 1:1 readable
                // size aligned to top/left, while allowing zoom-out down to fit-screen.
                let cw = (full_w.min(max_stage_w).round() as u32 + inset * 2)
                    .max(min_card)
                    .min(max_card_w);
                let ch = (full_h.min(max_stage_h).round() as u32 + inset * 2)
                    .max(min_card)
                    .min(max_card_h);
                let sw = f64::from(cw.saturating_sub(inset * 2).max(1));
                let sh = f64::from(ch.saturating_sub(inset * 2).max(1));
                let min_z = (sw / full_w).min(sh / full_h).clamp(0.05, 1.0);
                (
                    cw,
                    ch,
                    full_w as u32,
                    full_h as u32,
                    1.0,
                    min_z,
                    overflow_h,
                    overflow_w,
                )
            } else {
                // Standard bitmap (<= 88% screen): exact 1:1 clarity.
                let draw_w = full_w as u32;
                let draw_h = full_h as u32;
                let cw = (draw_w + inset * 2).max(min_card).min(max_card_w);
                let ch = (draw_h + inset * 2).max(min_card).min(max_card_h);
                (cw, ch, draw_w, draw_h, 1.0, 1.0, false, false)
            }
        };

    let stage_w = card_w.saturating_sub(inset * 2).max(1);
    let stage_h = card_h.saturating_sub(inset * 2).max(1);

    let init_scaled_w = f64::from(doc_w) * initial_zoom;
    let init_scaled_h = f64::from(doc_h) * initial_zoom;
    let initial_pan_x = if left_align_x {
        clamp_pan(
            (init_scaled_w - f64::from(stage_w)) * 0.5,
            init_scaled_w,
            f64::from(stage_w),
        )
    } else {
        0.0
    };
    let initial_pan_y = if top_align_y {
        clamp_pan(
            (init_scaled_h - f64::from(stage_h)) * 0.5,
            init_scaled_h,
            f64::from(stage_h),
        )
    } else {
        0.0
    };

    let (target_x, target_y, target_w, target_h) =
        anchor_rect.unwrap_or((work_x, work_y, work_w, work_h));
    let raw_x = target_x + (target_w - card_w as i32) / 2;
    let raw_y = target_y + (target_h - card_h as i32) / 2;
    let min_x = work_x + margin;
    let max_x = (work_x + work_w - card_w as i32 - margin).max(min_x);
    let min_y = work_y + margin;
    let max_y = (work_y + work_h - card_h as i32 - margin).max(min_y);
    let x = raw_x.clamp(min_x, max_x);
    let y = raw_y.clamp(min_y, max_y);

    EnlargedPreviewGeometry {
        x,
        y,
        card_w,
        card_h,
        inset,
        stage_radius,
        stage_w,
        stage_h,
        doc_w,
        doc_h,
        initial_zoom,
        min_zoom,
        initial_pan_x,
        initial_pan_y,
    }
}

fn clamp_pan(pan: f64, scaled_dim: f64, stage_dim: f64) -> f64 {
    let overflow = (scaled_dim - stage_dim).max(0.0);
    if overflow <= 0.5 {
        0.0
    } else {
        pan.clamp(-overflow * 0.5, overflow * 0.5)
    }
}

struct PreviewWindowState {
    session_id: u64,
    frame_surface: DibSurface,
    back_surface: DibSurface,
    source_surface: DibSurface,
    raw_image_bgra: Vec<u8>,
    raw_image_w: u32,
    raw_image_h: u32,
    backdrop: EnlargedPreviewBackdrop,
    scale: f64,
    geom: EnlargedPreviewGeometry,
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    dragging: bool,
    drag_moved: bool,
    drag_start_pt: POINT,
    drag_start_pan: (f64, f64),
    closing_internally: bool,
    suppress_callback: bool,
    dismissed_outside: bool,
}

impl PreviewWindowState {
    fn is_pannable(&self) -> bool {
        f64::from(self.geom.doc_w) * self.zoom > f64::from(self.geom.stage_w) + 1.5
            || f64::from(self.geom.doc_h) * self.zoom > f64::from(self.geom.stage_h) + 1.5
    }

    fn set_zoom_at(&mut self, next_zoom: f64, anchor_stage: Option<(f64, f64)>) {
        let mut clamped = next_zoom.clamp(self.geom.min_zoom, ENLARGED_PREVIEW_MAX_MAGNIFICATION);
        if (clamped - 1.0).abs() <= 0.025 && self.geom.min_zoom <= 1.0 {
            clamped = 1.0;
        } else if (clamped - self.geom.min_zoom).abs() <= 0.015 {
            clamped = self.geom.min_zoom;
        }
        let old_zoom = self.zoom.max(0.01);
        let ratio = clamped / old_zoom;
        let stage_w = f64::from(self.geom.stage_w);
        let stage_h = f64::from(self.geom.stage_h);
        let (ax, ay) = anchor_stage.unwrap_or((stage_w * 0.5, stage_h * 0.5));
        let dx_from_center = ax - stage_w * 0.5;
        let dy_from_center = ay - stage_h * 0.5;
        // Keep the image point directly under `(ax, ay)` stationary while scaling.
        let next_pan_x = dx_from_center + (self.pan_x - dx_from_center) * ratio;
        let next_pan_y = dy_from_center + (self.pan_y - dy_from_center) * ratio;
        self.zoom = clamped;
        let scaled_w = f64::from(self.geom.doc_w) * self.zoom;
        let scaled_h = f64::from(self.geom.doc_h) * self.zoom;
        self.pan_x = clamp_pan(next_pan_x, scaled_w, stage_w);
        self.pan_y = clamp_pan(next_pan_y, scaled_h, stage_h);
    }

    fn pan_by(&mut self, dx: f64, dy: f64) -> bool {
        let scaled_w = f64::from(self.geom.doc_w) * self.zoom;
        let scaled_h = f64::from(self.geom.doc_h) * self.zoom;
        let next_x = clamp_pan(self.pan_x + dx, scaled_w, f64::from(self.geom.stage_w));
        let next_y = clamp_pan(self.pan_y + dy, scaled_h, f64::from(self.geom.stage_h));
        let changed = (next_x - self.pan_x).abs() > 0.25 || (next_y - self.pan_y).abs() > 0.25;
        self.pan_x = next_x;
        self.pan_y = next_y;
        changed
    }

    unsafe fn refresh_theme(&mut self, hwnd: HWND, dark: bool) {
        let dark_attr = u32::from(dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_attr as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let frame_bgra = build_frame_bgra(
            self.geom.card_w,
            self.geom.card_h,
            self.geom.inset,
            self.backdrop,
            dark,
            self.scale,
        );
        if let Some(frame_surface) =
            DibSurface::from_bgra(self.geom.card_w, self.geom.card_h, &frame_bgra)
        {
            self.frame_surface = frame_surface;
        }
        if self.backdrop == EnlargedPreviewBackdrop::AdaptiveNeutral {
            let image = EnlargedImageData {
                width: self.raw_image_w,
                height: self.raw_image_h,
                bgra: self.raw_image_bgra.clone(),
            };
            let source_bgra = prepare_source_bgra(&image, self.backdrop, dark);
            if let Some(source_surface) =
                DibSurface::from_bgra(self.raw_image_w, self.raw_image_h, &source_bgra)
            {
                self.source_surface = source_surface;
            }
        }
        let _ = InvalidateRect(Some(hwnd), None, false);
    }

    unsafe fn paint(&self, hdc: HDC) {
        let back_dc = self.back_surface.dc;
        // 1. Copy card frame + static 8pt stage checkerboard into offscreen back buffer.
        let _ = BitBlt(
            back_dc,
            0,
            0,
            self.frame_surface.width,
            self.frame_surface.height,
            Some(self.frame_surface.dc),
            0,
            0,
            SRCCOPY,
        );

        let inset = self.geom.inset as i32;
        let stage_w = f64::from(self.geom.stage_w);
        let stage_h = f64::from(self.geom.stage_h);
        let scaled_w = (f64::from(self.geom.doc_w) * self.zoom).max(1.0);
        let scaled_h = (f64::from(self.geom.doc_h) * self.zoom).max(1.0);

        let dst_left_f = (stage_w - scaled_w) * 0.5 + self.pan_x;
        let dst_top_f = (stage_h - scaled_h) * 0.5 + self.pan_y;

        let vis_left = dst_left_f.max(0.0);
        let vis_top = dst_top_f.max(0.0);
        let vis_right = (dst_left_f + scaled_w).min(stage_w);
        let vis_bottom = (dst_top_f + scaled_h).min(stage_h);

        if vis_right > vis_left && vis_bottom > vis_top {
            let src_w_total = f64::from(self.source_surface.width.max(1));
            let src_h_total = f64::from(self.source_surface.height.max(1));
            let src_x = ((vis_left - dst_left_f) / scaled_w * src_w_total)
                .floor()
                .clamp(0.0, src_w_total - 1.0) as i32;
            let src_y = ((vis_top - dst_top_f) / scaled_h * src_h_total)
                .floor()
                .clamp(0.0, src_h_total - 1.0) as i32;
            let src_w = (((vis_right - vis_left) / scaled_w) * src_w_total)
                .ceil()
                .clamp(1.0, src_w_total - f64::from(src_x)) as i32;
            let src_h = (((vis_bottom - vis_top) / scaled_h) * src_h_total)
                .ceil()
                .clamp(1.0, src_h_total - f64::from(src_y)) as i32;

            let dst_x = inset + vis_left.round() as i32;
            let dst_y = inset + vis_top.round() as i32;
            let dst_w = (vis_right - vis_left).round().max(1.0) as i32;
            let dst_h = (vis_bottom - vis_top).round().max(1.0) as i32;

            // 2. Apply 6pt inner stage rounded clip matching macOS NamiPreviewStageView.
            let r = self.geom.stage_radius * 2;
            let clip_rgn = CreateRoundRectRgn(
                inset,
                inset,
                inset + self.geom.stage_w as i32 + 1,
                inset + self.geom.stage_h as i32 + 1,
                r,
                r,
            );
            if !clip_rgn.0.is_null() {
                let _ = SelectClipRgn(back_dc, Some(clip_rgn));
            }

            if self.backdrop == EnlargedPreviewBackdrop::Checkerboard {
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = AlphaBlend(
                    back_dc,
                    dst_x,
                    dst_y,
                    dst_w,
                    dst_h,
                    self.source_surface.dc,
                    src_x,
                    src_y,
                    src_w,
                    src_h,
                    blend,
                );
            } else {
                let _ = SetStretchBltMode(back_dc, HALFTONE);
                let _ = SetBrushOrgEx(back_dc, 0, 0, None);
                let _ = StretchBlt(
                    back_dc,
                    dst_x,
                    dst_y,
                    dst_w,
                    dst_h,
                    Some(self.source_surface.dc),
                    src_x,
                    src_y,
                    src_w,
                    src_h,
                    SRCCOPY,
                );
            }

            if !clip_rgn.0.is_null() {
                let _ = SelectClipRgn(back_dc, None);
                let _ = DeleteObject(clip_rgn.into());
            }
        }

        // 3. Single flicker-free commit to screen DC.
        let _ = BitBlt(
            hdc,
            0,
            0,
            self.back_surface.width,
            self.back_surface.height,
            Some(back_dc),
            0,
            0,
            SRCCOPY,
        );
    }
}

unsafe extern "system" fn enlarged_mouse_hook_proc(
    n_code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        let msg = wparam.0 as u32;
        let swallow_up = SWALLOW_NEXT_UP_MSG.load(Ordering::SeqCst);
        if swallow_up != 0 && msg == swallow_up {
            SWALLOW_NEXT_UP_MSG.store(0, Ordering::SeqCst);
            return LRESULT(1);
        }
        let paired_up = match msg {
            WM_LBUTTONDOWN => Some(WM_LBUTTONUP),
            WM_RBUTTONDOWN => Some(WM_RBUTTONUP),
            WM_MBUTTONDOWN => Some(WM_MBUTTONUP),
            _ => None,
        };
        if let Some(up_msg) = paired_up {
            let raw_preview = ACTIVE_ENLARGED_HWND.load(Ordering::SeqCst);
            if raw_preview != 0 && ENLARGED_VISIBLE.load(Ordering::SeqCst) {
                let preview_hwnd = HWND(raw_preview as *mut c_void);
                let pt = (*(lparam.0 as *const MSLLHOOKSTRUCT)).pt;
                let mut rc = RECT::default();
                let inside_preview = GetWindowRect(preview_hwnd, &mut rc).is_ok()
                    && pt.x >= rc.left
                    && pt.x < rc.right
                    && pt.y >= rc.top
                    && pt.y < rc.bottom;
                if !inside_preview {
                    let target_hwnd = WindowFromPoint(pt);
                    let mut target_pid = 0u32;
                    let mut root_pid = 0u32;
                    if !target_hwnd.0.is_null() {
                        GetWindowThreadProcessId(target_hwnd, Some(&mut target_pid));
                        let root_hwnd = GetAncestor(target_hwnd, GA_ROOT);
                        if !root_hwnd.0.is_null() {
                            GetWindowThreadProcessId(root_hwnd, Some(&mut root_pid));
                        }
                    }
                    let own_pid = std::process::id();
                    if target_pid == own_pid || root_pid == own_pid {
                        SWALLOW_NEXT_UP_MSG.store(up_msg, Ordering::SeqCst);
                        let _ = PostMessageW(
                            Some(preview_hwnd),
                            WM_APP_DISMISS_INTERNAL,
                            WPARAM(0),
                            LPARAM(0),
                        );
                        return LRESULT(1);
                    }
                    let _ = PostMessageW(
                        Some(preview_hwnd),
                        WM_APP_DISMISS_OUTSIDE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }
    CallNextHookEx(None, n_code, wparam, lparam)
}

unsafe extern "system" fn enlarged_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return LRESULT(0);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PreviewWindowState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.0.is_null() {
                state.paint(hdc);
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let cursor_id = if state.dragging && state.is_pannable() {
                IDC_SIZEALL
            } else if state.is_pannable() {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            if let Ok(cursor) = LoadCursorW(None, cursor_id) {
                let _ = SetCursor(Some(cursor));
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_APP_REFRESH_THEME => {
            let dark = wparam.0 != 0;
            state.refresh_theme(hwnd, dark);
            LRESULT(0)
        }
        WM_APP_DISMISS_INTERNAL => {
            if !state.closing_internally {
                state.closing_internally = true;
                state.dismissed_outside = false;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_DISMISS_OUTSIDE => {
            if !state.closing_internally {
                state.closing_internally = true;
                state.dismissed_outside = true;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active_state = (wparam.0 & 0xFFFF) as u32;
            // Ignore synchronous WA_INACTIVE fired inside our own DestroyWindow calls.
            if active_state == WA_INACTIVE && !state.closing_internally {
                state.closing_internally = true;
                state.dismissed_outside = true;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            if key == VK_ESCAPE.0 || key == VK_SPACE.0 || key == VK_RETURN.0 {
                if !state.closing_internally {
                    state.closing_internally = true;
                    state.dismissed_outside = false;
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            let next_zoom = match key {
                k if k == VK_OEM_PLUS.0 || k == 0x6B /* VK_ADD */ => Some(state.zoom * 1.25),
                k if k == VK_OEM_MINUS.0 || k == 0x6D /* VK_SUBTRACT */ => Some(state.zoom / 1.25),
                0x30 /* '0' */ | 0x60 /* NUMPAD0 */ => Some(state.geom.min_zoom),
                0x31 /* '1' */ | 0x61 /* NUMPAD1 */ => Some(1.0),
                _ => None,
            };
            if let Some(zoom) = next_zoom {
                state.set_zoom_at(zoom, None);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let keys = wparam.0 & 0xFFFF;
            let delta = ((wparam.0 >> 16) as i16) as f64 / 120.0;
            if delta.abs() > 0.01 {
                if (keys & MK_CONTROL_MASK) != 0 {
                    // Pointer-anchored zoom (supports both Ctrl+Wheel and Precision Touchpad pinch).
                    let mut pt = POINT {
                        x: (lparam.0 & 0xFFFF) as i16 as i32,
                        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                    };
                    let anchor = if ScreenToClient(hwnd, &mut pt).as_bool() {
                        Some((
                            f64::from(pt.x - state.geom.inset as i32),
                            f64::from(pt.y - state.geom.inset as i32),
                        ))
                    } else {
                        None
                    };
                    let factor = 1.25_f64.powf(delta);
                    state.set_zoom_at(state.zoom * factor, anchor);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                } else if state.is_pannable() {
                    let step = delta * ENLARGED_PREVIEW_WHEEL_PAN_LOGICAL * state.scale;
                    let changed = if (keys & MK_SHIFT_MASK) != 0 {
                        state.pan_by(step, 0.0)
                    } else {
                        state.pan_by(0.0, step)
                    };
                    if changed {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f64 / 120.0;
            if delta.abs() > 0.01 && state.is_pannable() {
                let step = -delta * ENLARGED_PREVIEW_WHEEL_PAN_LOGICAL * state.scale;
                if state.pan_by(step, 0.0) {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            state.dragging = true;
            state.drag_moved = false;
            state.drag_start_pt = pt;
            state.drag_start_pan = (state.pan_x, state.pan_y);
            if state.is_pannable() {
                SetCapture(hwnd);
                if let Ok(cursor) = LoadCursorW(None, IDC_SIZEALL) {
                    let _ = SetCursor(Some(cursor));
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.dragging && state.is_pannable() {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let dx = f64::from(pt.x - state.drag_start_pt.x);
                let dy = f64::from(pt.y - state.drag_start_pt.y);
                if !state.drag_moved && dx.hypot(dy) > ENLARGED_PREVIEW_DRAG_THRESHOLD_PX {
                    state.drag_moved = true;
                }
                if state.drag_moved {
                    let scaled_w = f64::from(state.geom.doc_w) * state.zoom;
                    let scaled_h = f64::from(state.geom.doc_h) * state.zoom;
                    state.pan_x = clamp_pan(
                        state.drag_start_pan.0 + dx,
                        scaled_w,
                        f64::from(state.geom.stage_w),
                    );
                    state.pan_y = clamp_pan(
                        state.drag_start_pan.1 + dy,
                        scaled_h,
                        f64::from(state.geom.stage_h),
                    );
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let was_drag = state.drag_moved;
            state.dragging = false;
            state.drag_moved = false;
            let _ = ReleaseCapture();
            if !was_drag && !state.closing_internally {
                state.closing_internally = true;
                state.dismissed_outside = false;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if !state.closing_internally {
                state.closing_internally = true;
                state.dismissed_outside = false;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if !state.closing_internally {
                state.closing_internally = true;
                state.suppress_callback = true;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if ACTIVE_ENLARGED_SESSION.load(Ordering::SeqCst) == state.session_id {
                ACTIVE_ENLARGED_HWND.store(0, Ordering::SeqCst);
                ENLARGED_VISIBLE.store(false, Ordering::SeqCst);
                uninstall_mouse_hook_if_current(state.session_id);
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn show_enlarged_image(
    image: &EnlargedImageData,
    options: EnlargedImageOptions,
    host_window: Option<&tauri::Window>,
    on_dismiss: impl FnOnce(bool) + Send + 'static,
) -> Result<(), String> {
    if image.width == 0 || image.height == 0 || image.bgra.is_empty() {
        return Err("clipboard_image_invalid".into());
    }
    hide_enlarged_qr();

    let (anchor_rect, (work_x, work_y, work_w, work_h), scale) =
        target_anchor_and_work_area(host_window);
    let anchor_tuple =
        anchor_rect.map(|rc| (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top));
    let natural_w = if options.natural_width.is_finite() && options.natural_width > 0.0 {
        options.natural_width
    } else {
        f64::from(image.width)
    };
    let natural_h = if options.natural_height.is_finite() && options.natural_height > 0.0 {
        options.natural_height
    } else {
        f64::from(image.height)
    };
    let geom = compute_enlarged_window_bounds_for_anchor(
        natural_w,
        natural_h,
        options.vector,
        scale,
        anchor_tuple,
        work_x,
        work_y,
        work_w,
        work_h,
    );
    let dark = host_window
        .and_then(|win| {
            win.app_handle()
                .try_state::<crate::AppState>()
                .map(|state| resolve_dark_appearance(*nami::lock_or_recover(&state.appearance)))
        })
        .unwrap_or_else(system_uses_dark_theme);
    LAST_RESOLVED_DARK.store(dark, Ordering::SeqCst);

    let frame_bgra = build_frame_bgra(
        geom.card_w,
        geom.card_h,
        geom.inset,
        options.backdrop,
        dark,
        scale,
    );
    let source_bgra = prepare_source_bgra(image, options.backdrop, dark);
    let raw_image_bgra = if options.backdrop == EnlargedPreviewBackdrop::AdaptiveNeutral {
        image.bgra.clone()
    } else {
        Vec::new()
    };
    let src_w = image.width;
    let src_h = image.height;
    let backdrop = options.backdrop;
    let session_id = ACTIVE_ENLARGED_SESSION.fetch_add(1, Ordering::SeqCst) + 1;
    ENLARGED_VISIBLE.store(true, Ordering::SeqCst);

    let mut on_dismiss_slot = Some(Box::new(on_dismiss));
    std::thread::Builder::new()
        .name("nami-enlarged-preview".into())
        .spawn(move || unsafe {
            let Some(frame_surface) = DibSurface::from_bgra(geom.card_w, geom.card_h, &frame_bgra)
            else {
                if ACTIVE_ENLARGED_SESSION.load(Ordering::SeqCst) == session_id {
                    ENLARGED_VISIBLE.store(false, Ordering::SeqCst);
                }
                if let Some(cb) = on_dismiss_slot.take() {
                    cb(false);
                }
                return;
            };
            let Some(back_surface) = DibSurface::blank(geom.card_w, geom.card_h) else {
                if ACTIVE_ENLARGED_SESSION.load(Ordering::SeqCst) == session_id {
                    ENLARGED_VISIBLE.store(false, Ordering::SeqCst);
                }
                if let Some(cb) = on_dismiss_slot.take() {
                    cb(false);
                }
                return;
            };
            let Some(source_surface) = DibSurface::from_bgra(src_w, src_h, &source_bgra) else {
                if ACTIVE_ENLARGED_SESSION.load(Ordering::SeqCst) == session_id {
                    ENLARGED_VISIBLE.store(false, Ordering::SeqCst);
                }
                if let Some(cb) = on_dismiss_slot.take() {
                    cb(false);
                }
                return;
            };
            let mut state = PreviewWindowState {
                session_id,
                frame_surface,
                back_surface,
                source_surface,
                raw_image_bgra,
                raw_image_w: src_w,
                raw_image_h: src_h,
                backdrop,
                scale,
                geom,
                zoom: geom.initial_zoom,
                pan_x: geom.initial_pan_x,
                pan_y: geom.initial_pan_y,
                dragging: false,
                drag_moved: false,
                drag_start_pt: POINT::default(),
                drag_start_pan: (0.0, 0.0),
                closing_internally: false,
                suppress_callback: false,
                dismissed_outside: false,
            };
            let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let class_name = w!("NamiEnlargedPreviewWindow");
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                lpfnWndProc: Some(enlarged_wndproc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassW(&wc);

            // Create hidden first so DWM rounded corners & dark mode are configured before
            // the first painted frame (prevents square-corner flash).
            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class_name,
                w!("NamiPreview"),
                WS_POPUP,
                geom.x,
                geom.y,
                geom.card_w as i32,
                geom.card_h as i32,
                None,
                Some(HMENU::default()),
                Some(hinstance),
                Some((&mut state as *mut PreviewWindowState).cast::<c_void>()),
            ) else {
                if ACTIVE_ENLARGED_SESSION.load(Ordering::SeqCst) == session_id {
                    ENLARGED_VISIBLE.store(false, Ordering::SeqCst);
                }
                if let Some(cb) = on_dismiss_slot.take() {
                    cb(false);
                }
                return;
            };

            if ACTIVE_ENLARGED_SESSION.load(Ordering::SeqCst) != session_id {
                state.closing_internally = true;
                state.suppress_callback = true;
                let _ = DestroyWindow(hwnd);
                return;
            }

            let corner = DWMWCP_ROUND.0 as u32;
            let dark_attr = u32::from(dark);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_attr as *const u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            );

            ACTIVE_ENLARGED_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
            SWALLOW_NEXT_UP_MSG.store(0, Ordering::SeqCst);
            if let Ok(hook) = SetWindowsHookExW(
                WH_MOUSE_LL,
                Some(enlarged_mouse_hook_proc),
                Some(hinstance),
                0,
            ) {
                let prev = ACTIVE_MOUSE_HOOK.swap(hook.0 as isize, Ordering::SeqCst);
                if prev != 0 {
                    let _ = UnhookWindowsHookEx(HHOOK(prev as *mut c_void));
                }
            }

            let _ = ShowWindow(hwnd, SW_SHOW);
            activate_hwnd_foreground(hwnd);
            let _ = InvalidateRect(Some(hwnd), None, false);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if ACTIVE_ENLARGED_SESSION.load(Ordering::SeqCst) == session_id {
                ACTIVE_ENLARGED_HWND.store(0, Ordering::SeqCst);
                ENLARGED_VISIBLE.store(false, Ordering::SeqCst);
                uninstall_mouse_hook_if_current(session_id);
            }
            if !state.suppress_callback {
                if let Some(cb) = on_dismiss_slot.take() {
                    cb(state.dismissed_outside);
                }
            }
        })
        .map_err(|_| "image_enlarge_failed".to_owned())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enlarged_preview_anchors_over_host_and_clamps_to_work_area() {
        let g = compute_enlarged_window_bounds_for_anchor(
            400.0,
            300.0,
            false,
            1.0,
            Some((100, 100, 380, 600)),
            0,
            0,
            1920,
            1040,
        );
        assert_eq!(g.doc_w, 400);
        assert_eq!(g.doc_h, 300);
        assert_eq!(g.initial_zoom, 1.0);
        assert_eq!(g.min_zoom, 1.0);
        // Anchored over host center (290, 400): card is 408x308 -> (86, 246).
        assert_eq!(g.x, 86);
        assert_eq!(g.y, 246);
    }

    #[test]
    fn enlarged_preview_opens_tall_screenshot_at_1to1_top_aligned_and_4k_fitted() {
        // Tall single-axis screenshot (600x3000 on 1920x1040 work area).
        let tall = compute_enlarged_window_bounds_for_anchor(
            600.0, 3000.0, false, 1.0, None, 0, 0, 1920, 1040,
        );
        assert_eq!(tall.doc_w, 600);
        assert_eq!(tall.doc_h, 3000);
        assert_eq!(tall.initial_zoom, 1.0);
        assert!(tall.min_zoom < 0.5);
        assert!(tall.initial_pan_y > 0.0, "tall screenshot starts at top");

        // Both-axes 4K photo (3840x2160 on 1920x1040 work area).
        let photo = compute_enlarged_window_bounds_for_anchor(
            3840.0, 2160.0, false, 1.0, None, 0, 0, 1920, 1040,
        );
        assert_eq!(photo.doc_w, 3840);
        assert_eq!(photo.doc_h, 2160);
        assert!((photo.initial_zoom - photo.min_zoom).abs() < 1e-6);
        assert!(photo.min_zoom < 0.5);
    }

    #[test]
    fn enlarged_preview_uses_vector_logical_size() {
        let svg = compute_enlarged_window_bounds_for_anchor(
            400.0, 400.0, true, 1.0, None, 0, 0, 1920, 1040,
        );
        assert_eq!(svg.doc_w, 400);
        assert_eq!(svg.doc_h, 400);
    }
}
