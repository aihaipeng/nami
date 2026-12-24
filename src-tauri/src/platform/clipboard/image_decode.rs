#[allow(unused_imports)]
use super::*;

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    pub(super) fn CGImageSourceCreateWithData(
        data: *const std::ffi::c_void,
        options: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    fn CGImageSourceCreateWithURL(
        url: *const std::ffi::c_void,
        options: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    pub(super) fn CGImageSourceGetCount(source: *const std::ffi::c_void) -> usize;
    pub(super) fn CGImageSourceCopyPropertiesAtIndex(
        source: *const std::ffi::c_void,
        index: usize,
        options: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    fn CGImageSourceCreateThumbnailAtIndex(
        source: *const std::ffi::c_void,
        index: usize,
        options: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    static kCGImageSourceCreateThumbnailFromImageAlways: *const AnyObject;
    static kCGImageSourceThumbnailMaxPixelSize: *const AnyObject;
    static kCGImageSourceCreateThumbnailWithTransform: *const AnyObject;
    static kCGImageSourceSubsampleFactor: *const AnyObject;
    static kCGImageSourceShouldCache: *const AnyObject;
    static kCGImageSourceShouldCacheImmediately: *const AnyObject;
    pub(super) static kCGImagePropertyPixelWidth: *const AnyObject;
    pub(super) static kCGImagePropertyPixelHeight: *const AnyObject;
    pub(super) static kCGImagePropertyDepth: *const AnyObject;
    pub(super) static kCGImagePropertyColorModel: *const AnyObject;
    static kCGImagePropertyOrientation: *const AnyObject;
    static kCGImagePropertyHasAlpha: *const AnyObject;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSImageCompressionFactor: *const AnyObject;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub(super) fn CFRelease(value: *const std::ffi::c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub(super) fn CGImageGetWidth(image: *const std::ffi::c_void) -> usize;
    pub(super) fn CGImageGetHeight(image: *const std::ffi::c_void) -> usize;
    fn CGImageGetAlphaInfo(image: *const std::ffi::c_void) -> u32;
    fn CGImageGetColorSpace(image: *const std::ffi::c_void) -> *const std::ffi::c_void;
    fn CGImageCreateWithImageInRect(
        image: *const std::ffi::c_void,
        rect: objc2_foundation::NSRect,
    ) -> *const std::ffi::c_void;
    pub(super) fn CGColorSpaceCreateDeviceRGB() -> *const std::ffi::c_void;
    pub(super) fn CGColorSpaceCreateWithName(name: *const AnyObject) -> *const std::ffi::c_void;
    fn CGColorSpaceIsWideGamutRGB(space: *const std::ffi::c_void) -> bool;
    pub(super) static kCGColorSpaceSRGB: *const AnyObject;
    static kCGColorSpaceDisplayP3: *const AnyObject;
    pub(super) fn CGBitmapContextCreate(
        data: *mut std::ffi::c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const std::ffi::c_void,
        bitmap_info: u32,
    ) -> *mut std::ffi::c_void;
    pub(super) fn CGBitmapContextCreateImage(
        context: *mut std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    pub(super) fn CGContextClearRect(
        context: *mut std::ffi::c_void,
        rect: objc2_foundation::NSRect,
    );
    fn CGContextSetBlendMode(context: *mut std::ffi::c_void, mode: i32);
    fn CGContextSetInterpolationQuality(context: *mut std::ffi::c_void, quality: i32);
    pub(super) fn CGContextDrawImage(
        context: *mut std::ffi::c_void,
        rect: objc2_foundation::NSRect,
        image: *const std::ffi::c_void,
    );
}

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceCreate(properties: *const std::ffi::c_void) -> *const std::ffi::c_void;
    fn IOSurfaceAlignProperty(property: *const AnyObject, value: usize) -> usize;
    fn IOSurfaceLock(buffer: *const std::ffi::c_void, options: u32, seed: *mut u32) -> i32;
    fn IOSurfaceUnlock(buffer: *const std::ffi::c_void, options: u32, seed: *mut u32) -> i32;
    fn IOSurfaceGetBaseAddress(buffer: *const std::ffi::c_void) -> *mut std::ffi::c_void;
    fn IOSurfaceGetBaseAddressOfPlane(
        buffer: *const std::ffi::c_void,
        plane_index: usize,
    ) -> *mut u8;
    fn IOSurfaceGetBytesPerRowOfPlane(buffer: *const std::ffi::c_void, plane_index: usize)
        -> usize;
    #[cfg(test)]
    pub(super) fn IOSurfaceGetAllocSize(buffer: *const std::ffi::c_void) -> usize;
    fn IOSurfaceSetValue(
        buffer: *const std::ffi::c_void,
        key: *const AnyObject,
        value: *const std::ffi::c_void,
    );
    static kIOSurfaceWidth: *const AnyObject;
    static kIOSurfaceHeight: *const AnyObject;
    static kIOSurfaceBytesPerElement: *const AnyObject;
    static kIOSurfaceBytesPerRow: *const AnyObject;
    static kIOSurfaceAllocSize: *const AnyObject;
    static kIOSurfacePixelFormat: *const AnyObject;
    static kIOSurfaceColorSpace: *const AnyObject;
    static kIOSurfacePlaneInfo: *const AnyObject;
    static kIOSurfacePlaneWidth: *const AnyObject;
    static kIOSurfacePlaneHeight: *const AnyObject;
    static kIOSurfacePlaneBytesPerRow: *const AnyObject;
    static kIOSurfacePlaneBytesPerElement: *const AnyObject;
    static kIOSurfacePlaneOffset: *const AnyObject;
    static kIOSurfacePlaneSize: *const AnyObject;
}

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
}

/// Ask macOS libmalloc to release empty large/small cache pages back to the OS.
pub fn release_allocator_memory() {
    unsafe {
        let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

pub(super) struct ImageHandle(pub(super) *const std::ffi::c_void);
impl ImageHandle {
    fn into_raw(self) -> *const std::ffi::c_void {
        let ptr = self.0;
        std::mem::forget(self);
        ptr
    }
}
impl Drop for ImageHandle {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

unsafe fn cg_image_has_transparency(image: *const std::ffi::c_void) -> bool {
    // kCGImageAlphaNone (0), kCGImageAlphaNoneSkipLast (5), kCGImageAlphaNoneSkipFirst (6)
    let alpha_info = CGImageGetAlphaInfo(image);
    if matches!(alpha_info, 0 | 5 | 6) {
        return false;
    }
    let width = CGImageGetWidth(image);
    let height = CGImageGetHeight(image);
    if width == 0 || height == 0 {
        return false;
    }
    let sample_w = width.min(128);
    let sample_h = height.min(128);
    let color_space = CGColorSpaceCreateDeviceRGB();
    if color_space.is_null() {
        return true;
    }
    let color_space = ImageHandle(color_space);
    let mut pixels = vec![0u8; sample_w * sample_h * 4];
    // kCGImageAlphaPremultipliedLast = 1
    let context = CGBitmapContextCreate(
        pixels.as_mut_ptr().cast(),
        sample_w,
        sample_h,
        8,
        sample_w * 4,
        color_space.0,
        1,
    );
    if context.is_null() {
        return true;
    }
    let context = ImageHandle(context.cast());
    let rect = objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(0.0, 0.0),
        objc2_foundation::NSSize::new(sample_w as f64, sample_h as f64),
    );
    CGContextDrawImage(context.0.cast_mut(), rect, image);
    pixels.as_chunks::<4>().0.iter().any(|px| px[3] < 250)
}

unsafe fn encode_cg_image(
    image: *const std::ffi::c_void,
    file_type: usize,
    properties: &AnyObject,
) -> Result<Vec<u8>, &'static str> {
    let bitmap: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
    let bitmap: Option<Retained<AnyObject>> = msg_send![bitmap, initWithCGImage: image];
    let bitmap = bitmap.ok_or("clipboard_image_invalid")?;
    let encoded: Option<Retained<AnyObject>> =
        msg_send![&*bitmap, representationUsingType: file_type, properties: properties];
    let encoded = encoded.ok_or("clipboard_image_invalid")?;
    let length: usize = msg_send![&*encoded, length];
    let pointer: *const u8 = msg_send![&*encoded, bytes];
    if length == 0 || pointer.is_null() {
        return Err("clipboard_image_invalid");
    }
    Ok(std::slice::from_raw_parts(pointer, length).to_vec())
}

pub(super) unsafe fn encode_cg_image_png(
    image: *const std::ffi::c_void,
) -> Result<Vec<u8>, &'static str> {
    let properties: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
    // NSBitmapImageFileTypePNG = 4
    encode_cg_image(image, 4usize, &properties)
}

pub(super) unsafe fn encode_cg_image_jpeg(
    image: *const std::ffi::c_void,
    quality: f64,
) -> Result<Vec<u8>, &'static str> {
    let properties: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
    let factor: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithDouble: quality];
    let _: () = msg_send![&*properties, setObject: &*factor, forKey: NSImageCompressionFactor];
    // NSBitmapImageFileTypeJPEG = 3
    encode_cg_image(image, 3usize, &properties)
}

unsafe fn image_source_frame_dimensions_and_alpha(
    source: *const std::ffi::c_void,
    index: usize,
) -> Option<(u32, u32, bool)> {
    let props_ptr = CGImageSourceCopyPropertiesAtIndex(source, index, std::ptr::null());
    if props_ptr.is_null() {
        return None;
    }
    let props = ImageHandle(props_ptr);
    let dict = props.0.cast::<AnyObject>();
    let read_i64 = |key: *const AnyObject| -> Option<i64> {
        let value: Option<Retained<AnyObject>> = msg_send![dict, objectForKey: key];
        value.map(|num| {
            let v: isize = msg_send![&*num, integerValue];
            v as i64
        })
    };
    let width = read_i64(kCGImagePropertyPixelWidth)?;
    let height = read_i64(kCGImagePropertyPixelHeight)?;
    if width <= 0 || height <= 0 {
        return None;
    }
    let orientation = read_i64(kCGImagePropertyOrientation).unwrap_or(1);
    let has_alpha = {
        let value: Option<Retained<AnyObject>> =
            msg_send![dict, objectForKey: kCGImagePropertyHasAlpha];
        value.is_some_and(|num| {
            let v: bool = msg_send![&*num, boolValue];
            v
        })
    };
    let w = u32::try_from(width).ok()?;
    let h = u32::try_from(height).ok()?;
    let (w, h) = if (5..=8).contains(&orientation) {
        (h, w)
    } else {
        (w, h)
    };
    Some((w, h, has_alpha))
}

unsafe fn image_source_frame_dimensions(
    source: *const std::ffi::c_void,
    index: usize,
) -> Option<(u32, u32)> {
    image_source_frame_dimensions_and_alpha(source, index).map(|(w, h, _)| (w, h))
}

unsafe fn ensure_image_source_frame_within_limit(
    source: *const std::ffi::c_void,
    index: usize,
) -> Result<(u32, u32, bool), &'static str> {
    let (w, h, has_alpha) =
        image_source_frame_dimensions_and_alpha(source, index).ok_or("clipboard_image_invalid")?;
    if u64::from(w) * u64::from(h) > nami::clipboard::MAX_LOCAL_IMAGE_PIXELS {
        return Err("clipboard_image_limit");
    }
    Ok((w, h, has_alpha))
}

pub(super) unsafe fn create_thumbnail_cg_image_at_index(
    source: *const std::ffi::c_void,
    index: usize,
    max_pixels: u32,
) -> Result<ImageHandle, &'static str> {
    if source.is_null() {
        return Err("clipboard_image_invalid");
    }
    let (orig_w, orig_h, _) = ensure_image_source_frame_within_limit(source, index)?;
    let options: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
    let yes: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: true];
    let no: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: false];
    let maximum: Retained<AnyObject> =
        msg_send![class!(NSNumber), numberWithUnsignedInt: max_pixels];
    let _: () = msg_send![&*options, setObject: &*yes, forKey: kCGImageSourceCreateThumbnailFromImageAlways];
    let _: () =
        msg_send![&*options, setObject: &*yes, forKey: kCGImageSourceCreateThumbnailWithTransform];
    let _: () =
        msg_send![&*options, setObject: &*maximum, forKey: kCGImageSourceThumbnailMaxPixelSize];
    if let Some(factor) = image_subsample_factor(orig_w, orig_h, max_pixels) {
        let subsample: Retained<AnyObject> =
            msg_send![class!(NSNumber), numberWithUnsignedInt: factor];
        let _: () =
            msg_send![&*options, setObject: &*subsample, forKey: kCGImageSourceSubsampleFactor];
    }
    let _: () = msg_send![&*options, setObject: &*no, forKey: kCGImageSourceShouldCache];
    let _: () = msg_send![&*options, setObject: &*no, forKey: kCGImageSourceShouldCacheImmediately];
    let image =
        CGImageSourceCreateThumbnailAtIndex(source, index, (&*options as *const AnyObject).cast());
    if image.is_null() {
        return Err("clipboard_image_invalid");
    }
    Ok(ImageHandle(image))
}

pub(super) unsafe fn create_thumbnail_cg_image(
    source: *const std::ffi::c_void,
    max_pixels: u32,
) -> Result<ImageHandle, &'static str> {
    if source.is_null() {
        return Err("clipboard_image_invalid");
    }
    let source = ImageHandle(source);
    create_thumbnail_cg_image_at_index(source.0, 0, max_pixels)
}

const PREVIEW_THUMB_JPEG_QUALITY: f64 = 0.82;

unsafe fn render_thumbnail_from_source(
    source: *const std::ffi::c_void,
    max_pixels: u32,
) -> Result<Vec<u8>, &'static str> {
    let image = create_thumbnail_cg_image(source, max_pixels)?;
    encode_cg_image_png(image.0)
}

unsafe fn encode_cg_image_preview(
    image: *const std::ffi::c_void,
    has_transparency: bool,
) -> Result<crate::platform::EncodedPreviewImage, &'static str> {
    if !has_transparency {
        if let Ok(bytes) = encode_cg_image_jpeg(image, PREVIEW_THUMB_JPEG_QUALITY) {
            return Ok(crate::platform::EncodedPreviewImage {
                bytes,
                mime: "image/jpeg",
            });
        }
    }
    let bytes = encode_cg_image_png(image)?;
    Ok(crate::platform::EncodedPreviewImage {
        bytes,
        mime: "image/png",
    })
}

unsafe fn render_thumbnail_encoded_from_source(
    source: *const std::ffi::c_void,
    max_pixels: u32,
) -> Result<crate::platform::EncodedPreviewImage, &'static str> {
    let image = create_thumbnail_cg_image(source, max_pixels)?;
    encode_cg_image_preview(image.0, cg_image_has_transparency(image.0))
}

const IO_SURFACE_PIXEL_FORMAT_32BGRA: u32 = 0x4247_5241; // 'BGRA'
pub(super) const CG_BITMAP_BGRA_PREMULTIPLIED_LITTLE: u32 = 0x2000 | 2; // kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst

unsafe fn rasterize_cg_image_to_io_surface(
    image: *const std::ffi::c_void,
    width: usize,
    height: usize,
) -> Option<ImageHandle> {
    if image.is_null() || width == 0 || height == 0 {
        return None;
    }
    let bytes_per_element = 4usize;
    let raw_row = width.checked_mul(bytes_per_element)?;
    let bytes_per_row = IOSurfaceAlignProperty(kIOSurfaceBytesPerRow, raw_row);
    let raw_alloc = bytes_per_row.checked_mul(height)?;
    let alloc_size = IOSurfaceAlignProperty(kIOSurfaceAllocSize, raw_alloc);
    if bytes_per_row == 0 || alloc_size == 0 {
        return None;
    }

    let props: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
    let w_num: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithUnsignedLong: width];
    let h_num: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithUnsignedLong: height];
    let bpe_num: Retained<AnyObject> =
        msg_send![class!(NSNumber), numberWithUnsignedLong: bytes_per_element];
    let bpr_num: Retained<AnyObject> =
        msg_send![class!(NSNumber), numberWithUnsignedLong: bytes_per_row];
    let alloc_num: Retained<AnyObject> =
        msg_send![class!(NSNumber), numberWithUnsignedLong: alloc_size];
    let fmt_num: Retained<AnyObject> =
        msg_send![class!(NSNumber), numberWithUnsignedInt: IO_SURFACE_PIXEL_FORMAT_32BGRA];
    let _: () = msg_send![&*props, setObject: &*w_num, forKey: kIOSurfaceWidth];
    let _: () = msg_send![&*props, setObject: &*h_num, forKey: kIOSurfaceHeight];
    let _: () = msg_send![&*props, setObject: &*bpe_num, forKey: kIOSurfaceBytesPerElement];
    let _: () = msg_send![&*props, setObject: &*bpr_num, forKey: kIOSurfaceBytesPerRow];
    let _: () = msg_send![&*props, setObject: &*alloc_num, forKey: kIOSurfaceAllocSize];
    let _: () = msg_send![&*props, setObject: &*fmt_num, forKey: kIOSurfacePixelFormat];

    let surface_ptr = IOSurfaceCreate((&*props as *const AnyObject).cast());
    if surface_ptr.is_null() {
        return None;
    }
    let surface = ImageHandle(surface_ptr);

    let src_cs = CGImageGetColorSpace(image);
    let wide_gamut = !src_cs.is_null() && CGColorSpaceIsWideGamutRGB(src_cs);
    let cs_name = if wide_gamut {
        kCGColorSpaceDisplayP3
    } else {
        kCGColorSpaceSRGB
    };
    IOSurfaceSetValue(surface.0, kIOSurfaceColorSpace, cs_name.cast());

    let named_cs = CGColorSpaceCreateWithName(cs_name);
    let draw_cs = if !named_cs.is_null() {
        ImageHandle(named_cs)
    } else {
        let fallback_cs = CGColorSpaceCreateDeviceRGB();
        if fallback_cs.is_null() {
            return None;
        }
        ImageHandle(fallback_cs)
    };

    if IOSurfaceLock(surface.0, 0, std::ptr::null_mut()) != 0 {
        return None;
    }
    let base = IOSurfaceGetBaseAddress(surface.0);
    let drew = if base.is_null() {
        false
    } else {
        let ctx_ptr = CGBitmapContextCreate(
            base,
            width,
            height,
            8,
            bytes_per_row,
            draw_cs.0,
            CG_BITMAP_BGRA_PREMULTIPLIED_LITTLE,
        );
        if ctx_ptr.is_null() {
            false
        } else {
            let ctx = ImageHandle(ctx_ptr.cast());
            let rect = objc2_foundation::NSRect::new(
                objc2_foundation::NSPoint::new(0.0, 0.0),
                objc2_foundation::NSSize::new(width as f64, height as f64),
            );
            CGContextClearRect(ctx.0.cast_mut(), rect);
            CGContextDrawImage(ctx.0.cast_mut(), rect, image);
            drop(ctx);
            true
        }
    };
    let _ = IOSurfaceUnlock(surface.0, 0, std::ptr::null_mut());
    drew.then_some(surface)
}

unsafe fn render_enlarged_from_source(
    source: *const std::ffi::c_void,
    max_pixels: u32,
) -> Result<crate::platform::DecodedEnlargedImage, &'static str> {
    let image = create_thumbnail_cg_image(source, max_pixels)?;
    let pixel_width = u32::try_from(CGImageGetWidth(image.0)).unwrap_or(0);
    let pixel_height = u32::try_from(CGImageGetHeight(image.0)).unwrap_or(0);
    if pixel_width == 0 || pixel_height == 0 {
        return Err("clipboard_image_invalid");
    }
    let has_transparency = cg_image_has_transparency(image.0);
    // Rasterize directly into a purgeable IOSurface so CALayer never hands a CGImageRef to
    // CoreGraphics::get_cache.image_cache (which permanently pins ~41.5 MB SM=COW blocks).
    // Falls back to CGImageRef only if IOSurfaceCreate is unavailable (e.g. sandboxed tests).
    let enlarged = match rasterize_cg_image_to_io_surface(
        image.0,
        pixel_width as usize,
        pixel_height as usize,
    ) {
        Some(surface) => {
            drop(image);
            crate::platform::EnlargedImageData::from_owned_io_surface(surface.into_raw())
        }
        None => crate::platform::EnlargedImageData::from_owned_cg_image(image.into_raw()),
    };
    Ok(crate::platform::DecodedEnlargedImage {
        image: enlarged,
        pixel_width,
        pixel_height,
        has_transparency,
    })
}

pub(super) fn with_image_source_from_bytes<T>(
    bytes: &[u8],
    render: impl FnOnce(*const std::ffi::c_void) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let result = objc2::rc::autoreleasepool(|_| unsafe {
        // Zero-copy view into `bytes`; `source` and `data` drop strictly before returning.
        let data: Retained<AnyObject> = msg_send![
            class!(NSData),
            dataWithBytesNoCopy: bytes.as_ptr() as *mut std::ffi::c_void,
            length: bytes.len(),
            freeWhenDone: false
        ];
        let source_options: Retained<AnyObject> =
            msg_send![class!(NSMutableDictionary), dictionary];
        let no: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: false];
        let _: () = msg_send![&*source_options, setObject: &*no, forKey: kCGImageSourceShouldCache];
        let source = CGImageSourceCreateWithData(
            (&*data as *const AnyObject).cast(),
            (&*source_options as *const AnyObject).cast(),
        );
        let outcome = render(source);
        drop(data);
        outcome
    });
    release_allocator_memory();
    result
}

pub fn clipboard_image_preview(bytes: &[u8], max_pixels: u32) -> Result<Vec<u8>, &'static str> {
    if bytes.is_empty() || bytes.len() > LIMIT {
        return Err("clipboard_capture_limit");
    }
    with_image_source_from_bytes(bytes, |source| unsafe {
        render_thumbnail_from_source(source, max_pixels)
    })
}

fn with_image_source_from_path<T>(
    path: &std::path::Path,
    render: impl FnOnce(*const std::ffi::c_void) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let Some(path_str) = path.to_str() else {
        return Err("clipboard_image_invalid");
    };
    let result = objc2::rc::autoreleasepool(|_| unsafe {
        let ns_path = NSString::from_str(path_str);
        let url: Option<Retained<AnyObject>> =
            msg_send![class!(NSURL), fileURLWithPath: &*ns_path, isDirectory: false];
        let url = url.ok_or("clipboard_image_invalid")?;
        let source_options: Retained<AnyObject> =
            msg_send![class!(NSMutableDictionary), dictionary];
        let no: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: false];
        let _: () = msg_send![&*source_options, setObject: &*no, forKey: kCGImageSourceShouldCache];
        let source = CGImageSourceCreateWithURL(
            (&*url as *const AnyObject).cast(),
            (&*source_options as *const AnyObject).cast(),
        );
        render(source)
    });
    release_allocator_memory();
    result
}

const SQUARE_ICON_OPAQUE_PROBE_CAP: u32 = 512;
const SQUARE_ICON_ALPHA_PROBE_CAP: u32 = 192;

unsafe fn render_normalized_favicon_from_frame(
    source: *const std::ffi::c_void,
    frame_index: usize,
    orig_w: u32,
    orig_h: u32,
    size: u32,
) -> Result<crate::platform::NormalizedPreviewImage, &'static str> {
    let declared_alpha = image_source_frame_dimensions_and_alpha(source, frame_index)
        .is_none_or(|(_, _, alpha)| alpha);
    let probe_max = if declared_alpha {
        let desired_short = size.saturating_mul(2).clamp(64, 96);
        square_icon_probe_max_pixels(orig_w, orig_h, desired_short, SQUARE_ICON_ALPHA_PROBE_CAP)
    } else {
        square_icon_probe_max_pixels(orig_w, orig_h, size, SQUARE_ICON_OPAQUE_PROBE_CAP)
    };
    let thumb = create_thumbnail_cg_image_at_index(source, frame_index, probe_max)?;
    let w = CGImageGetWidth(thumb.0);
    let h = CGImageGetHeight(thumb.0);
    if w == 0 || h == 0 {
        return Err("clipboard_image_invalid");
    }

    let alpha_info = CGImageGetAlphaInfo(thumb.0);
    let may_have_alpha = !matches!(alpha_info, 0 | 5 | 6);
    let out_size = size as usize;
    // Fast path: already exact target square with no alpha channel — encode directly without
    // allocating a bitmap context or re-rasterizing.
    if !may_have_alpha && w == out_size && h == out_size {
        let encoded = encode_cg_image_preview(thumb.0, false)?;
        return Ok(crate::platform::NormalizedPreviewImage {
            bytes: encoded.bytes,
            source_max_dim: orig_w.max(orig_h),
            width: size,
            height: size,
        });
    }

    let color_space = CGColorSpaceCreateDeviceRGB();
    if color_space.is_null() {
        return Err("clipboard_image_invalid");
    }
    let color_space = ImageHandle(color_space);

    let ((trim_x, trim_y, trim_w, trim_h), corners_opaque) = if may_have_alpha {
        let mut probe_pixels = vec![0u8; w * h * 4];
        match create_rgba_bitmap_context(&mut probe_pixels, w, h, color_space.0) {
            Some(probe_ctx) => {
                let rect = objc2_foundation::NSRect::new(
                    objc2_foundation::NSPoint::new(0.0, 0.0),
                    objc2_foundation::NSSize::new(w as f64, h as f64),
                );
                CGContextDrawImage(probe_ctx.0.cast_mut(), rect, thumb.0);
                let bounds =
                    find_non_transparent_bounds(&probe_pixels, w, h).unwrap_or((0, 0, w, h));
                let opaque = trimmed_corners_opaque(
                    &probe_pixels,
                    w,
                    bounds.0,
                    bounds.1,
                    bounds.2,
                    bounds.3,
                );
                (bounds, opaque)
            }
            None => ((0, 0, w, h), false),
        }
    } else {
        ((0, 0, w, h), true)
    };

    let near_square = trim_w.max(trim_h) * 10 <= trim_w.min(trim_h).max(1) * 11;
    let (crop_x, crop_y, crop_w, crop_h, draw_x, draw_y, draw_w, draw_h) =
        if corners_opaque && near_square {
            let (cx, cy, side) = centered_square_crop(trim_x, trim_y, trim_w, trim_h);
            (cx, cy, side, side, 0, 0, out_size, out_size)
        } else {
            let (dx, dy, dw, dh) = contain_centered_rect(trim_w, trim_h, out_size);
            (trim_x, trim_y, trim_w, trim_h, dx, dy, dw, dh)
        };

    let cropped_holder = if crop_x == 0 && crop_y == 0 && crop_w == w && crop_h == h {
        None
    } else {
        let crop_rect = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(crop_x as f64, crop_y as f64),
            objc2_foundation::NSSize::new(crop_w as f64, crop_h as f64),
        );
        let cropped = CGImageCreateWithImageInRect(thumb.0, crop_rect);
        (!cropped.is_null()).then(|| ImageHandle(cropped))
    };
    let draw_source = cropped_holder.as_ref().map_or(thumb.0, |h| h.0);

    let mut out_pixels = vec![0u8; out_size * out_size * 4];
    let out_ctx = create_rgba_bitmap_context(&mut out_pixels, out_size, out_size, color_space.0)
        .ok_or("clipboard_image_invalid")?;
    // kCGInterpolationHigh = 3
    CGContextSetInterpolationQuality(out_ctx.0.cast_mut(), 3);
    let out_rect = objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(draw_x as f64, draw_y as f64),
        objc2_foundation::NSSize::new(draw_w as f64, draw_h as f64),
    );
    CGContextDrawImage(out_ctx.0.cast_mut(), out_rect, draw_source);

    let out_has_transparency = out_pixels.as_chunks::<4>().0.iter().any(|px| px[3] < 250);
    let out_image = CGBitmapContextCreateImage(out_ctx.0.cast_mut());
    if out_image.is_null() {
        return Err("clipboard_image_invalid");
    }
    let out_image = ImageHandle(out_image);
    let encoded = encode_cg_image_preview(out_image.0, out_has_transparency)?;
    Ok(crate::platform::NormalizedPreviewImage {
        bytes: encoded.bytes,
        source_max_dim: orig_w.max(orig_h),
        width: size,
        height: size,
    })
}

pub(super) unsafe fn create_rgba_bitmap_context(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    color_space: *const std::ffi::c_void,
) -> Option<ImageHandle> {
    // kCGImageAlphaPremultipliedLast = 1
    let ctx = CGBitmapContextCreate(
        pixels.as_mut_ptr().cast(),
        width,
        height,
        8,
        width * 4,
        color_space,
        1,
    );
    (!ctx.is_null()).then(|| ImageHandle(ctx.cast()))
}

unsafe fn render_square_icon_thumb_from_source(
    source_ptr: *const std::ffi::c_void,
    size: u32,
    trim_transparent: bool,
) -> Result<crate::platform::EncodedPreviewImage, &'static str> {
    if source_ptr.is_null() || size == 0 {
        return Err("clipboard_image_invalid");
    }
    let source = ImageHandle(source_ptr);
    let (orig_w, orig_h, declared_alpha) = ensure_image_source_frame_within_limit(source.0, 0)?;

    let probe_max = if trim_transparent && declared_alpha {
        let desired_short = size.saturating_mul(2).clamp(64, 96);
        square_icon_probe_max_pixels(orig_w, orig_h, desired_short, SQUARE_ICON_ALPHA_PROBE_CAP)
    } else {
        square_icon_probe_max_pixels(orig_w, orig_h, size, SQUARE_ICON_OPAQUE_PROBE_CAP)
    };
    let thumb = create_thumbnail_cg_image_at_index(source.0, 0, probe_max)?;
    let w = CGImageGetWidth(thumb.0);
    let h = CGImageGetHeight(thumb.0);
    if w == 0 || h == 0 {
        return Err("clipboard_image_invalid");
    }

    let color_space = CGColorSpaceCreateDeviceRGB();
    if color_space.is_null() {
        return Err("clipboard_image_invalid");
    }
    let color_space = ImageHandle(color_space);

    let alpha_info = CGImageGetAlphaInfo(thumb.0);
    let may_have_alpha = !matches!(alpha_info, 0 | 5 | 6);

    let (trim_x, trim_y, trim_w, trim_h) = if trim_transparent && may_have_alpha {
        let mut probe_pixels = vec![0u8; w * h * 4];
        match create_rgba_bitmap_context(&mut probe_pixels, w, h, color_space.0) {
            Some(probe_ctx) => {
                let rect = objc2_foundation::NSRect::new(
                    objc2_foundation::NSPoint::new(0.0, 0.0),
                    objc2_foundation::NSSize::new(w as f64, h as f64),
                );
                CGContextDrawImage(probe_ctx.0.cast_mut(), rect, thumb.0);
                find_non_transparent_bounds(&probe_pixels, w, h).unwrap_or((0, 0, w, h))
            }
            None => (0, 0, w, h),
        }
    } else {
        (0, 0, w, h)
    };

    let (crop_x, crop_y, side) = centered_square_crop(trim_x, trim_y, trim_w, trim_h);
    let cropped_holder = if crop_x == 0 && crop_y == 0 && side == w && side == h {
        None
    } else {
        let crop_rect = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(crop_x as f64, crop_y as f64),
            objc2_foundation::NSSize::new(side as f64, side as f64),
        );
        let cropped = CGImageCreateWithImageInRect(thumb.0, crop_rect);
        (!cropped.is_null()).then(|| ImageHandle(cropped))
    };
    let draw_source = cropped_holder.as_ref().map_or(thumb.0, |h| h.0);

    let out_size = size as usize;
    let mut out_pixels = vec![0u8; out_size * out_size * 4];
    let out_ctx = create_rgba_bitmap_context(&mut out_pixels, out_size, out_size, color_space.0)
        .ok_or("clipboard_image_invalid")?;
    // kCGInterpolationHigh = 3
    CGContextSetInterpolationQuality(out_ctx.0.cast_mut(), 3);
    let out_rect = objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(0.0, 0.0),
        objc2_foundation::NSSize::new(out_size as f64, out_size as f64),
    );
    CGContextDrawImage(out_ctx.0.cast_mut(), out_rect, draw_source);

    let out_has_transparency =
        may_have_alpha && out_pixels.as_chunks::<4>().0.iter().any(|px| px[3] < 250);
    let out_image = CGBitmapContextCreateImage(out_ctx.0.cast_mut());
    if out_image.is_null() {
        return Err("clipboard_image_invalid");
    }
    let out_image = ImageHandle(out_image);

    encode_cg_image_preview(out_image.0, out_has_transparency)
}

/// Generate a crisp square cover thumbnail (e.g. 44×44 for 2× 22pt row icons) directly from a
/// validated disk image path without ever decoding the full original bitmap into heap memory.
/// Optionally trims outer transparent padding on alpha-bearing images before center cover crop.
pub fn clipboard_square_icon_thumb_from_path(
    path: &std::path::Path,
    size: u32,
    trim_transparent: bool,
) -> Result<crate::platform::EncodedPreviewImage, &'static str> {
    with_image_source_from_path(path, |source| unsafe {
        render_square_icon_thumb_from_source(source, size, trim_transparent)
    })
}

/// Generate a compact thumbnail directly from a validated disk image path without loading
/// the whole file into a Rust heap buffer. Encodes opaque images as JPEG (q=82) and preserves
/// alpha-bearing images as PNG.
pub fn clipboard_image_preview_encoded_from_path(
    path: &std::path::Path,
    max_pixels: u32,
) -> Result<crate::platform::EncodedPreviewImage, &'static str> {
    with_image_source_from_path(path, |source| unsafe {
        render_thumbnail_encoded_from_source(source, max_pixels)
    })
}

/// Generate a thumbnail directly from a validated disk image path without loading the whole file
/// into a Rust heap buffer.
pub fn clipboard_image_preview_from_path(
    path: &std::path::Path,
    max_pixels: u32,
) -> Result<Vec<u8>, &'static str> {
    with_image_source_from_path(path, |source| unsafe {
        render_thumbnail_from_source(source, max_pixels)
    })
}

const MAX_DECODED_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
const MIN_COVER_PREVIEW_DIM: u32 = 32;
const MAX_COVER_ASPECT_RATIO: u32 = 12;
const LINK_COVER_JPEG_QUALITY: f64 = 0.82;

unsafe fn select_link_preview_frame(
    source: *const std::ffi::c_void,
    count: usize,
    max_w: u32,
    kind: crate::platform::LinkPreviewImageKind,
) -> Result<(usize, u32, u32), &'static str> {
    match kind {
        crate::platform::LinkPreviewImageKind::Cover => {
            let (w, h) =
                image_source_frame_dimensions(source, 0).ok_or("clipboard_image_invalid")?;
            if w < MIN_COVER_PREVIEW_DIM
                || h < MIN_COVER_PREVIEW_DIM
                || u64::from(w) * u64::from(h) > MAX_DECODED_IMAGE_PIXELS
                || w.max(h) > w.min(h).saturating_mul(MAX_COVER_ASPECT_RATIO)
            {
                return Err("clipboard_image_limit");
            }
            Ok((0, w, h))
        }
        crate::platform::LinkPreviewImageKind::Favicon => {
            let mut best: Option<(usize, u32, u32, u32)> = None;
            for index in 0..count.min(32) {
                let Some((w, h)) = image_source_frame_dimensions(source, index) else {
                    continue;
                };
                if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_DECODED_IMAGE_PIXELS {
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
            let (idx, w, h, _) = best.ok_or("clipboard_image_invalid")?;
            Ok((idx, w, h))
        }
    }
}

pub fn normalize_link_preview_image(
    bytes: &[u8],
    max_w: u32,
    max_h: Option<u32>,
    kind: crate::platform::LinkPreviewImageKind,
) -> Result<crate::platform::NormalizedPreviewImage, &'static str> {
    if bytes.is_empty() || bytes.len() > LIMIT || max_w == 0 {
        return Err("clipboard_image_invalid");
    }
    let result = objc2::rc::autoreleasepool(|_| unsafe {
        // Zero-copy view into `bytes`; `source` and all CGImage handles are released strictly
        // before `data` drops at the end of this autoreleasepool.
        let data: Retained<AnyObject> = msg_send![
            class!(NSData),
            dataWithBytesNoCopy: bytes.as_ptr() as *mut std::ffi::c_void,
            length: bytes.len(),
            freeWhenDone: false
        ];
        let source_options: Retained<AnyObject> =
            msg_send![class!(NSMutableDictionary), dictionary];
        let no: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: false];
        let _: () = msg_send![&*source_options, setObject: &*no, forKey: kCGImageSourceShouldCache];
        let source_ptr = CGImageSourceCreateWithData(
            (&*data as *const AnyObject).cast(),
            (&*source_options as *const AnyObject).cast(),
        );
        if source_ptr.is_null() {
            return Err("clipboard_image_invalid");
        }
        let source = ImageHandle(source_ptr);
        let count = CGImageSourceGetCount(source.0);
        if count == 0 {
            return Err("clipboard_image_invalid");
        }

        let (frame_index, orig_w, orig_h) =
            select_link_preview_frame(source.0, count, max_w, kind)?;
        if matches!(kind, crate::platform::LinkPreviewImageKind::Favicon) {
            return render_normalized_favicon_from_frame(
                source.0,
                frame_index,
                orig_w,
                orig_h,
                max_w,
            );
        }
        let thumb_max = fit_preview_box_max_pixels(orig_w, orig_h, max_w, max_h);
        let image = create_thumbnail_cg_image_at_index(source.0, frame_index, thumb_max)?;
        let out_w = u32::try_from(CGImageGetWidth(image.0)).unwrap_or(0);
        let out_h = u32::try_from(CGImageGetHeight(image.0)).unwrap_or(0);
        if out_w == 0 || out_h == 0 {
            return Err("clipboard_image_invalid");
        }
        let encoded = if cg_image_has_transparency(image.0) {
            encode_cg_image_png(image.0)?
        } else {
            encode_cg_image_jpeg(image.0, LINK_COVER_JPEG_QUALITY)
                .or_else(|_| encode_cg_image_png(image.0))?
        };
        Ok(crate::platform::NormalizedPreviewImage {
            bytes: encoded,
            source_max_dim: orig_w.max(orig_h),
            width: out_w,
            height: out_h,
        })
    });
    release_allocator_memory();
    result
}

pub fn clipboard_image_enlarge_from_bytes(
    bytes: &[u8],
    budget: crate::platform::EnlargedDecodeBudget,
) -> Result<crate::platform::DecodedEnlargedImage, &'static str> {
    if bytes.is_empty() || bytes.len() > LIMIT {
        return Err("clipboard_capture_limit");
    }
    let (w, h) = crate::platform::image_dimensions(bytes).map_err(|_| "clipboard_image_invalid")?;
    if u64::from(w) * u64::from(h) > MAX_DECODED_IMAGE_PIXELS {
        return Err("clipboard_image_limit");
    }
    let effective_max_pixels = enlarged_decode_max_pixels(w, h, budget);
    with_image_source_from_bytes(bytes, |source| unsafe {
        render_enlarged_from_source(source, effective_max_pixels)
    })
}

pub fn clipboard_image_enlarge_from_path(
    path: &std::path::Path,
    budget: crate::platform::EnlargedDecodeBudget,
) -> Result<crate::platform::DecodedEnlargedImage, &'static str> {
    if path.to_str().is_none() {
        return Err("clipboard_image_invalid");
    }
    with_image_source_from_path(path, |source| unsafe {
        if source.is_null() {
            return Err("clipboard_image_invalid");
        }
        let (w, h) = image_source_frame_dimensions(source, 0).ok_or("clipboard_image_invalid")?;
        if u64::from(w) * u64::from(h) > MAX_DECODED_IMAGE_PIXELS {
            return Err("clipboard_image_limit");
        }
        let effective_max_pixels = enlarged_decode_max_pixels(w, h, budget);
        render_enlarged_from_source(source, effective_max_pixels)
    })
}

pub(super) unsafe fn create_wallpaper_color_space() -> Result<ImageHandle, &'static str> {
    let srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    if !srgb.is_null() {
        return Ok(ImageHandle(srgb));
    }
    let fallback = CGColorSpaceCreateDeviceRGB();
    if fallback.is_null() {
        return Err("wallpaper_decode_failed");
    }
    Ok(ImageHandle(fallback))
}

unsafe fn render_cover_rgba_buffer(
    source: *const std::ffi::c_void,
    target_w: usize,
    target_h: usize,
) -> Result<Vec<u8>, &'static str> {
    let max_read_edge = (target_w.max(target_h) as u32).saturating_mul(2);
    let src_img = create_thumbnail_cg_image_at_index(source, 0, max_read_edge)
        .map_err(|_| "wallpaper_decode_failed")?;
    let src_w = CGImageGetWidth(src_img.0);
    let src_h = CGImageGetHeight(src_img.0);
    if src_w == 0 || src_h == 0 || target_w == 0 || target_h == 0 {
        return Err("wallpaper_decode_failed");
    }
    let byte_len = target_w
        .checked_mul(target_h)
        .and_then(|v| v.checked_mul(4))
        .ok_or("wallpaper_decode_failed")?;
    // kCGImageAlphaNone (0), kCGImageAlphaNoneSkipLast (5), kCGImageAlphaNoneSkipFirst (6)
    let is_opaque = matches!(CGImageGetAlphaInfo(src_img.0), 0 | 5 | 6);
    let mut pixels = vec![0u8; byte_len];
    if !is_opaque {
        // Fill with neutral dark matte (#181A1F) so transparent pixels never turn jagged black.
        for px in pixels.as_chunks_mut::<4>().0 {
            *px = [0x18, 0x1A, 0x1F, 0xFF];
        }
    }
    let space = create_wallpaper_color_space()?;
    let ctx = create_rgba_bitmap_context(&mut pixels, target_w, target_h, space.0)
        .ok_or("wallpaper_decode_failed")?;
    if is_opaque {
        // kCGBlendModeCopy = 17: opaque cover draw overwrites every destination pixel without blending.
        CGContextSetBlendMode(ctx.0.cast_mut(), 17);
    }
    CGContextSetInterpolationQuality(ctx.0.cast_mut(), 3);
    let (draw_x, draw_y, draw_w, draw_h) =
        compute_cover_draw_rect(src_w as f64, src_h as f64, target_w as f64, target_h as f64);
    let draw_rect = objc2_foundation::NSRect::new(
        objc2_foundation::NSPoint::new(draw_x, draw_y),
        objc2_foundation::NSSize::new(draw_w, draw_h),
    );
    CGContextDrawImage(ctx.0.cast_mut(), draw_rect, src_img.0);
    Ok(pixels)
}

#[cfg(test)]
pub(super) unsafe fn encode_rgba_as_jpeg(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    quality: f64,
) -> Result<Vec<u8>, &'static str> {
    let space = create_wallpaper_color_space()?;
    let ctx = create_rgba_bitmap_context(pixels, width, height, space.0)
        .ok_or("wallpaper_decode_failed")?;
    let cg_img = CGBitmapContextCreateImage(ctx.0.cast_mut());
    if cg_img.is_null() {
        return Err("wallpaper_decode_failed");
    }
    let cg_img = ImageHandle(cg_img);
    encode_cg_image_jpeg(cg_img.0, quality).map_err(|_| "wallpaper_decode_failed")
}

pub(crate) fn decode_wallpaper_preview(
    path: &std::path::Path,
    max_edge: u32,
    quality: f64,
) -> Result<crate::platform::DecodedWallpaperPreview, &'static str> {
    if path.to_str().is_none() {
        return Err("wallpaper_unsupported_format");
    }
    let result = with_image_source_from_path(path, |source| unsafe {
        let _ = ensure_image_source_frame_within_limit(source, 0).map_err(|err| {
            if err == "clipboard_image_limit" {
                "wallpaper_too_large"
            } else {
                "wallpaper_decode_failed"
            }
        })?;
        let img = create_thumbnail_cg_image_at_index(source, 0, max_edge.max(2))
            .map_err(|_| "wallpaper_decode_failed")?;
        let w = CGImageGetWidth(img.0);
        let h = CGImageGetHeight(img.0);
        if w == 0 || h == 0 {
            return Err("wallpaper_decode_failed");
        }
        let byte_len = w
            .checked_mul(h)
            .and_then(|v| v.checked_mul(4))
            .ok_or("wallpaper_decode_failed")?;
        let mut pixels = vec![0u8; byte_len];
        for px in pixels.as_chunks_mut::<4>().0 {
            *px = [0x18, 0x1A, 0x1F, 0xFF];
        }
        let space = create_wallpaper_color_space()?;
        let ctx = create_rgba_bitmap_context(&mut pixels, w, h, space.0)
            .ok_or("wallpaper_decode_failed")?;
        CGContextSetInterpolationQuality(ctx.0.cast_mut(), 3);
        let rect = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(0.0, 0.0),
            objc2_foundation::NSSize::new(w as f64, h as f64),
        );
        CGContextDrawImage(ctx.0.cast_mut(), rect, img.0);
        let cg_img = CGBitmapContextCreateImage(ctx.0.cast_mut());
        if cg_img.is_null() {
            return Err("wallpaper_decode_failed");
        }
        let cg_img = ImageHandle(cg_img);
        let preview_jpeg =
            encode_cg_image_jpeg(cg_img.0, quality).map_err(|_| "wallpaper_decode_failed")?;
        Ok(crate::platform::DecodedWallpaperPreview {
            preview_jpeg,
            width: w as u32,
            height: h as u32,
        })
    });
    release_allocator_memory();
    result
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_wallpaper_pair(
    path: &std::path::Path,
    crop_x: f64,
    crop_y: f64,
    crop_w: f64,
    crop_h: f64,
    target_width: u32,
    target_height: u32,
    thumb_width: u32,
    thumb_height: u32,
    full_quality: f64,
    thumb_quality: f64,
) -> Result<crate::platform::DecodedWallpaperPair, &'static str> {
    if path.to_str().is_none() {
        return Err("wallpaper_unsupported_format");
    }
    let result = with_image_source_from_path(path, |source| unsafe {
        let (orig_w, orig_h, _) =
            ensure_image_source_frame_within_limit(source, 0).map_err(|err| {
                if err == "clipboard_image_limit" {
                    "wallpaper_too_large"
                } else {
                    "wallpaper_decode_failed"
                }
            })?;
        let full_w = (target_width & !1).max(2) as usize;
        let full_h = (target_height & !1).max(2) as usize;
        let max_read_edge = compute_crop_read_edge(orig_w, orig_h, crop_w, crop_h, full_w, full_h);
        let src_img = create_thumbnail_cg_image_at_index(source, 0, max_read_edge)
            .map_err(|_| "wallpaper_decode_failed")?;
        if CGImageGetWidth(src_img.0) == 0 || CGImageGetHeight(src_img.0) == 0 {
            return Err("wallpaper_decode_failed");
        }

        let space = create_wallpaper_color_space()?;
        let full_byte_len = full_w
            .checked_mul(full_h)
            .and_then(|v| v.checked_mul(4))
            .ok_or("wallpaper_decode_failed")?;
        let mut full_rgba = vec![0u8; full_byte_len];
        for px in full_rgba.as_chunks_mut::<4>().0 {
            *px = [0x18, 0x1A, 0x1F, 0xFF];
        }
        let full_ctx = create_rgba_bitmap_context(&mut full_rgba, full_w, full_h, space.0)
            .ok_or("wallpaper_decode_failed")?;
        CGContextSetInterpolationQuality(full_ctx.0.cast_mut(), 3);
        let (draw_x, draw_y, draw_w, draw_h) =
            compute_crop_draw_rect(crop_x, crop_y, crop_w, crop_h, full_w as f64, full_h as f64);
        let draw_rect = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(draw_x, draw_y),
            objc2_foundation::NSSize::new(draw_w, draw_h),
        );
        CGContextDrawImage(full_ctx.0.cast_mut(), draw_rect, src_img.0);
        let full_cg = CGBitmapContextCreateImage(full_ctx.0.cast_mut());
        if full_cg.is_null() {
            return Err("wallpaper_decode_failed");
        }
        let full_cg = ImageHandle(full_cg);
        let full_jpeg =
            encode_cg_image_jpeg(full_cg.0, full_quality).map_err(|_| "wallpaper_decode_failed")?;

        let tw = (thumb_width & !1).max(2) as usize;
        let th = (thumb_height & !1).max(2) as usize;
        let thumb_byte_len = tw
            .checked_mul(th)
            .and_then(|v| v.checked_mul(4))
            .ok_or("wallpaper_decode_failed")?;
        let mut thumb_rgba = vec![0u8; thumb_byte_len];
        for px in thumb_rgba.as_chunks_mut::<4>().0 {
            *px = [0x18, 0x1A, 0x1F, 0xFF];
        }
        let thumb_ctx = create_rgba_bitmap_context(&mut thumb_rgba, tw, th, space.0)
            .ok_or("wallpaper_decode_failed")?;
        CGContextSetInterpolationQuality(thumb_ctx.0.cast_mut(), 3);
        let (tdx, tdy, tdw, tdh) =
            compute_cover_draw_rect(full_w as f64, full_h as f64, tw as f64, th as f64);
        let thumb_rect = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(tdx, tdy),
            objc2_foundation::NSSize::new(tdw, tdh),
        );
        CGContextDrawImage(thumb_ctx.0.cast_mut(), thumb_rect, full_cg.0);
        let thumb_cg = CGBitmapContextCreateImage(thumb_ctx.0.cast_mut());
        if thumb_cg.is_null() {
            return Err("wallpaper_decode_failed");
        }
        let thumb_cg = ImageHandle(thumb_cg);
        let thumb_jpeg = encode_cg_image_jpeg(thumb_cg.0, thumb_quality)
            .map_err(|_| "wallpaper_decode_failed")?;

        Ok(crate::platform::DecodedWallpaperPair {
            full_jpeg,
            thumb_jpeg,
            width: full_w as u32,
            height: full_h as u32,
        })
    });
    release_allocator_memory();
    result
}

/// Decodes and center-crops a wallpaper into a zero-copy `420f` (NV12 YCbCr 4:2:0 full-range)
/// `IOSurfaceRef` (~1.22 MB for 1120x760), returning a `+1` retained handle owned by the caller.
pub(crate) fn decode_wallpaper_iosurface(
    path: &std::path::Path,
    target_width: u32,
    target_height: u32,
) -> Option<*const std::ffi::c_void> {
    path.to_str()?;
    let w = (target_width & !1).max(2) as usize;
    let h = (target_height & !1).max(2) as usize;
    let surface_ptr = with_image_source_from_path(path, |source| unsafe {
        let rgba = render_cover_rgba_buffer(source, w, h)?;
        let y_stride = (w + 15) & !15;
        let uv_stride = (w + 15) & !15;
        let y_size = y_stride * h;
        let uv_size = uv_stride * (h / 2);

        let y_plane: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
        let uv_plane: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
        let num = |v: usize| -> Retained<AnyObject> {
            msg_send![class!(NSNumber), numberWithUnsignedLong: v]
        };
        let _: () = msg_send![&*y_plane, setObject: &*num(w), forKey: kIOSurfacePlaneWidth];
        let _: () = msg_send![&*y_plane, setObject: &*num(h), forKey: kIOSurfacePlaneHeight];
        let _: () =
            msg_send![&*y_plane, setObject: &*num(y_stride), forKey: kIOSurfacePlaneBytesPerRow];
        let _: () =
            msg_send![&*y_plane, setObject: &*num(1), forKey: kIOSurfacePlaneBytesPerElement];
        let _: () = msg_send![&*y_plane, setObject: &*num(0), forKey: kIOSurfacePlaneOffset];
        let _: () = msg_send![&*y_plane, setObject: &*num(y_size), forKey: kIOSurfacePlaneSize];

        let _: () = msg_send![&*uv_plane, setObject: &*num(w / 2), forKey: kIOSurfacePlaneWidth];
        let _: () = msg_send![&*uv_plane, setObject: &*num(h / 2), forKey: kIOSurfacePlaneHeight];
        let _: () =
            msg_send![&*uv_plane, setObject: &*num(uv_stride), forKey: kIOSurfacePlaneBytesPerRow];
        let _: () =
            msg_send![&*uv_plane, setObject: &*num(2), forKey: kIOSurfacePlaneBytesPerElement];
        let _: () = msg_send![&*uv_plane, setObject: &*num(y_size), forKey: kIOSurfacePlaneOffset];
        let _: () = msg_send![&*uv_plane, setObject: &*num(uv_size), forKey: kIOSurfacePlaneSize];

        let planes: Retained<AnyObject> =
            msg_send![class!(NSMutableArray), arrayWithCapacity: 2usize];
        let _: () = msg_send![&*planes, addObject: &*y_plane];
        let _: () = msg_send![&*planes, addObject: &*uv_plane];

        // '420f' = kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
        let fmt_420f: Retained<AnyObject> =
            msg_send![class!(NSNumber), numberWithUnsignedInt: 0x3432_3066u32];
        let props: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
        let _: () = msg_send![&*props, setObject: &*num(w), forKey: kIOSurfaceWidth];
        let _: () = msg_send![&*props, setObject: &*num(h), forKey: kIOSurfaceHeight];
        let _: () = msg_send![&*props, setObject: &*fmt_420f, forKey: kIOSurfacePixelFormat];
        let _: () = msg_send![&*props, setObject: &*planes, forKey: kIOSurfacePlaneInfo];

        let surface = IOSurfaceCreate((&*props as *const AnyObject).cast());
        if surface.is_null() {
            return Err("wallpaper_decode_failed");
        }
        IOSurfaceSetValue(
            surface,
            (ns_string!("IOSurfaceYCbCrMatrix") as *const NSString).cast(),
            (ns_string!("ITU_R_709_2") as *const NSString).cast(),
        );
        if IOSurfaceLock(surface, 0, std::ptr::null_mut()) != 0 {
            CFRelease(surface);
            return Err("wallpaper_decode_failed");
        }
        let y_ptr = IOSurfaceGetBaseAddressOfPlane(surface, 0);
        let uv_ptr = IOSurfaceGetBaseAddressOfPlane(surface, 1);
        let actual_y_stride = IOSurfaceGetBytesPerRowOfPlane(surface, 0);
        let actual_uv_stride = IOSurfaceGetBytesPerRowOfPlane(surface, 1);
        if y_ptr.is_null() || uv_ptr.is_null() || actual_y_stride < w || actual_uv_stride < w {
            let _ = IOSurfaceUnlock(surface, 0, std::ptr::null_mut());
            CFRelease(surface);
            return Err("wallpaper_decode_failed");
        }
        let y_slice = std::slice::from_raw_parts_mut(y_ptr, actual_y_stride * h);
        let uv_slice = std::slice::from_raw_parts_mut(uv_ptr, actual_uv_stride * (h / 2));
        rgba_to_nv12_bt709_full_range(
            &rgba,
            w,
            h,
            y_slice,
            actual_y_stride,
            uv_slice,
            actual_uv_stride,
        );
        let _ = IOSurfaceUnlock(surface, 0, std::ptr::null_mut());
        drop(rgba);
        Ok(surface)
    })
    .ok();
    surface_ptr
}

#[cfg(feature = "ui-tests")]
pub fn test_paste_into_editor(text: &str, expect_bold: bool) -> Result<(), String> {
    use objc2_foundation::{NSRange, NSRect};

    unsafe {
        let editor: Allocated<AnyObject> = msg_send![class!(NSTextView), alloc];
        let editor: Retained<AnyObject> = msg_send![editor, initWithFrame: NSRect::ZERO];
        let _: () = msg_send![&*editor, setRichText: true];
        let _: () = msg_send![&*editor, setString: ns_string!("[]")];
        let _: () = msg_send![&*editor, setSelectedRange: NSRange::new(1, 0)];
        let board = crate::platform::macos::runtime_pasteboard();
        let received: bool = msg_send![&*editor, readSelectionFromPasteboard: board];
        let result: Retained<NSString> = msg_send![&*editor, string];
        if !received || result != NSString::from_str(&format!("[{text}]")) {
            return Err("native editor did not receive the text at the selection".into());
        }
        let storage: Retained<AnyObject> = msg_send![&*editor, textStorage];
        let font: Option<Retained<AnyObject>> = msg_send![&*storage, attribute: ns_string!("NSFont"), atIndex: 1usize, effectiveRange: std::ptr::null_mut::<NSRange>()];
        let manager: Retained<AnyObject> = msg_send![class!(NSFontManager), sharedFontManager];
        let bold = font.as_deref().is_some_and(|font| {
            let traits: usize = msg_send![&*manager, traitsOfFont: font];
            traits & 2 != 0 // NSBoldFontMask
        });
        if bold != expect_bold {
            return Err("native editor did not receive the expected font weight".into());
        }
        Ok(())
    }
}

#[cfg(feature = "ui-tests")]
pub fn test_rich_text_capture_limit() -> Result<(), String> {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.rich-limit.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let result = (|| -> Result<(), String> {
            let _: isize = msg_send![board, clearContents];
            let data = objc2_foundation::NSData::with_bytes(&vec![b'x'; MAX_RICH_TEXT_BYTES + 1]);
            let plain = "Synthetic formatting fallback";
            let plain_value = NSString::from_str(plain);
            let ok: bool = msg_send![board, setString: &*plain_value, forType: ns_string!("public.utf8-plain-text")];
            let rich: bool = msg_send![board, setData: &*data, forType: ns_string!("public.html")];
            if !ok
                || !rich
                || read(board)?.map(|(_, payload)| payload)
                    != Some(ClipboardPayload::Text(plain.into()))
            {
                return Err("oversized HTML must fall back to plain text".into());
            }
            Ok(())
        })();
        let _: () = msg_send![board, releaseGlobally];
        result
    }
}

#[cfg(any(test, feature = "ui-tests"))]
pub fn test_clipboard_history() -> Result<(), String> {
    unsafe {
        let name = NSString::from_str(&format!(
            "dev.local.nami.clipboard-test.{}",
            uuid::Uuid::new_v4()
        ));
        let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: &*name];
        let result = (|| -> Result<(), String> {
            let image = include_bytes!("../../../icons/icon.png");
            let data = objc2_foundation::NSData::with_bytes(image);
            let bitmap: Option<Retained<AnyObject>> =
                msg_send![class!(NSBitmapImageRep), imageRepWithData: &*data];
            let bitmap = bitmap.ok_or("synthetic_image_decode")?;
            // A complete IFD with no pixel data exercises the raw TIFF write fallback.
            let tiff = b"II*\0\x08\0\0\0\x01\0\0\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0";
            for payload in [
                ClipboardPayload::Text("合成 🌊\n\nUnicode".into()),
                ClipboardPayload::Image {
                    bytes: image.to_vec(),
                    extension: "png".into(),
                },
                ClipboardPayload::Image {
                    bytes: tiff.to_vec(),
                    extension: "tiff".into(),
                },
            ] {
                write(board, &payload).map_err(|(code, _)| code.to_string())?;
                if matches!(&payload, ClipboardPayload::Image { .. }) {
                    let _: bool = msg_send![board, setString: ns_string!("Image fallback text"), forType: ns_string!("public.utf8-plain-text")];
                }
                if read(board)
                    .map_err(str::to_string)?
                    .map(|(_, payload)| payload)
                    != Some(payload)
                {
                    return Err("clipboard_roundtrip".into());
                }
            }
            let _: isize = msg_send![board, clearContents];
            let utf16 = "Synthetic Unicode 中文 🌊";
            let value = NSString::from_str(utf16);
            let data: Option<Retained<AnyObject>> = msg_send![&*value, dataUsingEncoding: 10usize];
            let data = data.ok_or("synthetic_utf16_encoding")?;
            let _: bool = msg_send![board, setData: &*data, forType: ns_string!("public.utf16-external-plain-text")];
            if read(board)
                .map_err(str::to_string)?
                .map(|(_, payload)| payload)
                != Some(ClipboardPayload::Text(utf16.into()))
            {
                return Err("utf16_text_not_captured".into());
            }
            let properties: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
            let jpeg: Option<Retained<AnyObject>> =
                msg_send![&*bitmap, representationUsingType: 3usize, properties: &*properties];
            let jpeg = jpeg.ok_or("synthetic_jpeg_encode")?;
            let _: isize = msg_send![board, clearContents];
            let _: bool = msg_send![board, setData: &*jpeg, forType: ns_string!("public.jpeg")];
            if !matches!(
                read(board).map_err(str::to_string)?,
                Some((_, ClipboardPayload::Image { .. }))
            ) {
                return Err("jpeg_image_not_captured".into());
            }
            let preview = clipboard_image_preview(image, 320).map_err(str::to_string)?;
            if preview.len() < 24 || &preview[..8] != b"\x89PNG\r\n\x1a\n" {
                return Err("preview_not_png".into());
            }
            let width = u32::from_be_bytes(preview[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(preview[20..24].try_into().unwrap());
            if width == 0 || height == 0 || width.max(height) > 320 {
                return Err("preview_dimensions".into());
            }
            if clipboard_image_preview(b"invalid image", 320) != Err("clipboard_image_invalid") {
                return Err("invalid_preview_accepted".into());
            }
            let plain = ClipboardPayload::Text("Visible synthetic text".into());
            for kind in PRIVATE_TYPES {
                write(board, &plain).map_err(|(code, _)| code.to_string())?;
                let kind = NSString::from_str(kind);
                let _: bool = msg_send![board, setString: ns_string!(""), forType: &*kind];
                if read(board).map_err(str::to_string)?.is_some() {
                    return Err("private_clipboard_captured".into());
                }
            }
            let directory =
                std::env::temp_dir().join(format!("nami-clipboard-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&directory).map_err(|_| "fixture_directory")?;
            let first = directory.join("synthetic #一.txt");
            let second = directory.join("synthetic %二.txt");
            std::fs::write(&first, b"first").map_err(|_| "fixture_write")?;
            std::fs::write(&second, b"second").map_err(|_| "fixture_write")?;
            let payload = ClipboardPayload::Files(vec![
                first.to_string_lossy().into_owned(),
                second.to_string_lossy().into_owned(),
            ]);
            let file_result = (|| -> Result<(), String> {
                write(board, &payload).map_err(|(code, _)| code.to_string())?;
                let _: bool = msg_send![board, setString: ns_string!("Files fallback text"), forType: ns_string!("public.utf8-plain-text")];
                if read(board)
                    .map_err(str::to_string)?
                    .map(|(_, payload)| payload)
                    != Some(payload.clone())
                {
                    return Err("files_roundtrip".into());
                }
                std::fs::remove_file(&second).map_err(|_| "fixture_remove")?;
                let previous = read(board).map_err(str::to_string)?;
                if write(board, &payload) != Err(("clipboard_file_missing", None))
                    || read(board).map_err(str::to_string)? != previous
                {
                    return Err("missing_file_overwrote_clipboard".into());
                }
                Ok(())
            })();
            std::fs::remove_dir_all(directory).map_err(|_| "fixture_cleanup")?;
            file_result
        })();
        let _: () = msg_send![board, releaseGlobally];
        result
    }
}
