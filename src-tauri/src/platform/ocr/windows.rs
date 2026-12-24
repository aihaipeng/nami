//! Windows OCR backend:
//!
//! 1. **Primary (accuracy-first offline deep learning)**:
//!    PP-OCRv5 hybrid pipeline (`PP-OCRv5_mobile_det.onnx` + `PP-OCRv5_server_rec_fp16.onnx` +
//!    `PP-OCRv5_server_rec_fp16.keys.txt`, ~45.2 MB total) executed locally via ONNX Runtime
//!    (`ort` + `ocrblaze`).
//!    - Lazy-loaded on first OCR request (zero startup delay and zero idle memory).
//!    - Automatically unloaded after `PP_OCR_IDLE_UNLOAD` of inactivity (or on
//!      `shutdown_vision_worker()`) while keeping the single process-wide `ort::Environment`
//!      alive so subsequent requests can reload cleanly.
//!    - Uses WIC (`platform::windows::decode_*_to_bgra_for_ocr`) for bounded, downsampled
//!      decoding and white-matte alpha flattening before feeding BGR pixels to `ocrblaze`.
//! 2. **Automatic fallback**:
//!    WinRT `Windows.Media.Ocr.OcrEngine` whenever PP-OCRv5 models are unavailable or ONNX
//!    Runtime fails to initialize.
//! 3. **Local volume check**:
//!    Win32 `GetDriveTypeW` in `is_local_volume_path` rejects UNC and mapped network drives
//!    (`DRIVE_REMOTE`).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::System::UserProfile::GlobalizationPreferences;
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Com::{CoIncrementMTAUsage, CoInitializeEx, COINIT_MULTITHREADED};

// Win32 GetDriveTypeW constants.
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

// PP-OCRv5 model filenames (hybrid mobile_det + FP16 server_rec, ~45.2 MB total).
const PP_OCR_DET_FILE: &str = "PP-OCRv5_mobile_det.onnx";
const PP_OCR_REC_STEM: &str = "PP-OCRv5_server_rec_fp16";
const PP_OCR_REC_FILE: &str = "PP-OCRv5_server_rec_fp16.onnx";
const PP_OCR_KEYS_FILE: &str = "PP-OCRv5_server_rec_fp16.keys.txt";
const PP_OCR_MIN_LINE_SCORE: f64 = 0.50;
const PP_OCR_MAX_IMAGE_EDGE: u32 = 4096;
const PP_OCR_IDLE_UNLOAD: Duration = Duration::from_secs(180);
const PP_OCR_REAPER_POLL: Duration = Duration::from_secs(30);

static PROCESS_MTA_COOKIE: OnceLock<isize> = OnceLock::new();
static ORT_ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
static PP_OCR_STATE: OnceLock<Mutex<PpOcrState>> = OnceLock::new();

struct PpOcrState {
    engine: Option<ocrblaze::engine::Engine>,
    last_used: Instant,
    reaper_active: bool,
}

impl Default for PpOcrState {
    fn default() -> Self {
        Self {
            engine: None,
            last_used: Instant::now(),
            reaper_active: false,
        }
    }
}

fn pp_ocr_state() -> &'static Mutex<PpOcrState> {
    PP_OCR_STATE.get_or_init(|| Mutex::new(PpOcrState::default()))
}

fn pp_ocr_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 4))
        .unwrap_or(2)
}

/// Initializes ONNX Runtime's process-wide environment exactly once.
///
/// `ort` enforces at most one `Environment` per process (`CURRENT_ENV: OnceLock`), so keeping
/// the environment handle alive allows dropping and reloading OCR sessions on idle without
/// failing on subsequent loads.
fn ort_env() -> Result<&'static ort::environment::Environment, String> {
    let init = ORT_ENV.get_or_init(|| {
        let pool = ort::environment::GlobalThreadPoolOptions::default()
            .with_intra_threads(pp_ocr_threads())
            .and_then(|p| p.with_inter_threads(1))
            .map_err(|e| format!("ort_pool_failed: {e}"))?;
        ort::init()
            .with_telemetry(false)
            .with_global_thread_pool(pool)
            .build()
            .map_err(|e| format!("ort_init_failed: {e}"))
    });
    init.as_ref().map_err(Clone::clone)
}

fn has_pp_ocr_model_files(dir: &Path) -> bool {
    dir.join(PP_OCR_DET_FILE).is_file()
        && dir.join(PP_OCR_REC_FILE).is_file()
        && dir.join(PP_OCR_KEYS_FILE).is_file()
}

pub(crate) fn resolve_pp_ocr_models_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("NAMI_OCR_MODELS_DIR") {
        let p = PathBuf::from(explicit);
        if has_pp_ocr_model_files(&p) {
            return Some(p);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            for rel in ["models\\ocr", "resources\\ocr-models", "ocr-models"] {
                let candidate = exe_dir.join(rel);
                if has_pp_ocr_model_files(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }

    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(local_app_data)
            .join("dev.local.nami")
            .join("models")
            .join("ocr");
        if has_pp_ocr_model_files(&candidate) {
            return Some(candidate);
        }
    }

    #[cfg(any(debug_assertions, test))]
    {
        let dev_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("ocr-models");
        if has_pp_ocr_model_files(&dev_dir) {
            return Some(dev_dir);
        }
    }

    None
}

fn create_ort_session(
    env: &ort::environment::Environment,
    path: &Path,
) -> ort::Result<ort::session::Session> {
    ort::session::Session::builder(env)?
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::All)?
        .with_memory_pattern(false)?
        .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])?
        .commit_from_file(path)
}

fn load_pp_ocr_engine(dir: &Path) -> Result<ocrblaze::engine::Engine, String> {
    let env = ort_env()?;
    let keys_path = dir.join(format!("{PP_OCR_REC_STEM}.keys.txt"));
    let keys_raw =
        std::fs::read_to_string(&keys_path).map_err(|e| format!("ocr_keys_read_failed: {e}"))?;
    // PaddleOCR / RapidOCR CTCLabelDecode layout: "blank", dictionary lines, trailing space " ".
    let mut chars = Vec::with_capacity(18_400);
    chars.push("blank".to_owned());
    chars.extend(
        keys_raw
            .lines()
            .map(|line| line.trim_matches(['\r', '\n']).to_owned()),
    );
    chars.push(" ".to_owned());

    let open = |file: &str| create_ort_session(env, &dir.join(file));
    // tile = 0 runs the full PP-OCRv5_mobile_det.onnx directly (exact RapidOCR x86_64 path).
    let det =
        ocrblaze::tiled::Tiled::load(open, 0).map_err(|e| format!("ocr_det_load_failed: {e}"))?;
    let rec = open(PP_OCR_REC_FILE).map_err(|e| format!("ocr_rec_load_failed: {e}"))?;

    Ok(ocrblaze::engine::Engine {
        det,
        rec,
        chars,
        det_max_side: 0,
    })
}

fn spawn_pp_ocr_idle_reaper() {
    let _ = std::thread::Builder::new()
        .name("nami-ocr-reaper".into())
        .spawn(|| loop {
            std::thread::sleep(PP_OCR_REAPER_POLL);
            let mut guard = nami::lock_or_recover(pp_ocr_state());
            if guard.engine.is_none() {
                guard.reaper_active = false;
                return;
            }
            if guard.last_used.elapsed() >= PP_OCR_IDLE_UNLOAD {
                guard.engine = None;
                guard.reaper_active = false;
                return;
            }
        });
}

fn bgra_to_bgr_img(width: u32, height: u32, bgra: &[u8]) -> Result<ocrblaze::Img, String> {
    let w = width as usize;
    let h = height as usize;
    let expected = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or("ocr_invalid_image")?;
    if w == 0 || h == 0 || bgra.len() < expected {
        return Err("ocr_invalid_image".into());
    }
    let mut bgr = Vec::with_capacity(w * h * 3);
    for px in bgra[..expected].as_chunks::<4>().0 {
        bgr.push(px[0]);
        bgr.push(px[1]);
        bgr.push(px[2]);
    }
    Ok(ocrblaze::Img { w, h, c: 3, d: bgr })
}

pub(crate) fn format_pp_ocr_lines(lines: &[ocrblaze::Line]) -> String {
    let text = lines
        .iter()
        .filter(|line| line.score >= PP_OCR_MIN_LINE_SCORE)
        .map(|line| line.text.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    super::normalize_non_cjk_fullwidth_punctuation(text)
}

fn recognize_bgra_with_pp_ocr(width: u32, height: u32, bgra: &[u8]) -> Result<String, String> {
    let models_dir = resolve_pp_ocr_models_dir().ok_or("pp_ocr_models_missing")?;
    let bgr_img = bgra_to_bgr_img(width, height, bgra)?;

    let mut guard = nami::lock_or_recover(pp_ocr_state());
    if guard.engine.is_none() {
        guard.engine = Some(load_pp_ocr_engine(&models_dir)?);
    }
    guard.last_used = Instant::now();
    if !guard.reaper_active {
        guard.reaper_active = true;
        spawn_pp_ocr_idle_reaper();
    }

    let engine = guard.engine.as_mut().ok_or("pp_ocr_unavailable")?;
    let lines = engine
        .read(&bgr_img, false)
        .map_err(|e| format!("pp_ocr_read_failed: {e}"))?;
    guard.last_used = Instant::now();
    Ok(format_pp_ocr_lines(&lines))
}

/// Keeps the process-wide COM MTA alive for the lifetime of the process so
/// `windows-rs`'s process-global WinRT activation factory cache never dangles
/// after a worker call finishes.
fn ensure_winrt_mta() {
    let _ = PROCESS_MTA_COOKIE.get_or_init(|| unsafe {
        CoIncrementMTAUsage()
            .map(|cookie| cookie.0 as isize)
            .unwrap_or(0)
    });
    thread_local! {
        static THREAD_COM_INIT: bool = unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).is_ok()
        };
    }
    let _ = THREAD_COM_INIT.with(|init| *init);
}

pub fn is_local_volume_path(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    if raw.is_empty() || raw.contains('\0') || !path.is_absolute() {
        return false;
    }
    // Reject UNC network paths (`\\server\share`) and device paths (`\\?\...`).
    if raw.starts_with(r"\\") {
        return false;
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let root = format!("{}:\\\0", bytes[0] as char);
        let wide: Vec<u16> = root.encode_utf16().collect();
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        return matches!(
            drive_type,
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK
        );
    }
    false
}

pub fn maybe_run_vision_worker() -> Option<i32> {
    None
}

pub fn shutdown_vision_worker() {
    if let Some(state) = PP_OCR_STATE.get() {
        nami::lock_or_recover(state).engine = None;
    }
}

fn matches_lang_prefix(tag: &str, prefix: &str) -> bool {
    let tag_lower = tag.trim().to_ascii_lowercase();
    let prefix_lower = prefix.trim().to_ascii_lowercase();
    tag_lower == prefix_lower
        || tag_lower
            .strip_prefix(&prefix_lower)
            .is_some_and(|rest| rest.starts_with('-'))
}

/// Picks the best installed Windows OCR language tag given available packs and user profile
/// languages. Chinese packs (`zh-Hans*` / `zh-Hant*`) natively handle mixed CJK + English,
/// so they are prioritized when installed.
pub(crate) fn pick_best_windows_ocr_language(
    available: &[String],
    preferred: &[String],
) -> Option<String> {
    if available.is_empty() {
        return None;
    }
    let (primary_zh, fallback_zh) = if super::prefers_traditional_chinese(preferred) {
        ("zh-Hant", "zh-Hans")
    } else {
        ("zh-Hans", "zh-Hant")
    };
    for prefix in [primary_zh, fallback_zh] {
        if let Some(found) = available
            .iter()
            .find(|tag| matches_lang_prefix(tag, prefix))
        {
            return Some(found.clone());
        }
    }
    for pref in preferred {
        if let Some(exact) = available
            .iter()
            .find(|tag| tag.eq_ignore_ascii_case(pref.trim()))
        {
            return Some(exact.clone());
        }
        if let Some(primary_subtag) = pref.trim().split('-').next().filter(|s| !s.is_empty()) {
            if let Some(found) = available
                .iter()
                .find(|tag| matches_lang_prefix(tag, primary_subtag))
            {
                return Some(found.clone());
            }
        }
    }
    if let Some(en) = available.iter().find(|tag| matches_lang_prefix(tag, "en")) {
        return Some(en.clone());
    }
    available.first().cloned()
}

fn is_cjk_punctuation(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3000..=0x303F | 0xFF01..=0xFF0F | 0xFF1A..=0xFF20 | 0xFF3B..=0xFF40 | 0xFF5B..=0xFF65
    )
}

fn is_cjk_or_cjk_punct(ch: char) -> bool {
    super::is_cjk_char(ch) || is_cjk_punctuation(ch)
}

/// Joins WinRT `OcrLine::Words()` cleanly without inserting spaces between adjacent CJK tokens.
pub(crate) fn join_ocr_line_words(words: &[String]) -> String {
    let mut line = String::new();
    let mut prev_last: Option<char> = None;
    for raw in words {
        let word = raw.trim();
        if word.is_empty() {
            continue;
        }
        let first = word.chars().next();
        if let (Some(prev), Some(next)) = (prev_last, first) {
            if !is_cjk_or_cjk_punct(prev) && !is_cjk_or_cjk_punct(next) {
                line.push(' ');
            }
        }
        line.push_str(word);
        prev_last = word.chars().last();
    }
    line
}

fn create_ocr_engine() -> Result<OcrEngine, String> {
    let available_langs: Vec<String> = OcrEngine::AvailableRecognizerLanguages()
        .map_err(|_| "ocr_failed".to_owned())?
        .into_iter()
        .filter_map(|lang| lang.LanguageTag().ok().map(|s| s.to_string_lossy()))
        .collect();

    let preferred_langs: Vec<String> = GlobalizationPreferences::Languages()
        .ok()
        .map(|list| list.into_iter().map(|s| s.to_string_lossy()).collect())
        .unwrap_or_default();

    if let Some(tag) = pick_best_windows_ocr_language(&available_langs, &preferred_langs) {
        if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(&tag)) {
            if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&lang) {
                return Ok(engine);
            }
        }
    }

    OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| "ocr_failed".to_owned())
}

fn ocr_max_image_dimension() -> u32 {
    if resolve_pp_ocr_models_dir().is_some() {
        return PP_OCR_MAX_IMAGE_EDGE;
    }
    ensure_winrt_mta();
    OcrEngine::MaxImageDimension()
        .ok()
        .filter(|&dim| dim > 0)
        .unwrap_or(PP_OCR_MAX_IMAGE_EDGE)
}

fn recognize_bgra_with_winrt(width: u32, height: u32, bgra: &[u8]) -> Result<String, String> {
    ensure_winrt_mta();
    let engine = create_ocr_engine()?;

    let writer = DataWriter::new().map_err(|_| "ocr_failed".to_owned())?;
    writer
        .WriteBytes(bgra)
        .map_err(|_| "ocr_failed".to_owned())?;
    let buffer = writer.DetachBuffer().map_err(|_| "ocr_failed".to_owned())?;

    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
        BitmapAlphaMode::Ignore,
    )
    .map_err(|_| "ocr_invalid_image".to_owned())?;

    let operation = engine
        .RecognizeAsync(&bitmap)
        .map_err(|_| "ocr_failed".to_owned())?;
    let result = operation.join().map_err(|_| "ocr_failed".to_owned())?;
    let lines_view = result.Lines().map_err(|_| "ocr_failed".to_owned())?;

    let mut lines = Vec::new();
    for ocr_line in lines_view {
        let Ok(words_view) = ocr_line.Words() else {
            continue;
        };
        let words: Vec<String> = words_view
            .into_iter()
            .filter_map(|word| word.Text().ok().map(|s| s.to_string_lossy()))
            .collect();
        let joined = join_ocr_line_words(&words);
        if !joined.is_empty() {
            lines.push(joined);
        }
    }

    let text = lines.join("\n").trim().to_owned();
    Ok(super::normalize_non_cjk_fullwidth_punctuation(text))
}

fn recognize_bgra(width: u32, height: u32, bgra: &[u8]) -> Result<String, String> {
    match recognize_bgra_with_pp_ocr(width, height, bgra) {
        Ok(text) => Ok(text),
        Err(_) => recognize_bgra_with_winrt(width, height, bgra),
    }
}

pub fn recognize_image_text(bytes: &[u8]) -> Result<String, String> {
    let max_dim = ocr_max_image_dimension();
    let (w, h, bgra) = crate::platform::decode_bytes_to_bgra_for_ocr(
        bytes,
        super::MAX_MANUAL_PIXELS,
        super::MAX_MANUAL_DECODED_BYTES,
        max_dim,
    )?;
    recognize_bgra(w, h, &bgra)
}

pub fn recognize_image_text_from_path(path: &Path) -> Result<String, String> {
    let max_dim = ocr_max_image_dimension();
    let (w, h, bgra) = crate::platform::decode_path_to_bgra_for_ocr(
        path,
        super::MAX_MANUAL_PIXELS,
        super::MAX_MANUAL_DECODED_BYTES,
        max_dim,
    )?;
    recognize_bgra(w, h, &bgra)
}

pub fn recognize_image_text_from_path_auto(path: &Path) -> Result<String, String> {
    let max_dim = ocr_max_image_dimension();
    let (w, h, bgra) = crate::platform::decode_path_to_bgra_for_ocr(
        path,
        super::MAX_AUTO_PIXELS,
        super::MAX_AUTO_DECODED_BYTES,
        max_dim,
    )?;
    recognize_bgra(w, h, &bgra)
}

#[cfg(test)]
#[allow(dead_code)]
pub fn detect_image_qr_codes(_bytes: &[u8]) -> Result<Vec<String>, String> {
    Err("platform_unavailable".into())
}

pub fn detect_image_qr_codes_from_path(_path: &Path) -> Result<Vec<String>, String> {
    Err("platform_unavailable".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_gdi_text_bmp(
        width: i32,
        height: i32,
        font_face: &str,
        font_px: i32,
        text: &str,
    ) -> Vec<u8> {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
            FillRect, GetStockObject, SelectObject, SetBkMode, SetTextColor, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
            FW_BOLD, HBRUSH, TRANSPARENT, WHITE_BRUSH,
        };

        unsafe {
            let hdc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let hbmp = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("dib section");
            let old_bmp = SelectObject(hdc, hbmp.into());
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            let white = HBRUSH(GetStockObject(WHITE_BRUSH).0);
            FillRect(hdc, &rect, white);

            let face: Vec<u16> = format!("{font_face}\0").encode_utf16().collect();
            let font = CreateFontW(
                -font_px,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                windows::Win32::Graphics::Gdi::FONT_CHARSET(0),
                windows::Win32::Graphics::Gdi::FONT_OUTPUT_PRECISION(0),
                windows::Win32::Graphics::Gdi::FONT_CLIP_PRECISION(0),
                windows::Win32::Graphics::Gdi::FONT_QUALITY(0),
                0,
                PCWSTR(face.as_ptr()),
            );
            let old_font = SelectObject(hdc, font.into());
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, windows::Win32::Foundation::COLORREF(0x0000_0000));
            let mut wide_text: Vec<u16> = text.encode_utf16().collect();
            DrawTextW(
                hdc,
                &mut wide_text,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            let pixel_bytes = (width * height * 4) as usize;
            let raw = std::slice::from_raw_parts(bits.cast::<u8>(), pixel_bytes);
            let mut out = Vec::with_capacity(54 + pixel_bytes);
            let total = (54 + pixel_bytes) as u32;
            out.extend_from_slice(b"BM");
            out.extend_from_slice(&total.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&54u32.to_le_bytes());
            out.extend_from_slice(&40u32.to_le_bytes());
            out.extend_from_slice(&width.to_le_bytes());
            out.extend_from_slice(&(-height).to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&32u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
            out.extend_from_slice(&0i32.to_le_bytes());
            out.extend_from_slice(&0i32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(raw);

            SelectObject(hdc, old_font);
            let _ = DeleteObject(font.into());
            SelectObject(hdc, old_bmp);
            let _ = DeleteObject(hbmp.into());
            let _ = DeleteDC(hdc);
            out
        }
    }

    #[test]
    fn windows_ocr_language_selection_prefers_chinese_bilingual_and_falls_back_cleanly() {
        let s = |items: &[&str]| -> Vec<String> { items.iter().map(|v| (*v).to_owned()).collect() };

        assert_eq!(
            pick_best_windows_ocr_language(&s(&["en-US", "zh-Hans-CN"]), &s(&["en-US"])),
            Some("zh-Hans-CN".into())
        );
        assert_eq!(
            pick_best_windows_ocr_language(
                &s(&["en-US", "zh-Hans-CN", "zh-Hant-TW"]),
                &s(&["zh-Hant-HK", "en-US"])
            ),
            Some("zh-Hant-TW".into())
        );
        assert_eq!(
            pick_best_windows_ocr_language(&s(&["en-US", "ja-JP"]), &s(&["ja-JP", "en-US"])),
            Some("ja-JP".into())
        );
        assert_eq!(
            pick_best_windows_ocr_language(&s(&["fr-FR", "en-GB"]), &s(&["de-DE"])),
            Some("en-GB".into())
        );
        assert_eq!(pick_best_windows_ocr_language(&[], &s(&["en-US"])), None);
    }

    #[test]
    fn windows_ocr_line_join_removes_inter_cjk_spaces_while_keeping_latin_spaces() {
        let w = |items: &[&str]| -> Vec<String> { items.iter().map(|v| (*v).to_owned()).collect() };

        assert_eq!(
            join_ocr_line_words(&w(&["你", "好", "世", "界"])),
            "你好世界"
        );
        assert_eq!(
            join_ocr_line_words(&w(&["Hello", "Nami", "2026"])),
            "Hello Nami 2026"
        );
        assert_eq!(
            join_ocr_line_words(&w(&["Nami", "剪", "贴", "板", "v2"])),
            "Nami剪贴板v2"
        );
        assert_eq!(
            join_ocr_line_words(&w(&["测", "试", "：", "OK", "！"])),
            "测试：OK！"
        );
    }

    #[test]
    fn pp_ocr_line_formatter_filters_low_confidence_and_normalizes_latin_punctuation() {
        let lines = vec![
            ocrblaze::Line {
                text: "fn main（）-> OK！".into(),
                bbox: [[0.0; 2]; 4],
                score: 0.96,
            },
            ocrblaze::Line {
                text: "noise".into(),
                bbox: [[0.0; 2]; 4],
                score: 0.21,
            },
        ];
        assert_eq!(format_pp_ocr_lines(&lines), "fn main()-> OK!");
    }

    #[test]
    fn local_volume_check_rejects_unc_and_accepts_system_drive() {
        assert!(!is_local_volume_path(Path::new(r"\\server\share\img.png")));
        assert!(!is_local_volume_path(Path::new("relative\\img.png")));
        assert!(is_local_volume_path(Path::new(r"C:\Windows\System32")));
    }

    #[test]
    fn ocr_rejects_invalid_bytes_and_handles_blank_image() {
        assert_eq!(
            recognize_image_text(b"not-an-image"),
            Err("ocr_invalid_image".into())
        );
        assert_eq!(recognize_image_text(b""), Err("ocr_invalid_image".into()));

        let white_bgra = vec![255u8; 200 * 60 * 4];
        let mut bmp = Vec::with_capacity(54 + white_bgra.len());
        let total = (54 + white_bgra.len()) as u32;
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&total.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&200i32.to_le_bytes());
        bmp.extend_from_slice(&60i32.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&(white_bgra.len() as u32).to_le_bytes());
        bmp.extend_from_slice(&0i32.to_le_bytes());
        bmp.extend_from_slice(&0i32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&white_bgra);

        assert_eq!(recognize_image_text(&bmp), Ok(String::new()));
    }

    #[test]
    fn pp_ocrv5_recognizes_mixed_cjk_english_and_survives_unload_reload() {
        if resolve_pp_ocr_models_dir().is_none() {
            return;
        }
        let bmp = render_gdi_text_bmp(720, 140, "Microsoft YaHei", 44, "Nami 剪贴板 2026");
        let (w, h, bgra) = crate::platform::decode_bytes_to_bgra_for_ocr(
            &bmp,
            super::super::MAX_MANUAL_PIXELS,
            super::super::MAX_MANUAL_DECODED_BYTES,
            PP_OCR_MAX_IMAGE_EDGE,
        )
        .expect("decode bmp");

        let first = recognize_bgra_with_pp_ocr(w, h, &bgra).expect("pp-ocrv5 first run");
        assert!(
            first.contains("Nami") && first.contains("剪贴板") && first.contains("2026"),
            "unexpected PP-OCRv5 output: {first:?}"
        );

        // Unload sessions and verify reloading against the single process-wide ORT environment works.
        shutdown_vision_worker();
        let second = recognize_bgra_with_pp_ocr(w, h, &bgra).expect("pp-ocrv5 reload run");
        assert_eq!(first, second);
    }

    #[test]
    fn winrt_ocr_fallback_recognizes_gdi_rendered_text() {
        ensure_winrt_mta();
        let has_pack = OcrEngine::AvailableRecognizerLanguages()
            .map(|l| l.Size().unwrap_or(0) > 0)
            .unwrap_or(false);
        if !has_pack {
            return;
        }
        let bmp = render_gdi_text_bmp(480, 120, "Segoe UI", 52, "Nami 2026");
        let (w, h, bgra) = crate::platform::decode_bytes_to_bgra_for_ocr(
            &bmp,
            super::super::MAX_MANUAL_PIXELS,
            super::super::MAX_MANUAL_DECODED_BYTES,
            PP_OCR_MAX_IMAGE_EDGE,
        )
        .expect("decode bmp");
        let recognized = recognize_bgra_with_winrt(w, h, &bgra).expect("winrt fallback succeeds");
        assert!(
            recognized.contains("Nami") && recognized.contains("2026"),
            "unexpected WinRT OCR text: {recognized:?}"
        );
    }
}
