#[allow(unused_imports)]
use super::*;

pub(crate) fn clear_icon_caches() {
    nami::lock_or_recover(app_icon_cache()).clear();
    let mut file_icons = nami::lock_or_recover(file_icon_cache());
    file_icons.entries.clear();
    file_icons.by_ext.clear();
}

pub(crate) fn trim_icon_caches_idle() {
    nami::lock_or_recover(app_icon_cache()).prune_expired();
    let mut file_icons = nami::lock_or_recover(file_icon_cache());
    file_icons.entries.clear();
    file_icons.by_ext.clear();
}

pub(crate) fn clear_url_cache() {
    unsafe {
        let cache: *mut AnyObject = msg_send![class!(NSURLCache), sharedURLCache];
        if !cache.is_null() {
            let _: () = msg_send![cache, removeAllCachedResponses];
        }
    }
}

pub(crate) unsafe fn tune_webview_instance(wkwebview: *mut AnyObject) {
    if wkwebview.is_null() {
        return;
    }
    if msg_send![wkwebview, respondsToSelector: objc2::sel!(_setCanUseCredentialStorage:)] {
        let _: () = msg_send![wkwebview, _setCanUseCredentialStorage: false];
    }
    if msg_send![wkwebview, respondsToSelector: objc2::sel!(_setWantsMediaPlaybackControlsView:)] {
        let _: () = msg_send![wkwebview, _setWantsMediaPlaybackControlsView: false];
    }
    // wry resets media/fullscreen preferences while constructing WKWebView; re-apply them here.
    let config: *mut AnyObject = msg_send![wkwebview, configuration];
    if !config.is_null() {
        let prefs: *mut AnyObject = msg_send![config, preferences];
        if !prefs.is_null() {
            if msg_send![
                prefs,
                respondsToSelector: objc2::sel!(_setAllowsPictureInPictureMediaPlayback:)
            ] {
                let _: () = msg_send![prefs, _setAllowsPictureInPictureMediaPlayback: false];
            }
            if msg_send![
                prefs,
                respondsToSelector: objc2::sel!(setElementFullscreenEnabled:)
            ] {
                let _: () = msg_send![prefs, setElementFullscreenEnabled: false];
            }
            if msg_send![
                prefs,
                respondsToSelector: objc2::sel!(_setFullScreenEnabled:)
            ] {
                let _: () = msg_send![prefs, _setFullScreenEnabled: false];
            }
        }
    }
}

pub(crate) unsafe fn clear_webview_back_forward_cache(wkwebview: *mut AnyObject) {
    if wkwebview.is_null() {
        return;
    }
    if msg_send![wkwebview, respondsToSelector: objc2::sel!(_clearBackForwardCache)] {
        let _: () = msg_send![wkwebview, _clearBackForwardCache];
    }
}

pub(crate) unsafe fn purge_webview_memory_cache(wkwebview: *mut AnyObject) {
    if wkwebview.is_null() {
        return;
    }
    clear_webview_back_forward_cache(wkwebview);
    let config: *mut AnyObject = msg_send![wkwebview, configuration];
    if config.is_null() {
        return;
    }
    let pool: *mut AnyObject = msg_send![config, processPool];
    if !pool.is_null() {
        if msg_send![pool, respondsToSelector: objc2::sel!(_clearWebProcessCache)] {
            let _: () = msg_send![pool, _clearWebProcessCache];
        }
        if msg_send![
            pool,
            respondsToSelector: objc2::sel!(_garbageCollectJavaScriptObjectsForTesting)
        ] {
            let _: () = msg_send![pool, _garbageCollectJavaScriptObjectsForTesting];
        }
    }
    let data_store: *mut AnyObject = msg_send![config, websiteDataStore];
    if data_store.is_null() {
        return;
    }
    let types: Retained<AnyObject> = if msg_send![
        class!(WKWebsiteDataStore),
        respondsToSelector: objc2::sel!(allWebsiteDataTypes)
    ] {
        msg_send![class!(WKWebsiteDataStore), allWebsiteDataTypes]
    } else {
        let memory_cache_type = ns_string!("WKWebsiteDataTypeMemoryCache");
        msg_send![class!(NSSet), setWithObject: memory_cache_type]
    };
    let distant_past: Retained<AnyObject> = msg_send![class!(NSDate), distantPast];
    let noop = RcBlock::new(|| {});
    let _: () = msg_send![
        data_store,
        removeDataOfTypes: &*types,
        modifiedSince: &*distant_past,
        completionHandler: &*noop
    ];
}

fn file_icon_cache_key_with_metadata(
    path: &str,
    exists: bool,
    is_dir: bool,
    metadata: Option<&std::fs::Metadata>,
) -> FileIconCacheKey {
    let (len, mtime_secs, mtime_nanos) = if exists {
        let meta_owned;
        let meta_ref = match metadata {
            Some(meta) => Some(meta),
            None => {
                meta_owned = std::fs::metadata(path).ok();
                meta_owned.as_ref()
            }
        };
        meta_ref
            .map(|meta| {
                let (secs, nanos) = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
                (meta.len(), secs, nanos)
            })
            .unwrap_or((0, 0, 0))
    } else {
        (0, 0, 0)
    };
    FileIconCacheKey {
        path: path.to_owned(),
        exists,
        is_dir,
        len,
        mtime_secs,
        mtime_nanos,
    }
}

/// Returns `Some(None)` for generic folder icon, `Some(Some(ext))` for UTType/extension icon,
/// or `None` when a per-file icon/thumbnail lookup is required.
pub fn file_icon_ext_route(
    path: &str,
    exists: bool,
    is_dir: bool,
    metadata: Option<&std::fs::Metadata>,
) -> Option<Option<String>> {
    if !exists && is_dir {
        return Some(None);
    }
    if !exists {
        let ext = std::path::Path::new(path)
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        return Some(Some(ext));
    }
    if !is_dir {
        if let Some(ext) = std::path::Path::new(path)
            .extension()
            .and_then(|value| value.to_str())
        {
            if ext.is_ascii() && ext.len() <= 8 {
                let mut buf = [0u8; 8];
                for (dst, src) in buf.iter_mut().zip(ext.bytes()) {
                    *dst = src.to_ascii_lowercase();
                }
                if let Ok(lower) = std::str::from_utf8(&buf[..ext.len()]) {
                    if is_uttype_only_extension(lower) {
                        return Some(Some(lower.to_owned()));
                    }
                }
            }
        }
    }
    let is_dataless = match metadata {
        Some(meta) => nami::clipboard::is_dataless_file(meta),
        None => match std::fs::symlink_metadata(path) {
            Ok(meta) if nami::clipboard::is_dataless_file(&meta) => true,
            Ok(meta) if meta.file_type().is_symlink() => std::fs::metadata(path)
                .ok()
                .is_some_and(|target| nami::clipboard::is_dataless_file(&target)),
            _ => false,
        },
    };
    if is_dataless {
        return Some(if is_dir {
            None
        } else {
            let ext = std::path::Path::new(path)
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            Some(ext)
        });
    }
    None
}

pub fn file_icon_png_for_extension(extension: &str, is_dir: bool) -> Option<Vec<u8>> {
    if is_dir {
        return folder_icon_png();
    }
    let ext = extension
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if let Some(hit) = nami::lock_or_recover(file_icon_cache())
        .by_ext
        .get_cloned(&ext)
    {
        return hit;
    }
    let rendered = objc2::rc::autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let ut_type: Option<Retained<AnyObject>> = if ext.is_empty() {
            msg_send![class!(UTType), typeWithIdentifier: ns_string!("public.data")]
        } else {
            let ns_ext = NSString::from_str(&ext);
            msg_send![class!(UTType), typeWithFilenameExtension: &*ns_ext]
        };
        let ut_type = ut_type
            .or_else(|| msg_send![class!(UTType), typeWithIdentifier: ns_string!("public.data")])?;
        let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForContentType: &*ut_type];
        let icon = icon?;
        render_icon_png(&icon, FILE_ICON_SIZE)
    });
    let bytes = rendered.as_ref().map_or(0, Vec::len);
    nami::lock_or_recover(file_icon_cache())
        .by_ext
        .insert(ext, rendered.clone(), bytes, None);
    rendered
}

// NSWorkspace file icons may be queried on a worker; no window/view API is touched.
pub fn file_icon_png_with_metadata(
    path: &str,
    exists: bool,
    is_dir: bool,
    metadata: Option<&std::fs::Metadata>,
) -> Option<Vec<u8>> {
    if let Some(route) = file_icon_ext_route(path, exists, is_dir, metadata) {
        return match route {
            None => folder_icon_png(),
            Some(ext) => file_icon_png_for_extension(&ext, false),
        };
    }
    let key = file_icon_cache_key_with_metadata(path, exists, is_dir, metadata);
    if let Some(hit) = nami::lock_or_recover(file_icon_cache())
        .entries
        .get_cloned(&key)
    {
        return hit;
    }
    let rendered = objc2::rc::autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let ns_path = NSString::from_str(path);
        file_thumbnail_png(workspace, &ns_path).or_else(|| {
            let tiff = file_icon_tiff(workspace, &ns_path)?;
            crate::platform::clipboard_image_preview(
                tiff.as_bytes_unchecked(),
                FILE_ICON_SIZE as u32,
            )
            .ok()
        })
    });
    let bytes = rendered.as_ref().map_or(0, Vec::len);
    nami::lock_or_recover(file_icon_cache())
        .entries
        .insert(key, rendered.clone(), bytes, None);
    rendered
}

#[cfg(test)]
pub fn file_icon_data_url(path: &str, exists: bool, is_dir: bool) -> Option<String> {
    file_icon_png_with_metadata(path, exists, is_dir, None)
        .as_deref()
        .map(png_bytes_data_url)
}

fn folder_icon_png() -> Option<Vec<u8>> {
    static FOLDER_ICON: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    FOLDER_ICON
        .get_or_init(|| {
            objc2::rc::autoreleasepool(|_| unsafe {
                let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
                let ut_type: Option<Retained<AnyObject>> =
                    msg_send![class!(UTType), typeWithIdentifier: ns_string!("public.folder")];
                let ut_type = ut_type?;
                let icon: Option<Retained<AnyObject>> =
                    msg_send![workspace, iconForContentType: &*ut_type];
                let icon = icon?;
                render_icon_png(&icon, FILE_ICON_SIZE).or_else(|| {
                    let tiff: Option<Retained<NSData>> = msg_send![&*icon, TIFFRepresentation];
                    crate::platform::clipboard_image_preview(
                        tiff?.as_bytes_unchecked(),
                        FILE_ICON_SIZE as u32,
                    )
                    .ok()
                })
            })
        })
        .clone()
}

fn generic_app_icon_png() -> Option<Vec<u8>> {
    static GENERIC_APP_ICON: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    GENERIC_APP_ICON
        .get_or_init(|| {
            objc2::rc::autoreleasepool(|_| unsafe {
                let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
                let ut_type: Option<Retained<AnyObject>> = msg_send![
                    class!(UTType),
                    typeWithIdentifier: ns_string!("com.apple.application-bundle")
                ];
                let ut_type = ut_type?;
                let icon: Option<Retained<AnyObject>> =
                    msg_send![workspace, iconForContentType: &*ut_type];
                let icon = icon?;
                render_icon_png(&icon, APP_ICON_SIZE)
            })
        })
        .clone()
}

pub(super) fn generic_app_icon_data_url() -> Option<String> {
    static GENERIC_APP_ICON_DATA_URL: OnceLock<Option<String>> = OnceLock::new();
    GENERIC_APP_ICON_DATA_URL
        .get_or_init(|| generic_app_icon_png().as_deref().map(png_bytes_data_url))
        .clone()
}

pub(crate) fn application_presentation(
    bundle_id: &str,
) -> Option<(Option<String>, Option<String>)> {
    let entry = lookup_bundle_presentation(bundle_id)?;
    let data_url = entry.icon_data_url();
    Some((entry.name, data_url))
}

pub(crate) fn application_icon_png(bundle_id: &str) -> Option<Vec<u8>> {
    if bundle_id.trim().is_empty() || bundle_id == NAMI_BUNDLE_ID {
        return None;
    }
    lookup_bundle_presentation(bundle_id)
        .and_then(|entry| entry.icon_png)
        .or_else(generic_app_icon_png)
}

pub(crate) fn application_icon_data_url(bundle_id: &str) -> Option<String> {
    if bundle_id.trim().is_empty() || bundle_id == NAMI_BUNDLE_ID {
        return None;
    }
    lookup_bundle_presentation(bundle_id)
        .and_then(|entry| entry.icon_data_url())
        .or_else(generic_app_icon_data_url)
}

pub(super) unsafe fn application_bundle_name(bundle: &AnyObject) -> Option<String> {
    [
        ns_string!("CFBundleDisplayName"),
        ns_string!("CFBundleName"),
    ]
    .into_iter()
    .find_map(|key| {
        let value: Option<Retained<AnyObject>> = msg_send![bundle, objectForInfoDictionaryKey: key];
        let name = value?.downcast::<NSString>().ok()?.to_string();
        (!name.trim().is_empty() && name.len() <= 512).then_some(name)
    })
}

pub(super) unsafe fn application_thumbnail_png(
    workspace: *mut AnyObject,
    path: &NSString,
) -> Option<Vec<u8>> {
    let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForFile: path];
    let icon = icon?;
    render_icon_png(&icon, APP_ICON_SIZE)
}

unsafe fn file_thumbnail_png(workspace: *mut AnyObject, path: &NSString) -> Option<Vec<u8>> {
    let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForFile: path];
    let icon = icon?;
    render_icon_png(&icon, FILE_ICON_SIZE)
}

pub(super) unsafe fn render_icon_png(icon: &AnyObject, px: usize) -> Option<Vec<u8>> {
    // Primary path: render NSImage into a fixed-size RGBA8 NSBitmapImageRep via NSGraphicsContext.
    // Works reliably for IconServices, Asset Catalog, modern .icon bundles, and NSRunningApplication.icon.
    let alloc: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
    let bitmap: Option<Retained<AnyObject>> = msg_send![
        alloc,
        initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
        pixelsWide: px as isize,
        pixelsHigh: px as isize,
        bitsPerSample: 8isize,
        samplesPerPixel: 4isize,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: ns_string!("NSCalibratedRGBColorSpace"),
        bytesPerRow: 0isize,
        bitsPerPixel: 0isize
    ];
    if let Some(bitmap) = bitmap {
        let size = NSSize::new(px as f64, px as f64);
        let _: () = msg_send![&*bitmap, setSize: size];
        let ctx: Option<Retained<AnyObject>> = msg_send![
            class!(NSGraphicsContext),
            graphicsContextWithBitmapImageRep: &*bitmap
        ];
        if let Some(ctx) = ctx {
            let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*ctx];
            // NSImageInterpolationHigh = 3
            let _: () = msg_send![&*ctx, setImageInterpolation: 3usize];
            let dst = NSRect::new(NSPoint::new(0.0, 0.0), size);
            let src = NSRect::ZERO;
            // NSCompositingOperationCopy = 1
            let _: () = msg_send![
                icon,
                drawInRect: dst,
                fromRect: src,
                operation: 1usize,
                fraction: 1.0f64
            ];
            let _: () = msg_send![&*ctx, flushGraphics];
            let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
            if let Some(png) = bitmap_png(&bitmap) {
                let bytes = png.as_bytes_unchecked();
                if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                    return Some(bytes.to_vec());
                }
            }
        }
    }
    // Fallback path: CGImageForProposedRect + ImageIO thumbnail resize.
    let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(px as f64, px as f64));
    let image: *const c_void = msg_send![icon, CGImageForProposedRect: &mut rect as *mut NSRect,
        context: std::ptr::null::<AnyObject>(), hints: std::ptr::null::<AnyObject>()];
    if image.is_null() {
        return None;
    }
    let bitmap: Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
    let bitmap: Option<Retained<AnyObject>> = msg_send![bitmap, initWithCGImage: image];
    let png = bitmap_png(&*bitmap?)?;
    crate::platform::clipboard_image_preview(png.as_bytes_unchecked(), px as u32).ok()
}

unsafe fn file_icon_tiff(workspace: *mut AnyObject, path: &NSString) -> Option<Retained<NSData>> {
    let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForFile: path];
    msg_send![&*icon?, TIFFRepresentation]
}

pub(super) unsafe fn bitmap_png(bitmap: &AnyObject) -> Option<Retained<NSData>> {
    let properties: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
    msg_send![bitmap, representationUsingType: 4usize, properties: properties]
}

pub(super) fn png_bytes_data_url(bytes: &[u8]) -> String {
    png_data_url(&NSData::with_bytes(bytes))
}

fn png_data_url(data: &NSData) -> String {
    let encoded: Retained<NSString> =
        unsafe { msg_send![data, base64EncodedStringWithOptions: 0usize] };
    format!("data:image/png;base64,{encoded}")
}

unsafe fn primary_screen_height() -> Option<f64> {
    let screens: Option<Retained<NSArray<AnyObject>>> = msg_send![class!(NSScreen), screens];
    let screens = screens?;
    let first = screens.firstObject()?;
    let frame: NSRect = msg_send![&*first, frame];
    (frame.size.height > 0.0).then_some(frame.size.height)
}

unsafe fn screen_visible_frame_for_point(
    point: Option<NSPoint>,
) -> Option<nami::model::ScreenRect> {
    let screens: Option<Retained<NSArray<AnyObject>>> = msg_send![class!(NSScreen), screens];
    let to_rect = |rect: NSRect| nami::model::ScreenRect {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    };
    if let (Some(point), Some(screens)) = (point, &screens) {
        for index in 0..screens.count() {
            let screen = screens.objectAtIndex(index);
            let frame: NSRect = msg_send![&*screen, frame];
            if point.x >= frame.origin.x
                && point.x <= frame.origin.x + frame.size.width
                && point.y >= frame.origin.y
                && point.y <= frame.origin.y + frame.size.height
            {
                let visible: NSRect = msg_send![&*screen, visibleFrame];
                return Some(to_rect(visible));
            }
        }
    }
    let main: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), mainScreen];
    if let Some(main) = main {
        let visible: NSRect = msg_send![&*main, visibleFrame];
        return Some(to_rect(visible));
    }
    screens.and_then(|screens| {
        screens.firstObject().map(|screen| {
            let visible: NSRect = msg_send![&*screen, visibleFrame];
            to_rect(visible)
        })
    })
}

unsafe fn focused_caret_rect() -> Option<nami::model::ScreenRect> {
    const K_AX_VALUE_CGPOINT_TYPE: i32 = 1;
    const K_AX_VALUE_CGSIZE_TYPE: i32 = 2;
    const K_AX_VALUE_CGRECT_TYPE: i32 = 3;

    if !AXIsProcessTrusted() {
        return None;
    }
    let primary_height = primary_screen_height()?;
    let system = AXUIElementCreateSystemWide();
    if system.is_null() {
        return None;
    }
    let _ = AXUIElementSetMessagingTimeout(system, 0.08);
    let mut focused: *const c_void = std::ptr::null();
    let status = AXUIElementCopyAttributeValue(
        system,
        (ns_string!("AXFocusedUIElement") as *const NSString).cast(),
        &mut focused,
    );
    CFRelease(system);
    if status != 0 || focused.is_null() {
        return None;
    }
    let _ = AXUIElementSetMessagingTimeout(focused, 0.08);

    let mut range: *const c_void = std::ptr::null();
    let range_ok = AXUIElementCopyAttributeValue(
        focused,
        (ns_string!("AXSelectedTextRange") as *const NSString).cast(),
        &mut range,
    ) == 0
        && !range.is_null();

    let mut cg_rect: Option<NSRect> = None;
    if range_ok {
        let mut bounds_val: *const c_void = std::ptr::null();
        let bounds_ok = AXUIElementCopyParameterizedAttributeValue(
            focused,
            (ns_string!("AXBoundsForRange") as *const NSString).cast(),
            range,
            &mut bounds_val,
        ) == 0
            && !bounds_val.is_null();
        CFRelease(range);
        if bounds_ok {
            let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
            if AXValueGetValue(
                bounds_val,
                K_AX_VALUE_CGRECT_TYPE,
                (&mut rect as *mut NSRect).cast(),
            ) && rect.size.height > 0.0
                && rect.origin.x.is_finite()
                && rect.origin.y.is_finite()
            {
                cg_rect = Some(rect);
            }
            CFRelease(bounds_val);
        }
    }

    if cg_rect.is_none() {
        // Fallback for compact single-line inputs that expose AXPosition/AXSize without range bounds.
        let mut pos_val: *const c_void = std::ptr::null();
        let mut size_val: *const c_void = std::ptr::null();
        let pos_ok = AXUIElementCopyAttributeValue(
            focused,
            (ns_string!("AXPosition") as *const NSString).cast(),
            &mut pos_val,
        ) == 0
            && !pos_val.is_null();
        let size_ok = AXUIElementCopyAttributeValue(
            focused,
            (ns_string!("AXSize") as *const NSString).cast(),
            &mut size_val,
        ) == 0
            && !size_val.is_null();
        if pos_ok && size_ok {
            let mut pos = NSPoint::new(0.0, 0.0);
            let mut size = NSSize::new(0.0, 0.0);
            if AXValueGetValue(
                pos_val,
                K_AX_VALUE_CGPOINT_TYPE,
                (&mut pos as *mut NSPoint).cast(),
            ) && AXValueGetValue(
                size_val,
                K_AX_VALUE_CGSIZE_TYPE,
                (&mut size as *mut NSSize).cast(),
            ) && size.height > 0.0
                && size.height <= 64.0
                && pos.x.is_finite()
                && pos.y.is_finite()
            {
                cg_rect = Some(NSRect::new(pos, size));
            }
        }
        if !pos_val.is_null() {
            CFRelease(pos_val);
        }
        if !size_val.is_null() {
            CFRelease(size_val);
        }
    }

    CFRelease(focused);
    let rect = cg_rect?;
    // Convert CoreGraphics global coordinates (origin at primary screen top-left, y down)
    // to AppKit global coordinates (origin at primary screen bottom-left, y up).
    Some(nami::model::ScreenRect {
        x: rect.origin.x,
        y: primary_height - (rect.origin.y + rect.size.height),
        width: rect.size.width.max(1.0),
        height: rect.size.height,
    })
}

pub fn visible_frame_for_point(point: nami::model::ScreenPoint) -> Option<nami::model::ScreenRect> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return None;
    }
    unsafe { screen_visible_frame_for_point(Some(NSPoint::new(point.x, point.y))) }
}

pub fn capture_window_anchor(
    mode: nami::model::WindowPositionMode,
) -> Option<nami::model::PlacementAnchor> {
    if mode == nami::model::WindowPositionMode::LastPosition {
        return None;
    }
    unsafe {
        let mouse_pt: NSPoint = msg_send![class!(NSEvent), mouseLocation];
        let mouse = (mouse_pt.x.is_finite() && mouse_pt.y.is_finite()).then_some(
            nami::model::ScreenPoint {
                x: mouse_pt.x,
                y: mouse_pt.y,
            },
        );
        let caret = if mode == nami::model::WindowPositionMode::Cursor {
            focused_caret_rect()
        } else {
            None
        };
        let reference = caret
            .map(|rect| NSPoint::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0))
            .or_else(|| mouse.map(|point| NSPoint::new(point.x, point.y)));
        let visible_frame = screen_visible_frame_for_point(reference)?;
        Some(nami::model::PlacementAnchor {
            visible_frame,
            mouse,
            caret,
        })
    }
}

struct DragSourceState {
    on_end: std::cell::RefCell<Option<Box<dyn FnOnce()>>>,
}

objc2::define_class!(
    #[unsafe(super = objc2_foundation::NSObject)]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = DragSourceState]
    struct NamiDragSource;

    impl NamiDragSource {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn source_operation_mask(&self, _session: *mut AnyObject, _context: isize) -> usize {
            // NSDragOperationCopy = 1 so external drops copy files instead of moving them.
            1
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn session_ended(&self, _session: *mut AnyObject, _point: NSPoint, _operation: usize) {
            let callback = objc2::DefinedClass::ivars(self).on_end.borrow_mut().take();
            ACTIVE_DRAG_SOURCES.with(|sources| {
                sources
                    .borrow_mut()
                    .retain(|item| !std::ptr::eq(Retained::as_ptr(item), self as *const Self));
            });
            if let Some(callback) = callback {
                callback();
            }
        }
    }
);

thread_local! {
    static ACTIVE_DRAG_SOURCES: std::cell::RefCell<Vec<Retained<NamiDragSource>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

unsafe fn drag_image_for_file(
    path: &std::path::Path,
    preview: bool,
    preview_png: Option<&[u8]>,
) -> Option<(Retained<AnyObject>, NSSize)> {
    if preview {
        if let Some(png) = preview_png {
            let data = NSData::with_bytes(png);
            let alloc: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
            let image: Option<Retained<AnyObject>> = msg_send![alloc, initWithData: &*data];
            if let Some(image) = image {
                let size: NSSize = msg_send![&*image, size];
                if size.width > 0.0 && size.height > 0.0 {
                    let scale = (96.0 / size.width.max(size.height)).min(1.0);
                    let target = NSSize::new(
                        (size.width * scale).max(24.0),
                        (size.height * scale).max(24.0),
                    );
                    let _: () = msg_send![&*image, setSize: target];
                    return Some((image, target));
                }
            }
        }
    }
    let path_str = path.to_str()?;
    let ns_path = NSString::from_str(path_str);
    if preview {
        let alloc: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
        let image: Option<Retained<AnyObject>> =
            msg_send![alloc, initWithContentsOfFile: &*ns_path];
        if let Some(image) = image {
            let size: NSSize = msg_send![&*image, size];
            if size.width > 0.0 && size.height > 0.0 {
                let scale = (96.0 / size.width.max(size.height)).min(1.0);
                let target = NSSize::new(
                    (size.width * scale).max(24.0),
                    (size.height * scale).max(24.0),
                );
                let _: () = msg_send![&*image, setSize: target];
                return Some((image, target));
            }
        }
    }
    let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
    let icon: Option<Retained<AnyObject>> = msg_send![workspace, iconForFile: &*ns_path];
    if let Some(icon) = icon {
        let target = NSSize::new(48.0, 48.0);
        let _: () = msg_send![&*icon, setSize: target];
        return Some((icon, target));
    }
    None
}

unsafe fn drag_image_for_text() -> Option<(Retained<AnyObject>, NSSize)> {
    let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
    let plain_type: Option<Retained<AnyObject>> =
        msg_send![class!(UTType), typeWithIdentifier: ns_string!("public.plain-text")];
    let icon: Option<Retained<AnyObject>> = if let Some(ut_type) = plain_type {
        msg_send![workspace, iconForContentType: &*ut_type]
    } else {
        None
    };
    let icon = icon?;
    let target = NSSize::new(36.0, 36.0);
    let _: () = msg_send![&*icon, setSize: target];
    Some((icon, target))
}

unsafe fn drag_trigger_event(ns_window: *mut AnyObject) -> Option<Retained<AnyObject>> {
    let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
    let current: Option<Retained<AnyObject>> = msg_send![app, currentEvent];
    if let Some(event) = current {
        let kind: usize = msg_send![&*event, type];
        let event_window: *mut AnyObject = msg_send![&*event, window];
        // NSEventTypeLeftMouseDown = 1, NSEventTypeLeftMouseDragged = 6
        if (kind == 1 || kind == 6) && event_window == ns_window {
            return Some(event);
        }
    }
    let screen_pt: NSPoint = msg_send![class!(NSEvent), mouseLocation];
    let screen_rect = NSRect::new(screen_pt, NSSize::new(0.0, 0.0));
    let win_rect: NSRect = msg_send![ns_window, convertRectFromScreen: screen_rect];
    let flags: usize = msg_send![class!(NSEvent), modifierFlags];
    let info: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
    let timestamp: f64 = msg_send![info, systemUptime];
    let window_number: isize = msg_send![ns_window, windowNumber];
    let event: Option<Retained<AnyObject>> = msg_send![
        class!(NSEvent),
        mouseEventWithType: 6usize,
        location: win_rect.origin,
        modifierFlags: flags,
        timestamp: timestamp,
        windowNumber: window_number,
        context: std::ptr::null::<AnyObject>(),
        eventNumber: 0isize,
        clickCount: 1isize,
        pressure: 1.0_f32
    ];
    event
}

pub(crate) fn start_clipboard_drag(
    webview: &tauri::Webview,
    item: crate::platform::DragItem,
    on_end: impl FnOnce() + Send + 'static,
    complete: impl FnOnce(Result<(), String>) + Send + 'static,
) -> Result<(), String> {
    let pressed: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    if (pressed & 1) == 0 {
        return Err("cancelled".into());
    }
    let mut on_end = Some(Box::new(on_end) as Box<dyn FnOnce() + Send>);
    let mut complete = Some(complete);
    webview
        .with_webview(move |wv| unsafe {
            let mut finish = |res: Result<(), String>| {
                if let Some(cb) = complete.take() {
                    cb(res);
                }
            };
            let Some(marker) = objc2::MainThreadMarker::new() else {
                finish(Err("main_thread_unavailable".into()));
                return;
            };
            let view = wv.inner().cast::<AnyObject>();
            let ns_window: *mut AnyObject = msg_send![view, window];
            if view.is_null() || ns_window.is_null() {
                finish(Err("window_unavailable".into()));
                return;
            }
            let Some(event) = drag_trigger_event(ns_window) else {
                finish(Err("clipboard_drag_failed".into()));
                return;
            };
            let location_in_window: NSPoint = msg_send![&*event, locationInWindow];
            let cursor: NSPoint = msg_send![view, convertPoint: location_in_window, fromView: std::ptr::null::<AnyObject>()];

            let mut dragging_items: Vec<Retained<AnyObject>> = Vec::new();
            match &item {
                crate::platform::DragItem::Text(text) => {
                    let pb_item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
                    let ns_text = NSString::from_str(text);
                    let ok: bool = msg_send![
                        &*pb_item,
                        setString: &*ns_text,
                        forType: ns_string!("public.utf8-plain-text")
                    ];
                    if !ok {
                        finish(Err("clipboard_drag_failed".into()));
                        return;
                    }
                    let alloc: Allocated<AnyObject> = msg_send![class!(NSDraggingItem), alloc];
                    let dragging_item: Retained<AnyObject> =
                        msg_send![alloc, initWithPasteboardWriter: &*pb_item];
                    if let Some((image, size)) = drag_image_for_text() {
                        let frame = NSRect::new(
                            NSPoint::new(cursor.x - size.width / 2.0, cursor.y - size.height / 2.0),
                            size,
                        );
                        let _: () =
                            msg_send![&*dragging_item, setDraggingFrame: frame, contents: &*image];
                    } else {
                        let frame = NSRect::new(cursor, NSSize::new(32.0, 32.0));
                        let _: () = msg_send![&*dragging_item, setDraggingFrame: frame, contents: std::ptr::null::<AnyObject>()];
                    }
                    dragging_items.push(dragging_item);
                }
                crate::platform::DragItem::Files {
                    paths,
                    preview_image,
                    preview_png,
                } => {
                    const MAX_DRAG_PREVIEW_ICONS: usize = 5;
                    for (index, path) in paths.iter().enumerate() {
                        let Some(path_str) = path.to_str() else {
                            finish(Err("clipboard_file_missing".into()));
                            return;
                        };
                        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
                        let alloc: Allocated<AnyObject> = msg_send![class!(NSDraggingItem), alloc];
                        let dragging_item: Retained<AnyObject> =
                            msg_send![alloc, initWithPasteboardWriter: &*url];
                        let is_preview = preview_image.as_deref() == Some(path.as_path());
                        let offset = (index.min(4) as f64) * 6.0;
                        let rendered = if index < MAX_DRAG_PREVIEW_ICONS || is_preview {
                            drag_image_for_file(
                                path,
                                is_preview,
                                if is_preview {
                                    preview_png.as_deref()
                                } else {
                                    None
                                },
                            )
                        } else {
                            None
                        };
                        if let Some((image, size)) = rendered {
                            let frame = NSRect::new(
                                NSPoint::new(
                                    cursor.x - size.width / 2.0 + offset,
                                    cursor.y - size.height / 2.0 - offset,
                                ),
                                size,
                            );
                            let _: () = msg_send![&*dragging_item, setDraggingFrame: frame, contents: &*image];
                        } else {
                            let frame = NSRect::new(
                                NSPoint::new(cursor.x + offset, cursor.y - offset),
                                NSSize::new(48.0, 48.0),
                            );
                            let _: () = msg_send![&*dragging_item, setDraggingFrame: frame, contents: std::ptr::null::<AnyObject>()];
                        }
                        dragging_items.push(dragging_item);
                    }
                }
            }
            if dragging_items.is_empty() {
                finish(Err("invalid_argument".into()));
                return;
            }
            let end_cb = on_end.take().map(|cb| cb as Box<dyn FnOnce()>);
            let source = <NamiDragSource as objc2::MainThreadOnly>::alloc(marker).set_ivars(
                DragSourceState {
                    on_end: std::cell::RefCell::new(end_cb),
                },
            );
            let source: Retained<NamiDragSource> = msg_send![super(source), init];
            ACTIVE_DRAG_SOURCES.with(|sources| sources.borrow_mut().push(source.clone()));
            let array = NSArray::from_retained_slice(&dragging_items);
            let session: Option<Retained<AnyObject>> = msg_send![
                view,
                beginDraggingSessionWithItems: &*array,
                event: &*event,
                source: &*source
            ];
            if session.is_some() {
                finish(Ok(()));
            } else {
                ACTIVE_DRAG_SOURCES.with(|sources| {
                    sources.borrow_mut().retain(|item| {
                        !std::ptr::eq(Retained::as_ptr(item), Retained::as_ptr(&source))
                    });
                });
                finish(Err("clipboard_drag_failed".into()));
            }
        })
        .map_err(|_| "clipboard_drag_failed".into())
}

static ACTIVE_SCREENCAPTURE_PID: std::sync::atomic::AtomicI32 =
    std::sync::atomic::AtomicI32::new(0);

struct TempScreenshotDir(std::path::PathBuf);

impl Drop for TempScreenshotDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn cancel_interactive_screenshot() {
    screenshot_overlay::cancel_active_selection();
    let pid = ACTIVE_SCREENCAPTURE_PID.swap(0, Ordering::SeqCst);
    if pid > 0 {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe {
            let _ = kill(pid, 15);
        }
    }
}

pub fn capture_interactive_screenshot(
) -> Result<Option<crate::platform::CapturedScreenshot>, &'static str> {
    use std::os::unix::fs::DirBuilderExt;
    use std::process::{Command, Stdio};

    let Some(rect) = screenshot_overlay::select_screen_rect() else {
        return Ok(None);
    };
    // Give WindowServer a couple of frames to composite the dismissed overlay before capturing.
    std::thread::sleep(std::time::Duration::from_millis(45));

    let dir_path = std::env::temp_dir().join(format!("nami-shot-{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir_path)
        .map_err(|_| "screenshot_capture_failed")?;
    let _cleanup = TempScreenshotDir(dir_path.clone());
    let output_path = dir_path.join("capture.png");
    let region_arg = format!("{},{},{},{}", rect.x, rect.y, rect.width, rect.height);

    let mut child = Command::new("/usr/sbin/screencapture")
        .arg("-R")
        .arg(&region_arg)
        .arg("-x")
        .arg("-t")
        .arg("png")
        .arg(&output_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "screenshot_capture_failed")?;

    let pid = i32::try_from(child.id()).unwrap_or(0);
    ACTIVE_SCREENCAPTURE_PID.store(pid, Ordering::SeqCst);
    let status = child.wait();
    let _ = ACTIVE_SCREENCAPTURE_PID.compare_exchange(pid, 0, Ordering::SeqCst, Ordering::SeqCst);

    let status = status.map_err(|_| "screenshot_capture_failed")?;
    if !status.success() || !output_path.exists() {
        return Ok(None);
    }
    let metadata = std::fs::metadata(&output_path).map_err(|_| "screenshot_capture_failed")?;
    let len = metadata.len();
    if len == 0 {
        return Ok(None);
    }
    if len > nami::clipboard::MAX_IMAGE_BYTES as u64 {
        return Err("screenshot_image_limit");
    }
    let bytes = std::fs::read(&output_path).map_err(|_| "screenshot_capture_failed")?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let (width, height) =
        crate::platform::image_dimensions(&bytes).map_err(|_| "screenshot_invalid_image")?;
    if width == 0 || height == 0 {
        return Err("screenshot_invalid_image");
    }
    Ok(Some(crate::platform::CapturedScreenshot {
        bytes,
        width,
        height,
    }))
}
