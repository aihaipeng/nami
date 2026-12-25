use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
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
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, LASTINPUTINFO, VIRTUAL_KEY, VK_CONTROL, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_V,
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

pub(super) fn target_blocked_by_uipi(target: Target) -> bool {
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

pub(super) fn key_input_ext(vk: VIRTUAL_KEY, key_up: bool, extended: bool) -> INPUT {
    let mut flags = if key_up {
        KEYEVENTF_KEYUP
    } else {
        Default::default()
    };
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

pub(super) fn key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    key_input_ext(vk, key_up, false)
}

pub(super) fn key_is_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(i32::from(vk.0)) as u16 & 0x8000) != 0 }
}

fn release_modifier_pair(
    inputs: &mut Vec<INPUT>,
    left: VIRTUAL_KEY,
    right: VIRTUAL_KEY,
    generic: VIRTUAL_KEY,
    is_down: &impl Fn(VIRTUAL_KEY) -> bool,
) {
    let mut released = false;
    for (vk, extended) in [(left, false), (right, true)] {
        if is_down(vk) {
            inputs.push(key_input_ext(vk, true, extended));
            released = true;
        }
    }
    if !released && is_down(generic) {
        inputs.push(key_input(generic, true));
    }
}

/// Builds a clean `Ctrl+<key>` sequence matching macOS `CGEventSetFlags(Command)`:
/// presses `VK_CONTROL` before releasing any held Alt/Shift/Win modifiers so
/// releasing Alt never triggers Win32 `WM_SYSCOMMAND(SC_KEYMENU)` menu-bar focus.
pub(super) fn build_ctrl_chord_inputs(
    key: VIRTUAL_KEY,
    release_key_and_ctrl: bool,
    is_down: impl Fn(VIRTUAL_KEY) -> bool,
) -> Vec<INPUT> {
    let mut inputs = Vec::with_capacity(10);
    let ctrl_already_down = is_down(VK_CONTROL);
    if !ctrl_already_down {
        inputs.push(key_input(VK_CONTROL, false));
    }
    release_modifier_pair(&mut inputs, VK_LMENU, VK_RMENU, VK_MENU, &is_down);
    release_modifier_pair(&mut inputs, VK_LSHIFT, VK_RSHIFT, VK_SHIFT, &is_down);
    for modifier in [VK_LWIN, VK_RWIN] {
        if is_down(modifier) {
            inputs.push(key_input_ext(modifier, true, true));
        }
    }
    inputs.push(key_input(key, false));
    if release_key_and_ctrl {
        inputs.push(key_input(key, true));
        if !ctrl_already_down {
            inputs.push(key_input(VK_CONTROL, true));
        }
    }
    inputs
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
    let inputs = build_ctrl_chord_inputs(VK_V, false, key_is_down);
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

fn wide_path_nul(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn wide_str_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn query_pe_version_string(buf: &[u8], sub_block: &str) -> Option<String> {
    let query = wide_str_nul(sub_block);
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let mut len: u32 = 0;
    let ok = unsafe {
        VerQueryValueW(
            buf.as_ptr().cast(),
            PCWSTR(query.as_ptr()),
            &mut ptr,
            &mut len,
        )
        .as_bool()
    };
    if !ok || ptr.is_null() || len == 0 {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), len as usize) };
    let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    let text = String::from_utf16_lossy(&slice[..nul_pos])
        .trim()
        .to_owned();
    (!text.is_empty()).then_some(text)
}

fn read_pe_friendly_name(path: &Path) -> Option<String> {
    let wide_path = wide_path_nul(path);
    let mut handle = 0u32;
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wide_path.as_ptr()), Some(&mut handle)) };
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let ok = unsafe {
        GetFileVersionInfoW(
            PCWSTR(wide_path.as_ptr()),
            Some(0),
            size,
            buf.as_mut_ptr().cast(),
        )
        .is_ok()
    };
    if !ok {
        return None;
    }
    let mut langs: Vec<(u16, u16)> = Vec::new();
    let mut trans_ptr: *mut c_void = std::ptr::null_mut();
    let mut trans_len: u32 = 0;
    let trans_query = wide_str_nul(r"\VarFileInfo\Translation");
    if unsafe {
        VerQueryValueW(
            buf.as_ptr().cast(),
            PCWSTR(trans_query.as_ptr()),
            &mut trans_ptr,
            &mut trans_len,
        )
        .as_bool()
    } && !trans_ptr.is_null()
        && trans_len >= 4
    {
        let pairs = (trans_len as usize) / 4;
        let words = unsafe { std::slice::from_raw_parts(trans_ptr.cast::<u16>(), pairs * 2) };
        for pair in words.as_chunks::<2>().0.iter().take(4) {
            langs.push((pair[0], pair[1]));
        }
    }
    for fallback in [(0x0409, 0x04B0), (0x0804, 0x04B0), (0x0409, 0x04E4)] {
        if !langs.contains(&fallback) {
            langs.push(fallback);
        }
    }
    for (lang, codepage) in langs {
        for field in ["FileDescription", "ProductName"] {
            let key = format!(r"\StringFileInfo\{lang:04x}{codepage:04x}\{field}");
            if let Some(name) = query_pe_version_string(&buf, &key) {
                return Some(name);
            }
        }
    }
    None
}

fn exe_identity_and_name(path: &Path) -> Option<(String, String)> {
    let file_name = path.file_name()?.to_str()?;
    let bundle_id = file_name.to_ascii_lowercase();
    if let Some(friendly) = read_pe_friendly_name(path) {
        return Some((bundle_id, friendly));
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_C;

    #[test]
    fn ctrl_chord_presses_ctrl_before_releasing_held_alt_to_avoid_menu_activation() {
        let inputs = build_ctrl_chord_inputs(VK_C, true, |vk| {
            vk == VK_LMENU || vk == VK_RMENU || vk == VK_MENU
        });
        let summary: Vec<(u16, u32)> = inputs
            .iter()
            .map(|input| unsafe { (input.Anonymous.ki.wVk.0, input.Anonymous.ki.dwFlags.0) })
            .collect();
        assert_eq!(
            summary,
            vec![
                (VK_CONTROL.0, 0),
                (VK_LMENU.0, KEYEVENTF_KEYUP.0),
                (VK_RMENU.0, (KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY).0),
                (VK_C.0, 0),
                (VK_C.0, KEYEVENTF_KEYUP.0),
                (VK_CONTROL.0, KEYEVENTF_KEYUP.0),
            ]
        );
    }

    #[test]
    fn ctrl_chord_preserves_already_held_ctrl_and_releases_shift_and_win() {
        let inputs = build_ctrl_chord_inputs(VK_V, false, |vk| {
            vk == VK_CONTROL || vk == VK_LSHIFT || vk == VK_LWIN
        });
        let summary: Vec<(u16, u32)> = inputs
            .iter()
            .map(|input| unsafe { (input.Anonymous.ki.wVk.0, input.Anonymous.ki.dwFlags.0) })
            .collect();
        assert_eq!(
            summary,
            vec![
                (VK_LSHIFT.0, KEYEVENTF_KEYUP.0),
                (VK_LWIN.0, (KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY).0),
                (VK_V.0, 0),
            ]
        );
    }
}
