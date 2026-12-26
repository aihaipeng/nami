use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_FAIL, GENERIC_READ, HWND};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
    GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGRA, IWICBitmapDecoder,
    IWICBitmapFrameDecode, IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICBitmapTransformFlipHorizontal, WICBitmapTransformFlipVertical, WICBitmapTransformOptions,
    WICBitmapTransformRotate180, WICBitmapTransformRotate270, WICBitmapTransformRotate90,
    WICDecodeMetadataCacheOnLoad, WICRect,
};
use windows::Win32::System::Com::StructuredStorage::{
    IPropertyBag2, PropVariantClear, PROPBAG2, PROPVARIANT,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::System::Variant::{VARIANT, VT_I2, VT_I4, VT_UI1, VT_UI2, VT_UI4};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, SHCreateMemStream, FOS_FILEMUSTEXIST, SIGDN_FILESYSPATH,
};

use super::super::clipboard_common::{
    centered_square_crop, enlarged_decode_max_pixels, find_non_transparent_bounds,
    fit_preview_box_max_pixels, trimmed_corners_opaque,
};
use super::super::{
    DecodedEnlargedImage, DecodedWallpaperPair, DecodedWallpaperPreview, EncodedPreviewImage,
    EnlargedDecodeBudget, EnlargedImageData, LinkPreviewImageKind, NormalizedPreviewImage,
};

const MIN_COVER_PREVIEW_DIM: u32 = 32;
const MAX_COVER_ASPECT_RATIO: u32 = 12;

const WALLPAPER_BG_R: u32 = 0x18;
const WALLPAPER_BG_G: u32 = 0x1a;
const WALLPAPER_BG_B: u32 = 0x1f;
const MAX_ENCODED_IMAGE_BYTES: usize = nami::clipboard::MAX_IMAGE_BYTES;

static WALLPAPER_PICKER_OPEN: AtomicBool = AtomicBool::new(false);

fn wide_path_nul(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct ComMtaGuard {
    should_uninit: bool,
}

impl ComMtaGuard {
    fn enter() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn create_wic_factory() -> windows::core::Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn open_decoder_from_path(
    factory: &IWICImagingFactory,
    path: &Path,
) -> windows::core::Result<IWICBitmapDecoder> {
    let wide = wide_path_nul(path);
    unsafe {
        factory.CreateDecoderFromFilename(
            PCWSTR(wide.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )
    }
}

fn open_decoder_from_bytes(
    factory: &IWICImagingFactory,
    bytes: &[u8],
) -> windows::core::Result<IWICBitmapDecoder> {
    unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
    }
}

fn check_dimensions(width: u32, height: u32) -> Result<(), &'static str> {
    if width == 0 || height == 0 {
        return Err("clipboard_image_invalid");
    }
    if u64::from(width) * u64::from(height) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS {
        return Err("clipboard_image_limit");
    }
    Ok(())
}

/// Maps EXIF orientation tag (`1..=8`) to WIC's clockwise-rotate-then-flip transform flags.
pub(crate) fn exif_orientation_to_wic_transform(
    orientation: u16,
) -> Option<WICBitmapTransformOptions> {
    match orientation {
        2 => Some(WICBitmapTransformFlipHorizontal),
        3 => Some(WICBitmapTransformRotate180),
        4 => Some(WICBitmapTransformFlipVertical),
        5 => Some(WICBitmapTransformOptions(
            WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0,
        )),
        6 => Some(WICBitmapTransformRotate90),
        7 => Some(WICBitmapTransformOptions(
            WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0,
        )),
        8 => Some(WICBitmapTransformRotate270),
        _ => None,
    }
}

fn propvariant_to_u16(prop: &PROPVARIANT) -> Option<u16> {
    unsafe {
        let inner = &prop.Anonymous.Anonymous;
        match inner.vt {
            VT_UI2 => Some(inner.Anonymous.uiVal),
            VT_UI1 => Some(u16::from(inner.Anonymous.bVal)),
            VT_I2 => u16::try_from(inner.Anonymous.iVal).ok(),
            VT_UI4 => u16::try_from(inner.Anonymous.ulVal).ok(),
            VT_I4 => u16::try_from(inner.Anonymous.lVal).ok(),
            _ => None,
        }
    }
}

fn read_frame_exif_orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
        return 1;
    };
    for query in [
        w!("/app1/ifd/{ushort=274}"),
        w!("/ifd/{ushort=274}"),
        w!("System.Photo.Orientation"),
    ] {
        let mut prop = PROPVARIANT::default();
        if unsafe { reader.GetMetadataByName(query, &mut prop) }.is_ok() {
            let val = propvariant_to_u16(&prop);
            let _ = unsafe { PropVariantClear(&mut prop) };
            if let Some(o @ 1..=8) = val {
                return o;
            }
        }
    }
    1
}

/// Applies EXIF Orientation (`2..=8`) via `IWICBitmapFlipRotator` and returns the
/// properly oriented `IWICBitmapSource` together with its post-rotation `(width, height)`.
fn orient_frame(
    factory: &IWICImagingFactory,
    frame: &IWICBitmapFrameDecode,
) -> windows::core::Result<(IWICBitmapSource, u32, u32)> {
    let source: IWICBitmapSource = frame.cast()?;
    let orientation = read_frame_exif_orientation(frame);
    if let Some(transform) = exif_orientation_to_wic_transform(orientation) {
        let rotator = unsafe { factory.CreateBitmapFlipRotator() }?;
        unsafe { rotator.Initialize(&source, transform) }?;
        let rotated: IWICBitmapSource = rotator.cast()?;
        let (mut w, mut h) = (0u32, 0u32);
        unsafe { rotated.GetSize(&mut w, &mut h) }?;
        return Ok((rotated, w, h));
    }
    let (mut w, mut h) = (0u32, 0u32);
    unsafe { source.GetSize(&mut w, &mut h) }?;
    Ok((source, w, h))
}

fn scale_source_to(
    factory: &IWICImagingFactory,
    source: &IWICBitmapSource,
    target_w: u32,
    target_h: u32,
) -> windows::core::Result<IWICBitmapSource> {
    unsafe {
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(
            source,
            target_w.max(1),
            target_h.max(1),
            WICBitmapInterpolationModeFant,
        )?;
        scaler.cast()
    }
}

fn clip_source_to(
    factory: &IWICImagingFactory,
    source: &IWICBitmapSource,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> windows::core::Result<IWICBitmapSource> {
    unsafe {
        let clipper = factory.CreateBitmapClipper()?;
        let rect = WICRect {
            X: x,
            Y: y,
            Width: w.max(1),
            Height: h.max(1),
        };
        clipper.Initialize(source, &rect)?;
        clipper.cast()
    }
}

fn source_to_bgra(
    factory: &IWICImagingFactory,
    source: &IWICBitmapSource,
) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut width = 0u32;
        let mut height = 0u32;
        source.GetSize(&mut width, &mut height)?;
        if width == 0
            || height == 0
            || u64::from(width) * u64::from(height) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS
        {
            return Err(windows::core::Error::from_hresult(E_FAIL));
        }
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            source,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let stride = width
            .checked_mul(4)
            .ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))?;
        let total = (stride as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))?;
        let mut buf = vec![0u8; total];
        converter.CopyPixels(std::ptr::null(), stride, &mut buf)?;
        Ok((width, height, buf))
    }
}

fn encode_bitmap_source(
    factory: &IWICImagingFactory,
    source: &IWICBitmapSource,
    container_format: &windows::core::GUID,
    jpeg_quality: Option<f32>,
) -> windows::core::Result<Vec<u8>> {
    unsafe {
        let out_stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::from_thread)?;
        let encoder = factory.CreateEncoder(container_format, std::ptr::null())?;
        encoder.Initialize(&out_stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut props: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut frame, &mut props)?;
        let frame = frame.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))?;
        if let (Some(quality), Some(bag)) = (jpeg_quality, props.as_ref()) {
            let mut prop_name: Vec<u16> = "ImageQuality"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let option = PROPBAG2 {
                pstrName: PWSTR(prop_name.as_mut_ptr()),
                ..Default::default()
            };
            let value = VARIANT::from(quality.clamp(0.1, 1.0));
            let _ = bag.Write(1, &option, &value);
        }
        frame.Initialize(props.as_ref())?;
        frame.WriteSource(source, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;

        let mut stat = STATSTG::default();
        out_stream.Stat(&mut stat, STATFLAG_NONAME)?;
        let len = usize::try_from(stat.cbSize).unwrap_or(0);
        if len == 0 || len > MAX_ENCODED_IMAGE_BYTES {
            return Err(windows::core::Error::from_hresult(E_FAIL));
        }
        out_stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0u8; len];
        let mut read = 0u32;
        out_stream
            .Read(out.as_mut_ptr().cast(), len as u32, Some(&mut read))
            .ok()?;
        out.truncate(read as usize);
        Ok(out)
    }
}

fn encode_bgra_as_png(
    factory: &IWICImagingFactory,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> windows::core::Result<Vec<u8>> {
    let stride = width
        .checked_mul(4)
        .ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))?;
    let bitmap = unsafe {
        factory.CreateBitmapFromMemory(
            width,
            height,
            &GUID_WICPixelFormat32bppBGRA,
            stride,
            bgra,
        )?
    };
    let source: IWICBitmapSource = bitmap.cast()?;
    encode_bitmap_source(factory, &source, &GUID_ContainerFormatPng, None)
}

pub(super) fn encode_bgra_png_bytes(
    width: u32,
    height: u32,
    bgra: &[u8],
) -> Result<Vec<u8>, &'static str> {
    if width == 0 || height == 0 {
        return Err("clipboard_image_invalid");
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "clipboard_image_invalid")?;
    encode_bgra_as_png(&factory, width, height, bgra).map_err(|_| "clipboard_image_invalid")
}

/// Composites BGRA pixels onto a solid `#181a1f` matte into 24bpp BGR and encodes as JPEG
/// honoring `quality` (`0.1..=1.0`, default `0.85`).
fn encode_bgra_as_jpeg_quality(
    factory: &IWICImagingFactory,
    width: u32,
    height: u32,
    bgra: &[u8],
    quality: f32,
) -> windows::core::Result<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    let bgr_stride = (w * 3).next_multiple_of(4);
    let mut bgr = vec![0u8; bgr_stride * h];
    for y in 0..h {
        let src_row = &bgra[y * w * 4..(y + 1) * w * 4];
        let dst_row = &mut bgr[y * bgr_stride..y * bgr_stride + w * 3];
        for (x, px) in src_row.as_chunks::<4>().0.iter().enumerate() {
            let a = u32::from(px[3]);
            let (b, g, r) = if a == 255 {
                (px[0], px[1], px[2])
            } else if a == 0 {
                (
                    WALLPAPER_BG_B as u8,
                    WALLPAPER_BG_G as u8,
                    WALLPAPER_BG_R as u8,
                )
            } else {
                let inv = 255 - a;
                let blend = |fg: u8, bg: u32| ((u32::from(fg) * a + bg * inv + 127) / 255) as u8;
                (
                    blend(px[0], WALLPAPER_BG_B),
                    blend(px[1], WALLPAPER_BG_G),
                    blend(px[2], WALLPAPER_BG_R),
                )
            };
            let dst = x * 3;
            dst_row[dst] = b;
            dst_row[dst + 1] = g;
            dst_row[dst + 2] = r;
        }
    }
    let bitmap = unsafe {
        factory.CreateBitmapFromMemory(
            width,
            height,
            &GUID_WICPixelFormat24bppBGR,
            bgr_stride as u32,
            &bgr,
        )?
    };
    let source: IWICBitmapSource = bitmap.cast()?;
    encode_bitmap_source(factory, &source, &GUID_ContainerFormatJpeg, Some(quality))
}

fn encode_bgra_as_jpeg(
    factory: &IWICImagingFactory,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> windows::core::Result<Vec<u8>> {
    encode_bgra_as_jpeg_quality(factory, width, height, bgra, 0.85)
}

fn fit_dimensions(orig_w: u32, orig_h: u32, max_edge: u32) -> (u32, u32) {
    let longest = orig_w.max(orig_h);
    if longest <= max_edge || longest == 0 {
        return (orig_w.max(1), orig_h.max(1));
    }
    let scale = f64::from(max_edge) / f64::from(longest);
    let w = (f64::from(orig_w) * scale).round().max(1.0) as u32;
    let h = (f64::from(orig_h) * scale).round().max(1.0) as u32;
    (w.min(max_edge), h.min(max_edge))
}

fn is_fully_opaque(bgra: &[u8]) -> bool {
    bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 255)
}

/// Computes pre-decode max edge for square icon thumbnails so wide/tall panoramas retain
/// at least `side * 2` pixels on the short edge before centered cropping (matches macOS).
fn square_thumb_pre_max(orig_w: u32, orig_h: u32, side: u32) -> u32 {
    let short = orig_w.min(orig_h).max(1);
    let long = orig_w.max(orig_h);
    let target_short = side.saturating_mul(2).max(128);
    let scaled_long =
        ((f64::from(long) / f64::from(short)) * f64::from(target_short)).round() as u32;
    scaled_long.clamp(side.saturating_mul(4).max(256), 2048)
}

// ---------------------------------------------------------------------------
// Public Image Dimensions Fallback (for formats WIC supports beyond header probes)
// ---------------------------------------------------------------------------

pub(crate) fn wic_image_dimensions_from_path(path: &Path) -> Result<(u32, u32), String> {
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "clipboard_image_invalid".to_owned())?;
    let decoder =
        open_decoder_from_path(&factory, path).map_err(|_| "clipboard_image_invalid".to_owned())?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "clipboard_image_invalid".to_owned())?;
    let (_source, w, h) =
        orient_frame(&factory, &frame).map_err(|_| "clipboard_image_invalid".to_owned())?;
    check_dimensions(w, h).map_err(str::to_owned)?;
    Ok((w, h))
}

// ---------------------------------------------------------------------------
// Clipboard & Detail Thumbnails
// ---------------------------------------------------------------------------

pub fn clipboard_image_preview(bytes: &[u8], max_pixels: u32) -> Result<Vec<u8>, &'static str> {
    if bytes.is_empty() || max_pixels == 0 {
        return Err("clipboard_image_invalid");
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "clipboard_image_invalid")?;
    let decoder =
        open_decoder_from_bytes(&factory, bytes).map_err(|_| "clipboard_image_invalid")?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "clipboard_image_invalid")?;
    let (mut source, orig_w, orig_h) =
        orient_frame(&factory, &frame).map_err(|_| "clipboard_image_invalid")?;
    check_dimensions(orig_w, orig_h)?;

    let (target_w, target_h) = fit_dimensions(orig_w, orig_h, max_pixels);
    if target_w != orig_w || target_h != orig_h {
        source = scale_source_to(&factory, &source, target_w, target_h)
            .map_err(|_| "clipboard_image_invalid")?;
    }
    let (w, h, bgra) = source_to_bgra(&factory, &source).map_err(|_| "clipboard_image_invalid")?;
    encode_bgra_as_png(&factory, w, h, &bgra).map_err(|_| "clipboard_image_invalid")
}

pub fn clipboard_image_preview_from_path(
    path: &Path,
    max_pixels: u32,
) -> Result<Vec<u8>, &'static str> {
    if max_pixels == 0 {
        return Err("clipboard_image_invalid");
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "clipboard_image_invalid")?;
    let decoder = open_decoder_from_path(&factory, path).map_err(|_| "clipboard_image_invalid")?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "clipboard_image_invalid")?;
    let (mut source, orig_w, orig_h) =
        orient_frame(&factory, &frame).map_err(|_| "clipboard_image_invalid")?;
    check_dimensions(orig_w, orig_h)?;

    let (target_w, target_h) = fit_dimensions(orig_w, orig_h, max_pixels);
    if target_w != orig_w || target_h != orig_h {
        source = scale_source_to(&factory, &source, target_w, target_h)
            .map_err(|_| "clipboard_image_invalid")?;
    }
    let (w, h, bgra) = source_to_bgra(&factory, &source).map_err(|_| "clipboard_image_invalid")?;
    encode_bgra_as_png(&factory, w, h, &bgra).map_err(|_| "clipboard_image_invalid")
}

pub(super) fn decode_png_bytes_to_bgra(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().ok()?;
    let decoder = open_decoder_from_bytes(&factory, bytes).ok()?;
    let frame = unsafe { decoder.GetFrame(0) }.ok()?;
    let (source, orig_w, orig_h) = orient_frame(&factory, &frame).ok()?;
    check_dimensions(orig_w, orig_h).ok()?;
    source_to_bgra(&factory, &source).ok()
}

pub fn clipboard_image_preview_encoded_from_path(
    path: &Path,
    max_pixels: u32,
) -> Result<EncodedPreviewImage, &'static str> {
    if max_pixels == 0 {
        return Err("clipboard_image_invalid");
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "clipboard_image_invalid")?;
    let decoder = open_decoder_from_path(&factory, path).map_err(|_| "clipboard_image_invalid")?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "clipboard_image_invalid")?;
    let (mut source, orig_w, orig_h) =
        orient_frame(&factory, &frame).map_err(|_| "clipboard_image_invalid")?;
    check_dimensions(orig_w, orig_h)?;

    let (target_w, target_h) = fit_dimensions(orig_w, orig_h, max_pixels);
    if target_w != orig_w || target_h != orig_h {
        source = scale_source_to(&factory, &source, target_w, target_h)
            .map_err(|_| "clipboard_image_invalid")?;
    }
    let (w, h, bgra) = source_to_bgra(&factory, &source).map_err(|_| "clipboard_image_invalid")?;
    if is_fully_opaque(&bgra) {
        if let Ok(jpeg) = encode_bgra_as_jpeg(&factory, w, h, &bgra) {
            return Ok(EncodedPreviewImage {
                bytes: jpeg,
                mime: "image/jpeg",
            });
        }
    }
    let png = encode_bgra_as_png(&factory, w, h, &bgra).map_err(|_| "clipboard_image_invalid")?;
    Ok(EncodedPreviewImage {
        bytes: png,
        mime: "image/png",
    })
}

pub fn clipboard_square_icon_thumb_from_path(
    path: &Path,
    side: u32,
    trim_transparent: bool,
) -> Result<EncodedPreviewImage, &'static str> {
    if side == 0 {
        return Err("clipboard_image_invalid");
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "clipboard_image_invalid")?;
    let decoder = open_decoder_from_path(&factory, path).map_err(|_| "clipboard_image_invalid")?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "clipboard_image_invalid")?;
    let (mut source, orig_w, orig_h) =
        orient_frame(&factory, &frame).map_err(|_| "clipboard_image_invalid")?;
    check_dimensions(orig_w, orig_h)?;

    let pre_max = square_thumb_pre_max(orig_w, orig_h, side);
    if orig_w.max(orig_h) > pre_max {
        let (pw, ph) = fit_dimensions(orig_w, orig_h, pre_max);
        source =
            scale_source_to(&factory, &source, pw, ph).map_err(|_| "clipboard_image_invalid")?;
    }
    let (w, h, bgra) = source_to_bgra(&factory, &source).map_err(|_| "clipboard_image_invalid")?;
    let (crop_x, crop_y, crop_side, opaque_corners) = if trim_transparent {
        if let Some((bx, by, bw, bh)) = find_non_transparent_bounds(&bgra, w as usize, h as usize) {
            let (cx, cy, s) = centered_square_crop(bx, by, bw, bh);
            let opaque = trimmed_corners_opaque(&bgra, w as usize, cx, cy, s, s);
            (cx, cy, s, opaque)
        } else {
            let (cx, cy, s) = centered_square_crop(0, 0, w as usize, h as usize);
            (cx, cy, s, false)
        }
    } else {
        let (cx, cy, s) = centered_square_crop(0, 0, w as usize, h as usize);
        (cx, cy, s, is_fully_opaque(&bgra))
    };

    let bitmap = unsafe {
        factory
            .CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, w * 4, &bgra)
            .map_err(|_| "clipboard_image_invalid")?
    };
    let bitmap_source: IWICBitmapSource = bitmap.cast().map_err(|_| "clipboard_image_invalid")?;
    let clipped = clip_source_to(
        &factory,
        &bitmap_source,
        crop_x as i32,
        crop_y as i32,
        crop_side as i32,
        crop_side as i32,
    )
    .map_err(|_| "clipboard_image_invalid")?;
    let scaled =
        scale_source_to(&factory, &clipped, side, side).map_err(|_| "clipboard_image_invalid")?;
    let (out_w, out_h, out_bgra) =
        source_to_bgra(&factory, &scaled).map_err(|_| "clipboard_image_invalid")?;
    if opaque_corners && is_fully_opaque(&out_bgra) {
        if let Ok(jpeg) = encode_bgra_as_jpeg(&factory, out_w, out_h, &out_bgra) {
            return Ok(EncodedPreviewImage {
                bytes: jpeg,
                mime: "image/jpeg",
            });
        }
    }
    let png = encode_bgra_as_png(&factory, out_w, out_h, &out_bgra)
        .map_err(|_| "clipboard_image_invalid")?;
    Ok(EncodedPreviewImage {
        bytes: png,
        mime: "image/png",
    })
}

pub fn transcode_tiff_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    clipboard_image_preview(bytes, 16_384).ok()
}

/// Flattens BGRA alpha onto a solid white background so transparent PNGs with dark text
/// remain legible to WinRT `OcrEngine` (which ignores transparency when alpha mode is `Ignore`).
fn composite_bgra_on_white(bgra: &mut [u8]) {
    for px in bgra.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 255;
            px[1] = 255;
            px[2] = 255;
            px[3] = 255;
        } else {
            let inv = 255 - a;
            px[0] = ((u32::from(px[0]) * a + 255 * inv + 127) / 255) as u8;
            px[1] = ((u32::from(px[1]) * a + 255 * inv + 127) / 255) as u8;
            px[2] = ((u32::from(px[2]) * a + 255 * inv + 127) / 255) as u8;
            px[3] = 255;
        }
    }
}

fn decode_decoder_for_ocr(
    factory: &IWICImagingFactory,
    decoder: &IWICBitmapDecoder,
    max_pixels: u64,
    max_decoded_bytes: u64,
    max_engine_dim: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "ocr_invalid_image".to_owned())?;
    let (mut source, orig_w, orig_h) =
        orient_frame(factory, &frame).map_err(|_| "ocr_invalid_image".to_owned())?;
    crate::platform::ocr::validate_dimensions_with_limits(
        i64::from(orig_w),
        i64::from(orig_h),
        8,
        max_pixels,
        max_decoded_bytes,
    )?;

    let mut target_max_edge =
        crate::platform::ocr::compute_ocr_downsample_max_edge(i64::from(orig_w), i64::from(orig_h));
    if max_engine_dim > 0 && orig_w.max(orig_h) > max_engine_dim {
        target_max_edge = Some(match target_max_edge {
            Some(edge) => edge.min(max_engine_dim),
            None => max_engine_dim,
        });
    }
    if let Some(edge) = target_max_edge {
        let (tw, th) = fit_dimensions(orig_w, orig_h, edge);
        if tw != orig_w || th != orig_h {
            source = scale_source_to(factory, &source, tw, th)
                .map_err(|_| "ocr_invalid_image".to_owned())?;
        }
    }
    let (w, h, mut bgra) =
        source_to_bgra(factory, &source).map_err(|_| "ocr_invalid_image".to_owned())?;
    composite_bgra_on_white(&mut bgra);
    Ok((w, h, bgra))
}

pub(crate) fn decode_bytes_to_bgra_for_ocr(
    bytes: &[u8],
    max_pixels: u64,
    max_decoded_bytes: u64,
    max_engine_dim: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    if bytes.is_empty() {
        return Err("ocr_invalid_image".into());
    }
    if bytes.len() > crate::platform::ocr::MAX_ENCODED_BYTES {
        return Err("ocr_image_limit".into());
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "ocr_failed".to_owned())?;
    let decoder =
        open_decoder_from_bytes(&factory, bytes).map_err(|_| "ocr_invalid_image".to_owned())?;
    decode_decoder_for_ocr(
        &factory,
        &decoder,
        max_pixels,
        max_decoded_bytes,
        max_engine_dim,
    )
}

pub(crate) fn decode_path_to_bgra_for_ocr(
    path: &Path,
    max_pixels: u64,
    max_decoded_bytes: u64,
    max_engine_dim: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let meta = std::fs::metadata(path).map_err(|_| "ocr_invalid_image".to_owned())?;
    if !meta.is_file() || meta.len() == 0 {
        return Err("ocr_invalid_image".into());
    }
    if meta.len() > crate::platform::ocr::MAX_ENCODED_BYTES as u64 {
        return Err("ocr_image_limit".into());
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "ocr_failed".to_owned())?;
    let decoder =
        open_decoder_from_path(&factory, path).map_err(|_| "ocr_invalid_image".to_owned())?;
    decode_decoder_for_ocr(
        &factory,
        &decoder,
        max_pixels,
        max_decoded_bytes,
        max_engine_dim,
    )
}

// ---------------------------------------------------------------------------
// Custom Wallpaper Picker & Decoder
// ---------------------------------------------------------------------------

pub(crate) fn pick_wallpaper_open_path(
    parent: &tauri::Window,
    zh: bool,
    callback: impl FnOnce(Result<Option<PathBuf>, String>) + Send + 'static,
) -> Result<(), String> {
    if WALLPAPER_PICKER_OPEN.swap(true, Ordering::SeqCst) {
        callback(Ok(None));
        return Ok(());
    }
    let owner_raw = parent.hwnd().ok().map(|raw| raw.0 as isize).unwrap_or(0);
    let spawned = std::thread::Builder::new()
        .name("nami-pick-wallpaper".into())
        .spawn(move || {
            let result = pick_wallpaper_blocking(owner_raw, zh);
            WALLPAPER_PICKER_OPEN.store(false, Ordering::SeqCst);
            callback(result);
        });
    if spawned.is_err() {
        WALLPAPER_PICKER_OPEN.store(false, Ordering::SeqCst);
        return Err("wallpaper_dialog_failed".to_owned());
    }
    Ok(())
}

fn pick_wallpaper_blocking(owner_raw: isize, zh: bool) -> Result<Option<PathBuf>, String> {
    unsafe {
        let com_init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = com_init.is_ok();
        let result = (|| -> Result<Option<PathBuf>, String> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                    .map_err(|_| "wallpaper_dialog_failed".to_owned())?;
            let title = if zh {
                w!("选择背景图片")
            } else {
                w!("Choose Background Image")
            };
            let _ = dialog.SetTitle(title);
            let filter_name = if zh {
                w!("图片文件 (*.png;*.jpg;*.jpeg;*.webp;*.heic;*.avif)")
            } else {
                w!("Image Files (*.png;*.jpg;*.jpeg;*.webp;*.heic;*.avif)")
            };
            let filters = [COMDLG_FILTERSPEC {
                pszName: filter_name,
                pszSpec: w!("*.png;*.jpg;*.jpeg;*.webp;*.heic;*.heif;*.avif"),
            }];
            let _ = dialog.SetFileTypes(&filters);
            let _ = dialog.SetOptions(FOS_FILEMUSTEXIST);
            let owner = (owner_raw != 0).then_some(HWND(owner_raw as *mut c_void));
            if dialog.Show(owner).is_err() {
                return Ok(None);
            }
            let Ok(item) = dialog.GetResult() else {
                return Ok(None);
            };
            let Ok(pwstr) = item.GetDisplayName(SIGDN_FILESYSPATH) else {
                return Err("wallpaper_dialog_failed".into());
            };
            let path_str = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0.cast()));
            if path_str.is_empty() {
                Ok(None)
            } else {
                Ok(Some(PathBuf::from(path_str)))
            }
        })();
        if should_uninit {
            CoUninitialize();
        }
        result
    }
}

pub(crate) fn decode_wallpaper_preview(
    path: &Path,
    max_edge: u32,
    quality: f64,
) -> Result<DecodedWallpaperPreview, &'static str> {
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "wallpaper_decode_failed")?;
    let decoder = open_decoder_from_path(&factory, path).map_err(|_| "wallpaper_decode_failed")?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "wallpaper_decode_failed")?;
    let (mut source, orig_w, orig_h) =
        orient_frame(&factory, &frame).map_err(|_| "wallpaper_decode_failed")?;
    if orig_w == 0
        || orig_h == 0
        || u64::from(orig_w) * u64::from(orig_h) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS
    {
        return Err("wallpaper_decode_failed");
    }

    let (target_w, target_h) = fit_dimensions(orig_w, orig_h, max_edge.max(1));
    if target_w != orig_w || target_h != orig_h {
        source = scale_source_to(&factory, &source, target_w, target_h)
            .map_err(|_| "wallpaper_decode_failed")?;
    }
    let (w, h, bgra) = source_to_bgra(&factory, &source).map_err(|_| "wallpaper_decode_failed")?;
    let preview_jpeg = encode_bgra_as_jpeg_quality(&factory, w, h, &bgra, quality as f32)
        .map_err(|_| "wallpaper_decode_failed")?;
    Ok(DecodedWallpaperPreview {
        preview_jpeg,
        width: orig_w,
        height: orig_h,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_wallpaper_pair(
    path: &Path,
    crop_x: f64,
    crop_y: f64,
    crop_w: f64,
    crop_h: f64,
    full_w: u32,
    full_h: u32,
    thumb_w: u32,
    thumb_h: u32,
    full_quality: f64,
    thumb_quality: f64,
) -> Result<DecodedWallpaperPair, &'static str> {
    if full_w == 0 || full_h == 0 || thumb_w == 0 || thumb_h == 0 {
        return Err("wallpaper_decode_failed");
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "wallpaper_decode_failed")?;
    let decoder = open_decoder_from_path(&factory, path).map_err(|_| "wallpaper_decode_failed")?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "wallpaper_decode_failed")?;
    let (frame_source, orig_w, orig_h) =
        orient_frame(&factory, &frame).map_err(|_| "wallpaper_decode_failed")?;
    if orig_w == 0
        || orig_h == 0
        || u64::from(orig_w) * u64::from(orig_h) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS
    {
        return Err("wallpaper_decode_failed");
    }

    let rx = (crop_x.clamp(0.0, 1.0) * f64::from(orig_w)).round() as u32;
    let ry = (crop_y.clamp(0.0, 1.0) * f64::from(orig_h)).round() as u32;
    let rw = (crop_w.clamp(0.01, 1.0) * f64::from(orig_w))
        .round()
        .max(1.0) as u32;
    let rh = (crop_h.clamp(0.01, 1.0) * f64::from(orig_h))
        .round()
        .max(1.0) as u32;
    let rx = rx.min(orig_w.saturating_sub(1));
    let ry = ry.min(orig_h.saturating_sub(1));
    let rw = rw.min(orig_w - rx).max(1);
    let rh = rh.min(orig_h - ry).max(1);

    let cropped = clip_source_to(
        &factory,
        &frame_source,
        rx as i32,
        ry as i32,
        rw as i32,
        rh as i32,
    )
    .map_err(|_| "wallpaper_decode_failed")?;

    let full_scaled = scale_source_to(&factory, &cropped, full_w, full_h)
        .map_err(|_| "wallpaper_decode_failed")?;
    let (fw, fh, full_bgra) =
        source_to_bgra(&factory, &full_scaled).map_err(|_| "wallpaper_decode_failed")?;
    let full_jpeg = encode_bgra_as_jpeg_quality(&factory, fw, fh, &full_bgra, full_quality as f32)
        .map_err(|_| "wallpaper_decode_failed")?;

    // Cover-crop the full canvas down to the thumbnail aspect ratio (240x150).
    let full_aspect = f64::from(full_w) / f64::from(full_h);
    let thumb_aspect = f64::from(thumb_w) / f64::from(thumb_h);
    let (tc_x, tc_y, tc_w, tc_h) = if full_aspect > thumb_aspect {
        let target_w = (f64::from(full_h) * thumb_aspect).round().max(1.0) as u32;
        let clamped_w = target_w.min(full_w);
        ((full_w - clamped_w) / 2, 0, clamped_w, full_h)
    } else {
        let target_h = (f64::from(full_w) / thumb_aspect).round().max(1.0) as u32;
        let clamped_h = target_h.min(full_h);
        (0, (full_h - clamped_h) / 2, full_w, clamped_h)
    };
    let full_bitmap = unsafe {
        factory
            .CreateBitmapFromMemory(fw, fh, &GUID_WICPixelFormat32bppBGRA, fw * 4, &full_bgra)
            .map_err(|_| "wallpaper_decode_failed")?
    };
    let full_bitmap_src: IWICBitmapSource =
        full_bitmap.cast().map_err(|_| "wallpaper_decode_failed")?;
    let thumb_clipped = clip_source_to(
        &factory,
        &full_bitmap_src,
        tc_x as i32,
        tc_y as i32,
        tc_w as i32,
        tc_h as i32,
    )
    .map_err(|_| "wallpaper_decode_failed")?;
    let thumb_scaled = scale_source_to(&factory, &thumb_clipped, thumb_w, thumb_h)
        .map_err(|_| "wallpaper_decode_failed")?;
    let (tw, th, thumb_bgra) =
        source_to_bgra(&factory, &thumb_scaled).map_err(|_| "wallpaper_decode_failed")?;
    let thumb_jpeg =
        encode_bgra_as_jpeg_quality(&factory, tw, th, &thumb_bgra, thumb_quality as f32)
            .map_err(|_| "wallpaper_decode_failed")?;

    Ok(DecodedWallpaperPair {
        full_jpeg,
        thumb_jpeg,
        width: full_w,
        height: full_h,
    })
}

fn bgra_has_transparency(bgra: &[u8]) -> bool {
    bgra.as_chunks::<4>().0.iter().any(|px| px[3] < 250)
}

fn select_link_preview_frame(
    factory: &IWICImagingFactory,
    decoder: &IWICBitmapDecoder,
    max_w: u32,
    kind: LinkPreviewImageKind,
) -> Result<(IWICBitmapSource, u32, u32), &'static str> {
    let count = unsafe { decoder.GetFrameCount() }.map_err(|_| "clipboard_image_invalid")?;
    if count == 0 {
        return Err("clipboard_image_invalid");
    }
    match kind {
        LinkPreviewImageKind::Cover => {
            let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "clipboard_image_invalid")?;
            let (source, w, h) =
                orient_frame(factory, &frame).map_err(|_| "clipboard_image_invalid")?;
            if w < MIN_COVER_PREVIEW_DIM
                || h < MIN_COVER_PREVIEW_DIM
                || u64::from(w) * u64::from(h) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS
                || w.max(h) > w.min(h).saturating_mul(MAX_COVER_ASPECT_RATIO)
            {
                return Err("clipboard_image_limit");
            }
            Ok((source, w, h))
        }
        LinkPreviewImageKind::Favicon => {
            let mut best: Option<(u32, u32, u32, u32)> = None;
            for index in 0..count.min(32) {
                let Ok(frame) = (unsafe { decoder.GetFrame(index) }) else {
                    continue;
                };
                let Ok((_src, w, h)) = orient_frame(factory, &frame) else {
                    continue;
                };
                if w == 0
                    || h == 0
                    || u64::from(w) * u64::from(h) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS
                {
                    continue;
                }
                let dim = w.max(h);
                let is_better = match best {
                    None => true,
                    Some((_, _, _, best_dim)) => match (dim >= max_w, best_dim >= max_w) {
                        (true, false) => true,
                        (false, true) => false,
                        (true, true) => dim <= best_dim,
                        (false, false) => dim >= best_dim,
                    },
                };
                if is_better {
                    best = Some((index, w, h, dim));
                }
            }
            let (idx, _, _, _) = best.ok_or("clipboard_image_invalid")?;
            let frame = unsafe { decoder.GetFrame(idx) }.map_err(|_| "clipboard_image_invalid")?;
            orient_frame(factory, &frame).map_err(|_| "clipboard_image_invalid")
        }
    }
}

/// Centers a scaled BGRA image (`sw × sh`) inside a transparent square canvas (`side × side`).
fn contain_centered_bgra(src_bgra: &[u8], sw: u32, sh: u32, side: u32) -> Vec<u8> {
    let side_u = side as usize;
    let sw_u = sw as usize;
    let sh_u = sh as usize;
    let mut canvas = vec![0u8; side_u * side_u * 4];
    let ox = side_u.saturating_sub(sw_u) / 2;
    let oy = side_u.saturating_sub(sh_u) / 2;
    let copy_w = sw_u.min(side_u.saturating_sub(ox));
    let copy_h = sh_u.min(side_u.saturating_sub(oy));
    for y in 0..copy_h {
        let src_start = y * sw_u * 4;
        let dst_start = ((oy + y) * side_u + ox) * 4;
        canvas[dst_start..dst_start + copy_w * 4]
            .copy_from_slice(&src_bgra[src_start..src_start + copy_w * 4]);
    }
    canvas
}

pub fn normalize_link_preview_image(
    bytes: &[u8],
    max_w: u32,
    max_h: Option<u32>,
    kind: LinkPreviewImageKind,
) -> Result<NormalizedPreviewImage, &'static str> {
    if bytes.is_empty() || bytes.len() > MAX_ENCODED_IMAGE_BYTES || max_w == 0 {
        return Err("clipboard_image_invalid");
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "clipboard_image_invalid")?;
    let decoder =
        open_decoder_from_bytes(&factory, bytes).map_err(|_| "clipboard_image_invalid")?;
    let (source, orig_w, orig_h) = select_link_preview_frame(&factory, &decoder, max_w, kind)?;

    if matches!(kind, LinkPreviewImageKind::Favicon) {
        let probe_edge = max_w.saturating_mul(2).clamp(64, 192);
        let (pw, ph) = fit_dimensions(orig_w, orig_h, probe_edge);
        let probe_source = if pw != orig_w || ph != orig_h {
            scale_source_to(&factory, &source, pw, ph).map_err(|_| "clipboard_image_invalid")?
        } else {
            source
        };
        let (w, h, probe_bgra) =
            source_to_bgra(&factory, &probe_source).map_err(|_| "clipboard_image_invalid")?;
        let has_alpha = bgra_has_transparency(&probe_bgra);
        let (trim_x, trim_y, trim_w, trim_h) = if has_alpha {
            find_non_transparent_bounds(&probe_bgra, w as usize, h as usize)
                .unwrap_or((0, 0, w as usize, h as usize))
        } else {
            (0, 0, w as usize, h as usize)
        };
        let corners_opaque = !has_alpha
            || trimmed_corners_opaque(&probe_bgra, w as usize, trim_x, trim_y, trim_w, trim_h);
        let min_trim = trim_w.min(trim_h).max(1) as f64;
        let max_trim = trim_w.max(trim_h) as f64;
        let near_square = max_trim <= min_trim * 1.15;

        let out_bgra = if corners_opaque && near_square {
            let (crop_x, crop_y, side) = centered_square_crop(trim_x, trim_y, trim_w, trim_h);
            let cropped = if crop_x == 0 && crop_y == 0 && side == w as usize && side == h as usize
            {
                probe_source
            } else {
                clip_source_to(
                    &factory,
                    &probe_source,
                    crop_x as i32,
                    crop_y as i32,
                    side as i32,
                    side as i32,
                )
                .map_err(|_| "clipboard_image_invalid")?
            };
            let final_source = if side as u32 != max_w {
                scale_source_to(&factory, &cropped, max_w, max_w)
                    .map_err(|_| "clipboard_image_invalid")?
            } else {
                cropped
            };
            source_to_bgra(&factory, &final_source)
                .map_err(|_| "clipboard_image_invalid")?
                .2
        } else {
            // Preserve non-square / transparent logos via aspect-preserving contain centering
            // (matching macOS `contain_centered_rect`), never cropping off left/right letters.
            let trimmed =
                if trim_x == 0 && trim_y == 0 && trim_w == w as usize && trim_h == h as usize {
                    probe_source
                } else {
                    clip_source_to(
                        &factory,
                        &probe_source,
                        trim_x as i32,
                        trim_y as i32,
                        trim_w as i32,
                        trim_h as i32,
                    )
                    .map_err(|_| "clipboard_image_invalid")?
                };
            let (tw, th) = fit_dimensions(trim_w as u32, trim_h as u32, max_w);
            let scaled = if tw != trim_w as u32 || th != trim_h as u32 {
                scale_source_to(&factory, &trimmed, tw, th)
                    .map_err(|_| "clipboard_image_invalid")?
            } else {
                trimmed
            };
            let (sw, sh, scaled_bgra) =
                source_to_bgra(&factory, &scaled).map_err(|_| "clipboard_image_invalid")?;
            contain_centered_bgra(&scaled_bgra, sw, sh, max_w)
        };
        let encoded = if bgra_has_transparency(&out_bgra) {
            encode_bgra_as_png(&factory, max_w, max_w, &out_bgra)
                .map_err(|_| "clipboard_image_invalid")?
        } else {
            encode_bgra_as_jpeg(&factory, max_w, max_w, &out_bgra)
                .or_else(|_| encode_bgra_as_png(&factory, max_w, max_w, &out_bgra))
                .map_err(|_| "clipboard_image_invalid")?
        };
        return Ok(NormalizedPreviewImage {
            bytes: encoded,
            source_max_dim: orig_w.max(orig_h),
            width: max_w,
            height: max_w,
        });
    }

    let thumb_max = fit_preview_box_max_pixels(orig_w, orig_h, max_w, max_h);
    let (target_w, target_h) = fit_dimensions(orig_w, orig_h, thumb_max);
    let scaled = if target_w != orig_w || target_h != orig_h {
        scale_source_to(&factory, &source, target_w, target_h)
            .map_err(|_| "clipboard_image_invalid")?
    } else {
        source
    };
    let (out_w, out_h, out_bgra) =
        source_to_bgra(&factory, &scaled).map_err(|_| "clipboard_image_invalid")?;
    let encoded = if bgra_has_transparency(&out_bgra) {
        encode_bgra_as_png(&factory, out_w, out_h, &out_bgra)
            .map_err(|_| "clipboard_image_invalid")?
    } else {
        encode_bgra_as_jpeg(&factory, out_w, out_h, &out_bgra)
            .or_else(|_| encode_bgra_as_png(&factory, out_w, out_h, &out_bgra))
            .map_err(|_| "clipboard_image_invalid")?
    };
    Ok(NormalizedPreviewImage {
        bytes: encoded,
        source_max_dim: orig_w.max(orig_h),
        width: out_w,
        height: out_h,
    })
}

/// Decodes a custom wallpaper image at its native cropped dimensions (typically `1120×760`,
/// capped at 2048px longest edge) into opaque 32bpp BGRA for single-upload GPU
/// DirectComposition compositing (1:1 macOS `IOSurface` wallpaper texture equivalent).
pub(crate) fn decode_wallpaper_native_bgra(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    const MAX_WALLPAPER_TEXTURE_EDGE: u32 = 2048;
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().ok()?;
    let decoder = open_decoder_from_path(&factory, path).ok()?;
    let frame = unsafe { decoder.GetFrame(0) }.ok()?;
    let (mut source, src_w, src_h) = orient_frame(&factory, &frame).ok()?;
    check_dimensions(src_w, src_h).ok()?;
    if src_w.max(src_h) > MAX_WALLPAPER_TEXTURE_EDGE {
        let (tw, th) = fit_dimensions(src_w, src_h, MAX_WALLPAPER_TEXTURE_EDGE);
        source = scale_source_to(&factory, &source, tw, th).ok()?;
    }
    let (out_w, out_h, mut bgra) = source_to_bgra(&factory, &source).ok()?;
    // Force full opacity (A = 0xFF) so DWM composites the premultiplied wallpaper surface
    // cleanly behind transparent WebView2 with Win11 rounded corners.
    for px in bgra.as_chunks_mut::<4>().0 {
        px[3] = 0xFF;
    }
    Some((out_w, out_h, bgra))
}

pub(crate) fn decode_wallpaper_cover_bgra(
    path: &Path,
    target_w: u32,
    target_h: u32,
) -> Option<Vec<u8>> {
    if target_w == 0 || target_h == 0 || target_w > 4096 || target_h > 4096 {
        return None;
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().ok()?;
    let decoder = open_decoder_from_path(&factory, path).ok()?;
    let frame = unsafe { decoder.GetFrame(0) }.ok()?;
    let (source, src_w, src_h) = orient_frame(&factory, &frame).ok()?;
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let target_aspect = f64::from(target_w) / f64::from(target_h);
    let src_aspect = f64::from(src_w) / f64::from(src_h);
    let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > target_aspect {
        let cw = (f64::from(src_h) * target_aspect)
            .round()
            .clamp(1.0, f64::from(src_w)) as u32;
        ((src_w.saturating_sub(cw)) / 2, 0, cw, src_h)
    } else {
        let ch = (f64::from(src_w) / target_aspect)
            .round()
            .clamp(1.0, f64::from(src_h)) as u32;
        (0, (src_h.saturating_sub(ch)) / 2, src_w, ch)
    };
    let clipped = if crop_w < src_w || crop_h < src_h {
        let clipper = unsafe { factory.CreateBitmapClipper() }.ok()?;
        let rect = WICRect {
            X: crop_x as i32,
            Y: crop_y as i32,
            Width: crop_w as i32,
            Height: crop_h as i32,
        };
        unsafe { clipper.Initialize(&source, &rect) }.ok()?;
        clipper.cast().ok()?
    } else {
        source
    };
    let scaled = if crop_w != target_w || crop_h != target_h {
        scale_source_to(&factory, &clipped, target_w, target_h).ok()?
    } else {
        clipped
    };
    let (out_w, out_h, mut bgra) = source_to_bgra(&factory, &scaled).ok()?;
    if out_w != target_w || out_h != target_h {
        return None;
    }
    // Force full opacity (A = 0xFF) so DWM composites the wallpaper DIB cleanly
    // behind transparent WebView2 even with DwmExtendFrameIntoClientArea(-1).
    for px in bgra.as_chunks_mut::<4>().0 {
        px[3] = 0xFF;
    }
    Some(bgra)
}

pub fn enlarged_preview_decode_budget(
    host_window: Option<&tauri::Window>,
    max_edge: u32,
) -> EnlargedDecodeBudget {
    if let Some(window) = host_window {
        if let Ok(Some(monitor)) = window.current_monitor() {
            let work = monitor.work_area();
            let vw = ((f64::from(work.size.width) * 0.88).round() as u32).clamp(320, max_edge);
            let vh = ((f64::from(work.size.height) * 0.88).round() as u32).clamp(320, max_edge);
            return EnlargedDecodeBudget {
                max_edge,
                viewport_max_width: vw,
                viewport_max_height: vh,
            };
        }
    }
    EnlargedDecodeBudget::edge_only(max_edge)
}

fn decode_enlarged_from_decoder(
    factory: &IWICImagingFactory,
    decoder: &IWICBitmapDecoder,
    budget: EnlargedDecodeBudget,
) -> Result<DecodedEnlargedImage, &'static str> {
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|_| "clipboard_image_invalid")?;
    let (source, orig_w, orig_h) =
        orient_frame(factory, &frame).map_err(|_| "clipboard_image_invalid")?;
    check_dimensions(orig_w, orig_h)?;

    let max_pixels = enlarged_decode_max_pixels(orig_w, orig_h, budget);
    let (target_w, target_h) = fit_dimensions(orig_w, orig_h, max_pixels);
    let scaled = if target_w != orig_w || target_h != orig_h {
        scale_source_to(factory, &source, target_w, target_h)
            .map_err(|_| "clipboard_image_invalid")?
    } else {
        source
    };
    let (w, h, bgra) = source_to_bgra(factory, &scaled).map_err(|_| "clipboard_image_invalid")?;
    let has_transparency = bgra_has_transparency(&bgra);
    Ok(DecodedEnlargedImage {
        image: EnlargedImageData {
            bgra,
            width: w,
            height: h,
        },
        pixel_width: orig_w,
        pixel_height: orig_h,
        has_transparency,
    })
}

pub fn clipboard_image_enlarge_from_bytes(
    bytes: &[u8],
    budget: EnlargedDecodeBudget,
) -> Result<DecodedEnlargedImage, &'static str> {
    if bytes.is_empty() || bytes.len() > MAX_ENCODED_IMAGE_BYTES {
        return Err("clipboard_capture_limit");
    }
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "clipboard_image_invalid")?;
    let decoder =
        open_decoder_from_bytes(&factory, bytes).map_err(|_| "clipboard_image_invalid")?;
    decode_enlarged_from_decoder(&factory, &decoder, budget)
}

pub fn clipboard_image_enlarge_from_path(
    path: &Path,
    budget: EnlargedDecodeBudget,
) -> Result<DecodedEnlargedImage, &'static str> {
    let _com = ComMtaGuard::enter();
    let factory = create_wic_factory().map_err(|_| "clipboard_image_invalid")?;
    let decoder = open_decoder_from_path(&factory, path).map_err(|_| "clipboard_image_invalid")?;
    decode_enlarged_from_decoder(&factory, &decoder, budget)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_png_bytes(width: u32, height: u32, alpha: u8) -> Vec<u8> {
        let _com = ComMtaGuard::enter();
        let factory = create_wic_factory().expect("wic factory");
        let mut bgra = vec![0u8; (width * height * 4) as usize];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[0] = 200;
            px[1] = 120;
            px[2] = 60;
            px[3] = alpha;
        }
        encode_bgra_as_png(&factory, width, height, &bgra).expect("encode synthetic png")
    }

    #[test]
    fn exif_orientation_mapping_covers_all_standard_orientations() {
        assert_eq!(exif_orientation_to_wic_transform(1), None);
        assert_eq!(
            exif_orientation_to_wic_transform(2),
            Some(WICBitmapTransformFlipHorizontal)
        );
        assert_eq!(
            exif_orientation_to_wic_transform(3),
            Some(WICBitmapTransformRotate180)
        );
        assert_eq!(
            exif_orientation_to_wic_transform(4),
            Some(WICBitmapTransformFlipVertical)
        );
        assert_eq!(
            exif_orientation_to_wic_transform(5),
            Some(WICBitmapTransformOptions(
                WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0
            ))
        );
        assert_eq!(
            exif_orientation_to_wic_transform(6),
            Some(WICBitmapTransformRotate90)
        );
        assert_eq!(
            exif_orientation_to_wic_transform(7),
            Some(WICBitmapTransformOptions(
                WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0
            ))
        );
        assert_eq!(
            exif_orientation_to_wic_transform(8),
            Some(WICBitmapTransformRotate270)
        );
    }

    #[test]
    fn panorama_square_thumb_budget_preserves_short_edge_clarity() {
        assert!(square_thumb_pre_max(3000, 300, 64) >= 1200);
    }

    #[test]
    fn wic_preview_downscales_and_preserves_png_signature() {
        let png = synthetic_png_bytes(400, 200, 255);
        let scaled = clipboard_image_preview(&png, 100).expect("preview");
        assert!(scaled.starts_with(b"\x89PNG\r\n\x1a\n"));
        let dims = crate::platform::image_dimensions(&scaled).expect("dims");
        assert_eq!(dims, (100, 50));
    }

    #[test]
    fn wic_wallpaper_preview_and_pair_generate_valid_jpegs() {
        let dir = std::env::temp_dir().join(format!(
            "nami-win-wic-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.png");
        std::fs::write(&path, synthetic_png_bytes(600, 400, 255)).unwrap();

        let preview = decode_wallpaper_preview(&path, 300, 0.85).expect("wallpaper preview");
        assert!(preview.preview_jpeg.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert_eq!((preview.width, preview.height), (600, 400));

        let pair = decode_wallpaper_pair(&path, 0.1, 0.1, 0.8, 0.8, 112, 76, 24, 15, 0.84, 0.78)
            .expect("wallpaper pair");
        assert!(pair.full_jpeg.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert!(pair.thumb_jpeg.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert_eq!((pair.width, pair.height), (112, 76));

        let encoded = clipboard_image_preview_encoded_from_path(&path, 200).expect("encoded thumb");
        assert_eq!(encoded.mime, "image/jpeg");
        assert!(encoded.bytes.starts_with(&[0xFF, 0xD8, 0xFF]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_link_preview_image_handles_favicon_cover_transparency_and_beacon() {
        let opaque_cover = synthetic_png_bytes(800, 1600, 255);
        let norm = normalize_link_preview_image(
            &opaque_cover,
            960,
            Some(480),
            LinkPreviewImageKind::Cover,
        )
        .expect("portrait cover");
        assert_eq!((norm.width, norm.height), (240, 480));
        assert_eq!(norm.source_max_dim, 1600);
        assert!(norm.bytes.starts_with(&[0xFF, 0xD8, 0xFF]));

        let alpha_cover = synthetic_png_bytes(128, 128, 128);
        let norm_alpha =
            normalize_link_preview_image(&alpha_cover, 960, Some(480), LinkPreviewImageKind::Cover)
                .expect("transparent cover");
        assert!(norm_alpha.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        let beacon = synthetic_png_bytes(1, 1, 255);
        assert!(
            normalize_link_preview_image(&beacon, 960, Some(480), LinkPreviewImageKind::Cover,)
                .is_err()
        );

        let fav_src = synthetic_png_bytes(64, 64, 180);
        let fav =
            normalize_link_preview_image(&fav_src, 44, Some(44), LinkPreviewImageKind::Favicon)
                .expect("alpha favicon");
        assert_eq!((fav.width, fav.height), (44, 44));
        assert_eq!(fav.source_max_dim, 64);
        assert!(fav.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
