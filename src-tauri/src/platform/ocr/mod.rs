// Cargo shares platform OCR dependencies across hosts; portable UI never runs native OCR.
#[cfg(all(target_os = "macos", feature = "portable-ui"))]
use objc2_vision as _;
#[cfg(all(target_os = "windows", feature = "portable-ui"))]
use ocrblaze as _;
#[cfg(all(target_os = "windows", feature = "portable-ui"))]
use ort as _;
#[cfg(all(target_os = "windows", feature = "portable-ui"))]
use rxing as _;
#[cfg(all(target_os = "windows", feature = "portable-ui"))]
use windows_core as _;

#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
mod macos;
#[cfg(all(target_os = "macos", not(feature = "portable-ui")))]
pub use macos::*;

#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
mod windows;
#[cfg(all(target_os = "windows", not(feature = "portable-ui")))]
pub use windows::*;

#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
mod stub;
#[cfg(any(
    not(any(target_os = "macos", target_os = "windows")),
    feature = "portable-ui"
))]
pub use stub::*;

#[allow(dead_code)]
pub(crate) const MAX_ENCODED_BYTES: usize = 64 * 1024 * 1024;
#[allow(dead_code)]
pub(crate) const MAX_AUTO_PIXELS: u64 = 20_000_000;
#[allow(dead_code)]
pub(crate) const MAX_AUTO_DECODED_BYTES: u64 = 80 * 1024 * 1024;
#[allow(dead_code)]
pub(crate) const MAX_MANUAL_PIXELS: u64 = nami::clipboard::MAX_LOCAL_IMAGE_PIXELS;
#[allow(dead_code)]
pub(crate) const MAX_MANUAL_DECODED_BYTES: u64 = 256 * 1024 * 1024;
#[allow(dead_code)]
pub(crate) const MAX_OCR_INPUT_PIXELS: u64 = 2_073_600;
#[allow(dead_code)]
pub(crate) const MAX_QR_INPUT_EDGE: u32 = 1024;

#[allow(dead_code)]
pub(crate) fn compute_ocr_downsample_max_edge(width: i64, height: i64) -> Option<u32> {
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

#[allow(dead_code)]
pub(crate) fn prefers_traditional_chinese(preferred: &[String]) -> bool {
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

/// Builds a compact priority list for OCR engines that support bilingual Han+Latin recognition
/// (e.g. macOS Vision `VNRecognizeTextRequest` or Windows WinRT `OcrEngine`).
#[allow(dead_code)]
pub(crate) fn select_recognition_languages(
    supported: &[String],
    preferred: &[String],
) -> Vec<String> {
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

#[allow(dead_code)]
pub(crate) fn is_cjk_char(ch: char) -> bool {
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

#[allow(dead_code)]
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
/// contains no CJK characters at all (e.g., symbol-dense Latin code lines where the OCR engine
/// fell back to its bilingual tie-breaker). Leaves any CJK document completely untouched.
#[allow(dead_code)]
pub(crate) fn normalize_non_cjk_fullwidth_punctuation(text: String) -> String {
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

#[allow(dead_code)]
pub(crate) fn validate_dimensions_with_limits(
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

#[allow(dead_code)]
pub(crate) fn validate_dimensions(width: i64, height: i64, depth: i64) -> Result<(), String> {
    validate_dimensions_with_limits(
        width,
        height,
        depth,
        MAX_AUTO_PIXELS,
        MAX_AUTO_DECODED_BYTES,
    )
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

    #[cfg(any(
        not(any(target_os = "macos", target_os = "windows")),
        feature = "portable-ui"
    ))]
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
}
