//! Windows 11 floating enlarged image preview window (1:1 macOS parity).
//!
//! - Anchors centered over the host window (`clipboard` / `translation`), clamped to the
//!   host monitor's work area with a 12pt margin.
//! - Uses the app's active theme palette and resolved light/dark appearance (plus
//!   checkerboard backdrop for transparent images).
//! - Supports `Ctrl+Scroll` and `+`/`-`/`0`/`1` zoom (up to 4x) and click-drag panning
//!   when zoomed, while single-click without drag or `Esc`/`Space` dismisses immediately.
//! - Installs a scoped `WH_MOUSE_LL` hook strictly while visible to mirror macOS's
//!   `NSEvent::addLocalMonitor`: clicking anywhere inside Nami (including the original
//!   thumbnail) dismisses the preview and swallows that click so it never re-triggers
//!   enlarge or triggers accidental row activation; clicking outside Nami dismisses and
//!   passes through to the external app.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use tauri::Manager;
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint,
    GetDC, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MonitorFromWindow, ReleaseDC,
    SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE, VK_OEM_MINUS, VK_OEM_PLUS,
    VK_RETURN, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetAncestor,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx,
    WindowFromPoint, CREATESTRUCTW, CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, GA_ROOT, GWLP_USERDATA,
    HHOOK, HMENU, IDC_ARROW, IDC_SIZEALL, MSG, MSLLHOOKSTRUCT, SW_SHOW, WA_INACTIVE, WH_MOUSE_LL,
    WM_ACTIVATE, WM_APP, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    WS_VISIBLE,
};

use super::super::{EnlargedImageData, EnlargedImageOptions, EnlargedPreviewBackdrop};
use super::dwm::{resolve_dark_appearance, system_uses_dark_theme};

const ENLARGED_PREVIEW_INSET_LOGICAL: f64 = 4.0;
const ENLARGED_PREVIEW_MIN_CARD_LOGICAL: f64 = 120.0;
const ENLARGED_PREVIEW_SCREEN_RATIO: f64 = 0.88;
const ENLARGED_PREVIEW_MARGIN_LOGICAL: f64 = 12.0;
const ENLARGED_PREVIEW_SVG_MIN_SIDE_LOGICAL: f64 = 360.0;
const ENLARGED_PREVIEW_BITMAP_UP_TARGET_LOGICAL: f64 = 320.0;
const ENLARGED_PREVIEW_BITMAP_MAX_UPSCALE: f64 = 2.0;
const ENLARGED_PREVIEW_MAX_MAGNIFICATION: f64 = 4.0;
const ENLARGED_PREVIEW_DRAG_THRESHOLD_PX: f64 = 4.0;

const WM_APP_DISMISS_INTERNAL: u32 = WM_APP + 1;
const WM_APP_DISMISS_OUTSIDE: u32 = WM_APP + 2;

type DismissCallback = Box<dyn FnOnce(bool) + Send + 'static>;

static ENLARGED_VISIBLE: AtomicBool = AtomicBool::new(false);
static ACTIVE_ENLARGED_HWND: AtomicIsize = AtomicIsize::new(0);
static ACTIVE_MOUSE_HOOK: AtomicIsize = AtomicIsize::new(0);
static SWALLOW_NEXT_UP_MSG: AtomicU32 = AtomicU32::new(0);
static DISMISS_SLOT: OnceLock<Mutex<Option<DismissCallback>>> = OnceLock::new();

fn dismiss_slot() -> &'static Mutex<Option<DismissCallback>> {
    DISMISS_SLOT.get_or_init(|| Mutex::new(None))
}

fn uninstall_mouse_hook() {
    let raw = ACTIVE_MOUSE_HOOK.swap(0, Ordering::SeqCst);
    SWALLOW_NEXT_UP_MSG.store(0, Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(raw as *mut c_void));
        }
    }
}

fn fire_dismiss(clicked_outside: bool) {
    ENLARGED_VISIBLE.store(false, Ordering::SeqCst);
    let cb = nami::lock_or_recover(dismiss_slot()).take();
    if let Some(cb) = cb {
        cb(clicked_outside);
    }
}

pub fn enlarged_qr_visible() -> bool {
    ENLARGED_VISIBLE.load(Ordering::SeqCst)
}

pub fn hide_enlarged_qr() {
    ENLARGED_VISIBLE.store(false, Ordering::SeqCst);
    let _ = nami::lock_or_recover(dismiss_slot()).take();
    let raw = ACTIVE_ENLARGED_HWND.load(Ordering::SeqCst);
    if raw != 0 {
        let hwnd = HWND(raw as *mut c_void);
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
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

fn composite_source_over_backdrop(
    image: &EnlargedImageData,
    backdrop: EnlargedPreviewBackdrop,
    dark: bool,
    scale: f64,
) -> Vec<u8> {
    let palette = nami::theme::active_theme().palette(dark);
    let bg_r = srgb_to_u8(palette.surface[0]);
    let bg_g = srgb_to_u8(palette.surface[1]);
    let bg_b = srgb_to_u8(palette.surface[2]);
    let tile = (8.0 * scale).round().max(4.0) as usize;
    let check_a = [
        palette.checkerboard_a[2],
        palette.checkerboard_a[1],
        palette.checkerboard_a[0],
    ];
    let check_b = [
        palette.checkerboard_b[2],
        palette.checkerboard_b[1],
        palette.checkerboard_b[0],
    ];
    let w = image.width as usize;
    let h = image.height as usize;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let ty = y / tile;
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let [sb, sg, sr, sa] = [
                image.bgra[idx],
                image.bgra[idx + 1],
                image.bgra[idx + 2],
                image.bgra[idx + 3],
            ];
            let bg = match backdrop {
                EnlargedPreviewBackdrop::Checkerboard => {
                    if ((x / tile) + ty).is_multiple_of(2) {
                        check_a
                    } else {
                        check_b
                    }
                }
                EnlargedPreviewBackdrop::AdaptiveNeutral => [bg_b, bg_g, bg_r],
            };
            let a = u16::from(sa);
            let inv = 255 - a;
            out[idx] = ((u16::from(sb) * a + u16::from(bg[0]) * inv + 127) / 255) as u8;
            out[idx + 1] = ((u16::from(sg) * a + u16::from(bg[1]) * inv + 127) / 255) as u8;
            out[idx + 2] = ((u16::from(sr) * a + u16::from(bg[2]) * inv + 127) / 255) as u8;
            out[idx + 3] = 0xFF;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EnlargedPreviewGeometry {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) card_w: u32,
    pub(crate) card_h: u32,
    pub(crate) inset: u32,
    pub(crate) stage_w: u32,
    pub(crate) stage_h: u32,
    pub(crate) base_draw_w: u32,
    pub(crate) base_draw_h: u32,
}

/// Computes the physical window rect and stage dimensions for an enlarged preview,
/// anchored to `anchor_rect` (the host clipboard/translation window) and clamped
/// inside the host monitor's work area with a 12pt margin — 1:1 with macOS.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_enlarged_window_bounds_for_anchor(
    img_w: u32,
    img_h: u32,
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
    let min_card = (ENLARGED_PREVIEW_MIN_CARD_LOGICAL * scale)
        .round()
        .max(120.0) as u32;
    let margin = (ENLARGED_PREVIEW_MARGIN_LOGICAL * scale).round() as i32;

    let max_card_w = ((f64::from(work_w.max(320)) * ENLARGED_PREVIEW_SCREEN_RATIO).round() as u32)
        .min(
            (work_w.max(320) as u32)
                .saturating_sub(inset * 2)
                .max(min_card),
        )
        .max(min_card);
    let max_card_h = ((f64::from(work_h.max(320)) * ENLARGED_PREVIEW_SCREEN_RATIO).round() as u32)
        .min(
            (work_h.max(320) as u32)
                .saturating_sub(inset * 2)
                .max(min_card),
        )
        .max(min_card);
    let max_stage_w = max_card_w.saturating_sub(inset * 2).max(64);
    let max_stage_h = max_card_h.saturating_sub(inset * 2).max(64);

    let src_w = f64::from(img_w.max(1));
    let src_h = f64::from(img_h.max(1));
    let fit_scale = (f64::from(max_stage_w) / src_w).min(f64::from(max_stage_h) / src_h);

    let desired_scale = if vector {
        let min_side_target = ENLARGED_PREVIEW_SVG_MIN_SIDE_LOGICAL * scale;
        let min_side = src_w.min(src_h);
        if min_side < min_side_target {
            min_side_target / min_side
        } else {
            1.0
        }
    } else {
        let up_target = ENLARGED_PREVIEW_BITMAP_UP_TARGET_LOGICAL * scale;
        let max_side = src_w.max(src_h);
        if max_side < up_target {
            (up_target / max_side).min(ENLARGED_PREVIEW_BITMAP_MAX_UPSCALE)
        } else {
            1.0
        }
    };
    let effective_scale = desired_scale.min(fit_scale);
    let base_draw_w = (src_w * effective_scale).round().max(1.0) as u32;
    let base_draw_h = (src_h * effective_scale).round().max(1.0) as u32;
    let card_w = (base_draw_w + inset * 2).max(min_card).min(max_card_w);
    let card_h = (base_draw_h + inset * 2).max(min_card).min(max_card_h);
    let stage_w = card_w.saturating_sub(inset * 2).max(1);
    let stage_h = card_h.saturating_sub(inset * 2).max(1);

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
        stage_w,
        stage_h,
        base_draw_w: base_draw_w.min(stage_w),
        base_draw_h: base_draw_h.min(stage_h),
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
    frame_surface: DibSurface,
    source_surface: DibSurface,
    geom: EnlargedPreviewGeometry,
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
    dragging: bool,
    drag_moved: bool,
    drag_start_pt: POINT,
    drag_start_pan: (f64, f64),
    dismissed_outside: bool,
}

impl PreviewWindowState {
    fn is_pannable(&self) -> bool {
        f64::from(self.geom.base_draw_w) * self.zoom > f64::from(self.geom.stage_w) + 2.0
            || f64::from(self.geom.base_draw_h) * self.zoom > f64::from(self.geom.stage_h) + 2.0
    }

    fn set_zoom(&mut self, next_zoom: f64) {
        let clamped = next_zoom.clamp(1.0, ENLARGED_PREVIEW_MAX_MAGNIFICATION);
        let ratio = if self.zoom > 0.01 {
            clamped / self.zoom
        } else {
            1.0
        };
        self.zoom = if (clamped - 1.0).abs() <= 0.02 {
            1.0
        } else {
            clamped
        };
        let scaled_w = f64::from(self.geom.base_draw_w) * self.zoom;
        let scaled_h = f64::from(self.geom.base_draw_h) * self.zoom;
        self.pan_x = clamp_pan(self.pan_x * ratio, scaled_w, f64::from(self.geom.stage_w));
        self.pan_y = clamp_pan(self.pan_y * ratio, scaled_h, f64::from(self.geom.stage_h));
    }

    unsafe fn paint(&self, hdc: HDC) {
        let _ = BitBlt(
            hdc,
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
        let scaled_w = (f64::from(self.geom.base_draw_w) * self.zoom).max(1.0);
        let scaled_h = (f64::from(self.geom.base_draw_h) * self.zoom).max(1.0);

        let dst_left_f = (stage_w - scaled_w) * 0.5 + self.pan_x;
        let dst_top_f = (stage_h - scaled_h) * 0.5 + self.pan_y;

        // Clip destination rect cleanly to the stage area [0..stage_w, 0..stage_h]
        // and map the visible portion back into source pixels.
        let vis_left = dst_left_f.max(0.0);
        let vis_top = dst_top_f.max(0.0);
        let vis_right = (dst_left_f + scaled_w).min(stage_w);
        let vis_bottom = (dst_top_f + scaled_h).min(stage_h);
        if vis_right <= vis_left || vis_bottom <= vis_top {
            return;
        }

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

        let _ = SetStretchBltMode(hdc, HALFTONE);
        let _ = SetBrushOrgEx(hdc, 0, 0, None);
        let _ = StretchBlt(
            hdc,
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
                        // WebView2's `Chrome_RenderWidgetHostHWND` is owned by `msedgewebview2.exe`,
                        // while its root top-level ancestor (`GA_ROOT`) is owned by `Nami.exe`.
                        let root_hwnd = GetAncestor(target_hwnd, GA_ROOT);
                        if !root_hwnd.0.is_null() {
                            GetWindowThreadProcessId(root_hwnd, Some(&mut root_pid));
                        }
                    }
                    let own_pid = std::process::id();
                    if target_pid == own_pid || root_pid == own_pid {
                        // Clicked on Nami's own window (e.g. the original thumbnail or list):
                        // dismiss preview and swallow the click so it cannot re-trigger enlarge.
                        SWALLOW_NEXT_UP_MSG.store(up_msg, Ordering::SeqCst);
                        let _ = PostMessageW(
                            Some(preview_hwnd),
                            WM_APP_DISMISS_INTERNAL,
                            WPARAM(0),
                            LPARAM(0),
                        );
                        return LRESULT(1);
                    }
                    // Clicked outside Nami: dismiss preview and let the external app receive click.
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
        WM_APP_DISMISS_INTERNAL => {
            state.dismissed_outside = false;
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_APP_DISMISS_OUTSIDE => {
            state.dismissed_outside = true;
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active_state = (wparam.0 & 0xFFFF) as u32;
            if active_state == WA_INACTIVE {
                state.dismissed_outside = true;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u16;
            if key == VK_ESCAPE.0 || key == VK_SPACE.0 || key == VK_RETURN.0 {
                state.dismissed_outside = false;
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            let next_zoom = match key {
                k if k == VK_OEM_PLUS.0 || k == 0x6B /* VK_ADD */ => Some(state.zoom * 1.25),
                k if k == VK_OEM_MINUS.0 || k == 0x6D /* VK_SUBTRACT */ => Some(state.zoom / 1.25),
                0x30 /* '0' */ | 0x60 /* NUMPAD0 */ => Some(1.0),
                0x31 /* '1' */ | 0x61 /* NUMPAD1 */ => Some(1.0),
                _ => None,
            };
            if let Some(zoom) = next_zoom {
                state.set_zoom(zoom);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let ctrl_down = (GetKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0;
            if ctrl_down {
                let delta = ((wparam.0 >> 16) as i16) as f64 / 120.0;
                if delta.abs() > 0.01 {
                    let factor = 1.25_f64.powf(delta);
                    state.set_zoom(state.zoom * factor);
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
                    let scaled_w = f64::from(state.geom.base_draw_w) * state.zoom;
                    let scaled_h = f64::from(state.geom.base_draw_h) * state.zoom;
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
            if !was_drag {
                state.dismissed_outside = false;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            state.dismissed_outside = false;
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            ACTIVE_ENLARGED_HWND.store(0, Ordering::SeqCst);
            uninstall_mouse_hook();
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
    let geom = compute_enlarged_window_bounds_for_anchor(
        image.width,
        image.height,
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

    let frame_bgra = build_frame_bgra(
        geom.card_w,
        geom.card_h,
        geom.inset,
        options.backdrop,
        dark,
        scale,
    );
    let source_bgra = composite_source_over_backdrop(image, options.backdrop, dark, scale);
    let src_w = image.width;
    let src_h = image.height;

    *nami::lock_or_recover(dismiss_slot()) = Some(Box::new(on_dismiss));
    ENLARGED_VISIBLE.store(true, Ordering::SeqCst);

    std::thread::Builder::new()
        .name("nami-enlarged-preview".into())
        .spawn(move || unsafe {
            let Some(frame_surface) = DibSurface::from_bgra(geom.card_w, geom.card_h, &frame_bgra)
            else {
                fire_dismiss(false);
                return;
            };
            let Some(source_surface) = DibSurface::from_bgra(src_w, src_h, &source_bgra) else {
                fire_dismiss(false);
                return;
            };
            let mut state = PreviewWindowState {
                frame_surface,
                source_surface,
                geom,
                zoom: 1.0,
                pan_x: 0.0,
                pan_y: 0.0,
                dragging: false,
                drag_moved: false,
                drag_start_pt: POINT::default(),
                drag_start_pan: (0.0, 0.0),
                dismissed_outside: false,
            };
            let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let class_name = w!("NamiEnlargedPreviewWindow");
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                lpfnWndProc: Some(enlarged_wndproc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_ARROW)
                    .or_else(|_| LoadCursorW(None, IDC_SIZEALL))
                    .unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassW(&wc);

            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class_name,
                w!("NamiPreview"),
                WS_POPUP | WS_VISIBLE,
                geom.x,
                geom.y,
                geom.card_w as i32,
                geom.card_h as i32,
                None,
                Some(HMENU::default()),
                Some(hinstance),
                Some((&mut state as *mut PreviewWindowState).cast::<c_void>()),
            ) else {
                fire_dismiss(false);
                return;
            };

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
            let _ = SetForegroundWindow(hwnd);
            let _ = InvalidateRect(Some(hwnd), None, false);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            ACTIVE_ENLARGED_HWND.store(0, Ordering::SeqCst);
            uninstall_mouse_hook();
            fire_dismiss(state.dismissed_outside);
        })
        .map_err(|_| "image_enlarge_failed".to_owned())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enlarged_bounds_follow_host_window_and_clamp_to_work_area() {
        // Anchored to host window on the right side of the monitor: preview centers over host.
        let g = compute_enlarged_window_bounds_for_anchor(
            600,
            400,
            false,
            1.0,
            Some((1200, 180, 500, 640)),
            0,
            0,
            1920,
            1040,
        );
        assert_eq!(g.base_draw_w, 600);
        assert_eq!(g.base_draw_h, 400);
        assert_eq!(g.card_w, 608);
        assert_eq!(g.card_h, 408);
        // Host center is (1450, 500) -> card origin = (1146, 296).
        assert_eq!((g.x, g.y), (1146, 296));

        // Anchored near monitor right edge -> clamps with 12px margin.
        let clamped = compute_enlarged_window_bounds_for_anchor(
            600,
            400,
            false,
            1.0,
            Some((1600, 100, 300, 500)),
            0,
            0,
            1920,
            1040,
        );
        assert_eq!(clamped.x + clamped.card_w as i32, 1920 - 12);

        // Large image fits within 88% of work area.
        let big = compute_enlarged_window_bounds_for_anchor(
            4000, 2000, false, 1.0, None, 0, 0, 1920, 1040,
        );
        assert!(big.card_w <= 1690 && big.card_h <= 916);
        assert!(big.base_draw_w > big.base_draw_h);

        // Small bitmap upscales up to 2x (64 -> 128) for readability.
        let small =
            compute_enlarged_window_bounds_for_anchor(64, 64, false, 1.0, None, 0, 0, 1920, 1040);
        assert_eq!((small.base_draw_w, small.base_draw_h), (128, 128));
    }
}
