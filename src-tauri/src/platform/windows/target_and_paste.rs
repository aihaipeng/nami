use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::core::{w, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, HWND, LPARAM};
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
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, LASTINPUTINFO, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
    VK_V,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumChildWindows, GetClassNameW, GetForegroundWindow,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SW_RESTORE,
};

use super::clipboard::clipboard_version;
use super::system::{application_icon_data_url_for_path, register_app_exe_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub hwnd: isize,
    pub pid: u32,
}

static LAST_FOREIGN_TARGET: OnceLock<Mutex<Option<Target>>> = OnceLock::new();
static EXPECTED_ACTIVATE_HWND: AtomicIsize = AtomicIsize::new(0);
static SYNTHESIZED_CTRL_DOWN: AtomicBool = AtomicBool::new(false);
static EXCLUDED_APP_PICKER_OPEN: AtomicBool = AtomicBool::new(false);

pub(super) fn consume_expected_foreground_activation(hwnd: HWND) -> bool {
    let raw = hwnd.0 as isize;
    raw != 0
        && EXPECTED_ACTIVATE_HWND
            .compare_exchange(raw, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
}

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

fn is_taskbar_or_tray_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
    )
}

fn is_taskbar_or_tray_hwnd(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return false;
    }
    let class_name = String::from_utf16_lossy(&buf[..len as usize]);
    is_taskbar_or_tray_class(&class_name)
}

fn foreign_target_from_hwnd(hwnd: HWND) -> Option<Target> {
    if hwnd.0.is_null() {
        return None;
    }
    let pid = hwnd_pid(hwnd);
    if pid == 0 || pid == std::process::id() || is_taskbar_or_tray_hwnd(hwnd) {
        return None;
    }
    Some(Target {
        hwnd: hwnd.0 as isize,
        pid,
    })
}

pub(super) fn record_foreground_hwnd(hwnd: HWND) {
    if let Some(target) = foreign_target_from_hwnd(hwnd) {
        *nami::lock_or_recover(last_foreign_slot()) = Some(target);
    }
}

pub fn capture_target() -> Option<Target> {
    let hwnd = unsafe { GetForegroundWindow() };
    if let Some(target) = foreign_target_from_hwnd(hwnd) {
        *nami::lock_or_recover(last_foreign_slot()) = Some(target);
        return Some(target);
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
    // Suppress async `EVENT_SYSTEM_FOREGROUND` from bumping `ACTIVATION_EPOCH` for this
    // intentional handoff so pinned paste focus-return does not falsely abort.
    EXPECTED_ACTIVATE_HWND.store(target.hwnd, Ordering::SeqCst);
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
        let succeeded = ok || target_focused(target);
        if !succeeded {
            let _ = EXPECTED_ACTIVATE_HWND.compare_exchange(
                target.hwnd,
                0,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
        }
        succeeded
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

pub(crate) fn target_blocked_by_uipi(target: Target) -> bool {
    unsafe {
        let self_elevated = process_is_elevated(GetCurrentProcess()).unwrap_or(false);
        if self_elevated {
            return false;
        }
        let handle = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, target.pid) {
            Ok(h) => h,
            Err(_) => {
                // Non-elevated process denied limited query access to target (e.g. PPL or
                // high-integrity admin process) cannot deliver UIPI SendInput keystrokes.
                return GetLastError() == ERROR_ACCESS_DENIED;
            }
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

fn ctrl_is_down(is_down: &impl Fn(VIRTUAL_KEY) -> bool) -> bool {
    is_down(VK_CONTROL) || is_down(VK_LCONTROL) || is_down(VK_RCONTROL)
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
    let ctrl_already_down = ctrl_is_down(&is_down);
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

fn build_paste_release_inputs(synthesized_ctrl: bool) -> Vec<INPUT> {
    if synthesized_ctrl {
        vec![key_input(VK_V, true), key_input(VK_CONTROL, true)]
    } else {
        vec![key_input(VK_V, true)]
    }
}

pub fn paste_keys_down(target: Target, expected_version: i64) -> Result<(), &'static str> {
    SYNTHESIZED_CTRL_DOWN.store(false, Ordering::SeqCst);
    if clipboard_version() != expected_version {
        return Err("clipboard_changed");
    }
    if !target_alive(target) {
        return Err("target_unavailable");
    }
    if target_blocked_by_uipi(target) {
        return Err("permission_required");
    }
    let synthesized_ctrl = !ctrl_is_down(&key_is_down);
    let inputs = build_ctrl_chord_inputs(VK_V, false, key_is_down);
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err("paste_failed");
    }
    SYNTHESIZED_CTRL_DOWN.store(synthesized_ctrl, Ordering::SeqCst);
    Ok(())
}

pub fn paste_keys_up() -> Result<(), &'static str> {
    let synthesized_ctrl = SYNTHESIZED_CTRL_DOWN.swap(false, Ordering::SeqCst);
    let inputs = build_paste_release_inputs(synthesized_ctrl);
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

/// Resolves the true UWP package process when `hwnd` is hosted by `ApplicationFrameHost.exe`.
fn unwrap_uwp_application_frame_pid(hwnd: HWND, host_pid: u32) -> Option<u32> {
    struct SearchState {
        host_pid: u32,
        self_pid: u32,
        core_window_pid: Option<u32>,
        fallback_pid: Option<u32>,
    }
    unsafe extern "system" fn enum_child(child: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam.0 as *mut SearchState);
        let child_pid = hwnd_pid(child);
        if child_pid != 0 && child_pid != state.host_pid && child_pid != state.self_pid {
            let mut class_buf = [0u16; 64];
            let len = GetClassNameW(child, &mut class_buf);
            let is_core_window = len > 0
                && String::from_utf16_lossy(&class_buf[..len as usize])
                    == "Windows.UI.Core.CoreWindow";
            if is_core_window {
                state.core_window_pid = Some(child_pid);
                return BOOL(0);
            }
            if state.fallback_pid.is_none() {
                state.fallback_pid = Some(child_pid);
            }
        }
        BOOL(1)
    }
    let mut state = SearchState {
        host_pid,
        self_pid: std::process::id(),
        core_window_pid: None,
        fallback_pid: None,
    };
    unsafe {
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(enum_child),
            LPARAM((&mut state as *mut SearchState) as isize),
        );
    }
    state.core_window_pid.or(state.fallback_pid)
}

pub(crate) fn source_app_for_hwnd(hwnd: HWND) -> (Option<String>, Option<serde_json::Value>) {
    let pid = hwnd_pid(hwnd);
    if pid == 0 || pid == std::process::id() {
        return (None, None);
    }
    let Some(mut exe_path) = process_exe_path(pid) else {
        return (None, None);
    };
    if exe_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("applicationframehost.exe"))
    {
        if let Some(uwp_pid) = unwrap_uwp_application_frame_pid(hwnd, pid) {
            if let Some(uwp_exe) = process_exe_path(uwp_pid) {
                exe_path = uwp_exe;
            }
        }
    }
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
    window: &tauri::Window,
    zh: bool,
    callback: impl FnOnce(Result<Option<crate::clipboard_preferences::ExcludedApp>, String>)
        + Send
        + 'static,
) -> Result<(), String> {
    if EXCLUDED_APP_PICKER_OPEN
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("picker_busy".to_owned());
    }
    let owner_raw = window.hwnd().ok().map(|h| h.0 as isize).unwrap_or(0);
    if std::thread::Builder::new()
        .name("nami-pick-excluded-app".into())
        .spawn(move || {
            let result = pick_excluded_app_blocking(owner_raw, zh);
            EXCLUDED_APP_PICKER_OPEN.store(false, Ordering::SeqCst);
            callback(result);
        })
        .is_err()
    {
        EXCLUDED_APP_PICKER_OPEN.store(false, Ordering::SeqCst);
        return Err("picker_failed".to_owned());
    }
    Ok(())
}

fn pick_excluded_app_blocking(
    owner_raw: isize,
    zh: bool,
) -> Result<Option<crate::clipboard_preferences::ExcludedApp>, String> {
    unsafe {
        let com_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = com_init.is_ok();
        let result = (|| -> Result<Option<crate::clipboard_preferences::ExcludedApp>, String> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                    .map_err(|_| "picker_failed".to_owned())?;
            let title = if zh {
                w!("选择要忽略的应用")
            } else {
                w!("Choose App to Ignore")
            };
            let _ = dialog.SetTitle(title);
            let filters = [COMDLG_FILTERSPEC {
                pszName: if zh {
                    w!("应用程序 (*.exe;*.lnk)")
                } else {
                    w!("Applications (*.exe;*.lnk)")
                },
                pszSpec: w!("*.exe;*.lnk"),
            }];
            let _ = dialog.SetFileTypes(&filters);
            // Omitting `FOS_NODEREFERENCELINKS` lets the Shell dialog automatically resolve
            // Start Menu / Desktop `.lnk` shortcuts to their target `.exe`.
            let _ = dialog.SetOptions(FOS_FILEMUSTEXIST);
            let owner = (owner_raw != 0).then_some(HWND(owner_raw as *mut c_void));
            if dialog.Show(owner).is_err() {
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
            if !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                return Err("clipboard_invalid_app".into());
            }
            let Some((bundle_id, name)) = exe_identity_and_name(&path) else {
                return Err("clipboard_invalid_app".into());
            };
            super::system::register_app_exe_path_pinned(&bundle_id, &path, &name);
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

    #[test]
    fn paste_release_inputs_only_release_ctrl_when_synthesized() {
        let with_ctrl: Vec<u16> = build_paste_release_inputs(true)
            .iter()
            .map(|i| unsafe { i.Anonymous.ki.wVk.0 })
            .collect();
        assert_eq!(with_ctrl, vec![VK_V.0, VK_CONTROL.0]);

        let held_ctrl: Vec<u16> = build_paste_release_inputs(false)
            .iter()
            .map(|i| unsafe { i.Anonymous.ki.wVk.0 })
            .collect();
        assert_eq!(held_ctrl, vec![VK_V.0]);
    }

    #[test]
    fn taskbar_and_tray_classes_are_filtered_while_desktop_and_apps_remain_targets() {
        for tray_class in [
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "NotifyIconOverflowWindow",
            "TopLevelWindowForOverflowXamlIsland",
        ] {
            assert!(is_taskbar_or_tray_class(tray_class));
        }
        for app_class in ["Notepad", "Chrome_WidgetWin_1", "Progman", "WorkerW"] {
            assert!(!is_taskbar_or_tray_class(app_class));
        }
    }
}
