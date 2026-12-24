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
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use tauri::{AppHandle, Manager, Window};
use windows::core::{implement, w, Ref, Result as WinResult, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, POINTL};
use windows::Win32::System::Com::{
    CoTaskMemFree, IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, CF_HDROP,
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    DragQueryFileW, IShellItemArray, SHCreateShellItemArrayFromDataObject, HDROP, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, IsWindow};

use crate::AppState;

struct RegisteredDropTargets {
    /// Kept alive for the lifetime of the Settings window (`HWND` -> `IDropTarget`).
    targets: HashMap<isize, IDropTarget>,
}

// Accessed strictly on the Win32 main UI thread.
unsafe impl Send for RegisteredDropTargets {}

static SETTINGS_DROP_TARGETS: OnceLock<Mutex<RegisteredDropTargets>> = OnceLock::new();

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

fn hglobal_formatetc(cf: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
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

unsafe fn read_raw_dropped_image(data_obj: &IDataObject) -> Option<(&'static str, Vec<u8>)> {
    let candidates = [
        (png_clipboard_format(), "png"),
        (jfif_clipboard_format(), "jpg"),
    ];
    for (cf, ext) in candidates {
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
    None
}

unsafe fn has_supported_drop_payload(data_obj: &IDataObject) -> bool {
    let formats = [CF_HDROP.0, png_clipboard_format(), jfif_clipboard_format()];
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
        self.enter_is_valid.set(false);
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
        crate::commands::emit_wallpaper_drop_event(&self.app, "wallpaper_drop_hover", true);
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
            crate::commands::emit_wallpaper_drop_event(&self.app, "wallpaper_drop_hover", false);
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
        crate::commands::emit_wallpaper_drop_event(&self.app, "wallpaper_drop_hover", false);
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

        if let Some((ext, bytes)) = unsafe { read_raw_dropped_image(data_obj) } {
            if ext == "__too_large__" {
                emit_drop_error(&self.app, "wallpaper_too_large");
                return Ok(());
            }
            let Ok(temp_dir) = crate::wallpaper::create_wallpaper_drop_temp_dir() else {
                emit_drop_error(&self.app, "wallpaper_io_failed");
                return Ok(());
            };
            let file_path = temp_dir.join(format!("dropped.{ext}"));
            if std::fs::write(&file_path, &bytes).is_err() {
                let _ = std::fs::remove_dir_all(&temp_dir);
                emit_drop_error(&self.app, "wallpaper_io_failed");
                return Ok(());
            }
            crate::commands::emit_wallpaper_drop_event(&self.app, "wallpaper_drop_busy", true);
            crate::commands::finish_native_wallpaper_drop(
                self.app.clone(),
                generation,
                file_path,
                Some(temp_dir),
            );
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
