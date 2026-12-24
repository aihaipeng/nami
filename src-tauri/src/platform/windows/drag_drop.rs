//! Windows OLE Drag & Drop (`DoDragDrop` + `IDataObject` / `IDropSource`)
//! for dragging text or file/image records out of Nami into external applications.

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::core::{implement, Error, Result as WinResult, BOOL, HRESULT};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOTIMPL,
    POINT, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{
    IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumFORMATETC_Impl, IEnumSTATDATA,
    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, CF_HDROP,
    CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::DROPFILES;

use super::super::DragItem;
use super::system::defer_on_main;

fn make_formatetc(cf: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn encode_utf16_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((text.len() + 1) * 2);
    for unit in text.encode_utf16().chain(std::iter::once(0u16)) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn encode_hdrop_bytes(paths: &[PathBuf]) -> Vec<u8> {
    let header_size = std::mem::size_of::<DROPFILES>();
    let header = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT::default(),
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    let mut wide_chars: Vec<u16> = Vec::new();
    for path in paths {
        wide_chars.extend(path.as_os_str().encode_wide());
        wide_chars.push(0);
    }
    wide_chars.push(0);

    let mut out = vec![0u8; header_size + wide_chars.len() * 2];
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&header as *const DROPFILES).cast::<u8>(),
            out.as_mut_ptr(),
            header_size,
        );
        std::ptr::copy_nonoverlapping(
            wide_chars.as_ptr().cast::<u8>(),
            out.as_mut_ptr().add(header_size),
            wide_chars.len() * 2,
        );
    }
    out
}

fn alloc_hglobal_medium(bytes: &[u8]) -> WinResult<STGMEDIUM> {
    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return Err(Error::from_hresult(DV_E_FORMATETC));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(hglobal);
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hglobal },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        })
    }
}

#[implement(IEnumFORMATETC)]
struct FormatEnumerator {
    formats: Vec<FORMATETC>,
    index: AtomicUsize,
}

impl IEnumFORMATETC_Impl for FormatEnumerator_Impl {
    fn Next(&self, celt: u32, rgelt: *mut FORMATETC, pceltfetched: *mut u32) -> HRESULT {
        if rgelt.is_null() {
            return HRESULT(-2147024809); // E_INVALIDARG
        }
        let mut fetched = 0u32;
        while fetched < celt {
            let idx = self.index.load(Ordering::Relaxed);
            if idx >= self.formats.len() {
                break;
            }
            self.index.store(idx + 1, Ordering::Relaxed);
            unsafe {
                *rgelt.add(fetched as usize) = self.formats[idx];
            }
            fetched += 1;
        }
        if !pceltfetched.is_null() {
            unsafe {
                *pceltfetched = fetched;
            }
        }
        if fetched == celt {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, celt: u32) -> WinResult<()> {
        let cur = self.index.load(Ordering::Relaxed);
        let next = cur.saturating_add(celt as usize);
        if next <= self.formats.len() {
            self.index.store(next, Ordering::Relaxed);
            Ok(())
        } else {
            self.index.store(self.formats.len(), Ordering::Relaxed);
            Err(Error::from_hresult(S_FALSE))
        }
    }

    fn Reset(&self) -> WinResult<()> {
        self.index.store(0, Ordering::Relaxed);
        Ok(())
    }

    fn Clone(&self) -> WinResult<IEnumFORMATETC> {
        let cloned = FormatEnumerator {
            formats: self.formats.clone(),
            index: AtomicUsize::new(self.index.load(Ordering::Relaxed)),
        };
        Ok(cloned.into())
    }
}

#[implement(IDataObject)]
struct NamiDataObject {
    format: u16,
    payload: Vec<u8>,
}

impl NamiDataObject {
    fn matches(&self, fmt: *const FORMATETC) -> bool {
        if fmt.is_null() {
            return false;
        }
        let f = unsafe { &*fmt };
        f.cfFormat == self.format
            && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0
            && (f.dwAspect == DVASPECT_CONTENT.0 || f.dwAspect == 0)
    }
}

impl IDataObject_Impl for NamiDataObject_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> WinResult<STGMEDIUM> {
        if !self.matches(pformatetcin) {
            return Err(Error::from_hresult(DV_E_FORMATETC));
        }
        alloc_hglobal_medium(&self.payload)
    }

    fn GetDataHere(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *mut STGMEDIUM,
    ) -> WinResult<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        if self.matches(pformatetc) {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetCanonicalFormatEtc(
        &self,
        pformatectin: *const FORMATETC,
        pformatetcout: *mut FORMATETC,
    ) -> HRESULT {
        if !pformatetcout.is_null() && !pformatectin.is_null() {
            unsafe {
                *pformatetcout = *pformatectin;
                (*pformatetcout).ptd = std::ptr::null_mut();
            }
        }
        HRESULT(0x0004_0130) // DATA_S_SAMEFORMATETC
    }

    fn SetData(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *const STGMEDIUM,
        _frelease: BOOL,
    ) -> WinResult<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> WinResult<IEnumFORMATETC> {
        if dwdirection != DATADIR_GET.0 as u32 {
            return Err(Error::from_hresult(E_NOTIMPL));
        }
        let enumerator = FormatEnumerator {
            formats: vec![make_formatetc(self.format)],
            index: AtomicUsize::new(0),
        };
        Ok(enumerator.into())
    }

    fn DAdvise(
        &self,
        _pformatetc: *const FORMATETC,
        _advf: u32,
        _padvsink: windows::core::Ref<'_, IAdviseSink>,
    ) -> WinResult<u32> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> WinResult<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn EnumDAdvise(&self) -> WinResult<IEnumSTATDATA> {
        Err(Error::from_hresult(E_NOTIMPL))
    }
}

#[implement(IDropSource)]
struct NamiDropSource;

impl IDropSource_Impl for NamiDropSource_Impl {
    fn QueryContinueDrag(&self, fescapepressed: BOOL, grfkeystate: MODIFIERKEYS_FLAGS) -> HRESULT {
        if fescapepressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

fn build_drag_payload(item: DragItem) -> Result<(u16, Vec<u8>), String> {
    match item {
        DragItem::Text(text) => {
            if text.is_empty() {
                return Err("clipboard_drag_failed".into());
            }
            Ok((CF_UNICODETEXT.0, encode_utf16_bytes(&text)))
        }
        DragItem::Files { paths, .. } => {
            if paths.is_empty() {
                return Err("clipboard_file_missing".into());
            }
            Ok((CF_HDROP.0, encode_hdrop_bytes(&paths)))
        }
    }
}

pub(crate) fn start_clipboard_drag(
    _webview: &tauri::Webview,
    item: DragItem,
    on_end: impl FnOnce() + Send + 'static,
    complete: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    let left_down = unsafe { (GetAsyncKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0 };
    if !left_down {
        return Err("cancelled".into());
    }
    let (format, payload) = build_drag_payload(item)?;
    defer_on_main(move || {
        let outcome = unsafe {
            let ole_hr = OleInitialize(None);
            let should_uninit = ole_hr.is_ok();
            let data_obj: IDataObject = NamiDataObject { format, payload }.into();
            let drop_source: IDropSource = NamiDropSource.into();
            let mut effect = DROPEFFECT(0);
            let hr = DoDragDrop(&data_obj, &drop_source, DROPEFFECT_COPY, &mut effect);
            if should_uninit {
                OleUninitialize();
            }
            if hr == DRAGDROP_S_DROP || hr == DRAGDROP_S_CANCEL || hr.is_ok() {
                Ok(())
            } else {
                Err("clipboard_drag_failed".to_owned())
            }
        };
        on_end();
        complete(outcome);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_payload_encodes_utf16_and_hdrop_structures() {
        let (fmt, bytes) = build_drag_payload(DragItem::Text("hi".into())).unwrap();
        assert_eq!(fmt, CF_UNICODETEXT.0);
        assert_eq!(bytes, vec![b'h', 0, b'i', 0, 0, 0]);

        let (fmt, bytes) = build_drag_payload(DragItem::Files {
            paths: vec![PathBuf::from(r"C:\a.txt")],
            preview_image: None,
            preview_png: None,
        })
        .unwrap();
        assert_eq!(fmt, CF_HDROP.0);
        assert!(bytes.len() > std::mem::size_of::<DROPFILES>());
        // Double NUL terminator at end of UTF-16 path list.
        assert_eq!(&bytes[bytes.len() - 4..], &[0, 0, 0, 0]);
    }
}
