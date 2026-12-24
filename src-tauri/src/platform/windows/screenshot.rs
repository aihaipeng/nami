//! Windows 11 interactive virtual-desktop screenshot capture & region selector.
//!
//! Captures the entire virtual desktop (multi-monitor, negative coordinates, Per-Monitor V2 DPI)
//! into a 32bpp top-down DIB before showing a flicker-free double-buffered fullscreen overlay.
//! Selected pixels are cropped directly from the frozen capture buffer and encoded as PNG via WIC.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, InvalidateRect, ReleaseDC,
    SelectObject, SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC, PAINTSTRUCT, PS_SOLID,
    SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassW, SetCursor, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, IDC_CROSS, MSG,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOW,
    WM_CLOSE, WM_CREATE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};

use super::super::CapturedScreenshot;
use super::imaging::encode_bgra_png_bytes;

const MIN_SELECTION_EDGE: i32 = 4;
const MAX_CAPTURE_PIXELS: u64 = nami::clipboard::MAX_LOCAL_IMAGE_PIXELS;

static ACTIVE_SCREENSHOT_HWND: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PixelRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn normalized_selection_rect(
    start_x: i32,
    start_y: i32,
    end_x: i32,
    end_y: i32,
    bounds_w: i32,
    bounds_h: i32,
) -> Option<PixelRect> {
    if bounds_w <= 0 || bounds_h <= 0 {
        return None;
    }
    let left = start_x.min(end_x).clamp(0, bounds_w);
    let right = start_x.max(end_x).clamp(0, bounds_w);
    let top = start_y.min(end_y).clamp(0, bounds_h);
    let bottom = start_y.max(end_y).clamp(0, bounds_h);
    let w = right - left;
    let h = bottom - top;
    if w < MIN_SELECTION_EDGE || h < MIN_SELECTION_EDGE {
        return None;
    }
    Some(PixelRect {
        x: left,
        y: top,
        w,
        h,
    })
}

fn crop_opaque_bgra(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    rect: PixelRect,
) -> Option<(u32, u32, Vec<u8>)> {
    if rect.x < 0 || rect.y < 0 || rect.w <= 0 || rect.h <= 0 {
        return None;
    }
    let rx = rect.x as u32;
    let ry = rect.y as u32;
    let rw = rect.w as u32;
    let rh = rect.h as u32;
    if rx.checked_add(rw)? > src_w || ry.checked_add(rh)? > src_h {
        return None;
    }
    let src_stride = (src_w as usize).checked_mul(4)?;
    let dst_stride = (rw as usize).checked_mul(4)?;
    if src_bgra.len() < src_stride.checked_mul(src_h as usize)? {
        return None;
    }
    let mut out = vec![0u8; dst_stride.checked_mul(rh as usize)?];
    for row in 0..(rh as usize) {
        let src_start = (ry as usize + row) * src_stride + (rx as usize) * 4;
        let dst_start = row * dst_stride;
        out[dst_start..dst_start + dst_stride]
            .copy_from_slice(&src_bgra[src_start..src_start + dst_stride]);
    }
    // GDI BitBlt leaves alpha bytes unspecified/0 on many desktops; normalize to opaque 255.
    for px in out.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    Some((rw, rh, out))
}

struct DibSurface {
    dc: HDC,
    bmp: HBITMAP,
    old_bmp: windows::Win32::Graphics::Gdi::HGDIOBJ,
    bits: *mut u8,
    len: usize,
}

impl DibSurface {
    unsafe fn create(ref_dc: HDC, width: i32, height: i32) -> Option<Self> {
        let dc = CreateCompatibleDC(Some(ref_dc));
        if dc.0.is_null() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        else {
            let _ = DeleteDC(dc);
            return None;
        };
        if bmp.0.is_null() || bits_ptr.is_null() {
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            return None;
        }
        let old_bmp = SelectObject(dc, bmp.into());
        let len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        Some(Self {
            dc,
            bmp,
            old_bmp,
            bits: bits_ptr.cast::<u8>(),
            len,
        })
    }

    fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.bits, self.len) }
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.len) }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old_bmp);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

struct OverlayState {
    width: i32,
    height: i32,
    bright: DibSurface,
    dimmed: DibSurface,
    back: DibSurface,
    dragging: bool,
    start_x: i32,
    start_y: i32,
    curr_x: i32,
    curr_y: i32,
    confirmed: Option<PixelRect>,
}

impl OverlayState {
    fn active_selection(&self) -> Option<PixelRect> {
        if !self.dragging {
            return None;
        }
        normalized_selection_rect(
            self.start_x,
            self.start_y,
            self.curr_x,
            self.curr_y,
            self.width,
            self.height,
        )
    }

    unsafe fn paint(&self, hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.0.is_null() {
            return;
        }
        let _ = BitBlt(
            self.back.dc,
            0,
            0,
            self.width,
            self.height,
            Some(self.dimmed.dc),
            0,
            0,
            SRCCOPY,
        );
        if let Some(sel) = self.active_selection() {
            let _ = BitBlt(
                self.back.dc,
                sel.x,
                sel.y,
                sel.w,
                sel.h,
                Some(self.bright.dc),
                sel.x,
                sel.y,
                SRCCOPY,
            );
            // Crisp 2px accent border around selection.
            let pen = CreatePen(PS_SOLID, 2, COLORREF(0x00F0B45A));
            let old_pen = SelectObject(self.back.dc, pen.into());
            let null_brush = windows::Win32::Graphics::Gdi::GetStockObject(
                windows::Win32::Graphics::Gdi::NULL_BRUSH,
            );
            let old_brush = SelectObject(self.back.dc, null_brush);
            let _ = windows::Win32::Graphics::Gdi::Rectangle(
                self.back.dc,
                sel.x,
                sel.y,
                sel.x + sel.w,
                sel.y + sel.h,
            );
            let _ = SelectObject(self.back.dc, old_brush);
            let _ = SelectObject(self.back.dc, old_pen);
            let _ = DeleteObject(pen.into());

            // Compact pixel dimension badge above (or inside top-left of) selection.
            let label = format!("{} × {}", sel.w, sel.h);
            let mut label_w: Vec<u16> = label.encode_utf16().collect();
            let badge_w = ((label.len() as i32) * 8 + 18).max(76);
            let badge_h = 24;
            let badge_x = sel.x.clamp(4, (self.width - badge_w - 4).max(4));
            let badge_y = if sel.y >= badge_h + 8 {
                sel.y - badge_h - 6
            } else {
                (sel.y + 6).min((self.height - badge_h - 4).max(4))
            };
            let mut badge_rect = RECT {
                left: badge_x,
                top: badge_y,
                right: badge_x + badge_w,
                bottom: badge_y + badge_h,
            };
            let bg_brush = CreateSolidBrush(COLORREF(0x00201C1A));
            let _ = FillRect(self.back.dc, &badge_rect, bg_brush);
            let _ = DeleteObject(bg_brush.into());
            let _ = SetBkMode(self.back.dc, TRANSPARENT);
            let _ = SetTextColor(self.back.dc, COLORREF(0x00F4F4F6));
            let _ = DrawTextW(
                self.back.dc,
                &mut label_w,
                &mut badge_rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
        let _ = BitBlt(
            hdc,
            0,
            0,
            self.width,
            self.height,
            Some(self.back.dc),
            0,
            0,
            SRCCOPY,
        );
        let _ = EndPaint(hwnd, &ps);
    }
}

fn loword_i32(val: usize) -> i32 {
    (val as u16) as i16 as i32
}

fn hiword_i32(val: usize) -> i32 {
    ((val >> 16) as u16) as i16 as i32
}

unsafe extern "system" fn screenshot_wndproc(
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
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *state_ptr;
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            if let Ok(cursor) = LoadCursorW(None, IDC_CROSS) {
                let _ = SetCursor(Some(cursor));
            }
            LRESULT(1)
        }
        WM_PAINT => {
            state.paint(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == usize::from(VK_ESCAPE.0) {
                state.confirmed = None;
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            state.confirmed = None;
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = loword_i32(lparam.0 as usize);
            let y = hiword_i32(lparam.0 as usize);
            state.dragging = true;
            state.start_x = x;
            state.start_y = y;
            state.curr_x = x;
            state.curr_y = y;
            let _ = SetCapture(hwnd);
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.dragging {
                state.curr_x = loword_i32(lparam.0 as usize);
                state.curr_y = hiword_i32(lparam.0 as usize);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if state.dragging {
                let _ = ReleaseCapture();
                state.curr_x = loword_i32(lparam.0 as usize);
                state.curr_y = hiword_i32(lparam.0 as usize);
                let rect = normalized_selection_rect(
                    state.start_x,
                    state.start_y,
                    state.curr_x,
                    state.curr_y,
                    state.width,
                    state.height,
                );
                state.dragging = false;
                if let Some(sel) = rect {
                    state.confirmed = Some(sel);
                    let _ = DestroyWindow(hwnd);
                } else {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            state.confirmed = None;
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            ACTIVE_SCREENSHOT_HWND.store(0, Ordering::SeqCst);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn cancel_interactive_screenshot() {
    let raw = ACTIVE_SCREENSHOT_HWND.load(Ordering::SeqCst);
    if raw != 0 {
        let hwnd = HWND(raw as *mut c_void);
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

pub fn capture_interactive_screenshot() -> Result<Option<CapturedScreenshot>, &'static str> {
    if ACTIVE_SCREENSHOT_HWND.load(Ordering::SeqCst) != 0 {
        return Ok(None);
    }

    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    if vw <= 0 || vh <= 0 || (vw as u64).saturating_mul(vh as u64) > MAX_CAPTURE_PIXELS {
        return Err("screenshot_capture_failed");
    }

    let (selection, raw_bgra) = unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.0.is_null() {
            return Err("screenshot_capture_failed");
        }
        let Some(bright) = DibSurface::create(screen_dc, vw, vh) else {
            let _ = ReleaseDC(None, screen_dc);
            return Err("screenshot_capture_failed");
        };
        let capture_ok = BitBlt(
            bright.dc,
            0,
            0,
            vw,
            vh,
            Some(screen_dc),
            vx,
            vy,
            SRCCOPY | CAPTUREBLT,
        )
        .is_ok();
        let Some(mut dimmed) = DibSurface::create(screen_dc, vw, vh) else {
            let _ = ReleaseDC(None, screen_dc);
            return Err("screenshot_capture_failed");
        };
        let Some(back) = DibSurface::create(screen_dc, vw, vh) else {
            let _ = ReleaseDC(None, screen_dc);
            return Err("screenshot_capture_failed");
        };
        let _ = ReleaseDC(None, screen_dc);
        if !capture_ok {
            return Err("screenshot_capture_failed");
        }

        // Precompute darkened overlay background (52% brightness) for zero-flicker BitBlt painting.
        for (dst, src) in dimmed
            .pixels_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(bright.pixels().as_chunks::<4>().0.iter())
        {
            dst[0] = ((u16::from(src[0]) * 133) >> 8) as u8;
            dst[1] = ((u16::from(src[1]) * 133) >> 8) as u8;
            dst[2] = ((u16::from(src[2]) * 133) >> 8) as u8;
            dst[3] = 255;
        }

        let mut overlay = OverlayState {
            width: vw,
            height: vh,
            bright,
            dimmed,
            back,
            dragging: false,
            start_x: 0,
            start_y: 0,
            curr_x: 0,
            curr_y: 0,
            confirmed: None,
        };

        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("NamiScreenshotOverlayWindow");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(screenshot_wndproc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("NamiScreenshotOverlay"),
            WS_POPUP | WS_VISIBLE,
            vx,
            vy,
            vw,
            vh,
            None,
            Some(HMENU::default()),
            Some(hinstance.into()),
            Some((&mut overlay as *mut OverlayState).cast::<c_void>()),
        ) else {
            return Err("screenshot_capture_failed");
        };

        ACTIVE_SCREENSHOT_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(Some(hwnd), None, false);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        ACTIVE_SCREENSHOT_HWND.store(0, Ordering::SeqCst);

        let confirmed = overlay.confirmed;
        let cropped = confirmed
            .and_then(|sel| crop_opaque_bgra(overlay.bright.pixels(), vw as u32, vh as u32, sel));
        (confirmed, cropped)
    };

    let Some(_) = selection else {
        return Ok(None);
    };
    let Some((width, height, bgra)) = raw_bgra else {
        return Err("screenshot_capture_failed");
    };
    let bytes =
        encode_bgra_png_bytes(width, height, &bgra).map_err(|_| "screenshot_capture_failed")?;
    Ok(Some(CapturedScreenshot {
        bytes,
        width,
        height,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_selection_handles_reverse_drag_clamping_and_tiny_clicks() {
        assert_eq!(normalized_selection_rect(10, 10, 12, 12, 1920, 1080), None);
        assert_eq!(
            normalized_selection_rect(300, 400, 100, 150, 1920, 1080),
            Some(PixelRect {
                x: 100,
                y: 150,
                w: 200,
                h: 250
            })
        );
        assert_eq!(
            normalized_selection_rect(-20, -10, 50, 60, 100, 100),
            Some(PixelRect {
                x: 0,
                y: 0,
                w: 50,
                h: 60
            })
        );
    }

    #[test]
    fn crop_opaque_bgra_slices_exact_region_and_forces_opaque_alpha() {
        let (src_w, src_h) = (4u32, 4u32);
        let mut src = vec![0u8; (src_w * src_h * 4) as usize];
        // Paint pixel (2, 1) with B=10, G=20, R=30, A=0 (simulating GDI zero alpha).
        let idx = (src_w as usize + 2) * 4;
        src[idx..idx + 4].copy_from_slice(&[10, 20, 30, 0]);
        let (cw, ch, out) = crop_opaque_bgra(
            &src,
            src_w,
            src_h,
            PixelRect {
                x: 1,
                y: 1,
                w: 2,
                h: 2,
            },
        )
        .expect("crop");
        assert_eq!((cw, ch), (2, 2));
        // Pixel (2, 1) becomes (1, 0) in cropped buffer -> offset 4.
        assert_eq!(&out[4..8], &[10, 20, 30, 255]);
    }
}
