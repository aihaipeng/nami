// Cargo shares macOS framework dependencies across hosts; portable UI never calls Vision.
#[cfg(all(target_os = "macos", feature = "portable-ui"))]
use objc2_vision as _;

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
const MAX_ENCODED_BYTES: usize = 64 * 1024 * 1024;
#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
const MAX_AUTO_PIXELS: u64 = 20_000_000;
#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
const MAX_AUTO_DECODED_BYTES: u64 = 80 * 1024 * 1024;
#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
const MAX_MANUAL_PIXELS: u64 = nami::clipboard::MAX_LOCAL_IMAGE_PIXELS;
#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
const MAX_MANUAL_DECODED_BYTES: u64 = 256 * 1024 * 1024;
#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
const MAX_OCR_INPUT_PIXELS: u64 = 2_073_600;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
const MAX_QR_INPUT_EDGE: u32 = 1024;
#[cfg(all(target_os = "macos", not(feature = "portable-ui"), not(test)))]
const WORKER_MEMORY_RECYCLE_BYTES: u64 = 60 * 1024 * 1024;

#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
fn compute_ocr_downsample_max_edge(width: i64, height: i64) -> Option<u32> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let pixels = (width as u64).checked_mul(height as u64)?;
    if pixels <= MAX_OCR_INPUT_PIXELS {
        return None;
    }
    let scale = (MAX_OCR_INPUT_PIXELS as f64 / pixels as f64).sqrt();
    let max_dim = width.max(height) as f64;
    Some((max_dim * scale).round().clamp(1024.0, 4096.0) as u32)
}

#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
fn prefers_traditional_chinese(preferred: &[String]) -> bool {
    for raw in preferred {
        let tag = raw.trim().to_ascii_lowercase();
        if tag.starts_with("zh-hant")
            || tag.starts_with("zh-tw")
            || tag.starts_with("zh-hk")
            || tag.starts_with("zh-mo")
        {
            return true;
        }
        if tag.starts_with("zh-hans")
            || tag.starts_with("zh-cn")
            || tag.starts_with("zh-sg")
            || tag == "zh"
        {
            return false;
        }
    }
    false
}

/// Builds a compact priority list for `VNRecognizeTextRequest` with `automaticallyDetectsLanguage(true)`.
///
/// Vision's automatic script detector still falls back to `recognitionLanguages[0]` on narrow or
/// ASCII-heavy mixed lines. Keeping a Han+Latin bilingual model (`zh-Hans`/`zh-Hant`) ahead of
/// Latin-only `en-US` avoids dropping or garbling mixed CJK/ASCII text regardless of macOS UI locale,
/// while Vision continues to load non-CJK models lazily for Latin/European/Cyrillic/etc. images.
#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
fn select_recognition_languages(supported: &[String], preferred: &[String]) -> Vec<String> {
    let (primary_zh, fallback_zh) = if prefers_traditional_chinese(preferred) {
        ("zh-Hant", "zh-Hans")
    } else {
        ("zh-Hans", "zh-Hant")
    };
    let mut selected = Vec::with_capacity(2);
    for want in [primary_zh, "en-US"] {
        if let Some(exact) = supported
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(want))
        {
            if !selected.iter().any(|existing: &String| existing == exact) {
                selected.push(exact.clone());
            }
        }
    }
    if selected.is_empty() || (selected.len() == 1 && selected[0].eq_ignore_ascii_case("en-US")) {
        if let Some(exact) = supported
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(fallback_zh))
        {
            selected.insert(0, exact.clone());
        }
    }
    selected
}

#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x3FFFF
            | 0x3040..=0x30FF
            | 0x31F0..=0x31FF
            | 0x3100..=0x312F
            | 0x31A0..=0x31BF
            | 0x1100..=0x11FF
            | 0x3130..=0x318F
            | 0xAC00..=0xD7AF
    )
}

#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
fn fold_fullwidth_ascii_punctuation(ch: char) -> Option<char> {
    match ch {
        '（' => Some('('),
        '）' => Some(')'),
        '｛' => Some('{'),
        '｝' => Some('}'),
        '［' => Some('['),
        '］' => Some(']'),
        '：' => Some(':'),
        '，' => Some(','),
        '；' => Some(';'),
        '！' => Some('!'),
        '？' => Some('?'),
        _ => None,
    }
}

/// Folds CJK fullwidth ASCII punctuation back to ASCII only when the entire recognized output
/// contains no CJK characters at all (e.g., symbol-dense Latin code lines where Vision fell back
/// to its bilingual tie-breaker). Leaves any CJK document completely untouched.
#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
fn normalize_non_cjk_fullwidth_punctuation(text: String) -> String {
    if text.is_ascii() {
        return text;
    }
    let mut has_ascii_alnum = false;
    let mut has_foldable = false;
    for ch in text.chars() {
        if is_cjk_char(ch) {
            return text;
        }
        if ch.is_ascii_alphanumeric() {
            has_ascii_alnum = true;
        } else if fold_fullwidth_ascii_punctuation(ch).is_some() {
            has_foldable = true;
        }
    }
    if !has_ascii_alnum || !has_foldable {
        return text;
    }
    let mut normalized = String::with_capacity(text.len());
    for ch in text.chars() {
        normalized.push(fold_fullwidth_ascii_punctuation(ch).unwrap_or(ch));
    }
    normalized
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
fn cached_recognition_languages(
    request: &objc2_vision::VNRecognizeTextRequest,
) -> &'static [String] {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSString;
    use std::sync::OnceLock;

    static LANGUAGES: OnceLock<Vec<String>> = OnceLock::new();
    LANGUAGES.get_or_init(|| {
        let supported: Vec<String> =
            unsafe { request.supportedRecognitionLanguagesAndReturnError() }
                .map(|langs| langs.iter().map(|lang| lang.to_string()).collect())
                .unwrap_or_default();
        if supported.is_empty() {
            return Vec::new();
        }
        let preferred: Vec<String> = unsafe {
            let langs: Option<Retained<AnyObject>> =
                msg_send![class!(NSLocale), preferredLanguages];
            match langs {
                Some(langs) => {
                    let count: usize = msg_send![&*langs, count];
                    (0..count)
                        .map(|index| {
                            let item: Retained<NSString> = msg_send![&*langs, objectAtIndex: index];
                            item.to_string()
                        })
                        .collect()
                }
                None => Vec::new(),
            }
        };
        select_recognition_languages(&supported, &preferred)
    })
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
struct OwnedCgImage(*const std::ffi::c_void);

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
impl Drop for OwnedCgImage {
    fn drop(&mut self) {
        unsafe extern "C" {
            fn CFRelease(cf: *const std::ffi::c_void);
        }
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
unsafe fn create_downsampled_cg_image(
    source: &objc2_image_io::CGImageSource,
    max_edge: u32,
) -> Option<OwnedCgImage> {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_core_foundation::CFString;
    use objc2_image_io::{
        kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
        kCGImageSourceShouldCache, kCGImageSourceShouldCacheImmediately,
        kCGImageSourceThumbnailMaxPixelSize,
    };
    unsafe extern "C" {
        fn CGImageSourceCreateThumbnailAtIndex(
            source: *const std::ffi::c_void,
            index: usize,
            options: *const std::ffi::c_void,
        ) -> *const std::ffi::c_void;
    }
    let thumb_options: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
    let yes: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: true];
    let no: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: false];
    let max_num: Retained<AnyObject> =
        msg_send![class!(NSNumber), numberWithUnsignedInt: max_edge.max(1)];
    let _: () = msg_send![
        &*thumb_options,
        setObject: &*yes,
        forKey: &*(kCGImageSourceCreateThumbnailFromImageAlways as *const CFString).cast::<AnyObject>()
    ];
    let _: () = msg_send![
        &*thumb_options,
        setObject: &*yes,
        forKey: &*(kCGImageSourceCreateThumbnailWithTransform as *const CFString).cast::<AnyObject>()
    ];
    let _: () = msg_send![
        &*thumb_options,
        setObject: &*max_num,
        forKey: &*(kCGImageSourceThumbnailMaxPixelSize as *const CFString).cast::<AnyObject>()
    ];
    let _: () = msg_send![
        &*thumb_options,
        setObject: &*no,
        forKey: &*(kCGImageSourceShouldCache as *const CFString).cast::<AnyObject>()
    ];
    let _: () = msg_send![
        &*thumb_options,
        setObject: &*no,
        forKey: &*(kCGImageSourceShouldCacheImmediately as *const CFString).cast::<AnyObject>()
    ];
    let img = CGImageSourceCreateThumbnailAtIndex(
        (source as *const objc2_image_io::CGImageSource).cast(),
        0,
        (&*thumb_options as *const AnyObject).cast(),
    );
    (!img.is_null()).then_some(OwnedCgImage(img))
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
#[derive(Clone, Copy)]
enum ImageInput<'a> {
    Bytes(&'a [u8]),
    Path(&'a std::path::Path),
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
fn validate_worker_image_path(path: &std::path::Path) -> Result<u64, String> {
    let raw = path.to_str().ok_or("ocr_invalid_image")?;
    if raw.is_empty() || raw.contains('\0') || !path.is_absolute() {
        return Err("ocr_invalid_image".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|_| "ocr_invalid_image")?;
    if meta.file_type().is_symlink() || !meta.is_file() || nami::clipboard::is_dataless_file(&meta)
    {
        return Err("ocr_invalid_image".into());
    }
    let len = meta.len();
    if len == 0 {
        return Err("ocr_invalid_image".into());
    }
    if len > MAX_ENCODED_BYTES as u64 {
        return Err("ocr_image_limit".into());
    }
    Ok(len)
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
fn with_vision_handler<T>(
    input: ImageInput<'_>,
    max_pixels: u64,
    max_decoded_bytes: u64,
    run: impl FnOnce(&objc2_vision::VNImageRequestHandler) -> Result<T, String>,
) -> Result<T, String> {
    use objc2::{
        class, msg_send,
        rc::{autoreleasepool, Retained},
        runtime::AnyObject,
        AnyThread,
    };
    use objc2_core_foundation::{
        CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL,
    };
    use objc2_foundation::{NSData, NSDictionary, NSString, NSURL};
    use objc2_image_io::{
        kCGImagePropertyDepth, kCGImagePropertyOrientation, kCGImagePropertyPixelHeight,
        kCGImagePropertyPixelWidth, kCGImageSourceShouldCache, CGImagePropertyOrientation,
        CGImageSource, CGImageSourceStatus,
    };
    use objc2_vision::VNImageRequestHandler;

    match input {
        ImageInput::Bytes(bytes) => {
            if bytes.is_empty() {
                return Err("ocr_invalid_image".into());
            }
            if bytes.len() > MAX_ENCODED_BYTES {
                return Err("ocr_image_limit".into());
            }
        }
        ImageInput::Path(path) => {
            validate_worker_image_path(path)?;
        }
    }

    autoreleasepool(|_| {
        // Disable ImageIO caching while probing metadata so no decoded pixel buffer is retained.
        let source_options: Retained<AnyObject> =
            unsafe { msg_send![class!(NSMutableDictionary), dictionary] };
        let no: Retained<AnyObject> = unsafe { msg_send![class!(NSNumber), numberWithBool: false] };
        unsafe {
            let key: &AnyObject = &*(kCGImageSourceShouldCache as *const CFString).cast();
            let _: () = msg_send![&*source_options, setObject: &*no, forKey: key];
        }
        let options_cf: &CFDictionary =
            unsafe { &*(&*source_options as *const AnyObject).cast::<CFDictionary>() };

        let mut retained_data: Option<Retained<NSData>> = None;
        let source = match input {
            ImageInput::Bytes(bytes) => {
                // Zero-copy view into `bytes`; `source`, `handler`, and `data` all drop strictly inside
                // this autoreleasepool before `bytes` can be mutated or freed.
                let data: Retained<NSData> = unsafe {
                    msg_send![
                        class!(NSData),
                        dataWithBytesNoCopy: bytes.as_ptr() as *mut std::ffi::c_void,
                        length: bytes.len(),
                        freeWhenDone: false
                    ]
                };
                let cf_data: &CFData = unsafe { &*(&*data as *const NSData).cast::<CFData>() };
                let src = unsafe { CGImageSource::with_data(cf_data, Some(options_cf)) }
                    .ok_or("ocr_invalid_image")?;
                retained_data = Some(data);
                src
            }
            ImageInput::Path(path) => {
                let url = CFURL::from_file_path(path).ok_or("ocr_invalid_image")?;
                unsafe { CGImageSource::with_url(&url, Some(options_cf)) }
                    .ok_or("ocr_invalid_image")?
            }
        };
        if unsafe { source.status() } != CGImageSourceStatus::StatusComplete
            || unsafe { source.count() } == 0
        {
            return Err("ocr_invalid_image".into());
        }
        let properties =
            unsafe { source.properties_at_index(0, None) }.ok_or("ocr_invalid_image")?;
        // ImageIO property dictionaries have CFString keys and CFType values.
        let properties: CFRetained<CFDictionary<CFString, CFType>> =
            unsafe { CFRetained::cast_unchecked(properties) };
        let number = |key: &CFString| {
            properties
                .get(key)
                .and_then(|value| value.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64))
        };
        let width = number(unsafe { kCGImagePropertyPixelWidth }).ok_or("ocr_invalid_image")?;
        let height = number(unsafe { kCGImagePropertyPixelHeight }).ok_or("ocr_invalid_image")?;
        let depth = number(unsafe { kCGImagePropertyDepth }).unwrap_or(8);
        validate_dimensions_with_limits(width, height, depth, max_pixels, max_decoded_bytes)?;
        let orientation = number(unsafe { kCGImagePropertyOrientation }).unwrap_or(1);
        let orientation = match orientation {
            1 => CGImagePropertyOrientation::Up,
            2 => CGImagePropertyOrientation::UpMirrored,
            3 => CGImagePropertyOrientation::Down,
            4 => CGImagePropertyOrientation::DownMirrored,
            5 => CGImagePropertyOrientation::LeftMirrored,
            6 => CGImagePropertyOrientation::Right,
            7 => CGImagePropertyOrientation::RightMirrored,
            8 => CGImagePropertyOrientation::Left,
            _ => return Err("ocr_invalid_image".into()),
        };
        let downsample_edge = compute_ocr_downsample_max_edge(width, height);
        let downsampled = downsample_edge
            .and_then(|max_edge| unsafe { create_downsampled_cg_image(&source, max_edge) });
        drop(properties);
        drop(source);
        drop(source_options);
        let handler: Retained<VNImageRequestHandler> = if let Some(ref cg_image) = downsampled {
            unsafe {
                let empty_opts: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
                msg_send![
                    VNImageRequestHandler::alloc(),
                    initWithCGImage: cg_image.0,
                    options: &*empty_opts
                ]
            }
        } else {
            match input {
                ImageInput::Bytes(_) => {
                    let data = retained_data.as_ref().ok_or("ocr_invalid_image")?;
                    unsafe {
                        VNImageRequestHandler::initWithData_orientation_options(
                            VNImageRequestHandler::alloc(),
                            data,
                            orientation,
                            &NSDictionary::new(),
                        )
                    }
                }
                ImageInput::Path(path) => {
                    let path_str = path.to_str().ok_or("ocr_invalid_image")?;
                    let ns_url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
                    unsafe {
                        let empty_opts: Retained<AnyObject> =
                            msg_send![class!(NSDictionary), dictionary];
                        msg_send![
                            VNImageRequestHandler::alloc(),
                            initWithURL: &*ns_url,
                            orientation: orientation,
                            options: &*empty_opts
                        ]
                    }
                }
            }
        };
        let result = run(&handler);
        drop(handler);
        drop(downsampled);
        drop(retained_data);
        result
    })
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
// Vision performs synchronously; callers must use their bounded background worker.
fn recognize_image_text_in_process_input(
    input: ImageInput<'_>,
    manual: bool,
) -> Result<String, String> {
    use objc2_foundation::{NSArray, NSString};
    use objc2_vision::{VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel};

    let (max_pixels, max_decoded_bytes) = if manual {
        (MAX_MANUAL_PIXELS, MAX_MANUAL_DECODED_BYTES)
    } else {
        (MAX_AUTO_PIXELS, MAX_AUTO_DECODED_BYTES)
    };
    let recognized = with_vision_handler(input, max_pixels, max_decoded_bytes, |handler| {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(false);
        request.setAutomaticallyDetectsLanguage(true);
        let preferred = cached_recognition_languages(&request);
        if !preferred.is_empty() {
            let languages: Vec<_> = preferred
                .iter()
                .map(|tag| NSString::from_str(tag))
                .collect();
            request.setRecognitionLanguages(&NSArray::from_retained_slice(&languages));
        }
        request.setMinimumTextHeight(0.0);
        let requests = NSArray::from_slice(&[request.as_ref() as &VNRequest]);
        handler
            .performRequests_error(&requests)
            .map_err(|_| "ocr_recognition_failed")?;
        let observations = request.results().ok_or("ocr_recognition_failed")?;
        Ok(observations
            .iter()
            .filter_map(|observation| observation.topCandidates(1).firstObject())
            .map(|candidate| candidate.string().to_string())
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n"))
    })?;
    Ok(normalize_non_cjk_fullwidth_punctuation(recognized))
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
fn recognize_image_text_in_process(bytes: &[u8]) -> Result<String, String> {
    recognize_image_text_in_process_input(ImageInput::Bytes(bytes), true)
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
fn detect_image_qr_codes_in_process(bytes: &[u8]) -> Result<Vec<String>, String> {
    detect_image_qr_codes_in_process_input(ImageInput::Bytes(bytes))
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
fn detect_image_qr_codes_in_process_input(input: ImageInput<'_>) -> Result<Vec<String>, String> {
    use objc2::{
        class, msg_send,
        rc::{autoreleasepool, Retained},
        runtime::AnyObject,
    };
    use objc2_core_foundation::{
        CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL,
    };
    use objc2_foundation::{ns_string, NSData, NSString};
    use objc2_image_io::{
        kCGImagePropertyDepth, kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
        kCGImageSourceShouldCache, CGImageSource, CGImageSourceStatus,
    };

    match input {
        ImageInput::Bytes(bytes) => {
            if bytes.is_empty() {
                return Err("ocr_invalid_image".into());
            }
            if bytes.len() > MAX_ENCODED_BYTES {
                return Err("ocr_image_limit".into());
            }
        }
        ImageInput::Path(path) => {
            validate_worker_image_path(path)?;
        }
    }

    let result = autoreleasepool(|_| {
        let source_options: Retained<AnyObject> =
            unsafe { msg_send![class!(NSMutableDictionary), dictionary] };
        let no: Retained<AnyObject> = unsafe { msg_send![class!(NSNumber), numberWithBool: false] };
        unsafe {
            let key: &AnyObject = &*(kCGImageSourceShouldCache as *const CFString).cast();
            let _: () = msg_send![&*source_options, setObject: &*no, forKey: key];
        }
        let options_cf: &CFDictionary =
            unsafe { &*(&*source_options as *const AnyObject).cast::<CFDictionary>() };
        let mut retained_data: Option<Retained<NSData>> = None;
        let source = match input {
            ImageInput::Bytes(bytes) => {
                let data: Retained<NSData> = unsafe {
                    msg_send![
                        class!(NSData),
                        dataWithBytesNoCopy: bytes.as_ptr() as *mut std::ffi::c_void,
                        length: bytes.len(),
                        freeWhenDone: false
                    ]
                };
                let cf_data: &CFData = unsafe { &*(&*data as *const NSData).cast::<CFData>() };
                let src = unsafe { CGImageSource::with_data(cf_data, Some(options_cf)) }
                    .ok_or("ocr_invalid_image")?;
                retained_data = Some(data);
                src
            }
            ImageInput::Path(path) => {
                let url = CFURL::from_file_path(path).ok_or("ocr_invalid_image")?;
                unsafe { CGImageSource::with_url(&url, Some(options_cf)) }
                    .ok_or("ocr_invalid_image")?
            }
        };
        if unsafe { source.status() } != CGImageSourceStatus::StatusComplete
            || unsafe { source.count() } == 0
        {
            return Err("ocr_invalid_image".into());
        }
        let properties =
            unsafe { source.properties_at_index(0, None) }.ok_or("ocr_invalid_image")?;
        let properties: CFRetained<CFDictionary<CFString, CFType>> =
            unsafe { CFRetained::cast_unchecked(properties) };
        let number = |key: &CFString| {
            properties
                .get(key)
                .and_then(|value| value.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64))
        };
        let width = number(unsafe { kCGImagePropertyPixelWidth }).ok_or("ocr_invalid_image")?;
        let height = number(unsafe { kCGImagePropertyPixelHeight }).ok_or("ocr_invalid_image")?;
        let depth = number(unsafe { kCGImagePropertyDepth }).unwrap_or(8);
        validate_dimensions(width, height, depth)?;
        let target_edge = (width.max(height) as u64).min(u64::from(MAX_QR_INPUT_EDGE)) as u32;
        let cg_image = unsafe { create_downsampled_cg_image(&source, target_edge) }
            .ok_or("ocr_invalid_image")?;
        drop(properties);
        drop(source);
        drop(source_options);
        drop(retained_data);

        // Reuse one CPU-only CoreImage CIDetector per short-lived worker thread so QR checks
        // never initialize Metal or reallocate CIContext/CIDetector on every invocation.
        thread_local! {
            static QR_DETECTOR: std::cell::OnceCell<Option<Retained<AnyObject>>> =
                const { std::cell::OnceCell::new() };
        }
        unsafe {
            let ci_image: Option<Retained<AnyObject>> = msg_send![
                class!(CIImage),
                imageWithCGImage: cg_image.0
            ];
            let Some(ci_image) = ci_image else {
                return Ok(Vec::new());
            };
            let results = QR_DETECTOR.with(|cell| {
                let detector = cell.get_or_init(|| {
                    let ctx_opts: Retained<AnyObject> =
                        msg_send![class!(NSMutableDictionary), dictionary];
                    let yes: Retained<AnyObject> =
                        msg_send![class!(NSNumber), numberWithBool: true];
                    let no: Retained<AnyObject> =
                        msg_send![class!(NSNumber), numberWithBool: false];
                    let ns_null: Retained<AnyObject> = msg_send![class!(NSNull), null];
                    let _: () = msg_send![
                        &*ctx_opts,
                        setObject: &*yes,
                        forKey: ns_string!("use_software_renderer")
                    ];
                    let _: () = msg_send![
                        &*ctx_opts,
                        setObject: &*no,
                        forKey: ns_string!("cache_intermediates")
                    ];
                    let _: () = msg_send![
                        &*ctx_opts,
                        setObject: &*ns_null,
                        forKey: ns_string!("working_color_space")
                    ];
                    let ci_context: Option<Retained<AnyObject>> = msg_send![
                        class!(CIContext),
                        contextWithOptions: &*ctx_opts
                    ];
                    let detector_opts: Retained<AnyObject> =
                        msg_send![class!(NSMutableDictionary), dictionary];
                    let _: () = msg_send![
                        &*detector_opts,
                        setObject: ns_string!("CIDetectorAccuracyHigh"),
                        forKey: ns_string!("CIDetectorAccuracy")
                    ];
                    let ctx_ptr: *const AnyObject = ci_context
                        .as_deref()
                        .map_or(std::ptr::null(), |ctx| ctx as *const AnyObject);
                    msg_send![
                        class!(CIDetector),
                        detectorOfType: ns_string!("CIDetectorTypeQRCode"),
                        context: ctx_ptr,
                        options: &*detector_opts
                    ]
                });
                let Some(detector) = detector.as_deref() else {
                    return Vec::new();
                };
                let features: Option<Retained<AnyObject>> =
                    msg_send![detector, featuresInImage: &*ci_image];
                let Some(features) = features else {
                    return Vec::new();
                };
                let count: usize = msg_send![&*features, count];
                let mut results = Vec::new();
                for index in 0..count {
                    let feature: *mut AnyObject = msg_send![&*features, objectAtIndex: index];
                    if feature.is_null() {
                        continue;
                    }
                    let payload: Option<Retained<NSString>> = msg_send![feature, messageString];
                    let Some(payload) = payload else {
                        continue;
                    };
                    let text = payload.to_string();
                    if !text.trim().is_empty() && !results.contains(&text) {
                        results.push(text);
                        if results.len() >= 8 {
                            break;
                        }
                    }
                }
                results
            });
            Ok(results)
        }
    });
    super::release_allocator_memory();
    result
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod worker {
    use super::{
        detect_image_qr_codes_in_process, detect_image_qr_codes_in_process_input,
        recognize_image_text_in_process, recognize_image_text_in_process_input, ImageInput,
        MAX_ENCODED_BYTES,
    };
    use std::io::{self, Read, Write};
    #[cfg(not(test))]
    use std::sync::OnceLock;
    use std::{
        path::Path,
        process::{Child, ChildStdin, Command, Stdio},
        sync::{mpsc, Arc, Condvar, Mutex, PoisonError},
        time::Duration,
    };

    pub(super) const WORKER_ARG: &str = "--nami-vision-worker";
    pub(super) const OP_OCR: u8 = 1;
    pub(super) const OP_QR: u8 = 2;
    pub(super) const OP_OCR_PATH: u8 = 3;
    pub(super) const OP_QR_PATH: u8 = 4;
    pub(super) const OP_OCR_PATH_AUTO: u8 = 5;
    const STATUS_OK: u8 = 0;
    const STATUS_ERR: u8 = 1;
    const STATUS_OK_WILL_EXIT: u8 = 2;
    const STATUS_ERR_WILL_EXIT: u8 = 3;
    const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
    const IDLE_TIMEOUT: Duration = Duration::from_millis(1500);
    #[cfg(not(test))]
    const CALL_TIMEOUT: Duration = Duration::from_secs(30);

    #[cfg(not(test))]
    #[repr(C)]
    struct RUsageInfoV4 {
        ri_uuid: [u8; 16],
        ri_user_time: u64,
        ri_system_time: u64,
        ri_pkg_idle_wkups: u64,
        ri_interrupt_wkups: u64,
        ri_pageins: u64,
        ri_wired_size: u64,
        ri_resident_size: u64,
        ri_phys_footprint: u64,
        _rest: [u64; 27],
    }

    #[cfg(not(test))]
    unsafe extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut RUsageInfoV4) -> i32;
    }

    #[cfg(not(test))]
    fn current_process_phys_footprint() -> Option<u64> {
        let mut info = std::mem::MaybeUninit::<RUsageInfoV4>::zeroed();
        let rc = unsafe { proc_pid_rusage(getpid(), 4, info.as_mut_ptr()) };
        if rc == 0 {
            Some(unsafe { info.assume_init().ri_phys_footprint })
        } else {
            None
        }
    }

    enum CallError {
        Timeout,
        Io,
    }

    type FrameResult = io::Result<Option<(u8, Vec<u8>)>>;

    fn spawn_frame_reader<R: Read + Send + 'static>(
        mut reader: R,
        limit: usize,
    ) -> io::Result<(mpsc::Receiver<FrameResult>, std::thread::JoinHandle<()>)> {
        let (tx, rx) = mpsc::sync_channel(1);
        let handle = std::thread::Builder::new()
            .name("nami-vision-reader".into())
            .spawn(move || loop {
                let frame = read_frame(&mut reader, limit);
                let done = !matches!(frame, Ok(Some(_)));
                if tx.send(frame).is_err() || done {
                    break;
                }
            })?;
        Ok((rx, handle))
    }

    struct WorkerProcess {
        child: Child,
        stdin: Option<ChildStdin>,
        responses: Option<mpsc::Receiver<FrameResult>>,
        reader: Option<std::thread::JoinHandle<()>>,
    }

    impl WorkerProcess {
        fn from_child(mut child: Child) -> Result<Self, String> {
            let stdin = child.stdin.take().ok_or("ocr_recognition_failed")?;
            let stdout = child.stdout.take().ok_or("ocr_recognition_failed")?;
            let (responses, reader) = match spawn_frame_reader(stdout, MAX_RESPONSE_BYTES) {
                Ok(pair) => pair,
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("ocr_recognition_failed".into());
                }
            };
            Ok(Self {
                child,
                stdin: Some(stdin),
                responses: Some(responses),
                reader: Some(reader),
            })
        }

        #[cfg(not(test))]
        fn spawn() -> Result<Self, String> {
            let exe = std::env::current_exe().map_err(|_| "ocr_recognition_failed")?;
            let child = Command::new(exe)
                .arg(WORKER_ARG)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| "ocr_recognition_failed")?;
            Self::from_child(child)
        }

        fn call_with_timeout(
            &mut self,
            op: u8,
            bytes: &[u8],
            timeout: Duration,
        ) -> Result<(Result<Vec<u8>, String>, bool), CallError> {
            // Check liveness before piping up to 64 MiB into a child that already exited.
            if !matches!(self.child.try_wait(), Ok(None)) {
                return Err(CallError::Io);
            }
            let stdin = self.stdin.as_mut().ok_or(CallError::Io)?;
            write_frame(stdin, op, bytes).map_err(|_| CallError::Io)?;
            stdin.flush().map_err(|_| CallError::Io)?;
            let responses = self.responses.as_ref().ok_or(CallError::Io)?;
            let frame = match responses.recv_timeout(timeout) {
                Ok(result) => result.map_err(|_| CallError::Io)?,
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(CallError::Timeout),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(CallError::Io),
            };
            let Some((status, body)) = frame else {
                return Err(CallError::Io);
            };
            let will_exit = matches!(status, STATUS_OK_WILL_EXIT | STATUS_ERR_WILL_EXIT);
            if matches!(status, STATUS_OK | STATUS_OK_WILL_EXIT) {
                Ok((Ok(body), will_exit))
            } else {
                let code =
                    String::from_utf8(body).unwrap_or_else(|_| "ocr_recognition_failed".into());
                Ok((Err(code), will_exit))
            }
        }

        fn join_reader(&mut self) {
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }

        fn terminate_and_join(&mut self) {
            self.stdin.take();
            drop(self.responses.take());
            if matches!(self.child.try_wait(), Ok(None)) {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
            self.join_reader();
        }

        fn kill_now(mut self) {
            self.terminate_and_join();
        }

        fn shutdown(mut self) {
            self.stdin.take();
            drop(self.responses.take());
            for _ in 0..20 {
                match self.child.try_wait() {
                    Ok(Some(_)) => {
                        self.join_reader();
                        return;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(15)),
                    Err(_) => break,
                }
            }
            self.terminate_and_join();
        }
    }

    impl Drop for WorkerProcess {
        fn drop(&mut self) {
            self.terminate_and_join();
        }
    }

    pub(super) fn write_frame(writer: &mut impl Write, tag: u8, body: &[u8]) -> io::Result<()> {
        let len = u32::try_from(body.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
        let mut header = [0u8; 5];
        header[0] = tag;
        header[1..5].copy_from_slice(&len.to_be_bytes());
        writer.write_all(&header)?;
        writer.write_all(body)
    }

    pub(super) fn read_frame(
        reader: &mut impl Read,
        limit: usize,
    ) -> io::Result<Option<(u8, Vec<u8>)>> {
        let mut first = [0u8; 1];
        match reader.read_exact(&mut first) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(error) => return Err(error),
        }
        let mut len_buf = [0u8; 4];
        reader.read_exact(&mut len_buf)?;
        let len = u32::from_be_bytes(len_buf) as usize;
        if len > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "frame exceeds limit",
            ));
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body)?;
        Ok(Some((first[0], body)))
    }

    #[derive(Default)]
    struct PoolState {
        worker: Option<WorkerProcess>,
        generation: u64,
        busy: bool,
        shutting_down: bool,
    }

    struct WorkerPool {
        call_lock: Mutex<()>,
        state: Arc<(Mutex<PoolState>, Condvar)>,
        reaper: Option<std::thread::JoinHandle<()>>,
    }

    impl WorkerPool {
        fn new() -> Self {
            let state = Arc::new((Mutex::new(PoolState::default()), Condvar::new()));
            let reaper_state = Arc::clone(&state);
            let reaper = std::thread::Builder::new()
                .name("nami-vision-reaper".into())
                .spawn(move || {
                    let (lock, condvar) = &*reaper_state;
                    let mut guard = nami::lock_or_recover(lock);
                    loop {
                        while !guard.shutting_down && (guard.worker.is_none() || guard.busy) {
                            guard = condvar.wait(guard).unwrap_or_else(PoisonError::into_inner);
                        }
                        if guard.shutting_down {
                            break;
                        }
                        let seen = guard.generation;
                        let (next, _) = condvar
                            .wait_timeout(guard, IDLE_TIMEOUT)
                            .unwrap_or_else(PoisonError::into_inner);
                        guard = next;
                        if guard.shutting_down {
                            break;
                        }
                        if !guard.busy && guard.generation == seen {
                            if let Some(worker) = guard.worker.take() {
                                drop(guard);
                                worker.shutdown();
                                guard = nami::lock_or_recover(lock);
                            }
                        }
                    }
                })
                .ok();
            Self {
                call_lock: Mutex::new(()),
                state,
                reaper,
            }
        }

        #[cfg(not(test))]
        fn execute(&self, op: u8, bytes: &[u8]) -> Result<Vec<u8>, String> {
            self.execute_with(op, bytes, CALL_TIMEOUT, WorkerProcess::spawn)
        }

        fn execute_with(
            &self,
            op: u8,
            bytes: &[u8],
            timeout: Duration,
            mut spawn: impl FnMut() -> Result<WorkerProcess, String>,
        ) -> Result<Vec<u8>, String> {
            let _serial = nami::lock_or_recover(&self.call_lock);
            let (lock, condvar) = &*self.state;
            let mut active = {
                let mut guard = nami::lock_or_recover(lock);
                guard.busy = true;
                guard.worker.take()
            };
            let mut result = None;
            for attempt in 0..2 {
                let mut process = match active.take() {
                    Some(existing) => existing,
                    None => match spawn() {
                        Ok(process) => process,
                        Err(err) => {
                            result = Some(Err(err));
                            break;
                        }
                    },
                };
                match process.call_with_timeout(op, bytes, timeout) {
                    Ok((response, will_exit)) => {
                        if will_exit {
                            process.shutdown();
                        } else {
                            active = Some(process);
                        }
                        result = Some(response);
                        break;
                    }
                    Err(CallError::Timeout) => {
                        process.kill_now();
                        result = Some(Err("ocr_timeout".into()));
                        break;
                    }
                    Err(CallError::Io) => {
                        process.shutdown();
                        if attempt == 1 {
                            result = Some(Err("ocr_recognition_failed".into()));
                        }
                    }
                }
            }
            {
                let mut guard = nami::lock_or_recover(lock);
                guard.worker = active;
                guard.busy = false;
                guard.generation = guard.generation.wrapping_add(1);
                condvar.notify_all();
            }
            result.unwrap_or_else(|| Err("ocr_recognition_failed".into()))
        }

        #[cfg(not(test))]
        fn shutdown(&self) {
            let (lock, condvar) = &*self.state;
            let worker = {
                let mut guard = nami::lock_or_recover(lock);
                guard.generation = guard.generation.wrapping_add(1);
                condvar.notify_all();
                guard.worker.take()
            };
            if let Some(worker) = worker {
                worker.shutdown();
            }
        }
    }

    impl Drop for WorkerPool {
        fn drop(&mut self) {
            let (lock, condvar) = &*self.state;
            let worker = {
                let mut guard = nami::lock_or_recover(lock);
                guard.shutting_down = true;
                guard.generation = guard.generation.wrapping_add(1);
                condvar.notify_all();
                guard.worker.take()
            };
            if let Some(worker) = worker {
                worker.shutdown();
            }
            if let Some(reaper) = self.reaper.take() {
                let _ = reaper.join();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn test_hung_worker_timeout() {
        struct BlockingReader {
            gate: Arc<(Mutex<bool>, Condvar)>,
        }
        impl Read for BlockingReader {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                let (lock, cvar) = &*self.gate;
                let mut closed = nami::lock_or_recover(lock);
                while !*closed {
                    closed = cvar.wait(closed).unwrap_or_else(PoisonError::into_inner);
                }
                Ok(0)
            }
        }

        // 1. Reader-channel timeout returns Timeout when pipe produces no frame before deadline.
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (rx, handle) = spawn_frame_reader(
            BlockingReader {
                gate: Arc::clone(&gate),
            },
            MAX_RESPONSE_BYTES,
        )
        .unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(25)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        {
            let (lock, cvar) = &*gate;
            *nami::lock_or_recover(lock) = true;
            cvar.notify_all();
        }
        handle.join().unwrap();

        // 2. WorkerPool::execute_with times out on a hung child, kills/drops it (*guard = None),
        //    and returns Err("ocr_timeout") without blocking call_lock or leaving the child alive.
        let pool = WorkerPool::new();
        let child_stderr = Arc::new(Mutex::new(None));
        let stderr_slot = Arc::clone(&child_stderr);
        let started = std::time::Instant::now();
        let outcome = pool.execute_with(OP_OCR, b"ping", Duration::from_millis(40), || {
            let mut child = Command::new("/bin/sleep")
                .arg("30")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|_| "spawn_failed".to_owned())?;
            *nami::lock_or_recover(&stderr_slot) = child.stderr.take();
            WorkerProcess::from_child(child)
        });
        assert_eq!(outcome, Err("ocr_timeout".into()));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "hung worker timeout took too long: {:?}",
            started.elapsed()
        );
        {
            let guard = nami::lock_or_recover(&pool.state.0);
            assert!(
                guard.worker.is_none(),
                "hung worker must be dropped (*guard = None)"
            );
            assert!(!guard.busy);
        }
        // Verify the child was actually killed by confirming its stderr reaches EOF immediately.
        let mut stderr = nami::lock_or_recover(&child_stderr).take().unwrap();
        let mut buf = Vec::new();
        stderr.read_to_end(&mut buf).unwrap();
        assert!(buf.is_empty());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "hung child process was not terminated immediately"
        );
    }

    #[cfg(test)]
    pub(super) fn test_buffered_unread_frame_cleanup() {
        for mode in ["kill_now", "shutdown", "drop"] {
            let child = Command::new("/bin/cat")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let mut worker = WorkerProcess::from_child(child).unwrap();
            {
                let stdin = worker.stdin.as_mut().unwrap();
                // Write two frames so frame 1 fills sync_channel(1) and frame 2 blocks reader on tx.send.
                write_frame(stdin, STATUS_OK, b"buffered-1").unwrap();
                write_frame(stdin, STATUS_OK, b"buffered-2").unwrap();
                stdin.flush().unwrap();
            }
            // Give the reader thread a brief window to buffer frame 1 and block sending frame 2.
            std::thread::sleep(Duration::from_millis(30));

            let (done_tx, done_rx) = mpsc::sync_channel(1);
            std::thread::spawn(move || {
                match mode {
                    "kill_now" => worker.kill_now(),
                    "shutdown" => worker.shutdown(),
                    _ => drop(worker),
                }
                let _ = done_tx.send(());
            });
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap_or_else(|_| {
                    panic!("{mode} deadlocked while reader had an unread buffered frame")
                });
        }
    }

    #[cfg(not(test))]
    fn pool() -> &'static WorkerPool {
        static POOL: OnceLock<WorkerPool> = OnceLock::new();
        POOL.get_or_init(WorkerPool::new)
    }

    #[cfg(not(test))]
    pub(super) fn call_worker(op: u8, bytes: &[u8]) -> Result<Vec<u8>, String> {
        if bytes.is_empty() {
            return Err("ocr_invalid_image".into());
        }
        if bytes.len() > MAX_ENCODED_BYTES {
            return Err("ocr_image_limit".into());
        }
        pool().execute(op, bytes)
    }

    #[cfg(not(test))]
    pub(super) fn call_worker_path(op: u8, path: &Path) -> Result<Vec<u8>, String> {
        let raw = path.to_str().ok_or("ocr_invalid_image")?;
        if raw.is_empty() || raw.contains('\0') || !path.is_absolute() {
            return Err("ocr_invalid_image".into());
        }
        pool().execute(op, raw.as_bytes())
    }

    pub(super) fn shutdown() {
        #[cfg(not(test))]
        pool().shutdown();
    }

    pub(super) fn run_stdio_loop(
        reader: &mut impl Read,
        writer: &mut impl Write,
    ) -> io::Result<()> {
        while let Some((op, bytes)) = read_frame(reader, MAX_ENCODED_BYTES)? {
            let outcome: Result<Vec<u8>, String> = match op {
                OP_OCR => recognize_image_text_in_process(&bytes).and_then(|text| {
                    serde_json::to_vec(&text).map_err(|_| "ocr_recognition_failed".into())
                }),
                OP_QR => detect_image_qr_codes_in_process(&bytes).and_then(|codes| {
                    serde_json::to_vec(&codes).map_err(|_| "ocr_recognition_failed".into())
                }),
                OP_OCR_PATH | OP_OCR_PATH_AUTO => std::str::from_utf8(&bytes)
                    .map_err(|_| "ocr_invalid_image".to_owned())
                    .and_then(|path| {
                        recognize_image_text_in_process_input(
                            ImageInput::Path(Path::new(path)),
                            op == OP_OCR_PATH,
                        )
                    })
                    .and_then(|text| {
                        serde_json::to_vec(&text).map_err(|_| "ocr_recognition_failed".into())
                    }),
                OP_QR_PATH => std::str::from_utf8(&bytes)
                    .map_err(|_| "ocr_invalid_image".to_owned())
                    .and_then(|path| {
                        detect_image_qr_codes_in_process_input(ImageInput::Path(Path::new(path)))
                    })
                    .and_then(|codes| {
                        serde_json::to_vec(&codes).map_err(|_| "ocr_recognition_failed".into())
                    }),
                _ => Err("ocr_recognition_failed".into()),
            };
            drop(bytes);
            // Always ask libmalloc to return empty pages after every Vision invocation, not only
            // for >1 MB inputs, so Vision's internal temporary buffers do not accumulate.
            super::super::release_allocator_memory();
            #[cfg(not(test))]
            let will_exit = current_process_phys_footprint()
                .is_some_and(|bytes| bytes > super::WORKER_MEMORY_RECYCLE_BYTES);
            #[cfg(test)]
            let will_exit = false;
            match outcome {
                Ok(body) => write_frame(
                    writer,
                    if will_exit {
                        STATUS_OK_WILL_EXIT
                    } else {
                        STATUS_OK
                    },
                    &body,
                )?,
                Err(code) => write_frame(
                    writer,
                    if will_exit {
                        STATUS_ERR_WILL_EXIT
                    } else {
                        STATUS_ERR
                    },
                    code.as_bytes(),
                )?,
            }
            writer.flush()?;
            if will_exit {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn is_local_volume_path(path: &std::path::Path) -> bool {
    use objc2::{
        class, msg_send,
        rc::{autoreleasepool, Retained},
        runtime::AnyObject,
    };
    use objc2_foundation::{NSString, NSURL};

    let Some(raw) = path.to_str() else {
        return false;
    };
    if raw.is_empty() || raw.contains('\0') || !path.is_absolute() {
        return false;
    }

    unsafe extern "C" {
        static NSURLVolumeIsLocalKey: &'static NSString;
    }

    autoreleasepool(|_| {
        let ns_url = NSURL::fileURLWithPath(&NSString::from_str(raw));
        let mut value: *mut AnyObject = std::ptr::null_mut();
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let ok: bool = unsafe {
            msg_send![
                &*ns_url,
                getResourceValue: &mut value,
                forKey: NSURLVolumeIsLocalKey,
                error: &mut error
            ]
        };
        if !ok || value.is_null() {
            return false;
        }
        let retained: Option<Retained<AnyObject>> = unsafe { Retained::retain(value) };
        let Some(obj) = retained else {
            return false;
        };
        let is_number: bool = unsafe { msg_send![&*obj, isKindOfClass: class!(NSNumber)] };
        if !is_number {
            return false;
        }
        unsafe { msg_send![&*obj, boolValue] }
    })
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn is_local_volume_path(_path: &std::path::Path) -> bool {
    true
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn maybe_run_vision_worker() -> Option<i32> {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == worker::WORKER_ARG)
    {
        let mut stdin = std::io::stdin().lock();
        let mut stdout = std::io::stdout().lock();
        let status = match worker::run_stdio_loop(&mut stdin, &mut stdout) {
            Ok(()) => 0,
            Err(_) => 1,
        };
        return Some(status);
    }
    None
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn shutdown_vision_worker() {
    worker::shutdown();
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn recognize_image_text(bytes: &[u8]) -> Result<String, String> {
    #[cfg(test)]
    {
        recognize_image_text_in_process(bytes)
    }
    #[cfg(not(test))]
    {
        let body = worker::call_worker(worker::OP_OCR, bytes)?;
        serde_json::from_slice(&body).map_err(|_| "ocr_recognition_failed".into())
    }
}

#[cfg(all(test, target_os = "macos", not(feature = "portable-ui")))]
pub fn detect_image_qr_codes(bytes: &[u8]) -> Result<Vec<String>, String> {
    detect_image_qr_codes_in_process(bytes)
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn recognize_image_text_from_path(path: &std::path::Path) -> Result<String, String> {
    #[cfg(test)]
    {
        recognize_image_text_in_process_input(ImageInput::Path(path), true)
    }
    #[cfg(not(test))]
    {
        let body = worker::call_worker_path(worker::OP_OCR_PATH, path)?;
        serde_json::from_slice(&body).map_err(|_| "ocr_recognition_failed".into())
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn recognize_image_text_from_path_auto(path: &std::path::Path) -> Result<String, String> {
    #[cfg(test)]
    {
        recognize_image_text_in_process_input(ImageInput::Path(path), false)
    }
    #[cfg(not(test))]
    {
        let body = worker::call_worker_path(worker::OP_OCR_PATH_AUTO, path)?;
        serde_json::from_slice(&body).map_err(|_| "ocr_recognition_failed".into())
    }
}

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub fn detect_image_qr_codes_from_path(path: &std::path::Path) -> Result<Vec<String>, String> {
    #[cfg(test)]
    {
        detect_image_qr_codes_in_process_input(ImageInput::Path(path))
    }
    #[cfg(not(test))]
    {
        let body = worker::call_worker_path(worker::OP_QR_PATH, path)?;
        serde_json::from_slice(&body).map_err(|_| "ocr_recognition_failed".into())
    }
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn maybe_run_vision_worker() -> Option<i32> {
    None
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn shutdown_vision_worker() {}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn recognize_image_text(_bytes: &[u8]) -> Result<String, String> {
    Err("platform_unavailable".into())
}

#[cfg(all(test, any(not(target_os = "macos"), feature = "portable-ui")))]
pub fn detect_image_qr_codes(_bytes: &[u8]) -> Result<Vec<String>, String> {
    Err("platform_unavailable".into())
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn recognize_image_text_from_path(_path: &std::path::Path) -> Result<String, String> {
    Err("platform_unavailable".into())
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn recognize_image_text_from_path_auto(_path: &std::path::Path) -> Result<String, String> {
    Err("platform_unavailable".into())
}

#[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
pub fn detect_image_qr_codes_from_path(_path: &std::path::Path) -> Result<Vec<String>, String> {
    Err("platform_unavailable".into())
}

#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
fn validate_dimensions_with_limits(
    width: i64,
    height: i64,
    depth: i64,
    max_pixels: u64,
    max_decoded_bytes: u64,
) -> Result<(), String> {
    if width <= 0 || height <= 0 || depth <= 0 {
        return Err("ocr_invalid_image".into());
    }
    let pixels = (width as u64).checked_mul(height as u64);
    let bytes = pixels.and_then(|pixels| pixels.checked_mul((depth as u64).div_ceil(8) * 4));
    if pixels.is_none_or(|pixels| pixels > max_pixels)
        || bytes.is_none_or(|bytes| bytes > max_decoded_bytes)
    {
        return Err("ocr_image_limit".into());
    }
    Ok(())
}

#[cfg(any(all(target_os = "macos", not(feature = "portable-ui")), test))]
fn validate_dimensions(width: i64, height: i64, depth: i64) -> Result<(), String> {
    validate_dimensions_with_limits(
        width,
        height,
        depth,
        MAX_AUTO_PIXELS,
        MAX_AUTO_DECODED_BYTES,
    )
}

#[cfg(all(
    any(test, feature = "ui-tests"),
    target_os = "macos",
    not(feature = "portable-ui")
))]
pub fn synthetic_qr_png(payload: &str) -> Vec<u8> {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::{ns_string, NSData};
    unsafe {
        let filter: Retained<AnyObject> =
            msg_send![class!(CIFilter), filterWithName: ns_string!("CIQRCodeGenerator")];
        let data = NSData::with_bytes(payload.as_bytes());
        let _: () = msg_send![&*filter, setValue: &*data, forKey: ns_string!("inputMessage")];
        let _: () = msg_send![
            &*filter,
            setValue: ns_string!("M"),
            forKey: ns_string!("inputCorrectionLevel")
        ];
        let output: Retained<AnyObject> = msg_send![&*filter, outputImage];
        let scale_filter: Retained<AnyObject> =
            msg_send![class!(CIFilter), filterWithName: ns_string!("CILanczosScaleTransform")];
        let _: () = msg_send![&*scale_filter, setValue: &*output, forKey: ns_string!("inputImage")];
        let scale: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithDouble: 8.0f64];
        let _: () = msg_send![&*scale_filter, setValue: &*scale, forKey: ns_string!("inputScale")];
        let scaled: Retained<AnyObject> = msg_send![&*scale_filter, outputImage];
        let rep: Retained<AnyObject> = msg_send![
            msg_send![class!(NSCIImageRep), alloc],
            initWithCIImage: &*scaled
        ];
        let width: isize = msg_send![&*rep, pixelsWide];
        let height: isize = msg_send![&*rep, pixelsHigh];
        let pad = 32usize;
        let total_w = (width.max(1) as usize) + pad * 2;
        let total_h = (height.max(1) as usize) + pad * 2;
        let pixel_bytes = total_w * total_h * 3;
        let mut bmp = vec![255u8; 54 + pixel_bytes];
        bmp[..54].fill(0);
        bmp[..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&((54 + pixel_bytes) as u32).to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&(total_w as i32).to_le_bytes());
        bmp[22..26].copy_from_slice(&(total_h as i32).to_le_bytes());
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
        bmp[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());
        let bmp_data = NSData::with_bytes(&bmp);
        let bitmap: Retained<AnyObject> =
            msg_send![class!(NSBitmapImageRep), imageRepWithData: &*bmp_data];
        let context: Retained<AnyObject> = msg_send![
            class!(NSGraphicsContext),
            graphicsContextWithBitmapImageRep: &*bitmap
        ];
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*context];
        let _: bool = msg_send![
            &*rep,
            drawAtPoint: objc2_foundation::NSPoint::new(pad as f64, pad as f64)
        ];
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
        let properties: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
        let png: Retained<NSData> = msg_send![
            &*bitmap,
            representationUsingType: 4usize,
            properties: &*properties
        ];
        png.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_reject_invalid_dimensions_overflow_and_large_high_depth_images() {
        for (max_px, max_bytes) in [
            (MAX_AUTO_PIXELS, MAX_AUTO_DECODED_BYTES),
            (MAX_MANUAL_PIXELS, MAX_MANUAL_DECODED_BYTES),
        ] {
            assert_eq!(
                validate_dimensions_with_limits(0, 12, 8, max_px, max_bytes),
                Err("ocr_invalid_image".into())
            );
            assert_eq!(
                validate_dimensions_with_limits(12, -1, 8, max_px, max_bytes),
                Err("ocr_invalid_image".into())
            );
            assert_eq!(
                validate_dimensions_with_limits(12, 12, 0, max_px, max_bytes),
                Err("ocr_invalid_image".into())
            );
            assert_eq!(
                validate_dimensions_with_limits(i64::MAX, i64::MAX, 8, max_px, max_bytes),
                Err("ocr_image_limit".into())
            );
        }

        // Auto limits reject >20 MP / >80 MiB decoded (including 8K 7680x4320), allow <=20 MP.
        for size in [(7680, 4320, 8), (5000, 5000, 8), (4000, 4000, 16)] {
            assert_eq!(
                validate_dimensions(size.0, size.1, size.2),
                Err("ocr_image_limit".into())
            );
        }
        assert!(validate_dimensions(4000, 4000, 8).is_ok());

        // Manual limits accept 8K (33.18 MP) and 48 MP photos, while capping at 64 MP / 256 MiB decoded.
        assert!(validate_dimensions_with_limits(
            7680,
            4320,
            8,
            MAX_MANUAL_PIXELS,
            MAX_MANUAL_DECODED_BYTES
        )
        .is_ok());
        assert!(validate_dimensions_with_limits(
            8064,
            6048,
            8,
            MAX_MANUAL_PIXELS,
            MAX_MANUAL_DECODED_BYTES
        )
        .is_ok());
        assert_eq!(
            validate_dimensions_with_limits(
                9000,
                8000,
                8,
                MAX_MANUAL_PIXELS,
                MAX_MANUAL_DECODED_BYTES
            ),
            Err("ocr_image_limit".into())
        );
        assert_eq!(
            validate_dimensions_with_limits(
                6000,
                6000,
                16,
                MAX_MANUAL_PIXELS,
                MAX_MANUAL_DECODED_BYTES
            ),
            Err("ocr_image_limit".into())
        );
    }

    #[test]
    fn recognition_languages_prioritize_cjk_bilingual_fallback_with_traditional_preference() {
        let supported: Vec<String> = ["en-US", "fr-FR", "zh-Hans", "zh-Hant", "ja-JP", "ko-KR"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let prefs = |items: &[&str]| -> Vec<String> {
            items.iter().map(|item| (*item).to_owned()).collect()
        };

        assert_eq!(
            select_recognition_languages(&supported, &prefs(&["en-US"])),
            vec!["zh-Hans", "en-US"]
        );
        assert_eq!(
            select_recognition_languages(&supported, &prefs(&["en-US", "zh-Hans-CN"])),
            vec!["zh-Hans", "en-US"]
        );
        assert_eq!(
            select_recognition_languages(&supported, &prefs(&["zh-Hans-CN", "zh-Hant-TW"])),
            vec!["zh-Hans", "en-US"]
        );
        assert_eq!(
            select_recognition_languages(&supported, &prefs(&["zh-Hant-TW", "en-US"])),
            vec!["zh-Hant", "en-US"]
        );
        assert_eq!(
            select_recognition_languages(&supported, &prefs(&["zh-HK", "zh-Hans-CN"])),
            vec!["zh-Hant", "en-US"]
        );
        assert_eq!(
            select_recognition_languages(&prefs(&["en-US", "zh-Hans"]), &prefs(&["zh-Hant-TW"])),
            vec!["zh-Hans", "en-US"]
        );
        assert!(select_recognition_languages(&[], &prefs(&["zh-Hans-CN"])).is_empty());
        assert_eq!(compute_ocr_downsample_max_edge(1920, 1080), None);
        assert!(
            compute_ocr_downsample_max_edge(3840, 2160).is_some_and(|e| (1500..=2100).contains(&e))
        );
    }

    #[test]
    fn non_cjk_fullwidth_punctuation_guard_fixes_latin_code_without_touching_cjk() {
        assert_eq!(
            normalize_non_cjk_fullwidth_punctuation("HELLO NAMI".into()),
            "HELLO NAMI"
        );
        assert_eq!(
            normalize_non_cjk_fullwidth_punctuation("def fib（n：int）-> int：".into()),
            "def fib(n:int)-> int:"
        );
        assert_eq!(
            normalize_non_cjk_fullwidth_punctuation(
                "fn main（）-> Result<（），String> ｛ Ok（0））｝".into()
            ),
            "fn main()-> Result<(),String> { Ok(0))}"
        );
        assert_eq!(
            normalize_non_cjk_fullwidth_punctuation("Error E247：海浪（剪贴板）测试！".into()),
            "Error E247：海浪（剪贴板）测试！"
        );
        assert_eq!(
            normalize_non_cjk_fullwidth_punctuation("第一章\n（1）2026".into()),
            "第一章\n（1）2026"
        );
        assert_eq!(
            normalize_non_cjk_fullwidth_punctuation("こんにちは（世界）".into()),
            "こんにちは（世界）"
        );
        assert_eq!(
            normalize_non_cjk_fullwidth_punctuation("Café résumé naïve".into()),
            "Café résumé naïve"
        );
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn vision_recognizes_narrow_dark_mixed_cjk_ascii_paths_and_short_commands() {
        let narrow_zh = recognize_image_text(&dark_narrow_bitmap_with_text(
            "/Users/apple/Desktop/Raycast 链接预览抓取机制.md",
            640,
            62,
            22.0,
        ))
        .expect("narrow dark simplified Chinese mixed path OCR succeeds");
        assert!(
            narrow_zh.contains("Raycast")
                && narrow_zh.contains("链接预览抓取机制")
                && narrow_zh.contains(".md"),
            "{narrow_zh:?}"
        );

        let narrow_hant = recognize_image_text(&dark_narrow_bitmap_with_text(
            "/Users/apple/Desktop/Raycast 連結預覽抓取機制.md",
            640,
            62,
            22.0,
        ))
        .expect("narrow dark traditional Chinese mixed path OCR succeeds");
        assert!(
            narrow_hant.contains("Raycast") && narrow_hant.contains("連結預覽抓取機制"),
            "{narrow_hant:?}"
        );

        let short_cmd = recognize_image_text(&dark_narrow_bitmap_with_text(
            "npm run build 构建成功",
            560,
            64,
            24.0,
        ))
        .expect("narrow dark mixed command OCR succeeds");
        assert!(
            short_cmd.contains("build") && short_cmd.contains("构建成功"),
            "{short_cmd:?}"
        );

        let blank_dark = solid_bitmap(640, 160, 36);
        assert_eq!(recognize_image_text(&blank_dark), Ok(String::new()));
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn vision_recognizes_synthetic_text_and_distinguishes_blank_corrupt_and_oversized_images() {
        let blank = bitmap(false);
        assert_eq!(recognize_image_text(&blank), Ok(String::new()));
        let text = recognize_image_text(&bitmap(true)).expect("synthetic text OCR succeeds");
        assert!(text.contains("HELLO") && text.contains("NAMI"), "{text:?}");
        assert_eq!(
            recognize_image_text(b"invalid image"),
            Err("ocr_invalid_image".into())
        );
        assert_eq!(recognize_image_text(&[]), Err("ocr_invalid_image".into()));
        assert_eq!(
            recognize_image_text(&vec![0; MAX_ENCODED_BYTES + 1]),
            Err("ocr_image_limit".into())
        );
        let mut mid_oversized = blank.clone();
        mid_oversized[18..22].copy_from_slice(&5000i32.to_le_bytes());
        mid_oversized[22..26].copy_from_slice(&5000i32.to_le_bytes());
        assert_eq!(
            recognize_image_text_in_process_input(ImageInput::Bytes(&mid_oversized), false),
            Err("ocr_image_limit".into())
        );

        let mut manual_oversized = blank;
        manual_oversized[18..22].copy_from_slice(&9000i32.to_le_bytes());
        manual_oversized[22..26].copy_from_slice(&8000i32.to_le_bytes());
        assert_eq!(
            recognize_image_text(&manual_oversized),
            Err("ocr_image_limit".into())
        );
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn vision_auto_detects_multilingual_synthetic_text() {
        let mixed_zh =
            recognize_image_text(&bitmap_with_text("Error E247: 海浪剪贴板自动索引测试"))
                .expect("synthetic mixed Chinese OCR succeeds");
        assert!(
            mixed_zh.contains("E247") && mixed_zh.contains("海浪"),
            "{mixed_zh:?}"
        );
        let ja = recognize_image_text(&bitmap_with_text("こんにちは世界"))
            .expect("synthetic Japanese OCR succeeds");
        assert!(ja.contains("こんにちは"), "{ja:?}");
        let ko = recognize_image_text(&bitmap_with_text("안녕하세요 세계 테스트"))
            .expect("synthetic Korean OCR succeeds");
        assert!(ko.contains("안녕하세요"), "{ko:?}");
        let fr = recognize_image_text(&bitmap_with_text("Café résumé naïve"))
            .expect("synthetic French OCR succeeds");
        assert!(fr.contains("Café") && fr.contains("résumé"), "{fr:?}");
        let ru = recognize_image_text(&bitmap_with_text("Привет мир тест"))
            .expect("synthetic Russian OCR succeeds");
        assert!(ru.contains("Привет"), "{ru:?}");
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn vision_detects_qr_code_and_handles_blank_and_corrupt_images() {
        let blank = bitmap(false);
        assert_eq!(detect_image_qr_codes(&blank), Ok(Vec::new()));
        assert_eq!(
            detect_image_qr_codes(b"invalid image"),
            Err("ocr_invalid_image".into())
        );
        let qr = synthetic_qr_png("https://example.test/nami-qr");
        let codes = detect_image_qr_codes(&qr).expect("synthetic QR detection succeeds");
        assert_eq!(codes, vec!["https://example.test/nami-qr"]);
    }

    #[cfg(any(not(target_os = "macos"), feature = "portable-ui"))]
    #[test]
    fn unsupported_host_never_attempts_recognition() {
        assert_eq!(
            recognize_image_text(b"image"),
            Err("platform_unavailable".into())
        );
        assert_eq!(
            detect_image_qr_codes(b"image"),
            Err("platform_unavailable".into())
        );
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn vision_worker_stdio_protocol_roundtrips_ocr_qr_and_errors() {
        let mut request = Vec::new();
        worker::write_frame(&mut request, worker::OP_OCR, &bitmap(true)).unwrap();
        worker::write_frame(
            &mut request,
            worker::OP_QR,
            &synthetic_qr_png("https://example.test/worker-qr"),
        )
        .unwrap();
        worker::write_frame(&mut request, worker::OP_OCR, b"corrupt").unwrap();

        let mut reader = std::io::Cursor::new(request);
        let mut response = Vec::new();
        worker::run_stdio_loop(&mut reader, &mut response).unwrap();

        let mut out = std::io::Cursor::new(response);
        let (status, body) = worker::read_frame(&mut out, 1024 * 1024).unwrap().unwrap();
        assert_eq!(status, 0);
        let text: String = serde_json::from_slice(&body).unwrap();
        assert!(text.contains("HELLO") && text.contains("NAMI"), "{text:?}");

        let (status, body) = worker::read_frame(&mut out, 1024 * 1024).unwrap().unwrap();
        assert_eq!(status, 0);
        let codes: Vec<String> = serde_json::from_slice(&body).unwrap();
        assert_eq!(codes, vec!["https://example.test/worker-qr"]);

        let (status, body) = worker::read_frame(&mut out, 1024 * 1024).unwrap().unwrap();
        assert_eq!(status, 1);
        assert_eq!(std::str::from_utf8(&body).unwrap(), "ocr_invalid_image");
        assert!(worker::read_frame(&mut out, 1024).unwrap().is_none());
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn vision_worker_times_out_and_kills_hung_child() {
        worker::test_hung_worker_timeout();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn vision_worker_cleanup_does_not_deadlock_with_unread_buffered_frame() {
        worker::test_buffered_unread_frame_cleanup();
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    fn bitmap(text: bool) -> Vec<u8> {
        if text {
            bitmap_with_text("HELLO NAMI")
        } else {
            blank_bitmap(640, 160)
        }
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    fn blank_bitmap(width: usize, height: usize) -> Vec<u8> {
        solid_bitmap(width, height, 255)
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    fn solid_bitmap(width: usize, height: usize, shade: u8) -> Vec<u8> {
        let pixel_bytes = width * height * 3;
        let mut bytes = vec![shade; 54 + pixel_bytes];
        bytes[..54].fill(0);
        bytes[..2].copy_from_slice(b"BM");
        bytes[2..6].copy_from_slice(&((54 + pixel_bytes) as u32).to_le_bytes());
        bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
        bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
        bytes[18..22].copy_from_slice(&(width as i32).to_le_bytes());
        bytes[22..26].copy_from_slice(&(height as i32).to_le_bytes());
        bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
        bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
        bytes[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());
        bytes
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    fn render_text_png(
        text: &str,
        (width, height): (usize, usize),
        (x, y): (f64, f64),
        font_size: f64,
        dark: bool,
    ) -> Vec<u8> {
        use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
        use objc2_foundation::{ns_string, NSData, NSPoint, NSString};
        let bytes = solid_bitmap(width, height, if dark { 36 } else { 255 });
        unsafe {
            let data = NSData::with_bytes(&bytes);
            let bitmap: Retained<AnyObject> =
                msg_send![class!(NSBitmapImageRep), imageRepWithData: &*data];
            let context: Retained<AnyObject> =
                msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: &*bitmap];
            let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
            let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: &*context];
            let attributes: Retained<AnyObject> =
                msg_send![class!(NSMutableDictionary), dictionary];
            let font: Retained<AnyObject> = if dark {
                msg_send![class!(NSFont), systemFontOfSize: font_size]
            } else {
                msg_send![class!(NSFont), boldSystemFontOfSize: font_size]
            };
            let color: Retained<AnyObject> = if dark {
                msg_send![class!(NSColor), whiteColor]
            } else {
                msg_send![class!(NSColor), blackColor]
            };
            let _: () = msg_send![&*attributes, setObject: &*font, forKey: ns_string!("NSFont")];
            let _: () = msg_send![&*attributes, setObject: &*color, forKey: ns_string!("NSColor")];
            let label = NSString::from_str(text);
            let _: () =
                msg_send![&*label, drawAtPoint: NSPoint::new(x, y), withAttributes: &*attributes];
            let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
            let properties: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
            let png: Retained<NSData> =
                msg_send![&*bitmap, representationUsingType: 4usize, properties: &*properties];
            png.to_vec()
        }
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    fn dark_narrow_bitmap_with_text(
        text: &str,
        width: usize,
        height: usize,
        font_size: f64,
    ) -> Vec<u8> {
        let y = ((height as f64) - font_size) * 0.42;
        render_text_png(text, (width, height), (28.0, y), font_size, true)
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    fn bitmap_with_text(text: &str) -> Vec<u8> {
        render_text_png(text, (1200, 300), (48.0, 120.0), 48.0, false)
    }

    #[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
    #[test]
    fn worker_image_path_validation_rejects_relative_symlink_and_empty_files() {
        assert_eq!(
            validate_worker_image_path(std::path::Path::new("relative.png")).unwrap_err(),
            "ocr_invalid_image"
        );
        let root = std::env::temp_dir().join(format!("nami_p3_ocr_path_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let empty = root.join("empty.png");
        std::fs::write(&empty, b"").unwrap();
        assert_eq!(
            validate_worker_image_path(&empty).unwrap_err(),
            "ocr_invalid_image"
        );
        let real = root.join("real.png");
        let png = bitmap_with_text("Hello Nami");
        std::fs::write(&real, &png).unwrap();
        assert_eq!(validate_worker_image_path(&real).unwrap(), png.len() as u64);

        let link = root.join("link.png");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            validate_worker_image_path(&link).unwrap_err(),
            "ocr_invalid_image"
        );

        let text = recognize_image_text_from_path(&real).unwrap();
        assert!(text.contains("Hello"), "unexpected OCR text: {text:?}");

        let qr_path = root.join("qr.png");
        let qr_png = synthetic_qr_png("https://nami.example/qr-path");
        std::fs::write(&qr_path, &qr_png).unwrap();
        let qr_ocr = recognize_image_text_from_path(&qr_path).unwrap();
        assert!(
            qr_ocr.trim().is_empty(),
            "pure QR code should not produce OCR text: {qr_ocr:?}"
        );
        let qr_codes = detect_image_qr_codes_from_path(&qr_path).unwrap();
        assert_eq!(qr_codes, vec!["https://nami.example/qr-path".to_string()]);

        assert!(is_local_volume_path(&std::env::temp_dir()));
        assert!(!is_local_volume_path(std::path::Path::new("")));
        assert!(!is_local_volume_path(std::path::Path::new("relative.png")));

        let _ = std::fs::remove_dir_all(&root);
    }
}
