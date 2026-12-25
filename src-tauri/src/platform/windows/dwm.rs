use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use nami::model::{
    clamp_window_origin, AppearanceMode, PlacementAnchor, ScreenPoint, ScreenRect,
    WindowPositionMode,
};
use webview2_com_sys::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, ICoreWebView2_19, ICoreWebView2_3,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
};
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute, DWMSBT_NONE,
    DWMSBT_TRANSIENTWINDOW, DWMWA_CAPTION_COLOR, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC,
    DeleteObject, EndPaint, GetDC, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ReleaseDC,
    SelectObject, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, FindWindowExW, GetClientRect, GetCursorPos, GetForegroundWindow,
    GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId, IsChild, IsWindowVisible,
    SetForegroundWindow, SetWindowPos, GUITHREADINFO, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
    SWP_NOSIZE, SWP_NOZORDER, WM_ERASEBKGND, WM_MOVE, WM_MOVING, WM_NCCALCSIZE, WM_NCDESTROY,
    WM_PAINT, WM_SETFOCUS, WM_WINDOWPOSCHANGED, WVR_ALIGNRIGHT, WVR_ALIGNTOP,
};

fn wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_personalize_dword(value_name: &str, default: u32) -> u32 {
    let sub_key = wide_nul(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let value = wide_nul(value_name);
    let mut data = default;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status.0 == 0 {
        data
    } else {
        default
    }
}

pub(crate) fn system_uses_dark_theme() -> bool {
    read_personalize_dword("AppsUseLightTheme", 1) == 0
}

pub(crate) fn system_taskbar_uses_light_theme() -> bool {
    read_personalize_dword("SystemUsesLightTheme", 0) != 0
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

/// Returns whether DWM Acrylic backdrop should be active on Windows floating windows.
/// Disabled when a custom wallpaper is active or opacity is 100%, matching macOS vibrancy occlusion.
pub(crate) fn should_use_acrylic_backdrop(has_wallpaper: bool, opacity: u8) -> bool {
    !has_wallpaper
        && nami::theme::normalize_window_opacity(opacity) < nami::theme::MAX_WINDOW_OPACITY
}

/// Applies native Windows 11 rounded corners, immersive dark mode, and Acrylic backdrop
/// to a frameless floating window (`clipboard` / `translation`).
pub(crate) fn apply_floating_window_chrome(
    window: &tauri::Window,
    mode: AppearanceMode,
    use_acrylic: bool,
) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let dark: u32 = u32::from(resolve_dark_appearance(mode));
    let corner = DWMWCP_ROUND.0 as u32;
    let backdrop = if use_acrylic {
        DWMSBT_TRANSIENTWINDOW.0 as u32
    } else {
        DWMSBT_NONE.0 as u32
    };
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

/// Syncs immersive dark title bar and seamless Win11 caption color (`--s-page-bg`)
/// on standard decorated windows (such as `settings`).
pub(crate) fn apply_settings_window_chrome(window: &tauri::Window, mode: AppearanceMode) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let is_dark = resolve_dark_appearance(mode);
    let dark: u32 = u32::from(is_dark);
    // Win32 COLORREF is 0x00BBGGRR:
    // Dark --s-page-bg: #161617 -> 0x00171616; text #f0f0f2 -> 0x00F2F0F0
    // Light --s-page-bg: #f4f4f6 -> 0x00F6F4F4; text #16171a -> 0x001A1716
    let caption_color: u32 = if is_dark { 0x0017_1616 } else { 0x00F6_F4F4 };
    let text_color: u32 = if is_dark { 0x00F2_F0F0 } else { 0x001A_1716 };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption_color as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&text_color as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

const CHILD_WEBVIEW_HOST_SUBCLASS_ID: usize = 0x4E41_4D49; // "NAMI"

struct HostWallpaperDib {
    path: PathBuf,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    width: i32,
    height: i32,
}

// SAFETY: `HostWallpaperDib` is only painted on the UI thread inside `WM_PAINT`
// and dropped/replaced on the UI thread while protected by `Mutex`.
unsafe impl Send for HostWallpaperDib {}

impl HostWallpaperDib {
    unsafe fn from_bgra(path: PathBuf, width: u32, height: u32, bgra: &[u8]) -> Option<Self> {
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
            path,
            dc,
            bmp,
            old,
            width: width as i32,
            height: height as i32,
        })
    }
}

impl Drop for HostWallpaperDib {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

unsafe fn fill_transparent_32bpp(hdc: HDC, rect: RECT) {
    let w = (rect.right - rect.left).max(0);
    let h = (rect.bottom - rect.top).max(0);
    if w == 0 || h == 0 {
        return;
    }
    let mem = CreateCompatibleDC(Some(hdc));
    if mem.0.is_null() {
        return;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 1,
            biHeight: -1,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
        if !bmp.0.is_null() && !bits.is_null() {
            std::ptr::write_bytes(bits.cast::<u8>(), 0, 4);
            let old = SelectObject(mem, bmp.into());
            let _ = StretchBlt(
                hdc,
                rect.left,
                rect.top,
                w,
                h,
                Some(mem),
                0,
                0,
                1,
                1,
                SRCCOPY,
            );
            let _ = SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
        }
    }
    let _ = DeleteDC(mem);
}

struct ChildStageHostState {
    left_animating: AtomicBool,
    pending_child_x: AtomicI32,
    child_hwnd: AtomicIsize,
    has_wallpaper: AtomicBool,
    needs_transparent_clear: AtomicBool,
    wallpaper: Mutex<Option<HostWallpaperDib>>,
}

impl Default for ChildStageHostState {
    fn default() -> Self {
        Self {
            left_animating: AtomicBool::new(false),
            pending_child_x: AtomicI32::new(0),
            child_hwnd: AtomicIsize::new(0),
            has_wallpaper: AtomicBool::new(false),
            needs_transparent_clear: AtomicBool::new(false),
            wallpaper: Mutex::new(None),
        }
    }
}

static HOST_STAGE_STATES: OnceLock<Mutex<HashMap<isize, Arc<ChildStageHostState>>>> =
    OnceLock::new();

fn host_stage_states() -> &'static Mutex<HashMap<isize, Arc<ChildStageHostState>>> {
    HOST_STAGE_STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn host_stage_state(hwnd: HWND) -> Option<Arc<ChildStageHostState>> {
    nami::lock_or_recover(host_stage_states())
        .get(&(hwnd.0 as isize))
        .cloned()
}

struct ChildWebviewHostCallbacks {
    on_move: Box<dyn Fn()>,
    on_focus: Box<dyn Fn()>,
    in_focus: Cell<bool>,
    state: Arc<ChildStageHostState>,
}

unsafe extern "system" fn child_webview_host_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    dw_ref_data: usize,
) -> LRESULT {
    let callbacks = dw_ref_data as *mut ChildWebviewHostCallbacks;
    match msg {
        WM_NCCALCSIZE => {
            if wparam.0 != 0 && !callbacks.is_null() {
                let state = &(*callbacks).state;
                if state.left_animating.load(Ordering::SeqCst) {
                    // Let tao / DefWindowProc compute the exact WS_THICKFRAME client insets
                    // into `rgrc[0]`, then override the bit-preservation anchor to RIGHT
                    // so Win32 does not shift the list pane leftward or lose the 16px frame.
                    let _ = DefSubclassProc(hwnd, msg, wparam, lparam);
                    return LRESULT((WVR_ALIGNTOP | WVR_ALIGNRIGHT) as isize);
                }
            }
        }
        WM_WINDOWPOSCHANGED => {
            if !callbacks.is_null() {
                let state = &(*callbacks).state;
                if state.left_animating.load(Ordering::SeqCst) {
                    let raw_child = state.child_hwnd.load(Ordering::SeqCst);
                    if raw_child != 0 {
                        let cx = state.pending_child_x.load(Ordering::SeqCst);
                        let _ = SetWindowPos(
                            HWND(raw_child as *mut c_void),
                            None,
                            cx,
                            0,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                        );
                    }
                }
            }
        }
        WM_MOVE | WM_MOVING => {
            if !callbacks.is_null() {
                let cb = &*callbacks;
                // During left-side detail motion `parent_x + child_x` stays invariant on
                // screen; avoid pushing transient pre-shift coordinates to WebView2.
                if !cb.state.left_animating.load(Ordering::SeqCst) {
                    (cb.on_move)();
                }
            }
        }
        WM_ERASEBKGND => {
            if !callbacks.is_null() {
                let state = &(*callbacks).state;
                if state.has_wallpaper.load(Ordering::SeqCst)
                    || state.needs_transparent_clear.load(Ordering::SeqCst)
                {
                    return LRESULT(1);
                }
            }
        }
        WM_PAINT => {
            if !callbacks.is_null() {
                let state = &(*callbacks).state;
                if state.has_wallpaper.load(Ordering::SeqCst) {
                    let mut ps = PAINTSTRUCT::default();
                    let hdc = BeginPaint(hwnd, &mut ps);
                    if !hdc.0.is_null() {
                        let guard = nami::lock_or_recover(&state.wallpaper);
                        if let Some(dib) = guard.as_ref() {
                            let mut client = RECT::default();
                            let _ = GetClientRect(hwnd, &mut client);
                            let dst_w = (ps.rcPaint.right - ps.rcPaint.left).max(0);
                            let dst_h = (ps.rcPaint.bottom - ps.rcPaint.top).max(0);
                            if dst_w > 0 && dst_h > 0 {
                                let copy_w = dst_w.min((dib.width - ps.rcPaint.left).max(0));
                                let copy_h = dst_h.min((dib.height - ps.rcPaint.top).max(0));
                                if copy_w > 0 && copy_h > 0 {
                                    let _ = BitBlt(
                                        hdc,
                                        ps.rcPaint.left,
                                        ps.rcPaint.top,
                                        copy_w,
                                        copy_h,
                                        Some(dib.dc),
                                        ps.rcPaint.left,
                                        ps.rcPaint.top,
                                        SRCCOPY,
                                    );
                                }
                                if copy_w < dst_w || copy_h < dst_h {
                                    let _ = StretchBlt(
                                        hdc,
                                        0,
                                        0,
                                        (client.right - client.left).max(1),
                                        (client.bottom - client.top).max(1),
                                        Some(dib.dc),
                                        0,
                                        0,
                                        dib.width.max(1),
                                        dib.height.max(1),
                                        SRCCOPY,
                                    );
                                }
                            }
                        }
                        let _ = EndPaint(hwnd, &ps);
                        return LRESULT(0);
                    }
                } else if state.needs_transparent_clear.swap(false, Ordering::SeqCst) {
                    let mut ps = PAINTSTRUCT::default();
                    let hdc = BeginPaint(hwnd, &mut ps);
                    if !hdc.0.is_null() {
                        fill_transparent_32bpp(hdc, ps.rcPaint);
                        let _ = EndPaint(hwnd, &ps);
                        return LRESULT(0);
                    }
                }
            }
        }
        WM_SETFOCUS => {
            // Never forward focus into a hidden child WebView2 — doing so triggers a
            // focus-bounce spin loop between parent HWND and WebView2's LostFocus handler.
            if !IsWindowVisible(hwnd).as_bool() {
                return LRESULT(0);
            }
            if !callbacks.is_null() {
                let cb = &*callbacks;
                if !cb.in_focus.replace(true) {
                    (cb.on_focus)();
                    cb.in_focus.set(false);
                }
            }
        }
        WM_NCDESTROY => {
            nami::lock_or_recover(host_stage_states()).remove(&(hwnd.0 as isize));
            let removed =
                RemoveWindowSubclass(hwnd, Some(child_webview_host_subclass_proc), uid_subclass)
                    .as_bool();
            if removed && !callbacks.is_null() {
                drop(Box::from_raw(callbacks));
            }
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

/// Attaches a lightweight Win32 subclass to a `WindowBuilder + add_child` host window.
/// Handles visibility-guarded `WM_SETFOCUS`, `WM_MOVE`/`WM_MOVING`, zero-jitter right-edge
/// anchoring (`WM_NCCALCSIZE` + `WM_WINDOWPOSCHANGED`) during left-side detail motion, and
/// native full-canvas wallpaper painting (`WM_PAINT`), while leaving `WM_SIZE` untouched so
/// the child WebView2 keeps its pinned stage dimensions.
pub(crate) fn attach_child_webview_host_subclass(
    window: &tauri::Window,
    on_move: impl Fn() + 'static,
    on_focus: impl Fn() + 'static,
) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let state = Arc::new(ChildStageHostState::default());
    let data = Box::into_raw(Box::new(ChildWebviewHostCallbacks {
        on_move: Box::new(on_move),
        on_focus: Box::new(on_focus),
        in_focus: Cell::new(false),
        state: Arc::clone(&state),
    }));
    let installed = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(child_webview_host_subclass_proc),
            CHILD_WEBVIEW_HOST_SUBCLASS_ID,
            data as usize,
        )
        .as_bool()
    };
    if installed {
        nami::lock_or_recover(host_stage_states()).insert(hwnd.0 as isize, state);
    } else {
        unsafe {
            drop(Box::from_raw(data));
        }
    }
}

pub(crate) fn set_host_left_motion(
    window: &tauri::Window,
    active: bool,
    child_hwnd: Option<isize>,
) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    if let Some(state) = host_stage_state(hwnd) {
        if let Some(child) = child_hwnd {
            state.child_hwnd.store(child, Ordering::SeqCst);
        }
        state.left_animating.store(active, Ordering::SeqCst);
    }
}

/// Synchronizes a floating host window's native full-canvas wallpaper DIB (1:1 macOS
/// `WallpaperSurface` equivalent anchored at `(0, 0)` with fixed `canvas_w_phys × canvas_h_phys`).
pub(crate) fn sync_host_wallpaper_surface(
    window: &tauri::Window,
    wallpaper_path: Option<&Path>,
    canvas_w_phys: u32,
    canvas_h_phys: u32,
) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let Some(state) = host_stage_state(hwnd) else {
        return;
    };
    let Some(path) = wallpaper_path else {
        clear_host_wallpaper_surface(window);
        return;
    };
    let target_w = canvas_w_phys.max(1);
    let target_h = canvas_h_phys.max(1);
    {
        let guard = nami::lock_or_recover(&state.wallpaper);
        if let Some(existing) = guard.as_ref() {
            if existing.path == path
                && existing.width == target_w as i32
                && existing.height == target_h as i32
            {
                return;
            }
        }
    }
    let Some(bgra) = super::imaging::decode_wallpaper_cover_bgra(path, target_w, target_h) else {
        return;
    };
    let dib = unsafe { HostWallpaperDib::from_bgra(path.to_path_buf(), target_w, target_h, &bgra) };
    if let Some(dib) = dib {
        *nami::lock_or_recover(&state.wallpaper) = Some(dib);
        state.needs_transparent_clear.store(false, Ordering::SeqCst);
        state.has_wallpaper.store(true, Ordering::SeqCst);
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

pub(crate) fn clear_host_wallpaper_surface(window: &tauri::Window) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let Some(state) = host_stage_state(hwnd) else {
        return;
    };
    let had = state.has_wallpaper.swap(false, Ordering::SeqCst);
    *nami::lock_or_recover(&state.wallpaper) = None;
    if had {
        state.needs_transparent_clear.store(true, Ordering::SeqCst);
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

/// Synchronously updates an `ICoreWebView2Controller`'s inner bounds `(0, 0, w, h)`.
pub(crate) fn set_webview_controller_size(controller: &ICoreWebView2Controller, w: i32, h: i32) {
    unsafe {
        let _ = controller.SetBounds(RECT {
            left: 0,
            top: 0,
            right: w.max(1),
            bottom: h.max(1),
        });
    }
}

/// Synchronously repositions and resizes a child `WRY_WEBVIEW` HWND without `wry`'s
/// asynchronous `SWP_ASYNCWINDOWPOS` flag.
pub(crate) fn set_child_stage_bounds_sync(child_hwnd: isize, x: i32, y: i32, w: i32, h: i32) {
    if child_hwnd == 0 {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            HWND(child_hwnd as *mut c_void),
            None,
            x,
            y,
            w.max(1),
            h.max(1),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

/// Requests WebView2's Chromium renderer to target low or normal memory usage.
pub(crate) fn set_webview_low_memory(controller: &ICoreWebView2Controller, low: bool) {
    unsafe {
        if let Ok(core) = controller.CoreWebView2() {
            if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                let level = if low {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                } else {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                };
                let _ = core19.SetMemoryUsageTargetLevel(level);
            }
        }
    }
}

/// Suspends or resumes a hidden WebView2 via `ICoreWebView2_3::TrySuspend` / `Resume`
/// to immediately drop idle RAM while keeping fast warm wake-up.
pub(crate) fn suspend_webview(controller: &ICoreWebView2Controller, suspend: bool) {
    unsafe {
        if suspend {
            // WebView2 requires `IsVisible == FALSE` before `TrySuspend`.
            let _ = controller.SetIsVisible(false);
            if let Ok(core) = controller.CoreWebView2() {
                if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
                    let _ = core3.TrySuspend(None);
                }
            }
        } else {
            if let Ok(core) = controller.CoreWebView2() {
                if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
                    let _ = core3.Resume();
                }
            }
            let _ = controller.SetIsVisible(true);
        }
    }
}

/// Returns whether `window` is currently visible and owns the Win32 foreground window
/// (either directly or via one of its child WebView2 HWNDs).
pub(crate) fn is_window_foreground(window: &tauri::Window) -> bool {
    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let fg = GetForegroundWindow();
        !fg.0.is_null() && (fg == hwnd || IsChild(hwnd, fg).as_bool())
    }
}

/// Brings `window` to the foreground, falling back to `AttachThreadInput` when
/// Windows' Foreground Lock rejects a plain `SetForegroundWindow` call after
/// background shortcut or screenshot-overlay handoff (matching macOS `activate_application`).
pub(crate) fn activate_window_foreground(window: &tauri::Window) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() {
            return;
        }
        let fg = GetForegroundWindow();
        if !fg.0.is_null() && (fg == hwnd || IsChild(hwnd, fg).as_bool()) {
            return;
        }
        let fg_thread = if fg.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, None)
        };
        let cur_thread = GetCurrentThreadId();
        let attached = fg_thread != 0
            && fg_thread != cur_thread
            && AttachThreadInput(cur_thread, fg_thread, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(cur_thread, fg_thread, false);
        }
    }
}

/// Finds the child `WRY_WEBVIEW` container `HWND` inside a Tauri `Window`.
pub(crate) fn find_child_webview_hwnd(window: &tauri::Window) -> Option<isize> {
    let parent = hwnd_of(window)?;
    let child =
        unsafe { FindWindowExW(Some(parent), None, w!("WRY_WEBVIEW"), PCWSTR::null()) }.ok()?;
    (!child.0.is_null()).then_some(child.0 as isize)
}

/// Atomically updates the top-level window frame and (optionally) shifts the child
/// `WRY_WEBVIEW` X origin without resizing it (`SWP_NOSIZE`), keeping the rendered
/// WebView2 surface locked to fixed screen coordinates during left/right detail motion.
///
/// When `left_animating` is armed on the host subclass, `pending_child_x` is applied
/// synchronously inside `WM_WINDOWPOSCHANGED` of the top-level `SetWindowPos` call.
pub(crate) fn set_window_and_child_stage_pos(
    window: &tauri::Window,
    child_hwnd: Option<isize>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    child_x: Option<i32>,
) -> bool {
    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    let synced_in_subclass = if let (Some(cx), Some(state)) = (child_x, host_stage_state(hwnd)) {
        if let Some(raw_child) = child_hwnd {
            state.child_hwnd.store(raw_child, Ordering::SeqCst);
        }
        state.pending_child_x.store(cx, Ordering::SeqCst);
        state.left_animating.load(Ordering::SeqCst)
    } else {
        false
    };
    unsafe {
        let ok = SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width.max(1),
            height.max(1),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
        .is_ok();
        if !synced_in_subclass {
            if let (Some(raw_child), Some(cx)) = (child_hwnd, child_x) {
                if raw_child != 0 {
                    let _ = SetWindowPos(
                        HWND(raw_child as *mut c_void),
                        None,
                        cx,
                        0,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    );
                }
            }
        }
        ok
    }
}

/// Atomically moves and resizes a window in physical pixels in a single Win32 DWM commit.
pub(crate) fn set_window_frame_atomic(
    window: &tauri::Window,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> bool {
    set_window_and_child_stage_pos(window, None, x, y, width, height, None)
}

/// Checks whether the mouse cursor currently lies inside the clipboard list pane's
/// screen rectangle (accounting for left-side detail offset).
pub(crate) fn cursor_inside_window_subrect(
    window: &tauri::Window,
    sub_x_phys: i32,
    sub_width_phys: i32,
) -> bool {
    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        let left = rect.left + sub_x_phys.max(0);
        let right = (left + sub_width_phys.max(0)).min(rect.right);
        pt.x >= left && pt.x <= right && pt.y >= rect.top && pt.y <= rect.bottom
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
    fn acrylic_backdrop_is_disabled_for_wallpaper_or_full_opacity() {
        assert!(should_use_acrylic_backdrop(false, 0));
        assert!(should_use_acrylic_backdrop(false, 72));
        assert!(should_use_acrylic_backdrop(false, 99));
        assert!(!should_use_acrylic_backdrop(false, 100));
        assert!(!should_use_acrylic_backdrop(true, 0));
        assert!(!should_use_acrylic_backdrop(true, 45));
    }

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
