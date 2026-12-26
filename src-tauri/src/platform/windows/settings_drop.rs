//! Windows native OLE `IDropTarget` for the Settings wallpaper import dialog.
//!
//! `wry`'s built-in drag-drop controller scans child `HWND`s once during hidden
//! WebView2 creation, before `Chrome_RenderWidgetHostHWND` exists, leaving drops
//! broken on Windows. Mirroring macOS's `SettingsDropView`, we disable `wry`'s
//! handler on the Settings window and register our own `IDropTarget` across the
//! top-level window and all live WebView2 child `HWND`s whenever Settings is
//! ready or the wallpaper import dialog activates.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use tauri::{AppHandle, Manager, Window};
use windows::core::{implement, w, Ref, Result as WinResult, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, POINTL};
use windows::Win32::System::Com::{
    CoTaskMemFree, IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL, TYMED_ISTREAM,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, CF_DIB,
    CF_DIBV5, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    DragQueryFileW, IShellItemArray, SHCreateShellItemArrayFromDataObject, FILEGROUPDESCRIPTORW,
    HDROP, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, IsWindow};

use super::clipboard::dib_to_bmp;
use super::system::defer_on_main;
use crate::AppState;

struct RegisteredDropTargets {
    /// Kept alive for the lifetime of the Settings window (`HWND` -> `IDropTarget`).
    targets: HashMap<isize, IDropTarget>,
}

// Accessed strictly on the Win32 main UI thread.
unsafe impl Send for RegisteredDropTargets {}

static SETTINGS_DROP_TARGETS: OnceLock<Mutex<RegisteredDropTargets>> = OnceLock::new();
static SETTINGS_DROP_HOVER_COUNT: AtomicUsize = AtomicUsize::new(0);
static SETTINGS_DROP_LEAVE_GEN: AtomicU64 = AtomicU64::new(0);

fn registered_targets() -> &'static Mutex<RegisteredDropTargets> {
    SETTINGS_DROP_TARGETS.get_or_init(|| {
        Mutex::new(RegisteredDropTargets {
            targets: HashMap::new(),
        })
    })
}

fn png_clipboard_format() -> u16 {
    static FMT: OnceLock<u16> = OnceLock::new();
    *FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("PNG")) as u16 })
}

fn jfif_clipboard_format() -> u16 {
    static FMT: OnceLock<u16> = OnceLock::new();
    *FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("JFIF")) as u16 })
}

fn file_group_descriptor_format() -> u16 {
    static FMT: OnceLock<u16> = OnceLock::new();
    *FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("FileGroupDescriptorW")) as u16 })
}

fn file_contents_format() -> u16 {
    static FMT: OnceLock<u16> = OnceLock::new();
    *FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("FileContents")) as u16 })
}

fn hglobal_formatetc(cf: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn enter_shared_hover(app: &AppHandle) {
    SETTINGS_DROP_LEAVE_GEN.fetch_add(1, Ordering::SeqCst);
    let prev = SETTINGS_DROP_HOVER_COUNT.fetch_add(1, Ordering::SeqCst);
    if prev == 0 {
        crate::commands::emit_wallpaper_drop_event(app, "wallpaper_drop_hover", true);
    }
}

fn leave_shared_hover(app: &AppHandle) {
    let prev = SETTINGS_DROP_HOVER_COUNT
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
            Some(v.saturating_sub(1))
        })
        .unwrap_or(0);
    if prev <= 1 {
        let gen = SETTINGS_DROP_LEAVE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        let app_clone = app.clone();
        // Crossing between top-level and WebView2 child HWNDs can fire Leave before Enter;
        // debounce 30ms so the dropzone highlight never flickers across HWND boundaries.
        let _ = std::thread::Builder::new()
            .name("nami-drop-leave".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                if SETTINGS_DROP_HOVER_COUNT.load(Ordering::SeqCst) == 0
                    && SETTINGS_DROP_LEAVE_GEN.load(Ordering::SeqCst) == gen
                {
                    defer_on_main(move || {
                        if SETTINGS_DROP_HOVER_COUNT.load(Ordering::SeqCst) == 0
                            && SETTINGS_DROP_LEAVE_GEN.load(Ordering::SeqCst) == gen
                        {
                            crate::commands::emit_wallpaper_drop_event(
                                &app_clone,
                                "wallpaper_drop_hover",
                                false,
                            );
                        }
                    });
                }
            });
    }
}

fn reset_shared_hover(app: Option<&AppHandle>) {
    SETTINGS_DROP_HOVER_COUNT.store(0, Ordering::SeqCst);
    SETTINGS_DROP_LEAVE_GEN.fetch_add(1, Ordering::SeqCst);
    if let Some(app) = app {
        crate::commands::emit_wallpaper_drop_event(app, "wallpaper_drop_hover", false);
    }
}

unsafe fn collect_hdrop_paths(data_obj: &IDataObject) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let fmt = hglobal_formatetc(CF_HDROP.0);
    if let Ok(mut medium) = data_obj.GetData(&fmt) {
        let hdrop = HDROP(medium.u.hGlobal.0);
        if !hdrop.0.is_null() {
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; len + 1];
                let copied = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                if copied > 0 {
                    paths.push(PathBuf::from(OsString::from_wide(&buf[..copied])));
                }
            }
        }
        ReleaseStgMedium(&mut medium);
        if !paths.is_empty() {
            return paths;
        }
    }

    // Long-path / virtual shell item fallback (> MAX_PATH).
    if let Ok(items) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data_obj) {
        let count = items.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(item) = items.GetItemAt(i) else {
                continue;
            };
            let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) else {
                continue;
            };
            let wide = name.as_wide();
            if !wide.is_empty() {
                paths.push(PathBuf::from(OsString::from_wide(wide)));
            }
            CoTaskMemFree(Some(name.0.cast::<c_void>()));
        }
    }
    paths
}

unsafe fn read_virtual_dropped_file(
    data_obj: &IDataObject,
) -> Result<Option<(String, Vec<u8>)>, &'static str> {
    let desc_cf = file_group_descriptor_format();
    let contents_cf = file_contents_format();
    if desc_cf == 0 || contents_cf == 0 {
        return Ok(None);
    }
    let Ok(mut desc_medium) = data_obj.GetData(&hglobal_formatetc(desc_cf)) else {
        return Ok(None);
    };
    let (item_count, raw_name) = {
        let hglobal = desc_medium.u.hGlobal;
        let size = GlobalSize(hglobal);
        if size < std::mem::size_of::<FILEGROUPDESCRIPTORW>() {
            ReleaseStgMedium(&mut desc_medium);
            return Ok(None);
        }
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            ReleaseStgMedium(&mut desc_medium);
            return Ok(None);
        }
        let fgd_ptr = ptr.cast::<FILEGROUPDESCRIPTORW>();
        let count = std::ptr::addr_of!((*fgd_ptr).cItems).read_unaligned();
        let first_desc = std::ptr::addr_of!((*fgd_ptr).fgd[0]).read_unaligned();
        let name_slice = first_desc.cFileName;
        let nul = name_slice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(name_slice.len());
        let name = String::from_utf16_lossy(&name_slice[..nul]);
        let _ = GlobalUnlock(hglobal);
        (count, name)
    };
    ReleaseStgMedium(&mut desc_medium);
    if item_count == 0 {
        return Ok(None);
    }
    if item_count > 1 {
        return Err("wallpaper_single_only");
    }

    let safe_name = std::path::Path::new(&raw_name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && !n.contains('/') && !n.contains('\\'))
        .unwrap_or("dropped.img")
        .to_owned();

    let contents_fmt = FORMATETC {
        cfFormat: contents_cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: 0,
        tymed: TYMED_ISTREAM.0 as u32 | TYMED_HGLOBAL.0 as u32,
    };
    let Ok(mut contents_medium) = data_obj.GetData(&contents_fmt) else {
        return Ok(None);
    };
    let max_bytes = crate::wallpaper::MAX_WALLPAPER_SOURCE_BYTES as usize;
    let bytes_result: Result<Option<Vec<u8>>, &'static str> =
        if (contents_medium.tymed & TYMED_ISTREAM.0 as u32) != 0 {
            if let Some(stream) = contents_medium.u.pstm.as_ref() {
                let mut out = Vec::new();
                let mut chunk = [0u8; 64 * 1024];
                loop {
                    let mut read = 0u32;
                    let hr = stream.Read(
                        chunk.as_mut_ptr().cast::<c_void>(),
                        chunk.len() as u32,
                        Some(&mut read),
                    );
                    if read > 0 {
                        if out.len().saturating_add(read as usize) > max_bytes {
                            out.clear();
                            ReleaseStgMedium(&mut contents_medium);
                            return Err("wallpaper_too_large");
                        }
                        out.extend_from_slice(&chunk[..read as usize]);
                    }
                    if hr.is_err() || read == 0 {
                        break;
                    }
                }
                Ok((!out.is_empty()).then_some(out))
            } else {
                Ok(None)
            }
        } else if (contents_medium.tymed & TYMED_HGLOBAL.0 as u32) != 0 {
            let hglobal = contents_medium.u.hGlobal;
            let size = GlobalSize(hglobal);
            if size > max_bytes {
                ReleaseStgMedium(&mut contents_medium);
                return Err("wallpaper_too_large");
            }
            if size == 0 {
                Ok(None)
            } else {
                let ptr = GlobalLock(hglobal);
                let out = if !ptr.is_null() {
                    let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
                    let _ = GlobalUnlock(hglobal);
                    Some(bytes)
                } else {
                    None
                };
                Ok(out)
            }
        } else {
            Ok(None)
        };
    ReleaseStgMedium(&mut contents_medium);
    match bytes_result? {
        Some(bytes) => Ok(Some((safe_name, bytes))),
        None => Ok(None),
    }
}

unsafe fn read_raw_dropped_image(data_obj: &IDataObject) -> Option<(&'static str, Vec<u8>)> {
    let encoded_candidates = [
        (png_clipboard_format(), "png"),
        (jfif_clipboard_format(), "jpg"),
    ];
    for (cf, ext) in encoded_candidates {
        if cf == 0 {
            continue;
        }
        let fmt = hglobal_formatetc(cf);
        let Ok(mut medium) = data_obj.GetData(&fmt) else {
            continue;
        };
        let hglobal = medium.u.hGlobal;
        let size = GlobalSize(hglobal);
        if size == 0 {
            ReleaseStgMedium(&mut medium);
            continue;
        }
        if size as u64 > crate::wallpaper::MAX_WALLPAPER_SOURCE_BYTES {
            ReleaseStgMedium(&mut medium);
            return Some(("__too_large__", Vec::new()));
        }
        let ptr = GlobalLock(hglobal);
        let bytes = if !ptr.is_null() {
            let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
            let out = slice.to_vec();
            let _ = GlobalUnlock(hglobal);
            Some(out)
        } else {
            None
        };
        ReleaseStgMedium(&mut medium);
        if let Some(bytes) = bytes {
            return Some((ext, bytes));
        }
    }

    for dib_cf in [CF_DIBV5.0, CF_DIB.0] {
        let fmt = hglobal_formatetc(dib_cf);
        let Ok(mut medium) = data_obj.GetData(&fmt) else {
            continue;
        };
        let hglobal = medium.u.hGlobal;
        let size = GlobalSize(hglobal);
        if size == 0 {
            ReleaseStgMedium(&mut medium);
            continue;
        }
        if size as u64 > crate::wallpaper::MAX_WALLPAPER_SOURCE_BYTES {
            ReleaseStgMedium(&mut medium);
            return Some(("__too_large__", Vec::new()));
        }
        let ptr = GlobalLock(hglobal);
        let bmp = if !ptr.is_null() {
            let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
            let out = dib_to_bmp(slice);
            let _ = GlobalUnlock(hglobal);
            out
        } else {
            None
        };
        ReleaseStgMedium(&mut medium);
        if let Some(bmp) = bmp {
            return Some(("bmp", bmp));
        }
    }

    None
}

unsafe fn has_supported_drop_payload(data_obj: &IDataObject) -> bool {
    let formats = [
        CF_HDROP.0,
        png_clipboard_format(),
        jfif_clipboard_format(),
        CF_DIBV5.0,
        CF_DIB.0,
        file_group_descriptor_format(),
    ];
    for cf in formats {
        if cf != 0 && data_obj.QueryGetData(&hglobal_formatetc(cf)).is_ok() {
            return true;
        }
    }
    SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data_obj).is_ok()
}

fn emit_drop_error(app: &AppHandle, code: &'static str) {
    crate::commands::emit_wallpaper_drop_event(app, "wallpaper_drop_error", code);
}

fn commit_dropped_bytes(app: &AppHandle, generation: u64, file_name: &str, bytes: &[u8]) {
    let Ok(temp_dir) = crate::wallpaper::create_wallpaper_drop_temp_dir() else {
        emit_drop_error(app, "wallpaper_io_failed");
        return;
    };
    let file_path = temp_dir.join(file_name);
    if std::fs::write(&file_path, bytes).is_err() {
        let _ = std::fs::remove_dir_all(&temp_dir);
        emit_drop_error(app, "wallpaper_io_failed");
        return;
    }
    crate::commands::emit_wallpaper_drop_event(app, "wallpaper_drop_busy", true);
    crate::commands::finish_native_wallpaper_drop(
        app.clone(),
        generation,
        file_path,
        Some(temp_dir),
    );
}

#[implement(IDropTarget)]
struct SettingsDropTarget {
    app: AppHandle,
    enter_is_valid: Cell<bool>,
}

impl SettingsDropTarget {
    fn is_drop_active(&self) -> bool {
        self.app
            .state::<AppState>()
            .settings_wallpaper_drop_active
            .load(Ordering::SeqCst)
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for SettingsDropTarget_Impl {
    fn DragEnter(
        &self,
        pDataObj: Ref<'_, IDataObject>,
        _grfKeyState: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdwEffect: *mut DROPEFFECT,
    ) -> WinResult<()> {
        if self.enter_is_valid.replace(false) {
            leave_shared_hover(&self.app);
        }
        if !self.is_drop_active() {
            unsafe {
                *pdwEffect = DROPEFFECT_NONE;
            }
            return Ok(());
        }
        let supported = pDataObj
            .as_ref()
            .is_some_and(|obj| unsafe { has_supported_drop_payload(obj) });
        if !supported {
            unsafe {
                *pdwEffect = DROPEFFECT_NONE;
            }
            return Ok(());
        }
        self.enter_is_valid.set(true);
        enter_shared_hover(&self.app);
        unsafe {
            *pdwEffect = DROPEFFECT_COPY;
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfKeyState: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdwEffect: *mut DROPEFFECT,
    ) -> WinResult<()> {
        let valid = self.enter_is_valid.get() && self.is_drop_active();
        unsafe {
            *pdwEffect = if valid {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
        }
        Ok(())
    }

    fn DragLeave(&self) -> WinResult<()> {
        if self.enter_is_valid.replace(false) {
            leave_shared_hover(&self.app);
        }
        Ok(())
    }

    fn Drop(
        &self,
        pDataObj: Ref<'_, IDataObject>,
        _grfKeyState: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdwEffect: *mut DROPEFFECT,
    ) -> WinResult<()> {
        self.enter_is_valid.set(false);
        reset_shared_hover(Some(&self.app));
        if !self.is_drop_active() {
            unsafe {
                *pdwEffect = DROPEFFECT_NONE;
            }
            return Ok(());
        }
        unsafe {
            *pdwEffect = DROPEFFECT_COPY;
        }
        let Some(data_obj) = pDataObj.as_ref() else {
            emit_drop_error(&self.app, "wallpaper_unsupported_format");
            return Ok(());
        };
        let state = self.app.state::<AppState>();
        let generation = state
            .wallpaper_drop_generation
            .fetch_add(1, Ordering::SeqCst)
            + 1;

        let mut paths = unsafe { collect_hdrop_paths(data_obj) };
        if paths.len() > 1 {
            emit_drop_error(&self.app, "wallpaper_single_only");
            return Ok(());
        }
        if paths.len() == 1 {
            crate::commands::emit_wallpaper_drop_event(&self.app, "wallpaper_drop_busy", true);
            crate::commands::finish_native_wallpaper_drop(
                self.app.clone(),
                generation,
                paths.remove(0),
                None,
            );
            return Ok(());
        }

        match unsafe { read_virtual_dropped_file(data_obj) } {
            Ok(Some((file_name, bytes))) => {
                commit_dropped_bytes(&self.app, generation, &file_name, &bytes);
                return Ok(());
            }
            Err(code) => {
                emit_drop_error(&self.app, code);
                return Ok(());
            }
            Ok(None) => {}
        }

        if let Some((ext, bytes)) = unsafe { read_raw_dropped_image(data_obj) } {
            if ext == "__too_large__" {
                emit_drop_error(&self.app, "wallpaper_too_large");
                return Ok(());
            }
            commit_dropped_bytes(&self.app, generation, &format!("dropped.{ext}"), &bytes);
            return Ok(());
        }

        emit_drop_error(&self.app, "wallpaper_unsupported_format");
        Ok(())
    }
}

fn collect_window_tree_hwnds(root: HWND) -> Vec<HWND> {
    let mut hwnds = vec![root];
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam.0 as *mut Vec<HWND>);
        list.push(hwnd);
        BOOL(1)
    }
    unsafe {
        let _ = EnumChildWindows(
            Some(root),
            Some(enum_proc),
            LPARAM((&mut hwnds as *mut Vec<HWND>) as isize),
        );
    }
    hwnds
}

/// Registers our native `IDropTarget` on the Settings top-level window and every
/// live child `HWND` (including WebView2's `Chrome_RenderWidgetHostHWND`).
/// Safe to call repeatedly; already-registered `HWND`s are skipped.
pub(crate) fn install_settings_drop_targets(app: &AppHandle, window: &Window) {
    let Ok(raw) = window.hwnd() else {
        return;
    };
    let root = HWND(raw.0);
    let hwnds = collect_window_tree_hwnds(root);
    let mut guard = nami::lock_or_recover(registered_targets());
    // Prune any destroyed child windows before registering new ones.
    guard
        .targets
        .retain(|&raw_hwnd, _| unsafe { IsWindow(Some(HWND(raw_hwnd as *mut c_void))).as_bool() });
    for hwnd in hwnds {
        let key = hwnd.0 as isize;
        if guard.targets.contains_key(&key) {
            continue;
        }
        let target: IDropTarget = SettingsDropTarget {
            app: app.clone(),
            enter_is_valid: Cell::new(false),
        }
        .into();
        unsafe {
            let _ = RevokeDragDrop(hwnd);
            if RegisterDragDrop(hwnd, &target).is_ok() {
                guard.targets.insert(key, target);
            }
        }
    }
}

/// Releases all registered Settings `IDropTarget` instances when the Settings window closes.
pub(crate) fn clear_settings_drop_targets() {
    reset_shared_hover(None);
    let drained: Vec<(isize, IDropTarget)> = nami::lock_or_recover(registered_targets())
        .targets
        .drain()
        .collect();
    for (raw_hwnd, target) in drained {
        unsafe {
            let hwnd = HWND(raw_hwnd as *mut c_void);
            if IsWindow(Some(hwnd)).as_bool() {
                let _ = RevokeDragDrop(hwnd);
            }
        }
        drop(target);
    }
}
