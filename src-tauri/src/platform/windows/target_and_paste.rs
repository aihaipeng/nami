use std::collections::{HashMap, HashSet};
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::core::{w, Interface, BOOL, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_SUCCESS, HWND, LPARAM, PROPERTYKEY,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_AppUserModel_ID, PKEY_Link_Arguments, PKEY_Link_TargetParsingPath,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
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
    BHID_EnumItems, FOLDERID_AppsFolder, FileOpenDialog, IEnumShellItems, IFileOpenDialog,
    IShellItem, IShellItem2, IShellLinkW, SHGetKnownFolderItem, ShellLink, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS, KF_FLAG_DEFAULT,
    SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumChildWindows, EnumWindows, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, SetForegroundWindow, ShowWindow, GA_ROOT, GWL_EXSTYLE, SW_RESTORE,
    WS_EX_TOOLWINDOW,
};

use super::clipboard::clipboard_version;
use super::system::{
    application_icon_data_url_for_path, application_icon_data_urls_for_sources,
    lookup_cached_source_presentation, recent_app_meta_entries, register_app_exe_path,
    register_app_meta, replace_discovered_app_catalog, resolve_apps_folder_presentation_for_aumid,
    run_on_sta_com, AppIconSource, AppMetaRecord,
};

const MAX_EXCLUDED_APP_CANDIDATES: usize = 512;
const MAX_APPS_FOLDER_SCAN: usize = 1024;
const MAX_PROCESS_SCAN: usize = 4096;
const MAX_ENUM_TOP_WINDOWS: usize = 512;
const MAX_SQUIRREL_DIR_SCAN: usize = 64;
const INITIAL_ICON_EXTRACT_BUDGET: usize = 24;
// Official Windows SDK `propkey.h` key for `System.AppUserModel.PackageFamilyName`
// (`{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 17`), sharing the AppUserModel fmtid.
const PKEY_APP_USER_MODEL_PACKAGE_FAMILY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: PKEY_AppUserModel_ID.fmtid,
    pid: 17,
};
// Dedicated COM dialog persistence GUID so browsing for ignored apps never shares
// last-used folder state with wallpaper import dialogs.
const EXCLUDED_APP_DIALOG_GUID: GUID = GUID::from_u128(0x6b2f_4c1a_9d43_4b0e_8f2a_3c91_a7b5_2e11);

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

fn is_clipboard_proxy_bundle(bundle_id: &str) -> bool {
    matches!(
        bundle_id.to_ascii_lowercase().as_str(),
        "svchost.exe"
            | "runtimebroker.exe"
            | "applicationframehost.exe"
            | "dllhost.exe"
            | "textinputhost.exe"
    )
}

fn is_system_shell_overlay_bundle(bundle_id: &str) -> bool {
    is_clipboard_proxy_bundle(bundle_id)
        || matches!(
            bundle_id.to_ascii_lowercase().as_str(),
            "searchhost.exe"
                | "startmenuexperiencehost.exe"
                | "shellexperiencehost.exe"
                | "lockapp.exe"
        )
}

fn self_bundle_id() -> Option<String> {
    std::env::current_exe().ok().and_then(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .map(str::to_ascii_lowercase)
    })
}

fn self_aumid() -> Option<String> {
    process_aumid(std::process::id()).map(|id| id.to_ascii_lowercase())
}

fn process_aumid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let status = GetApplicationUserModelId(handle, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(handle);
        if status != ERROR_SUCCESS || len <= 1 {
            return None;
        }
        let usable = (len as usize).saturating_sub(1).min(buf.len());
        let nul = buf[..usable].iter().position(|&c| c == 0).unwrap_or(usable);
        let aumid = String::from_utf16_lossy(&buf[..nul]).trim().to_owned();
        (!aumid.is_empty()).then_some(aumid)
    }
}

fn exe_bundle_id_from_path(path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .map(str::to_ascii_lowercase)
}

fn exe_display_name(path: &Path) -> String {
    if let Some(friendly) = read_pe_friendly_name(path) {
        return friendly;
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(file_name);
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => stem.to_owned(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProcessIdentity {
    /// Canonical identifier: lowercased AUMID for packaged MSIX/UWP apps, or
    /// lowercased `.exe` filename for classic Win32 apps.
    bundle_id: String,
    /// Always the lowercased `.exe` filename, preserved for proxy checks and
    /// backward-compatible `.exe` exclusion matching.
    exe_bundle_id: String,
    /// Original-case Windows package AUMID when the process has package identity.
    aumid: Option<String>,
    exe_path: PathBuf,
}

impl ProcessIdentity {
    fn from_exe_and_aumid(exe_path: PathBuf, aumid: Option<String>) -> Option<Self> {
        let exe_bundle_id = exe_bundle_id_from_path(&exe_path)?;
        let normalized_aumid = aumid
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let bundle_id = normalized_aumid
            .as_deref()
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| exe_bundle_id.clone());
        Some(Self {
            bundle_id,
            exe_bundle_id,
            aumid: normalized_aumid,
            exe_path,
        })
    }

    fn is_clipboard_proxy(&self) -> bool {
        is_clipboard_proxy_bundle(&self.exe_bundle_id)
    }

    fn matches_excluded(&self, excluded: &impl Fn(&str) -> bool) -> bool {
        excluded(&self.bundle_id)
            || (self.exe_bundle_id != self.bundle_id && excluded(&self.exe_bundle_id))
    }
}

fn resolve_pid_and_exe_for_hwnd(hwnd: HWND) -> Option<(u32, PathBuf)> {
    let pid = hwnd_pid(hwnd);
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    let mut resolved_pid = pid;
    let mut exe_path = process_exe_path(pid)?;
    if exe_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("applicationframehost.exe"))
    {
        let uwp_pid = unwrap_uwp_application_frame_pid(hwnd, pid).or_else(|| {
            let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
            (!root.0.is_null() && root != hwnd)
                .then(|| unwrap_uwp_application_frame_pid(root, pid))
                .flatten()
        });
        if let Some(uwp_pid) = uwp_pid {
            if let Some(uwp_exe) = process_exe_path(uwp_pid) {
                resolved_pid = uwp_pid;
                exe_path = uwp_exe;
            }
        }
    }
    Some((resolved_pid, exe_path))
}

fn resolve_hwnd_identity(hwnd: HWND) -> Option<ProcessIdentity> {
    let (pid, exe_path) = resolve_pid_and_exe_for_hwnd(hwnd)?;
    let aumid = process_aumid(pid);
    ProcessIdentity::from_exe_and_aumid(exe_path, aumid)
}

pub(super) fn build_source_app_presentation(identity: &ProcessIdentity) -> serde_json::Value {
    if let Some((name, icon_data_url)) = lookup_cached_source_presentation(
        &identity.bundle_id,
        &identity.exe_path,
        identity.aumid.as_deref(),
    ) {
        return serde_json::json!({
            "bundleId": identity.bundle_id,
            "name": name,
            "iconDataUrl": icon_data_url,
        });
    }
    let (name, icon_data_url) = if let Some(aumid) = identity.aumid.as_deref() {
        match resolve_apps_folder_presentation_for_aumid(aumid) {
            Some((display_name, icon)) => {
                let icon = icon.or_else(|| application_icon_data_url_for_path(&identity.exe_path));
                (display_name, icon)
            }
            None => (
                exe_display_name(&identity.exe_path),
                application_icon_data_url_for_path(&identity.exe_path),
            ),
        }
    } else {
        (
            exe_display_name(&identity.exe_path),
            application_icon_data_url_for_path(&identity.exe_path),
        )
    };
    if !identity.is_clipboard_proxy() {
        register_app_meta(
            &identity.bundle_id,
            &identity.exe_path,
            identity.aumid.as_deref(),
            &name,
        );
    }
    serde_json::json!({
        "bundleId": identity.bundle_id,
        "name": name,
        "iconDataUrl": icon_data_url,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ClipboardSourceResolution {
    Excluded,
    Included(Option<ProcessIdentity>),
}

fn resolve_clipboard_source_pair<T>(
    owner_is_self: bool,
    owner: Option<(String, T)>,
    foreground: impl FnOnce() -> Option<(String, T)>,
) -> Option<(String, T)> {
    if owner_is_self {
        return None;
    }
    if let Some((exe_bundle_id, value)) = owner {
        if !is_clipboard_proxy_bundle(&exe_bundle_id) {
            return Some((exe_bundle_id, value));
        }
    }
    foreground().filter(|(exe_bundle_id, _)| !is_clipboard_proxy_bundle(exe_bundle_id))
}

/// Resolves clipboard source identity cheaply while holding `OpenClipboard`, performing
/// zero COM RPCs, zero PE disk reads, and zero `app-paths.json` writes. Callers build
/// presentation metadata only after `CloseClipboard()` and only when a payload is captured.
pub(super) fn resolve_clipboard_source_for_capture(
    owner: HWND,
    foreground: HWND,
    excluded: &impl Fn(&str) -> bool,
) -> ClipboardSourceResolution {
    let owner_is_self = !owner.0.is_null() && hwnd_pid(owner) == std::process::id();
    let owner_identity = (!owner_is_self && !owner.0.is_null())
        .then(|| resolve_hwnd_identity(owner))
        .flatten()
        .map(|id| (id.exe_bundle_id.clone(), id));
    let resolved = resolve_clipboard_source_pair(owner_is_self, owner_identity, || {
        if foreground.0.is_null() || foreground == owner {
            return None;
        }
        resolve_hwnd_identity(foreground).map(|id| (id.exe_bundle_id.clone(), id))
    });
    let Some((_, identity)) = resolved else {
        return ClipboardSourceResolution::Included(None);
    };
    if identity.matches_excluded(excluded) {
        return ClipboardSourceResolution::Excluded;
    }
    ClipboardSourceResolution::Included(Some(identity))
}

pub fn target_app_info(target: Target) -> Option<serde_json::Value> {
    if target.hwnd == 0 {
        return None;
    }
    resolve_hwnd_identity(HWND(target.hwnd as *mut _))
        .map(|identity| build_source_app_presentation(&identity))
}

fn window_is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
    };
    ok && cloaked != 0
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AppsFolderCandidate {
    record: AppMetaRecord,
    has_custom_args: bool,
}

fn is_benign_shortcut_args(args: &str) -> bool {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return true;
    }
    // Chromium/Edge Start Menu shortcuts pass `--source-shortcut-location=start-menu`.
    trimmed.split_whitespace().all(|token| {
        token
            .to_ascii_lowercase()
            .starts_with("--source-shortcut-location=")
    })
}

fn is_uninstaller_apps_folder_entry(exe_bundle_id: &str, display_name: &str) -> bool {
    if display_name.trim_start().starts_with("卸载") {
        return true;
    }
    let stem = Path::new(exe_bundle_id)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(stem.as_str(), "uninst" | "uninstall" | "uninstaller") {
        return true;
    }
    if let Some(rest) = stem.strip_prefix("unins") {
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
    }
    stem.ends_with("uninstall")
        || stem.ends_with("uninstaller")
        || stem.starts_with("uninstall ")
        || stem.starts_with("uninstall_")
        || stem.starts_with("uninstall-")
}

fn is_non_user_apps_folder_win32(exe_bundle_id: &str, display_name: &str, args: &str) -> bool {
    if is_system_shell_overlay_bundle(exe_bundle_id) {
        return true;
    }
    if matches!(
        exe_bundle_id,
        "msiexec.exe" | "chrome_proxy.exe" | "msedge_proxy.exe"
    ) {
        return true;
    }
    if exe_bundle_id == "explorer.exe" && !args.trim().is_empty() {
        return true;
    }
    is_uninstaller_apps_folder_entry(exe_bundle_id, display_name)
}

fn classify_apps_folder_item(
    display_name: &str,
    pkg_family: Option<&str>,
    aumid: Option<&str>,
    target: Option<&str>,
    args: Option<&str>,
    self_bundle: Option<&str>,
    self_aumid: Option<&str>,
) -> Option<AppsFolderCandidate> {
    let display_name = display_name.trim();
    let pkg_family = pkg_family.map(str::trim).filter(|s| !s.is_empty());
    let aumid = aumid.map(str::trim).filter(|s| !s.is_empty());
    let target = target.map(str::trim).filter(|s| !s.is_empty());
    let args = args.unwrap_or("").trim();

    // 1. Packaged MSIX / Microsoft Store / UWP app (authoritative PackageFamilyName + AUMID).
    if let (Some(_pkg), Some(aumid_val)) = (pkg_family, aumid) {
        let bundle_id = aumid_val.to_ascii_lowercase();
        if self_aumid == Some(bundle_id.as_str()) {
            return None;
        }
        let name = if display_name.is_empty() {
            aumid_val.to_owned()
        } else {
            display_name.to_owned()
        };
        return Some(AppsFolderCandidate {
            record: AppMetaRecord {
                bundle_id,
                name,
                path: PathBuf::new(),
                aumid: Some(aumid_val.to_owned()),
            },
            has_custom_args: false,
        });
    }

    // 2. Classic Win32 executable shortcut resolved by Windows Shell (`PKEY_Link_TargetParsingPath`).
    let target_str = target?;
    let target_path = PathBuf::from(target_str);
    let is_exe = target_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
    if !is_exe {
        return None;
    }

    let is_squirrel_updater = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("update.exe"));
    let (bundle_id, resolved_path, effective_args) = if is_squirrel_updater {
        if let Some(real_exe_name) = parse_squirrel_process_start_arg(args) {
            let resolved_exe =
                find_squirrel_target_exe(&target_path, &real_exe_name).unwrap_or(target_path);
            (real_exe_name.to_ascii_lowercase(), resolved_exe, "")
        } else {
            (exe_bundle_id_from_path(&target_path)?, target_path, args)
        }
    } else {
        (exe_bundle_id_from_path(&target_path)?, target_path, args)
    };

    if self_bundle == Some(bundle_id.as_str())
        || is_non_user_apps_folder_win32(&bundle_id, display_name, effective_args)
    {
        return None;
    }

    let name = if display_name.is_empty() {
        exe_display_name(&resolved_path)
    } else {
        display_name.to_owned()
    };
    Some(AppsFolderCandidate {
        record: AppMetaRecord {
            bundle_id,
            name,
            path: resolved_path,
            aumid: None,
        },
        has_custom_args: !is_benign_shortcut_args(effective_args),
    })
}

fn dedup_apps_folder_entries(entries: Vec<AppsFolderCandidate>) -> Vec<AppMetaRecord> {
    let mut by_bundle: HashMap<String, AppsFolderCandidate> = HashMap::new();
    for entry in entries {
        let key = entry.record.bundle_id.to_ascii_lowercase();
        match by_bundle.entry(key) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(entry);
            }
            std::collections::hash_map::Entry::Occupied(mut slot) => {
                // Prefer argless primary shortcuts (e.g. "Command Prompt" -> cmd.exe) over
                // parameterized launcher shortcuts, tie-breaking deterministically by char length & name.
                let existing = slot.get();
                let new_rank = (
                    entry.has_custom_args,
                    entry.record.name.chars().count(),
                    entry.record.name.as_str(),
                );
                let old_rank = (
                    existing.has_custom_args,
                    existing.record.name.chars().count(),
                    existing.record.name.as_str(),
                );
                if new_rank < old_rank {
                    slot.insert(entry);
                }
            }
        }
    }
    by_bundle.into_values().map(|c| c.record).collect()
}

unsafe fn shell_item_display_name(item: &IShellItem) -> Option<String> {
    let pwstr = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
    let text = pwstr.to_string().unwrap_or_default();
    CoTaskMemFree(Some(pwstr.0.cast()));
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

unsafe fn shell_item2_get_string(item2: &IShellItem2, key: &PROPERTYKEY) -> Option<String> {
    let pwstr = item2.GetString(key).ok()?;
    let text = pwstr.to_string().unwrap_or_default();
    CoTaskMemFree(Some(pwstr.0.cast()));
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Enumerates Windows' authoritative `FOLDERID_AppsFolder` (`shell:AppsFolder`),
/// unifying installed Win32 programs and packaged MSIX/Store/UWP applications.
fn enumerate_apps_folder_entries(
    self_bundle: Option<String>,
    self_aumid: Option<String>,
) -> Vec<AppMetaRecord> {
    run_on_sta_com(move || unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
            .map_err(|_| "apps_folder_unavailable".to_owned())?;
        let enumerator: IEnumShellItems = folder
            .BindToHandler(None, &BHID_EnumItems)
            .map_err(|_| "apps_folder_enum_failed".to_owned())?;
        let mut classified: Vec<AppsFolderCandidate> = Vec::new();
        for _ in 0..MAX_APPS_FOLDER_SCAN {
            let mut batch: [Option<IShellItem>; 1] = [None];
            let mut fetched = 0u32;
            if enumerator.Next(&mut batch, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(child) = batch[0].take() else {
                break;
            };
            let Ok(item2) = child.cast::<IShellItem2>() else {
                continue;
            };
            let display_name = shell_item_display_name(&child).unwrap_or_default();
            let pkg_family =
                shell_item2_get_string(&item2, &PKEY_APP_USER_MODEL_PACKAGE_FAMILY_NAME);
            let aumid = shell_item2_get_string(&item2, &PKEY_AppUserModel_ID);
            let (target, args) = if pkg_family.is_some() && aumid.is_some() {
                (None, None)
            } else {
                let target = shell_item2_get_string(&item2, &PKEY_Link_TargetParsingPath);
                let args = target
                    .as_deref()
                    .filter(|t| {
                        Path::new(t)
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                    })
                    .and_then(|_| shell_item2_get_string(&item2, &PKEY_Link_Arguments));
                (target, args)
            };
            if let Some(candidate) = classify_apps_folder_item(
                &display_name,
                pkg_family.as_deref(),
                aumid.as_deref(),
                target.as_deref(),
                args.as_deref(),
                self_bundle.as_deref(),
                self_aumid.as_deref(),
            ) {
                classified.push(candidate);
            }
        }
        Ok(dedup_apps_folder_entries(classified))
    })
    .unwrap_or_default()
}

/// Collects lowercased `.exe` names and packaged AUMIDs of currently running processes
/// so tray-minimized installed apps (e.g. WeChat, PixPin, Steam, TranslucentTB) are
/// accurately promoted to the Running section without exposing background OS services.
fn collect_running_process_keys() -> HashSet<String> {
    let mut running = HashSet::new();
    let self_pid = std::process::id();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return running;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            for _ in 0..MAX_PROCESS_SCAN {
                let pid = entry.th32ProcessID;
                if pid != 0 && pid != self_pid {
                    let nul = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let exe_name = String::from_utf16_lossy(&entry.szExeFile[..nul])
                        .trim()
                        .to_ascii_lowercase();
                    if !exe_name.is_empty() && !is_system_shell_overlay_bundle(&exe_name) {
                        running.insert(exe_name);
                        if let Some(aumid) = process_aumid(pid) {
                            running.insert(aumid.to_ascii_lowercase());
                        }
                    }
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    running
}

fn assemble_excluded_app_candidates(
    apps_folder: Vec<AppMetaRecord>,
    running_visible: Vec<AppMetaRecord>,
    running_process_keys: &HashSet<String>,
    recent: Vec<AppMetaRecord>,
    self_bundle: Option<&str>,
    self_aumid: Option<&str>,
    is_valid_recent_path: impl Fn(&Path) -> bool,
) -> Vec<(AppMetaRecord, bool)> {
    let is_excluded_self_or_overlay = |bundle_id: &str| {
        is_system_shell_overlay_bundle(bundle_id)
            || self_bundle == Some(bundle_id)
            || self_aumid == Some(bundle_id)
    };

    let mut seen: HashSet<String> = HashSet::new();
    let mut running_items: Vec<AppMetaRecord> = Vec::new();
    let mut installed_items: Vec<AppMetaRecord> = Vec::new();

    // 1. Authoritative Windows `AppsFolder` catalog: keep official localized names/icons and
    //    promote any app whose `.exe` or packaged AUMID is currently running (including tray apps).
    for mut record in apps_folder {
        record.bundle_id = record.bundle_id.to_ascii_lowercase();
        if is_excluded_self_or_overlay(&record.bundle_id) || !seen.insert(record.bundle_id.clone())
        {
            continue;
        }
        let is_running = running_process_keys.contains(&record.bundle_id);
        if is_running {
            running_items.push(record);
        } else {
            installed_items.push(record);
        }
    }

    // 2. Visible top-level running apps not registered in `AppsFolder` (e.g. portable green apps).
    for mut record in running_visible {
        record.bundle_id = record.bundle_id.to_ascii_lowercase();
        if is_excluded_self_or_overlay(&record.bundle_id) || !seen.insert(record.bundle_id.clone())
        {
            continue;
        }
        running_items.push(record);
    }

    // 3. Recently-copied local Win32 portable apps not present in `AppsFolder` or running windows.
    for mut record in recent {
        record.bundle_id = record.bundle_id.to_ascii_lowercase();
        if record.aumid.is_some()
            || is_excluded_self_or_overlay(&record.bundle_id)
            || seen.contains(&record.bundle_id)
            || record.path.as_os_str().is_empty()
            || !is_valid_recent_path(&record.path)
        {
            continue;
        }
        seen.insert(record.bundle_id.clone());
        installed_items.push(record);
    }

    let sort_records = |items: &mut Vec<AppMetaRecord>| {
        items.sort_by(|left, right| {
            left.name
                .to_ascii_lowercase()
                .cmp(&right.name.to_ascii_lowercase())
                .then_with(|| left.bundle_id.cmp(&right.bundle_id))
        });
    };
    sort_records(&mut running_items);
    sort_records(&mut installed_items);

    let mut combined: Vec<(AppMetaRecord, bool)> = Vec::with_capacity(
        (running_items.len() + installed_items.len()).min(MAX_EXCLUDED_APP_CANDIDATES),
    );
    for record in running_items {
        if combined.len() >= MAX_EXCLUDED_APP_CANDIDATES {
            break;
        }
        combined.push((record, true));
    }
    for record in installed_items {
        if combined.len() >= MAX_EXCLUDED_APP_CANDIDATES {
            break;
        }
        combined.push((record, false));
    }
    combined
}

pub(crate) fn list_excluded_app_candidates(
) -> Vec<crate::clipboard_preferences::ExcludedAppCandidate> {
    struct EnumState {
        self_pid: u32,
        hwnds: Vec<(HWND, u32)>,
    }
    unsafe extern "system" fn enum_top_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam.0 as *mut EnumState);
        if state.hwnds.len() >= MAX_ENUM_TOP_WINDOWS {
            return BOOL(0);
        }
        let pid = hwnd_pid(hwnd);
        if pid == 0 || pid == state.self_pid {
            return BOOL(1);
        }
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        if is_taskbar_or_tray_hwnd(hwnd) || window_is_cloaked(hwnd) {
            return BOOL(1);
        }
        if GetWindowTextLengthW(hwnd) <= 0 {
            return BOOL(1);
        }
        state.hwnds.push((hwnd, pid));
        BOOL(1)
    }

    let self_bundle = self_bundle_id();
    let self_aumid_id = self_aumid();
    let apps_folder = enumerate_apps_folder_entries(self_bundle.clone(), self_aumid_id.clone());
    let apps_folder_bundles: HashSet<String> = apps_folder
        .iter()
        .map(|record| record.bundle_id.to_ascii_lowercase())
        .collect();
    let mut running_process_keys = collect_running_process_keys();

    let mut enum_state = EnumState {
        self_pid: std::process::id(),
        hwnds: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_top_window),
            LPARAM((&mut enum_state as *mut EnumState) as isize),
        );
    }

    let mut seen_non_frame_pids: HashSet<u32> = HashSet::new();
    let mut seen_visible_bundles: HashSet<String> = HashSet::new();
    let mut running_visible: Vec<AppMetaRecord> = Vec::new();

    for (hwnd, pid) in enum_state.hwnds {
        let Some(raw_exe) = process_exe_path(pid) else {
            continue;
        };
        let is_uwp_frame = raw_exe
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("applicationframehost.exe"));
        let (resolved_pid, exe_path) = if is_uwp_frame {
            let uwp_pid = unwrap_uwp_application_frame_pid(hwnd, pid).or_else(|| {
                let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
                (!root.0.is_null() && root != hwnd)
                    .then(|| unwrap_uwp_application_frame_pid(root, pid))
                    .flatten()
            });
            match uwp_pid.and_then(|p| process_exe_path(p).map(|path| (p, path))) {
                Some(pair) => pair,
                None => continue,
            }
        } else {
            if !seen_non_frame_pids.insert(pid) {
                continue;
            }
            (pid, raw_exe)
        };
        let aumid = process_aumid(resolved_pid);
        let Some(identity) = ProcessIdentity::from_exe_and_aumid(exe_path, aumid) else {
            continue;
        };
        if is_system_shell_overlay_bundle(&identity.exe_bundle_id)
            || self_bundle.as_deref() == Some(identity.exe_bundle_id.as_str())
            || self_aumid_id.as_deref() == Some(identity.bundle_id.as_str())
        {
            continue;
        }
        running_process_keys.insert(identity.bundle_id.clone());
        running_process_keys.insert(identity.exe_bundle_id);
        if apps_folder_bundles.contains(&identity.bundle_id)
            || !seen_visible_bundles.insert(identity.bundle_id.clone())
        {
            continue;
        }
        let name = exe_display_name(&identity.exe_path);
        running_visible.push(AppMetaRecord {
            bundle_id: identity.bundle_id,
            name,
            path: identity.exe_path,
            aumid: identity.aumid,
        });
    }

    let recent_records = recent_app_meta_entries();
    let assembled = assemble_excluded_app_candidates(
        apps_folder,
        running_visible,
        &running_process_keys,
        recent_records,
        self_bundle.as_deref(),
        self_aumid_id.as_deref(),
        |path| super::super::is_local_volume_path(path) && path.is_file(),
    );

    let catalog_records: Vec<AppMetaRecord> =
        assembled.iter().map(|(record, _)| record.clone()).collect();
    replace_discovered_app_catalog(&catalog_records);

    let icon_sources: Vec<Option<AppIconSource>> = assembled
        .iter()
        .map(|(record, _)| AppIconSource::from_record(record))
        .collect();
    let icons = application_icon_data_urls_for_sources(&icon_sources, INITIAL_ICON_EXTRACT_BUDGET);

    assembled
        .into_iter()
        .zip(icons)
        .map(|((record, running), icon_data_url)| {
            crate::clipboard_preferences::ExcludedAppCandidate {
                bundle_id: record.bundle_id,
                name: record.name,
                icon_data_url,
                running,
            }
        })
        .collect()
}

fn split_windows_command_args(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn sanitize_exe_filename(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"');
    let file_name = trimmed.rsplit(['\\', '/']).next()?.trim();
    if file_name.is_empty()
        || file_name.len() > 255
        || file_name.contains("..")
        || !Path::new(file_name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    if file_name.chars().any(|ch| {
        ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return None;
    }
    Some(file_name.to_owned())
}

fn parse_squirrel_process_start_arg(args: &str) -> Option<String> {
    let tokens = split_windows_command_args(args);
    let mut iter = tokens.into_iter();
    while let Some(token) = iter.next() {
        if token.eq_ignore_ascii_case("--processStart") {
            return iter.next().and_then(|value| sanitize_exe_filename(&value));
        }
        if let Some(rest) = token
            .get(..15)
            .filter(|prefix| prefix.eq_ignore_ascii_case("--processStart="))
            .map(|_| &token[15..])
        {
            return sanitize_exe_filename(rest);
        }
    }
    None
}

fn parse_squirrel_app_version(dir_name: &str) -> Vec<u32> {
    dir_name
        .get(4..)
        .unwrap_or("")
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0))
        .collect()
}

fn find_squirrel_target_exe(update_exe: &Path, real_exe_name: &str) -> Option<PathBuf> {
    let parent = update_exe.parent()?;
    let direct = parent.join(real_exe_name);
    if direct.is_file() {
        return Some(direct);
    }
    let read_dir = std::fs::read_dir(parent).ok()?;
    let mut best: Option<(Vec<u32>, String, PathBuf)> = None;
    for entry in read_dir.take(MAX_SQUIRREL_DIR_SCAN).flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("app-"))
        {
            continue;
        }
        let candidate = entry.path().join(real_exe_name);
        if candidate.is_file() {
            let key = parse_squirrel_app_version(&name);
            let should_replace = best
                .as_ref()
                .is_none_or(|(best_ver, best_name, _)| (&key, &name) > (best_ver, best_name));
            if should_replace {
                best = Some((key, name, candidate));
            }
        }
    }
    best.map(|(_, _, path)| path)
}

unsafe fn read_lnk_target_and_args(lnk_path: &Path) -> Option<(PathBuf, String)> {
    let shell_link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
    let persist: IPersistFile = shell_link.cast().ok()?;
    let wide = wide_path_nul(lnk_path);
    persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

    let mut target_buf = [0u16; 1024];
    shell_link
        .GetPath(&mut target_buf, std::ptr::null_mut(), 0)
        .ok()?;
    let target_len = target_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(target_buf.len());
    if target_len == 0 {
        return None;
    }
    let target = PathBuf::from(OsString::from_wide(&target_buf[..target_len]));

    let mut args_buf = [0u16; 1024];
    let args = if shell_link.GetArguments(&mut args_buf).is_ok() {
        let args_len = args_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(args_buf.len());
        String::from_utf16_lossy(&args_buf[..args_len])
    } else {
        String::new()
    };
    Some((target, args))
}

fn resolve_picked_lnk(lnk_path: &Path, target: &Path, args: &str) -> Option<AppMetaRecord> {
    let target_is_exe = target
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !target_is_exe {
        return None;
    }
    let is_squirrel_updater = target
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("update.exe"));
    if is_squirrel_updater {
        if let Some(real_exe_name) = parse_squirrel_process_start_arg(args) {
            if let Some(resolved_exe) = find_squirrel_target_exe(target, &real_exe_name) {
                let (bundle_id, name) = exe_identity_and_name(&resolved_exe)?;
                return Some(AppMetaRecord {
                    bundle_id,
                    name,
                    path: resolved_exe,
                    aumid: None,
                });
            }
            let bundle_id = real_exe_name.to_ascii_lowercase();
            let fallback_name = lnk_path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    Path::new(&real_exe_name)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&real_exe_name)
                        .to_owned()
                });
            return Some(AppMetaRecord {
                bundle_id,
                name: fallback_name,
                path: lnk_path.to_path_buf(),
                aumid: None,
            });
        }
    }
    let (bundle_id, name) = exe_identity_and_name(target)?;
    Some(AppMetaRecord {
        bundle_id,
        name,
        path: target.to_path_buf(),
        aumid: None,
    })
}

struct PickerOpenGuard;

impl Drop for PickerOpenGuard {
    fn drop(&mut self) {
        EXCLUDED_APP_PICKER_OPEN.store(false, Ordering::SeqCst);
    }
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
            let _guard = PickerOpenGuard;
            let result = pick_excluded_app_blocking(owner_raw, zh);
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
            let _ = dialog.SetClientGuid(&EXCLUDED_APP_DIALOG_GUID);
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
            // Preserve default flags (including `FOS_NOCHANGEDIR`) and keep `.lnk` paths
            // intact so Squirrel shortcuts (`Update.exe --processStart App.exe`) resolve to
            // the real target process instead of `update.exe`.
            let existing_opts = dialog.GetOptions().unwrap_or_default();
            let _ = dialog.SetOptions(
                existing_opts
                    | FOS_FILEMUSTEXIST
                    | FOS_FORCEFILESYSTEM
                    | FOS_NOCHANGEDIR
                    | FOS_NODEREFERENCELINKS,
            );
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
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default();
            let resolved = if ext.eq_ignore_ascii_case("exe") {
                let Some((bundle_id, name)) = exe_identity_and_name(&path) else {
                    return Err("clipboard_invalid_app".into());
                };
                AppMetaRecord {
                    bundle_id,
                    name,
                    path,
                    aumid: None,
                }
            } else if ext.eq_ignore_ascii_case("lnk") {
                let Some((target, args)) = read_lnk_target_and_args(&path) else {
                    return Err("clipboard_invalid_app".into());
                };
                let Some(resolved) = resolve_picked_lnk(&path, &target, &args) else {
                    return Err("clipboard_invalid_app".into());
                };
                resolved
            } else {
                return Err("clipboard_invalid_app".into());
            };
            // Register unpinned here; `clipboard_excluded_app_pick` pins only after
            // `change_exclusions` validates and commits to SQLite.
            register_app_exe_path(&resolved.bundle_id, &resolved.path, &resolved.name);
            let icon_data_url = application_icon_data_url_for_path(&resolved.path);
            Ok(Some(crate::clipboard_preferences::ExcludedApp {
                bundle_id: resolved.bundle_id,
                name: resolved.name,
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

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn clipboard_source_falls_back_to_foreground_when_owner_is_missing_or_system_proxy_but_not_for_self(
    ) {
        assert_eq!(
            resolve_clipboard_source_pair(false, Some(("chrome.exe".to_owned(), "Chrome")), || {
                Some(("notepad.exe".to_owned(), "Notepad"))
            }),
            Some(("chrome.exe".to_owned(), "Chrome"))
        );
        // Self-owned clipboard must never fall back to the foreground external app.
        assert_eq!(
            resolve_clipboard_source_pair(true, None::<(String, &str)>, || {
                Some(("1password.exe".to_owned(), "1Password"))
            }),
            None
        );
        for proxy in [
            "svchost.exe",
            "RuntimeBroker.exe",
            "ApplicationFrameHost.exe",
            "dllhost.exe",
            "TextInputHost.exe",
        ] {
            assert_eq!(
                resolve_clipboard_source_pair(false, Some((proxy.to_owned(), "Proxy")), || {
                    Some(("1password.exe".to_owned(), "1Password"))
                }),
                Some(("1password.exe".to_owned(), "1Password")),
                "proxy {proxy} must fall back to foreground app"
            );
        }
        assert_eq!(
            resolve_clipboard_source_pair(false, None::<(String, &str)>, || {
                Some(("keepassxc.exe".to_owned(), "KeePassXC"))
            }),
            Some(("keepassxc.exe".to_owned(), "KeePassXC"))
        );
        assert_eq!(
            resolve_clipboard_source_pair(
                false,
                Some(("svchost.exe".to_owned(), "Service")),
                || { Some(("textinputhost.exe".to_owned(), "Input")) }
            ),
            None
        );
        assert_eq!(
            resolve_clipboard_source_pair(
                false,
                Some(("svchost.exe".to_owned(), "Service")),
                || None
            ),
            None
        );
    }

    #[test]
    fn squirrel_and_regular_lnk_resolution_handles_all_branches() {
        assert_eq!(
            parse_squirrel_process_start_arg("--processStart Discord.exe"),
            Some("Discord.exe".to_owned())
        );
        assert_eq!(
            parse_squirrel_process_start_arg(r#"--processStart="My App.exe" --foo"#),
            Some("My App.exe".to_owned())
        );
        assert_eq!(
            parse_squirrel_process_start_arg(r#"--processStart "C:\Apps\Slack.exe""#),
            Some("Slack.exe".to_owned())
        );
        assert_eq!(
            parse_squirrel_process_start_arg("--processStart ../evil.exe"),
            Some("evil.exe".to_owned())
        );
        assert_eq!(
            parse_squirrel_process_start_arg("--processStart script.bat"),
            None
        );
        assert_eq!(parse_squirrel_process_start_arg("--other-flag"), None);

        let guard = TempDirGuard(std::env::temp_dir().join(format!(
            "nami-squirrel-test-{}",
            uuid::Uuid::new_v4().simple()
        )));
        let root = &guard.0;
        let old_dir = root.join("app-1.0.9");
        let new_dir = root.join("app-1.0.12");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::create_dir_all(&new_dir).unwrap();
        let update_exe = root.join("Update.exe");
        std::fs::write(&update_exe, b"").unwrap();
        std::fs::write(old_dir.join("Discord.exe"), b"").unwrap();
        let expected_exe = new_dir.join("Discord.exe");
        std::fs::write(&expected_exe, b"").unwrap();

        assert_eq!(
            find_squirrel_target_exe(&update_exe, "Discord.exe"),
            Some(expected_exe.clone())
        );
        let lnk = root.join("Discord.lnk");
        let resolved = resolve_picked_lnk(&lnk, &update_exe, "--processStart Discord.exe").unwrap();
        assert_eq!(resolved.bundle_id, "discord.exe");
        assert_eq!(resolved.name, "Discord");
        assert_eq!(resolved.path, expected_exe);

        // Direct sibling exe takes precedence next to Update.exe.
        let sibling_exe = root.join("SiblingApp.exe");
        std::fs::write(&sibling_exe, b"").unwrap();
        assert_eq!(
            find_squirrel_target_exe(&update_exe, "SiblingApp.exe"),
            Some(sibling_exe)
        );

        // Squirrel fallback when real exe is absent on disk uses .lnk stem (or exe stem) and lnk path.
        let missing_lnk = root.join("My Secret Tool.lnk");
        let fallback =
            resolve_picked_lnk(&missing_lnk, &update_exe, "--processStart SecretTool.exe").unwrap();
        assert_eq!(fallback.bundle_id, "secrettool.exe");
        assert_eq!(fallback.name, "My Secret Tool");
        assert_eq!(fallback.path, missing_lnk);

        let blank_lnk = root.join("   .lnk");
        let blank_fallback =
            resolve_picked_lnk(&blank_lnk, &update_exe, "--processStart SecretTool.exe").unwrap();
        assert_eq!(blank_fallback.bundle_id, "secrettool.exe");
        assert_eq!(blank_fallback.name, "SecretTool");
        assert_eq!(blank_fallback.path, blank_lnk);

        // Update.exe without --processStart falls back to target exe; non-Squirrel .lnk resolves directly.
        let updater_only = resolve_picked_lnk(&lnk, &update_exe, "--silent").unwrap();
        assert_eq!(updater_only.bundle_id, "update.exe");
        assert_eq!(updater_only.path, update_exe);

        let normal_exe = root.join("KeePassXC.exe");
        std::fs::write(&normal_exe, b"").unwrap();
        let normal = resolve_picked_lnk(&root.join("KeePass.lnk"), &normal_exe, "").unwrap();
        assert_eq!(normal.bundle_id, "keepassxc.exe");
        assert_eq!(normal.name, "KeePassXC");
        assert_eq!(normal.path, normal_exe);

        // Non-.exe target is rejected.
        assert!(resolve_picked_lnk(&lnk, &root.join("run.bat"), "").is_none());
    }

    #[test]
    fn process_identity_matches_both_packaged_aumid_and_legacy_exe_exclusions() {
        let packaged = ProcessIdentity::from_exe_and_aumid(
            PathBuf::from(r"C:\Program Files\WindowsApps\Notepad\Notepad.exe"),
            Some("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into()),
        )
        .unwrap();
        assert_eq!(
            packaged.bundle_id,
            "microsoft.windowsnotepad_8wekyb3d8bbwe!app"
        );
        assert_eq!(packaged.exe_bundle_id, "notepad.exe");
        assert!(!packaged.is_clipboard_proxy());
        assert!(packaged.matches_excluded(
            &|id| id.eq_ignore_ascii_case("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App")
        ));
        assert!(packaged.matches_excluded(&|id| id == "notepad.exe"));
        assert!(!packaged.matches_excluded(&|id| id == "calc.exe"));

        // Packaged system proxy (`RuntimeBroker.exe` carrying an AUMID) must still be treated as proxy.
        let broker = ProcessIdentity::from_exe_and_aumid(
            PathBuf::from(r"C:\Windows\System32\RuntimeBroker.exe"),
            Some("MicrosoftWindows.Client.CBS_cw5n1h2txyewy!runtimebroker".into()),
        )
        .unwrap();
        assert!(broker.is_clipboard_proxy());
    }

    #[test]
    fn apps_folder_classification_and_dedup_handles_msix_win32_uninstallers_and_arg_shortcuts() {
        // 1. Packaged MSIX app
        let chatgpt = classify_apps_folder_item(
            "ChatGPT",
            Some("OpenAI.Codex_2p2nqsd0c76g0"),
            Some("OpenAI.Codex_2p2nqsd0c76g0!App"),
            None,
            None,
            Some("nami.exe"),
            None,
        )
        .unwrap();
        assert_eq!(chatgpt.record.bundle_id, "openai.codex_2p2nqsd0c76g0!app");
        assert_eq!(
            chatgpt.record.aumid.as_deref(),
            Some("OpenAI.Codex_2p2nqsd0c76g0!App")
        );
        assert_eq!(chatgpt.record.name, "ChatGPT");

        // 2. Classic Win32 app with benign Start Menu flag
        let chrome = classify_apps_folder_item(
            "Google Chrome",
            None,
            Some("Chrome"),
            Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            Some("--source-shortcut-location=start-menu"),
            Some("nami.exe"),
            None,
        )
        .unwrap();
        assert_eq!(chrome.record.bundle_id, "chrome.exe");
        assert!(!chrome.has_custom_args);

        // 3. Uninstallers, msiexec, PWA proxy, explorer folder shortcut, non-exe, and self are filtered
        for (name, target, args) in [
            ("卸载 PixPin", r"D:\software\PixPin\unins000.exe", ""),
            ("卸载迅雷", r"D:\software\Thunder\ThunderUninstall.exe", ""),
            ("Uninstall IDM", r"D:\software\IDM\Uninstall.exe", ""),
            (
                "Uninstall Node.js",
                r"C:\Windows\SysWOW64\msiexec.exe",
                "/x {GUID}",
            ),
            ("抖音", r"C:\Chrome\chrome_proxy.exe", "--app-id=abc"),
            (
                "Windows SDK",
                r"C:\Windows\explorer.exe",
                r"C:\Program Files\Windows Kits",
            ),
            ("7-Zip Help", r"D:\software\7-Zip\7-zip.chm", ""),
            ("Nami", r"C:\Apps\Nami.exe", ""),
        ] {
            assert!(
                classify_apps_folder_item(
                    name,
                    None,
                    None,
                    Some(target),
                    Some(args),
                    Some("nami.exe"),
                    None,
                )
                .is_none(),
                "expected {name} ({target}) to be filtered"
            );
        }

        // 4. Genuine app named "Uninstall Tool" is NOT mistakenly filtered
        let uninstall_tool = classify_apps_folder_item(
            "Uninstall Tool",
            None,
            None,
            Some(r"D:\software\Uninstall Tool\UninstallTool.exe"),
            None,
            Some("nami.exe"),
            None,
        )
        .unwrap();
        assert_eq!(uninstall_tool.record.bundle_id, "uninstalltool.exe");

        // 5. Deduplication prefers argless primary shortcut over parameterized Dev Prompts
        let vs_prompt = classify_apps_folder_item(
            "Developer Command Prompt for VS 2022",
            None,
            None,
            Some(r"C:\Windows\System32\cmd.exe"),
            Some(r#"/k "VsDevCmd.bat""#),
            Some("nami.exe"),
            None,
        )
        .unwrap();
        let cmd_primary = classify_apps_folder_item(
            "命令提示符",
            None,
            None,
            Some(r"C:\Windows\System32\cmd.exe"),
            None,
            Some("nami.exe"),
            None,
        )
        .unwrap();
        let deduped = dedup_apps_folder_entries(vec![vs_prompt, cmd_primary]);
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].bundle_id, "cmd.exe");
        assert_eq!(deduped[0].name, "命令提示符");

        // 6. Squirrel `Update.exe --processStart` resolves to the newest versioned target exe
        let guard = TempDirGuard(std::env::temp_dir().join(format!(
            "nami-appsfolder-squirrel-{}",
            uuid::Uuid::new_v4().simple()
        )));
        let update_exe = guard.0.join("Update.exe");
        let app_dir = guard.0.join("app-2.1.0");
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::write(&update_exe, b"").unwrap();
        let discord_exe = app_dir.join("Discord.exe");
        std::fs::write(&discord_exe, b"").unwrap();
        let update_str = update_exe.to_string_lossy().into_owned();
        let discord = classify_apps_folder_item(
            "Discord",
            None,
            None,
            Some(&update_str),
            Some("--processStart Discord.exe"),
            Some("nami.exe"),
            None,
        )
        .unwrap();
        assert_eq!(discord.record.bundle_id, "discord.exe");
        assert_eq!(discord.record.path, discord_exe);
        assert!(!discord.has_custom_args);

        // Self Squirrel shortcut is filtered out; missing target falls back cleanly to Update.exe path.
        assert!(classify_apps_folder_item(
            "Nami",
            None,
            None,
            Some(&update_str),
            Some("--processStart Nami.exe"),
            Some("nami.exe"),
            None,
        )
        .is_none());
        let missing_squirrel = classify_apps_folder_item(
            "GhostApp",
            None,
            None,
            Some(&update_str),
            Some("--processStart GhostApp.exe"),
            Some("nami.exe"),
            None,
        )
        .unwrap();
        assert_eq!(missing_squirrel.record.bundle_id, "ghostapp.exe");
        assert_eq!(missing_squirrel.record.path, update_exe);
    }

    #[test]
    fn assemble_excluded_app_candidates_merges_apps_folder_tray_running_portable_and_recent() {
        let apps_folder = vec![
            AppMetaRecord {
                bundle_id: "weixin.exe".into(),
                name: "微信".into(),
                path: PathBuf::from(r"D:\software\WeChat\Weixin.exe"),
                aumid: None,
            },
            AppMetaRecord {
                bundle_id: "7zfm.exe".into(),
                name: "7-Zip File Manager".into(),
                path: PathBuf::from(r"D:\software\7-Zip\7zFM.exe"),
                aumid: None,
            },
            AppMetaRecord {
                bundle_id: "openai.codex_2p2nqsd0c76g0!app".into(),
                name: "ChatGPT".into(),
                path: PathBuf::new(),
                aumid: Some("OpenAI.Codex_2p2nqsd0c76g0!App".into()),
            },
            AppMetaRecord {
                bundle_id: "nami.exe".into(),
                name: "Nami".into(),
                path: PathBuf::from(r"C:\Apps\Nami.exe"),
                aumid: None,
            },
        ];
        // Tray-minimized Win32 (`weixin.exe`) + running packaged (`openai.codex...`) promoted via running process set.
        let running_process_keys: HashSet<String> = [
            "weixin.exe".to_owned(),
            "openai.codex_2p2nqsd0c76g0!app".to_owned(),
        ]
        .into_iter()
        .collect();
        // Visible portable app not in AppsFolder + duplicate visible WeChat (must preserve AppsFolder localized name).
        let running_visible = vec![
            AppMetaRecord {
                bundle_id: "weixin.exe".into(),
                name: "Weixin".into(),
                path: PathBuf::from(r"D:\software\WeChat\Weixin.exe"),
                aumid: None,
            },
            AppMetaRecord {
                bundle_id: "portabletool.exe".into(),
                name: "Portable Tool".into(),
                path: PathBuf::from(r"D:\Portable\PortableTool.exe"),
                aumid: None,
            },
            AppMetaRecord {
                bundle_id: "svchost.exe".into(),
                name: "Service".into(),
                path: PathBuf::from(r"C:\Windows\System32\svchost.exe"),
                aumid: None,
            },
        ];
        let recent = vec![
            AppMetaRecord {
                bundle_id: "offline.exe".into(),
                name: "Offline".into(),
                path: PathBuf::from(r"\\server\share\offline.exe"),
                aumid: None,
            },
            AppMetaRecord {
                bundle_id: "keepassxc.exe".into(),
                name: "KeePassXC".into(),
                path: PathBuf::from(r"D:\Portable\KeePassXC.exe"),
                aumid: None,
            },
            // Uninstalled packaged app in recent history must NOT reappear as ghost entry.
            AppMetaRecord {
                bundle_id: "old.pkg_1234567890abc!app".into(),
                name: "Removed Store App".into(),
                path: PathBuf::new(),
                aumid: Some("Old.Pkg_1234567890abc!App".into()),
            },
        ];

        let assembled = assemble_excluded_app_candidates(
            apps_folder,
            running_visible,
            &running_process_keys,
            recent,
            Some("nami.exe"),
            None,
            |path| !path.to_string_lossy().starts_with(r"\\"),
        );

        let running_entries: Vec<(&str, &str)> = assembled
            .iter()
            .filter(|(_, is_run)| *is_run)
            .map(|(r, _)| (r.bundle_id.as_str(), r.name.as_str()))
            .collect();
        let installed_entries: Vec<(&str, &str)> = assembled
            .iter()
            .filter(|(_, is_run)| !*is_run)
            .map(|(r, _)| (r.bundle_id.as_str(), r.name.as_str()))
            .collect();

        assert_eq!(
            running_entries,
            vec![
                ("openai.codex_2p2nqsd0c76g0!app", "ChatGPT"),
                ("portabletool.exe", "Portable Tool"),
                ("weixin.exe", "微信"),
            ]
        );
        assert_eq!(
            installed_entries,
            vec![
                ("7zfm.exe", "7-Zip File Manager"),
                ("keepassxc.exe", "KeePassXC"),
            ]
        );
    }
}
