use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use nami::model::{
    clamp_window_origin, AppearanceMode, PlacementAnchor, ScreenPoint, ScreenRect,
    WindowPositionMode,
};
use webview2_com_sys::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Controller, ICoreWebView2ProcessFailedEventArgs,
    ICoreWebView2ProcessFailedEventHandler, ICoreWebView2ProcessFailedEventHandler_Impl,
    ICoreWebView2Settings3, ICoreWebView2_19, ICoreWebView2_3,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
};
use windows::core::{s, w, Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmFlush, DwmSetWindowAttribute, DWMSBT_NONE,
    DWMSBT_TRANSIENTWINDOW, DWMWA_CAPTION_COLOR, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreateSolidBrush,
    DeleteDC, DeleteObject, EndPaint, FillRect, GetDC, GetMonitorInfoW, InvalidateRect,
    MonitorFromPoint, ReleaseDC, SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, HGDIOBJ,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{
    CreateMemoryResourceNotification, LowMemoryResourceNotification,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, WaitForSingleObject, INFINITE,
};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, FindWindowExW, GetClientRect, GetCursor, GetCursorPos, GetForegroundWindow,
    GetGUIThreadInfo, GetSystemMetrics, GetWindowThreadProcessId, IsChild, IsWindowVisible,
    SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, SystemParametersInfoW, GUITHREADINFO,
    HCURSOR, SC_KEYMENU, SM_SWAPBUTTON, SPI_GETCLIENTAREAANIMATION, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_ACTIVATEAPP, WM_DPICHANGED, WM_ENTERSIZEMOVE,
    WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_MOUSEMOVE, WM_MOVE, WM_MOVING, WM_NCCALCSIZE, WM_NCDESTROY,
    WM_PAINT, WM_SETCURSOR, WM_SETFOCUS, WM_SIZING, WM_SYSCOMMAND, WM_WINDOWPOSCHANGED,
    WVR_ALIGNRIGHT, WVR_ALIGNTOP,
};

static SHORTCUT_CAPTURE_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Enables/disables blocking `WM_SYSCOMMAND(SC_KEYMENU)` on Nami windows while
/// the Settings shortcut recorder is actively capturing keys (so Alt / F10 never
/// activate the Windows system menu and blur the recorder).
pub(crate) fn set_shortcut_capture_active(active: bool) {
    SHORTCUT_CAPTURE_ACTIVE.store(active, Ordering::SeqCst);
}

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

pub(crate) fn system_transparency_enabled() -> bool {
    read_personalize_dword("EnableTransparency", 1) != 0
}

pub(crate) fn resolve_dark_appearance(mode: AppearanceMode) -> bool {
    match mode {
        AppearanceMode::Dark => true,
        AppearanceMode::Light => false,
        AppearanceMode::System => system_uses_dark_theme(),
    }
}

/// Queries Windows' "Animation effects" accessibility setting (`SPI_GETCLIENTAREAANIMATION`).
/// Returns `true` when the user has disabled system animations (mirrors macOS `reduce_motion`).
pub(crate) fn reduce_motion() -> bool {
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut i32).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && enabled == 0
}

/// Returns whether the logical primary mouse button is physically pressed,
/// honoring Windows' left-handed button swap (`SM_SWAPBUTTON`).
pub(crate) fn primary_mouse_button_down() -> bool {
    unsafe {
        let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        (GetAsyncKeyState(i32::from(vk.0)) as u16 & 0x8000) != 0
    }
}

fn hwnd_of(window: &tauri::Window) -> Option<HWND> {
    let raw = window.hwnd().ok()?;
    Some(HWND(raw.0))
}

/// Returns whether DWM Acrylic backdrop should be active on Windows floating windows.
/// Disabled when a custom wallpaper is active, opacity is 100%, or Windows transparency
/// effects are turned off — matching macOS vibrancy occlusion & reduced-transparency.
pub(crate) fn should_use_acrylic_backdrop(has_wallpaper: bool, opacity: u8) -> bool {
    should_use_acrylic_backdrop_with_system(has_wallpaper, opacity, system_transparency_enabled())
}

pub(crate) fn should_use_acrylic_backdrop_with_system(
    has_wallpaper: bool,
    opacity: u8,
    transparency_enabled: bool,
) -> bool {
    transparency_enabled
        && !has_wallpaper
        && nami::theme::normalize_window_opacity(opacity) < nami::theme::MAX_WINDOW_OPACITY
}

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_DISABLED: u32 = 0;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

fn set_window_composition_attribute_fn() -> Option<SetWindowCompositionAttributeFn> {
    static FN_PTR: OnceLock<Option<SetWindowCompositionAttributeFn>> = OnceLock::new();
    *FN_PTR.get_or_init(|| unsafe {
        let user32 = GetModuleHandleW(w!("user32.dll")).ok()?;
        let proc = GetProcAddress(user32, s!("SetWindowCompositionAttribute"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            SetWindowCompositionAttributeFn,
        >(proc))
    })
}

unsafe fn apply_active_acrylic_accent(hwnd: HWND, enable: bool) -> bool {
    let Some(set_wca) = set_window_composition_attribute_fn() else {
        return false;
    };
    let mut policy = if enable {
        AccentPolicy {
            accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
            accent_flags: 0,
            // 1/255 alpha activates live DWM acrylic blur even when unfocused
            // (matching macOS `EffectState::Active`) while letting Nami's CSS
            // `--glass-surface` control exact 0-100% tint opacity cleanly.
            gradient_color: 0x0100_0000,
            animation_id: 0,
        }
    } else {
        AccentPolicy {
            accent_state: ACCENT_DISABLED,
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        }
    };
    let mut data = WindowCompositionAttribData {
        attrib: WCA_ACCENT_POLICY,
        pv_data: (&mut policy as *mut AccentPolicy).cast::<c_void>(),
        cb_data: std::mem::size_of::<AccentPolicy>(),
    };
    set_wca(hwnd, &mut data) != 0
}

static APPLIED_FLOATING_CHROME: OnceLock<Mutex<HashMap<isize, (bool, bool)>>> = OnceLock::new();

fn applied_floating_chrome() -> &'static Mutex<HashMap<isize, (bool, bool)>> {
    APPLIED_FLOATING_CHROME.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn clear_floating_chrome_cache() {
    nami::lock_or_recover(applied_floating_chrome()).clear();
}

/// Applies native Windows 11 rounded corners, immersive dark mode, and always-active
/// Acrylic backdrop to a frameless floating window (`clipboard` / `translation`).
/// Cached per `(hwnd, dark, use_acrylic)` so dragging the opacity slider across `1..99%`
/// never re-invokes DWM attributes redundantly.
pub(crate) fn apply_floating_window_chrome(
    window: &tauri::Window,
    mode: AppearanceMode,
    use_acrylic: bool,
) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let is_dark = resolve_dark_appearance(mode);
    {
        let mut cache = nami::lock_or_recover(applied_floating_chrome());
        if cache.get(&(hwnd.0 as isize)) == Some(&(is_dark, use_acrylic)) {
            return;
        }
        cache.insert(hwnd.0 as isize, (is_dark, use_acrylic));
    }
    let dark: u32 = u32::from(is_dark);
    let corner = DWMWCP_ROUND.0 as u32;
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
        let none_backdrop = DWMSBT_NONE.0 as u32;
        if use_acrylic {
            // Clear Win11 focus-dependent system backdrop first, then apply always-active
            // Acrylic via SWCA so pinned floating windows stay frosted when unfocused.
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&none_backdrop as *const u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            );
            if !apply_active_acrylic_accent(hwnd, true) {
                let fallback = DWMSBT_TRANSIENTWINDOW.0 as u32;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&fallback as *const u32).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                );
            }
        } else {
            let _ = apply_active_acrylic_accent(hwnd, false);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&none_backdrop as *const u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
}

/// Syncs immersive dark title bar, seamless Win11 caption color (`--s-page-bg`), and
/// host `WM_ERASEBKGND` brush color on standard decorated windows (such as `settings`).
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
    if let Some(state) = host_stage_state(hwnd) {
        state
            .solid_bg_colorref
            .store(0xFF00_0000 | caption_color, Ordering::SeqCst);
    }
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
    right_aligned: AtomicBool,
    locked_cursor: AtomicIsize,
    pending_child_x: AtomicI32,
    child_hwnd: AtomicIsize,
    has_wallpaper: AtomicBool,
    needs_transparent_clear: AtomicBool,
    /// Optional opaque `0xFF00_0000 | COLORREF` background brush for decorated windows (Settings).
    solid_bg_colorref: AtomicU32,
    wallpaper: Mutex<Option<HostWallpaperDib>>,
}

impl Default for ChildStageHostState {
    fn default() -> Self {
        Self {
            left_animating: AtomicBool::new(false),
            right_aligned: AtomicBool::new(false),
            locked_cursor: AtomicIsize::new(0),
            pending_child_x: AtomicI32::new(0),
            child_hwnd: AtomicIsize::new(0),
            has_wallpaper: AtomicBool::new(false),
            needs_transparent_clear: AtomicBool::new(false),
            solid_bg_colorref: AtomicU32::new(0),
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

pub(crate) struct HostSubclassHooks {
    pub on_move: Option<Box<dyn Fn()>>,
    pub on_focus: Option<Box<dyn Fn()>>,
    pub on_enter_size_move: Option<Box<dyn Fn()>>,
    pub on_sizing_edge: Option<Box<dyn Fn(u32)>>,
    pub on_exit_size_move: Option<Box<dyn Fn()>>,
    pub on_mouse_leave: Option<Box<dyn Fn()>>,
    pub on_app_deactivate: Option<Box<dyn Fn()>>,
    pub on_dpi_changed: Option<Box<dyn Fn(f64)>>,
}

struct ChildWebviewHostCallbacks {
    hooks: HostSubclassHooks,
    in_focus: Cell<bool>,
    tracking_mouse_leave: Cell<bool>,
    sizing_edge_notified: Cell<bool>,
    state: Arc<ChildStageHostState>,
}

/// Computes the source rectangle inside `dib` (`dib_w × dib_h`) for painting `client_w × client_h`
/// without horizontal squashing when the window is transiently taller/wider than the cached DIB.
pub(crate) fn compute_wallpaper_cover_source_rect(
    dib_w: i32,
    dib_h: i32,
    client_w: i32,
    client_h: i32,
    right_aligned: bool,
) -> (i32, i32, i32, i32) {
    let dw = dib_w.max(1);
    let dh = dib_h.max(1);
    let cw = client_w.max(1);
    let ch = client_h.max(1);
    if cw <= dw && ch <= dh {
        let src_x = if right_aligned { (dw - cw).max(0) } else { 0 };
        return (src_x, 0, cw, ch);
    }
    let client_aspect = f64::from(cw) / f64::from(ch);
    let dib_aspect = f64::from(dw) / f64::from(dh);
    if client_aspect <= dib_aspect {
        // Client is relatively narrower/taller: preserve full dib height and crop width proportionally.
        let src_w = (f64::from(dh) * client_aspect)
            .round()
            .clamp(1.0, f64::from(dw)) as i32;
        let src_x = if right_aligned {
            (dw - src_w).max(0)
        } else {
            0
        };
        (src_x, 0, src_w, dh)
    } else {
        // Client is relatively wider: preserve full dib width and crop height symmetrically.
        let src_h = (f64::from(dw) / client_aspect)
            .round()
            .clamp(1.0, f64::from(dh)) as i32;
        let src_y = ((dh - src_h) / 2).max(0);
        (0, src_y, dw, src_h)
    }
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
        WM_SETCURSOR => {
            if !callbacks.is_null() {
                let state = &(*callbacks).state;
                if state.left_animating.load(Ordering::SeqCst) {
                    let locked = state.locked_cursor.load(Ordering::SeqCst);
                    if locked != 0 {
                        let _ = SetCursor(Some(HCURSOR(locked as *mut c_void)));
                        return LRESULT(1);
                    }
                }
            }
        }
        WM_ENTERSIZEMOVE => {
            if !callbacks.is_null() {
                let cb = &*callbacks;
                cb.sizing_edge_notified.set(false);
                if let Some(f) = cb.hooks.on_enter_size_move.as_ref() {
                    f();
                }
            }
        }
        WM_SIZING => {
            if !callbacks.is_null() {
                let cb = &*callbacks;
                if !cb.sizing_edge_notified.replace(true) {
                    if let Some(f) = cb.hooks.on_sizing_edge.as_ref() {
                        f(wparam.0 as u32);
                    }
                }
            }
        }
        WM_EXITSIZEMOVE => {
            if !callbacks.is_null() {
                let cb = &*callbacks;
                cb.sizing_edge_notified.set(false);
                if let Some(f) = cb.hooks.on_exit_size_move.as_ref() {
                    f();
                }
            }
        }
        WM_MOUSEMOVE => {
            if !callbacks.is_null() {
                let cb = &*callbacks;
                if cb.hooks.on_mouse_leave.is_some() && !cb.tracking_mouse_leave.replace(true) {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
            }
        }
        WM_MOUSELEAVE => {
            if !callbacks.is_null() {
                let cb = &*callbacks;
                cb.tracking_mouse_leave.set(false);
                if let Some(f) = cb.hooks.on_mouse_leave.as_ref() {
                    // Only reset hover when cursor actually exited the host client rect
                    // (ignore transitions from host border into child WebView2).
                    let mut client = RECT::default();
                    let mut pt = POINT::default();
                    let inside = GetClientRect(hwnd, &mut client).is_ok()
                        && GetCursorPos(&mut pt).is_ok()
                        && {
                            let mut tl = POINT {
                                x: client.left,
                                y: client.top,
                            };
                            let mut br = POINT {
                                x: client.right,
                                y: client.bottom,
                            };
                            ClientToScreen(hwnd, &mut tl).as_bool()
                                && ClientToScreen(hwnd, &mut br).as_bool()
                                && pt.x >= tl.x
                                && pt.x < br.x
                                && pt.y >= tl.y
                                && pt.y < br.y
                        };
                    if !inside {
                        f();
                    }
                }
            }
        }
        WM_SYSCOMMAND => {
            if (wparam.0 & 0xFFF0) == SC_KEYMENU as usize
                && SHORTCUT_CAPTURE_ACTIVE.load(Ordering::SeqCst)
            {
                return LRESULT(0);
            }
        }
        WM_ACTIVATEAPP => {
            if wparam.0 == 0 && !callbacks.is_null() {
                let cb = &*callbacks;
                if let Some(f) = cb.hooks.on_app_deactivate.as_ref() {
                    f();
                }
            }
        }
        WM_DPICHANGED => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            if !callbacks.is_null() {
                let cb = &*callbacks;
                if let Some(f) = cb.hooks.on_dpi_changed.as_ref() {
                    let dpi = (wparam.0 & 0xFFFF) as u32;
                    let scale = if dpi >= 96 {
                        f64::from(dpi) / 96.0
                    } else {
                        1.0
                    };
                    f(scale);
                }
            }
            return res;
        }
        WM_MOVE | WM_MOVING => {
            if !callbacks.is_null() {
                let cb = &*callbacks;
                // During left-side detail motion `parent_x + child_x` stays invariant on
                // screen; avoid pushing transient pre-shift coordinates to WebView2.
                if !cb.state.left_animating.load(Ordering::SeqCst) {
                    if let Some(f) = cb.hooks.on_move.as_ref() {
                        f();
                    }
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
                let solid = state.solid_bg_colorref.load(Ordering::SeqCst);
                if solid != 0 {
                    let hdc = HDC(wparam.0 as *mut c_void);
                    if !hdc.0.is_null() {
                        let mut rc = RECT::default();
                        if GetClientRect(hwnd, &mut rc).is_ok() {
                            let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(
                                solid & 0x00FF_FFFF,
                            ));
                            if !brush.0.is_null() {
                                let _ = FillRect(hdc, &rc, brush);
                                let _ = DeleteObject(brush.into());
                                return LRESULT(1);
                            }
                        }
                    }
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
                            let client_w = (client.right - client.left).max(1);
                            let client_h = (client.bottom - client.top).max(1);
                            let dst_w = (ps.rcPaint.right - ps.rcPaint.left).max(0);
                            let dst_h = (ps.rcPaint.bottom - ps.rcPaint.top).max(0);
                            let right_aligned = state.right_aligned.load(Ordering::SeqCst)
                                || state.left_animating.load(Ordering::SeqCst);
                            if dst_w > 0 && dst_h > 0 {
                                if client_w <= dib.width && client_h <= dib.height {
                                    // Fast 1:1 path: anchor at right edge for left-detail mode so
                                    // WVR_ALIGNRIGHT pixel preservation and WM_PAINT share one
                                    // coordinate frame with zero smearing or settle jump.
                                    let base_src_x = if right_aligned {
                                        (dib.width - client_w).max(0)
                                    } else {
                                        0
                                    };
                                    let src_x = (base_src_x + ps.rcPaint.left)
                                        .clamp(0, dib.width.saturating_sub(1));
                                    let src_y =
                                        ps.rcPaint.top.clamp(0, dib.height.saturating_sub(1));
                                    let copy_w = dst_w.min((dib.width - src_x).max(0));
                                    let copy_h = dst_h.min((dib.height - src_y).max(0));
                                    if copy_w > 0 && copy_h > 0 {
                                        let _ = BitBlt(
                                            hdc,
                                            ps.rcPaint.left,
                                            ps.rcPaint.top,
                                            copy_w,
                                            copy_h,
                                            Some(dib.dc),
                                            src_x,
                                            src_y,
                                            SRCCOPY,
                                        );
                                    }
                                } else {
                                    // Aspect-preserving cover fallback during transient vertical
                                    // drag-resize or DPI change before async DIB rebuild finishes.
                                    let (sx, sy, sw, sh) = compute_wallpaper_cover_source_rect(
                                        dib.width,
                                        dib.height,
                                        client_w,
                                        client_h,
                                        right_aligned,
                                    );
                                    let _ = SetStretchBltMode(hdc, HALFTONE);
                                    let _ = SetBrushOrgEx(hdc, 0, 0, None);
                                    let _ = StretchBlt(
                                        hdc,
                                        0,
                                        0,
                                        client_w,
                                        client_h,
                                        Some(dib.dc),
                                        sx,
                                        sy,
                                        sw,
                                        sh,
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
                if let Some(f) = cb.hooks.on_focus.as_ref() {
                    if !cb.in_focus.replace(true) {
                        f();
                        cb.in_focus.set(false);
                    }
                }
            }
        }
        WM_NCDESTROY => {
            nami::lock_or_recover(host_stage_states()).remove(&(hwnd.0 as isize));
            nami::lock_or_recover(applied_floating_chrome()).remove(&(hwnd.0 as isize));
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

/// Attaches the unified Win32 host subclass to a Nami window (`clipboard`, `translation`,
/// or `settings`), supporting visibility-guarded focus forwarding, native wallpaper painting,
/// left-detail right-edge anchoring + cursor lock, live dual-pane resize detection,
/// `WM_MOUSELEAVE` hover reset, `WM_ACTIVATEAPP` instant external blur, and `WM_DPICHANGED`.
pub(crate) fn attach_window_host_subclass(window: &tauri::Window, hooks: HostSubclassHooks) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let state = Arc::new(ChildStageHostState::default());
    let data = Box::into_raw(Box::new(ChildWebviewHostCallbacks {
        hooks,
        in_focus: Cell::new(false),
        tracking_mouse_leave: Cell::new(false),
        sizing_edge_notified: Cell::new(false),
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
        if active {
            let cur = unsafe { GetCursor() };
            state.locked_cursor.store(cur.0 as isize, Ordering::SeqCst);
        } else {
            state.locked_cursor.store(0, Ordering::SeqCst);
        }
        state.left_animating.store(active, Ordering::SeqCst);
    }
}

pub(crate) fn set_host_wallpaper_right_aligned(window: &tauri::Window, right_aligned: bool) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    if let Some(state) = host_stage_state(hwnd) {
        let prev = state.right_aligned.swap(right_aligned, Ordering::SeqCst);
        if prev != right_aligned && state.has_wallpaper.load(Ordering::SeqCst) {
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }
}

/// Synchronizes a floating host window's native full-canvas wallpaper DIB (1:1 macOS
/// `WallpaperSurface` equivalent with fixed `canvas_w_phys × canvas_h_phys`).
pub(crate) fn sync_host_wallpaper_surface(
    window: &tauri::Window,
    wallpaper_path: Option<&Path>,
    canvas_w_phys: u32,
    canvas_h_phys: u32,
    right_aligned: bool,
) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let Some(state) = host_stage_state(hwnd) else {
        return;
    };
    let align_changed = state.right_aligned.swap(right_aligned, Ordering::SeqCst) != right_aligned;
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
                if align_changed {
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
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

/// Applies desktop-native WebView2 settings (disables Edge browser accelerator keys like
/// Ctrl+P/Ctrl+R/F5/Ctrl+F, zoom control, and status bar so Nami behaves like a native app).
pub(crate) fn configure_native_webview_settings(controller: &ICoreWebView2Controller) {
    unsafe {
        if let Ok(core) = controller.CoreWebView2() {
            if let Ok(settings) = core.Settings() {
                let _ = settings.SetIsZoomControlEnabled(false);
                let _ = settings.SetIsStatusBarEnabled(false);
                let _ = settings.SetAreDevToolsEnabled(cfg!(debug_assertions));
                if let Ok(settings3) = settings.cast::<ICoreWebView2Settings3>() {
                    let _ = settings3.SetAreBrowserAcceleratorKeysEnabled(false);
                }
            }
        }
    }
}

const PROCESS_FAILED_RELOAD_WINDOW: Duration = Duration::from_secs(30);
const PROCESS_FAILED_MAX_RELOADS: usize = 3;

#[windows_core::implement(ICoreWebView2ProcessFailedEventHandler)]
struct ProcessFailedHandler {
    should_skip: Box<dyn Fn() -> bool>,
    reloads: Mutex<Vec<Instant>>,
}

impl ICoreWebView2ProcessFailedEventHandler_Impl for ProcessFailedHandler_Impl {
    fn Invoke(
        &self,
        sender: windows_core::Ref<ICoreWebView2>,
        args: windows_core::Ref<ICoreWebView2ProcessFailedEventArgs>,
    ) -> windows_core::Result<()> {
        if (self.should_skip)() {
            return Ok(());
        }
        let kind = args
            .as_ref()
            .and_then(|a| {
                let mut kind = Default::default();
                unsafe { a.ProcessFailedKind(&mut kind).ok().map(|()| kind) }
            })
            .unwrap_or(COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED);
        if kind != COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
            && kind != COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE
            && kind != COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
        {
            return Ok(());
        }
        let now = Instant::now();
        {
            let mut reloads = nami::lock_or_recover(&self.reloads);
            reloads.retain(|ts| now.saturating_duration_since(*ts) <= PROCESS_FAILED_RELOAD_WINDOW);
            if reloads.len() >= PROCESS_FAILED_MAX_RELOADS {
                return Ok(());
            }
            reloads.push(now);
        }
        if let Some(core) = sender.as_ref() {
            let _ = unsafe { core.Reload() };
        }
        Ok(())
    }
}

/// Installs rate-limited automatic recovery when a WebView2 renderer process exits
/// unexpectedly (mirrors macOS `on_web_content_process_terminate`).
pub(crate) fn install_webview_process_failed_recovery(
    controller: &ICoreWebView2Controller,
    should_skip: impl Fn() -> bool + 'static,
) {
    unsafe {
        let Ok(core) = controller.CoreWebView2() else {
            return;
        };
        let handler: ICoreWebView2ProcessFailedEventHandler = ProcessFailedHandler {
            should_skip: Box::new(should_skip),
            reloads: Mutex::new(Vec::new()),
        }
        .into();
        let mut token: i64 = 0;
        let _ = core.add_ProcessFailed(&handler, &mut token);
    }
}

/// Toggles WebView2 controller visibility without immediately calling `TrySuspend`,
/// keeping hot warm wakes instant and avoiding cross-window stalls under single-renderer mode.
pub(crate) fn set_webview_visible(controller: &ICoreWebView2Controller, visible: bool) {
    unsafe {
        if visible {
            if let Ok(core) = controller.CoreWebView2() {
                if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
                    let _ = core3.Resume();
                }
            }
            let _ = controller.SetIsVisible(true);
        } else {
            let _ = controller.SetIsVisible(false);
        }
    }
}

/// Suspends or resumes a hidden WebView2 via `ICoreWebView2_3::TrySuspend` / `Resume`.
/// Should only be invoked during 10s warm reclaim when all Nami windows are hidden.
pub(crate) fn suspend_webview(controller: &ICoreWebView2Controller, suspend: bool) {
    unsafe {
        if suspend {
            let _ = controller.SetIsVisible(false);
            if let Ok(core) = controller.CoreWebView2() {
                if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
                    let _ = core3.TrySuspend(None);
                }
            }
        } else {
            set_webview_visible(controller, true);
        }
    }
}

/// Shows a window without stealing foreground focus (`SW_SHOWNOACTIVATE`, mirrors macOS `orderFront:`).
pub(crate) fn show_window_no_activate(window: &tauri::Window) -> bool {
    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    true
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

/// Brings a raw Win32 `HWND` to the foreground, falling back to `AttachThreadInput` when
/// Windows' Foreground Lock rejects a plain `SetForegroundWindow` call.
pub(crate) fn activate_hwnd_foreground(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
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

/// Brings `window` to the foreground, falling back to `AttachThreadInput` when
/// Windows' Foreground Lock rejects a plain `SetForegroundWindow` call after
/// background shortcut or screenshot-overlay handoff (matching macOS `activate_application`).
pub(crate) fn activate_window_foreground(window: &tauri::Window) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    activate_hwnd_foreground(hwnd);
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
/// screen client rectangle (accounting for left-side detail offset and excluding
/// Win32's invisible `WS_THICKFRAME` resize border).
pub(crate) fn cursor_inside_window_subrect(
    window: &tauri::Window,
    sub_x_phys: i32,
    sub_width_phys: i32,
) -> bool {
    let Some(hwnd) = hwnd_of(window) else {
        return false;
    };
    unsafe {
        let mut client = RECT::default();
        if GetClientRect(hwnd, &mut client).is_err() {
            return false;
        }
        let mut tl = POINT {
            x: client.left,
            y: client.top,
        };
        let mut br = POINT {
            x: client.right,
            y: client.bottom,
        };
        if !ClientToScreen(hwnd, &mut tl).as_bool() || !ClientToScreen(hwnd, &mut br).as_bool() {
            return false;
        }
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        let left = tl.x + sub_x_phys.max(0);
        let right = (left + sub_width_phys.max(0)).min(br.x);
        pt.x >= left && pt.x < right && pt.y >= tl.y && pt.y < br.y
    }
}

/// Waits for the next DWM desktop composition VSync tick (or sleeps 16ms if DWM is unavailable).
pub(crate) fn wait_vsync_frame() {
    if unsafe { DwmFlush() }.is_err() {
        std::thread::sleep(Duration::from_millis(16));
    }
}

/// Installs a low-memory system resource notification listener (`LowMemoryResourceNotification`)
/// that invokes `callback` with cooldown throttling when Windows enters low physical memory.
pub(crate) fn install_memory_pressure_handler(callback: impl Fn() + Send + Sync + 'static) {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("nami-win32-memory-pressure".into())
        .spawn(move || unsafe {
            let Ok(handle) = CreateMemoryResourceNotification(LowMemoryResourceNotification) else {
                return;
            };
            if handle.is_invalid() {
                return;
            }
            loop {
                if WaitForSingleObject(handle, INFINITE).0 != 0 {
                    break;
                }
                callback();
                // Cooldown so sustained low memory does not spin purge loops.
                std::thread::sleep(Duration::from_secs(30));
            }
            let _ = CloseHandle(handle);
        });
}

/// Returns the effective DPI scale factor (`>= 1.0`) of the monitor nearest to `point`.
pub(crate) fn monitor_scale_for_point(point: ScreenPoint) -> Option<f64> {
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
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() && dpi_x >= 96
        {
            Some(f64::from(dpi_x) / 96.0)
        } else {
            Some(1.0)
        }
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

/// Monotonic millisecond timestamp of the most recent blur-driven hide of the clipboard window,
/// used by tray left-click handling to distinguish a click that just closed the window from
/// a fresh click meant to open it.
static LAST_CLIPBOARD_BLUR_HIDE_MS: AtomicU64 = AtomicU64::new(0);
static MONOTONIC_EPOCH: OnceLock<Instant> = OnceLock::new();

fn monotonic_ms() -> u64 {
    let origin = MONOTONIC_EPOCH.get_or_init(Instant::now);
    origin.elapsed().as_millis() as u64
}

pub(crate) fn note_clipboard_blur_hide() {
    LAST_CLIPBOARD_BLUR_HIDE_MS.store(monotonic_ms().max(1), Ordering::SeqCst);
}

pub(crate) fn clipboard_hidden_by_blur_recently(within_ms: u64) -> bool {
    let ts = LAST_CLIPBOARD_BLUR_HIDE_MS.load(Ordering::SeqCst);
    ts != 0 && monotonic_ms().saturating_sub(ts) <= within_ms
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
    fn acrylic_backdrop_is_disabled_for_wallpaper_full_opacity_or_reduced_transparency() {
        assert!(should_use_acrylic_backdrop_with_system(false, 0, true));
        assert!(should_use_acrylic_backdrop_with_system(false, 72, true));
        assert!(should_use_acrylic_backdrop_with_system(false, 99, true));
        assert!(!should_use_acrylic_backdrop_with_system(false, 100, true));
        assert!(!should_use_acrylic_backdrop_with_system(true, 0, true));
        assert!(!should_use_acrylic_backdrop_with_system(true, 45, true));
        assert!(!should_use_acrylic_backdrop_with_system(false, 45, false));
    }

    #[test]
    fn wallpaper_cover_source_rect_preserves_aspect_and_alignment() {
        // Normal fast path (client fits inside full-canvas DIB).
        assert_eq!(
            compute_wallpaper_cover_source_rect(880, 640, 380, 640, false),
            (0, 0, 380, 640)
        );
        assert_eq!(
            compute_wallpaper_cover_source_rect(880, 640, 380, 640, true),
            (500, 0, 380, 640)
        );
        // Transient vertical drag-resize (client taller than DIB): must NOT squash 880 into 380.
        let (sx_l, sy_l, sw_l, sh_l) =
            compute_wallpaper_cover_source_rect(880, 640, 380, 800, false);
        assert_eq!((sx_l, sy_l, sh_l), (0, 0, 640));
        assert_eq!(sw_l, 304); // 640 * (380/800) = 304
        let (sx_r, sy_r, sw_r, sh_r) =
            compute_wallpaper_cover_source_rect(880, 640, 380, 800, true);
        assert_eq!((sx_r, sy_r, sw_r, sh_r), (880 - 304, 0, 304, 640));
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
