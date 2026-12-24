use std::ffi::c_void;
use std::time::Duration;

use nami::model::{
    clamp_window_origin, AppearanceMode, PlacementAnchor, ScreenPoint, ScreenRect,
    WindowPositionMode,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute, DWMSBT_TRANSIENTWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, SetWindowPos,
    GUITHREADINFO, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
};

fn wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn system_uses_dark_theme() -> bool {
    let sub_key = wide_nul(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let value_name = wide_nul("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_key.as_ptr()),
            PCWSTR(value_name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    };
    status.0 == 0 && data == 0
}

pub(crate) fn resolve_dark_appearance(mode: AppearanceMode) -> bool {
    match mode {
        AppearanceMode::Dark => true,
        AppearanceMode::Light => false,
        AppearanceMode::System => system_uses_dark_theme(),
    }
}

fn hwnd_of(window: &tauri::Window) -> Option<HWND> {
    let raw = window.hwnd().ok()?;
    Some(HWND(raw.0))
}

/// Applies native Windows 11 rounded corners, immersive dark mode, and Acrylic backdrop
/// to a frameless floating window (`clipboard` / `translation`). Gracefully degrades on Windows 10.
pub(crate) fn apply_floating_window_chrome(window: &tauri::Window, mode: AppearanceMode) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let dark: u32 = u32::from(resolve_dark_appearance(mode));
    let corner = DWMWCP_ROUND.0 as u32;
    let backdrop = DWMSBT_TRANSIENTWINDOW.0 as u32;
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&backdrop as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Syncs immersive dark title bar on standard decorated windows (such as `settings`).
pub(crate) fn apply_settings_window_chrome(window: &tauri::Window, mode: AppearanceMode) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let dark: u32 = u32::from(resolve_dark_appearance(mode));
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Atomically moves and resizes a window in physical pixels in a single Win32 DWM commit,
/// preventing horizontal jitter when expanding/collapsing the left detail pane.
pub(crate) fn set_window_frame_atomic(
    window: &tauri::Window,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> bool {
    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width.max(1),
            height.max(1),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
        .is_ok()
    }
}

/// Waits for the next DWM desktop composition VSync tick (or sleeps 16ms if DWM is unavailable).
pub(crate) fn wait_vsync_frame() {
    if unsafe { DwmFlush() }.is_err() {
        std::thread::sleep(Duration::from_millis(16));
    }
}

/// Returns the work area (excluding taskbar) of the monitor nearest to `point`,
/// in top-left physical screen coordinates.
pub fn visible_frame_for_point(point: ScreenPoint) -> Option<ScreenRect> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }
    let pt = POINT {
        x: point.x.round() as i32,
        y: point.y.round() as i32,
    };
    unsafe {
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if hmon.0.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut info).as_bool() {
            return None;
        }
        let rc = info.rcWork;
        let width = f64::from(rc.right - rc.left);
        let height = f64::from(rc.bottom - rc.top);
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        Some(ScreenRect {
            x: f64::from(rc.left),
            y: f64::from(rc.top),
            width,
            height,
        })
    }
}

fn current_mouse_point() -> Option<ScreenPoint> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return None;
        }
        Some(ScreenPoint {
            x: f64::from(pt.x),
            y: f64::from(pt.y),
        })
    }
}

fn current_caret_rect() -> Option<ScreenRect> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let thread_id = GetWindowThreadProcessId(fg, None);
        if thread_id == 0 {
            return None;
        }
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(thread_id, &mut gui).is_err() || gui.hwndCaret.0.is_null() {
            return None;
        }
        let rc = gui.rcCaret;
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w <= 0 && h <= 0 {
            return None;
        }
        let mut top_left = POINT {
            x: rc.left,
            y: rc.top,
        };
        let mut bottom_right = POINT {
            x: rc.right,
            y: rc.bottom,
        };
        if !ClientToScreen(gui.hwndCaret, &mut top_left).as_bool()
            || !ClientToScreen(gui.hwndCaret, &mut bottom_right).as_bool()
        {
            return None;
        }
        Some(ScreenRect {
            x: f64::from(top_left.x),
            y: f64::from(top_left.y),
            width: f64::from((bottom_right.x - top_left.x).max(1)),
            height: f64::from((bottom_right.y - top_left.y).max(1)),
        })
    }
}

/// Captures a Windows screen anchor (work area, mouse pointer, and optional Win32 caret)
/// in top-left physical screen coordinates.
pub fn capture_window_anchor(mode: WindowPositionMode) -> Option<PlacementAnchor> {
    let mouse = current_mouse_point();
    let caret = if mode == WindowPositionMode::Cursor {
        current_caret_rect()
    } else {
        None
    };
    let reference = caret
        .map(|rect| ScreenPoint {
            x: rect.x,
            y: rect.y,
        })
        .or(mouse)
        .unwrap_or(ScreenPoint { x: 0.0, y: 0.0 });
    let visible_frame = visible_frame_for_point(reference)?;
    Some(PlacementAnchor {
        visible_frame,
        mouse,
        caret,
    })
}

/// Computes a top-left physical-pixel window origin on Windows for all 4 position modes,
/// clamped inside the target monitor's work area.
pub(crate) fn compute_windows_top_left_origin(
    mode: WindowPositionMode,
    width_phys: f64,
    height_phys: f64,
    scale: f64,
    anchor: Option<PlacementAnchor>,
    saved_origin: Option<ScreenPoint>,
    saved_visible_frame: Option<ScreenRect>,
) -> Option<ScreenPoint> {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    if !width_phys.is_finite()
        || !height_phys.is_finite()
        || width_phys <= 0.0
        || height_phys <= 0.0
    {
        return None;
    }

    let mouse_x_offset = 24.0 * scale;
    let mouse_y_offset = 16.0 * scale;
    let caret_gap = 8.0 * scale;

    if mode == WindowPositionMode::LastPosition {
        if let Some(origin) = saved_origin {
            if let Some(frame) = saved_visible_frame.or_else(|| anchor.map(|a| a.visible_frame)) {
                return clamp_window_origin(origin, width_phys, height_phys, frame);
            }
            if origin.x.is_finite() && origin.y.is_finite() {
                return Some(ScreenPoint {
                    x: origin.x.round(),
                    y: origin.y.round(),
                });
            }
            return None;
        }
        let screen = anchor?.visible_frame;
        let clamped_w = width_phys.min(screen.width);
        let clamped_h = height_phys.min(screen.height);
        return clamp_window_origin(
            ScreenPoint {
                x: screen.x + (screen.width - clamped_w) / 2.0,
                y: screen.y + (screen.height - clamped_h) / 2.0,
            },
            clamped_w,
            clamped_h,
            screen,
        );
    }

    let anchor = anchor?;
    let screen = anchor.visible_frame;
    if screen.width <= 0.0 || screen.height <= 0.0 {
        return None;
    }
    let clamped_w = width_phys.min(screen.width);
    let clamped_h = height_phys.min(screen.height);
    let clamp =
        |x: f64, y: f64| clamp_window_origin(ScreenPoint { x, y }, clamped_w, clamped_h, screen);
    let center = || {
        clamp(
            screen.x + (screen.width - clamped_w) / 2.0,
            screen.y + (screen.height - clamped_h) / 2.0,
        )
    };
    let from_mouse = |mouse: ScreenPoint| clamp(mouse.x - mouse_x_offset, mouse.y - mouse_y_offset);

    match mode {
        WindowPositionMode::LastPosition => None,
        WindowPositionMode::Center => center(),
        WindowPositionMode::Mouse => anchor.mouse.and_then(from_mouse).or_else(center),
        WindowPositionMode::Cursor => {
            if let Some(caret) = anchor.caret {
                let below_y = caret.y + caret.height + caret_gap;
                let above_y = caret.y - caret_gap - clamped_h;
                let space_below = (screen.y + screen.height) - (caret.y + caret.height);
                let space_above = caret.y - screen.y;
                let y = if below_y + clamped_h <= screen.y + screen.height
                    || space_below >= space_above
                {
                    below_y
                } else {
                    above_y
                };
                clamp(caret.x, y)
            } else {
                anchor.mouse.and_then(from_mouse).or_else(center)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_top_left_origin_places_center_mouse_cursor_and_last_position() {
        let screen = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1040.0,
        };
        let anchor = PlacementAnchor {
            visible_frame: screen,
            mouse: Some(ScreenPoint { x: 500.0, y: 300.0 }),
            caret: Some(ScreenRect {
                x: 400.0,
                y: 200.0,
                width: 2.0,
                height: 20.0,
            }),
        };

        assert_eq!(
            compute_windows_top_left_origin(
                WindowPositionMode::Center,
                400.0,
                500.0,
                1.0,
                Some(anchor),
                None,
                None,
            ),
            Some(ScreenPoint { x: 760.0, y: 270.0 })
        );
        assert_eq!(
            compute_windows_top_left_origin(
                WindowPositionMode::Mouse,
                400.0,
                500.0,
                1.0,
                Some(anchor),
                None,
                None,
            ),
            Some(ScreenPoint { x: 476.0, y: 284.0 })
        );
        // Caret at y=200..220 has plenty of space below -> places at 220 + 8 = 228.
        assert_eq!(
            compute_windows_top_left_origin(
                WindowPositionMode::Cursor,
                400.0,
                500.0,
                1.0,
                Some(anchor),
                None,
                None,
            ),
            Some(ScreenPoint { x: 400.0, y: 228.0 })
        );
        // Caret near bottom flips above.
        let bottom_anchor = PlacementAnchor {
            visible_frame: screen,
            mouse: None,
            caret: Some(ScreenRect {
                x: 400.0,
                y: 900.0,
                width: 2.0,
                height: 20.0,
            }),
        };
        assert_eq!(
            compute_windows_top_left_origin(
                WindowPositionMode::Cursor,
                400.0,
                500.0,
                1.0,
                Some(bottom_anchor),
                None,
                None,
            ),
            Some(ScreenPoint { x: 400.0, y: 392.0 })
        );
        // LastPosition clamps out-of-bounds origin inside the monitor work area.
        assert_eq!(
            compute_windows_top_left_origin(
                WindowPositionMode::LastPosition,
                400.0,
                500.0,
                1.0,
                Some(anchor),
                Some(ScreenPoint {
                    x: 1800.0,
                    y: 900.0
                }),
                Some(screen),
            ),
            Some(ScreenPoint {
                x: 1520.0,
                y: 540.0
            })
        );
    }
}
