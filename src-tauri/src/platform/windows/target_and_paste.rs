use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentThreadId, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, LASTINPUTINFO, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    VK_V,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

use super::clipboard::clipboard_version;
use super::system::{application_icon_data_url_for_path, register_app_exe_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub hwnd: isize,
    pub pid: u32,
}

static LAST_FOREIGN_TARGET: OnceLock<Mutex<Option<Target>>> = OnceLock::new();

fn last_foreign_slot() -> &'static Mutex<Option<Target>> {
    LAST_FOREIGN_TARGET.get_or_init(|| Mutex::new(None))
}

fn hwnd_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    if !hwnd.0.is_null() {
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
    }
    pid
}

pub(crate) fn frontmost_is_self() -> bool {
    let hwnd = unsafe { GetForegroundWindow() };
    !hwnd.0.is_null() && hwnd_pid(hwnd) == std::process::id()
}

pub(crate) fn app_is_active() -> bool {
    frontmost_is_self()
}

pub fn capture_target() -> Option<Target> {
    let hwnd = unsafe { GetForegroundWindow() };
    let self_pid = std::process::id();
    if !hwnd.0.is_null() {
        let pid = hwnd_pid(hwnd);
        if pid != 0 && pid != self_pid {
            let target = Target {
                hwnd: hwnd.0 as isize,
                pid,
            };
            *nami::lock_or_recover(last_foreign_slot()) = Some(target);
            return Some(target);
        }
    }
    let cached = *nami::lock_or_recover(last_foreign_slot());
    cached.filter(|target| target_alive(*target))
}

pub fn capture_selection_target() -> Option<Target> {
    capture_target()
}

pub fn target_alive(target: Target) -> bool {
    if target.hwnd == 0 {
        return false;
    }
    let hwnd = HWND(target.hwnd as *mut _);
    unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

pub fn target_focused(target: Target) -> bool {
    if target.hwnd == 0 {
        return false;
    }
    let fg = unsafe { GetForegroundWindow() };
    fg.0 as isize == target.hwnd
}

pub fn activate(target: Target) -> bool {
    if !target_alive(target) {
        return false;
    }
    let hwnd = HWND(target.hwnd as *mut _);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if SetForegroundWindow(hwnd).as_bool() {
            return true;
        }
        // Fallback: attach thread input to current foreground thread briefly to hand off focus.
        let fg = GetForegroundWindow();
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
        let ok = SetForegroundWindow(hwnd).as_bool();
        if attached {
            let _ = AttachThreadInput(cur_thread, fg_thread, false);
        }
        ok || target_focused(target)
    }
}

pub(crate) fn hid_idle_duration() -> Option<Duration> {
    unsafe {
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if !GetLastInputInfo(&mut info).as_bool() {
            return None;
        }
        let now = GetTickCount();
        let elapsed_ms = now.wrapping_sub(info.dwTime);
        Some(Duration::from_millis(u64::from(elapsed_ms)))
    }
}

fn process_is_elevated(process_handle: windows::Win32::Foundation::HANDLE) -> Option<bool> {
    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        OpenProcessToken(process_handle, TOKEN_QUERY, &mut token).ok()?;
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            size,
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok.then_some(elevation.TokenIsElevated != 0)
    }
}

fn target_blocked_by_uipi(target: Target) -> bool {
    unsafe {
        let self_elevated = process_is_elevated(GetCurrentProcess()).unwrap_or(false);
        if self_elevated {
            return false;
        }
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, target.pid) else {
            return false;
        };
        let target_elevated = process_is_elevated(handle).unwrap_or(false);
        let _ = CloseHandle(handle);
        target_elevated
    }
}

fn key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key_is_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(i32::from(vk.0)) as u16 & 0x8000) != 0 }
}

pub fn paste_keys_down(target: Target, expected_version: i64) -> Result<(), &'static str> {
    if clipboard_version() != expected_version {
        return Err("clipboard_changed");
    }
    if !target_alive(target) {
        return Err("target_unavailable");
    }
    if target_blocked_by_uipi(target) {
        return Err("permission_required");
    }
    let mut inputs = Vec::with_capacity(6);
    // Release any held Alt/Shift/Win modifiers so Ctrl+V is delivered cleanly.
    for modifier in [VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN] {
        if key_is_down(modifier) {
            inputs.push(key_input(modifier, true));
        }
    }
    inputs.push(key_input(VK_CONTROL, false));
    inputs.push(key_input(VK_V, false));
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err("paste_failed");
    }
    Ok(())
}

pub fn paste_keys_up() -> Result<(), &'static str> {
    let inputs = [key_input(VK_V, true), key_input(VK_CONTROL, true)];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err("paste_failed");
    }
    Ok(())
}

fn process_exe_path(pid: u32) -> Option<PathBuf> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        Some(PathBuf::from(OsString::from_wide(&buf[..len as usize])))
    }
}

fn exe_identity_and_name(path: &Path) -> Option<(String, String)> {
    let file_name = path.file_name()?.to_str()?;
    let bundle_id = file_name.to_ascii_lowercase();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(file_name);
    let mut chars = stem.chars();
    let display = match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => stem.to_owned(),
    };
    Some((bundle_id, display))
}

pub(crate) fn source_app_for_hwnd(hwnd: HWND) -> (Option<String>, Option<serde_json::Value>) {
    let pid = hwnd_pid(hwnd);
    if pid == 0 || pid == std::process::id() {
        return (None, None);
    }
    let Some(exe_path) = process_exe_path(pid) else {
        return (None, None);
    };
    let Some((bundle_id, name)) = exe_identity_and_name(&exe_path) else {
        return (None, None);
    };
    register_app_exe_path(&bundle_id, &exe_path, &name);
    let icon_data_url = application_icon_data_url_for_path(&exe_path);
    let value = serde_json::json!({
        "bundleId": bundle_id,
        "name": name,
        "iconDataUrl": icon_data_url,
    });
    (Some(bundle_id), Some(value))
}

pub fn target_app_info(target: Target) -> Option<serde_json::Value> {
    if target.hwnd == 0 {
        return None;
    }
    source_app_for_hwnd(HWND(target.hwnd as *mut _)).1
}

// Phase 2 (P1) selection stubs taking Windows `Target`.
const UNAVAILABLE: &str = "platform_unavailable";

pub fn resend_selection_copy(_: Option<Target>) -> Result<(), &'static str> {
    Err(UNAVAILABLE)
}

pub fn begin_selection_copy(
    _: Option<Target>,
) -> Result<super::super::unsupported::CopySnapshot, &'static str> {
    Err(UNAVAILABLE)
}

pub fn selected_text(_: Option<Target>) -> Result<String, &'static str> {
    Err(UNAVAILABLE)
}

pub fn enable_selection_accessibility(
    _: Target,
) -> Result<super::super::unsupported::ManualAccessibility, &'static str> {
    Err(UNAVAILABLE)
}

pub fn wait_for_ax_ready(_: Target) -> bool {
    false
}

pub(crate) fn pick_excluded_app(
    _window: &tauri::Window,
    _dark: bool,
    callback: impl FnOnce(Result<Option<crate::clipboard_preferences::ExcludedApp>, String>)
        + Send
        + 'static,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("nami-pick-excluded-app".into())
        .spawn(move || {
            let result = pick_excluded_app_blocking();
            callback(result);
        })
        .map_err(|_| "picker_failed".to_owned())?;
    Ok(())
}

fn pick_excluded_app_blocking() -> Result<Option<crate::clipboard_preferences::ExcludedApp>, String>
{
    unsafe {
        let com_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = com_init.is_ok();
        let result = (|| -> Result<Option<crate::clipboard_preferences::ExcludedApp>, String> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                    .map_err(|_| "picker_failed".to_owned())?;
            let filters = [COMDLG_FILTERSPEC {
                pszName: w!("Applications (*.exe)"),
                pszSpec: w!("*.exe"),
            }];
            let _ = dialog.SetFileTypes(&filters);
            let _ = dialog.SetOptions(FOS_FILEMUSTEXIST);
            if dialog.Show(None).is_err() {
                return Ok(None);
            }
            let Ok(item) = dialog.GetResult() else {
                return Ok(None);
            };
            let Ok(pwstr) = item.GetDisplayName(SIGDN_FILESYSPATH) else {
                return Err("clipboard_invalid_app".into());
            };
            let path_str = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0.cast()));
            let path = PathBuf::from(&path_str);
            let Some((bundle_id, name)) = exe_identity_and_name(&path) else {
                return Err("clipboard_invalid_app".into());
            };
            register_app_exe_path(&bundle_id, &path, &name);
            let icon_data_url = application_icon_data_url_for_path(&path);
            Ok(Some(crate::clipboard_preferences::ExcludedApp {
                bundle_id,
                name,
                icon_data_url,
            }))
        })();
        if should_uninit {
            CoUninitialize();
        }
        result
    }
}
