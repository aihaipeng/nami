//! Windows OLE Drag & Drop (`DoDragDrop` + `IDataObject` / `IDropSource` + `IDragSourceHelper`)
//! for dragging text or file/image records out of Nami into external applications with a native
//! ghost drag preview and left-handed mouse support.

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use windows::core::{implement, Error, Result as WinResult, BOOL, HRESULT};
use windows::Win32::Foundation::{
    COLORREF, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC,
    E_NOTIMPL, POINT, RECT, SIZE, S_FALSE, S_OK,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    SelectObject, SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_END_ELLIPSIS,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_MEDIUM, HBITMAP, OUT_DEFAULT_PRECIS,
    TRANSPARENT,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC,
    IEnumFORMATETC_Impl, IEnumSTATDATA, CLSCTX_INPROC_SERVER, DATADIR_GET, DVASPECT_CONTENT,
    FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, ReleaseStgMedium,
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::{CLSID_DragDropHelper, IDragSourceHelper, DROPFILES, SHDRAGIMAGE};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};

use super::super::DragItem;
use super::dwm::{primary_mouse_button_down, system_uses_dark_theme};
use super::imaging::decode_png_bytes_to_bgra;
use super::system::{defer_on_main, file_icon_png_with_metadata};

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
        let alloc_len = bytes.len().max(1);
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, alloc_len)?;
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return Err(Error::from_hresult(DV_E_FORMATETC));
        }
        if !bytes.is_empty() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        } else {
            *ptr.cast::<u8>() = 0;
        }
        let _ = GlobalUnlock(hglobal);
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hglobal },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        })
    }
}

unsafe fn clone_hglobal_medium(src: &STGMEDIUM) -> WinResult<STGMEDIUM> {
    if (src.tymed & TYMED_HGLOBAL.0 as u32) == 0 {
        return Err(Error::from_hresult(DV_E_FORMATETC));
    }
    let hglobal = src.u.hGlobal;
    if hglobal.0.is_null() {
        return Err(Error::from_hresult(DV_E_FORMATETC));
    }
    let size = GlobalSize(hglobal);
    if size == 0 {
        return alloc_hglobal_medium(&[]);
    }
    let ptr = GlobalLock(hglobal);
    if ptr.is_null() {
        return Err(Error::from_hresult(DV_E_FORMATETC));
    }
    let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
    let copied = slice.to_vec();
    let _ = GlobalUnlock(hglobal);
    alloc_hglobal_medium(&copied)
}

struct StoredFormat {
    format: FORMATETC,
    medium: STGMEDIUM,
}

// Accessed strictly on the Win32 STA UI thread during OLE drag-drop.
unsafe impl Send for StoredFormat {}

impl Drop for StoredFormat {
    fn drop(&mut self) {
        unsafe {
            ReleaseStgMedium(&mut self.medium);
        }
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
    /// Dynamic clipboard formats injected via `SetData` (required by `IDragSourceHelper`
    /// for `DragContext`, `DragImageBits`, `InShellDragLoop`, `IsShowingLayered`, etc.).
    extra_formats: Mutex<Vec<StoredFormat>>,
}

impl NamiDataObject {
    fn matches_primary(&self, fmt: *const FORMATETC) -> bool {
        if fmt.is_null() {
            return false;
        }
        let f = unsafe { &*fmt };
        f.cfFormat == self.format
            && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0
            && (f.dwAspect == DVASPECT_CONTENT.0 || f.dwAspect == 0)
    }

    fn format_matches(stored: &FORMATETC, req: &FORMATETC) -> bool {
        stored.cfFormat == req.cfFormat
            && (stored.dwAspect == req.dwAspect || req.dwAspect == 0)
            && stored.lindex == req.lindex
            && (stored.tymed & req.tymed) != 0
    }
}

impl IDataObject_Impl for NamiDataObject_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> WinResult<STGMEDIUM> {
        if self.matches_primary(pformatetcin) {
            return alloc_hglobal_medium(&self.payload);
        }
        if pformatetcin.is_null() {
            return Err(Error::from_hresult(DV_E_FORMATETC));
        }
        let req = unsafe { &*pformatetcin };
        let guard = nami::lock_or_recover(&self.extra_formats);
        if let Some(entry) = guard
            .iter()
            .find(|item| NamiDataObject::format_matches(&item.format, req))
        {
            return unsafe { clone_hglobal_medium(&entry.medium) };
        }
        Err(Error::from_hresult(DV_E_FORMATETC))
    }

    fn GetDataHere(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *mut STGMEDIUM,
    ) -> WinResult<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        if self.matches_primary(pformatetc) {
            return S_OK;
        }
        if pformatetc.is_null() {
            return DV_E_FORMATETC;
        }
        let req = unsafe { &*pformatetc };
        let guard = nami::lock_or_recover(&self.extra_formats);
        if guard
            .iter()
            .any(|item| NamiDataObject::format_matches(&item.format, req))
        {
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
        pformatetc: *const FORMATETC,
        pmedium: *const STGMEDIUM,
        frelease: BOOL,
    ) -> WinResult<()> {
        if pformatetc.is_null() || pmedium.is_null() {
            return Err(Error::from_hresult(DV_E_FORMATETC));
        }
        let mut fmt = unsafe { *pformatetc };
        fmt.ptd = std::ptr::null_mut();
        let stored_medium = if frelease.as_bool() {
            unsafe { std::ptr::read(pmedium) }
        } else {
            unsafe { clone_hglobal_medium(&*pmedium)? }
        };
        let mut guard = nami::lock_or_recover(&self.extra_formats);
        if let Some(pos) = guard.iter().position(|item| {
            item.format.cfFormat == fmt.cfFormat
                && item.format.dwAspect == fmt.dwAspect
                && item.format.lindex == fmt.lindex
        }) {
            guard[pos] = StoredFormat {
                format: fmt,
                medium: stored_medium,
            };
        } else {
            guard.push(StoredFormat {
                format: fmt,
                medium: stored_medium,
            });
        }
        Ok(())
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> WinResult<IEnumFORMATETC> {
        if dwdirection != DATADIR_GET.0 as u32 {
            return Err(Error::from_hresult(E_NOTIMPL));
        }
        let mut formats = vec![make_formatetc(self.format)];
        let guard = nami::lock_or_recover(&self.extra_formats);
        for item in guard.iter() {
            formats.push(item.format);
        }
        let enumerator = FormatEnumerator {
            formats,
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
struct NamiDropSource {
    primary_button_mask: MODIFIERKEYS_FLAGS,
}

impl IDropSource_Impl for NamiDropSource_Impl {
    fn QueryContinueDrag(&self, fescapepressed: BOOL, grfkeystate: MODIFIERKEYS_FLAGS) -> HRESULT {
        if fescapepressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate.0 & self.primary_button_mask.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

enum DragVisualSpec {
    ImagePng(Vec<u8>),
    FileIcon(PathBuf),
    TextSnippet(String),
}

fn build_drag_payload(item: DragItem) -> Result<(u16, Vec<u8>, Option<DragVisualSpec>), String> {
    match item {
        DragItem::Text(text) => {
            if text.is_empty() {
                return Err("clipboard_drag_failed".into());
            }
            let snippet = normalize_drag_text_snippet(&text);
            let visual = (!snippet.is_empty()).then_some(DragVisualSpec::TextSnippet(snippet));
            Ok((CF_UNICODETEXT.0, encode_utf16_bytes(&text), visual))
        }
        DragItem::Files {
            paths, preview_png, ..
        } => {
            if paths.is_empty() {
                return Err("clipboard_file_missing".into());
            }
            let visual = if let Some(png) = preview_png {
                Some(DragVisualSpec::ImagePng(png))
            } else {
                paths.first().cloned().map(DragVisualSpec::FileIcon)
            };
            Ok((CF_HDROP.0, encode_hdrop_bytes(&paths), visual))
        }
    }
}

fn normalize_drag_text_snippet(text: &str) -> String {
    let mut out = String::with_capacity(64);
    let mut prev_space = false;
    for ch in text.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
        if out.chars().count() >= 48 {
            break;
        }
    }
    out
}

/// Creates a top-down 32bpp premultiplied BGRA `HBITMAP` from straight BGRA pixels,
/// optionally applying soft rounded corners so dragged thumbnails look crisp over any backdrop.
unsafe fn create_premultiplied_dib(
    width: u32,
    height: u32,
    bgra: &[u8],
    corner_radius: f32,
) -> Option<HBITMAP> {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return None;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let hbmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0).ok()?;
    if bits_ptr.is_null() {
        let _ = DeleteObject(hbmp.into());
        return None;
    }
    let dst =
        std::slice::from_raw_parts_mut(bits_ptr.cast::<u8>(), width as usize * height as usize * 4);
    let wf = width as f32;
    let hf = height as f32;
    let r = corner_radius.min(wf * 0.5).min(hf * 0.5);
    for y in 0..height {
        let yf = y as f32 + 0.5;
        for x in 0..width {
            let idx = (y as usize * width as usize + x as usize) * 4;
            let mut alpha = bgra[idx + 3] as f32 / 255.0;
            if r > 0.0 {
                let xf = x as f32 + 0.5;
                let dx = if xf < r {
                    r - xf
                } else if xf > wf - r {
                    xf - (wf - r)
                } else {
                    0.0
                };
                let dy = if yf < r {
                    r - yf
                } else if yf > hf - r {
                    yf - (hf - r)
                } else {
                    0.0
                };
                if dx > 0.0 && dy > 0.0 {
                    let dist = (dx * dx + dy * dy).sqrt();
                    let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
                    alpha *= cov;
                }
            }
            let a = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            let premul = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
            dst[idx] = premul(bgra[idx]);
            dst[idx + 1] = premul(bgra[idx + 1]);
            dst[idx + 2] = premul(bgra[idx + 2]);
            dst[idx + 3] = a;
        }
    }
    Some(hbmp)
}

/// Renders a crisp rounded frosted capsule with truncated text onto a 32bpp premultiplied DIB
/// using a white-on-black GDI mask pass so text keeps exact antialias alpha without black halos.
unsafe fn build_text_drag_bitmap(snippet: &str) -> Option<(HBITMAP, u32, u32)> {
    let dark = system_uses_dark_theme();
    let width: u32 = 220;
    let height: u32 = 34;
    let radius = 9.0f32;
    let mut bgra = vec![0u8; (width * height * 4) as usize];
    let (bg_r, bg_g, bg_b, bg_a) = if dark {
        (36u8, 37u8, 42u8, 232u8)
    } else {
        (250u8, 251u8, 253u8, 238u8)
    };
    let (bd_r, bd_g, bd_b, bd_a) = if dark {
        (255u8, 255u8, 255u8, 48u8)
    } else {
        (0u8, 0u8, 0u8, 36u8)
    };
    let (fg_r, fg_g, fg_b) = if dark {
        (244u8, 245u8, 248u8)
    } else {
        (28u8, 30u8, 35u8)
    };

    // Paint pill background + subtle 1px inset border.
    for y in 0..height {
        for x in 0..width {
            let idx = (y as usize * width as usize + x as usize) * 4;
            let on_edge = x == 0 || y == 0 || x + 1 == width || y + 1 == height;
            let (r, g, b, a) = if on_edge {
                let mix = |fg: u8, bg: u8| {
                    ((u16::from(fg) * u16::from(bd_a) + u16::from(bg) * (255 - u16::from(bd_a)))
                        / 255) as u8
                };
                (mix(bd_r, bg_r), mix(bd_g, bg_g), mix(bd_b, bg_b), bg_a)
            } else {
                (bg_r, bg_g, bg_b, bg_a)
            };
            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = a;
        }
    }

    // Render white text on a black offscreen DIB to extract exact antialias coverage.
    let mask_bmi = BITMAPINFO {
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
    let mut mask_bits: *mut std::ffi::c_void = std::ptr::null_mut();
    if let Ok(mask_bmp) = CreateDIBSection(None, &mask_bmi, DIB_RGB_COLORS, &mut mask_bits, None, 0)
    {
        if !mask_bits.is_null() {
            let hdc = CreateCompatibleDC(None);
            if !hdc.0.is_null() {
                let old_bmp = SelectObject(hdc, mask_bmp.into());
                let font_name: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
                let mut lf_name = [0u16; 32];
                for (i, ch) in font_name.iter().take(31).enumerate() {
                    lf_name[i] = *ch;
                }
                let hfont = CreateFontW(
                    -13,
                    0,
                    0,
                    0,
                    FW_MEDIUM.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    DEFAULT_PITCH.0 as u32 | FF_SWISS.0 as u32,
                    windows::core::PCWSTR(lf_name.as_ptr()),
                );
                let old_font = if !hfont.0.is_null() {
                    Some(SelectObject(hdc, hfont.into()))
                } else {
                    None
                };
                let _ = SetBkMode(hdc, TRANSPARENT);
                let _ = SetTextColor(hdc, COLORREF(0x00FF_FFFF));
                let mut rect = RECT {
                    left: 12,
                    top: 0,
                    right: width as i32 - 12,
                    bottom: height as i32,
                };
                let mut wide: Vec<u16> = snippet.encode_utf16().collect();
                let _ = DrawTextW(
                    hdc,
                    &mut wide,
                    &mut rect,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                let mask_slice = std::slice::from_raw_parts(
                    mask_bits.cast::<u8>(),
                    (width * height * 4) as usize,
                );
                for i in (0..bgra.len()).step_by(4) {
                    let cov = ((u16::from(mask_slice[i])
                        + u16::from(mask_slice[i + 1])
                        + u16::from(mask_slice[i + 2]))
                        / 3) as u8;
                    if cov > 0 {
                        let c = u16::from(cov);
                        let inv = 255 - c;
                        bgra[i] = ((u16::from(fg_b) * c + u16::from(bgra[i]) * inv) / 255) as u8;
                        bgra[i + 1] =
                            ((u16::from(fg_g) * c + u16::from(bgra[i + 1]) * inv) / 255) as u8;
                        bgra[i + 2] =
                            ((u16::from(fg_r) * c + u16::from(bgra[i + 2]) * inv) / 255) as u8;
                        bgra[i + 3] = bgra[i + 3].max(cov);
                    }
                }
                if let Some(prev) = old_font {
                    let _ = SelectObject(hdc, prev);
                }
                if !hfont.0.is_null() {
                    let _ = DeleteObject(hfont.into());
                }
                let _ = SelectObject(hdc, old_bmp);
                let _ = DeleteDC(hdc);
            }
        }
        let _ = DeleteObject(mask_bmp.into());
    }

    let hbmp = create_premultiplied_dib(width, height, &bgra, radius)?;
    Some((hbmp, width, height))
}

unsafe fn attach_drag_ghost_image(data_obj: &IDataObject, visual: DragVisualSpec) {
    let bitmap_info: Option<(HBITMAP, u32, u32)> = match visual {
        DragVisualSpec::ImagePng(png) => decode_png_bytes_to_bgra(&png).and_then(|(w, h, bgra)| {
            create_premultiplied_dib(w, h, &bgra, 6.0).map(|hbmp| (hbmp, w, h))
        }),
        DragVisualSpec::FileIcon(path) => {
            let exists = path.exists();
            let is_dir = path.is_dir();
            file_icon_png_with_metadata(&path.to_string_lossy(), exists, is_dir, None)
                .and_then(|png| decode_png_bytes_to_bgra(&png))
                .and_then(|(w, h, bgra)| {
                    create_premultiplied_dib(w, h, &bgra, 0.0).map(|hbmp| (hbmp, w, h))
                })
        }
        DragVisualSpec::TextSnippet(snippet) => build_text_drag_bitmap(&snippet),
    };
    let Some((hbmp, width, height)) = bitmap_info else {
        return;
    };
    let Ok(helper) =
        CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)
    else {
        let _ = DeleteObject(hbmp.into());
        return;
    };
    let shdi = SHDRAGIMAGE {
        sizeDragImage: SIZE {
            cx: width as i32,
            cy: height as i32,
        },
        ptOffset: POINT {
            x: (width / 2) as i32,
            y: (height / 2) as i32,
        },
        hbmpDragImage: hbmp,
        // `0xFFFF_FFFF` cannot match any 24-bit RGB pixel, letting per-pixel alpha govern transparency.
        crColorKey: COLORREF(0xFFFF_FFFF),
    };
    if helper.InitializeFromBitmap(&shdi, data_obj).is_err() {
        let _ = DeleteObject(hbmp.into());
    }
}

pub(crate) fn start_clipboard_drag(
    _webview: &tauri::Webview,
    item: DragItem,
    on_end: impl FnOnce() + Send + 'static,
    complete: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    if !primary_mouse_button_down() {
        return Err("cancelled".into());
    }
    let (format, payload, visual) = build_drag_payload(item)?;
    defer_on_main(move || {
        let outcome = unsafe {
            let ole_hr = OleInitialize(None);
            let should_uninit = ole_hr.is_ok();
            let data_obj: IDataObject = NamiDataObject {
                format,
                payload,
                extra_formats: Mutex::new(Vec::new()),
            }
            .into();
            if let Some(visual) = visual {
                attach_drag_ghost_image(&data_obj, visual);
            }
            let primary_button_mask = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
                MK_RBUTTON
            } else {
                MK_LBUTTON
            };
            let drop_source: IDropSource = NamiDropSource {
                primary_button_mask,
            }
            .into();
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
        let (fmt, bytes, visual) = build_drag_payload(DragItem::Text("hi".into())).unwrap();
        assert_eq!(fmt, CF_UNICODETEXT.0);
        assert_eq!(bytes, vec![b'h', 0, b'i', 0, 0, 0]);
        assert!(matches!(visual, Some(DragVisualSpec::TextSnippet(ref s)) if s == "hi"));

        let (fmt, bytes, visual) = build_drag_payload(DragItem::Files {
            paths: vec![PathBuf::from(r"C:\a.txt")],
            preview_image: None,
            preview_png: None,
        })
        .unwrap();
        assert_eq!(fmt, CF_HDROP.0);
        assert!(bytes.len() > std::mem::size_of::<DROPFILES>());
        // Double NUL terminator at end of UTF-16 path list.
        assert_eq!(&bytes[bytes.len() - 4..], &[0, 0, 0, 0]);
        assert!(matches!(visual, Some(DragVisualSpec::FileIcon(_))));
    }
}
