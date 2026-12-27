use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::core::{w, GUID, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, GlobalFree, ERROR_ALREADY_EXISTS, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapDecoder, IWICImagingFactory, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, EnumClipboardFormats,
    GetClipboardData, GetClipboardFormatNameW, GetClipboardOwner, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, POWERBROADCAST_SETTING,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW,
    GetForegroundWindow, GetMessageW, PostMessageW, RegisterClassW, RegisterWindowMessageW,
    TranslateMessage, EVENT_SYSTEM_FOREGROUND, MSG, MSGFLT_ALLOW, PBT_APMRESUMEAUTOMATIC,
    PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, REGISTER_NOTIFICATION_FLAGS, SPI_SETLOGICALDPIOVERRIDE,
    SPI_SETWORKAREA, WINEVENT_OUTOFCONTEXT, WM_APP, WM_CLIPBOARDUPDATE, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_POWERBROADCAST, WM_SETTINGCHANGE, WNDCLASSW,
};

use super::super::{ClipboardCapture, ClipboardPayload, ClipboardRichSettleProbe};
use super::target_and_paste::{
    build_source_app_presentation, resolve_clipboard_source_for_capture, ClipboardSourceResolution,
};

const OPEN_CLIPBOARD_RETRIES: usize = 8;
const OPEN_CLIPBOARD_RETRY_DELAY: Duration = Duration::from_millis(12);
const MAX_CLIPBOARD_HTML_BYTES: usize = 4 * 1024 * 1024;
const MAX_CLIPBOARD_RTF_BYTES: usize = 4 * 1024 * 1024;
const WM_APP_REOPEN: u32 = WM_APP + 1;
// Windows GUID_CONSOLE_DISPLAY_STATE ({6FE69556-704A-47A0-8F24-C28D936FDA47})
const GUID_CONSOLE_DISPLAY_STATE: GUID = GUID::from_u128(0x6fe6_9556_704a_47a0_8f24_c28d_936f_da47);

type ClipboardObserver = Box<dyn Fn(i64) + Send + Sync + 'static>;
type ReopenObserver = Box<dyn Fn() + Send + Sync + 'static>;
type SimpleObserver = Box<dyn Fn() + Send + Sync + 'static>;
type DisplayDpiObserver = Box<dyn Fn(bool) + Send + Sync + 'static>;

static CLIPBOARD_OBSERVER: OnceLock<Mutex<Option<ClipboardObserver>>> = OnceLock::new();
static REOPEN_OBSERVER: OnceLock<Mutex<Option<ReopenObserver>>> = OnceLock::new();
static THEME_OBSERVER: OnceLock<Mutex<Option<SimpleObserver>>> = OnceLock::new();
static DISPLAY_DPI_OBSERVER: OnceLock<Mutex<Option<DisplayDpiObserver>>> = OnceLock::new();
static SLEEP_OBSERVER: OnceLock<Mutex<Option<SimpleObserver>>> = OnceLock::new();
static WAKE_OBSERVER: OnceLock<Mutex<Option<SimpleObserver>>> = OnceLock::new();
static LISTENER_STARTED: OnceLock<()> = OnceLock::new();
static SINGLE_INSTANCE_HANDLE: AtomicIsize = AtomicIsize::new(0);
static ACTIVATION_EPOCH: AtomicU64 = AtomicU64::new(1);
static CLIPBOARD_OWNER_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

pub fn activation_epoch() -> u64 {
    ACTIVATION_EPOCH.load(Ordering::Acquire)
}

unsafe extern "system" fn foreground_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if !super::target_and_paste::consume_expected_foreground_activation(hwnd) {
        ACTIVATION_EPOCH.fetch_add(1, Ordering::Release);
    }
    super::target_and_paste::record_foreground_hwnd(hwnd);
}

fn observer_slot() -> &'static Mutex<Option<ClipboardObserver>> {
    CLIPBOARD_OBSERVER.get_or_init(|| Mutex::new(None))
}

fn reopen_slot() -> &'static Mutex<Option<ReopenObserver>> {
    REOPEN_OBSERVER.get_or_init(|| Mutex::new(None))
}

fn theme_slot() -> &'static Mutex<Option<SimpleObserver>> {
    THEME_OBSERVER.get_or_init(|| Mutex::new(None))
}

fn display_dpi_slot() -> &'static Mutex<Option<DisplayDpiObserver>> {
    DISPLAY_DPI_OBSERVER.get_or_init(|| Mutex::new(None))
}

fn sleep_slot() -> &'static Mutex<Option<SimpleObserver>> {
    SLEEP_OBSERVER.get_or_init(|| Mutex::new(None))
}

fn wake_slot() -> &'static Mutex<Option<SimpleObserver>> {
    WAKE_OBSERVER.get_or_init(|| Mutex::new(None))
}

pub(crate) fn set_system_theme_observer(observer: impl Fn() + Send + Sync + 'static) {
    *nami::lock_or_recover(theme_slot()) = Some(Box::new(observer));
    ensure_listener_started();
}

pub(crate) fn set_display_dpi_observer(observer: impl Fn(bool) + Send + Sync + 'static) {
    *nami::lock_or_recover(display_dpi_slot()) = Some(Box::new(observer));
    ensure_listener_started();
}

pub(crate) fn install_display_sleep_observer(
    on_sleep: impl Fn() + Send + Sync + 'static,
    on_wake: impl Fn() + Send + Sync + 'static,
) {
    *nami::lock_or_recover(sleep_slot()) = Some(Box::new(on_sleep));
    *nami::lock_or_recover(wake_slot()) = Some(Box::new(on_wake));
    ensure_listener_started();
}

/// Ensures only one Nami instance runs per Windows user session.
/// If another instance is already running, notifies it to show its window and returns `false`.
pub(crate) fn ensure_single_instance_or_activate() -> bool {
    unsafe {
        let Ok(mutex) = CreateMutexW(None, false, w!("Local\\com.namipaste.nami.single_instance"))
        else {
            return true;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = windows::Win32::Foundation::CloseHandle(mutex);
            if let Ok(hwnd) = FindWindowW(w!("NamiClipboardListenerWindow"), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    let mut pid = 0u32;
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                        hwnd,
                        Some(&mut pid),
                    );
                    if pid != 0 {
                        let _ =
                            windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
                    }
                    let _ = PostMessageW(Some(hwnd), WM_APP_REOPEN, WPARAM(0), LPARAM(0));
                }
            }
            return false;
        }
        SINGLE_INSTANCE_HANDLE.store(mutex.0 as isize, Ordering::Release);
        true
    }
}

pub(crate) fn release_single_instance_lock() {
    let raw = SINGLE_INSTANCE_HANDLE.swap(0, Ordering::AcqRel);
    if raw != 0 {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(
                raw as *mut std::ffi::c_void,
            ));
        }
    }
}

pub(crate) fn set_reopen_observer(observer: impl Fn() + Send + Sync + 'static) {
    *nami::lock_or_recover(reopen_slot()) = Some(Box::new(observer));
    ensure_listener_started();
}

fn ensure_listener_started() {
    LISTENER_STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("nami-win32-clipboard-listener".into())
            .spawn(run_clipboard_listener_loop);
    });
}

pub fn clipboard_version() -> i64 {
    i64::from(unsafe { GetClipboardSequenceNumber() })
}

pub(crate) fn set_frontmost_clipboard_observer(observer: impl Fn(i64) + Send + Sync + 'static) {
    *nami::lock_or_recover(observer_slot()) = Some(Box::new(observer));
    ensure_listener_started();
}

unsafe extern "system" fn clipboard_listener_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        let version = clipboard_version();
        if let Some(observer) = nami::lock_or_recover(observer_slot()).as_ref() {
            observer(version);
        }
        return LRESULT(0);
    }
    if msg == WM_APP_REOPEN {
        if let Some(observer) = nami::lock_or_recover(reopen_slot()).as_ref() {
            observer();
        }
        return LRESULT(0);
    }
    if msg == WM_SETTINGCHANGE {
        if lparam.0 != 0 {
            let ptr = lparam.0 as *const u16;
            let mut len = 0usize;
            while len < 64 && unsafe { *ptr.add(len) } != 0 {
                len += 1;
            }
            let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
            if String::from_utf16_lossy(slice).eq_ignore_ascii_case("ImmersiveColorSet") {
                if let Some(observer) = nami::lock_or_recover(theme_slot()).as_ref() {
                    observer();
                }
            }
        }
        if wparam.0 == SPI_SETWORKAREA.0 as usize
            || wparam.0 == SPI_SETLOGICALDPIOVERRIDE.0 as usize
        {
            if let Some(observer) = nami::lock_or_recover(display_dpi_slot()).as_ref() {
                observer(false);
            }
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_DISPLAYCHANGE || msg == WM_DPICHANGED {
        if let Some(observer) = nami::lock_or_recover(display_dpi_slot()).as_ref() {
            observer(false);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let taskbar_created = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        if let Some(observer) = nami::lock_or_recover(display_dpi_slot()).as_ref() {
            observer(true);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_POWERBROADCAST {
        let event = wparam.0 as u32;
        if event == PBT_APMSUSPEND {
            if let Some(observer) = nami::lock_or_recover(sleep_slot()).as_ref() {
                observer();
            }
        } else if event == PBT_APMRESUMEAUTOMATIC {
            if let Some(observer) = nami::lock_or_recover(wake_slot()).as_ref() {
                observer();
            }
        } else if event == PBT_POWERSETTINGCHANGE && lparam.0 != 0 {
            let setting = unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) };
            if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && setting.DataLength >= 4 {
                let state_val = u32::from_ne_bytes(unsafe {
                    let ptr = setting.Data.as_ptr();
                    [*ptr, *ptr.add(1), *ptr.add(2), *ptr.add(3)]
                });
                if state_val == 0 {
                    if let Some(observer) = nami::lock_or_recover(sleep_slot()).as_ref() {
                        observer();
                    }
                } else if let Some(observer) = nami::lock_or_recover(wake_slot()).as_ref() {
                    observer();
                }
            }
        }
        return LRESULT(1);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn run_clipboard_listener_loop() {
    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("NamiClipboardListenerWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(clipboard_listener_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            Default::default(),
            class_name,
            w!("NamiClipboardListener"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) else {
            return;
        };
        if AddClipboardFormatListener(hwnd).is_err() {
            return;
        }
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        if taskbar_created != 0 {
            TASKBAR_CREATED_MSG.store(taskbar_created, Ordering::Relaxed);
            let _ = ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, None);
        }
        CLIPBOARD_OWNER_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        super::target_and_paste::record_foreground_hwnd(GetForegroundWindow());
        let fg_hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        let power_notify = RegisterPowerSettingNotification(
            HANDLE(hwnd.0),
            &GUID_CONSOLE_DISPLAY_STATE,
            REGISTER_NOTIFICATION_FLAGS(0),
        )
        .ok();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(handle) = power_notify {
            let _ = UnregisterPowerSettingNotification(handle);
        }
        if !fg_hook.0.is_null() {
            let _ = UnhookWinEvent(fg_hook);
        }
        CLIPBOARD_OWNER_HWND.store(0, Ordering::SeqCst);
    }
}

struct ClipboardGuard {
    owner: Option<HWND>,
}

impl ClipboardGuard {
    fn open() -> Result<Self, &'static str> {
        let raw_owner = CLIPBOARD_OWNER_HWND.load(Ordering::SeqCst);
        let owner = (raw_owner != 0).then_some(HWND(raw_owner as *mut std::ffi::c_void));
        for attempt in 0..OPEN_CLIPBOARD_RETRIES {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Ok(Self { owner });
            }
            if attempt + 1 < OPEN_CLIPBOARD_RETRIES {
                std::thread::sleep(OPEN_CLIPBOARD_RETRY_DELAY);
            }
        }
        Err("clipboard_busy")
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn register_format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) }
}

fn format_png() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| register_format("PNG"))
}

fn format_html() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| register_format("HTML Format"))
}

fn format_rtf() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| register_format("Rich Text Format"))
}

fn format_exclude_monitor() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| register_format("ExcludeClipboardContentFromMonitorProcessing"))
}

fn format_can_include_history() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| register_format("CanIncludeInClipboardHistory"))
}

fn format_viewer_ignore() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| register_format("Clipboard Viewer Ignore"))
}

enum FormatReadResult {
    Missing,
    Oversized,
    Bytes(Vec<u8>),
}

fn read_format_bytes_detailed(format: u32, max_bytes: usize) -> FormatReadResult {
    if format == 0 {
        return FormatReadResult::Missing;
    }
    unsafe {
        if IsClipboardFormatAvailable(format).is_err() {
            return FormatReadResult::Missing;
        }
        let Ok(handle) = GetClipboardData(format) else {
            return FormatReadResult::Missing;
        };
        let hglobal = HGLOBAL(handle.0);
        let size = GlobalSize(hglobal);
        if size == 0 {
            return FormatReadResult::Missing;
        }
        if size > max_bytes {
            return FormatReadResult::Oversized;
        }
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return FormatReadResult::Missing;
        }
        let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
        let bytes = slice.to_vec();
        let _ = GlobalUnlock(hglobal);
        FormatReadResult::Bytes(bytes)
    }
}

fn read_format_bytes(format: u32, max_bytes: usize) -> Option<Vec<u8>> {
    match read_format_bytes_detailed(format, max_bytes) {
        FormatReadResult::Bytes(bytes) => Some(bytes),
        FormatReadResult::Missing | FormatReadResult::Oversized => None,
    }
}

fn read_unicode_text(max_bytes: usize) -> Option<String> {
    let raw = read_format_bytes(
        u32::from(CF_UNICODETEXT.0),
        max_bytes.saturating_mul(2).saturating_add(4),
    )?;
    let u16_len = raw.len() / 2;
    let mut wide = Vec::with_capacity(u16_len);
    for &[lo, hi] in raw.as_chunks::<2>().0 {
        let unit = u16::from_le_bytes([lo, hi]);
        if unit == 0 {
            break;
        }
        wide.push(unit);
    }
    let text = String::from_utf16_lossy(&wide);
    if text.len() > max_bytes {
        return None;
    }
    Some(text)
}

fn read_hdrop_paths() -> Option<Vec<String>> {
    unsafe {
        if IsClipboardFormatAvailable(u32::from(CF_HDROP.0)).is_err() {
            return None;
        }
        let handle = GetClipboardData(u32::from(CF_HDROP.0)).ok()?;
        let hdrop = HDROP(handle.0);
        let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
        if count == 0 {
            return None;
        }
        let limit = (count as usize).min(nami::clipboard::MAX_FILE_COUNT);
        let mut paths = Vec::with_capacity(limit);
        for index in 0..limit {
            let len = DragQueryFileW(hdrop, index as u32, None);
            if len == 0 || len > 4096 {
                continue;
            }
            let mut buf = vec![0u16; len as usize + 1];
            let copied = DragQueryFileW(hdrop, index as u32, Some(&mut buf));
            if copied == 0 {
                continue;
            }
            let os = OsString::from_wide(&buf[..copied as usize]);
            if let Some(path_str) = os.to_str() {
                if nami::clipboard::open_target::is_safe_local_file_path(Path::new(path_str)) {
                    paths.push(path_str.to_owned());
                }
            }
        }
        (!paths.is_empty()).then_some(paths)
    }
}

fn clipboard_has_privacy_exclusion(ignored_type: &impl Fn(&str) -> bool) -> bool {
    unsafe {
        if IsClipboardFormatAvailable(format_exclude_monitor()).is_ok()
            || IsClipboardFormatAvailable(format_viewer_ignore()).is_ok()
        {
            return true;
        }
        if let Some(bytes) = read_format_bytes(format_can_include_history(), 16) {
            if bytes.len() >= 4 && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) == 0
            {
                return true;
            }
        }
        let mut fmt = EnumClipboardFormats(0);
        let mut name_buf = [0u16; 256];
        while fmt != 0 {
            let len = GetClipboardFormatNameW(fmt, &mut name_buf);
            if len > 0 {
                let name = String::from_utf16_lossy(&name_buf[..len as usize]);
                if ignored_type(&name)
                    || matches!(
                        name.as_str(),
                        "org.nspasteboard.ConcealedType"
                            | "org.nspasteboard.TransientType"
                            | "org.nspasteboard.AutoGeneratedType"
                    )
                {
                    return true;
                }
            }
            fmt = EnumClipboardFormats(fmt);
        }
    }
    false
}

/// Extracts the HTML fragment (or full HTML body) from a Windows `CF_HTML` clipboard payload.
pub(crate) fn extract_cf_html_fragment(raw: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(raw).ok()?;
    let mut start_fragment: Option<usize> = None;
    let mut end_fragment: Option<usize> = None;
    let mut start_html: Option<usize> = None;
    let mut end_html: Option<usize> = None;
    for line in text.lines().take(12) {
        if let Some(v) = line.strip_prefix("StartFragment:") {
            start_fragment = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("EndFragment:") {
            end_fragment = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("StartHTML:") {
            start_html = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("EndHTML:") {
            end_html = v.trim().parse().ok();
        }
    }
    let slice = match (start_fragment, end_fragment) {
        (Some(s), Some(e)) if s < e && e <= raw.len() => &raw[s..e],
        _ => match (start_html, end_html) {
            (Some(s), Some(e)) if s < e && e <= raw.len() => &raw[s..e],
            _ => raw,
        },
    };
    let trimmed = slice.trim_ascii();
    (!trimmed.is_empty()).then(|| trimmed.to_vec())
}

/// Wraps an HTML UTF-8 byte slice into the standard Windows `HTML Format` (`CF_HTML`) envelope.
pub(crate) fn format_cf_html(html: &[u8]) -> Vec<u8> {
    const PREFIX: &str = "<html><body><!--StartFragment-->";
    const SUFFIX: &str = "<!--EndFragment--></body></html>";
    // Fixed-width 10-digit offsets make header length deterministic (105 bytes).
    let header_template = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
    let start_html = header_template.len();
    let start_fragment = start_html + PREFIX.len();
    let end_fragment = start_fragment + html.len();
    let end_html = end_fragment + SUFFIX.len();
    let header = format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
    );
    let mut out = Vec::with_capacity(end_html + 1);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(PREFIX.as_bytes());
    out.extend_from_slice(html);
    out.extend_from_slice(SUFFIX.as_bytes());
    out.push(0);
    out
}

/// Wraps raw Windows `CF_DIB` / `CF_DIBV5` bytes with a 14-byte `BITMAPFILEHEADER` so WIC can decode it.
pub(super) fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    if header_size < 40 || header_size > dib.len() {
        return None;
    }
    let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
    let clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]) as usize;

    let palette_bytes = if clr_used > 0 {
        clr_used.saturating_mul(4)
    } else if bit_count <= 8 {
        (1usize << bit_count).saturating_mul(4)
    } else if header_size == 40 && compression == 3 {
        // BI_BITFIELDS adds 3 DWORD masks after a 40-byte BITMAPINFOHEADER.
        12
    } else {
        0
    };
    let pixel_offset = 14usize
        .checked_add(header_size)?
        .checked_add(palette_bytes)?;
    let total_size = 14usize.checked_add(dib.len())?;
    let mut bmp = Vec::with_capacity(total_size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(total_size as u32).to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&(pixel_offset as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

/// Converts a Windows BMP/DIB byte buffer into PNG bytes using Windows Imaging Component (WIC).
pub(crate) fn encode_image_to_png_via_wic(input_bytes: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let com_init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = com_init.is_ok();
        let result = (|| -> windows::core::Result<Vec<u8>> {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let in_stream = factory.CreateStream()?;
            in_stream.InitializeFromMemory(input_bytes)?;
            let decoder: IWICBitmapDecoder = factory.CreateDecoderFromStream(
                &in_stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnLoad,
            )?;
            let frame = decoder.GetFrame(0)?;
            let converter = factory.CreateFormatConverter()?;
            converter.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                windows::Win32::Graphics::Imaging::WICBitmapDitherTypeNone,
                None,
                0.0,
                windows::Win32::Graphics::Imaging::WICBitmapPaletteTypeCustom,
            )?;

            let out_stream = windows::Win32::UI::Shell::SHCreateMemStream(None)
                .ok_or_else(windows::core::Error::from_thread)?;
            let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(
                &out_stream,
                windows::Win32::Graphics::Imaging::WICBitmapEncoderNoCache,
            )?;
            let mut out_frame = None;
            encoder.CreateNewFrame(&mut out_frame, std::ptr::null_mut())?;
            let out_frame = out_frame.ok_or_else(windows::core::Error::from_thread)?;
            out_frame.Initialize(None)?;
            out_frame.WriteSource(&converter, std::ptr::null())?;
            out_frame.Commit()?;
            encoder.Commit()?;

            let mut stat = windows::Win32::System::Com::STATSTG::default();
            out_stream.Stat(&mut stat, windows::Win32::System::Com::STATFLAG_NONAME)?;
            let len = usize::try_from(stat.cbSize).unwrap_or(0);
            if len == 0 || len > nami::clipboard::MAX_IMAGE_BYTES {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_FAIL,
                ));
            }
            out_stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None)?;
            let mut png = vec![0u8; len];
            let mut read = 0u32;
            out_stream
                .Read(png.as_mut_ptr().cast(), len as u32, Some(&mut read))
                .ok()?;
            png.truncate(read as usize);
            Ok(png)
        })();
        if should_uninit {
            CoUninitialize();
        }
        result.ok()
    }
}

/// Decodes a PNG/image buffer into a 32-bit bottom-up `CF_DIB` payload for legacy Win32 paste targets.
fn encode_image_to_dib_via_wic(input_bytes: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let com_init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = com_init.is_ok();
        let result = (|| -> windows::core::Result<Vec<u8>> {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let in_stream = factory.CreateStream()?;
            in_stream.InitializeFromMemory(input_bytes)?;
            let decoder: IWICBitmapDecoder = factory.CreateDecoderFromStream(
                &in_stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnLoad,
            )?;
            let frame = decoder.GetFrame(0)?;
            let mut width = 0u32;
            let mut height = 0u32;
            frame.GetSize(&mut width, &mut height)?;
            if width == 0
                || height == 0
                || u64::from(width) * u64::from(height) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS
            {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_FAIL,
                ));
            }
            let converter = factory.CreateFormatConverter()?;
            converter.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                windows::Win32::Graphics::Imaging::WICBitmapDitherTypeNone,
                None,
                0.0,
                windows::Win32::Graphics::Imaging::WICBitmapPaletteTypeCustom,
            )?;
            let stride = width
                .checked_mul(4)
                .ok_or_else(windows::core::Error::from_thread)?;
            let pixel_bytes = (stride as usize)
                .checked_mul(height as usize)
                .ok_or_else(windows::core::Error::from_thread)?;
            let mut top_down = vec![0u8; pixel_bytes];
            converter.CopyPixels(std::ptr::null(), stride, &mut top_down)?;

            // Build BITMAPINFOHEADER (40 bytes) + bottom-up BGRA rows.
            let mut dib = Vec::with_capacity(40 + pixel_bytes);
            dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
            dib.extend_from_slice(&(width as i32).to_le_bytes()); // biWidth
            dib.extend_from_slice(&(height as i32).to_le_bytes()); // biHeight (positive = bottom-up)
            dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
            dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
            dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
            dib.extend_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage
            dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
            dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
            dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
            dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant
            for row in (0..height as usize).rev() {
                let start = row * stride as usize;
                dib.extend_from_slice(&top_down[start..start + stride as usize]);
            }
            Ok(dib)
        })();
        if should_uninit {
            CoUninitialize();
        }
        result.ok()
    }
}

enum ImageReadOutcome {
    Missing,
    SkippedOversized,
    Accepted(ClipboardPayload),
}

fn has_clipboard_image_format() -> bool {
    unsafe {
        let png = format_png();
        (png != 0 && IsClipboardFormatAvailable(png).is_ok())
            || IsClipboardFormatAvailable(u32::from(CF_DIBV5.0)).is_ok()
            || IsClipboardFormatAvailable(u32::from(CF_DIB.0)).is_ok()
    }
}

fn read_clipboard_image(max_bytes: usize) -> ImageReadOutcome {
    if !has_clipboard_image_format() {
        return ImageReadOutcome::Missing;
    }
    let mut saw_oversized = false;
    match read_format_bytes_detailed(format_png(), max_bytes) {
        FormatReadResult::Bytes(png) => {
            if super::super::clipboard_common::plausible_image_container(&png, "png") {
                return ImageReadOutcome::Accepted(ClipboardPayload::Image {
                    bytes: png,
                    extension: "png".into(),
                });
            }
        }
        FormatReadResult::Oversized => saw_oversized = true,
        FormatReadResult::Missing => {}
    }
    // Uncompressed 32bpp DIBs (e.g. 4K screenshots) are much larger than their PNG
    // encoding; allow up to 8x (capped at 64 MiB) before enforcing `max_bytes` on the PNG.
    let dib_budget = max_bytes.saturating_mul(8).min(64 * 1024 * 1024);
    let dib = match read_format_bytes_detailed(u32::from(CF_DIBV5.0), dib_budget) {
        FormatReadResult::Bytes(bytes) => Some(bytes),
        FormatReadResult::Oversized => {
            saw_oversized = true;
            None
        }
        FormatReadResult::Missing => None,
    }
    .or_else(
        || match read_format_bytes_detailed(u32::from(CF_DIB.0), dib_budget) {
            FormatReadResult::Bytes(bytes) => Some(bytes),
            FormatReadResult::Oversized => {
                saw_oversized = true;
                None
            }
            FormatReadResult::Missing => None,
        },
    );
    let Some(dib) = dib else {
        return if saw_oversized {
            ImageReadOutcome::SkippedOversized
        } else {
            ImageReadOutcome::Missing
        };
    };
    let Some(bmp) = dib_to_bmp(&dib) else {
        return ImageReadOutcome::Missing;
    };
    let Some(png) = encode_image_to_png_via_wic(&bmp) else {
        return ImageReadOutcome::Missing;
    };
    if png.len() <= max_bytes {
        ImageReadOutcome::Accepted(ClipboardPayload::Image {
            bytes: png,
            extension: "png".into(),
        })
    } else {
        ImageReadOutcome::SkippedOversized
    }
}

fn read_text_payload(text_limit: usize) -> Option<ClipboardPayload> {
    let text = read_unicode_text(text_limit)
        .filter(|t| super::super::clipboard_common::has_meaningful_plain_text(t))?;
    let html_limit = text_limit.min(MAX_CLIPBOARD_HTML_BYTES);
    let rtf_limit = text_limit.min(MAX_CLIPBOARD_RTF_BYTES);
    let html =
        read_format_bytes(format_html(), html_limit).and_then(|raw| extract_cf_html_fragment(&raw));
    let rtf = read_format_bytes(format_rtf(), rtf_limit).filter(|raw| !raw.is_empty());
    if html.is_some() || rtf.is_some() {
        Some(ClipboardPayload::RichText {
            text,
            formatting: nami::clipboard::ClipboardTextFormatting { html, rtf },
        })
    } else {
        Some(ClipboardPayload::Text(text))
    }
}

#[derive(Default)]
pub struct RemainingFiles {}

impl RemainingFiles {
    pub fn pending(&self) -> bool {
        false
    }

    pub fn read_next(
        &mut self,
        _capture: &mut ClipboardCapture,
        _excluded: impl Fn(&str) -> bool,
    ) -> Result<bool, &'static str> {
        Ok(false)
    }
}

pub struct RichTextSample;

pub fn probe_clipboard_rich_settle(
    _excluded: impl Fn(&str) -> bool,
    _ignored_type: impl Fn(&str) -> bool,
    _previous: Option<ClipboardRichSettleProbe>,
    _sample: &mut Option<RichTextSample>,
) -> Result<Option<ClipboardRichSettleProbe>, &'static str> {
    // Windows clipboard updates are atomic per OpenClipboard/CloseClipboard transaction.
    Ok(None)
}

#[allow(dead_code)]
pub fn read_clipboard(
    excluded: impl Fn(&str) -> bool,
) -> Result<Option<ClipboardCapture>, &'static str> {
    read_clipboard_filtered(
        excluded,
        |_| false,
        nami::clipboard::CaptureSizeLimits::unbounded_strict(),
        None,
        None,
    )
}

pub fn read_clipboard_filtered(
    excluded: impl Fn(&str) -> bool,
    ignored_type: impl Fn(&str) -> bool,
    limits: nami::clipboard::CaptureSizeLimits,
    _sample: Option<RichTextSample>,
    _remaining: Option<&mut RemainingFiles>,
) -> Result<Option<ClipboardCapture>, &'static str> {
    // Check UIA password focus before acquiring the global Win32 clipboard lock.
    if super::selection::secure_input() {
        return Ok(None);
    }

    let (version, source_identity, payload) = {
        let _guard = ClipboardGuard::open()?;
        let version = clipboard_version();
        if clipboard_has_privacy_exclusion(&ignored_type) {
            return Ok(None);
        }

        let (owner, foreground) = unsafe {
            (
                GetClipboardOwner().unwrap_or_default(),
                GetForegroundWindow(),
            )
        };
        let source_identity =
            match resolve_clipboard_source_for_capture(owner, foreground, &excluded) {
                ClipboardSourceResolution::Excluded => return Ok(None),
                ClipboardSourceResolution::Included(identity) => identity,
            };

        let image_limit = limits
            .max_image_bytes
            .unwrap_or(nami::clipboard::MAX_IMAGE_BYTES)
            .min(nami::clipboard::MAX_IMAGE_BYTES);
        let text_limit = limits
            .max_text_bytes
            .unwrap_or(nami::clipboard::MAX_TEXT_BYTES)
            .min(nami::clipboard::MAX_TEXT_BYTES);
        let prefer_text_over_image = source_identity
            .as_ref()
            .is_some_and(super::target_and_paste::ProcessIdentity::prefers_text_over_image);

        // 1. File list (CF_HDROP) takes precedence over text/image representations.
        // 2. Match macOS precedence: Office apps prefer text/rich text over preview bitmaps,
        //    while browsers and general apps prefer raster images over accompanying alt/URL text.
        let payload = if let Some(paths) = read_hdrop_paths() {
            Some(ClipboardPayload::Files(paths))
        } else if prefer_text_over_image {
            read_text_payload(text_limit).or_else(|| match read_clipboard_image(image_limit) {
                ImageReadOutcome::Accepted(payload) => Some(payload),
                ImageReadOutcome::Missing | ImageReadOutcome::SkippedOversized => None,
            })
        } else {
            match read_clipboard_image(image_limit) {
                ImageReadOutcome::Accepted(payload) => Some(payload),
                ImageReadOutcome::SkippedOversized => None,
                ImageReadOutcome::Missing => read_text_payload(text_limit),
            }
        };

        (version, source_identity, payload)
    };

    // `_guard` has already called `CloseClipboard()`. Only build source-app presentation
    // (PE/AppsFolder/icon lookup + background metadata persistence) when a payload was captured.
    let Some(payload) = payload else {
        return Ok(None);
    };
    let source_app = source_identity.as_ref().map(build_source_app_presentation);
    Ok(Some(ClipboardCapture {
        version,
        payload,
        source_app,
    }))
}

fn set_clipboard_bytes(format: u32, data: &[u8]) -> Result<(), &'static str> {
    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, data.len()).map_err(|_| "clipboard_write")?;
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return Err("clipboard_write");
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
        let _ = GlobalUnlock(hglobal);
        if SetClipboardData(format, Some(HANDLE(hglobal.0))).is_err() {
            let _ = GlobalFree(Some(hglobal));
            return Err("clipboard_write");
        }
        Ok(())
    }
}

fn set_clipboard_unicode(text: &str) -> Result<(), &'static str> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let bytes = unsafe {
        std::slice::from_raw_parts(
            wide.as_ptr().cast::<u8>(),
            wide.len() * std::mem::size_of::<u16>(),
        )
    };
    set_clipboard_bytes(u32::from(CF_UNICODETEXT.0), bytes)
}

fn set_clipboard_hdrop(paths: &[String]) -> Result<(), &'static str> {
    let mut wide_list: Vec<u16> = Vec::new();
    for path in paths {
        wide_list.extend(Path::new(path).as_os_str().encode_wide());
        wide_list.push(0);
    }
    wide_list.push(0); // double-NUL terminator

    let header_size = std::mem::size_of::<DROPFILES>();
    let payload_bytes = wide_list.len() * std::mem::size_of::<u16>();
    let mut buf = vec![0u8; header_size + payload_bytes];
    let dropfiles = DROPFILES {
        pFiles: header_size as u32,
        pt: Default::default(),
        fNC: false.into(),
        fWide: true.into(),
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&dropfiles as *const DROPFILES).cast::<u8>(),
            buf.as_mut_ptr(),
            header_size,
        );
        std::ptr::copy_nonoverlapping(
            wide_list.as_ptr().cast::<u8>(),
            buf.as_mut_ptr().add(header_size),
            payload_bytes,
        );
    }
    set_clipboard_bytes(u32::from(CF_HDROP.0), &buf)
}

pub fn write_text(text: &str) -> Result<i64, (&'static str, Option<i64>)> {
    let owner = {
        let guard = ClipboardGuard::open().map_err(|e| (e, None))?;
        unsafe { EmptyClipboard() }.map_err(|_| ("clipboard_write", None))?;
        set_clipboard_unicode(text).map_err(|e| (e, None))?;
        guard.owner
    };
    let version = clipboard_version();
    if let Some(expected_owner) = owner {
        if let Ok(actual_owner) = unsafe { GetClipboardOwner() } {
            if actual_owner != expected_owner {
                return Err(("clipboard_changed", Some(version)));
            }
        }
    }
    Ok(version)
}

pub fn write_clipboard(payload: &ClipboardPayload) -> Result<i64, (&'static str, Option<i64>)> {
    write_clipboard_preverified(payload)
}

fn write_image_formats_open(bytes: &[u8]) -> Result<(), &'static str> {
    let png = if super::super::clipboard_common::png_bytes(bytes) {
        bytes.to_vec()
    } else {
        encode_image_to_png_via_wic(bytes).ok_or("clipboard_image_format")?
    };
    set_clipboard_bytes(format_png(), &png)?;
    if let Some(dib) = encode_image_to_dib_via_wic(&png) {
        set_clipboard_bytes(u32::from(CF_DIB.0), &dib)?;
    }
    Ok(())
}

pub fn write_clipboard_preverified(
    payload: &ClipboardPayload,
) -> Result<i64, (&'static str, Option<i64>)> {
    let owner = {
        let guard = ClipboardGuard::open().map_err(|e| (e, None))?;
        unsafe { EmptyClipboard() }.map_err(|_| ("clipboard_write", None))?;
        match payload {
            ClipboardPayload::Text(text) => {
                set_clipboard_unicode(text).map_err(|e| (e, None))?;
            }
            ClipboardPayload::RichText { text, formatting } => {
                set_clipboard_unicode(text).map_err(|e| (e, None))?;
                if let Some(html) = &formatting.html {
                    let cf_html = format_cf_html(html);
                    set_clipboard_bytes(format_html(), &cf_html).map_err(|e| (e, None))?;
                }
                if let Some(rtf) = &formatting.rtf {
                    let mut nul_terminated = rtf.clone();
                    if nul_terminated.last() != Some(&0) {
                        nul_terminated.push(0);
                    }
                    set_clipboard_bytes(format_rtf(), &nul_terminated).map_err(|e| (e, None))?;
                }
            }
            ClipboardPayload::Image { bytes, .. }
            | ClipboardPayload::FilesImage {
                bytes,
                image_fallback: true,
                ..
            } => {
                write_image_formats_open(bytes).map_err(|e| (e, None))?;
            }
            ClipboardPayload::FilesImage {
                paths,
                bytes,
                image_fallback: false,
                ..
            } => {
                // Mirror macOS: write both CF_HDROP (file paste) and PNG/CF_DIB (image paste)
                // so Explorer receives the file while bitmap-only apps receive the image pixels.
                set_clipboard_hdrop(paths).map_err(|e| (e, None))?;
                if !bytes.is_empty() {
                    let _ = write_image_formats_open(bytes);
                }
            }
            ClipboardPayload::Files(paths) => {
                set_clipboard_hdrop(paths).map_err(|e| (e, None))?;
            }
        }
        guard.owner
    };
    // Read sequence number after CloseClipboard() so synthesized text/DIB formats
    // (CF_LOCALE/CF_TEXT/CF_OEMTEXT, CF_BITMAP/CF_DIBV5) are reflected in version.
    let version = clipboard_version();
    if let Some(expected_owner) = owner {
        if let Ok(actual_owner) = unsafe { GetClipboardOwner() } {
            if actual_owner != expected_owner {
                return Err(("clipboard_changed", Some(version)));
            }
        }
    }
    Ok(version)
}

/// Pre-transcodes non-PNG image payloads to PNG on the calling worker thread so
/// `export_png` succeeds for JPEG/WebP/TIFF drag-outs and main-thread clipboard writes
/// never stall on WIC decoding/encoding.
pub fn prepare_image_paste(payload: ClipboardPayload) -> ClipboardPayload {
    match payload {
        ClipboardPayload::Image { bytes, extension } => {
            if super::super::clipboard_common::png_bytes(&bytes) {
                ClipboardPayload::Image { bytes, extension }
            } else if let Some(png) = encode_image_to_png_via_wic(&bytes) {
                ClipboardPayload::Image {
                    bytes: png,
                    extension: "png".into(),
                }
            } else {
                ClipboardPayload::Image { bytes, extension }
            }
        }
        ClipboardPayload::FilesImage {
            paths,
            bytes,
            extension,
            image_fallback,
        } => {
            if bytes.is_empty() || super::super::clipboard_common::png_bytes(&bytes) {
                ClipboardPayload::FilesImage {
                    paths,
                    bytes,
                    extension,
                    image_fallback,
                }
            } else if let Some(png) = encode_image_to_png_via_wic(&bytes) {
                ClipboardPayload::FilesImage {
                    paths,
                    bytes: png,
                    extension: "png".into(),
                    image_fallback,
                }
            } else {
                ClipboardPayload::FilesImage {
                    paths,
                    bytes,
                    extension,
                    image_fallback,
                }
            }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cf_html_roundtrip_extracts_fragment() {
        let html = b"<b>Hello Nami</b>";
        let formatted = format_cf_html(html);
        let extracted = extract_cf_html_fragment(&formatted).expect("fragment");
        assert_eq!(extracted, html);
    }

    #[test]
    fn dib_to_bmp_rejects_short_headers() {
        assert!(dib_to_bmp(&[0u8; 10]).is_none());
    }
}
